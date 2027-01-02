//! Linkd tickets: the identity BIGO's website issues for a native login.
//!
//! BIGO keeps one native session per account and drops the older one when
//! another signs in. Recording therefore uses [`guest`] tickets, which carry
//! no account, so it never disconnects the user's phone app or the listener.
//! Only the listener signs in with an [`account`] ticket.

use std::fmt;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT;
use rand::RngExt;
use reqwest::StatusCode;
use reqwest::header::{COOKIE, ORIGIN, REFERER, USER_AGENT};

use super::{NativeError, Route};
use crate::extractor::default::DEFAULT_UA;
use crate::extractor::platforms::bigo::danmu::WS_LINK_URL;
use crate::extractor::platforms::bigo::models::{WsLinkData, WsLinkResponse};

const TICKET_TIMEOUT: Duration = Duration::from_secs(15);
/// Maximum attempts to draw a guest uid in BIGO's 1080p bucket (`uid % 10 >= 5`).
/// With a uniform last digit, 8 draws miss that bucket with probability < 0.4%.
pub(super) const MAX_1080P_BUCKET_ATTEMPTS: usize = 8;

/// Which BIGO endpoint issued a [`Ticket`] and what `PCS_PrepareLoginLinkd`
/// identity fields Linkd expects for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TicketKind {
    /// Issued by `ta.bigo.tv/official_website/studio/getWebSocketLink` (guest
    /// or signed-in web session). Linkd checks `clientType = 7` and rejects
    /// Android `clientType = 1` with result `421`.
    Web,
    /// Issued by LBS `PCS_ActivateVisitorAccount` (`1100801`/`1101057`). Linkd
    /// expects Android `clientType = 1`, `userName = "0"`, and the Android
    /// visitor app tag as `secret`.
    LbsVisitor,
}

impl TicketKind {
    pub(super) const fn client_type(self) -> i8 {
        match self {
            Self::Web => 7,
            Self::LbsVisitor => 1,
        }
    }

    pub(super) const fn secret(self) -> &'static [u8] {
        match self {
            Self::Web => b"0",
            Self::LbsVisitor => b"video.live.visitor.android",
        }
    }
}

/// Returns whether BIGO's video servers deliver 1080p to `uid`.
///
/// BIGO splits viewers 50/50 by `uid % 10`: digits `0..=4` are server-locked
/// to `720p` (`0xa0`) even when a room publishes `1080p`, while `5..=9` receive
/// the `1080p` rendition.
pub const fn is_1080p_bucket(uid: u32) -> bool {
    uid % 10 >= 5
}

