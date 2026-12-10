//! gRPC-Web over HTTP/1.1: framing, unary calls and server streams.
//!
//! A request body is one length-prefixed message. A response body is a
//! sequence of frames: data frames (flag `0x00`) carry messages, and one
//! trailer frame (flag `0x80`) carries `grpc-status` and `grpc-message` as
//! HTTP/1 header lines. A server that fails a call before sending anything
//! may instead put the status in the HTTP headers ("trailers-only").

use std::marker::PhantomData;
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use futures::StreamExt;
use futures::stream::BoxStream;
use percent_encoding::percent_decode_str;
use prost::Message;
use reqwest::StatusCode;
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue,
};
use tracing::debug;

use crate::error::{Code, Status};
use crate::{Error, ServerUrl};

/// The largest frame accepted from the server. Replies to this client's
/// calls are small; the bound stops a broken or hostile server from making
/// the decoder buffer without limit.
pub(crate) const MAX_FRAME_LEN: usize = 64 * 1024 * 1024;
pub(crate) const GRPC_WEB_PROTO: &str = "application/grpc-web+proto";
pub(crate) const FLAG_TRAILERS: u8 = 0x80;
const FLAG_COMPRESSED: u8 = 0x01;
const FRAME_HEADER_LEN: usize = 5;

/// Where calls go and how they authenticate.
#[derive(Clone)]
pub(crate) struct Transport {
    pub(crate) http: reqwest::Client,
    pub(crate) server: ServerUrl,
    /// `Bearer <token>`, marked sensitive; `None` for an empty token.
    pub(crate) authorization: Option<HeaderValue>,
}

/// Whether a call sends the API token. CloudDrive2's public methods are
/// called without it, so a rejected token cannot fail them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Auth {
    Public,
    Token,
}

impl Transport {
    /// One request and one reply, bounded by `timeout` from sending the
    /// request to reading the trailers.
    pub(crate) async fn unary<Req, Resp>(
        &self,
        method: &'static str,
        request: &Req,
        auth: Auth,
        timeout: Duration,
    ) -> Result<Resp, Error>
    where
        Req: Message,
        Resp: Message + Default,
    {
        let call = async {
            let mut stream = self.open::<Req, Resp>(method, request, auth).await?;
            let reply = stream.message().await?.ok_or_else(|| {
                Status::new(Code::Internal, "the server sent no reply").into_error(method)
            })?;
            if stream.message().await?.is_some() {
                return Err(
                    Status::new(Code::Internal, "the server sent more than one reply")
                        .into_error(method),
                );
            }
            Ok(reply)
        };
        tokio::time::timeout(timeout, call)
            .await
            .unwrap_or_else(|_| Err(deadline_exceeded(method, timeout)))
    }

    /// Opens a server stream. Only the wait for the response headers is
    /// bounded, by `header_timeout`; the stream itself has no total timeout.
    pub(crate) async fn server_stream<Req, Resp>(
        &self,
        method: &'static str,
        request: &Req,
        auth: Auth,
        header_timeout: Duration,
    ) -> Result<ResponseStream<Resp>, Error>
    where
        Req: Message,
        Resp: Message + Default,
    {
        tokio::time::timeout(header_timeout, self.open(method, request, auth))
            .await
            .unwrap_or_else(|_| Err(deadline_exceeded(method, header_timeout)))
    }

