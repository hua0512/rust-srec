//! Live notifications for Bigo streamers.
//!
//! With the Bigo platform's `batch_detection` option on and a credential
//! profile chosen as its `notification_account`, [`BigoNotifications`] keeps
//! BIGO's app connection open and follows every monitored Bigo streamer whose
//! numeric account id (uid) an individual check has stored. Then:
//!
//! - a push makes `ActorRegistry` check the streamer at once, and again at the
//!   [`RECHECKS`] offsets while the profile API may still read it offline;
//! - while the streamer is subscribed on the current connection and a real
//!   check confirmed it offline within the configured safety-check interval
//!   (default [`DEFAULT_SAFETY_CHECK`]), [`BigoNotifications::answers_offline`]
//!   satisfies routine offline polls without sending a request.
//!
//! Stream ends are not pushed, so they still come from checks. Once the safety
//! check interval elapses, or whenever notifications fail (disconnected,
//! unsubscribed, follow refused, no account, or [`NOT_ARRIVING_AFTER`] missed
//! starts in a row), routine checks fall back to BIGO's anonymous batch status
//! probe (or individual checks when no uid is known).
//!
//! The notification channels hear once when pushes stop arriving and once
//! when the listener stays disconnected for [`DOWN_ALERT_AFTER`], and once
//! again when either recovers.
//!
//! BIGO keeps one app session per account, so only this listener signs in to
//! BIGO's app service with the account. While connected, native room lookups on
//! the same proxy tunnel reuse this session via [`RoomLookup`] before falling
//! back to fresh guest logins.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use jiff::Timestamp;
use parking_lot::Mutex;
use platforms_parser::danmaku::DanmuProxy;
use platforms_parser::extractor::error::ExtractorError;
use platforms_parser::extractor::factory::ExtractorSelection;
use platforms_parser::extractor::platforms::bigo::native::linkd::{
    ANSWER_TIMEOUT, Channel, ShowNoticePage,
};
use platforms_parser::extractor::platforms::bigo::native::listener::{
    Event, Listener, normalize_avatar_key,
};
use platforms_parser::extractor::platforms::bigo::native::{
    GlobalKickCause, LinkdKick, LoginRestriction, NativeError, RoomLookup, Route, ticket,
};
use platforms_parser::extractor::platforms::bigo::{metadata_uid, site_id_from_url};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior, sleep_until};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::config::{ConfigService, ConfigUpdateEvent};
use crate::credentials::{CredentialExecutionService, CredentialValidity, OperationDeadline};
use crate::proxies::ResolvedRoute;
use crate::streamer::StreamerManager;
use crate::streamer::platform_metadata::StoredPlatformMetadata;
use srec_core::CoreError;
use srec_core::domain::notification::{BigoNotificationProblem, RuntimeAlert, RuntimeAlertSink};
use srec_core::utils::task_supervisor::TaskSupervisor;
use srec_sqlite::repositories::config::SqlxConfigRepository;
use srec_sqlite::repositories::streamer::SqlxStreamerRepository;

/// The `platform_name` of the Bigo platform row.
const PLATFORM: &str = "bigo";

/// Default longest time a subscribed streamer goes without a real check while
/// its offline polls are answered from live notifications. BIGO may delay or
/// drop a notice; this bounds how late such a start is noticed and allows
/// silent push failures to be detected. Configurable per platform via
/// `notification_safety_check_secs`.
const DEFAULT_SAFETY_CHECK: Duration = Duration::from_secs(10 * 60);
const MIN_SAFETY_CHECK_SECS: u64 = 1;
const MAX_SAFETY_CHECK_SECS: u64 = 24 * 60 * 60;

/// Missed-push attribution window for a streamer whose resolved check interval
/// is `check_interval` and whose platform safety check is `safety_check`.
///
/// The profile API can read a pushed start offline through every real check of
/// [`PENDING_LIMIT`], and routine polls are then answered offline until at
/// least `safety_check` (or `check_interval` when slower than `safety_check`).
/// Scaling the window up keeps a pushed start caught by the next routine check
/// from falsely counting as a missed push.
fn missed_push_window(check_interval: Duration, safety_check: Duration) -> Duration {
    PENDING_LIMIT.saturating_add(safety_check.max(check_interval))
}

/// Offsets after a push at which the streamer is checked. The profile API can
/// read a room offline for a while after BIGO pushed its start, so the first
/// check alone could miss it.
const RECHECKS: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// How long the profile API may keep reading a pushed start offline. Until
/// then, or until a check reads the streamer live, a nameless push does not
/// wake the streamer again.
const PENDING_LIMIT: Duration = Duration::from_secs(2 * 60);

/// BIGO announces a start with a push that names no streamer and, in the same
/// second, one that does. The nameless one wakes every subscribed streamer
/// only when no named push comes within this window on either side of it.
const PAIR_WINDOW: Duration = Duration::from_secs(5);

/// Minimum spacing between starting one streamer's follow/live-notice
/// handshake and the next. Subscriptions run one streamer in flight at a time
/// so startup does not burst `FOLLOW` / `LIVE_NOTICE` frames into Linkd.
const SUBSCRIBE_INTERVAL: Duration = Duration::from_millis(200);

/// Bound on waiting for BIGO to answer an in-flight subscription before moving
/// on to the next streamer. The unanswered one is sent again later, like a
/// refused one.
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Wait before sending again a subscription that BIGO refused or did not
/// answer, doubling with each failure in a row up to [`MAX_SUBSCRIBE_RETRY`].
/// A refusal can be temporary, and a connection can stay up for hours, so
/// waiting for the next connection would leave the streamer polled that long.
/// A new connection sends every unconfirmed subscription at once.
const FIRST_SUBSCRIBE_RETRY: Duration = Duration::from_secs(30);
const MAX_SUBSCRIBE_RETRY: Duration = Duration::from_secs(5 * 60);

/// Consecutive explicit `FOLLOW` / `LIVE_NOTICE` refusals on the same
/// connection before pausing new subscription attempts across all streamers
/// (exponentially from [`FIRST_SUBSCRIBE_RETRY`] up to [`MAX_SUBSCRIBE_RETRY`])
/// so an account hitting BIGO's follow cap does not burst refused requests.
const SUBSCRIBE_REFUSAL_BURST_THRESHOLD: u32 = 3;

/// Minimum gap between accepted manual restart requests so repeated clicks do
/// not hammer BIGO's login endpoints.
const RESTART_COOLDOWN: Duration = Duration::from_secs(5);

/// Page size the official BIGO Android client requests for
/// `PCS_GetShowNoticeListReq` (`1008413`).
const SHOW_NOTICE_PAGE_LIMIT: i32 = 20;

/// Upper bound on startup notice-list pages so a non-terminating server
/// response cannot paginate indefinitely.
const MAX_SHOW_NOTICE_PAGES: usize = 50;

/// Metadata saves publish no event, so the streamer set is also re-read on
/// this period to pick up newly learned uids.
const RECONCILE_INTERVAL: Duration = Duration::from_secs(30);

/// Reconnect backoff: doubling from the first to the last value.
const FIRST_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// The backoff's cap while BIGO refuses the login. A refusal that follows an
/// address change can pass within minutes, so it is retried well before
/// [`SLOW_RETRY`], but a lasting one at most this often.
const MAX_REFUSED_BACKOFF: Duration = Duration::from_secs(5 * 60);

/// A connection that lived this long resets the backoff and ends an outage.
/// Shorter-lived ones keep doubling the backoff, so rust-srec and the BIGO app
/// signed in with the same account do not evict each other every few seconds,
/// and keep the outage running, so such a cycle still alerts.
const STABLE_CONNECTION: Duration = Duration::from_secs(60);

/// Retry period after an answer that trying again soon would not change: BIGO
/// still sees the account as signed out after a refresh. A settings change, a
/// new login included, or a manual reconnect retries at once.
const SLOW_RETRY: Duration = Duration::from_secs(15 * 60);

