//! Direct FLV / HLS (M3U8) stream probing and format detection.
//!
//! Probes an HTTP(S) URL with optional custom headers to classify whether it
//! serves an FLV stream or an HLS playlist (live, VOD, or multivariant master),
//! even when the URL path carries no file extension.

use std::collections::BTreeMap;
use std::time::Duration;

use futures::StreamExt;
use hls::{MediaPlaylistType, Playlist, parse_playlist};
use reqwest::header::{
    CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, LOCATION, USER_AGENT,
};
use reqwest::{Client, Response, Url};
use serde::{Deserialize, Serialize};
use srec_core::domain::direct_download::{
    DirectStreamFormat, ResolvedStreamFormat, derive_default_download_name,
};
use srec_core::domain::proxy::ProxyTarget;
use srec_core::utils::ssrf::{
    cross_origin_safe_headers, outbound_http_client, same_origin, validate_outbound_url,
};
use thiserror::Error;

/// Maximum manifest payload read while probing an HLS playlist.
const MAX_HLS_PROBE_BYTES: usize = 512 * 1024;
/// Minimum leading bytes inspected to distinguish FLV (`"FLV"`) from HLS (`"#EXTM3U"`).
const INITIAL_SNIFF_MIN_BYTES: usize = 16;
/// Maximum HTTP redirects followed while probing a direct stream URL.
const MAX_PROBE_REDIRECTS: usize = 5;
/// Default browser-like User-Agent used when a caller supplies none.
const DEFAULT_PROBE_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36";

/// One selectable variant advertised in an HLS master (multivariant) playlist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectHlsVariant {
    pub url: String,
    pub bandwidth: u64,
    pub resolution: Option<String>,
    pub codecs: Option<String>,
    pub frame_rate: Option<f64>,
}

/// Result of probing a direct FLV or HLS stream URL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectStreamProbeResult {
    /// Final URL after following any redirects.
    pub final_url: String,
    /// Detected or confirmed stream format (`flv` or `hls`).
    pub format: ResolvedStreamFormat,
    /// `Some(true)` for live streams, `Some(false)` for finite/VOD streams, `None` when unknown.
    pub is_live: Option<bool>,
    /// Upstream `Content-Type` essence, if present.
    pub content_type: Option<String>,
    /// Upstream `Content-Length` in bytes, if present.
    pub content_length: Option<u64>,
    /// Safe default display name / filename stem derived from the final URL.
    pub suggested_name: String,
    /// Variant streams parsed from an HLS master playlist, if any.
    pub variants: Vec<DirectHlsVariant>,
}

/// Errors returned while probing a direct stream URL.
#[derive(Debug, Error)]
pub enum DirectProbeError {
    #[error("Request timed out while probing stream URL")]
    Timeout,
    #[error("Failed to connect to stream URL: {0}")]
    Network(String),
    #[error("Upstream returned HTTP {0}")]
    HttpStatus(u16),
    #[error("Unsupported stream format: {0}")]
    UnsupportedFormat(String),
    #[error("Invalid custom HTTP header: {0}")]
    InvalidHeader(String),
    #[error("{0}")]
    TargetNotAllowed(String),
}

/// Fast URL-extension hint for obvious `.flv` / `.m3u8` / `.m3u` URLs.
///
/// Intentionally ignores generic path/query words like `playlist` so arbitrary
/// webpage URLs are never misclassified as direct streams.
pub fn detect_format_from_url(url: &Url) -> Option<ResolvedStreamFormat> {
    let path = url.path().to_ascii_lowercase();
    if path.ends_with(".flv") {
        Some(ResolvedStreamFormat::Flv)
    } else if path.ends_with(".m3u8") || path.ends_with(".m3u") {
        Some(ResolvedStreamFormat::Hls)
    } else {
        None
    }
}

