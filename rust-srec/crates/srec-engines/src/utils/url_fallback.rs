//! Pre-start URL selection for single-source external process engines (FFmpeg, Streamlink).

use std::time::Duration;

use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderName, HeaderValue};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::traits::{DownloadConfig, DownloadFailureKind, EngineStartError};

const HEAD_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

fn is_http_url(url: &str) -> bool {
    url.get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || url
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

fn build_probe_headers(config: &DownloadConfig) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (key, value) in &config.headers {
        if let (Ok(name), Ok(mut val)) = (
            HeaderName::from_bytes(key.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            if name == COOKIE || name == AUTHORIZATION {
                val.set_sensitive(true);
            }
            headers.insert(name, val);
        }
    }
    if let Some(cookies) = config.cookies.as_deref()
        && let Ok(mut val) = HeaderValue::from_str(cookies)
    {
        val.set_sensitive(true);
        headers.insert(COOKIE, val);
    }
    headers
}

/// Resolves the best URL for an external engine that accepts only a single input
/// URL (FFmpeg, Streamlink) when [`DownloadConfig::fallback_urls`] is populated.
///
/// Fast-paths immediately when no fallback URLs are configured. Otherwise probes
/// each candidate prior to the final fallback with HTTP `HEAD` (which validates
/// signed CDN URLs without consuming one-time `GET` stream tokens), returning
/// the first candidate that responds with 2xx or the final fallback URL if all
/// earlier probes fail.
pub(crate) async fn resolve_single_source_url(
    config: &DownloadConfig,
    cancel: &CancellationToken,
) -> Result<String, EngineStartError> {
    if config.fallback_urls.is_empty() {
        return Ok(config.url.clone());
    }
    if cancel.is_cancelled() {
        return Err(EngineStartError::new(
            DownloadFailureKind::Cancelled,
            "Download cancelled while selecting stream URL",
        ));
    }

    let candidates: Vec<&str> = std::iter::once(config.url.as_str())
        .chain(config.fallback_urls.iter().map(String::as_str))
        .collect();
    let final_fallback = *candidates.last().unwrap_or(&config.url.as_str());

    srec_core::utils::http_client::install_rustls_provider();
    let Ok(client) = srec_core::utils::http_client::service_client(&config.proxy) else {
        return Ok(final_fallback.to_owned());
    };
    let headers = build_probe_headers(config);

    for &candidate in &candidates[..candidates.len() - 1] {
        if !is_http_url(candidate) {
            return Ok(candidate.to_owned());
        }

        let probe = client
            .head(candidate)
            .headers(headers.clone())
            .timeout(HEAD_PROBE_TIMEOUT)
            .send();

        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                return Err(EngineStartError::new(
                    DownloadFailureKind::Cancelled,
                    "Download cancelled while probing stream URL",
                ));
            }
            result = probe => result,
        };

        match response {
            Ok(resp) if resp.status().is_success() => {
                debug!(
                    status = %resp.status(),
                    "Candidate stream URL passed pre-start HEAD probe"
                );
                return Ok(candidate.to_owned());
            }
            Ok(resp) => {
                warn!(
                    status = %resp.status(),
                    "Candidate stream URL rejected pre-start HEAD probe; trying fallback URL"
                );
            }
            Err(error) => {
                warn!(
                    error = %error.without_url(),
                    "Failed to probe candidate stream URL; trying fallback URL"
                );
            }
        }
    }

    Ok(final_fallback.to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    async fn serve_head_once(status: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let reply =
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            socket.write_all(reply.as_bytes()).await.expect("write");
            req
        });
        (format!("http://{addr}/live/a.flv"), handle)
    }

    fn base_config(url: String, fallback_urls: Vec<String>) -> DownloadConfig {
        DownloadConfig::new(url, PathBuf::from("."), "s", "s", "sess")
            .with_fallback_urls(fallback_urls)
    }

    #[tokio::test]
    async fn resolves_primary_on_2xx_falls_back_on_non_2xx_and_respects_cancellation() {
        let cancel = CancellationToken::new();

        // No fallback URLs -> immediate no-op without probing.
        let plain = "http://127.0.0.1:1/live/a.flv".to_owned();
        let cfg = base_config(plain.clone(), Vec::new());
        assert_eq!(
            resolve_single_source_url(&cfg, &cancel).await.unwrap(),
            plain
        );

        // 2xx keeps primary and forwards headers + cookies.
        let (ok_url, ok_task) = serve_head_once("200 OK").await;
        let cfg = base_config(ok_url.clone(), vec!["http://127.0.0.1:1/backup.flv".into()])
            .with_header("User-Agent", "test-ua")
            .with_cookies("k=v");
        let resolved = tokio::time::timeout(
            Duration::from_secs(5),
            resolve_single_source_url(&cfg, &cancel),
        )
        .await
        .expect("head 200 timeout")
        .unwrap();
        assert_eq!(resolved, ok_url);
        let req = ok_task.await.expect("ok task");
        assert!(req.starts_with("HEAD /live/a.flv "));
        assert!(req.to_ascii_lowercase().contains("user-agent: test-ua"));
        assert!(req.to_ascii_lowercase().contains("cookie: k=v"));

        // Non-2xx advances through candidates until one passes or returns the final fallback.
        let (bad_url, bad_task) = serve_head_once("403 Forbidden").await;
        let (mid_url, mid_task) = serve_head_once("200 OK").await;
        let cfg = base_config(
            bad_url,
            vec![mid_url.clone(), "http://127.0.0.1:1/last.flv".into()],
        );
        let resolved = tokio::time::timeout(
            Duration::from_secs(5),
            resolve_single_source_url(&cfg, &cancel),
        )
        .await
        .expect("head fallback timeout")
        .unwrap();
        assert_eq!(resolved, mid_url);
        let _ = bad_task.await;
        let _ = mid_task.await;

        let (m405_url, m405_task) = serve_head_once("405 Method Not Allowed").await;
        let final_fallback = "http://127.0.0.1:1/final.flv".to_owned();
        let cfg = base_config(m405_url, vec![final_fallback.clone()]);
        let resolved = tokio::time::timeout(
            Duration::from_secs(5),
            resolve_single_source_url(&cfg, &cancel),
        )
        .await
        .expect("head 405 timeout")
        .unwrap();
        assert_eq!(resolved, final_fallback);
        let _ = m405_task.await;

        // Cancelled token aborts before touching the network.
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let cfg = base_config(
            "http://127.0.0.1:1/primary.flv".into(),
            vec!["http://127.0.0.1:1/fallback.flv".into()],
        );
        let err = resolve_single_source_url(&cfg, &cancelled)
            .await
            .unwrap_err();
        assert_eq!(err.kind, DownloadFailureKind::Cancelled);
    }
}
