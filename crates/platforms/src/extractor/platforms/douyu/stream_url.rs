use std::time::Duration;

use rand::seq::SliceRandom;
use reqwest::{
    Client,
    header::{self, HeaderValue},
};
use serde::Deserialize;
use tracing::{debug, warn};
use url::{Url, form_urlencoded};

use crate::extractor::{default::DEFAULT_UA, error::ExtractorError};

const DOUYU_HUOS_DOMAIN: &str = "openflv-huos.douyucdn2.cn";
const DOUYU_P2P_DOMAIN_TCT: &str = "hdltctwk.douyucdn.cn";
const DOUYU_P2PSDK_APIS: [&str; 2] = ["https://sdkapiv4.douyucdn.cn", "https://sdkapi.douyucdn.cn"];
const TXSECRET_TIMEOUT: Duration = Duration::from_secs(10);

/// Wangsu limits a single FLV connection using the **last** `expire` query
/// parameter (`expire=300` drops after 5 minutes), while `wsAuth` verifies
/// only the **first**. Preserving the original parameter and appending
/// `&expire=0` passes validation without timed disconnects; [`apply_ws_expire_override`]
/// returns the original URL so callers populate
/// [`crate::media::StreamInfo::fallback_urls`] for automatic failover on HTTP 403.
const WS_EXPIRE_OVERRIDE: &str = "&expire=0";