/// Starts in a row that checks found on subscribed streamers without a
/// push, after which pushes count as not arriving. BIGO may drop a single
/// notice; several in a row with none in between mean the account receives
/// none, usually because it is also signed in to the BIGO app or its live
/// notifications are off.
const NOT_ARRIVING_AFTER: u32 = 3;

/// How long the listener may stay disconnected before the notification
/// channels hear of it. Reconnecting after a dropped connection takes
/// seconds, so only an outage that the backoff or [`SLOW_RETRY`] keeps going
/// alerts. The alert's text in `rust-srec/crates/srec-notify/locales/` and
/// the status's `down_since` documentation name this duration.
const DOWN_ALERT_AFTER: Duration = Duration::from_secs(5 * 60);

/// Bound on refreshing a signed-out account.
const REFRESH_DEADLINE: Duration = Duration::from_secs(60);

/// The shortest gap between two status change notices, so following many
/// streamers after a connect does not make clients refetch at that rate.
const STATUS_PUBLISH_INTERVAL: Duration = Duration::from_secs(1);

/// The listener's connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListenerState {
    /// Notifications are off.
    Disabled,
    /// Connecting or reconnecting.
    Connecting,
    Connected,
    /// Not connected, and waiting before the next attempt or for a settings
    /// change; `reason` and `message` say why.
    Error,
}

/// How a Bigo streamer's start is noticed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitoringMethod {
    Notifications,
    Polling,
}

/// Why a Bigo streamer relies on polling alone. The first five also say why
/// the listener is not connected; `NotificationsNotArriving` applies while it
/// is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PollingReason {
    /// The platform's `batch_detection` is off.
    NotificationsOff,
    /// No `notification_account` is chosen.
    NoAccount,
    /// The chosen account is missing, disabled or not a Bigo account.
    AccountUnusable,
    /// BIGO sees the account as signed out.
    SignedOut,
    /// The listener is connecting or waiting to reconnect.
    Disconnected,
    StreamerDisabled,
    /// A template or the streamer turned `batch_detection` off.
    BatchDetectionOff,
    /// The streamer is checked by Streamlink rather than the Bigo extractor.
    StreamlinkExtractor,
    /// No individual check has stored the streamer's uid yet.
    UidUnknown,
    /// The follow and live-notice requests are sent but not answered yet,
    /// or BIGO did not answer them and they are sent again shortly.
    Subscribing,
    /// BIGO refused the follow or the live notices; they are asked again
    /// shortly.
    FollowRefused,
    /// BIGO confirmed the subscription but sent no push for the latest
    /// starts that checks found, and none has arrived since.
    NotificationsNotArriving,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StreamerNotificationMethod {
    pub streamer_id: String,
    pub method: MonitoringMethod,
    /// Set exactly when `method` is `polling`.
    pub reason: Option<PollingReason>,
}

/// What `GET /api/config/platforms/bigo/notifications` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BigoNotificationStatus {
    /// The Bigo platform configuration, absent when there is none.
    pub platform_id: Option<String>,
    pub state: ListenerState,
    /// Why the listener is not connected, or `notifications_not_arriving`
    /// while it is connected but BIGO sends no pushes; absent otherwise.
    pub reason: Option<PollingReason>,
    /// The last error, absent while connected.
    pub message: Option<String>,
    /// Streamers whose follow and live notices BIGO confirmed on the current
    /// connection.
    pub subscribed: usize,
    /// Enabled streamers that use notifications unless something stops them.
    pub total: usize,
    /// Every Bigo streamer, disabled ones included.
    pub streamers: Vec<StreamerNotificationMethod>,
    /// Starts that a check found on a subscribed streamer without a push from
    /// BIGO, for the current notification account. Usually the account's own
    /// live notification setting in BIGO is off.
    pub missed_pushes: u64,
    /// When the latest of those was found.
    pub last_missed_at: Option<Timestamp>,
    /// When the listener lost its connection, or began connecting, once it
    /// has been disconnected for more than 5 minutes; absent before then and
    /// while connected.
    pub down_since: Option<Timestamp>,
}

/// The listener's state as the status reports it.
#[derive(Debug, Clone)]
struct ListenerStatus {
    platform_id: Option<String>,
    state: ListenerState,
    reason: Option<PollingReason>,
    message: Option<String>,
    missed_pushes: u64,
    last_missed_at: Option<Timestamp>,
    /// Set while the settings name an account and the listener is not
    /// connected.
    outage: Option<Outage>,
    /// When the last manual restart request was accepted, for throttling.
    last_restart: Option<Instant>,
}

/// A stretch of time an account's listener spends disconnected.
#[derive(Debug, Clone, Copy)]
struct Outage {
    started: Instant,
    since: Timestamp,
    /// Whether the notification channels heard of it.
    alerted: bool,
}

impl ListenerStatus {
    /// Starts an outage unless one is running.
    fn down(&mut self, now: Instant) {
        self.outage.get_or_insert(Outage {
            started: now,
            since: Timestamp::now(),
            alerted: false,
        });
    }

    /// When the running outage is due an alert, unless it had one.
    fn alert_at(&self) -> Option<Instant> {
        self.outage
            .filter(|outage| !outage.alerted)
            .map(|outage| outage.started + DOWN_ALERT_AFTER)
    }

    /// Marks the running outage as alerted if it lasted [`DOWN_ALERT_AFTER`]
    /// and had no alert yet. Returns whether it did.
    fn take_alert(&mut self, now: Instant) -> bool {
        match &mut self.outage {
            Some(outage)
                if !outage.alerted
                    && now.saturating_duration_since(outage.started) >= DOWN_ALERT_AFTER =>
            {
                outage.alerted = true;
                true
            }
            _ => false,
        }
    }

    /// Ends the running outage. Returns whether it had an alert, which its
    /// end then answers.
    fn up(&mut self) -> bool {
        self.outage.take().is_some_and(|outage| outage.alerted)
    }
}

/// The Bigo platform's notification settings as the listener acts on them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Settings {
    /// Not read yet.
    Unknown,
    /// `batch_detection` is off, or there is no Bigo platform.
    Off,
    NoAccount,
    /// The chosen profile is missing, disabled or not a Bigo account.
    Unusable {
        id: String,
    },
    /// The account's profile id, row version and route. Any edit of the
    /// profile, a new login included, changes the version, and a proxy
    /// change the route; either starts the connection over.
    Account {
        id: String,
        version: i64,
        route: ResolvedRoute,
    },
}

/// Callback used by [`BigoNotifications`] to request an immediate check for a
/// streamer when a live push arrives.
pub trait BigoCheckTrigger: Send + Sync {
    fn request_check(&self, streamer_id: &str);
}

/// What the listener needs from the rest of the backend.
#[derive(Clone)]
pub struct BigoNotificationDeps {
    pub config_service: Arc<ConfigService<SqlxConfigRepository, SqlxStreamerRepository>>,
    pub streamer_manager: Arc<StreamerManager<SqlxStreamerRepository>>,
    pub credentials: Arc<CredentialExecutionService>,
    pub feedback: Arc<dyn BigoCheckTrigger>,
    pub notifications: Arc<dyn RuntimeAlertSink>,
}

/// Capacity of queued `PJoinChannel2` room lookups waiting for the listener
/// loop to send them over Linkd.
const JOIN_QUEUE_CAPACITY: usize = 64;

struct JoinRequest {
    room_id: u64,
    reply: oneshot::Sender<Result<Channel, NativeError>>,
}

struct ActiveSession {
    account_uid: u32,
    proxy: Option<DanmuProxy>,
    joins: mpsc::Sender<JoinRequest>,
}

/// Clears the shared [`ActiveSession`] slot as soon as `session()` exits or is
/// cancelled, so room lookups never enqueue onto a dead Linkd loop.
struct ActiveSessionGuard<'a> {
    slot: &'a Mutex<Option<ActiveSession>>,
}