    async fn open<Req, Resp>(
        &self,
        method: &'static str,
        request: &Req,
        auth: Auth,
    ) -> Result<ResponseStream<Resp>, Error>
    where
        Req: Message,
        Resp: Message + Default,
    {
        let body = encode_frame(request).map_err(|status| status.into_error(method))?;
        let mut builder = self
            .http
            .post(self.server.method_url(method))
            .header(CONTENT_TYPE, GRPC_WEB_PROTO)
            .header(ACCEPT, GRPC_WEB_PROTO)
            .header("x-grpc-web", "1")
            // A compressing intermediary would buffer the channel stream.
            .header(ACCEPT_ENCODING, "identity")
            .body(body);
        if auth == Auth::Token
            && let Some(authorization) = &self.authorization
        {
            builder = builder.header(AUTHORIZATION, authorization.clone());
        }
        let response = builder.send().await.map_err(|error| {
            let error = transport_error(method, error);
            debug!(method, error = %error, "CloudDrive2 request failed");
            error
        })?;
        let finished = check_headers(response.status(), response.headers()).map_err(|status| {
            debug!(method, code = %status.code, message = %status.message, "CloudDrive2 call failed");
            status.into_error(method)
        })?;
        let mut stream = ResponseStream::new(method, response.bytes_stream().boxed());
        stream.finished = finished;
        Ok(stream)
    }
}

/// The messages of one response, in order, ending with the call's status.
///
/// [`ResponseStream::message`] is cancel safe: dropping its future loses no
/// message, because the body chunk it waits for is only taken once it has
/// arrived.
pub(crate) struct ResponseStream<T> {
    method: &'static str,
    body: BoxStream<'static, reqwest::Result<Bytes>>,
    decoder: Decoder,
    finished: bool,
    _message: PhantomData<fn() -> T>,
}

impl<T: Message + Default> ResponseStream<T> {
    pub(crate) fn new(
        method: &'static str,
        body: BoxStream<'static, reqwest::Result<Bytes>>,
    ) -> Self {
        Self {
            method,
            body,
            decoder: Decoder::default(),
            finished: false,
            _message: PhantomData,
        }
    }

    /// The next message, `Ok(None)` once the server ended the call with
    /// `OK`, or the call's error. After `Ok(None)` or an error, every call
    /// returns `Ok(None)`.
    pub(crate) async fn message(&mut self) -> Result<Option<T>, Error> {
        loop {
            if self.finished {
                return Ok(None);
            }
            match self.decoder.next_frame() {
                Ok(Some(Frame::Data(payload))) => {
                    return T::decode(payload).map(Some).map_err(|error| {
                        self.finished = true;
                        Status::new(
                            Code::Internal,
                            format!("could not decode the reply: {error}"),
                        )
                        .into_error(self.method)
                    });
                }
                Ok(Some(Frame::Trailers(result))) => {
                    self.finished = true;
                    return result
                        .map(|()| None)
                        .map_err(|status| status.into_error(self.method));
                }
                Ok(None) => {}
                Err(status) => {
                    self.finished = true;
                    return Err(status.into_error(self.method));
                }
            }
            match self.body.next().await {
                Some(Ok(chunk)) => self.decoder.push(&chunk),
                Some(Err(error)) => {
                    self.finished = true;
                    return Err(transport_error(self.method, error));
                }
                None => {
                    self.finished = true;
                    let message = if self.decoder.is_empty() {
                        "the server closed the stream without a status"
                    } else {
                        "the server closed the stream inside a message"
                    };
                    return Err(Status::new(Code::Unavailable, message).into_error(self.method));
                }
            }
        }
    }
}

/// One request frame: flag `0`, big-endian length, message.
pub(crate) fn encode_frame(message: &impl Message) -> Result<Vec<u8>, Status> {
    let len = message.encoded_len();
    let prefix = u32::try_from(len)
        .map_err(|_| Status::new(Code::ResourceExhausted, "the request is too large"))?;
    let mut frame = Vec::with_capacity(FRAME_HEADER_LEN + len);
    frame.push(0);
    frame.extend_from_slice(&prefix.to_be_bytes());
    message.encode(&mut frame).map_err(|error| {
        Status::new(
            Code::Internal,
            format!("could not encode the request: {error}"),
        )
    })?;
    Ok(frame)
}

/// One frame of a response body.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    Data(Bytes),
    /// The call's status from the trailer frame.
    Trailers(Result<(), Status>),
}

/// Splits response body chunks into frames, whatever the chunk boundaries.
#[derive(Default)]
pub(crate) struct Decoder {
    buffer: BytesMut,
}

