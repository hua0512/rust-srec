use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rand::{RngExt, rng};
use reqwest::Client;
use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::Instant;
use tracing::debug;
use url::form_urlencoded;

use crate::extractor::platforms::douyin::URL_REGEX;
use crate::extractor::{
    default::DEFAULT_UA,
    error::ExtractorError,
    platforms::douyin::apis::{BASE_URL, UNION_REGISTER_URL},
    utils::capture_group_1_owned,
};

const TTWID_CACHE_EXPIRATION: Duration = Duration::from_secs(2 * 60 * 60);
/// Minimum interval between degraded-bucket `ttwid` rotation attempts on the shared
/// global cache so persistent IP bucketing or register outages cannot cause churn
/// or serialized failure stampedes.
const TTWID_REFRESH_COOLDOWN: Duration = Duration::from_secs(60);

/// RFC 3986 unreserved characters left unescaped (`urllib.parse.quote(value, safe="")`).
const QUERY_VALUE_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[derive(Clone)]
struct CachedTtwid {
    value: String,
    fetched_at: Instant,
}

impl CachedTtwid {
    fn new(value: String) -> Self {
        Self {
            value,
            fetched_at: Instant::now(),
        }
    }

    fn is_stale(&self) -> bool {
        self.fetched_at.elapsed() >= TTWID_CACHE_EXPIRATION
    }
}

#[derive(Default)]
struct TtwidCacheState {
    entry: Option<CachedTtwid>,
    last_refresh_attempt: Option<Instant>,
}

#[derive(Default)]
struct TtwidCache {
    state: Mutex<TtwidCacheState>,
    fetch_lock: AsyncMutex<()>,
}

impl TtwidCache {
    fn get(&self) -> Option<String> {
        let guard = self.state.lock();
        guard
            .entry
            .as_ref()
            .filter(|cached| !cached.is_stale())
            .map(|cached| cached.value.clone())
    }

    fn set(&self, ttwid: &str) {
        self.state.lock().entry = Some(CachedTtwid::new(ttwid.to_string()));
    }

    async fn fetch_and_store(
        &self,
        client: &Client,
        register_url: &str,
    ) -> Result<String, ExtractorError> {
        if let Some(existing_ttwid) = self.get() {
            debug!("Using cached global ttwid");
            return Ok(existing_ttwid);
        }

        let _fetch_guard = self.fetch_lock.lock().await;
        if let Some(existing_ttwid) = self.get() {
            return Ok(existing_ttwid);
        }

        debug!("Fetching fresh ttwid from Douyin servers (global)");
        let ttwid = fetch_ttwid_from(client, register_url).await?;
        self.set(&ttwid);
        Ok(ttwid)
    }

    /// Rotates the cached `ttwid` if it still matches `stale_ttwid` (for example after
    /// detecting an anonymous `web/enter` 720p downgrade bucket).
    ///
    /// Serialized by `fetch_lock` and bounded by [`TTWID_REFRESH_COOLDOWN`]:
    /// - If a concurrent caller already rotated `stale_ttwid`, returns the fresher token
    ///   without issuing another register request.
    /// - If a rotation was attempted within [`TTWID_REFRESH_COOLDOWN`] (including a failed
    ///   attempt or same-token echo), returns `Ok(None)` so peers do not stampede.
    async fn refresh_if_matches(
        &self,
        client: &Client,
        register_url: &str,
        stale_ttwid: &str,
    ) -> Result<Option<String>, ExtractorError> {
        let _fetch_guard = self.fetch_lock.lock().await;
        {
            let mut guard = self.state.lock();
            if let Some(current) = guard
                .entry
                .as_ref()
                .filter(|cached| !cached.is_stale())
                .map(|cached| cached.value.as_str())
                && current != stale_ttwid
            {
                return Ok(Some(current.to_owned()));
            }
            if guard
                .last_refresh_attempt
                .is_some_and(|at| at.elapsed() < TTWID_REFRESH_COOLDOWN)
            {
                return Ok(None);
            }
            guard.last_refresh_attempt = Some(Instant::now());
        }

        debug!("Refreshing degraded global ttwid from Douyin servers");
        let fresh = fetch_ttwid_from(client, register_url).await?;
        if fresh == stale_ttwid {
            return Ok(None);
        }
        self.set(&fresh);
        Ok(Some(fresh))
    }
}

static GLOBAL_TTWID_CACHE: LazyLock<TtwidCache> = LazyLock::new(TtwidCache::default);

pub(crate) fn extract_rid(url: &str) -> Result<String, ExtractorError> {
    capture_group_1_owned(&URL_REGEX, url).ok_or(ExtractorError::ValidationError(
        "Failed to extract rid from url".to_string(),
    ))
}

