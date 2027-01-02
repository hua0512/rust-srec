//! On-demand Linkd address discovery and LBS visitor activation
//! (`PCS_ActivateVisitorAccount`, `1100801`/`1101057`).
//!
//! Each activation creates a server-side visitor identity, so results are
//! cached and shared per proxy tunnel. Address discovery runs only after
//! exhausting known Linkd nodes; the returned visitor `uid` and cookie are
//! kept as a cached fallback when `ta.bigo.tv` refuses Web guest ticket
//! requests (HTTP 403/412/429).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use bytes::{Buf, BufMut};
use parking_lot::Mutex;
use tokio::time::{Instant, timeout};
use tracing::debug;

use super::{
    Endpoint, Linkd, NativeError, Route, STATUS_OK, get_blob, get_count, linkd_host,
    next_random_seq, put_blob, take,
};
use crate::danmaku::DanmuProxy;
use crate::extractor::platforms::bigo::native::ticket::{self, Ticket};

/// LBS bootstrap endpoints matching `sg/bigo/live/n9z.java`, ordered so all
/// four distinct hosts are tried on their primary port within `DISCOVERY_TIMEOUT`.
const BOOTSTRAP: [(&str, u16); 8] = [
    ("164.90.64.227", 160),
    ("newlbs.live.bigo.sg", 80),
    ("livelbs.ukyuh.tech", 80),
    ("164.90.67.58", 160),
    ("164.90.64.227", 80),
    ("newlbs.live.bigo.sg", 160),
    ("livelbs.ukyuh.tech", 160),
    ("164.90.67.58", 80),
];
const ACTIVATE: u32 = 1_100_801;
const ACTIVATE_ANSWER: u32 = 1_101_057;
const MAX_ROUTES: usize = 64;
const CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(60);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_HOSTS: usize = 4;
const MAX_PORTS: usize = 3;

#[derive(Clone)]
struct Activation {
    addresses: Vec<Endpoint>,
    visitor: Option<Ticket>,
}

type Routes = VecDeque<(Option<DanmuProxy>, Arc<Cache>)>;
static ROUTES: Mutex<Routes> = Mutex::new(VecDeque::new());

pub(super) fn for_route(route: &Route) -> Option<Arc<Cache>> {
    let mut routes = ROUTES.lock();
    if let Some(index) = routes.iter().position(|(proxy, _)| *proxy == route.proxy)
        && let Some(entry) = routes.remove(index)
    {
        let cache = entry.1.clone();
        routes.push_back(entry);
        return Some(cache);
    }
    // Never evict an in-flight refresh. Excess concurrent routes can still
    // use their ticket addresses.
    if routes.len() >= MAX_ROUTES {
        let index = routes
            .iter()
            .position(|(_, cache)| Arc::strong_count(cache) == 1)?;
        routes.remove(index);
    }
    let cache = Arc::new(Cache::default());
    routes.push_back((route.proxy.clone(), cache.clone()));
    Some(cache)
}

#[derive(Default)]
pub(super) struct Cache(tokio::sync::Mutex<Entry>);

#[derive(Default)]
struct Entry {
    addresses: Vec<Endpoint>,
    expires: Option<Instant>,
    retry_at: Option<Instant>,
    /// Cached visitor ticket for status/probe fallback, with its own expiry
    /// and activation backoff.
    visitor: Option<(Ticket, Instant)>,
    visitor_retry_at: Option<Instant>,
    /// Dedicated visitor ticket in BIGO's 1080p bucket (`uid % 10 >= 5`) for
    /// video recording, kept separate from `visitor` so pooled status checks
    /// and video lookups do not displace each other's Linkd sessions.
    video_visitor: Option<(Ticket, Instant)>,
    video_visitor_retry_at: Option<Instant>,
}

impl Entry {
    fn current(&self) -> Vec<Endpoint> {
        if self.expires.is_some_and(|until| until > Instant::now()) {
            self.addresses.clone()
        } else {
            Vec::new()
        }
    }

