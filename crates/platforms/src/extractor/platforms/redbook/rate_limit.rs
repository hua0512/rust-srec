use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;
use reqwest::{Client, Response, StatusCode};
use rustc_hash::FxHashMap;
use tokio::time::Instant;
use tracing::warn;

use crate::extractor::default::create_client_builder;
use crate::extractor::error::{ExtractorError, parse_retry_after};
use crate::proxy::ProxyTarget;

const MAX_COOLDOWN: Duration = Duration::from_secs(15 * 60);
const MAX_RATE_LIMIT_ENTRIES: usize = 256;
const SHORT_LINK_CLIENT_CACHE_CAPACITY: usize = 16;
const SHORT_LINK_TARGET_CACHE_CAPACITY: usize = 2048;
const SHORT_LINK_TARGET_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Distinct RedBook upstream endpoints with independent pacing and cooldown state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RedBookEndpoint {
    ShortLinkResolve,
    H5RoomInfo,
    WebGuestActivate,
    WebCelestialLt,
    WebRoomInfo,
    BatchSessionInit,
    BatchStatus,
}

impl RedBookEndpoint {
    pub const fn min_interval(self) -> Duration {
        match self {
            Self::ShortLinkResolve => Duration::from_millis(500),
            Self::H5RoomInfo | Self::WebRoomInfo | Self::WebCelestialLt => {
                Duration::from_millis(1000)
            }
            Self::WebGuestActivate => Duration::from_millis(3000),
            Self::BatchSessionInit => Duration::from_millis(2000),
            Self::BatchStatus => Duration::from_millis(1500),
        }
    }

    const fn jitter_max_ms(self) -> u64 {
        match self {
            Self::ShortLinkResolve => 200,
            Self::H5RoomInfo | Self::WebRoomInfo | Self::WebCelestialLt => 300,
            Self::WebGuestActivate | Self::BatchSessionInit | Self::BatchStatus => 500,
        }
    }

    pub const fn max_wait(self) -> Duration {
        match self {
            Self::ShortLinkResolve
            | Self::H5RoomInfo
            | Self::WebGuestActivate
            | Self::WebCelestialLt
            | Self::WebRoomInfo => Duration::from_secs(15),
            Self::BatchSessionInit | Self::BatchStatus => Duration::from_secs(10),
        }
    }