impl<'a> ActiveSessionGuard<'a> {
    fn install(
        slot: &'a Mutex<Option<ActiveSession>>,
        account_uid: u32,
        proxy: Option<DanmuProxy>,
        joins: mpsc::Sender<JoinRequest>,
    ) -> Self {
        *slot.lock() = Some(ActiveSession {
            account_uid,
            proxy,
            joins,
        });
        Self { slot }
    }
}

impl Drop for ActiveSessionGuard<'_> {
    fn drop(&mut self) {
        *self.slot.lock() = None;
    }
}

/// Live notifications for Bigo streamers; see the module documentation.
pub struct BigoNotifications {
    rule: Mutex<Rule>,
    listener: Mutex<ListenerStatus>,
    /// Live Linkd session currently accepting multiplexed `PJoinChannel2` room
    /// lookups.
    active_session: Mutex<Option<ActiveSession>>,
    /// A check became due sooner than the housekeeping task waits for.
    schedule: Notify,
    /// New uids to subscribe.
    subscriptions: Notify,
    /// Signal bumped by manual restarts or automatic session refreshes so
    /// active, connecting, or waiting sessions restart without losing a wakeup.
    restart: watch::Sender<RestartSignal>,
    /// The status may have changed.
    status_changed: Notify,
    /// Bumped when the status changed, at most every
    /// [`STATUS_PUBLISH_INTERVAL`].
    changes: watch::Sender<u64>,
    /// Where alerts go; set when the listener starts.
    alerts: OnceLock<Arc<dyn RuntimeAlertSink>>,
}

impl Default for BigoNotifications {
    fn default() -> Self {
        Self {
            rule: Mutex::new(Rule::default()),
            listener: Mutex::new(ListenerStatus {
                platform_id: None,
                state: ListenerState::Disabled,
                reason: Some(PollingReason::NotificationsOff),
                message: None,
                missed_pushes: 0,
                last_missed_at: None,
                outage: None,
                last_restart: None,
            }),
            active_session: Mutex::new(None),
            schedule: Notify::new(),
            subscriptions: Notify::new(),
            restart: watch::Sender::new(RestartSignal::default()),
            status_changed: Notify::new(),
            changes: watch::Sender::new(0),
            alerts: OnceLock::new(),
        }
    }
}

#[async_trait]
impl RoomLookup for BigoNotifications {
    async fn join_channel(
        &self,
        room_id: u64,
        proxy: Option<&DanmuProxy>,
    ) -> Option<Result<Channel, NativeError>> {
        let tx = {
            let active = self.active_session.lock();
            let session = active.as_ref()?;
            if session.proxy.as_ref() != proxy {
                return None;
            }
            session.joins.clone()
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if tx
            .try_send(JoinRequest {
                room_id,
                reply: reply_tx,
            })
            .is_err()
        {
            return None;
        }
        match tokio::time::timeout(ANSWER_TIMEOUT, reply_rx).await {
            Ok(Ok(result)) => Some(result),
            // Session ended before BIGO answered; let the caller fall back to
            // a guest login.
            Ok(Err(_)) => None,
            Err(_) => Some(Err(NativeError::Timeout("the room lookup"))),
        }
    }

    fn session_uid(&self, proxy: Option<&DanmuProxy>) -> Option<u32> {
        let active = self.active_session.lock();
        let session = active.as_ref()?;
        (session.proxy.as_ref() == proxy).then_some(session.account_uid)
    }
}

impl BigoNotifications {
    /// Whether `streamer_id` has an active push recheck window.
    ///
    /// Used by the status prober so push-triggered checks bypass cached batch
    /// offline answers and inspect the room directly.
    pub(crate) fn has_pending_push(&self, streamer_id: &str) -> bool {
        self.rule
            .lock()
            .has_pending_push(streamer_id, Instant::now())
    }

    /// Whether a routine offline poll for `streamer_id` can be answered offline
    /// without contacting BIGO, because live notifications are healthy for this
    /// streamer and a real check confirmed it offline within the configured
    /// safety-check interval.
    pub(crate) fn answers_offline(&self, streamer_id: &str) -> bool {
        self.rule
            .lock()
            .answers_offline(streamer_id, Instant::now())
    }

    /// Records a successful status observation that started at `started`.
    pub(crate) fn checked(
        &self,
        streamer_id: &str,
        started: Instant,
        live: bool,
        check_interval: Duration,
    ) {
        let (missed, was_arriving, arriving) = {
            let mut rule = self.rule.lock();
            let was_arriving = !rule.not_arriving();
            let missed = rule.checked(streamer_id, started, live, check_interval);
            (missed, was_arriving, !rule.not_arriving())
        };
        if !was_arriving && arriving {
            self.notify_notifications_restored();
        }
        if !missed {
            return;
        }
        if was_arriving && !arriving {
            warn!(
                streamer_id,
                missed = NOT_ARRIVING_AFTER,
                "BIGO sent no live notification for the latest Bigo stream starts, so stream starts are noticed only by routine checks until one arrives; check that the notification account is not signed in to the BIGO app and that its live notifications are on"
            );
            self.alert(RuntimeAlert::BigoNotificationsFailing {
                problem: BigoNotificationProblem::NotArriving,
                message: None,
                timestamp: Timestamp::now(),
            });
            if self.listener.lock().state == ListenerState::Connected {
                info!(
                    "Refreshing Bigo live-notification connection once to re-confirm subscriptions after missed pushes"
                );
                self.restart.send_modify(|signal| {
                    signal.generation = signal.generation.wrapping_add(1);
                    signal.kind = RestartKind::Refresh;
                });
            }
        } else if arriving {
            warn!(
                streamer_id,
                "A Bigo streamer went live without a notification from BIGO; check that live notifications are on in the notification account's BIGO settings"
            );
        } else {
            // Reported once, when polling took over.
            debug!(
                streamer_id,
                "A Bigo streamer went live without a notification from BIGO"
            );
        }
        {
            let mut listener = self.listener.lock();
            listener.missed_pushes += 1;
            listener.last_missed_at = Some(Timestamp::now());
        }
        self.status_changed.notify_one();
    }

    pub fn status(&self) -> BigoNotificationStatus {
        let listener = self.listener.lock().clone();
        let (streamers, subscribed, total, not_arriving) = {
            let rule = self.rule.lock();
            let (streamers, subscribed, total) = rule.methods(listener.reason);
            (streamers, subscribed, total, rule.not_arriving())
        };
        BigoNotificationStatus {
            platform_id: listener.platform_id,
            state: listener.state,
            reason: listener
                .reason
                .or((listener.state == ListenerState::Connected && not_arriving)
                    .then_some(PollingReason::NotificationsNotArriving)),
            message: listener.message,
            subscribed,
            total,
            streamers,
            missed_pushes: listener.missed_pushes,
            last_missed_at: listener.last_missed_at,
            // A connection younger than STABLE_CONNECTION keeps the outage
            // running but is not reported as down.
            down_since: listener
                .outage
                .filter(|outage| outage.alerted && listener.state != ListenerState::Connected)
                .map(|outage| outage.since),
        }
    }

    /// Sends `alert` to the runtime alert sink.
    fn alert(&self, alert: RuntimeAlert) {
        if let Some(sink) = self.alerts.get() {
            sink.clone().emit(alert);
        }
    }

    fn notify_notifications_restored(&self) {
        info!("BIGO sends live notifications again, so Bigo streamers use them again");
        self.alert(RuntimeAlert::BigoNotificationsRestored {
            problem: BigoNotificationProblem::NotArriving,
            timestamp: Timestamp::now(),
        });
        self.status_changed.notify_one();
    }