    fn current_visitor(&self) -> Option<Ticket> {
        let now = Instant::now();
        self.visitor
            .as_ref()
            .and_then(|(ticket, expires)| (*expires > now).then(|| ticket.clone()))
    }

    fn current_video_visitor(&self) -> Option<Ticket> {
        let now = Instant::now();
        self.video_visitor
            .as_ref()
            .and_then(|(ticket, expires)| (*expires > now).then(|| ticket.clone()))
    }
}

impl Cache {
    pub(super) fn cached(&self) -> Vec<Endpoint> {
        // A caller can try its Web addresses while a refresh is in flight.
        self.0
            .try_lock()
            .map(|entry| entry.current())
            .unwrap_or_default()
    }

    pub(super) async fn refresh(&self, route: &Route) -> Vec<Endpoint> {
        self.refresh_with(discover(route, &BOOTSTRAP)).await
    }

    async fn refresh_with(
        &self,
        fetch: impl Future<Output = Result<Activation, NativeError>>,
    ) -> Vec<Endpoint> {
        let mut entry = self.0.lock().await;
        let now = Instant::now();
        if entry.retry_at.is_some_and(|until| until > now) {
            return entry.current();
        }
        // A cancelled request may already have created a visitor.
        entry.retry_at = Some(now + FAILURE_BACKOFF);
        match timeout(DISCOVERY_TIMEOUT, fetch).await {
            Ok(Ok(activation)) => {
                let now = Instant::now();
                entry.addresses = activation.addresses;
                entry.expires = Some(now + CACHE_TTL);
                entry.retry_at = Some(now + REFRESH_INTERVAL);
                if let Some(visitor) = activation.visitor {
                    entry.visitor = Some((visitor, now + CACHE_TTL));
                }
            }
            Ok(Err(error)) => debug!(%error, "BIGO LBS address discovery failed"),
            Err(_) => debug!("BIGO LBS address discovery timed out"),
        }
        entry.current()
    }

    pub(super) async fn visitor_ticket(&self, route: &Route) -> Result<Ticket, NativeError> {
        self.visitor_ticket_with(discover(route, &BOOTSTRAP)).await
    }

    async fn visitor_ticket_with(
        &self,
        fetch: impl Future<Output = Result<Activation, NativeError>>,
    ) -> Result<Ticket, NativeError> {
        let mut entry = self.0.lock().await;
        if let Some(ticket) = entry.current_visitor() {
            return Ok(ticket);
        }
        let now = Instant::now();
        if entry.visitor_retry_at.is_some_and(|until| until > now) {
            return Err(NativeError::Timeout("a BIGO LBS server"));
        }
        // Keep the activation backoff even after success so an immediately
        // rejected visitor cannot trigger repeated server-side activations.
        entry.visitor_retry_at = Some(now + FAILURE_BACKOFF);
        let activation = timeout(DISCOVERY_TIMEOUT, fetch)
            .await
            .map_err(|_| NativeError::Timeout("a BIGO LBS server"))??;
        let now = Instant::now();
        entry.addresses = activation.addresses;
        entry.expires = Some(now + CACHE_TTL);
        entry.retry_at = Some(now + REFRESH_INTERVAL);
        let ticket = activation.visitor.ok_or_else(|| {
            NativeError::Protocol("LBS visitor activation returned no visitor credentials".into())
        })?;
        entry.visitor = Some((ticket.clone(), now + CACHE_TTL));
        Ok(ticket)
    }

    pub(super) async fn visitor_ticket_1080p(&self, route: &Route) -> Result<Ticket, NativeError> {
        self.visitor_ticket_1080p_with(discover_1080p(
            route,
            &BOOTSTRAP,
            ticket::MAX_1080P_BUCKET_ATTEMPTS,
        ))
        .await
    }