pub(super) struct StreamUrlSource<'a> {
    pub is_mixed: bool,
    pub mixed_url: &'a str,
    pub mixed_live: &'a str,
    pub player_1: Option<&'a str>,
    pub rtmp_url: &'a str,
    pub rtmp_live: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SelectedStreamUrl {
    pub url: String,
    pub is_hevc: bool,
    pub is_mixed: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct XP2PTxSecret {
    #[serde(rename = "xp2p_txSecret")]
    pub tx_secret: String,
    #[serde(rename = "xp2p_txTime")]
    pub tx_time: String,
}

/// Selects the playable stream URL from a Douyu Web or App playback payload.
///
/// Priority:
/// 1. Mixed/PK stream (`is_mixed` with non-empty `mixed_url`/`mixed_live`), unless audio-only.
/// 2. HEVC stream (`player_1`) when HEVC is requested and not audio-only.
/// 3. Standard `rtmp_url` + `rtmp_live` stream.
pub(super) fn select_stream_url(
    source: StreamUrlSource<'_>,
    want_hevc: bool,
    only_audio: bool,
) -> Result<SelectedStreamUrl, ExtractorError> {
    if !only_audio && source.is_mixed {
        let base = source.mixed_url.trim().trim_end_matches('/');
        let live = source.mixed_live.trim().trim_start_matches('/');
        if !base.is_empty() && !live.is_empty() {
            debug!("Using Douyu mixed stream URL");
            return Ok(SelectedStreamUrl {
                url: format!("{base}/{live}"),
                is_hevc: false,
                is_mixed: true,
            });
        }
    }

    if want_hevc
        && !only_audio
        && let Some(hevc_url) = source.player_1.map(str::trim).filter(|url| !url.is_empty())
    {
        debug!("Using Douyu HEVC stream URL (player_1)");
        return Ok(SelectedStreamUrl {
            url: hevc_url.to_owned(),
            is_hevc: true,
            is_mixed: false,
        });
    }

    let rtmp_url = source.rtmp_url.trim().trim_end_matches('/');
    let rtmp_live = source.rtmp_live.trim().trim_start_matches('/');
    if rtmp_url.is_empty() || rtmp_live.is_empty() {
        return Err(ExtractorError::ValidationError(
            "Douyu playback response has no playable URL".into(),
        ));
    }

    Ok(SelectedStreamUrl {
        url: format!("{rtmp_url}/{rtmp_live}"),
        is_hevc: false,
        is_mixed: false,
    })
}

pub(super) fn validate_stream_url(url: &str) -> Result<Url, ExtractorError> {
    let parsed = Url::parse(url)
        .map_err(|_| ExtractorError::ValidationError("Invalid Douyu stream URL".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(ExtractorError::ValidationError(
            "Unsupported Douyu stream URL".into(),
        ));
    }
    Ok(parsed)
}

pub(super) fn is_hs_cdn(cdn: &str) -> bool {
    cdn.eq_ignore_ascii_case("hs") || cdn.eq_ignore_ascii_case("hs-h5")
}

pub(super) fn parse_huos_source(
    input: &str,
) -> Result<(String, Vec<(String, String)>), ExtractorError> {
    let parsed = Url::parse(input)
        .map_err(|_| ExtractorError::ValidationError("Invalid Douyu huos source URL".into()))?;
    let stream_name = parsed
        .path()
        .rsplit('/')
        .find(|part| !part.is_empty())
        .ok_or_else(|| {
            ExtractorError::ValidationError("Douyu huos source URL missing stream ID".into())
        })?;
    if stream_name.to_ascii_lowercase().ends_with(".m3u8") {
        return Err(ExtractorError::ValidationError(
            "Cannot rewrite HLS playlist URL to Douyu huos FLV proxy".into(),
        ));
    }
    let stream_id = stream_name
        .split_once('.')
        .map(|(stream_id, _)| stream_id)
        .unwrap_or(stream_name);
    if stream_id.is_empty() {
        return Err(ExtractorError::ValidationError(
            "Douyu huos source URL has empty stream ID".into(),
        ));
    }
    let params = parsed
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    Ok((stream_id.to_owned(), params))
}

pub(super) fn build_huos_url(
    stream_id: &str,
    params: &[(String, String)],
    tx_secret: &XP2PTxSecret,
) -> String {
    let mut next_params = Vec::with_capacity(params.len() + 4);
    let mut has_fcdn = false;

    for (key, value) in params {
        if matches!(key.as_str(), "txSecret" | "txTime" | "domain") {
            continue;
        }
        if key == "fcdn" {
            if !has_fcdn {
                next_params.push((key.clone(), "hs".to_owned()));
                has_fcdn = true;
            }
            continue;
        }
        next_params.push((key.clone(), value.clone()));
    }

    if !has_fcdn {
        next_params.push(("fcdn".to_owned(), "hs".to_owned()));
    }
    next_params.push(("txSecret".to_owned(), tx_secret.tx_secret.clone()));
    next_params.push(("txTime".to_owned(), tx_secret.tx_time.clone()));
    next_params.push(("domain".to_owned(), DOUYU_P2P_DOMAIN_TCT.to_owned()));

    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (key, value) in next_params {
        serializer.append_pair(&key, &value);
    }
    let query = serializer.finish();

    format!("http://{DOUYU_HUOS_DOMAIN}/live/{stream_id}.xs?{query}")
}

pub(super) async fn fetch_txsecret_from(
    client: &Client,
    apis: &[&str],
    stream_id: &str,
    cookie_header: &HeaderValue,
) -> Result<XP2PTxSecret, ExtractorError> {
    let mut shuffled: Vec<&str> = apis.to_vec();
    shuffled.shuffle(&mut rand::rng());

    let mut last_error = None;
    for api in shuffled {
        match request_txsecret(client, api, stream_id, cookie_header).await {
            Ok(secret) => return Ok(secret),
            Err(err) => {
                debug!(
                    api,
                    error = %err,
                    "Douyu txSecret request failed; trying next P2P SDK endpoint"
                );
                last_error = Some(err);
            }
        }
    }

    Err(last_error.unwrap_or_else(|| {
        ExtractorError::ValidationError("Failed to fetch Douyu txSecret".into())
    }))
}

async fn request_txsecret(
    client: &Client,
    api: &str,
    stream_id: &str,
    cookie_header: &HeaderValue,
) -> Result<XP2PTxSecret, ExtractorError> {
    let response = client
        .get(format!("{api}/p2p/get_txsecret"))
        .query(&[("lid", stream_id)])
        .header(header::USER_AGENT, DEFAULT_UA)
        .header(header::COOKIE, cookie_header.clone())
        .timeout(TXSECRET_TIMEOUT)
        .send()
        .await
        .map_err(|err| ExtractorError::HttpError(err.without_url()))?;
    let response = ExtractorError::check_response(response).map_err(|err| match err {
        ExtractorError::HttpError(http_err) => ExtractorError::HttpError(http_err.without_url()),
        other => other,
    })?;
    let tx_secret: XP2PTxSecret = response
        .json()
        .await
        .map_err(|err| ExtractorError::HttpError(err.without_url()))?;

    if tx_secret.tx_secret.is_empty() || tx_secret.tx_time.is_empty() {
        return Err(ExtractorError::ValidationError(
            "Douyu P2P SDK returned empty txSecret".into(),
        ));
    }

    Ok(tx_secret)
}

pub(super) async fn maybe_build_huos_url(
    client: &Client,
    raw_stream_url: String,
    cookie_header: &HeaderValue,
) -> (String, bool) {
    match build_huos_url_from_api(client, &DOUYU_P2PSDK_APIS, &raw_stream_url, cookie_header).await
    {
        Ok(huos_url) => (huos_url, true),
        Err(err) => {
            warn!(
                error = %err,
                "Failed to build Douyu huos URL; falling back to original stream URL"
            );
            (raw_stream_url, false)
        }
    }
}

async fn build_huos_url_from_api(
    client: &Client,
    apis: &[&str],
    raw_stream_url: &str,
    cookie_header: &HeaderValue,
) -> Result<String, ExtractorError> {
    let (stream_id, params) = parse_huos_source(raw_stream_url)?;
    let tx_secret = fetch_txsecret_from(client, apis, &stream_id, cookie_header).await?;
    Ok(build_huos_url(&stream_id, &params, &tx_secret))
}

/// Wangsu stream URL: host starts with `ws` under `douyucdn*.cn`, or query carries `fcdn=ws`.
/// Matches the resolved URL rather than `rtmp_cdn` because huos rewriting turns `ws-h5` into
/// `openflv-huos.douyucdn2.cn` with `fcdn=hs`.
fn is_wangsu_stream(url: &Url) -> bool {
    let ws_host = url.host_str().is_some_and(|host| {
        host.starts_with("ws")
            && (host.ends_with(".douyucdn.cn") || host.ends_with(".douyucdn2.cn"))
    });
    ws_host
        || url
            .query_pairs()
            .any(|(key, value)| key == "fcdn" && value == "ws")
}

/// Returns `true` when `url` is a non-HLS Wangsu stream carrying a single
/// positive integer `expire` parameter and no URL fragment.
pub(super) fn ws_expire_needs_override(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if parsed.fragment().is_some() || parsed.path().to_ascii_lowercase().ends_with(".m3u8") {
        return false;
    }
    if !is_wangsu_stream(&parsed) {
        return false;
    }
    let mut expires = parsed.query_pairs().filter(|(key, _)| key == "expire");
    matches!(
        (expires.next(), expires.next()),
        (Some((_, value)), None) if value.parse::<u64>().is_ok_and(|secs| secs > 0)
    )
}

/// Appends `&expire=0` to eligible Wangsu FLV URLs and returns the original URL
/// as a fallback candidate so downloaders can retry cleanly if the CDN rejects
/// the override.
pub(super) fn apply_ws_expire_override(url: String) -> (String, Option<String>) {
    if ws_expire_needs_override(&url) {
        let overridden = format!("{url}{WS_EXPIRE_OVERRIDE}");
        (overridden, Some(url))
    } else {
        (url, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn build_huos_url_rewrites_fcdn_strips_old_secrets_and_adds_missing_fcdn() {
        let secret = XP2PTxSecret {
            tx_secret: "secret".to_owned(),
            tx_time: "time".to_owned(),
        };

        let (id, params) = parse_huos_source(
            "https://hw3.douyucdn2.cn/live/6925114rIDrEEuKo.flv?wsAuth=auth&fcdn=hw&isp=",
        )
        .unwrap();
        assert_eq!(
            build_huos_url(&id, &params, &secret),
            "http://openflv-huos.douyucdn2.cn/live/6925114rIDrEEuKo.xs?wsAuth=auth&fcdn=hs&isp=&txSecret=secret&txTime=time&domain=hdltctwk.douyucdn.cn"
        );

        let (id, params) = parse_huos_source(
            "https://hw3.douyucdn2.cn/live/abc.flv?fcdn=hw&fcdn=dup&txSecret=old&txTime=old&domain=old.example",
        )
        .unwrap();
        assert_eq!(
            build_huos_url(&id, &params, &secret),
            "http://openflv-huos.douyucdn2.cn/live/abc.xs?fcdn=hs&txSecret=secret&txTime=time&domain=hdltctwk.douyucdn.cn"
        );

        let (id, params) =
            parse_huos_source("https://hw3.douyucdn2.cn/live/abc.flv?token=value").unwrap();
        assert_eq!(
            build_huos_url(&id, &params, &secret),
            "http://openflv-huos.douyucdn2.cn/live/abc.xs?token=value&fcdn=hs&txSecret=secret&txTime=time&domain=hdltctwk.douyucdn.cn"
        );

        assert!(parse_huos_source("https://cdn.example/live/abc.m3u8?token=v").is_err());
    }

    const WS_URL: &str = "https://ws1a.douyucdn.cn/live/24422abc_4000.flv?wsAuth=a1&token=t1&logo=0&expire=300&did=d&origin=dy&fcdn=ws&fo=0&mix=0&isp=";

    #[test]
    fn ws_expire_override_returns_fallback_only_when_applicable() {
        let (overridden, fallback) = apply_ws_expire_override(WS_URL.to_owned());
        assert_eq!(overridden, format!("{WS_URL}&expire=0"));
        assert_eq!(fallback.as_deref(), Some(WS_URL));
        // Idempotent when already overridden.
        assert_eq!(
            apply_ws_expire_override(overridden.clone()),
            (overridden, None)
        );

        let by_fcdn = "https://cdn.example/live/a.flv?wsAuth=a&expire=300&fcdn=ws";
        assert_eq!(
            apply_ws_expire_override(by_fcdn.to_owned()),
            (format!("{by_fcdn}&expire=0"), Some(by_fcdn.to_owned()))
        );

        let expire_zero = WS_URL.replace("expire=300", "expire=0");
        assert_eq!(
            apply_ws_expire_override(expire_zero.clone()),
            (expire_zero, None)
        );

        for skipped in [
            "https://hw3.douyucdn2.cn/live/abc_4000.flv?wsAuth=a&token=t&expire=300&fcdn=hw",
            "http://openflv-huos.douyucdn2.cn/live/abc_4000.xs?wsAuth=a&expire=300&fcdn=hs&txSecret=s&txTime=t&domain=hdltctwk.douyucdn.cn",
            "https://tc-tct.douyucdn2.cn/dyliveflv1/abc_4000.flv?wsAuth=a&expire=300&fcdn=tct",
            "https://ws1a.douyucdn.cn/live/abc_4000.flv?wsAuth=a&token=t&fcdn=ws",
            "https://ws1a.douyucdn.cn/live/abc_4000.m3u8?wsAuth=a&expire=300&fcdn=ws",
            "https://ws1a.douyucdn.cn/live/abc_4000.flv?wsAuth=a&expire=&fcdn=ws",
            "https://ws1a.douyucdn.cn/live/abc_4000.flv?wsAuth=a&expire=abc&fcdn=ws",
            "https://ws1a.douyucdn.cn/live/abc_4000.flv?wsAuth=a&expire=300&fcdn=ws#frag",
        ] {
            assert_eq!(
                apply_ws_expire_override(skipped.to_owned()),
                (skipped.to_owned(), None)
            );
        }
    }

    async fn serve_txsecret_once(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            req
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn huos_txsecret_fetches_from_sdk_and_falls_back_across_endpoints() {
        let (bad_origin, bad_task) = serve_txsecret_once("503 Service Unavailable", "{}").await;
        let (good_origin, good_task) = serve_txsecret_once(
            "200 OK",
            r#"{"xp2p_txSecret":"sec123","xp2p_txTime":"67890abc"}"#,
        )
        .await;
        let cookie = HeaderValue::from_static("acf_did=0123456789abcdef0123456789abcdef");
        let client = crate::extractor::default::create_client_builder(None)
            .no_proxy()
            .build()
            .unwrap();

        let apis = [bad_origin.as_str(), good_origin.as_str()];
        let built = tokio::time::timeout(
            Duration::from_secs(5),
            build_huos_url_from_api(
                &client,
                &apis,
                "https://ws1a.douyucdn.cn/live/6925114rIDrEEuKo.flv?wsAuth=a&expire=300&fcdn=ws",
                &cookie,
            ),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(
            built,
            "http://openflv-huos.douyucdn2.cn/live/6925114rIDrEEuKo.xs?wsAuth=a&expire=300&fcdn=hs&txSecret=sec123&txTime=67890abc&domain=hdltctwk.douyucdn.cn"
        );
        // The huos URL no longer qualifies for Wangsu expire override.
        assert_eq!(apply_ws_expire_override(built.clone()), (built, None));

        let good_req = good_task.await.unwrap();
        assert!(good_req.starts_with("GET /p2p/get_txsecret?lid=6925114rIDrEEuKo "));
        assert!(
            good_req
                .to_ascii_lowercase()
                .contains("cookie: acf_did=0123456789abcdef0123456789abcdef")
        );
        bad_task.abort();

        // HTTP failures strip the upstream URL (containing lid) from error output.
        let (err_origin, err_task) = serve_txsecret_once("403 Forbidden", "{}").await;
        let err = tokio::time::timeout(
            Duration::from_secs(5),
            fetch_txsecret_from(&client, &[err_origin.as_str()], "secretStreamId", &cookie),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(!err.to_string().contains("secretStreamId"), "{err}");
        let _ = err_task.await;
    }
}