    /// Alerts about the running outage once it lasted [`DOWN_ALERT_AFTER`].
    fn alert_outage(&self) {
        let message = {
            let mut listener = self.listener.lock();
            if !listener.take_alert(Instant::now()) {
                return;
            }
            listener.message.clone()
        };
        warn!(
            after = ?DOWN_ALERT_AFTER,
            message = message.as_deref().unwrap_or_default(),
            "Bigo live notifications have been disconnected for a while; Bigo streamers are polled meanwhile"
        );
        self.alert(RuntimeAlert::BigoNotificationsFailing {
            problem: BigoNotificationProblem::Disconnected,
            message,
            timestamp: Timestamp::now(),
        });
        self.status_changed.notify_one();
    }

    /// Ends the running outage, if any. Only an alerted outage that ends
    /// because a connection lasted [`STABLE_CONNECTION`], rather than because
    /// the settings turned notifications off or switched accounts, sends an
    /// alert that it ended.
    fn end_outage(&self, connected: bool) {
        let alerted = self.listener.lock().up();
        if alerted && connected {
            info!("Bigo live notifications reconnected");
            self.alert(RuntimeAlert::BigoNotificationsRestored {
                problem: BigoNotificationProblem::Disconnected,
                timestamp: Timestamp::now(),
            });
        }
        self.status_changed.notify_one();
    }

    /// Restarts the listener immediately: tears down any active or in-progress
    /// connection, clears missed-notification fallback state and cached
    /// subscriptions, and wakes a waiting listener with backoff reset.
    ///
    /// Ignored when notifications are disabled or lack a usable account, or
    /// within the restart cooldown of the previous manual restart.
    pub fn reconnect(&self) {
        self.reconnect_at(Instant::now());
    }

    fn reconnect_at(&self, now: Instant) -> bool {
        {
            let mut listener = self.listener.lock();
            if listener.state == ListenerState::Disabled
                || matches!(
                    listener.reason,
                    Some(
                        PollingReason::NotificationsOff
                            | PollingReason::NoAccount
                            | PollingReason::AccountUnusable
                    )
                )
            {
                return false;
            }
            if listener
                .last_restart
                .is_some_and(|last| now.saturating_duration_since(last) < RESTART_COOLDOWN)
            {
                debug!(
                    cooldown = ?RESTART_COOLDOWN,
                    "Ignoring manual Bigo notification restart during cooldown"
                );
                return false;
            }
            listener.last_restart = Some(now);
        }
        info!("Manual restart of Bigo live-notification listener requested");
        self.rule.lock().manual_restart();
        self.restart.send_modify(|signal| {
            signal.generation = signal.generation.wrapping_add(1);
            signal.kind = RestartKind::Manual;
        });
        self.status_changed.notify_one();
        true
    }

    /// Wakes when [`Self::status`] may have changed.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn set_listener(
        &self,
        state: ListenerState,
        reason: Option<PollingReason>,
        message: Option<String>,
    ) {
        {
            let mut listener = self.listener.lock();
            listener.state = state;
            listener.reason = reason;
            listener.message = message;
        }
        self.status_changed.notify_one();
    }

    /// Starts the listener and its housekeeping under `supervisor`.
    pub fn spawn(
        self: &Arc<Self>,
        deps: BigoNotificationDeps,
        supervisor: &TaskSupervisor,
        cancel: CancellationToken,
    ) {
        self.alerts.get_or_init(|| deps.notifications.clone());
        let (settings_tx, settings_rx) = watch::channel(Settings::Unknown);
        // Either task ending stops the other.
        let cancel = cancel.child_token();
        let stop = Stop {
            notifications: self.clone(),
            cancel: cancel.clone(),
        };
        let this = self.clone();
        let housekeeping_deps = deps.clone();
        let housekeeping_cancel = cancel.clone();
        let housekeeping_stop = stop.clone();
        supervisor.spawn("bigo notification housekeeping", async move {
            let _stop = housekeeping_stop;
            this.housekeeping(housekeeping_deps, settings_tx, housekeeping_cancel)
                .await;
        });
        let this = self.clone();
        supervisor.spawn("bigo notification listener", async move {
            let _stop = stop;
            this.listen(deps, settings_rx, cancel).await;
        });
    }

    /// Keeps the streamer set and settings current, asks `ActorRegistry` for
    /// the checks pushes are due, and publishes status changes.
    async fn housekeeping(
        &self,
        deps: BigoNotificationDeps,
        settings: watch::Sender<Settings>,
        cancel: CancellationToken,
    ) {
        let mut events = deps.config_service.subscribe();
        let mut events_open = true;
        let mut reconcile = tokio::time::interval(RECONCILE_INTERVAL);
        reconcile.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut dirty = true;
        let mut published: Option<BigoNotificationStatus> = None;
        let mut publish_at: Option<Instant> = None;
        let mut last_publish: Option<Instant> = None;
        loop {
            if dirty {
                dirty = false;
                if let Some(current) = self.reconcile(&deps).await {
                    settings.send_if_modified(|settings| {
                        let changed = *settings != current;
                        *settings = current;
                        changed
                    });
                }
            }
            let due = self.rule.lock().next_due();
            let alert_at = self.listener.lock().alert_at();
            tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                () = sleep_until(alert_at.unwrap_or_else(Instant::now)), if alert_at.is_some() => {
                    self.alert_outage();
                }
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    let (due, restored) = {
                        let mut rule = self.rule.lock();
                        let not_arriving = rule.not_arriving();
                        let due = rule.take_due(Instant::now());
                        (due, not_arriving && !rule.not_arriving())
                    };
                    if restored {
                        self.notify_notifications_restored();
                    }
                    for streamer_id in due {
                        debug!(%streamer_id, "Checking a streamer BIGO reported live");
                        deps.feedback.request_check(&streamer_id);
                    }
                }
                () = self.schedule.notified() => {}
                event = events.recv(), if events_open => match event {
                    Ok(event) => {
                        dirty = self.affects(&deps, &event);
                        // A burst of events costs one reconciliation.
                        while let Ok(event) = events.try_recv() {
                            dirty = dirty || self.affects(&deps, &event);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => dirty = true,
                    Err(broadcast::error::RecvError::Closed) => events_open = false,
                },
                _ = reconcile.tick() => dirty = true,
                () = self.status_changed.notified() => {
                    let now = Instant::now();
                    publish_at.get_or_insert_with(|| {
                        last_publish.map_or(now, |last| (last + STATUS_PUBLISH_INTERVAL).max(now))
                    });
                }
                () = sleep_until(publish_at.unwrap_or_else(Instant::now)), if publish_at.is_some() => {
                    publish_at = None;
                    last_publish = Some(Instant::now());
                    let status = self.status();
                    if published.as_ref() != Some(&status) {
                        published = Some(status);
                        self.changes.send_modify(|generation| *generation = generation.wrapping_add(1));
                    }
                }
            }
        }
    }

