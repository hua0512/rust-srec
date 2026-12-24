//! Anonymous BIGO batch live-status probing over Linkd.
//!
//! Uses a pooled guest Linkd session per [`ProxyTarget`] to batch up to
//! [`MAX_BATCH_STATUS_UIDS`] (500) BIGO numeric uids into one
//! `PCS_QueryUserLiveStatusReq` (`2517641`) frame. Pooling avoids repeatedly
//! hitting `getWebSocketLink`, which returns HTTP 412 after ~30 requests in
//! 30 seconds from one IP.
//!
//! For uids reported live, a best-effort `PCS_PullLiveRoomsViaUsersReq`
//! (`7305`) call on the same connection populates a short-TTL room metadata
//! cache so the follow-up [`super::Bigo`] extraction can attach viewer count,
//! stream start time, and room cover without extra round trips.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use parking_lot::Mutex;
use reqwest::Client;
use tracing::debug;

use super::builder::URL_REGEX;
use super::metadata::metadata_uid;
use super::native::linkd::{Linkd, LiveRoomInfo, MAX_BATCH_STATUS_UIDS, MAX_ROOM_INFO_UIDS};
use super::native::{NativeError, Route, ticket};
use crate::danmaku::DanmuProxy;
use crate::extractor::batch_status::{BatchPresence, BatchProbeOutput, BatchStatusProbe};
use crate::extractor::error::ExtractorError;
use crate::media::PlatformMetadata;
use crate::proxy::ProxyTarget;

/// BIGO's batch status probe, registered with the Bigo platform.
pub(crate) static BATCH_PROBE: BigoStatusProbe = BigoStatusProbe::production();

/// Maximum idle age before a pooled guest Linkd connection is discarded and
/// replaced proactively.
const POOL_IDLE_TTL: Duration = Duration::from_secs(90);
/// Maximum number of distinct [`ProxyTarget`] slots retained in the guest pool.
const MAX_POOLED_ROUTES: usize = 64;
/// How long `7305` `RoomInfo` metadata stays eligible to enrich
/// [`super::Bigo`] extractions.
const ROOM_CACHE_TTL: Duration = Duration::from_secs(60);
/// How long guest Linkd batch attempts skip a route after every candidate
/// Linkd address rejects login with `IpRestricted` (prepare-login result 10).
/// Kept local to the batch probe rather than pausing platform-wide HTTP
/// admission, since networks blocked on native Linkd may still reach the
/// public `getUserInfoStudio` profile API cleanly.
const IP_RESTRICTED_COOLDOWN: Duration = Duration::from_secs(5 * 60);
/// Maximum number of `(ProxyTarget, uid)` entries kept in the room metadata cache.
const MAX_CACHED_ROOMS: usize = 2048;

struct PooledGuest {
    linkd: Linkd,
    last_used: Instant,
}

#[derive(Default)]
struct PoolSlot {
    guest: Option<PooledGuest>,
    restricted_until: Option<Instant>,
}

struct PoolEntry {
    proxy: ProxyTarget,
    slot: Arc<tokio::sync::Mutex<PoolSlot>>,
    touched: Instant,
}

struct CachedRoom {
    info: LiveRoomInfo,
    stored_at: Instant,
}

static ROOM_INFO_CACHE: LazyLock<Mutex<HashMap<(ProxyTarget, u32), CachedRoom>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Returns cached `7305` room metadata for `(proxy, uid)` if it is fresh and
/// matches `room_id`.
pub(super) fn cached_room_info(
    proxy: &ProxyTarget,
    uid: u32,
    room_id: u64,
) -> Option<LiveRoomInfo> {
    let mut cache = ROOM_INFO_CACHE.lock();
    let key = (proxy.clone(), uid);
    let entry = cache.get(&key)?;
    if entry.stored_at.elapsed() >= ROOM_CACHE_TTL {
        cache.remove(&key);
        return None;
    }
    (entry.info.room_id == room_id).then(|| entry.info.clone())
}

/// Drops any cached `7305` room metadata for `(proxy, uid)` once the room has
/// gone offline.
pub(super) fn forget_cached_room_info(proxy: &ProxyTarget, uid: u32) {
    ROOM_INFO_CACHE.lock().remove(&(proxy.clone(), uid));
}