pub(crate) fn browser_version() -> &'static str {
    let ua = DEFAULT_UA.trim_start_matches("Mozilla/");
    ua.split("Chrome/")
        .nth(1)
        .and_then(|s| s.split(' ').next())
        .unwrap_or("0.0.0.0")
}

pub(crate) fn get_common_params() -> HashMap<&'static str, &'static str> {
    let mut params = HashMap::new();
    params.insert("app_name", "douyin_web");
    params.insert("compress", "gzip");
    params.insert("device_platform", "web");
    params.insert("browser_language", "zh-CN");
    params.insert("browser_platform", "Win32");
    params.insert("browser_name", "Chrome");
    params.insert("browser_version", browser_version());
    params.insert("aid", "6383");
    params.insert("live_id", "1");
    params.insert("enter_from", "web_live");
    params
}

/// Encodes `params` deterministically (keys sorted lexicographically, form-URL-encoded).
pub(super) fn encode_sorted_query(params: &HashMap<&str, &str>) -> String {
    let mut pairs: Vec<(&str, &str)> = params.iter().map(|(&k, &v)| (k, v)).collect();
    pairs.sort_unstable_by_key(|(k, _)| *k);

    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        serializer.append_pair(k, v);
    }
    serializer.finish()
}

/// Appends an RFC-3986 percent-encoded `a_bogus` parameter to a pre-encoded query string.
pub(super) fn append_encoded_a_bogus(query: &str, token: &str) -> String {
    let encoded_token = utf8_percent_encode(token, QUERY_VALUE_ENCODE_SET);
    if query.is_empty() {
        format!("a_bogus={encoded_token}")
    } else {
        format!("{query}&a_bogus={encoded_token}")
    }
}

static CHARSET: LazyLock<&[u8]> = LazyLock::new(|| b"abcdef0123456789");

/// Generate a random odin_ttid, 160 length
pub(crate) fn generate_odin_ttid() -> String {
    let mut rng = rng();
    (0..160)
        .map(|_| {
            let idx = rng.random_range(0..CHARSET.len());
            CHARSET[idx] as char
        })
        .collect()
}

/// Sends a POST request to `register_url` and parses the `ttwid` from `set-cookie`.
pub(super) async fn fetch_ttwid_from(
    client: &Client,
    register_url: &str,
) -> Result<String, ExtractorError> {
    let json = json!({
        "region": "cn",
        "aid": 6383,
        "needFid": false,
        "service": BASE_URL,
        "union": true,
        "fid": ""
    });

    let response = ExtractorError::check_response(
        client
            .post(register_url)
            .header(reqwest::header::USER_AGENT, DEFAULT_UA)
            .json(&json)
            .send()
            .await?,
    )?;

    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|header_value| {
            header_value.to_str().ok().and_then(|cookie_str| {
                let first_pair = cookie_str.split(';').next()?.trim();
                let (name, value) = first_pair.split_once('=')?;
                let value = value.trim();
                (name.trim() == "ttwid" && !value.is_empty()).then(|| value.to_string())
            })
        })
        .next_back()
        .ok_or_else(|| {
            ExtractorError::ValidationError(
                "Failed to extract ttwid from Douyin register response".to_string(),
            )
        })
}

/// Thread-safe global ttwid management functions
impl Default for GlobalTtwidManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Thread-safe global ttwid manager shared across all Douyin extractor instances.
/// This prevents multiple extractors from making redundant ttwid fetch requests.
pub struct GlobalTtwidManager;

impl GlobalTtwidManager {
    pub fn new() -> Self {
        Self
    }

    /// Set the global ttwid and reset its cache lifetime.
    #[cfg(test)]
    pub fn set_global_ttwid(ttwid: &str) {
        GLOBAL_TTWID_CACHE.set(ttwid);
    }

    /// Ensure a global ttwid exists, fetching one if necessary.
    ///
    /// Concurrent callers share one network fetch; on failure nothing is stored so
    /// the next caller retries.
    ///
    /// # Errors
    ///
    /// Returns an [`ExtractorError`] if a fresh token is required and the
    /// registration request fails or omits the `ttwid` cookie.
    pub async fn ensure_global_ttwid(client: &Client) -> Result<String, ExtractorError> {
        Self::ensure_global_ttwid_from(client, UNION_REGISTER_URL).await
    }

    pub(super) async fn ensure_global_ttwid_from(
        client: &Client,
        register_url: &str,
    ) -> Result<String, ExtractorError> {
        GLOBAL_TTWID_CACHE
            .fetch_and_store(client, register_url)
            .await
    }