    /// Re-reads the Bigo platform and its streamers, and returns the settings
    /// the listener should follow. `None` keeps the current settings: a
    /// failed read must not drop a working connection.
    async fn reconcile(&self, deps: &BigoNotificationDeps) -> Option<Settings> {
        let platform = match deps
            .config_service
            .get_platform_config_by_name(PLATFORM)
            .await
        {
            Ok(platform) => platform,
            Err(crate::Error::Core(CoreError::NotFound { .. })) => {
                self.listener.lock().platform_id = None;
                {
                    let mut rule = self.rule.lock();
                    rule.set_streamers(HashMap::new());
                    rule.set_safety_check(DEFAULT_SAFETY_CHECK);
                }
                self.status_changed.notify_one();
                return Some(Settings::Off);
            }
            Err(error) => {
                warn!(%error, "Could not read the Bigo platform configuration");
                return None;
            }
        };
        let (enabled, account, safety_check) =
            notification_settings(platform.platform_specific_config.as_deref());
        self.rule.lock().set_safety_check(safety_check);
        let settings = match (enabled, account) {
            (false, _) => Settings::Off,
            (true, None) => Settings::NoAccount,
            (true, Some(id)) => {
                let repository = deps.credentials.repository();
                let read = async {
                    match repository.get(&id).await {
                        Ok(profile)
                            if profile.enabled && profile.platform_config_id == platform.id =>
                        {
                            let route = repository.account_route(&profile, None).await?;
                            Ok(Some((profile.version, route)))
                        }
                        Ok(_) | Err(srec_sqlite::DbError::Core(CoreError::NotFound { .. })) => {
                            Ok(None)
                        }
                        Err(error) => Err(error),
                    }
                };
                match read.await {
                    Ok(Some((version, route))) => Settings::Account { id, version, route },
                    Ok(None) => Settings::Unusable { id },
                    Err(error) => {
                        warn!(profile_id = %id, %error, "Could not read the notification account");
                        return None;
                    }
                }
            }
        };

        let mut members = HashMap::new();
        for streamer in deps.streamer_manager.get_by_platform(&platform.id) {
            // Streamers can only opt out of a setting the platform turns on.
            let opted_out = if enabled {
                match deps
                    .config_service
                    .get_config_for_streamer(&streamer.id)
                    .await
                {
                    Ok(config)
                        if !super::batch_detection_enabled(config.platform_extras.as_ref()) =>
                    {
                        Some(PollingReason::BatchDetectionOff)
                    }
                    Ok(config) if config.extractor == ExtractorSelection::Streamlink => {
                        Some(PollingReason::StreamlinkExtractor)
                    }
                    Ok(_) => None,
                    Err(error) => {
                        debug!(streamer_id = %streamer.id, %error, "Streamer configuration not readable");
                        None
                    }
                }
            } else {
                None
            };
            let excluded =
                opted_out.or((!streamer.is_active()).then_some(PollingReason::StreamerDisabled));
            members.insert(
                streamer.id.clone(),
                Member {
                    uid: stored_uid(streamer.platform_metadata.as_deref()),
                    bigo_id: site_id_from_url(&streamer.url),
                    avatar_key: streamer
                        .avatar_url
                        .as_deref()
                        .and_then(normalize_avatar_key),
                    excluded,
                },
            );
        }
        if self.rule.lock().set_streamers(members) {
            self.subscriptions.notify_one();
        }
        self.listener.lock().platform_id = Some(platform.id);
        self.status_changed.notify_one();
        Some(settings)
    }

    /// Resets per-account diagnostics, refresh throttling, and rule state when
    /// the configured notification account profile changes or is cleared.
    fn apply_account_change(
        &self,
        account: &mut Option<String>,
        current: &Settings,
        backoff: &mut Duration,
        last_refresh: &mut Option<Instant>,
    ) {
        // Whether pushes arrive, and whether a sign-out refresh cooldown or
        // outage applies, are properties of the account profile, so choosing
        // another one (or none) starts them over.
        let current_account = match current {
            Settings::Account { id, .. } | Settings::Unusable { id } => Some(id.clone()),
            Settings::Unknown | Settings::Off | Settings::NoAccount => None,
        };
        if current_account != *account {
            *account = current_account;
            *backoff = FIRST_BACKOFF;
            *last_refresh = None;
            self.rule.lock().account_changed();
            {
                let mut listener = self.listener.lock();
                listener.message = None;
                listener.missed_pushes = 0;
                listener.last_missed_at = None;
                let _ = listener.up();
            }
            self.status_changed.notify_one();
        }
        if !matches!(current, Settings::Account { .. } | Settings::Unknown) {
            self.end_outage(false);
        }
    }

    /// Marks the listener connected for `account_uid`. If the same profile was
    /// re-logged in with a different BIGO account, per-account missed-push
    /// counters are also cleared alongside the rule's cached subscriptions.
    fn on_connected(&self, connected_at: Instant, account_uid: u32) {
        let switched_uid = self.rule.lock().connected(connected_at, account_uid);
        {
            let mut listener = self.listener.lock();
            listener.state = ListenerState::Connected;
            listener.reason = None;
            listener.message = None;
            if switched_uid {
                listener.missed_pushes = 0;
                listener.last_missed_at = None;
            }
        }
        self.status_changed.notify_one();
    }

    /// Runs the connection the settings ask for, starting over whenever they
    /// change.
    async fn listen(
        &self,
        deps: BigoNotificationDeps,
        mut settings: watch::Receiver<Settings>,
        cancel: CancellationToken,
    ) {
        let mut backoff = FIRST_BACKOFF;
        let mut last_refresh = None;
        let mut account = None;
        let mut restart = self.restart.subscribe();
        loop {
            let current = settings.borrow_and_update().clone();
            self.apply_account_change(&mut account, &current, &mut backoff, &mut last_refresh);
            // How long to wait before trying again; `None` waits for a
            // settings change.
            let retry = match current {
                Settings::Unknown => None,
                Settings::Off => {
                    self.set_listener(
                        ListenerState::Disabled,
                        Some(PollingReason::NotificationsOff),
                        None,
                    );
                    None
                }
                Settings::NoAccount => {
                    self.set_listener(ListenerState::Error, Some(PollingReason::NoAccount), None);
                    None
                }
                Settings::Unusable { .. } => {
                    self.set_listener(
                        ListenerState::Error,
                        Some(PollingReason::AccountUnusable),
                        Some("The account is missing, disabled or not a Bigo account".to_owned()),
                    );
                    None
                }
                Settings::Account { id, route, .. } => {
                    let message = {
                        let mut listener = self.listener.lock();
                        listener.down(Instant::now());
                        if listener.reason == Some(PollingReason::AccountUnusable) {
                            listener.message = None;
                        }
                        listener.message.clone()
                    };
                    self.set_listener(
                        ListenerState::Connecting,
                        Some(PollingReason::Disconnected),
                        message,
                    );
                    let mut session = Session {
                        profile_id: &id,
                        route: &route,
                        connected_at: None,
                        last_refresh: &mut last_refresh,
                    };
                    let ended = tokio::select! {
                        () = cancel.cancelled() => return,
                        ended = self.session(&deps, &mut session, &mut settings, &mut restart) => ended,
                    };
                    self.rule.lock().disconnected();
                    // The outage starts when the connection is lost, not
                    // after the wait before the next attempt.
                    self.listener.lock().down(Instant::now());
                    let lived = session.connected_at.map(|at| at.elapsed());
                    match ended {
                        Ended::SettingsChanged => {
                            let _ = restart.borrow_and_update();
                            backoff = FIRST_BACKOFF;
                            continue;
                        }
                        Ended::ManualRestart => {
                            // Clear any subscription confirmation that may have
                            // arrived while the previous session was winding down.
                            self.rule.lock().manual_restart();
                            backoff = FIRST_BACKOFF;
                            continue;
                        }
                        Ended::Refresh => {
                            // Keep missed-push fallback active so polling continues
                            // until a real push arrives; `Rule::connected` clears
                            // cached subscriptions and re-confirms every streamer.
                            backoff = FIRST_BACKOFF;
                            continue;
                        }
                        Ended::NeedsLogin => {
                            warn!(profile_id = %id, "Bigo notification account needs a new login");
                            self.set_listener(
                                ListenerState::Error,
                                Some(PollingReason::SignedOut),
                                Some("The account needs a new login".to_owned()),
                            );
                            None
                        }
                        Ended::SignedOut(message) => {
                            warn!(profile_id = %id, %message, "Bigo notification account is signed out");
                            self.set_listener(
                                ListenerState::Error,
                                Some(PollingReason::SignedOut),
                                Some(message),
                            );
                            backoff = FIRST_BACKOFF;
                            Some(SLOW_RETRY)
                        }
                        Ended::Blocked(message) => {
                            warn!(profile_id = %id, %message, retry_in = ?SLOW_RETRY, "BIGO restricted the notification account");
                            self.set_listener(
                                ListenerState::Error,
                                Some(PollingReason::Disconnected),
                                Some(message),
                            );
                            backoff = FIRST_BACKOFF;
                            Some(SLOW_RETRY)
                        }
                        Ended::Evicted(message) => {
                            if lived.is_some_and(|lived| lived >= STABLE_CONNECTION) {
                                backoff = MAX_BACKOFF;
                            }
                            let wait = backoff.max(MAX_BACKOFF).min(MAX_REFUSED_BACKOFF);
                            backoff = (wait * 2).min(MAX_REFUSED_BACKOFF);
                            warn!(profile_id = %id, %message, retry_in = ?wait, "BIGO disconnected the notification listener because another session signed in");
                            self.set_listener(
                                ListenerState::Error,
                                Some(PollingReason::Disconnected),
                                Some(message),
                            );
                            Some(wait)
                        }
                        Ended::Refused(message) => {
                            if lived.is_some_and(|lived| lived >= STABLE_CONNECTION) {
                                backoff = FIRST_BACKOFF;
                            }
                            let wait = backoff;
                            backoff = (backoff * 2).min(MAX_REFUSED_BACKOFF);
                            warn!(profile_id = %id, %message, retry_in = ?wait, "BIGO refused the notification login");
                            self.set_listener(
                                ListenerState::Error,
                                Some(PollingReason::Disconnected),
                                Some(message),
                            );
                            Some(wait)
                        }
                        Ended::Failed(message) => {
                            if lived.is_some_and(|lived| lived >= STABLE_CONNECTION) {
                                backoff = FIRST_BACKOFF;
                            }
                            // A refusal before may have raised the backoff
                            // past this cap.
                            let wait = backoff.min(MAX_BACKOFF);
                            backoff = (wait * 2).min(MAX_BACKOFF);
                            warn!(%message, retry_in = ?wait, "Bigo notification connection failed");
                            self.set_listener(
                                ListenerState::Error,
                                Some(PollingReason::Disconnected),
                                Some(message),
                            );
                            Some(wait)
                        }
                    }
                }
            };
            tokio::select! {
                () = cancel.cancelled() => return,
                () = watch_changed(&mut settings) => {
                    let _ = restart.borrow_and_update();
                    backoff = FIRST_BACKOFF;
                }
                () = watch_changed(&mut restart) => {
                    if restart.borrow_and_update().kind == RestartKind::Manual {
                        self.rule.lock().manual_restart();
                    }
                    backoff = FIRST_BACKOFF;
                }
                () = tokio::time::sleep(retry.unwrap_or_default()), if retry.is_some() => {}
            }
        }
    }