fn cache_room_infos(proxy: &ProxyTarget, rooms: HashMap<u32, LiveRoomInfo>) {
    if rooms.is_empty() {
        return;
    }
    let now = Instant::now();
    let mut cache = ROOM_INFO_CACHE.lock();
    cache.retain(|_, entry| entry.stored_at.elapsed() < ROOM_CACHE_TTL);
    for (uid, info) in rooms {
        let key = (proxy.clone(), uid);
        if !cache.contains_key(&key) && cache.len() >= MAX_CACHED_ROOMS {
            // Evict the oldest cached entry to keep memory bounded.
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, entry)| entry.stored_at)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest_key);
            }
        }
        cache.insert(
            key,
            CachedRoom {
                info,
                stored_at: now,
            },
        );
    }
}

/// Live status of BIGO streamers from one guest Linkd `2517641` request.
///
/// Keys are the streamer's numeric BIGO account uid in canonical decimal form,
/// learned from the streamer's verified [`PlatformMetadata`] after its first
/// profile check.
pub(crate) struct BigoStatusProbe {
    pool: Mutex<Vec<PoolEntry>>,
    ip_restricted_cooldown: Duration,
    #[cfg(test)]
    test_endpoints: Option<(String, std::net::SocketAddr)>,
}

impl BigoStatusProbe {
    const fn production() -> Self {
        Self {
            pool: Mutex::new(Vec::new()),
            ip_restricted_cooldown: IP_RESTRICTED_COOLDOWN,
            #[cfg(test)]
            test_endpoints: None,
        }
    }

    #[cfg(test)]
    fn with_test_endpoints(ticket_url: String, linkd_addr: std::net::SocketAddr) -> Self {
        Self {
            pool: Mutex::new(Vec::new()),
            ip_restricted_cooldown: IP_RESTRICTED_COOLDOWN,
            test_endpoints: Some((ticket_url, linkd_addr)),
        }
    }

    fn pool_slot(&self, proxy: &ProxyTarget) -> Arc<tokio::sync::Mutex<PoolSlot>> {
        let now = Instant::now();
        let mut entries = self.pool.lock();
        if let Some(entry) = entries.iter_mut().find(|entry| entry.proxy == *proxy) {
            entry.touched = now;
            return Arc::clone(&entry.slot);
        }
        if entries.len() >= MAX_POOLED_ROUTES {
            // Drop the stalest idle slot (no active caller holding an Arc clone).
            if let Some((idx, _)) = entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| Arc::strong_count(&entry.slot) == 1)
                .min_by_key(|(_, entry)| entry.touched)
            {
                entries.swap_remove(idx);
            }
        }
        let slot = Arc::new(tokio::sync::Mutex::new(PoolSlot::default()));
        entries.push(PoolEntry {
            proxy: proxy.clone(),
            slot: Arc::clone(&slot),
            touched: now,
        });
        slot
    }

    async fn open_guest_linkd_guarded(
        &self,
        route: &Route,
        slot: &mut PoolSlot,
    ) -> Result<Linkd, ExtractorError> {
        let now = Instant::now();
        if slot.restricted_until.is_some_and(|until| until > now) {
            return Err(ExtractorError::Other(
                "BIGO Linkd native login is restricted on this route; waiting before retrying"
                    .to_owned(),
            ));
        }
        match self.open_guest_linkd(route).await {
            Ok(linkd) => {
                slot.restricted_until = None;
                Ok(linkd)
            }
            Err(error @ (NativeError::IpRestricted | NativeError::LoginRestricted(_))) => {
                slot.restricted_until = Some(Instant::now() + self.ip_restricted_cooldown);
                Err(map_native_error(error))
            }
            Err(error) => Err(map_native_error(error)),
        }
    }

    async fn open_guest_linkd(&self, route: &Route) -> Result<Linkd, NativeError> {
        #[cfg(test)]
        if let Some((ticket_url, linkd_addr)) = &self.test_endpoints {
            let ticket = ticket::guest_from_url(route, ticket_url).await?;
            return Linkd::connect_to_addr(*linkd_addr, route, &ticket).await;
        }
        let ticket = ticket::guest(route).await?;
        Linkd::connect(route, &ticket).await
    }

    async fn query_with_pool(
        &self,
        route: &Route,
        proxy: &ProxyTarget,
        uids: &[u32],
    ) -> Result<super::native::linkd::BatchLiveStatus, ExtractorError> {
        let slot = self.pool_slot(proxy);
        let mut guard = slot.lock().await;

        let mut reused = false;
        let mut linkd = match guard.guest.take() {
            Some(pooled) if pooled.last_used.elapsed() < POOL_IDLE_TTL => {
                reused = true;
                pooled.linkd
            }
            _ => self.open_guest_linkd_guarded(route, &mut guard).await?,
        };

        let batch = match linkd.query_user_live_status(uids).await {
            Ok(batch) => batch,
            Err(error)
                if reused
                    && matches!(
                        error,
                        NativeError::Io(_)
                            | NativeError::Timeout(_)
                            | NativeError::Protocol(_)
                            | NativeError::Kicked(_)
                            | NativeError::LinkdOverloaded { .. }
                    ) =>
            {
                debug!(
                    %error,
                    "pooled BIGO guest Linkd connection failed; reconnecting once"
                );
                linkd = self.open_guest_linkd_guarded(route, &mut guard).await?;
                linkd
                    .query_user_live_status(uids)
                    .await
                    .map_err(map_native_error)?
            }
            Err(error) => return Err(map_native_error(error)),
        };

        let mut keep_connection = true;
        if batch.res_code == 0 {
            let live_uids: Vec<u32> = batch
                .statuses
                .iter()
                .filter_map(|(&uid, status)| status.is_live().then_some(uid))
                .collect();
            for chunk in live_uids.chunks(MAX_ROOM_INFO_UIDS) {
                match linkd.pull_live_rooms(chunk).await {
                    Ok(rooms) => cache_room_infos(proxy, rooms),
                    Err(error) => {
                        debug!(
                            count = chunk.len(),
                            %error,
                            "BIGO batch room info lookup failed; keeping live status result"
                        );
                        if matches!(
                            error,
                            NativeError::Io(_)
                                | NativeError::Timeout(_)
                                | NativeError::Protocol(_)
                                | NativeError::Kicked(_)
                                | NativeError::LinkdOverloaded { .. }
                        ) {
                            keep_connection = false;
                            break;
                        }
                        if matches!(error, NativeError::Rejected { .. }) {
                            break;
                        }
                    }
                }
            }
        }

        if keep_connection {
            guard.guest = Some(PooledGuest {
                linkd,
                last_used: Instant::now(),
            });
        }
        Ok(batch)
    }
}