    async fn visitor_ticket_1080p_with(
        &self,
        fetch: impl Future<Output = Result<Activation, NativeError>>,
    ) -> Result<Ticket, NativeError> {
        let mut entry = self.0.lock().await;
        if let Some(ticket) = entry.current_video_visitor() {
            return Ok(ticket);
        }
        let now = Instant::now();
        if entry
            .video_visitor_retry_at
            .is_some_and(|until| until > now)
        {
            return Err(NativeError::Timeout("a BIGO LBS server"));
        }
        entry.video_visitor_retry_at = Some(now + FAILURE_BACKOFF);
        let activation = fetch.await?;
        let now = Instant::now();
        entry.addresses = activation.addresses;
        entry.expires = Some(now + CACHE_TTL);
        entry.retry_at = Some(now + REFRESH_INTERVAL);
        let ticket = activation.visitor.ok_or_else(|| {
            NativeError::Protocol("LBS visitor activation returned no visitor credentials".into())
        })?;
        // A 0..=4 visitor only bridges the activation backoff until another draw is allowed.
        let ttl = if ticket.is_1080p_bucket() {
            CACHE_TTL
        } else {
            FAILURE_BACKOFF
        };
        entry.video_visitor = Some((ticket.clone(), now + ttl));
        Ok(ticket)
    }

    pub(super) async fn invalidate_visitor(&self, uid: u32) {
        let mut entry = self.0.lock().await;
        if entry
            .visitor
            .as_ref()
            .is_some_and(|(ticket, _)| ticket.uid() == uid)
        {
            entry.visitor = None;
        }
        if entry
            .video_visitor
            .as_ref()
            .is_some_and(|(ticket, _)| ticket.uid() == uid)
        {
            entry.video_visitor = None;
        }
    }
}

pub(super) async fn visitor_ticket(route: &Route) -> Result<Ticket, NativeError> {
    if let Some(cache) = for_route(route) {
        return cache.visitor_ticket(route).await;
    }
    let activation = timeout(DISCOVERY_TIMEOUT, discover(route, &BOOTSTRAP))
        .await
        .map_err(|_| NativeError::Timeout("a BIGO LBS server"))??;
    activation.visitor.ok_or_else(|| {
        NativeError::Protocol("LBS visitor activation returned no visitor credentials".into())
    })
}

pub(super) async fn visitor_ticket_1080p(route: &Route) -> Result<Ticket, NativeError> {
    if let Some(cache) = for_route(route) {
        return cache.visitor_ticket_1080p(route).await;
    }
    let activation = discover_1080p(route, &BOOTSTRAP, ticket::MAX_1080P_BUCKET_ATTEMPTS).await?;
    activation.visitor.ok_or_else(|| {
        NativeError::Protocol("LBS visitor activation returned no visitor credentials".into())
    })
}

pub(super) async fn invalidate_visitor(route: &Route, uid: u32) {
    if let Some(cache) = for_route(route) {
        cache.invalidate_visitor(uid).await;
    }
}

async fn discover_1080p(
    route: &Route,
    servers: &[(&str, u16)],
    max_attempts: usize,
) -> Result<Activation, NativeError> {
    let attempts = max_attempts.max(1);
    let deadline = Instant::now() + 2 * DISCOVERY_TIMEOUT;
    let mut last: Option<Activation> = None;
    for _ in 0..attempts {
        let activation = match tokio::time::timeout_at(deadline, discover(route, servers))
            .await
            .unwrap_or(Err(NativeError::Timeout("a BIGO LBS server")))
        {
            Ok(activation) => activation,
            Err(error) => return last.ok_or(error),
        };
        if activation
            .visitor
            .as_ref()
            .is_some_and(Ticket::is_1080p_bucket)
        {
            return Ok(activation);
        }
        last = Some(activation);
    }
    last.ok_or_else(|| NativeError::Protocol("no LBS activation returned".into()))
}

async fn discover(route: &Route, servers: &[(&str, u16)]) -> Result<Activation, NativeError> {
    // Fail over only before sending activation: a lost response must not
    // cause a second visitor to be created during the same refresh.
    let mut last = NativeError::Timeout("a BIGO LBS server");
    for &(host, port) in servers {
        let mut link = match timeout(
            Duration::from_millis(1250),
            Linkd::open(host, port, route, 0),
        )
        .await
        {
            Ok(Ok(link)) => link,
            Ok(Err(error)) => {
                last = error;
                continue;
            }
            Err(_) => continue,
        };
        let seq = next_random_seq();
        let device_id = ticket::device_id();
        link.queue(ACTIVATE, &activation_body(seq, &device_id));
        let frame = link.answer_frame(ACTIVATE_ANSWER, |_| true).await?;
        if frame.status != STATUS_OK {
            return Err(NativeError::Rejected {
                request: "visitor activation",
                result: frame.status.into(),
            });
        }
        return decode_activation(&frame.body, seq, &device_id);
    }
    Err(last)
}