    /// One connection: sign in, subscribe, and relay events until it fails or
    /// the settings change.
    async fn session(
        &self,
        deps: &BigoNotificationDeps,
        session: &mut Session<'_>,
        settings: &mut watch::Receiver<Settings>,
        restart: &mut watch::Receiver<RestartSignal>,
    ) -> Ended {
        let profile_id = session.profile_id;
        let connect = async {
            let route = native_route(session.route)?;
            let device_id = device_id(profile_id);
            let cookies = account_cookies(deps, profile_id).await?;
            let mut refreshed = false;
            let ticket = match ticket::account(&route, &cookies, &device_id).await {
                Err(NativeError::SignedOut) => {
                    self.refresh(deps, profile_id, session.last_refresh).await?;
                    refreshed = true;
                    let cookies = account_cookies(deps, profile_id).await?;
                    ticket::account(&route, &cookies, &device_id)
                        .await
                        .map_err(|error| ticket_error(error, true))?
                }
                ticket => ticket.map_err(|error| ticket_error(error, false))?,
            };
            let (listener, ticket) = match Listener::connect(&route, &ticket).await {
                Ok(listener) => (listener, ticket),
                Err(NativeError::AuthRejected { .. }) if !refreshed => {
                    self.refresh(deps, profile_id, session.last_refresh).await?;
                    let cookies = account_cookies(deps, profile_id).await?;
                    let ticket = ticket::account(&route, &cookies, &device_id)
                        .await
                        .map_err(|error| ticket_error(error, true))?;
                    let listener = Listener::connect(&route, &ticket)
                        .await
                        .map_err(connect_error)?;
                    (listener, ticket)
                }
                Err(error) => return Err(connect_error(error)),
            };
            Ok((listener, ticket.uid(), route.proxy))
        };
        let (mut listener, account_uid, session_proxy) = tokio::select! {
            biased;
            () = watch_changed(settings) => return Ended::SettingsChanged,
            () = watch_changed(restart) => {
                return match restart.borrow_and_update().kind {
                    RestartKind::Manual => Ended::ManualRestart,
                    RestartKind::Refresh => Ended::Refresh,
                };
            }
            listener = connect => match listener {
                Ok(connected) => connected,
                Err(ended) => return ended,
            },
        };
        info!(profile_id, "Bigo notification listener connected");
        let (join_tx, mut join_rx) = mpsc::channel(JOIN_QUEUE_CAPACITY);
        let _active_session =
            ActiveSessionGuard::install(&self.active_session, account_uid, session_proxy, join_tx);
        let connected_at = Instant::now();
        session.connected_at = Some(connected_at);
        self.on_connected(connected_at, account_uid);

        let stable_at = Instant::now() + STABLE_CONNECTION;
        let mut stable = false;
        let mut notice_audit = NoticeAudit::start();
        listener.query_show_notice_list(0, SHOW_NOTICE_PAGE_LIMIT);
        let mut pace = tokio::time::interval(SUBSCRIBE_INTERVAL);
        pace.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut in_flight: Option<(u32, Instant)> = None;
        loop {
            // Nothing is sent while a subscription is in flight, so a retry
            // falling due then waits for it.
            let (unsent, retry_at) = if in_flight.is_none() {
                let now = Instant::now();
                let rule = self.rule.lock();
                (rule.has_unsent(now), rule.next_retry(now))
            } else {
                (false, None)
            };
            let in_flight_deadline = in_flight.map(|(_, at)| at + SUBSCRIBE_TIMEOUT);
            tokio::select! {
                biased;
                () = watch_changed(settings) => return Ended::SettingsChanged,
                () = watch_changed(restart) => {
                    return match restart.borrow_and_update().kind {
                        RestartKind::Manual => Ended::ManualRestart,
                        RestartKind::Refresh => Ended::Refresh,
                    };
                }
                () = sleep_until(stable_at), if !stable => {
                    stable = true;
                    self.end_outage(true);
                }
                event = listener.next_event() => match event {
                    Ok(Event::Live(notice)) => {
                        debug!(
                            uid = ?notice.uid,
                            bigo_id = ?notice.bigo_id,
                            avatars = notice.avatars.len(),
                            "BIGO reported a stream start"
                        );
                        let restored = {
                            let mut rule = self.rule.lock();
                            let not_arriving = rule.not_arriving();
                            rule.pushed(&notice, Instant::now());
                            not_arriving && !rule.not_arriving()
                        };
                        self.schedule.notify_one();
                        if restored {
                            self.notify_notifications_restored();
                        }
                    }
                    Ok(Event::Subscribed { uid, result }) => {
                        if in_flight.is_some_and(|(pending_uid, _)| pending_uid == uid) {
                            in_flight = None;
                        }
                        let outcome = self.rule.lock().subscribed(uid, result, Instant::now());
                        if let Err(refusal) = result {
                            let retry_in = outcome.map(|o| o.retry_in);
                            let burst_pause = outcome.and_then(|o| o.burst_pause);
                            if refusal.is_follow_limit_reached() {
                                warn!(
                                    uid,
                                    %refusal,
                                    ?retry_in,
                                    pause_for = ?burst_pause,
                                    "BIGO notification account reached its maximum follow limit; pausing further follows"
                                );
                            } else if let Some(pause) = burst_pause {
                                warn!(
                                    uid,
                                    %refusal,
                                    ?retry_in,
                                    pause_for = ?pause,
                                    "BIGO refused consecutive live-notice subscriptions; pausing further follows temporarily"
                                );
                            } else {
                                warn!(uid, %refusal, ?retry_in, "BIGO refused a live-notice subscription");
                            }
                        }
                        self.status_changed.notify_one();
                    }
                    Ok(Event::ShowNoticeList(Ok(page))) => {
                        let step = notice_audit.on_page(&page);
                        if step.enable_global {
                            warn!(
                                profile_id,
                                account_uid,
                                "BIGO reports global live notifications are disabled for the notification account; attempting to enable them"
                            );
                            listener.set_global_live_notice(true);
                        }
                        if let Some(next_offset) = step.next_offset {
                            listener.query_show_notice_list(next_offset, SHOW_NOTICE_PAGE_LIMIT);
                        } else if step.finished {
                            debug!(
                                profile_id,
                                account_uid,
                                all_enabled = notice_audit.first_page_all_enabled,
                                pages = notice_audit.pages,
                                entries = notice_audit.total_entries,
                                enabled_entries = notice_audit.enabled_entries,
                                "Completed BIGO show-notice list audit"
                            );
                        }
                    }
                    Ok(Event::ShowNoticeList(Err(error))) => {
                        notice_audit.on_error();
                        debug!(
                            profile_id,
                            account_uid,
                            %error,
                            "BIGO show-notice list query failed; continuing with normal subscriptions"
                        );
                    }
                    Ok(Event::GlobalLiveNotice { enabled, result }) => match result {
                        Ok(()) => info!(
                            profile_id,
                            account_uid,
                            enabled,
                            "Updated BIGO account global live-notification setting"
                        ),
                        Err(refusal) => warn!(
                            profile_id,
                            account_uid,
                            enabled,
                            %refusal,
                            "BIGO refused to update the account global live-notification setting; check the notification account's settings in the BIGO app"
                        ),
                    },
                    Err(
                        error @ NativeError::Kicked(LinkdKick::Global {
                            cause: GlobalKickCause::CookieExpired,
                        }),
                    ) => {
                        // Drop the shared session handle before awaiting web
                        // refresh so room lookups do not enqueue onto a kicked
                        // connection.
                        drop(_active_session);
                        if let Err(ended) =
                            self.refresh(deps, profile_id, session.last_refresh).await
                        {
                            return ended;
                        }
                        return Ended::Refused(error.to_string());
                    }
                    Err(error) => return event_error(error),
                },
                Some(request) = join_rx.recv() => {
                    listener.join_channel(request.room_id, request.reply);
                }
                () = sleep_until(in_flight_deadline.unwrap_or_else(Instant::now)), if in_flight_deadline.is_some() => {
                    if let Some((uid, _)) = in_flight.take() {
                        let retry_in = self.rule.lock().unanswered(uid, Instant::now());
                        warn!(
                            uid,
                            timeout = ?SUBSCRIBE_TIMEOUT,
                            ?retry_in,
                            "BIGO did not answer a live-notice subscription in time; moving on to the next streamer"
                        );
                    }
                }
                () = sleep_until(retry_at.unwrap_or_else(Instant::now)), if retry_at.is_some() => {}
                _ = pace.tick(), if unsent => {
                    let next = self.rule.lock().next_subscription(Instant::now());
                    if let Some(uid) = next {
                        listener.subscribe(uid);
                        in_flight = Some((uid, Instant::now()));
                        self.status_changed.notify_one();
                    }
                }
                () = self.subscriptions.notified() => {}
            }
        }
    }