#[async_trait]
impl BatchStatusProbe for BigoStatusProbe {
    fn max_keys(&self) -> usize {
        MAX_BATCH_STATUS_UIDS
    }

    fn key_for_url(&self, url: &str, metadata: Option<&PlatformMetadata>) -> Option<String> {
        if !URL_REGEX.is_match(url) {
            return None;
        }
        metadata_uid(metadata?).map(|uid| uid.to_string())
    }

    async fn probe(
        &self,
        client: &Client,
        keys: &[String],
    ) -> Result<HashMap<String, BatchPresence>, ExtractorError> {
        Ok(self
            .probe_with_hints(client, &ProxyTarget::System, keys)
            .await?
            .presence)
    }

    async fn probe_with_hints(
        &self,
        client: &Client,
        proxy: &ProxyTarget,
        keys: &[String],
    ) -> Result<BatchProbeOutput, ExtractorError> {
        let mut seen = HashSet::with_capacity(keys.len());
        let mut uids = Vec::with_capacity(keys.len());
        for key in keys {
            if let Ok(uid) = key.parse::<u32>()
                && uid != 0
                && seen.insert(uid)
            {
                uids.push(uid);
            }
        }
        if uids.is_empty() {
            return Ok(BatchProbeOutput::new(HashMap::new()));
        }
        if uids.len() > MAX_BATCH_STATUS_UIDS {
            return Err(ExtractorError::ValidationError(format!(
                "BIGO batch live status request of {} uids exceeds limit {MAX_BATCH_STATUS_UIDS}",
                uids.len()
            )));
        }

        let tunnel = danmu_proxy_for(proxy)?;
        let route = Route::new(client.clone(), tunnel);
        let batch = self.query_with_pool(&route, proxy, &uids).await?;
        if batch.res_code != 0 {
            return Err(ExtractorError::ValidationError(format!(
                "BIGO batch live status returned code {}",
                batch.res_code
            )));
        }

        let presence = keys
            .iter()
            .filter_map(|key| {
                let uid = key.parse::<u32>().ok().filter(|&uid| uid != 0)?;
                let status = batch.statuses.get(&uid)?;
                let state = if status.is_live() {
                    BatchPresence::Live
                } else if status.is_offline() {
                    BatchPresence::Offline
                } else {
                    return None;
                };
                Some((key.clone(), state))
            })
            .collect();
        Ok(BatchProbeOutput::new(presence))
    }
}