    const fn base_cooldown(self) -> Duration {
        match self {
            Self::WebGuestActivate | Self::WebCelestialLt => Duration::from_secs(60),
            Self::ShortLinkResolve
            | Self::H5RoomInfo
            | Self::WebRoomInfo
            | Self::BatchSessionInit
            | Self::BatchStatus => Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone)]
struct EndpointState {
    next_slot_at: Instant,
    cooldown_until: Option<Instant>,
    consecutive_throttles: u32,
}

impl EndpointState {
    fn new(now: Instant) -> Self {
        Self {
            next_slot_at: now,
            cooldown_until: None,
            consecutive_throttles: 0,
        }
    }
}

/// Per-`(ProxyTarget, RedBookEndpoint)` pacer and upstream cooldown tracker.
///
/// Local pacing waits smoothly without holding a synchronous lock across
/// `.await`. Only genuine upstream throttles (HTTP 429/461/588 or an active
/// upstream `cooldown_until`) produce [`ExtractorError::RateLimited`].
pub struct RedBookRateLimiter {
    states: Mutex<FxHashMap<(ProxyTarget, RedBookEndpoint), EndpointState>>,
    jitter_enabled: bool,
    pacing_enabled: bool,
}

impl Default for RedBookRateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RedBookRateLimiter {
    pub fn new() -> Self {
        Self {
            states: Mutex::new(FxHashMap::default()),
            jitter_enabled: true,
            pacing_enabled: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_deterministic() -> Self {
        Self {
            states: Mutex::new(FxHashMap::default()),
            jitter_enabled: false,
            pacing_enabled: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_unpaced() -> Self {
        Self {
            states: Mutex::new(FxHashMap::default()),
            jitter_enabled: false,
            pacing_enabled: false,
        }
    }

    /// Waits for this endpoint's next pacing slot on `proxy`, or returns an
    /// error immediately when waiting would exceed `endpoint.max_wait()`.
    pub async fn acquire(
        &self,
        proxy: &ProxyTarget,
        endpoint: RedBookEndpoint,
    ) -> Result<(), ExtractorError> {
        let now = Instant::now();
        let scheduled = {
            let mut states = self.states.lock();
            if states.len() >= MAX_RATE_LIMIT_ENTRIES
                && !states.contains_key(&(proxy.clone(), endpoint))
            {
                evict_rate_limit_entries(&mut states, now);
            }
            let state = states
                .entry((proxy.clone(), endpoint))
                .or_insert_with(|| EndpointState::new(now));

            let active_cooldown = state.cooldown_until.filter(|until| *until > now);
            if let Some(until) = active_cooldown {
                let remaining = until.saturating_duration_since(now);
                if remaining > endpoint.max_wait() {
                    return Err(ExtractorError::RateLimited {
                        code: Some("cooldown".to_owned()),
                        retry_after: Some(remaining),
                    });
                }
            }

            let base = state.next_slot_at.max(now);
            let scheduled = active_cooldown.map_or(base, |until| base.max(until));
            let wait = scheduled.saturating_duration_since(now);
            if wait > endpoint.max_wait() {
                if active_cooldown.is_some() {
                    return Err(ExtractorError::RateLimited {
                        code: Some("cooldown".to_owned()),
                        retry_after: Some(wait),
                    });
                }
                return Err(ExtractorError::Other(format!(
                    "RedBook {endpoint:?} pacing queue wait ({wait:?}) exceeded budget"
                )));
            }

            let jitter = if self.jitter_enabled {
                Duration::from_millis(rand::random_range(0..=endpoint.jitter_max_ms()))
            } else {
                Duration::ZERO
            };
            let min_interval = if self.pacing_enabled {
                endpoint.min_interval()
            } else {
                Duration::ZERO
            };
            state.next_slot_at = scheduled + min_interval + jitter;
            scheduled
        };

        if scheduled > now {
            tokio::time::sleep_until(scheduled).await;
        }
        Ok(())
    }

    /// Clears consecutive throttle state after a normal upstream response.
    pub fn record_success(&self, proxy: &ProxyTarget, endpoint: RedBookEndpoint) {
        let now = Instant::now();
        let mut states = self.states.lock();
        if let Some(state) = states.get_mut(&(proxy.clone(), endpoint)) {
            state.consecutive_throttles = 0;
            if state.cooldown_until.is_some_and(|until| until <= now) {
                state.cooldown_until = None;
            }
        }
    }

    /// Records an upstream throttle on `(proxy, endpoint)` and returns a typed
    /// [`ExtractorError::RateLimited`] with the computed cooldown duration.
    pub fn record_throttle(
        &self,
        proxy: &ProxyTarget,
        endpoint: RedBookEndpoint,
        code: impl Into<String>,
        retry_after: Option<Duration>,
    ) -> ExtractorError {
        let now = Instant::now();
        let delay = {
            let mut states = self.states.lock();
            if states.len() >= MAX_RATE_LIMIT_ENTRIES
                && !states.contains_key(&(proxy.clone(), endpoint))
            {
                evict_rate_limit_entries(&mut states, now);
            }
            let state = states
                .entry((proxy.clone(), endpoint))
                .or_insert_with(|| EndpointState::new(now));
            state.consecutive_throttles = state.consecutive_throttles.saturating_add(1);
            let computed = match retry_after {
                Some(delay) => delay.min(MAX_COOLDOWN),
                None => {
                    let shift = state.consecutive_throttles.saturating_sub(1).min(5);
                    endpoint
                        .base_cooldown()
                        .saturating_mul(1u32 << shift)
                        .min(MAX_COOLDOWN)
                }
            };
            let until = now + computed;
            state.cooldown_until = Some(
                state
                    .cooldown_until
                    .map_or(until, |existing| existing.max(until)),
            );
            computed
        };

        ExtractorError::RateLimited {
            code: Some(code.into()),
            retry_after: Some(delay),
        }
    }

    /// Checks for Xiaohongshu HTTP throttling / degradation responses
    /// (`429`, `461`, `588`, or non-success `Retry-After`) and records route cooldown.
    pub fn check_http_throttle(
        &self,
        proxy: &ProxyTarget,
        endpoint: RedBookEndpoint,
        response: &Response,
    ) -> Result<(), ExtractorError> {
        let status = response.status();
        let retry_after_header = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| parse_retry_after(value, jiff::Timestamp::now()));
        let is_throttle_status = status == StatusCode::TOO_MANY_REQUESTS
            || status.as_u16() == 461
            || status.as_u16() == 588
            || (!status.is_success() && !status.is_redirection() && retry_after_header.is_some());
        if is_throttle_status {
            return Err(self.record_throttle(
                proxy,
                endpoint,
                status.as_u16().to_string(),
                retry_after_header,
            ));
        }
        Ok(())
    }
}

fn evict_rate_limit_entries(
    states: &mut FxHashMap<(ProxyTarget, RedBookEndpoint), EndpointState>,
    now: Instant,
) {
    states.retain(|_, state| {
        state.next_slot_at > now || state.cooldown_until.is_some_and(|until| until > now)
    });
    if states.len() >= MAX_RATE_LIMIT_ENTRIES
        && let Some(oldest_key) = states
            .iter()
            .min_by_key(|(_, state)| state.next_slot_at)
            .map(|(key, _)| key.clone())
    {
        states.remove(&oldest_key);
    }
}

static GLOBAL_RATE_LIMITER: LazyLock<RedBookRateLimiter> = LazyLock::new(RedBookRateLimiter::new);

/// Shared process-wide RedBook rate limiter, isolated by `(ProxyTarget, RedBookEndpoint)`.
pub fn global_rate_limiter() -> &'static RedBookRateLimiter {
    &GLOBAL_RATE_LIMITER
}

/// Cached redirect-disabled HTTP clients keyed by `ProxyTarget` so short-link
/// 3xx probes never download landing-page HTML and always stay on route.
static NO_REDIRECT_CLIENTS: LazyLock<Mutex<Vec<(ProxyTarget, Client)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

pub(super) fn no_redirect_client(proxy: &ProxyTarget) -> Result<Client, ExtractorError> {
    {
        let cache = NO_REDIRECT_CLIENTS.lock();
        if let Some((_, client)) = cache.iter().find(|(target, _)| target == proxy) {
            return Ok(client.clone());
        }
    }

    let mut builder = create_client_builder(None).redirect(reqwest::redirect::Policy::none());
    match proxy {
        ProxyTarget::Direct => {
            builder = builder.no_proxy();
        }
        ProxyTarget::Explicit(endpoint) => match endpoint.reqwest_proxy() {
            Ok(reqwest_proxy) => {
                builder = builder.proxy(reqwest_proxy);
            }
            Err(error) => {
                warn!(
                    proxy = %crate::proxy::redacted_url(&endpoint.url),
                    %error,
                    "Failed to configure RedBook short-link proxy; routing to unroutable proxy"
                );
                builder = builder.proxy(crate::proxy::unroutable_proxy());
            }
        },
        ProxyTarget::System => {}
    }

    let client = builder.build()?;
    let mut cache = NO_REDIRECT_CLIENTS.lock();
    if let Some((_, existing)) = cache.iter().find(|(target, _)| target == proxy) {
        return Ok(existing.clone());
    }
    if cache.len() >= SHORT_LINK_CLIENT_CACHE_CAPACITY {
        cache.remove(0);
    }
    cache.push((proxy.clone(), client.clone()));
    Ok(client)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ShortLinkTarget {
    pub(super) room_id: String,
    pub(super) host_id: Option<String>,
}

struct CachedShortLink {
    target: ShortLinkTarget,
    expires_at: Instant,
}

pub(super) struct ShortLinkCache {
    entries: Mutex<FxHashMap<String, CachedShortLink>>,
}

impl ShortLinkCache {
    pub(super) fn new() -> Self {
        Self {
            entries: Mutex::new(FxHashMap::default()),
        }
    }

    pub(super) fn get(&self, key: &str) -> Option<ShortLinkTarget> {
        let now = Instant::now();
        let mut entries = self.entries.lock();
        if let Some(entry) = entries.get(key) {
            if entry.expires_at > now {
                return Some(entry.target.clone());
            }
            entries.remove(key);
        }
        None
    }

    pub(super) fn insert(&self, key: String, target: ShortLinkTarget) {
        let now = Instant::now();
        let mut entries = self.entries.lock();
        if entries.len() >= SHORT_LINK_TARGET_CACHE_CAPACITY && !entries.contains_key(&key) {
            entries.retain(|_, entry| entry.expires_at > now);
            if entries.len() >= SHORT_LINK_TARGET_CACHE_CAPACITY
                && let Some(oldest) = entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires_at)
                    .map(|(k, _)| k.clone())
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(
            key,
            CachedShortLink {
                target,
                expires_at: now + SHORT_LINK_TARGET_TTL,
            },
        );
    }
}

static GLOBAL_SHORT_LINK_CACHE: LazyLock<ShortLinkCache> = LazyLock::new(ShortLinkCache::new);

pub(super) fn global_short_link_cache() -> &'static ShortLinkCache {
    &GLOBAL_SHORT_LINK_CACHE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::ProxyEndpoint;

    #[tokio::test(start_paused = true)]
    async fn spaces_requests_per_endpoint_and_isolates_proxy_routes() {
        let limiter = RedBookRateLimiter::new_deterministic();
        let direct = ProxyTarget::Direct;
        let explicit = ProxyTarget::Explicit(ProxyEndpoint {
            url: "http://127.0.0.1:8080".to_owned(),
            username: None,
            password: None,
        });

        let start = Instant::now();
        limiter
            .acquire(&direct, RedBookEndpoint::H5RoomInfo)
            .await
            .unwrap();
        assert_eq!(start.elapsed(), Duration::ZERO);

        // Same endpoint on another proxy route is not blocked by Direct.
        limiter
            .acquire(&explicit, RedBookEndpoint::H5RoomInfo)
            .await
            .unwrap();
        assert_eq!(start.elapsed(), Duration::ZERO);

        // Different endpoint on Direct is not blocked by H5RoomInfo.
        limiter
            .acquire(&direct, RedBookEndpoint::ShortLinkResolve)
            .await
            .unwrap();
        assert_eq!(start.elapsed(), Duration::ZERO);

        // Second H5RoomInfo on Direct waits for min_interval (1000ms).
        limiter
            .acquire(&direct, RedBookEndpoint::H5RoomInfo)
            .await
            .unwrap();
        assert_eq!(start.elapsed(), Duration::from_millis(1000));
    }

    #[tokio::test(start_paused = true)]
    async fn upstream_cooldown_returns_rate_limited_only_on_the_throttled_route() {
        let limiter = RedBookRateLimiter::new_deterministic();
        let direct = ProxyTarget::Direct;
        let system = ProxyTarget::System;

        let err = limiter.record_throttle(
            &direct,
            RedBookEndpoint::H5RoomInfo,
            "461",
            Some(Duration::from_secs(60)),
        );
        assert!(matches!(
            err,
            ExtractorError::RateLimited {
                code: Some(ref code),
                retry_after: Some(delay),
            } if code == "461" && delay == Duration::from_secs(60)
        ));

        // Direct fails fast with RateLimited instead of sleeping 60s.
        let fast_fail = limiter
            .acquire(&direct, RedBookEndpoint::H5RoomInfo)
            .await
            .unwrap_err();
        assert!(matches!(
            fast_fail,
            ExtractorError::RateLimited {
                retry_after: Some(delay),
                ..
            } if delay == Duration::from_secs(60)
        ));

        // Other route stays unaffected.
        limiter
            .acquire(&system, RedBookEndpoint::H5RoomInfo)
            .await
            .unwrap();

        // After cooldown elapses and a request succeeds, consecutive backoffs reset.
        tokio::time::advance(Duration::from_secs(60)).await;
        limiter
            .acquire(&direct, RedBookEndpoint::H5RoomInfo)
            .await
            .unwrap();
        limiter.record_success(&direct, RedBookEndpoint::H5RoomInfo);
        let next_throttle =
            limiter.record_throttle(&direct, RedBookEndpoint::H5RoomInfo, "461", None);
        assert!(matches!(
            next_throttle,
            ExtractorError::RateLimited {
                retry_after: Some(delay),
                ..
            } if delay == RedBookEndpoint::H5RoomInfo.base_cooldown()
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn local_pacing_overflow_without_upstream_cooldown_is_not_rate_limited() {
        let limiter = RedBookRateLimiter::new_deterministic();
        let proxy = ProxyTarget::Direct;
        // Fill local pacing queue beyond WebGuestActivate's 15s max_wait (3s per slot).
        let now = Instant::now();
        limiter.states.lock().insert(
            (proxy.clone(), RedBookEndpoint::WebGuestActivate),
            EndpointState {
                next_slot_at: now + Duration::from_secs(20),
                cooldown_until: None,
                consecutive_throttles: 0,
            },
        );

        let err = limiter
            .acquire(&proxy, RedBookEndpoint::WebGuestActivate)
            .await
            .unwrap_err();
        assert!(matches!(err, ExtractorError::Other(_)), "{err:?}");
    }
}