fn media_type_essence(raw: &str) -> String {
    raw.split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_hls_content_type(essence: &str) -> bool {
    matches!(
        essence,
        "application/vnd.apple.mpegurl"
            | "application/x-mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl"
    )
}

fn is_flv_content_type(essence: &str) -> bool {
    matches!(
        essence,
        "video/x-flv" | "video/flv" | "flv-application/octet-stream"
    )
}

fn is_html_or_json_content_type(essence: &str) -> bool {
    matches!(
        essence,
        "text/html" | "application/xhtml+xml" | "application/json" | "text/json"
    ) || essence.ends_with("+json")
}

fn looks_like_hls(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let trimmed = bytes.trim_ascii_start();
    trimmed.starts_with(b"#EXTM3U")
}

fn looks_like_flv(bytes: &[u8]) -> bool {
    bytes.len() >= 3 && &bytes[..3] == b"FLV"
}

/// Convert validated custom headers into a `reqwest::header::HeaderMap`,
/// adding a default `User-Agent` only when the caller did not specify one.
pub fn build_probe_headers(
    headers: &BTreeMap<String, String>,
) -> Result<HeaderMap, DirectProbeError> {
    let mut map = HeaderMap::new();
    let mut has_ua = false;
    for (key, value) in headers {
        if key.eq_ignore_ascii_case("user-agent") {
            has_ua = true;
        }
        let name = HeaderName::from_bytes(key.as_bytes())
            .map_err(|_| DirectProbeError::InvalidHeader(key.clone()))?;
        let val = HeaderValue::from_str(value)
            .map_err(|_| DirectProbeError::InvalidHeader(key.clone()))?;
        map.insert(name, val);
    }
    if !has_ua {
        map.insert(
            USER_AGENT,
            HeaderValue::from_static(DEFAULT_PROBE_USER_AGENT),
        );
    }
    Ok(map)
}

async fn fetch_with_ssrf_and_redirects(
    client: &Client,
    initial_url: &Url,
    headers: &HeaderMap,
    allow_private_targets: bool,
    timeout: Duration,
) -> Result<Response, DirectProbeError> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut target = initial_url.clone();

    for redirect_count in 0..=MAX_PROBE_REDIRECTS {
        validate_outbound_url(&target, allow_private_targets)
            .await
            .map_err(|err| match err {
                srec_core::CoreError::Validation(msg) => DirectProbeError::TargetNotAllowed(msg),
                other => DirectProbeError::TargetNotAllowed(other.to_string()),
            })?;

        let request_headers = if same_origin(initial_url, &target) {
            headers.clone()
        } else {
            cross_origin_safe_headers(headers)
        };

        let response = tokio::time::timeout_at(
            deadline,
            client.get(target.clone()).headers(request_headers).send(),
        )
        .await
        .map_err(|_| DirectProbeError::Timeout)?
        .map_err(|err| DirectProbeError::Network(err.without_url().to_string()))?;

        if !response.status().is_redirection() {
            return Ok(response);
        }

        let Some(location) = response.headers().get(LOCATION) else {
            return Ok(response);
        };
        if redirect_count == MAX_PROBE_REDIRECTS {
            return Err(DirectProbeError::Network(
                "Too many upstream redirects".to_owned(),
            ));
        }
        let location = location
            .to_str()
            .map_err(|_| DirectProbeError::Network("Invalid upstream redirect".to_owned()))?;
        target = target
            .join(location)
            .map_err(|_| DirectProbeError::Network("Invalid upstream redirect".to_owned()))?;
    }

    Err(DirectProbeError::Network(
        "Too many upstream redirects".to_owned(),
    ))
}