fn danmu_proxy_for(proxy: &ProxyTarget) -> Result<Option<DanmuProxy>, ExtractorError> {
    match proxy {
        ProxyTarget::Direct => Ok(None),
        ProxyTarget::Explicit(endpoint) => DanmuProxy::new(endpoint.clone())
            .map(Some)
            .map_err(|error| ExtractorError::Other(format!("invalid BIGO batch proxy: {error}"))),
        ProxyTarget::System => system_danmu_proxy(),
    }
}

/// Resolves standard proxy environment variables into a [`DanmuProxy`] so
/// Linkd TCP connections follow the same system proxy as `reqwest::Client`.
fn system_danmu_proxy() -> Result<Option<DanmuProxy>, ExtractorError> {
    let raw = [
        "https_proxy",
        "HTTPS_PROXY",
        "all_proxy",
        "ALL_PROXY",
        "http_proxy",
        "HTTP_PROXY",
    ]
    .into_iter()
    .find_map(|name| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    });
    let Some(raw) = raw else {
        return Ok(None);
    };
    let url = if raw.contains("://") {
        raw
    } else {
        format!("http://{raw}")
    };
    let no_proxy = ["no_proxy", "NO_PROXY"].into_iter().find_map(|name| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    });
    DanmuProxy::parse(&url)
        .map(|proxy| Some(proxy.with_no_proxy(no_proxy)))
        .map_err(|error| {
            ExtractorError::Other(format!("invalid system proxy for BIGO batch: {error}"))
        })
}