fn activation_body(seq: u32, device_id: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.put_u32_le(seq);
    put_blob(&mut body, b"video.live.visitor.android");
    put_blob(&mut body, device_id.as_bytes());
    body.put_u16_le(512); // request type
    body.put_bytes(0, 2 + 2 + 4 + 2 + 4); // LBS versions, client IP, proxy flag and timestamp
    body.put_bytes(0, 3 * 2); // empty MCC, MNC and country strings
    // ExtraClientInfo: network, platform, location, eight strings and an empty map.
    body.put_bytes(0, 2 + 3 * 4 + 8 * 2 + 4);
    body
}

fn decode_activation(
    mut body: &[u8],
    seq: u32,
    request_device_id: &str,
) -> Result<Activation, NativeError> {
    let result = body.try_get_i32_le()?;
    if result != 200 {
        return Err(NativeError::Rejected {
            request: "visitor activation",
            result,
        });
    }
    if body.try_get_u32_le()? != seq {
        return Err(NativeError::Protocol("LBS sequence mismatch".into()));
    }
    take(&mut body, 4)?; // app ID
    let raw_device_id = get_blob(&mut body)?;
    let device_id = std::str::from_utf8(raw_device_id)
        .ok()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(request_device_id)
        .to_owned();
    take(&mut body, 8)?; // timestamp, client IP
    // `PCS_ActivateVisitorAccountRes.a`: unsigned 32-bit visitor uid.
    let uid = body.try_get_u32_le()?;
    let cookie = get_blob(&mut body)?;

    let mut hosts: Vec<(String, Vec<u16>)> = Vec::new();
    for _ in 0..get_count(&mut body, "LBS addresses")? {
        let raw = get_blob(&mut body)?;
        take(&mut body, 4)?; // m_uGrpId
        let count = get_count(&mut body, "LBS ports")?;
        let mut ports = take(&mut body, count * 2)?;
        let Some(host) = std::str::from_utf8(raw).ok().and_then(linkd_host) else {
            continue;
        };
        if hosts.len() >= MAX_HOSTS || hosts.iter().any(|(name, _)| name == &host) {
            continue;
        }
        let mut valid = Vec::new();
        while !ports.is_empty() && valid.len() < MAX_PORTS {
            let port = ports.try_get_u16_le()?;
            if port != 0 && !valid.contains(&port) {
                valid.push(port);
            }
        }
        if !valid.is_empty() {
            hosts.push((host, valid));
        }
    }
    if hosts.is_empty() {
        return Err(NativeError::Protocol("no usable LBS addresses".into()));
    }
    // Try different hosts before spending the budget on a second port.
    let mut addresses = Vec::new();
    for index in 0..MAX_PORTS {
        for (host, ports) in &hosts {
            if let Some(&port) = ports.get(index) {
                addresses.push((host.clone(), port));
            }
        }
    }
    let advertised = addresses
        .iter()
        .map(|(host, port)| format!("{host}:{port}"))
        .collect();
    let visitor = (uid != 0 && !cookie.is_empty())
        .then(|| Ticket::from_lbs_visitor(uid, device_id, cookie.to_vec(), advertised));
    Ok(Activation { addresses, visitor })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::super::test_server::spawn_fake_linkd;
    use super::*;
    use crate::extractor::default::default_client;
    use crate::extractor::platforms::bigo::native::ticket::TicketKind;

    /// High-bit unsigned 32-bit visitor uid (> i32::MAX) in the 1080p bucket.
    const HIGH_VISITOR_UID: u32 = 3_141_783_385;

    fn response_with_uid(seq: u32, uid: u32) -> Vec<u8> {
        let mut body = Vec::new();
        body.put_i32_le(200);
        body.put_u32_le(seq);
        body.put_i32_le(1);
        put_blob(&mut body, b"device");
        body.put_u32_le(1_798_880_000); // timestamp
        body.put_u32_le(0x0102_0304); // client IP
        body.put_u32_le(uid);
        put_blob(&mut body, &[0xab; 104]);
        body.put_i32_le(3);
        for host in ["127.0.0.1", "45.249.47.10", "45.249.47.11"] {
            put_blob(&mut body, host.as_bytes());
            body.put_i32_le(0);
            body.put_i32_le(4);
            for port in [0, 54953, 54953, 15493] {
                body.put_u16_le(port);
            }
        }
        body
    }

    #[tokio::test]
    async fn visitor_exchange_decodes_unsigned_uid_cookie_and_interleaves_ports() {
        let server = spawn_fake_linkd(|frame| {
            assert_eq!(frame.uri, 1_100_801);
            let mut request = &frame.body[..];
            let seq = request.get_u32_le();
            assert_eq!(
                get_blob(&mut request).unwrap(),
                b"video.live.visitor.android"
            );
            assert_eq!(get_blob(&mut request).unwrap().len(), 32);
            assert_eq!(request.get_u16_le(), 512);
            assert_eq!(request, &[0; 54]);
            Some((1_101_057, 200, response_with_uid(seq, HIGH_VISITOR_UID)))
        })
        .await;
        let route = Route::new(default_client(), None);
        let activation = discover(&route, &[("127.0.0.1", server.port())])
            .await
            .unwrap();
        assert_eq!(
            activation.addresses,
            [
                ("45.249.47.10".to_owned(), 54953),
                ("45.249.47.11".to_owned(), 54953),
                ("45.249.47.10".to_owned(), 15493),
                ("45.249.47.11".to_owned(), 15493),
            ]
        );
        let visitor = activation.visitor.expect("expected visitor ticket");
        assert_eq!(visitor.uid(), HIGH_VISITOR_UID);
        assert_eq!(visitor.user_name, "0");
        assert_eq!(visitor.device_id, "device");
        assert_eq!(visitor.token, vec![0xab; 104]);
        assert_eq!(visitor.kind, TicketKind::LbsVisitor);
        assert!(visitor.is_1080p_bucket());
    }

    #[tokio::test]
    async fn discover_1080p_retries_until_high_bucket_uid() {
        let step = Arc::new(AtomicUsize::new(0));
        let server = spawn_fake_linkd({
            let step = step.clone();
            move |frame| {
                let mut request = &frame.body[..];
                let seq = request.get_u32_le();
                let uid = match step.fetch_add(1, Ordering::Relaxed) {
                    0 => 3_141_783_381,
                    1 => 3_141_783_384,
                    _ => HIGH_VISITOR_UID,
                };
                Some((1_101_057, 200, response_with_uid(seq, uid)))
            }
        })
        .await;
        let route = Route::new(default_client(), None);
        let activation = discover_1080p(&route, &[("127.0.0.1", server.port())], 5)
            .await
            .unwrap();
        assert_eq!(step.load(Ordering::Relaxed), 3);
        assert_eq!(activation.visitor.unwrap().uid(), HIGH_VISITOR_UID);
    }

    #[test]
    fn malformed_or_unrelated_responses_cannot_seed_the_cache() {
        let body = response_with_uid(123, HIGH_VISITOR_UID);
        assert!(decode_activation(&body, 456, "fallback").is_err());
        for len in 0..body.len() {
            assert!(decode_activation(&body[..len], 123, "fallback").is_err());
        }
        let mut oversized = body;
        let count = oversized.len() - 12;
        oversized[count..count + 4].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(decode_activation(&oversized, 123, "fallback").is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn same_tunnel_shares_refresh_other_tunnels_stay_isolated() {
        let route = Route::new(
            default_client(),
            Some(DanmuProxy::parse("http://proxy.test:8080").unwrap()),
        );
        let first = for_route(&route).unwrap();
        let second = for_route(&route.clone()).unwrap();
        let direct = for_route(&Route::new(default_client(), None)).unwrap();
        let addresses = vec![("45.249.47.10".to_owned(), 54953)];
        let activation = Activation {
            addresses: addresses.clone(),
            visitor: None,
        };
        let (a, b) = tokio::join!(
            biased;
            first.refresh_with(async {
                tokio::task::yield_now().await;
                Ok(activation.clone())
            }),
            second.refresh_with(async { panic!("duplicate activation") }),
        );
        assert_eq!(a, addresses);
        assert_eq!(b, addresses);
        assert!(direct.cached().is_empty());
        tokio::time::advance(REFRESH_INTERVAL).await;
        let stale = first
            .refresh_with(async { Err(NativeError::Timeout("LBS")) })
            .await;
        assert_eq!(stale, addresses);
        assert_eq!(
            second
                .refresh_with(async { panic!("retry too soon") })
                .await,
            addresses
        );
        tokio::time::advance(CACHE_TTL).await;
        assert!(first.cached().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn visitor_backoff_and_1080p_caching_stay_independent_of_address_freshness() {
        let cache = Cache::default();
        let addresses = vec![("45.249.47.10".to_owned(), 54953)];

        // Seed fresh addresses without a visitor.
        cache
            .refresh_with(async {
                Ok(Activation {
                    addresses: addresses.clone(),
                    visitor: None,
                })
            })
            .await;
        assert_eq!(cache.cached(), addresses);

        // Failing visitor activation still enforces FAILURE_BACKOFF even though addresses are fresh.
        let err = cache
            .visitor_ticket_with(async { Err(NativeError::Timeout("LBS")) })
            .await
            .unwrap_err();
        assert!(matches!(err, NativeError::Timeout(_)));
        let err = cache
            .visitor_ticket_with(async { panic!("must respect visitor backoff") })
            .await
            .unwrap_err();
        assert!(matches!(err, NativeError::Timeout(_)));

        // After FAILURE_BACKOFF, activation succeeds; immediate invalidation must not bypass backoff.
        tokio::time::advance(FAILURE_BACKOFF).await;
        let visitor =
            Ticket::from_lbs_visitor(HIGH_VISITOR_UID, "dev".to_owned(), vec![1; 104], Vec::new());
        let got = cache
            .visitor_ticket_with(async {
                Ok(Activation {
                    addresses: addresses.clone(),
                    visitor: Some(visitor.clone()),
                })
            })
            .await
            .unwrap();
        assert_eq!(got.uid(), HIGH_VISITOR_UID);
        cache.invalidate_visitor(HIGH_VISITOR_UID).await;
        let err = cache
            .visitor_ticket_with(async { panic!("invalidation must not clear fresh backoff") })
            .await
            .unwrap_err();
        assert!(matches!(err, NativeError::Timeout(_)));

        // A 0..=4 fallback video visitor bridges the 60 s backoff for concurrent
        // lookups, then expires so the next lookup can draw a 1080p visitor.
        let low =
            Ticket::from_lbs_visitor(3_141_783_381, "dev".to_owned(), vec![2; 104], Vec::new());
        let got = cache
            .visitor_ticket_1080p_with(async {
                Ok(Activation {
                    addresses: addresses.clone(),
                    visitor: Some(low),
                })
            })
            .await
            .unwrap();
        assert_eq!(got.uid(), 3_141_783_381);
        let bridged = cache
            .visitor_ticket_1080p_with(async { panic!("must reuse low visitor during backoff") })
            .await
            .unwrap();
        assert_eq!(bridged.uid(), 3_141_783_381);
        tokio::time::advance(FAILURE_BACKOFF).await;
        let got = cache
            .visitor_ticket_1080p_with(async {
                Ok(Activation {
                    addresses: addresses.clone(),
                    visitor: Some(visitor.clone()),
                })
            })
            .await
            .unwrap();
        assert_eq!(got.uid(), HIGH_VISITOR_UID);
    }
}