    /// Refreshes the login of an account BIGO sees as signed out, unless
    /// only a new login can help or the listener refreshed it within
    /// [`SLOW_RETRY`]: a refresh that changes the cookies starts the
    /// connection over, which must not refresh again at once.
    async fn refresh(
        &self,
        deps: &BigoNotificationDeps,
        profile_id: &str,
        last_refresh: &mut Option<Instant>,
    ) -> Result<(), Ended> {
        let health = deps
            .credentials
            .repository()
            .health(profile_id)
            .await
            .map_err(|error| Ended::Failed(error.to_string()))?;
        if health.is_some_and(|health| health.validity == CredentialValidity::Invalid) {
            return Err(Ended::NeedsLogin);
        }
        if last_refresh.is_some_and(|at| at.elapsed() < SLOW_RETRY) {
            return Err(Ended::SignedOut(
                "BIGO still sees the account as signed out after a refresh".to_owned(),
            ));
        }
        *last_refresh = Some(Instant::now());
        deps.credentials
            .refresh_profile(profile_id, OperationDeadline::new(REFRESH_DEADLINE))
            .await
            .map_err(|error| match error {
                // The refresh marked the account as needing a new login,
                // which the account list shows.
                crate::Error::Extractor(ExtractorError::Authentication { .. }) => Ended::NeedsLogin,
                error => Ended::Failed(format!(
                    "BIGO sees the account as signed out, and refreshing it failed: {error}"
                )),
            })?;
        Ok(())
    }

    /// Whether the config event may change the streamer set or the settings.
    /// Streamer events count only for Bigo streamers: every state change of
    /// any streamer publishes one.
    fn affects(&self, deps: &BigoNotificationDeps, event: &ConfigUpdateEvent) -> bool {
        match event {
            ConfigUpdateEvent::EngineUpdated { .. }
            | ConfigUpdateEvent::StreamerFiltersUpdated { .. }
            | ConfigUpdateEvent::StreamerErrorCleared { .. } => false,
            ConfigUpdateEvent::StreamerMetadataUpdated { streamer_id }
            | ConfigUpdateEvent::StreamerDeleted { streamer_id }
            | ConfigUpdateEvent::StreamerStateSyncedFromDb { streamer_id, .. } => {
                if self.rule.lock().streamers.contains_key(streamer_id) {
                    return true;
                }
                let platform_id = self.listener.lock().platform_id.clone();
                platform_id.is_some_and(|platform_id| {
                    deps.streamer_manager
                        .get_streamer_snapshot(streamer_id)
                        .is_some_and(|streamer| streamer.platform_config_id == platform_id)
                })
            }
            ConfigUpdateEvent::CredentialMaterialChanged { .. }
            | ConfigUpdateEvent::GlobalUpdated
            | ConfigUpdateEvent::PlatformUpdated { .. }
            | ConfigUpdateEvent::TemplateUpdated { .. } => true,
        }
    }
}

/// Best-effort startup audit of the notification account's `1008413`
/// show-notice list on one Linkd connection.
///
/// Inspects the global live-notification switch on page 0 and requests
/// enabling it (`playerUid = 0, noticeOn = 1`) when off, then walks up to
/// [`MAX_SHOW_NOTICE_PAGES`] pages to summarize enabled anchors. Failures
/// stop the audit without affecting the session or per-streamer subscriptions.
#[derive(Debug, Default)]
struct NoticeAudit {
    active: bool,
    first_page_all_enabled: Option<bool>,
    pages: usize,
    last_offset: i64,
    total_entries: usize,
    enabled_entries: usize,
    global_enable_requested: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct NoticeAuditStep {
    enable_global: bool,
    next_offset: Option<i64>,
    finished: bool,
}

impl NoticeAudit {
    fn start() -> Self {
        Self {
            active: true,
            ..Self::default()
        }
    }