fn map_native_error(error: NativeError) -> ExtractorError {
    match error {
        // `ticket.rs` classifies HTTP 403, 412, and 429 from `getWebSocketLink`
        // as `TicketRefused`; all three indicate WAF/IP throttling on
        // `ta.bigo.tv` and should trigger platform admission backoff.
        NativeError::TicketRefused(status) => ExtractorError::RateLimited {
            code: Some(status.as_u16().to_string()),
            retry_after: None,
        },
        NativeError::Http(error) => ExtractorError::HttpError(error.without_url()),
        NativeError::Protocol(message) => ExtractorError::ValidationError(message),
        NativeError::Rejected { request, result } => ExtractorError::ValidationError(format!(
            "BIGO rejected batch {request} (result {result})"
        )),
        other => ExtractorError::Other(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use bytes::{Buf, BufMut};

    use super::*;
    use crate::extractor::default::default_client;
    use crate::extractor::platform_extractor::PlatformExtractor;
    use crate::extractor::platforms::bigo::Bigo;
    use crate::extractor::platforms::bigo::native::linkd::test_server::{
        spawn_fake_linkd, spawn_fake_linkd_with_prepare_result,
    };
    use crate::extractor::test_support::{serve_in_order, serve_once};
    use crate::proxy::ProxyEndpoint;

    const QUERY_USER_LIVE_STATUS: u32 = 2_517_641;
    const QUERY_USER_LIVE_STATUS_ANSWER: u32 = 2_517_897;
    const PULL_LIVE_ROOMS: u32 = 7_305;
    const PULL_LIVE_ROOMS_ANSWER: u32 = 7_561;
    const STATUS_OK: u16 = 200;

    const GUEST_TICKET_JSON: &str = r#"{
        "code": 0,
        "data": {
            "userId": "10000001",
            "userName": "guest",
            "uidToken": "QUJD###VER2"
        }
    }"#;

    fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) {
        out.put_u16_le(bytes.len() as u16);
        out.put_slice(bytes);
    }

    fn status_answer(seq: u32, res_code: i32, entries: &[(u32, i32, Option<u64>)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.put_u32_le(seq);
        out.put_i32_le(res_code);
        out.put_i32_le(entries.len() as i32);
        for &(uid, status, room_id) in entries {
            out.put_u32_le(uid);
            out.put_i32_le(status);
            if let Some(room_id) = room_id {
                out.put_i32_le(2);
                put_blob(&mut out, b"room_id");
                put_blob(&mut out, room_id.to_string().as_bytes());
                put_blob(&mut out, b"owner_uid");
                put_blob(&mut out, uid.to_string().as_bytes());
            } else {
                out.put_i32_le(0);
            }
        }
        out
    }

    fn room_answer(self_uid: u32, seq: u32, rooms: &[(u32, u64, i32, i32, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.put_u32_le(self_uid);
        out.put_u32_le(seq);
        out.put_i8(0); // resCode
        out.put_i32_le(rooms.len() as i32);
        for &(uid, room_id, viewers, ts, cover) in rooms {
            out.put_u32_le(uid);
            out.put_i64_le(room_id as i64);
            out.put_u32_le(0); // sid
            out.put_u32_le(uid);
            put_blob(&mut out, b"");
            out.put_i32_le(viewers);
            out.put_i32_le(ts);
            out.put_u8(0);
            out.put_i32_le(0);
            out.put_i16_le(0);
            put_blob(&mut out, b"Batch Topic");
            out.put_i32_le(1);
            put_blob(&mut out, b"cover_l");
            put_blob(&mut out, cover.as_bytes());
        }
        out.put_i32_le(60); // appId
        out.put_i32_le(0); // map2
        out
    }

    #[test]
    fn key_for_url_requires_bigo_url_and_verified_bigo_uid_metadata() {
        let valid_meta = PlatformMetadata {
            platform: "bigo".to_owned(),
            schema_version: 1,
            data: serde_json::json!({ "uid": "829041923" }),
        };
        assert_eq!(
            BATCH_PROBE.key_for_url("https://www.bigo.tv/1059489332", Some(&valid_meta)),
            Some("829041923".to_owned())
        );
        assert_eq!(
            BATCH_PROBE.key_for_url("https://www.bigo.tv/1059489332", None),
            None
        );
        assert_eq!(
            BATCH_PROBE.key_for_url("https://www.twitch.tv/someone", Some(&valid_meta)),
            None
        );
        let wrong_platform = PlatformMetadata {
            platform: "twitch".to_owned(),
            ..valid_meta
        };
        assert_eq!(
            BATCH_PROBE.key_for_url("https://www.bigo.tv/1059489332", Some(&wrong_platform)),
            None
        );
    }

    #[tokio::test]
    async fn batches_status_reuses_guest_connection_and_enriches_bigo_extract() {
        let live_uid = 829_041_923u32;
        let offline_uid = 10_000u32;
        let room_id = 7_477_189_846_412_368_226u64;
        let started_ts = 1_798_124_883i32;
        let cover = "https://esx.bigo.sg/batch_cover_l.jpg";

        let status_calls = Arc::new(AtomicUsize::new(0));
        let room_calls = Arc::new(AtomicUsize::new(0));
        let sc = Arc::clone(&status_calls);
        let rc = Arc::clone(&room_calls);

        let linkd_addr = spawn_fake_linkd(move |frame| match frame.uri {
            QUERY_USER_LIVE_STATUS => {
                sc.fetch_add(1, Ordering::Relaxed);
                let mut body = &frame.body[..];
                let seq = body.try_get_u32_le().ok()?;
                Some((
                    QUERY_USER_LIVE_STATUS_ANSWER,
                    STATUS_OK,
                    status_answer(
                        seq,
                        0,
                        &[
                            (live_uid, 1, Some(room_id)),
                            (offline_uid, 0, None),
                            (999_999, 2, None), // unknown status -> omitted
                        ],
                    ),
                ))
            }
            PULL_LIVE_ROOMS => {
                rc.fetch_add(1, Ordering::Relaxed);
                let mut body = &frame.body[..];
                let self_uid = body.try_get_u32_le().ok()?;
                let seq = body.try_get_u32_le().ok()?;
                Some((
                    PULL_LIVE_ROOMS_ANSWER,
                    STATUS_OK,
                    room_answer(
                        self_uid,
                        seq,
                        &[(live_uid, room_id, 421, started_ts, cover)],
                    ),
                ))
            }
            _ => None,
        })
        .await;

        // Only ONE ticket response is served: the second probe must reuse the
        // pooled guest Linkd connection without requesting a second ticket.
        let (ticket_url, ticket_reqs) = serve_in_order(vec![("200 OK", GUEST_TICKET_JSON)]).await;
        let probe = BigoStatusProbe::with_test_endpoints(ticket_url, linkd_addr);
        let keys = vec![
            live_uid.to_string(),
            offline_uid.to_string(),
            "999999".to_owned(),
            "not_a_uid".to_owned(),
        ];

        let first = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &keys)
            .await
            .unwrap();
        assert_eq!(
            first.presence,
            HashMap::from([
                (live_uid.to_string(), BatchPresence::Live),
                (offline_uid.to_string(), BatchPresence::Offline),
            ])
        );

        let second = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &keys)
            .await
            .unwrap();
        assert_eq!(second.presence, first.presence);
        assert_eq!(ticket_reqs.lock().unwrap().len(), 1);
        assert_eq!(status_calls.load(Ordering::Relaxed), 2);
        assert_eq!(room_calls.load(Ordering::Relaxed), 2);

        // Cached 7305 metadata enriches Bigo::extract for the matching proxy & room_id,
        // and does not leak to a different ProxyTarget or mismatched room_id.
        let live_profile = format!(
            r#"{{"code":0,"msg":"success","data":{{"uid":{live_uid},"nickname":"Host","roomTopic":"Topic","alive":1,"ogImage":"https://esx.bigo.sg/avatar.jpg","aliOSUrl":"bigolive://livevideoshow?roomid={room_id}&uid={live_uid}&visitor=1"}}}}"#
        );
        let (presence_url, _) = serve_in_order(vec![("200 OK", live_profile)]).await;
        let mut bigo = Bigo::new(
            "https://www.bigo.tv/1059489332".to_owned(),
            default_client(),
            None,
            None,
        );
        bigo.set_proxy(ProxyTarget::Direct);
        bigo.set_presence_api_for_test(presence_url);
        let media = bigo.extract().await.unwrap();
        assert!(media.is_live);
        assert_eq!(media.viewer_count, Some(421));
        assert_eq!(
            media.live_start_time.map(|ts| ts.as_second()),
            Some(i64::from(started_ts))
        );
        assert_eq!(media.cover_url.as_deref(), Some(cover));

        // Mismatched room_id and different ProxyTarget do not receive the cached room.
        assert_eq!(
            cached_room_info(&ProxyTarget::Direct, live_uid, room_id + 1),
            None
        );
        let other_proxy = ProxyTarget::Explicit(ProxyEndpoint::from_url("http://127.0.0.1:49999"));
        assert_eq!(cached_room_info(&other_proxy, live_uid, room_id), None);
    }

    #[tokio::test]
    async fn reconnects_once_when_pooled_connection_closes_and_tolerates_room_info_failure() {
        let uid = 515_001u32;
        let room_id = 7_111_222_333_444u64;
        let query_count = Arc::new(AtomicUsize::new(0));
        let qc = Arc::clone(&query_count);

        let linkd_addr = spawn_fake_linkd(move |frame| match frame.uri {
            QUERY_USER_LIVE_STATUS => {
                let n = qc.fetch_add(1, Ordering::Relaxed);
                if n == 1 {
                    // Simulate server closing the idle pooled socket on the second probe.
                    return None;
                }
                let mut body = &frame.body[..];
                let seq = body.try_get_u32_le().ok()?;
                Some((
                    QUERY_USER_LIVE_STATUS_ANSWER,
                    STATUS_OK,
                    status_answer(seq, 0, &[(uid, 1, Some(room_id))]),
                ))
            }
            PULL_LIVE_ROOMS => {
                // Fail 7305 with a rejected status while keeping 2517641 healthy.
                let mut body = &frame.body[..];
                let self_uid = body.try_get_u32_le().ok()?;
                let seq = body.try_get_u32_le().ok()?;
                let mut err = Vec::new();
                err.put_u32_le(self_uid);
                err.put_u32_le(seq);
                err.put_i8(-1);
                err.put_i32_le(0);
                err.put_i32_le(60);
                err.put_i32_le(0);
                Some((PULL_LIVE_ROOMS_ANSWER, STATUS_OK, err))
            }
            _ => None,
        })
        .await;

        let (ticket_url, ticket_reqs) = serve_in_order(vec![
            ("200 OK", GUEST_TICKET_JSON),
            ("200 OK", GUEST_TICKET_JSON),
        ])
        .await;
        let probe = BigoStatusProbe::with_test_endpoints(ticket_url, linkd_addr);
        let keys = vec![uid.to_string()];

        // First probe connects, succeeds on 2517641 despite 7305 rejecting.
        let first = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &keys)
            .await
            .unwrap();
        assert_eq!(
            first.presence.get(&uid.to_string()),
            Some(&BatchPresence::Live)
        );

        // Second probe hits the server-side disconnect on the pooled socket,
        // reconnects once with a fresh guest ticket, and succeeds.
        let second = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &keys)
            .await
            .unwrap();
        assert_eq!(
            second.presence.get(&uid.to_string()),
            Some(&BatchPresence::Live)
        );
        assert_eq!(ticket_reqs.lock().unwrap().len(), 2);
        assert_eq!(query_count.load(Ordering::Relaxed), 3);
    }

    #[tokio::test]
    async fn maps_ticket_rate_limit_and_nonzero_res_code() {
        let linkd_addr = spawn_fake_linkd(|frame| {
            let mut body = &frame.body[..];
            let seq = body.try_get_u32_le().ok()?;
            Some((
                QUERY_USER_LIVE_STATUS_ANSWER,
                STATUS_OK,
                status_answer(seq, 101, &[]),
            ))
        })
        .await;

        // HTTP 403, 412, and 429 from getWebSocketLink all surface as RateLimited.
        for (status_line, expected_code) in [
            ("403 Forbidden", "403"),
            ("412 Precondition Failed", "412"),
            ("429 Too Many Requests", "429"),
        ] {
            let rate_limited_probe = BigoStatusProbe::with_test_endpoints(
                serve_once(status_line, "{}").await,
                linkd_addr,
            );
            let err = rate_limited_probe
                .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
                .await
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    ExtractorError::RateLimited {
                        code: Some(ref code),
                        ..
                    } if code == expected_code
                ),
                "{status_line}: {err:?}"
            );
        }

        // Non-zero resCode (101 overflow) surfaces as ValidationError.
        let overflow_probe = BigoStatusProbe::with_test_endpoints(
            serve_once("200 OK", GUEST_TICKET_JSON).await,
            linkd_addr,
        );
        let err = overflow_probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ExtractorError::ValidationError(msg) if msg.contains("101")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn ip_restricted_cools_down_route_without_extra_tickets() {
        let restricted_addr = spawn_fake_linkd_with_prepare_result(10, |_| None).await;
        let (ticket_url, ticket_reqs) = serve_in_order(vec![
            ("200 OK", GUEST_TICKET_JSON),
            ("200 OK", GUEST_TICKET_JSON),
        ])
        .await;
        let mut probe = BigoStatusProbe::with_test_endpoints(ticket_url, restricted_addr);
        probe.ip_restricted_cooldown = Duration::from_secs(60);

        // First probe hits prepare-login result 10 (`IpRestricted`) and does
        // NOT surface `RateLimited` so HTTP fallback on the route stays active.
        let err = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap_err();
        assert!(
            matches!(err, ExtractorError::Other(_)),
            "expected non-RateLimited fallback error, got {err:?}"
        );
        assert_eq!(ticket_reqs.lock().unwrap().len(), 1);

        // Second probe during cooldown fails fast without requesting another ticket.
        let err = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap_err();
        assert!(matches!(err, ExtractorError::Other(_)), "{err:?}");
        assert_eq!(ticket_reqs.lock().unwrap().len(), 1);

        // Once cooldown expires, probing retries Linkd again.
        {
            let slot = probe.pool_slot(&ProxyTarget::Direct);
            slot.lock().await.restricted_until = Some(Instant::now() - Duration::from_secs(1));
        }
        let err = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap_err();
        assert!(matches!(err, ExtractorError::Other(_)), "{err:?}");
        assert_eq!(ticket_reqs.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn login_restricted_cools_down_route_and_im_kick_reconnects_pooled_guest() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Prepare-login result 530 (app blacklist) cools down the guest Linkd route.
        let restricted_addr = spawn_fake_linkd_with_prepare_result(530, |_| None).await;
        let (ticket_url, ticket_reqs) = serve_in_order(vec![("200 OK", GUEST_TICKET_JSON)]).await;
        let mut probe = BigoStatusProbe::with_test_endpoints(ticket_url, restricted_addr);
        probe.ip_restricted_cooldown = Duration::from_secs(60);

        let err = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap_err();
        assert!(matches!(err, ExtractorError::Other(_)), "{err:?}");
        let err = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap_err();
        assert!(matches!(err, ExtractorError::Other(_)), "{err:?}");
        assert_eq!(ticket_reqs.lock().unwrap().len(), 1);

        // On a reused pooled guest connection, receiving PCS_ImKick (1047)
        // discards the kicked socket and reconnects once transparently.
        let queries = Arc::new(AtomicUsize::new(0));
        let queries_clone = Arc::clone(&queries);
        let addr = spawn_fake_linkd(move |frame| {
            if frame.uri != 2_517_641 {
                return None;
            }
            let n = queries_clone.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                return Some((1_047, 200, 12i16.to_le_bytes().to_vec()));
            }
            let seq = u32::from_le_bytes(frame.body[0..4].try_into().unwrap());
            let mut body = Vec::new();
            body.put_u32_le(seq);
            body.put_i32_le(0); // resCode
            body.put_i32_le(1); // mapCount
            body.put_u32_le(1);
            body.put_i32_le(0); // offline
            body.put_i32_le(0);
            Some((2_517_897, 200, body))
        })
        .await;
        let (ticket_url, ticket_reqs) = serve_in_order(vec![
            ("200 OK", GUEST_TICKET_JSON),
            ("200 OK", GUEST_TICKET_JSON),
        ])
        .await;
        let probe = BigoStatusProbe::with_test_endpoints(ticket_url, addr);

        let first = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap();
        assert_eq!(first.presence.get("1"), Some(&BatchPresence::Offline));
        let second = probe
            .probe_with_hints(&default_client(), &ProxyTarget::Direct, &["1".to_owned()])
            .await
            .unwrap();
        assert_eq!(second.presence.get("1"), Some(&BatchPresence::Offline));
        assert_eq!(ticket_reqs.lock().unwrap().len(), 2);
        assert_eq!(queries.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    #[ignore = "queries live and offline BIGO uids over guest Linkd"]
    async fn live_batch_status_probe() {
        let client = default_client();
        let list: serde_json::Value = client
            .get("https://ta.bigo.tv/official_website/OInterfaceWeb/vedioList/72")
            .header(
                reqwest::header::USER_AGENT,
                crate::extractor::default::DEFAULT_UA,
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let live_rooms: Vec<(u32, u64, String)> = list["data"]["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|room| {
                Some((
                    room["owner"].as_u64()?.try_into().ok()?,
                    room["room_id"].as_u64()?,
                    room["bigo_id"].as_str()?.to_owned(),
                ))
            })
            .take(5)
            .collect();
        assert!(
            !live_rooms.is_empty(),
            "vedioList returned no live rooms to probe"
        );

        let offline_uid = "10000".to_owned();
        let mut keys: Vec<String> = live_rooms
            .iter()
            .map(|(uid, _, _)| uid.to_string())
            .collect();
        keys.push(offline_uid.clone());

        let t0 = Instant::now();
        let first = BATCH_PROBE
            .probe_with_hints(&client, &ProxyTarget::System, &keys)
            .await
            .expect("first live batch probe failed");
        let first_elapsed = t0.elapsed();

        let t1 = Instant::now();
        let second = BATCH_PROBE
            .probe_with_hints(&client, &ProxyTarget::System, &keys)
            .await
            .expect("second pooled live batch probe failed");
        let second_elapsed = t1.elapsed();

        println!(
            "first={first_elapsed:?} second(pooled)={second_elapsed:?} presence={:?}",
            first.presence
        );
        assert_eq!(
            first.presence.get(&offline_uid),
            Some(&BatchPresence::Offline)
        );
        assert_eq!(
            second.presence.get(&offline_uid),
            Some(&BatchPresence::Offline)
        );

        let (live_uid, room_id, bigo_id) = live_rooms
            .iter()
            .find(|(uid, _, _)| first.presence.get(&uid.to_string()) == Some(&BatchPresence::Live))
            .expect("at least one listed room should report Live via 2517641")
            .clone();

        let cached = cached_room_info(&ProxyTarget::System, live_uid, room_id);
        println!("cached 7305 room_info for uid={live_uid}: {cached:?}");
        assert!(cached.is_some(), "7305 should populate ROOM_INFO_CACHE");

        let url = format!("https://www.bigo.tv/{bigo_id}");
        let mut bigo = Bigo::new(url.clone(), client, None, None);
        bigo.set_proxy(ProxyTarget::System);
        let media = bigo.extract().await.expect("Bigo::extract failed");
        println!(
            "extract url={url} live={} viewers={:?} start={:?} cover={:?} key={:?}",
            media.is_live,
            media.viewer_count,
            media.live_start_time,
            media.cover_url,
            BATCH_PROBE.key_for_url(&url, media.platform_metadata.as_ref()),
        );
        assert!(media.is_live);
        assert_eq!(
            BATCH_PROBE.key_for_url(&url, media.platform_metadata.as_ref()),
            Some(live_uid.to_string())
        );
        assert!(media.viewer_count.is_some());
        assert!(media.live_start_time.is_some());
    }
}