/// Probe a direct FLV or HLS stream URL using an SSRF-guarded HTTP client with
/// manual redirect validation, cross-origin credential stripping, and a bounded
/// timeout.
pub async fn probe_direct_stream(
    url: &Url,
    headers: &BTreeMap<String, String>,
    requested: DirectStreamFormat,
    proxy_target: &ProxyTarget,
    allow_private_targets: bool,
    timeout: Duration,
) -> Result<DirectStreamProbeResult, DirectProbeError> {
    let header_map = build_probe_headers(headers)?;
    let client = outbound_http_client(allow_private_targets, proxy_target)
        .map_err(|err| DirectProbeError::Network(err.to_string()))?;

    let response =
        fetch_with_ssrf_and_redirects(&client, url, &header_map, allow_private_targets, timeout)
            .await?;

    let mut result =
        tokio::time::timeout(timeout, inspect_direct_response(url, response, requested))
            .await
            .map_err(|_| DirectProbeError::Timeout)??;

    // For an HLS master playlist, probe the highest-bandwidth variant once to
    // determine whether the underlying media playlist is live or VOD. Variants
    // are sorted in descending bandwidth order by `inspect_direct_response`.
    if result.format == ResolvedStreamFormat::Hls
        && result.is_live.is_none()
        && let Some(best_variant) = result.variants.first()
        && let Ok(variant_url) = Url::parse(&best_variant.url)
    {
        let variant_headers = if same_origin(url, &variant_url) {
            header_map
        } else {
            cross_origin_safe_headers(&header_map)
        };
        let variant_timeout = timeout.min(Duration::from_secs(5));
        if let Ok(variant_resp) = fetch_with_ssrf_and_redirects(
            &client,
            &variant_url,
            &variant_headers,
            allow_private_targets,
            variant_timeout,
        )
        .await
            && variant_resp.status().is_success()
            && let Ok(Ok(variant_probe)) = tokio::time::timeout(
                variant_timeout,
                inspect_direct_response(&variant_url, variant_resp, DirectStreamFormat::Hls),
            )
            .await
        {
            result.is_live = variant_probe.is_live;
        }
    }

    Ok(result)
}