impl Decoder {
    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.buffer.extend_from_slice(chunk);
    }

    fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// The next complete frame, or `None` until more bytes arrive.
    pub(crate) fn next_frame(&mut self) -> Result<Option<Frame>, Status> {
        let Some(header) = self.buffer.get(..FRAME_HEADER_LEN) else {
            return Ok(None);
        };
        let flags = header[0];
        let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
        if len > MAX_FRAME_LEN {
            return Err(Status::new(
                Code::ResourceExhausted,
                format!("the server sent a frame of {len} bytes, over the 64 MiB limit"),
            ));
        }
        if flags & FLAG_COMPRESSED != 0 {
            return Err(Status::new(
                Code::Internal,
                "the server sent a compressed frame, which this client does not support",
            ));
        }
        if self.buffer.len() < FRAME_HEADER_LEN + len {
            self.buffer
                .reserve(FRAME_HEADER_LEN + len - self.buffer.len());
            return Ok(None);
        }
        self.buffer.advance(FRAME_HEADER_LEN);
        let payload = self.buffer.split_to(len).freeze();
        Ok(Some(if flags & FLAG_TRAILERS != 0 {
            Frame::Trailers(parse_trailers(&payload))
        } else {
            Frame::Data(payload)
        }))
    }
}

/// The status in a trailer frame's header lines.
fn parse_trailers(block: &[u8]) -> Result<(), Status> {
    let text = String::from_utf8_lossy(block);
    let mut status = None;
    let mut message = String::new();
    for line in text.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.eq_ignore_ascii_case("grpc-status") {
            status = Some(value.trim().to_owned());
        } else if name.eq_ignore_ascii_case("grpc-message") {
            message = decode_message(value.trim());
        }
    }
    match status {
        Some(status) => status_result(&status, message),
        None => Err(Status::new(
            Code::Unknown,
            "the server sent trailers without a status",
        )),
    }
}

/// Checks the HTTP response before its body is read. `Ok(true)` means the
/// headers already carried an `OK` status and the body has no frames.
pub(crate) fn check_headers(status: StatusCode, headers: &HeaderMap) -> Result<bool, Status> {
    if let Some(grpc_status) = headers.get("grpc-status") {
        let message = headers
            .get("grpc-message")
            .and_then(|value| value.to_str().ok())
            .map(decode_message)
            .unwrap_or_default();
        let grpc_status = grpc_status.to_str().unwrap_or_default();
        return status_result(grpc_status, message).map(|()| true);
    }
    if status != StatusCode::OK {
        return Err(Status::new(
            http_status_code(status),
            format!("HTTP {status}"),
        ));
    }
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !content_type.starts_with("application/grpc-web")
        || content_type.starts_with("application/grpc-web-text")
    {
        return Err(Status::new(
            Code::Unknown,
            format!(
                "the server did not answer with gRPC-Web (content type {:?}); check the server URL",
                content_type
            ),
        ));
    }
    Ok(false)
}

fn status_result(status: &str, message: String) -> Result<(), Status> {
    let code = match status.parse::<u32>() {
        Ok(value) => Code::from_status(value),
        Err(_) => Some(Code::Unknown),
    };
    match code {
        None => Ok(()),
        Some(code) => Err(Status::new(code, message)),
    }
}

fn decode_message(value: &str) -> String {
    percent_decode_str(value).decode_utf8_lossy().into_owned()
}

/// The gRPC mapping of HTTP statuses for responses without a gRPC status.
fn http_status_code(status: StatusCode) -> Code {
    match status.as_u16() {
        400 => Code::Internal,
        401 => Code::Unauthenticated,
        403 => Code::PermissionDenied,
        404 => Code::Unimplemented,
        429 | 502 | 503 | 504 => Code::Unavailable,
        _ => Code::Unknown,
    }
}