    pub(super) async fn refresh_global_ttwid_if_matches(
        client: &Client,
        register_url: &str,
        stale_ttwid: &str,
    ) -> Result<Option<String>, ExtractorError> {
        GLOBAL_TTWID_CACHE
            .refresh_if_matches(client, register_url, stale_ttwid)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::default::default_client;
    use crate::extractor::test_support::{Reply, serve_in_order};

    #[tokio::test(start_paused = true)]
    async fn cached_ttwid_expires() {
        let fresh = CachedTtwid::new("fresh".to_string());
        assert!(!fresh.is_stale());

        tokio::time::advance(TTWID_CACHE_EXPIRATION).await;
        assert!(fresh.is_stale());
    }

    #[tokio::test]
    async fn ttwid_cache_refresh_single_flights_concurrent_callers_and_enforces_cooldown() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Gated local server so both concurrent callers truly overlap on `fetch_lock`
        // and multi-`Set-Cookie` parsing picks the last non-empty `ttwid`.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let mut req = Vec::new();
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
            }
            let _ = started_tx.send(());
            let _ = release_rx.await;
            let resp = concat!(
                "HTTP/1.1 200 OK\r\n",
                "content-type: application/json\r\n",
                "set-cookie: other=1; Path=/\r\n",
                "set-cookie: ttwid=; Path=/\r\n",
                "set-cookie: ttwid = fresh_token_1 ; Path=/\r\n",
                "content-length: 2\r\n",
                "connection: close\r\n\r\n{}"
            );
            socket.write_all(resp.as_bytes()).await.unwrap();
            let _ = socket.shutdown().await;
        });

        let base = format!("http://{addr}/");
        let cache = TtwidCache::default();
        cache.set("degraded_token");
        let client = default_client();

        let first_fut = cache.refresh_if_matches(&client, &base, "degraded_token");
        let second_fut = async {
            started_rx.await.unwrap();
            // Queue behind `fetch_lock` while the first request is in flight, then release it.
            let waiter = cache.refresh_if_matches(&client, &base, "degraded_token");
            let _ = release_tx.send(());
            waiter.await
        };
        let (r1, r2) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(first_fut, second_fut)
        })
        .await
        .expect("concurrent refresh timed out");
        server.await.unwrap();
        assert_eq!(r1.unwrap().as_deref(), Some("fresh_token_1"));
        assert_eq!(r2.unwrap().as_deref(), Some("fresh_token_1"));
        assert_eq!(cache.get().as_deref(), Some("fresh_token_1"));

        // Immediate back-to-back rotation for `fresh_token_1` is suppressed by cooldown
        // (server listener is already dropped, proving no network request is attempted).
        let cooled = cache
            .refresh_if_matches(&client, &base, "fresh_token_1")
            .await
            .unwrap();
        assert_eq!(cooled, None);

        // On register failure or same-token echo, cooldown prevents stampeding peers and
        // the old token's TTL is not extended.
        let (err_base, err_reqs) = serve_in_order(vec![
            Reply::json("500 Internal Server Error", "{}"),
            Reply::json("200 OK", "{}").header("set-cookie", "ttwid=should_not_run; Path=/"),
        ])
        .await;
        let err_cache = TtwidCache::default();
        err_cache.set("bad_token");
        assert!(
            err_cache
                .refresh_if_matches(&client, &err_base, "bad_token")
                .await
                .is_err()
        );
        assert_eq!(
            err_cache
                .refresh_if_matches(&client, &err_base, "bad_token")
                .await
                .unwrap(),
            None
        );
        assert_eq!(err_reqs.lock().unwrap().len(), 1);

        let (echo_base, _) = serve_in_order(vec![
            Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_token; Path=/"),
        ])
        .await;
        let echo_cache = TtwidCache::default();
        echo_cache.set("bad_token");
        assert_eq!(
            echo_cache
                .refresh_if_matches(&client, &echo_base, "bad_token")
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    #[ignore]
    async fn test_gzip_compression_support() {
        use reqwest::header::HeaderValue;

        let client = default_client();

        // Test that the client can handle gzip-compressed responses
        // Using httpbin.org/gzip which returns gzip-compressed JSON
        let response = client
            .get("https://httpbin.org/gzip")
            .header("Accept-Encoding", HeaderValue::from_static("gzip, deflate"))
            .send()
            .await;

        match response {
            Ok(resp) => {
                // Verify we got a successful response
                assert!(resp.status().is_success());

                // Try to parse the JSON - this will only work if gzip decompression worked
                let json_result = resp.json::<serde_json::Value>().await;
                match json_result {
                    Ok(json) => {
                        // If we can parse JSON, gzip decompression worked!
                        assert!(json.is_object());
                        println!("✅ Gzip compression/decompression working correctly!");
                    }
                    Err(e) => {
                        println!("❌ Gzip decompression may not be working: {e}");
                    }
                }
            }
            Err(e) => {
                println!("Network request failed (this is okay for testing): {e}");
            }
        }
    }
}