/// The identity for one Linkd login. `Debug` leaves out the token.
#[derive(Clone)]
pub struct Ticket {
    pub(super) uid: u32,
    pub(super) user_name: String,
    pub(super) device_id: String,
    /// The decoded `uidToken` (Web) or visitor cookie (LBS) carried by
    /// Linkd's prepare-login.
    pub(super) token: Vec<u8>,
    /// Raw `wssLinkd` or LBS-discovered `host:port` addresses paired with the ticket.
    pub(super) addresses: Vec<String>,
    pub(super) kind: TicketKind,
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket")
            .field("uid", &self.uid)
            .field("user_name", &self.user_name)
            .field("device_id", &self.device_id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A random device id in the form the website sends: 32 lowercase hex digits.
pub fn device_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A guest ticket under a fresh device id. The request carries no cookies,
/// so the ticket never belongs to an account.
pub async fn guest(route: &Route) -> Result<Ticket, NativeError> {
    guest_from_url(route, WS_LINK_URL).await
}

pub(crate) async fn guest_from_url(route: &Route, url: &str) -> Result<Ticket, NativeError> {
    let device_id = device_id();
    let data = request(route, url, None, &device_id).await?;
    Ticket::from_answer(&data, &data.wss_linkd, &device_id)
}

/// Draws a guest ticket from `WS_LINK_URL`, retrying up to
/// [`MAX_1080P_BUCKET_ATTEMPTS`] times until `uid % 10 >= 5`. Returns the last
/// valid ticket if every draw lands in `0..=4`.
pub(super) async fn guest_1080p(route: &Route) -> Result<Ticket, NativeError> {
    guest_1080p_from_url(route, WS_LINK_URL, MAX_1080P_BUCKET_ATTEMPTS).await
}

async fn guest_1080p_from_url(
    route: &Route,
    url: &str,
    max_attempts: usize,
) -> Result<Ticket, NativeError> {
    let attempts = max_attempts.max(1);
    let mut last = None;
    for _ in 0..attempts {
        let ticket = match guest_from_url(route, url).await {
            Ok(ticket) => ticket,
            Err(error) => return last.ok_or(error),
        };
        if ticket.is_1080p_bucket() {
            return Ok(ticket);
        }
        last = Some(ticket);
    }
    last.ok_or_else(|| NativeError::Protocol("no guest ticket returned".to_owned()))
}

/// The ticket of the account signed in with `cookies`, requested under
/// `device_id`. [`NativeError::SignedOut`] when BIGO does not see the
/// cookies as signed in.
///
/// The caller keeps one stable device id per account, however it derives
/// it, so BIGO sees the same device across the listener's reconnects.
pub async fn account(route: &Route, cookies: &str, device_id: &str) -> Result<Ticket, NativeError> {
    let data = request(route, WS_LINK_URL, Some(cookies), device_id).await?;
    let user = data.real_user.as_deref().ok_or(NativeError::SignedOut)?;
    Ticket::from_answer(user, &data.wss_linkd, device_id)
}

async fn request(
    route: &Route,
    url: &str,
    cookies: Option<&str>,
    device_id: &str,
) -> Result<WsLinkData, NativeError> {
    // On a proxy route, open a fresh non-pooled HTTP connection so a stale
    // keep-alive socket pinned to an earlier exit node of a rotating proxy
    // does not hand out a token bound to a different IP than the subsequent
    // Linkd TCP connection.
    let fresh = route
        .proxy
        .as_ref()
        .and_then(|proxy| proxy.uncached_http_client().ok());
    let client = fresh.as_ref().unwrap_or(&route.client);
    let mut request = client
        .post(url)
        .header(USER_AGENT, DEFAULT_UA)
        .header(ORIGIN, "https://www.bigo.tv")
        .header(REFERER, "https://www.bigo.tv/")
        .form(&[("deviceId", device_id)])
        .timeout(TICKET_TIMEOUT);
    if let Some(cookies) = cookies {
        let cookie_header = super::super::account::auth_cookie_header(cookies);
        if !cookie_header.is_empty() {
            request = request.header(COOKIE, cookie_header.as_ref());
        }
    }
    let response = request.send().await?;
    let status = response.status();
    if matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::PRECONDITION_FAILED | StatusCode::TOO_MANY_REQUESTS
    ) {
        return Err(NativeError::TicketRefused(status));
    }
    let answer: WsLinkResponse = response.error_for_status()?.json().await?;
    if !answer.is_success() {
        return Err(NativeError::Protocol(format!(
            "ticket answer code {}",
            answer.code.unwrap_or_default()
        )));
    }
    answer
        .data
        .ok_or_else(|| NativeError::Protocol("ticket answer has no data".to_owned()))
}

impl Ticket {
    /// The BIGO numeric account id (or guest id) that this ticket signs in as.
    pub fn uid(&self) -> u32 {
        self.uid
    }

    /// Whether this ticket's `uid` is in BIGO's 1080p delivery bucket (`uid % 10 >= 5`).
    pub fn is_1080p_bucket(&self) -> bool {
        is_1080p_bucket(self.uid)
    }

    /// Builds a Linkd visitor ticket from `PCS_ActivateVisitorAccountRes` (`1101057`).
    pub(super) fn from_lbs_visitor(
        uid: u32,
        device_id: String,
        token: Vec<u8>,
        addresses: Vec<String>,
    ) -> Self {
        Self {
            uid,
            user_name: "0".to_owned(),
            device_id,
            token,
            addresses,
            kind: TicketKind::LbsVisitor,
        }
    }

