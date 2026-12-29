//! On-demand Linkd address discovery. Visitor activation creates a server-side
//! identity, so only issue it after exhausting existing nodes and share each
//! attempt across callers on the same tunnel. Never use the visitor cookie.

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
use crate::extractor::platforms::bigo::native::ticket;

const BOOTSTRAP: [(&str, u16); 4] = [
    ("164.90.64.227", 160),
    ("164.90.64.227", 80),
    ("newlbs.live.bigo.sg", 80),
    ("newlbs.live.bigo.sg", 160),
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
    // use their ticket and built-in addresses.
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
}

impl Entry {
    fn current(&self) -> Vec<Endpoint> {
        if self.expires.is_some_and(|until| until > Instant::now()) {
            self.addresses.clone()
        } else {
            Vec::new()
        }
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
        fetch: impl Future<Output = Result<Vec<Endpoint>, NativeError>>,
    ) -> Vec<Endpoint> {
        let mut entry = self.0.lock().await;
        let now = Instant::now();
        if entry.retry_at.is_some_and(|until| until > now) {
            return entry.current();
        }
        // A cancelled request may already have created a visitor.
        entry.retry_at = Some(now + FAILURE_BACKOFF);
        match timeout(DISCOVERY_TIMEOUT, fetch).await {
            Ok(Ok(addresses)) => {
                let now = Instant::now();
                entry.addresses = addresses;
                entry.expires = Some(now + CACHE_TTL);
                entry.retry_at = Some(now + REFRESH_INTERVAL);
            }
            Ok(Err(error)) => debug!(%error, "BIGO LBS address discovery failed"),
            Err(_) => debug!("BIGO LBS address discovery timed out"),
        }
        entry.current()
    }
}

async fn discover(route: &Route, servers: &[(&str, u16)]) -> Result<Vec<Endpoint>, NativeError> {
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
        link.queue(ACTIVATE, &activation_body(seq, &ticket::device_id()));
        let frame = link.answer_frame(ACTIVATE_ANSWER, |_| true).await?;
        if frame.status != STATUS_OK {
            return Err(NativeError::Rejected {
                request: "visitor activation",
                result: frame.status.into(),
            });
        }
        return decode_addresses(&frame.body, seq);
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

fn decode_addresses(mut body: &[u8], seq: u32) -> Result<Vec<Endpoint>, NativeError> {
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
    get_blob(&mut body)?; // device ID
    take(&mut body, 12)?; // timestamp, client IP, spare
    get_blob(&mut body)?; // discard visitor cookie

    let mut hosts: Vec<(String, Vec<u16>)> = Vec::new();
    for _ in 0..get_count(&mut body, "LBS addresses")? {
        let raw = get_blob(&mut body)?;
        take(&mut body, 4)?; // attributes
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
    Ok(addresses)
}

#[cfg(test)]
mod tests {
    use super::super::test_server::spawn_fake_linkd;
    use super::*;
    use crate::extractor::default::default_client;

    fn response(seq: u32) -> Vec<u8> {
        let mut body = Vec::new();
        body.put_i32_le(200);
        body.put_u32_le(seq);
        body.put_i32_le(1);
        put_blob(&mut body, b"device");
        body.put_bytes(0, 12);
        put_blob(&mut body, &[0xff; 104]);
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
    async fn visitor_exchange_filters_addresses_and_interleaves_ports() {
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
            Some((1_101_057, 200, response(seq)))
        })
        .await;
        let route = Route::new(default_client(), None);
        let nodes = discover(&route, &[("127.0.0.1", server.port())])
            .await
            .unwrap();
        assert_eq!(
            nodes,
            [
                ("45.249.47.10".to_owned(), 54953),
                ("45.249.47.11".to_owned(), 54953),
                ("45.249.47.10".to_owned(), 15493),
                ("45.249.47.11".to_owned(), 15493),
            ]
        );
    }

    #[test]
    fn malformed_or_unrelated_responses_cannot_seed_the_cache() {
        let body = response(123);
        assert!(decode_addresses(&body, 456).is_err());
        for len in 0..body.len() {
            assert!(decode_addresses(&body[..len], 123).is_err());
        }
        let mut oversized = body;
        let count = oversized.len() - 12;
        oversized[count..count + 4].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(decode_addresses(&oversized, 123).is_err());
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
        let (a, b) = tokio::join!(
            biased;
            first.refresh_with(async {
                tokio::task::yield_now().await;
                Ok(addresses.clone())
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
}
