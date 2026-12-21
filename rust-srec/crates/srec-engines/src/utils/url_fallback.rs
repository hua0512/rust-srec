//! Pre-start URL selection for single-source external process engines (FFmpeg, Streamlink).

use std::time::Duration;

use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderName, HeaderValue};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::traits::{DownloadConfig, DownloadFailureKind, EngineStartError};

const HEAD_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Winning source selected by [`resolve_single_source_url`] for a single-URL
/// external engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedSource {
    pub url: String,
    pub cdn_key: Option<String>,
}

fn normalized_hostname(url: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
}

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

/// Resolves the best source for an external engine that accepts only a single
/// input URL (FFmpeg, Streamlink) when [`DownloadConfig::fallback_sources`] is
/// populated.
///
/// Fast-paths immediately when no fallback sources are configured. Otherwise
/// probes each candidate prior to the final fallback with HTTP `HEAD` (which
/// validates signed CDN URLs without consuming one-time `GET` stream tokens),
/// returning the first candidate that responds with 2xx (or keeps a
/// higher-priority cross-host CDN on 405/501) or the final fallback if all
/// earlier probes fail.
pub(crate) async fn resolve_single_source_url(
    config: &DownloadConfig,
    cancel: &CancellationToken,
) -> Result<ResolvedSource, EngineStartError> {
    let primary = ResolvedSource {
        url: config.url.clone(),
        cdn_key: config.cdn_key_for_url(&config.url),
    };
    if config.fallback_sources.is_empty() {
        return Ok(primary);
    }
    if cancel.is_cancelled() {
        return Err(EngineStartError::new(
            DownloadFailureKind::Cancelled,
            "Download cancelled while selecting stream URL",
        ));
    }

    let candidates: Vec<(&str, Option<String>)> =
        std::iter::once((config.url.as_str(), primary.cdn_key.clone()))
            .chain(config.fallback_sources.iter().map(|s| {
                let cdn_key = s
                    .cdn_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_ascii_lowercase)
                    .or_else(|| config.cdn_key_for_url(&s.url));
                (s.url.as_str(), cdn_key)
            }))
            .collect();
    let final_fallback = candidates
        .last()
        .cloned()
        .unwrap_or((config.url.as_str(), primary.cdn_key));

    srec_core::utils::http_client::install_rustls_provider();
    let Ok(client) = srec_core::utils::http_client::service_client(&config.proxy) else {
        return Ok(ResolvedSource {
            url: final_fallback.0.to_owned(),
            cdn_key: final_fallback.1,
        });
    };
    let headers = build_probe_headers(config);

    for (idx, (candidate, cdn_key)) in candidates[..candidates.len() - 1].iter().enumerate() {
        if !is_http_url(candidate) {
            return Ok(ResolvedSource {
                url: (*candidate).to_owned(),
                cdn_key: cdn_key.clone(),
            });
        }

        let probe = client
            .head(*candidate)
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

        let candidate_host = normalized_hostname(candidate);
        let has_same_host_fallback = candidate_host.is_some()
            && candidates[idx + 1..]
                .iter()
                .any(|(other, _)| normalized_hostname(other) == candidate_host);

        match response {
            Ok(resp) if resp.status().is_success() => {
                debug!(
                    status = %resp.status(),
                    "Candidate stream URL passed pre-start HEAD probe"
                );
                return Ok(ResolvedSource {
                    url: (*candidate).to_owned(),
                    cdn_key: cdn_key.clone(),
                });
            }
            Ok(resp)
                if matches!(
                    resp.status(),
                    reqwest::StatusCode::METHOD_NOT_ALLOWED | reqwest::StatusCode::NOT_IMPLEMENTED
                ) && !has_same_host_fallback =>
            {
                // When no later fallback shares this host, 405/501 means the
                // origin does not implement HEAD rather than rejecting the
                // stream; keep this higher-priority CDN for the engine's GET.
                debug!(
                    status = %resp.status(),
                    "Candidate CDN does not support HEAD; keeping primary CDN for GET"
                );
                return Ok(ResolvedSource {
                    url: (*candidate).to_owned(),
                    cdn_key: cdn_key.clone(),
                });
            }
            Ok(resp) => {
                warn!(
                    cdn_key = cdn_key.as_deref(),
                    status = %resp.status(),
                    "Candidate stream URL rejected pre-start HEAD probe; trying fallback URL"
                );
            }
            Err(error) => {
                warn!(
                    cdn_key = cdn_key.as_deref(),
                    error = %error.without_url(),
                    "Failed to probe candidate stream URL; trying fallback URL"
                );
            }
        }
    }

    Ok(ResolvedSource {
        url: final_fallback.0.to_owned(),
        cdn_key: final_fallback.1,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::traits::DownloadSource;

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
        let cfg = base_config(plain.clone(), Vec::new()).with_cdn_key("primary-cdn");
        let resolved = resolve_single_source_url(&cfg, &cancel).await.unwrap();
        assert_eq!(resolved.url, plain);
        assert_eq!(resolved.cdn_key.as_deref(), Some("primary-cdn"));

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
        assert_eq!(resolved.url, ok_url);
        let req = ok_task.await.expect("ok task");
        assert!(req.starts_with("HEAD /live/a.flv "));
        assert!(req.to_ascii_lowercase().contains("user-agent: test-ua"));
        assert!(req.to_ascii_lowercase().contains("cookie: k=v"));

        // Non-2xx advances through candidates until one passes, preserving its cdn_key.
        let (bad_url, bad_task) = serve_head_once("403 Forbidden").await;
        let (mid_url, mid_task) = serve_head_once("200 OK").await;
        let cfg = DownloadConfig::new(bad_url, PathBuf::from("."), "s", "s", "sess")
            .with_cdn_key("cdn-a")
            .with_fallback_sources(vec![
                DownloadSource::new(mid_url.clone(), Some("cdn-b".into())),
                DownloadSource::new("http://127.0.0.1:1/last.flv", Some("cdn-c".into())),
            ]);
        let resolved = tokio::time::timeout(
            Duration::from_secs(5),
            resolve_single_source_url(&cfg, &cancel),
        )
        .await
        .expect("head fallback timeout")
        .unwrap();
        assert_eq!(resolved.url, mid_url);
        assert_eq!(resolved.cdn_key.as_deref(), Some("cdn-b"));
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
        assert_eq!(resolved.url, final_fallback);
        let _ = m405_task.await;

        // Cross-host 405 keeps the higher-priority CDN instead of inverting order.
        // With [same-host override (405), same-host original (405), cross-host backup],
        // falls back from the override to the original URL and keeps it over the cross-host CDN.
        let (ws_override_url, ws_override_task) = serve_head_once("405 Method Not Allowed").await;
        let (ws_orig_url, ws_orig_task) = serve_head_once("405 Method Not Allowed").await;
        let cfg = DownloadConfig::new(ws_override_url, PathBuf::from("."), "s", "s", "sess")
            .with_cdn_key("ws-h5")
            .with_fallback_sources(vec![
                DownloadSource::new(ws_orig_url.clone(), Some("ws-h5".into())),
                DownloadSource::new("http://127.0.0.2:1/backup.flv", Some("hw-h5".into())),
            ]);
        let resolved = tokio::time::timeout(
            Duration::from_secs(5),
            resolve_single_source_url(&cfg, &cancel),
        )
        .await
        .expect("cross-host head 405 timeout")
        .unwrap();
        assert_eq!(resolved.url, ws_orig_url);
        assert_eq!(resolved.cdn_key.as_deref(), Some("ws-h5"));
        let _ = ws_override_task.await;
        let _ = ws_orig_task.await;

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