    /// `user` is the answer's top level or its `realUser`. Its device id
    /// may be empty, and the top level's only repeats the request's, so the
    /// request's stands in.
    fn from_answer(
        user: &WsLinkData,
        advertised: &[String],
        request_device_id: &str,
    ) -> Result<Self, NativeError> {
        let missing = |field: &str| NativeError::Protocol(format!("ticket answer has no {field}"));
        let uid = non_empty(&user.user_id)
            .ok_or_else(|| missing("userId"))?
            .parse()
            .map_err(|_| {
                NativeError::Protocol("ticket userId is not a 32-bit number".to_owned())
            })?;
        let token = non_empty(&user.uid_token).ok_or_else(|| missing("uidToken"))?;
        let token = token.strip_suffix("###VER2").unwrap_or(token);
        let token = STANDARD_PAD_INDIFFERENT
            .decode(token)
            .map_err(|_| NativeError::Protocol("ticket uidToken is not base64".to_owned()))?;
        Ok(Self {
            uid,
            user_name: user.user_name.clone().unwrap_or_default(),
            device_id: non_empty(&user.device_id)
                .unwrap_or(request_device_id)
                .to_owned(),
            token,
            addresses: advertised.to_vec(),
            kind: TicketKind::Web,
        })
    }
}

fn non_empty(field: &Option<String>) -> Option<&str> {
    field
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::test_support::serve_once;

    /// A ticket request BIGO refuses is told apart from other HTTP failures,
    /// so that room lookups can set its route aside.
    #[tokio::test]
    async fn refused_ticket_requests_are_told_apart() {
        let route = Route::new(reqwest::Client::new(), None);
        for (status, refused) in [
            ("429 Too Many Requests", true),
            ("412 Precondition Failed", true),
            ("403 Forbidden", true),
            ("500 Internal Server Error", false),
        ] {
            let url = serve_once(status, "{}").await;
            let error = request(&route, &url, None, &device_id()).await.unwrap_err();
            assert_eq!(
                matches!(error, NativeError::TicketRefused(_)),
                refused,
                "{status}: {error:?}"
            );
        }
    }

    #[test]
    fn from_answer_carries_outer_wss_linkd_addresses_for_real_user() {
        let body = r#"{
            "code": 0,
            "data": {
                "uidToken": "AAAA",
                "userId": "1",
                "userName": "guest",
                "wssLinkd": ["/45.249.47.10:54953"],
                "realUser": {
                    "uidToken": "AQID###VER2",
                    "userId": "42",
                    "userName": "real"
                }
            }
        }"#;
        let answer: WsLinkResponse = serde_json::from_str(body).unwrap();
        let data = answer.data.unwrap();
        let real = data.real_user.as_deref().unwrap();
        let ticket = Ticket::from_answer(real, &data.wss_linkd, "dev123").unwrap();
        assert_eq!(ticket.uid, 42);
        assert_eq!(ticket.token, vec![1, 2, 3]);
        assert_eq!(ticket.addresses, vec!["/45.249.47.10:54953"]);
        assert_eq!(ticket.kind, TicketKind::Web);
        assert!(!format!("{ticket:?}").contains("1, 2, 3"));

        let visitor = Ticket::from_lbs_visitor(
            3_141_783_385,
            "dev123".to_owned(),
            b"secret-cookie-bytes".to_vec(),
            vec!["164.90.64.202:54953".to_owned()],
        );
        assert!(!format!("{visitor:?}").contains("secret-cookie"));
    }

    #[tokio::test]
    async fn guest_1080p_retries_until_high_bucket_or_exhaustion() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        for digit in 0..=9 {
            assert_eq!(is_1080p_bucket(1_211_076_000 + digit), digit >= 5);
        }

        async fn spawn_sequence(responses: Vec<(&'static str, String)>) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                for (status, body) in responses {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                }
            });
            format!("http://{addr}")
        }

        let ok_uid = |uid: u32| {
            (
                "200 OK",
                format!(
                    r#"{{"code":0,"data":{{"uidToken":"AAAA","userId":"{uid}","userName":"g"}}}}"#
                ),
            )
        };

        let route = Route::new(reqwest::Client::new(), None);
        let url = spawn_sequence(vec![ok_uid(1001), ok_uid(1004), ok_uid(1007)]).await;
        let picked = guest_1080p_from_url(&route, &url, 5).await.unwrap();
        assert_eq!(picked.uid(), 1007);

        let url = spawn_sequence(vec![ok_uid(2000), ok_uid(2003)]).await;
        let fallback = guest_1080p_from_url(&route, &url, 2).await.unwrap();
        assert_eq!(fallback.uid(), 2003);

        // An error on a redraw must keep an already-drawn valid ticket rather than failing.
        let url = spawn_sequence(vec![
            ok_uid(3001),
            ("412 Precondition Failed", "{}".to_owned()),
        ])
        .await;
        let kept = guest_1080p_from_url(&route, &url, 5).await.unwrap();
        assert_eq!(kept.uid(), 3001);
    }
}
