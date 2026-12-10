//! Helpers shared by extractor tests.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

/// The request lines and headers a local server received, one entry per request.
pub(crate) type ReceivedRequests = Arc<Mutex<Vec<String>>>;

enum ReplyBody {
    Text(Cow<'static, str>),
    Bytes(Vec<u8>),
}

/// One response of a local test server.
pub(crate) struct Reply {
    status: &'static str,
    headers: Vec<(&'static str, &'static str)>,
    body: ReplyBody,
}

impl Reply {
    /// A JSON body with the given status line.
    pub(crate) fn json(status: &'static str, body: impl Into<Cow<'static, str>>) -> Self {
        Self {
            status,
            headers: vec![("content-type", "application/json")],
            body: ReplyBody::Text(body.into()),
        }
    }

    /// A body sent as is, such as an HTML page or a JSONP script.
    pub(crate) fn raw(
        status: &'static str,
        content_type: &'static str,
        body: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            status,
            headers: vec![("content-type", content_type)],
            body: ReplyBody::Text(body.into()),
        }
    }

    /// A binary body sent verbatim (e.g. serialized Protobuf).
    pub(crate) fn bytes(
        status: &'static str,
        content_type: &'static str,
        body: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            status,
            headers: vec![("content-type", content_type)],
            body: ReplyBody::Bytes(body.into()),
        }
    }

    /// Adds a response header, such as `location`.
    pub(crate) fn header(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((name, value));
        self
    }
}

impl From<(&'static str, &'static str)> for Reply {
    fn from((status, body): (&'static str, &'static str)) -> Self {
        Self::json(status, body)
    }
}

impl From<(&'static str, String)> for Reply {
    fn from((status, body): (&'static str, String)) -> Self {
        Self::json(status, body)
    }
}

/// Serves one HTTP request on a local port with the given status line and
/// JSON body, returning the server's base URL.
pub(crate) async fn serve_once(status: &'static str, body: &'static str) -> String {
    serve_in_order(vec![(status, body)]).await.0
}

/// Serves one HTTP request per reply (a [`Reply`] or a `(status line, JSON
/// body)` pair), in order, on a local port, returning the server's base URL
/// and the requests it receives. `{port}` in a header value or body becomes
/// the server's port, so a reply can link to another host name that the
/// client resolves to this server. Each response closes its connection. Once
/// the replies run out the port closes, so a further request fails.
pub(crate) async fn serve_in_order<R: Into<Reply>>(
    responses: Vec<R>,
) -> (String, ReceivedRequests) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let responses: Vec<Reply> = responses.into_iter().map(Into::into).collect();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received = ReceivedRequests::default();
    let log = Arc::clone(&received);
    let port = addr.port().to_string();
    tokio::spawn(async move {
        for reply in responses {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut request = Vec::new();
            let mut buf = [0u8; 8192];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match socket.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&request).into_owned());
            let headers: String = reply
                .headers
                .iter()
                .map(|(name, value)| format!("{name}: {}\r\n", value.replace("{port}", &port)))
                .collect();
            let body: Cow<'_, [u8]> = match &reply.body {
                ReplyBody::Text(text) => Cow::Owned(text.replace("{port}", &port).into_bytes()),
                ReplyBody::Bytes(bytes) => Cow::Borrowed(bytes.as_slice()),
            };
            let head = format!(
                "HTTP/1.1 {}\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n",
                reply.status,
                body.len(),
            );
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            let _ = socket.shutdown().await;
        }
    });
    (format!("http://{addr}/"), received)
}