    fn on_page(&mut self, page: &ShowNoticePage) -> NoticeAuditStep {
        if !self.active {
            return NoticeAuditStep {
                enable_global: false,
                next_offset: None,
                finished: false,
            };
        }
        let enable_global = self.pages == 0 && !page.all_enabled && !self.global_enable_requested;
        if self.pages == 0 {
            self.first_page_all_enabled = Some(page.all_enabled);
        }
        if enable_global {
            self.global_enable_requested = true;
        }
        self.pages += 1;
        self.total_entries += page.entries.len();
        self.enabled_entries += page.entries.iter().filter(|entry| entry.enabled).count();

        let continue_paging = !page.last_page
            && page.entries.len() >= SHOW_NOTICE_PAGE_LIMIT as usize
            && page.next_offset != self.last_offset
            && self.pages < MAX_SHOW_NOTICE_PAGES;
        if continue_paging {
            self.last_offset = page.next_offset;
            NoticeAuditStep {
                enable_global,
                next_offset: Some(page.next_offset),
                finished: false,
            }
        } else {
            self.active = false;
            NoticeAuditStep {
                enable_global,
                next_offset: None,
                finished: true,
            }
        }
    }

    fn on_error(&mut self) {
        self.active = false;
    }
}

/// What one connection works with.
struct Session<'a> {
    profile_id: &'a str,
    route: &'a ResolvedRoute,
    /// Set once Linkd accepted the login.
    connected_at: Option<Instant>,
    /// When the listener last refreshed the account, across connections.
    last_refresh: &'a mut Option<Instant>,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum RestartKind {
    #[default]
    Manual,
    Refresh,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct RestartSignal {
    generation: u64,
    kind: RestartKind,
}

/// Why a connection ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    SettingsChanged,
    ManualRestart,
    /// Single automatic refresh triggered when pushes stop arriving.
    Refresh,
    /// BIGO sees the account as signed out, and the account is marked as
    /// needing a new login; waits for a settings change.
    NeedsLogin,
    /// BIGO sees the account as signed out after a refresh.
    SignedOut(String),
    /// BIGO reported the account blacklisted, frozen, deleted, or compromised;
    /// retried only on [`SLOW_RETRY`] until settings change or manual restart.
    Blocked(String),
    /// BIGO disconnected this session because another client signed in with
    /// the same account; waits at least [`MAX_BACKOFF`] (30 s) up to
    /// [`MAX_REFUSED_BACKOFF`] (5 min) to avoid evicting the other client.
    Evicted(String),
    /// BIGO refused the login, as it does after an address change or a
    /// sign-in elsewhere, or rejected the account.
    Refused(String),
    /// Anything else; retried after the backoff.
    Failed(String),
}

/// Maps a `ticket::account` error to the listener's reconnect policy.
///
/// WAF/rate-limit refusals (`403`/`412`/`429`) use [`Ended::Refused`] so
/// reconnects back off up to [`MAX_REFUSED_BACKOFF`] (5 min) instead of
/// retrying every [`MAX_BACKOFF`] (30 s).
fn ticket_error(error: NativeError, after_refresh: bool) -> Ended {
    match error {
        NativeError::SignedOut if after_refresh => {
            Ended::SignedOut("BIGO still sees the account as signed out after a refresh".to_owned())
        }
        NativeError::TicketRefused(_) => Ended::Refused(error.to_string()),
        error => Ended::Failed(error.to_string()),
    }
}

/// Maps a `Listener::connect` error to the listener's reconnect policy.
fn connect_error(error: NativeError) -> Ended {
    match error {
        // BIGO allows one app session per account, so for an account result 10
        // can follow an address change or another active session.
        NativeError::IpRestricted => Ended::Refused(format!(
            "{error}, or the account being signed in elsewhere, such as in the BIGO app"
        )),
        NativeError::AuthRejected { .. } => Ended::SignedOut(error.to_string()),
        NativeError::LoginRestricted(
            LoginRestriction::AppBlacklist
            | LoginRestriction::UserBlacklist
            | LoginRestriction::UserWhitelist,
        ) => Ended::Blocked(error.to_string()),
        NativeError::LoginRestricted(LoginRestriction::ExceedUserLimits)
        | NativeError::Rejected { .. } => Ended::Refused(error.to_string()),
        error => Ended::Failed(error.to_string()),
    }
}

/// Maps a `Listener::next_event` error to the listener's reconnect policy.
fn event_error(error: NativeError) -> Ended {
    match error {
        NativeError::Kicked(LinkdKick::Im { .. }) => Ended::Refused(error.to_string()),
        NativeError::Kicked(LinkdKick::Global { cause }) => match cause {
            GlobalKickCause::CookieExpired => Ended::SignedOut(error.to_string()),
            GlobalKickCause::Blacklist
            | GlobalKickCause::UserFrozen
            | GlobalKickCause::AccountFrozen
            | GlobalKickCause::AccountDeletedOrConflict
            | GlobalKickCause::AccountHacked => Ended::Blocked(error.to_string()),
            GlobalKickCause::OtherLogin
            | GlobalKickCause::LowLevelLogin
            | GlobalKickCause::WebLogin
            | GlobalKickCause::Other(_) => Ended::Evicted(error.to_string()),
        },
        error => Ended::Failed(error.to_string()),
    }
}

/// Held by both tasks. When either ends, on shutdown or by a panic, it stops
/// the other and drops the connection's subscriptions, so no streamer is
/// reported as subscribed on a connection no task runs any more.
#[derive(Clone)]
struct Stop {
    notifications: Arc<BigoNotifications>,
    cancel: CancellationToken,
}

impl Drop for Stop {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.notifications.rule.lock().disconnected();
        // Only shutdown and a panic end the tasks, and after shutdown no one
        // reads the status.
        self.notifications.set_listener(
            ListenerState::Error,
            Some(PollingReason::Disconnected),
            Some("Live notifications stopped after an internal error; restarting rust-srec resumes them".to_owned()),
        );
    }
}

/// The account's cookies.
async fn account_cookies(deps: &BigoNotificationDeps, profile_id: &str) -> Result<String, Ended> {
    let profile = deps
        .credentials
        .repository()
        .get(profile_id)
        .await
        .map_err(|error| Ended::Failed(error.to_string()))?;
    Ok(profile
        .material()
        .map_err(|error| Ended::Failed(error.to_string()))?
        .cookies)
}

/// The native connection's route for the account's resolved one.
fn native_route(route: &ResolvedRoute) -> Result<Route, Ended> {
    let client = crate::credentials::provider_client(&route.target)
        .map_err(|error| Ended::Failed(error.to_string()))?;
    let proxy =
        crate::proxies::danmu_proxy_for_route(route, crate::proxies::SystemProxy::current())
            .map_err(|error| Ended::Failed(error.to_string()))?;
    Ok(Route::new(client, proxy))
}

/// Waits for a `watch::Receiver` update. Never returns once the sender is
/// dropped (which only happens on shutdown).
async fn watch_changed<T>(rx: &mut watch::Receiver<T>) {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// `batch_detection`, `notification_account`, and
/// `notification_safety_check_secs` from the platform row's options.
fn notification_settings(
    platform_specific_config: Option<&str>,
) -> (bool, Option<String>, Duration) {
    let Some(options) = platform_specific_config
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
    else {
        return (false, None, DEFAULT_SAFETY_CHECK);
    };
    let enabled = super::batch_detection_enabled(Some(&options));
    let account = options
        .get("notification_account")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let safety_check = options
        .get("notification_safety_check_secs")
        .and_then(serde_json::Value::as_u64)
        .filter(|&secs| secs >= MIN_SAFETY_CHECK_SECS)
        .map(|secs| Duration::from_secs(secs.min(MAX_SAFETY_CHECK_SECS)))
        .unwrap_or(DEFAULT_SAFETY_CHECK);
    (enabled, account, safety_check)
}

/// The uid a Bigo check stored, however old: a broadcaster's uid does not
/// change, and a wrong one only costs a follow.
fn stored_uid(raw: Option<&str>) -> Option<u32> {
    let stored: StoredPlatformMetadata = serde_json::from_str(raw?).ok()?;
    metadata_uid(&stored.metadata)
}

/// A device id in the website's form, derived from the profile id so it stays
/// the same across connections without being stored.
fn device_id(profile_id: &str) -> String {
    Sha256::digest(profile_id.as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

mod rule;
#[cfg(test)]
mod tests;
use rule::*;
