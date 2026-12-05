//! SSRF-safe live cover download and RFC 7578 multipart builder for Telegram `sendPhoto`.
//!
//! Downloading the cover on the backend and uploading its bytes via multipart
//! avoids platform hotlink/Referer blocks that prevent Telegram's servers from
//! fetching remote image URLs directly, while keeping the request body
//! contiguous so `HttpDelivery` can clone and retry on HTTP 429.

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, LOCATION, REFERER, USER_AGENT};
use serde_json::Value;
use tracing::debug;
use url::Url;

use srec_core::domain::proxy::ProxyTarget;
use srec_core::utils::ssrf::{outbound_http_client, validate_outbound_url};
use srec_core::utils::url::redact_url_for_log;

const COVER_FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_COVER_BYTES: usize = 5 * 1024 * 1024;
const MAX_COVER_REDIRECTS: usize = 3;
const COVER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub(super) struct FetchedImage {
    pub bytes: Vec<u8>,
    pub filename: &'static str,
    pub content_type: &'static str,
}

/// Fetch a remote cover image with SSRF checks (including on each bounded
/// redirect hop), bounded size, short shared deadline, and magic-byte
/// validation. Returns `None` on any error so callers fall back seamlessly to
/// text-only `sendMessage`.
pub(super) async fn fetch_cover_image(
    cover_url: &str,
    streamer_url: Option<&str>,
    proxy_target: &ProxyTarget,
    allow_private_targets: bool,
) -> Option<FetchedImage> {
    let mut current_url = Url::parse(cover_url.trim()).ok()?;
    let client = outbound_http_client(allow_private_targets, proxy_target).ok()?;
    let deadline = tokio::time::Instant::now() + COVER_FETCH_TIMEOUT;

    let mut response = {
        let mut hops = 0usize;
        loop {
            if let Err(error) = validate_outbound_url(&current_url, allow_private_targets).await {
                debug!(
                    cover = %redact_url_for_log(current_url.as_str()),
                    %error,
                    "Skipping Telegram cover image rejected by target policy"
                );
                return None;
            }

            let mut headers = HeaderMap::new();
            headers.insert(USER_AGENT, HeaderValue::from_static(COVER_USER_AGENT));
            if let Some(referer) = safe_referer(streamer_url, &current_url)
                && let Ok(value) = HeaderValue::from_str(&referer)
            {
                headers.insert(REFERER, value);
            }

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let request = client
                .get(current_url.clone())
                .headers(headers)
                .timeout(remaining);
            let resp = match tokio::time::timeout_at(deadline, request.send()).await {
                Ok(Ok(resp)) => resp,
                Ok(Err(_)) | Err(_) => {
                    debug!(
                        cover = %redact_url_for_log(current_url.as_str()),
                        "Telegram cover image fetch failed; falling back to text message"
                    );
                    return None;
                }
            };

            if resp.status().is_redirection() {
                if hops >= MAX_COVER_REDIRECTS {
                    return None;
                }
                let location = resp.headers().get(LOCATION)?.to_str().ok()?;
                let next_url = current_url.join(location).ok()?;
                if !matches!(next_url.scheme(), "http" | "https") {
                    return None;
                }
                current_url = next_url;
                hops += 1;
                continue;
            }

            break resp;
        }
    };

    if !response.status().is_success() {
        return None;
    }
    if response
        .content_length()
        .is_some_and(|len| len as usize > MAX_COVER_BYTES)
    {
        return None;
    }

    let mut bytes = Vec::new();
    let read_result = tokio::time::timeout_at(deadline, async {
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len().saturating_add(chunk.len()) > MAX_COVER_BYTES {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        Some(())
    })
    .await;
    if !matches!(read_result, Ok(Some(()))) || bytes.len() < 12 {
        return None;
    }

    let (filename, content_type) = detect_image_kind(&bytes)?;
    Some(FetchedImage {
        bytes,
        filename,
        content_type,
    })
}

fn safe_referer(streamer_url: Option<&str>, cover_url: &Url) -> Option<String> {
    let candidate = streamer_url
        .and_then(|raw| Url::parse(raw.trim()).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host());
    let origin_url = candidate.as_ref().unwrap_or(cover_url);
    Some(format!("{}/", origin_url.origin().ascii_serialization()))
}

fn detect_image_kind(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("cover.jpg", "image/jpeg"))
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(("cover.png", "image/png"))
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("cover.webp", "image/webp"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("cover.gif", "image/gif"))
    } else {
        None
    }
}

pub(super) struct SendPhotoFields<'a> {
    pub chat_id: &'a str,
    pub message_thread_id: Option<i64>,
    pub caption: &'a str,
    pub caption_entities: &'a [Value],
    pub disable_notification: bool,
    pub reply_markup: Option<&'a Value>,
    pub image: &'a FetchedImage,
}

/// Build an in-memory `multipart/form-data` payload for Telegram `sendPhoto`.
pub(super) fn build_send_photo_multipart(fields: &SendPhotoFields<'_>) -> (String, Vec<u8>) {
    let boundary = format!("----rustsrec{}", uuid::Uuid::new_v4().simple());
    let mut body = Vec::with_capacity(fields.image.bytes.len() + fields.caption.len() + 1024);

    push_text_part(&mut body, &boundary, "chat_id", fields.chat_id);
    if let Some(thread_id) = fields.message_thread_id {
        push_text_part(
            &mut body,
            &boundary,
            "message_thread_id",
            &thread_id.to_string(),
        );
    }
    push_text_part(&mut body, &boundary, "caption", fields.caption);
    if !fields.caption_entities.is_empty()
        && let Ok(serialized) = serde_json::to_string(fields.caption_entities)
    {
        push_text_part(&mut body, &boundary, "caption_entities", &serialized);
    }
    if fields.disable_notification {
        push_text_part(&mut body, &boundary, "disable_notification", "true");
    }
    if let Some(markup) = fields.reply_markup
        && let Ok(serialized) = serde_json::to_string(markup)
    {
        push_text_part(&mut body, &boundary, "reply_markup", &serialized);
    }

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"photo\"; filename=\"{}\"\r\n",
            fields.image.filename
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!("Content-Type: {}\r\n\r\n", fields.image.content_type).as_bytes(),
    );
    body.extend_from_slice(&fields.image.bytes);
    body.extend_from_slice(b"\r\n");
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn push_text_part(body: &mut Vec<u8>, boundary: &str, name: &str, value: &str) {
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(value.as_bytes());
    body.extend_from_slice(b"\r\n");
}