fn transport_error(method: &'static str, error: reqwest::Error) -> Error {
    let code = if error.is_timeout() {
        Code::DeadlineExceeded
    } else {
        Code::Unavailable
    };
    // The request URL holds no secret, but the message reads better without it.
    let error = error.without_url();
    let mut message = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    Status::new(code, message).into_error(method)
}

pub(crate) fn deadline_exceeded(method: &'static str, timeout: Duration) -> Error {
    Status::new(
        Code::DeadlineExceeded,
        format!("no answer within {} s", timeout.as_secs_f64()),
    )
    .into_error(method)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::RemoteUploadStarted;

    fn data_frame(upload_id: &str) -> Vec<u8> {
        encode_frame(&RemoteUploadStarted {
            upload_id: upload_id.to_owned(),
        })
        .expect("encode")
    }

    fn trailer_frame(status: u32, message: &str) -> Vec<u8> {
        let block = format!("grpc-status: {status}\r\ngrpc-message: {message}\r\n");
        let mut frame = vec![FLAG_TRAILERS];
        frame.extend_from_slice(&(block.len() as u32).to_be_bytes());
        frame.extend_from_slice(block.as_bytes());
        frame
    }

    fn stream(chunks: Vec<Vec<u8>>) -> ResponseStream<RemoteUploadStarted> {
        let body = futures::stream::iter(chunks.into_iter().map(|chunk| Ok(Bytes::from(chunk))));
        ResponseStream::new("Test", body.boxed())
    }

    async fn next_id(stream: &mut ResponseStream<RemoteUploadStarted>) -> String {
        stream
            .message()
            .await
            .expect("message")
            .expect("not the end")
            .upload_id
    }

    #[tokio::test]
    async fn frames_split_across_body_chunks_arrive_whole() {
        let mut body = data_frame("first");
        body.extend(data_frame("second"));
        body.extend(trailer_frame(0, ""));
        // One byte per chunk splits every frame header and payload.
        let mut stream = stream(body.into_iter().map(|byte| vec![byte]).collect());
        assert_eq!(next_id(&mut stream).await, "first");
        assert_eq!(next_id(&mut stream).await, "second");
        assert_eq!(stream.message().await.expect("OK trailer"), None);
    }

    #[tokio::test]
    async fn a_trailer_status_fails_the_call_with_its_decoded_message() {
        let mut body = data_frame("first");
        body.extend(trailer_frame(7, "token%20lacks%20%E5%86%99%E5%85%A5"));
        let mut stream = stream(vec![body]);
        assert_eq!(next_id(&mut stream).await, "first");
        let error = stream.message().await.expect_err("status 7");
        assert!(error.is_permission_denied(), "{error:?}");
        assert!(
            matches!(&error, Error::Rpc { message, .. } if message == "token lacks 写入"),
            "{error:?}"
        );
        assert_eq!(stream.message().await.expect("ended"), None);
    }

    #[test]
    fn a_trailers_only_response_carries_the_status_in_its_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(GRPC_WEB_PROTO));
        headers.insert("grpc-status", HeaderValue::from_static("16"));
        headers.insert("grpc-message", HeaderValue::from_static("invalid%20token"));
        assert_eq!(
            check_headers(StatusCode::OK, &headers),
            Err(Status::new(Code::Unauthenticated, "invalid token"))
        );
        headers.insert("grpc-status", HeaderValue::from_static("0"));
        assert_eq!(check_headers(StatusCode::OK, &headers), Ok(true));
    }

    #[tokio::test]
    async fn a_stream_cut_off_before_its_trailer_is_unavailable() {
        let frame = data_frame("first");
        // Cut after a whole message, and inside one.
        for body in [frame.clone(), frame[..frame.len() - 1].to_vec()] {
            let mut stream = stream(vec![body]);
            let error = loop {
                match stream.message().await {
                    Ok(Some(_)) => continue,
                    Ok(None) => panic!("a cut stream must not end cleanly"),
                    Err(error) => break error,
                }
            };
            assert_eq!(error.code(), Some(Code::Unavailable));
            assert!(error.is_transient());
        }
    }
}