/// Classify and inspect an already-received HTTP response as either FLV or HLS.
///
/// Drops the body stream immediately after reading the initial FLV header so
/// infinite live FLV streams are never drained during probing.
pub async fn inspect_direct_response(
    initial_url: &Url,
    response: Response,
    requested: DirectStreamFormat,
) -> Result<DirectStreamProbeResult, DirectProbeError> {
    let status = response.status();
    if !status.is_success() {
        return Err(DirectProbeError::HttpStatus(status.as_u16()));
    }

    let final_url = response.url().clone();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(media_type_essence)
        .filter(|value| !value.is_empty());
    let content_length = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());

    if let Some(ct) = content_type.as_deref()
        && is_html_or_json_content_type(ct)
    {
        return Err(DirectProbeError::UnsupportedFormat(format!(
            "Upstream returned {ct}, expected an FLV stream or M3U8 playlist"
        )));
    }

    let ct_hint = content_type.as_deref().and_then(|ct| {
        if is_hls_content_type(ct) {
            Some(ResolvedStreamFormat::Hls)
        } else if is_flv_content_type(ct) {
            Some(ResolvedStreamFormat::Flv)
        } else {
            None
        }
    });
    let url_hint =
        detect_format_from_url(&final_url).or_else(|| detect_format_from_url(initial_url));

    let mut body = response.bytes_stream();
    let mut sniff = Vec::with_capacity(4096);
    while sniff.len() < INITIAL_SNIFF_MIN_BYTES {
        match body.next().await {
            Some(Ok(chunk)) => {
                if chunk.is_empty() {
                    continue;
                }
                let remaining = MAX_HLS_PROBE_BYTES.saturating_sub(sniff.len());
                if remaining == 0 {
                    break;
                }
                let take = chunk.len().min(remaining);
                sniff.extend_from_slice(&chunk[..take]);
                if looks_like_flv(&sniff) || looks_like_hls(&sniff) {
                    break;
                }
            }
            Some(Err(err)) => {
                return Err(DirectProbeError::Network(err.without_url().to_string()));
            }
            None => break,
        }
    }

    if sniff.is_empty() {
        return Err(DirectProbeError::UnsupportedFormat(
            "Upstream returned an empty response".to_owned(),
        ));
    }

    let sniffed = if looks_like_hls(&sniff) {
        Some(ResolvedStreamFormat::Hls)
    } else if looks_like_flv(&sniff) {
        Some(ResolvedStreamFormat::Flv)
    } else {
        None
    };

    let format = match requested {
        DirectStreamFormat::Flv => match sniffed {
            Some(ResolvedStreamFormat::Hls) => {
                return Err(DirectProbeError::UnsupportedFormat(
                    "URL returned an HLS (#EXTM3U) playlist instead of an FLV stream".to_owned(),
                ));
            }
            _ => ResolvedStreamFormat::Flv,
        },
        DirectStreamFormat::Hls => match sniffed {
            Some(ResolvedStreamFormat::Flv) => {
                return Err(DirectProbeError::UnsupportedFormat(
                    "URL returned an FLV binary stream instead of an HLS playlist".to_owned(),
                ));
            }
            _ => ResolvedStreamFormat::Hls,
        },
        DirectStreamFormat::Auto => sniffed.or(ct_hint).or(url_hint).ok_or_else(|| {
            DirectProbeError::UnsupportedFormat(
                "Response is neither an FLV stream nor an HLS (M3U8) playlist".to_owned(),
            )
        })?,
    };

    let suggested_name = derive_default_download_name(&final_url);

    match format {
        ResolvedStreamFormat::Flv => {
            // Drop the body stream immediately so a live FLV stream is not drained.
            drop(body);
            if !looks_like_flv(&sniff) {
                return Err(DirectProbeError::UnsupportedFormat(
                    "Response body does not start with an FLV header".to_owned(),
                ));
            }
            let is_live = Some(content_length.is_none());
            Ok(DirectStreamProbeResult {
                final_url: final_url.to_string(),
                format,
                is_live,
                content_type,
                content_length,
                suggested_name,
                variants: Vec::new(),
            })
        }
        ResolvedStreamFormat::Hls => {
            // Read the rest of the playlist up to the safety cap to parse live/VOD and variants.
            while sniff.len() < MAX_HLS_PROBE_BYTES {
                match body.next().await {
                    Some(Ok(chunk)) => {
                        let remaining = MAX_HLS_PROBE_BYTES.saturating_sub(sniff.len());
                        let take = chunk.len().min(remaining);
                        sniff.extend_from_slice(&chunk[..take]);
                        if take < chunk.len() {
                            break;
                        }
                    }
                    Some(Err(err)) => {
                        return Err(DirectProbeError::Network(err.without_url().to_string()));
                    }
                    None => break,
                }
            }

            if !looks_like_hls(&sniff) {
                return Err(DirectProbeError::UnsupportedFormat(
                    "Response body does not start with #EXTM3U".to_owned(),
                ));
            }

            let playlist = parse_playlist(&sniff).map_err(|err| {
                DirectProbeError::UnsupportedFormat(format!("Invalid HLS playlist: {err}"))
            })?;
            let mut is_live = None;
            let mut variants = Vec::new();
            match playlist {
                Playlist::MediaPlaylist(media) => {
                    let is_vod =
                        media.end_list || media.playlist_type == Some(MediaPlaylistType::Vod);
                    is_live = Some(!is_vod);
                }
                Playlist::MasterPlaylist(master) => {
                    for variant in master.variants {
                        if variant.is_i_frame {
                            continue;
                        }
                        let Ok(resolved_url) = final_url.join(variant.uri.trim()) else {
                            continue;
                        };
                        if !matches!(resolved_url.scheme(), "http" | "https") {
                            continue;
                        }
                        variants.push(DirectHlsVariant {
                            url: resolved_url.to_string(),
                            bandwidth: variant.bandwidth,
                            resolution: variant
                                .resolution
                                .map(|r| format!("{}x{}", r.width, r.height)),
                            codecs: variant.codecs,
                            frame_rate: variant.frame_rate,
                        });
                    }
                    variants.sort_by_key(|variant| std::cmp::Reverse(variant.bandwidth));
                }
            }

            Ok(DirectStreamProbeResult {
                final_url: final_url.to_string(),
                format,
                is_live,
                content_type,
                content_length,
                suggested_name,
                variants,
            })
        }
    }
}
