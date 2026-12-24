//! Pure notification-vs-polling state machine (`Rule`) for Bigo live notices.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use platforms_parser::extractor::platforms::bigo::native::listener::{LiveNotice, Refusal};
use tokio::time::Instant;

use super::{
    DEFAULT_SAFETY_CHECK, FIRST_SUBSCRIBE_RETRY, MAX_SUBSCRIBE_RETRY, MonitoringMethod,
    NOT_ARRIVING_AFTER, PAIR_WINDOW, PENDING_LIMIT, PollingReason, RECHECKS,
    SUBSCRIBE_REFUSAL_BURST_THRESHOLD, StreamerNotificationMethod, missed_push_window,
};

/// Maximum number of recent unnamed/named notice hints retained for avatar
/// pairing on a single connection.
const MAX_NOTICE_HINTS: usize = 128;

/// A Bigo streamer as the last reconciliation saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) uid: Option<u32>,
    /// Public Bigo id from the streamer's URL (`bigo_id`), matched when a
    /// notice carries `bigo_id` without a numeric uid.
    pub(super) bigo_id: Option<String>,
    /// Normalized `host + path` key of the streamer's stored avatar URL, used
    /// to target an unpaired avatar-only notice.
    pub(super) avatar_key: Option<String>,
    /// Why the streamer is never subscribed.
    pub(super) excluded: Option<PollingReason>,
}

#[derive(Debug)]
pub(super) struct Entry {
    member: Member,
    /// When the streamer's latest successful individual check started.
    last_check: Option<Instant>,
    /// Whether that check found the stream live, filtered out included.
    last_live: bool,
    /// When the latest push that may have been this streamer's arrived.
    last_push: Option<Instant>,
}

impl Entry {
    fn new(member: Member) -> Self {
        Self {
            member,
            last_check: None,
            last_live: false,
            last_push: None,
        }
    }
}

/// A streamer's subscription on the current account. `failures` counts the
/// attempts in a row that BIGO refused or did not answer, which sets the wait
/// before the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Subscription {
    Sent {
        failures: u32,
    },
    Acknowledged(Instant),
    /// The latest attempt failed; it is sent again at `retry_at`.
    Failed {
        refused: bool,
        failures: u32,
        retry_at: Instant,
    },
}

/// Checks a push asked for.
#[derive(Debug)]
pub(super) struct Pending {
    /// Until then, a nameless push does not wake the streamer again.
    until: Instant,
    /// Times at which `ActorRegistry` is asked for a check, earliest first.
    checks: VecDeque<Instant>,
}

/// An unnamed live push waiting briefly for its companion named push (matched
/// by normalized avatar key when present) before waking matching streamers.
#[derive(Debug)]
struct UnnamedHint {
    dedup_key: Option<(u32, i32, i32)>,
    avatars: Vec<String>,
    deadline: Instant,
    resolved: bool,
}

/// A recently received named live push remembered for [`PAIR_WINDOW`] so a
/// companion unnamed push that arrives second pairs without extra checks.
#[derive(Debug)]
struct NamedDetail {
    avatars: Vec<String>,
    deadline: Instant,
    paired: bool,
}

/// Retry timings returned when BIGO explicitly refuses a subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SubscribeRefusal {
    /// Wait before retrying this specific streamer uid.
    pub(super) retry_in: Duration,
    /// Connection-wide pause on starting further subscriptions, set once
    /// consecutive refusals reach [`SUBSCRIBE_REFUSAL_BURST_THRESHOLD`].
    pub(super) burst_pause: Option<Duration>,
}

/// Which polls are answered offline, which checks a push asks for, and which
/// starts came without one. Time is passed in, so the rule is tested without a
/// clock.
#[derive(Debug)]
pub(super) struct Rule {
    pub(super) streamers: HashMap<String, Entry>,
    /// Longest time a subscribed streamer goes without a real check while its
    /// offline polls are answered from live notifications.
    safety_check: Duration,
    /// When the current Linkd connection signed in; `None` while disconnected.
    connected_at: Option<Instant>,
    /// Numeric BIGO uid of the account whose confirmed subscriptions live in
    /// `subscriptions`.
    account_uid: Option<u32>,
    /// Subscriptions for `account_uid`, by streamer uid. Confirmed entries
    /// survive reconnects for the same account; in-flight and refused entries
    /// are dropped on disconnect so they are retried.
    subscriptions: HashMap<u32, Subscription>,
    /// Consecutive explicit subscription refusals on the current connection.
    consecutive_subscribe_refusals: u32,
    /// Temporary connection-wide pause on sending new subscriptions after a
    /// streak of consecutive refusals.
    subscribe_paused_until: Option<Instant>,
    pending: HashMap<String, Pending>,
    /// Unnamed pushes waiting up to [`PAIR_WINDOW`] to pair with a named push.
    unnamed_hints: Vec<UnnamedHint>,
    /// Recent named pushes kept for [`PAIR_WINDOW`] to pair with a late
    /// unnamed push.
    named_details: Vec<NamedDetail>,
    /// Fallback wake deadline used only if `unnamed_hints` overflows.
    wake_all_overflow: Option<Instant>,
    /// Starts found without a push since the last push attributed to a
    /// monitored streamer, and the streamers they were found on. They concern
    /// the account rather than a connection, so reconnecting keeps them;
    /// choosing another account clears them.
    missed_in_a_row: u32,
    missed_streamers: HashSet<String>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            streamers: HashMap::new(),
            safety_check: DEFAULT_SAFETY_CHECK,
            connected_at: None,
            account_uid: None,
            subscriptions: HashMap::new(),
            consecutive_subscribe_refusals: 0,
            subscribe_paused_until: None,
            pending: HashMap::new(),
            unnamed_hints: Vec::new(),
            named_details: Vec::new(),
            wake_all_overflow: None,
            missed_in_a_row: 0,
            missed_streamers: HashSet::new(),
        }
    }
}

impl Rule {
    /// Whether BIGO sends the account no pushes: [`NOT_ARRIVING_AFTER`]
    /// misses in a row, on at least two streamers, or on every streamer when
    /// fewer are followed. One streamer whose stream drops and resumes, or
    /// that a check reads offline for a moment, adds a miss at each resume
    /// and so cannot trip it alone.
    pub(super) fn not_arriving(&self) -> bool {
        self.missed_in_a_row >= NOT_ARRIVING_AFTER && {
            let followed = self
                .streamers
                .values()
                .filter(|entry| entry.member.excluded.is_none() && entry.member.uid.is_some())
                .count();
            self.missed_streamers.len() >= followed.min(2)
        }
    }

    /// Forgets the misses: an attributed push arrived, or the account changed.
    pub(super) fn clear_missed(&mut self) {
        self.missed_in_a_row = 0;
        self.missed_streamers.clear();
    }

    /// Forgets missed-push counts and cached subscriptions after the
    /// configured notification account changes or is cleared.
    pub(super) fn account_changed(&mut self) {
        self.clear_missed();
        self.account_uid = None;
        self.subscriptions.clear();
        self.consecutive_subscribe_refusals = 0;
        self.subscribe_paused_until = None;
    }

    /// Resets missed-push fallback state and cached subscriptions for a
    /// manual listener restart so the next connection starts cleanly and
    /// re-confirms every enabled streamer's subscription.
    pub(super) fn manual_restart(&mut self) {
        self.clear_missed();
        self.subscriptions.clear();
        self.consecutive_subscribe_refusals = 0;
        self.subscribe_paused_until = None;
    }

    pub(super) fn set_safety_check(&mut self, interval: Duration) {
        self.safety_check = interval;
    }

    #[cfg(test)]
    pub(super) fn safety_check(&self) -> Duration {
        self.safety_check
    }

    /// Whether a routine offline poll for `streamer_id` can be answered offline
    /// without contacting BIGO.
    ///
    /// Returns `true` only while notifications are healthy for this streamer
    /// (`connected`, subscription acknowledged, not in `not_arriving` fallback,
    /// no pending push, and latest real check confirmed it offline after the
    /// subscription/reconnect and within `safety_check`). Once notifications
    /// fail or `safety_check` elapses, returns `false` so routine polling
    /// (anonymous batch or individual) takes over.
    pub(super) fn answers_offline(&self, streamer_id: &str, now: Instant) -> bool {
        if self.not_arriving()
            || self
                .pending
                .get(streamer_id)
                .is_some_and(|pending| pending.until > now)
        {
            return false;
        }
        let Some(entry) = self.streamers.get(streamer_id) else {
            return false;
        };
        let Some(subscribed_at) = subscribed_at(self.connected_at, &self.subscriptions, entry)
        else {
            return false;
        };
        // A check from before the subscription or latest reconnect may have
        // missed a start that happened while the connection was down.
        !entry.last_live
            && entry.last_check.is_some_and(|checked| {
                checked >= subscribed_at
                    && now.saturating_duration_since(checked) < self.safety_check
            })
    }

    /// Records a successful individual or batch check. Returns whether it found
    /// a start BIGO did not push: the streamer is subscribed, its previous
    /// check after the subscription read it offline, and no push that may
    /// have been its own came within [`missed_push_window`].
    ///
    /// When a check confirms an offline-to-live transition that matches a push
    /// received on the current subscription (for example, an unpaired generic
    /// push that woke all subscribed streamers), missed-push state is cleared.
    pub(super) fn checked(
        &mut self,
        streamer_id: &str,
        started: Instant,
        live: bool,
        check_interval: Duration,
    ) -> bool {
        let mut missed = false;
        let mut pushed_live = false;
        let window = missed_push_window(check_interval, self.safety_check);
        if let Some(entry) = self.streamers.get_mut(streamer_id)
            && entry.last_check.is_none_or(|last| started >= last)
        {
            if live
                && !entry.last_live
                && let Some(at) = subscribed_at(self.connected_at, &self.subscriptions, entry)
            {
                if entry.last_push.is_some_and(|push| {
                    push >= at && started.saturating_duration_since(push) < window
                }) {
                    pushed_live = true;
                } else if entry.last_check.is_some_and(|last| last >= at)
                    && entry
                        .last_push
                        .is_none_or(|push| started.saturating_duration_since(push) >= window)
                {
                    missed = true;
                }
            }
            entry.last_check = Some(started);
            entry.last_live = live;
        }
        if live {
            self.pending.remove(streamer_id);
        }
        if pushed_live {
            self.clear_missed();
        } else if missed {
            self.missed_in_a_row = self.missed_in_a_row.saturating_add(1);
            self.missed_streamers.insert(streamer_id.to_owned());
        }
        missed
    }

    /// Records a push. Only pushes attributed to an enabled monitored streamer
    /// clear missed-push counts, so notices for unmonitored or disabled
    /// accounts followed by the same BIGO profile cannot mask missed pushes
    /// on monitored streamers.
    pub(super) fn pushed(&mut self, notice: &LiveNotice, now: Instant) {
        self.named_details.retain(|detail| detail.deadline > now);

        if notice.is_named() {
            let mut matched = false;
            if !notice.avatars.is_empty() {
                let mut avatar_matches = Vec::new();
                for (index, hint) in self.unnamed_hints.iter().enumerate() {
                    if !hint.resolved
                        && hint.deadline > now
                        && same_avatar(&hint.avatars, &notice.avatars)
                    {
                        avatar_matches.push(index);
                    }
                }
                if avatar_matches.len() == 1 {
                    self.unnamed_hints[avatar_matches[0]].resolved = true;
                    matched = true;
                }
                for hint in &mut self.unnamed_hints {
                    if !hint.resolved && hint.deadline > now && hint.avatars.is_empty() {
                        hint.resolved = true;
                        matched = true;
                    }
                }
            } else {
                for hint in &mut self.unnamed_hints {
                    if !hint.resolved && hint.deadline > now {
                        hint.resolved = true;
                        matched = true;
                    }
                }
            }

            if self.named_details.len() >= MAX_NOTICE_HINTS {
                self.named_details.remove(0);
            }
            self.named_details.push(NamedDetail {
                avatars: notice.avatars.clone(),
                deadline: now + PAIR_WINDOW,
                paired: matched,
            });

            let mut matched_streamer = false;
            for (id, entry) in &mut self.streamers {
                if matches_named(&entry.member, notice) {
                    matched_streamer = true;
                    entry.last_push = Some(now);
                    self.pending.insert(
                        id.clone(),
                        Pending {
                            until: now + PENDING_LIMIT,
                            checks: RECHECKS.iter().map(|offset| now + *offset).collect(),
                        },
                    );
                }
            }
            if matched_streamer {
                self.clear_missed();
            }
            return;
        }

        // Duplicate generic frames must not create extra unresolved hints.
        if let Some(key) = notice.dedup_key
            && self
                .unnamed_hints
                .iter()
                .any(|hint| hint.deadline > now && hint.dedup_key == Some(key))
        {
            return;
        }

        let mut resolved = false;
        if !notice.avatars.is_empty() {
            let mut avatar_matches = Vec::new();
            for (index, detail) in self.named_details.iter().enumerate() {
                if !detail.paired && same_avatar(&detail.avatars, &notice.avatars) {
                    avatar_matches.push(index);
                }
            }
            if avatar_matches.len() == 1 {
                self.named_details[avatar_matches[0]].paired = true;
                resolved = true;
            } else if avatar_matches.is_empty()
                && let Some(detail) = self
                    .named_details
                    .iter_mut()
                    .find(|detail| !detail.paired && detail.avatars.is_empty())
            {
                detail.paired = true;
                resolved = true;
            }
        } else if !self.named_details.is_empty() {
            resolved = true;
        }

        if self.unnamed_hints.len() >= MAX_NOTICE_HINTS {
            if !resolved && self.wake_all_overflow.is_none() {
                self.wake_all_overflow = Some(now + PAIR_WINDOW);
            }
            return;
        }
        self.unnamed_hints.push(UnnamedHint {
            dedup_key: notice.dedup_key,
            avatars: notice.avatars.clone(),
            deadline: now + PAIR_WINDOW,
            resolved,
        });
    }

    /// Whether a live push is still within its recheck window for `streamer_id`.
    pub(super) fn has_pending_push(&self, streamer_id: &str, now: Instant) -> bool {
        self.pending
            .get(streamer_id)
            .is_some_and(|pending| pending.until > now)
    }

    pub(super) fn next_due(&self) -> Option<Instant> {
        self.pending
            .values()
            .filter_map(|pending| pending.checks.front().copied())
            .chain(
                self.unnamed_hints
                    .iter()
                    .filter(|hint| !hint.resolved)
                    .map(|hint| hint.deadline),
            )
            .chain(self.wake_all_overflow)
            .min()
    }

    /// The streamers to check now.
    pub(super) fn take_due(&mut self, now: Instant) -> Vec<String> {
        self.named_details.retain(|detail| detail.deadline > now);
        // Drop expired pending windows before `or_insert_with` below so a
        // later avatar-matched or generic push is never swallowed by an old
        // entry whose checks already drained.
        self.pending.retain(|_, pending| pending.until > now);

        let mut wake_all = false;
        let mut expired_avatars: Vec<Vec<String>> = Vec::new();
        self.unnamed_hints.retain(|hint| {
            if hint.deadline > now {
                return true;
            }
            if !hint.resolved {
                if hint.avatars.is_empty() {
                    wake_all = true;
                } else {
                    expired_avatars.push(hint.avatars.clone());
                }
            }
            false
        });
        if self.wake_all_overflow.is_some_and(|at| at <= now) {
            self.wake_all_overflow = None;
            wake_all = true;
        }

        for avatars in expired_avatars {
            let matched = self.subscribed_ids_matching_avatars(&avatars);
            if matched.is_empty() {
                wake_all = true;
            } else {
                self.clear_missed();
                for id in matched {
                    if let Some(entry) = self.streamers.get_mut(&id) {
                        entry.last_push = Some(now);
                    }
                    self.pending.entry(id).or_insert_with(|| Pending {
                        until: now + PENDING_LIMIT,
                        checks: RECHECKS.iter().map(|offset| now + *offset).collect(),
                    });
                }
            }
        }

        if wake_all {
            // One check each, and none for a streamer an earlier push still
            // holds, so a run of nameless pushes wakes each streamer at most
            // once per PENDING_LIMIT. Rechecking everyone on every start would be
            // polling again.
            for id in self.subscribed_ids() {
                if let Some(entry) = self.streamers.get_mut(&id) {
                    entry.last_push = Some(now);
                }
                self.pending.entry(id).or_insert_with(|| Pending {
                    until: now + PENDING_LIMIT,
                    checks: VecDeque::from([now]),
                });
            }
        }
        let mut due = Vec::new();
        self.pending.retain(|id, pending| {
            if pending.checks.front().is_some_and(|&at| at <= now) {
                while pending.checks.front().is_some_and(|&at| at <= now) {
                    pending.checks.pop_front();
                }
                due.push(id.clone());
            }
            pending.until > now
        });
        due
    }

    fn subscribed_ids_matching_avatars(&self, avatars: &[String]) -> Vec<String> {
        self.streamers
            .iter()
            .filter(|(_, entry)| {
                subscribed_at(self.connected_at, &self.subscriptions, entry).is_some()
                    && entry
                        .member
                        .avatar_key
                        .as_ref()
                        .is_some_and(|key| avatars.contains(key))
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) fn subscribed_ids(&self) -> Vec<String> {
        self.streamers
            .iter()
            .filter(|(_, entry)| {
                subscribed_at(self.connected_at, &self.subscriptions, entry).is_some()
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Replaces the streamer set, keeping what is known about streamers that
    /// stay unchanged. Returns whether a uid that needs subscribing appeared.
    pub(super) fn set_streamers(&mut self, members: HashMap<String, Member>) -> bool {
        let before = self.wanted_uids();
        self.streamers.retain(|id, _| members.contains_key(id));
        self.pending.retain(|id, _| members.contains_key(id));
        for (id, member) in members {
            // A streamer that was excluded got no follow-up checks for a
            // push meanwhile, so its last check says nothing about now.
            // Updating only `bigo_id` or `avatar_key` preserves check history.
            match self.streamers.get_mut(&id) {
                Some(entry)
                    if entry.member.uid == member.uid
                        && entry.member.excluded == member.excluded =>
                {
                    entry.member.bigo_id = member.bigo_id;
                    entry.member.avatar_key = member.avatar_key;
                }
                _ => {
                    self.streamers.insert(id, Entry::new(member));
                }
            }
        }
        let wanted = self.wanted_uids();
        self.subscriptions.retain(|uid, _| wanted.contains(uid));
        !wanted.is_subset(&before)
    }

    pub(super) fn wanted_uids(&self) -> HashSet<u32> {
        self.streamers.values().filter_map(wanted_uid).collect()
    }

    /// Records a Linkd sign-in for `account_uid`. Confirmed subscriptions for
    /// the same account carry across reconnects unless pushes had stopped
    /// arriving, in which case they are re-confirmed. Returns whether this
    /// sign-in switched from a previously connected BIGO uid to a different
    /// one (for example, cookies swapped in place on the same profile).
    pub(super) fn connected(&mut self, now: Instant, account_uid: u32) -> bool {
        let switched_uid = self.account_uid.is_some_and(|prev| prev != account_uid);
        if self.account_uid != Some(account_uid) {
            self.clear_missed();
            self.subscriptions.clear();
        } else if self.not_arriving() {
            self.subscriptions.clear();
        }
        self.account_uid = Some(account_uid);
        self.connected_at = Some(now);
        self.consecutive_subscribe_refusals = 0;
        self.subscribe_paused_until = None;
        switched_uid
    }

    /// Marks the Linkd connection down. Confirmed subscriptions stay cached
    /// for the same account; in-flight and failed entries are dropped so the
    /// next connection sends them at once.
    pub(super) fn disconnected(&mut self) {
        self.connected_at = None;
        self.consecutive_subscribe_refusals = 0;
        self.subscribe_paused_until = None;
        self.unnamed_hints.clear();
        self.named_details.clear();
        self.wake_all_overflow = None;
        self.subscriptions
            .retain(|_, state| matches!(state, Subscription::Acknowledged(_)));
    }

    /// A wanted uid to send at `now`, marked as sent: one not subscribed
    /// yet, or one whose failed attempt is due again.
    pub(super) fn next_subscription(&mut self, now: Instant) -> Option<u32> {
        if self.subscribe_paused_until.is_some_and(|until| until > now) {
            return None;
        }
        let (uid, failures) = self
            .streamers
            .values()
            .filter_map(wanted_uid)
            .find_map(|uid| Some((uid, to_send(self.subscriptions.get(&uid), now)?)))?;
        self.subscriptions
            .insert(uid, Subscription::Sent { failures });
        Some(uid)
    }

    pub(super) fn has_unsent(&self, now: Instant) -> bool {
        if self.subscribe_paused_until.is_some_and(|until| until > now) {
            return false;
        }
        self.streamers
            .values()
            .filter_map(wanted_uid)
            .any(|uid| to_send(self.subscriptions.get(&uid), now).is_some())
    }

    /// The earliest time after `now` at which a failed or burst-paused
    /// subscription falls due again.
    pub(super) fn next_retry(&self, now: Instant) -> Option<Instant> {
        let pause = self.subscribe_paused_until.filter(|&until| until > now);
        self.streamers
            .values()
            .filter_map(wanted_uid)
            .filter_map(|uid| match self.subscriptions.get(&uid) {
                None => pause,
                Some(&Subscription::Failed { retry_at, .. }) => {
                    let due = pause.map_or(retry_at, |until| retry_at.max(until));
                    (due > now).then_some(due)
                }
                Some(Subscription::Sent { .. } | Subscription::Acknowledged(_)) => None,
            })
            .min()
    }

    /// Records BIGO's answer for `uid`.
    ///
    /// - `Refusal::is_follow_limit_reached()` (result `6`) pauses further
    ///   follow attempts across all streamers immediately for
    ///   [`MAX_SUBSCRIBE_RETRY`] so a capped account stops bursting doomed
    ///   requests.
    /// - `Refusal::is_blocked()` (result `2` or `4`) retries only that
    ///   streamer slowly without counting toward the global consecutive
    ///   refusal streak.
    /// - Other refusals back off per uid and pause further follows after
    ///   [`SUBSCRIBE_REFUSAL_BURST_THRESHOLD`] consecutive refusals.
    pub(super) fn subscribed(
        &mut self,
        uid: u32,
        result: Result<(), Refusal>,
        now: Instant,
    ) -> Option<SubscribeRefusal> {
        if !self
            .streamers
            .values()
            .filter_map(wanted_uid)
            .any(|u| u == uid)
        {
            return None;
        }
        match result {
            Ok(()) => {
                self.consecutive_subscribe_refusals = 0;
                self.subscribe_paused_until = None;
                self.subscriptions
                    .insert(uid, Subscription::Acknowledged(now));
                None
            }
            Err(refusal) if refusal.is_follow_limit_reached() => {
                let retry_in = self.failed_with_min_wait(uid, true, MAX_SUBSCRIBE_RETRY, now);
                self.consecutive_subscribe_refusals = self
                    .consecutive_subscribe_refusals
                    .max(SUBSCRIBE_REFUSAL_BURST_THRESHOLD);
                self.subscribe_paused_until = Some(now + MAX_SUBSCRIBE_RETRY);
                Some(SubscribeRefusal {
                    retry_in,
                    burst_pause: Some(MAX_SUBSCRIBE_RETRY),
                })
            }
            Err(refusal) if refusal.is_blocked() => {
                let retry_in = self.failed_with_min_wait(uid, true, MAX_SUBSCRIBE_RETRY, now);
                Some(SubscribeRefusal {
                    retry_in,
                    burst_pause: None,
                })
            }
            Err(_) => {
                let retry_in = self.failed(uid, true, now);
                self.consecutive_subscribe_refusals =
                    self.consecutive_subscribe_refusals.saturating_add(1);
                let burst_pause =
                    if self.consecutive_subscribe_refusals >= SUBSCRIBE_REFUSAL_BURST_THRESHOLD {
                        let exponent = (self.consecutive_subscribe_refusals
                            - SUBSCRIBE_REFUSAL_BURST_THRESHOLD)
                            .min(4);
                        let pause = FIRST_SUBSCRIBE_RETRY
                            .saturating_mul(1u32 << exponent)
                            .min(MAX_SUBSCRIBE_RETRY);
                        self.subscribe_paused_until = Some(now + pause);
                        Some(pause)
                    } else {
                        None
                    };
                Some(SubscribeRefusal {
                    retry_in,
                    burst_pause,
                })
            }
        }
    }

    /// Records that BIGO did not answer the subscription for `uid` in time,
    /// unless an answer came meanwhile. It is sent again later; returns the
    /// wait until then.
    pub(super) fn unanswered(&mut self, uid: u32, now: Instant) -> Option<Duration> {
        matches!(
            self.subscriptions.get(&uid),
            Some(Subscription::Sent { .. })
        )
        .then(|| self.failed(uid, false, now))
    }

    fn failed(&mut self, uid: u32, refused: bool, now: Instant) -> Duration {
        self.failed_with_min_wait(uid, refused, Duration::ZERO, now)
    }

    fn failed_with_min_wait(
        &mut self,
        uid: u32,
        refused: bool,
        min_wait: Duration,
        now: Instant,
    ) -> Duration {
        let failures = match self.subscriptions.get(&uid) {
            Some(Subscription::Sent { failures } | Subscription::Failed { failures, .. }) => {
                failures.saturating_add(1)
            }
            Some(Subscription::Acknowledged(_)) | None => 1,
        };
        let wait = FIRST_SUBSCRIBE_RETRY
            .saturating_mul(2u32.saturating_pow(failures - 1))
            .max(min_wait)
            .min(MAX_SUBSCRIBE_RETRY);
        self.subscriptions.insert(
            uid,
            Subscription::Failed {
                refused,
                failures,
                retry_at: now + wait,
            },
        );
        wait
    }

    /// Each streamer's method, and the subscribed and total counts. `listener`
    /// is why the listener is not connected.
    pub(super) fn methods(
        &self,
        listener: Option<PollingReason>,
    ) -> (Vec<StreamerNotificationMethod>, usize, usize) {
        let mut subscribed = 0;
        let mut total = 0;
        let mut methods: Vec<_> = self
            .streamers
            .iter()
            .map(|(id, entry)| {
                let Member { uid, excluded, .. } = entry.member;
                if excluded.is_none() {
                    total += 1;
                }
                // A streamer's own opt-out names what would change its method
                // even with a working listener, so it comes first.
                let reason = match excluded {
                    Some(
                        reason @ (PollingReason::BatchDetectionOff
                        | PollingReason::StreamlinkExtractor),
                    ) => Some(reason),
                    _ => listener.or(excluded).or_else(|| match uid {
                        None => Some(PollingReason::UidUnknown),
                        Some(uid) => match self.subscriptions.get(&uid) {
                            Some(Subscription::Acknowledged(_)) if self.connected_at.is_some() => {
                                subscribed += 1;
                                self.not_arriving()
                                    .then_some(PollingReason::NotificationsNotArriving)
                            }
                            None
                            | Some(
                                Subscription::Sent { .. }
                                | Subscription::Acknowledged(_)
                                | Subscription::Failed { refused: false, .. },
                            ) => Some(PollingReason::Subscribing),
                            Some(Subscription::Failed { refused: true, .. }) => {
                                Some(PollingReason::FollowRefused)
                            }
                        },
                    }),
                };
                StreamerNotificationMethod {
                    streamer_id: id.clone(),
                    method: if reason.is_some() {
                        MonitoringMethod::Polling
                    } else {
                        MonitoringMethod::Notifications
                    },
                    reason,
                }
            })
            .collect();
        methods.sort_by(|a, b| a.streamer_id.cmp(&b.streamer_id));
        (methods, subscribed, total)
    }
}

fn same_avatar(a: &[String], b: &[String]) -> bool {
    a.iter().any(|key| b.contains(key))
}

fn matches_named(member: &Member, notice: &LiveNotice) -> bool {
    if member.excluded.is_some() {
        return false;
    }
    if let (Some(wanted), Some(have)) = (notice.uid, member.uid) {
        return wanted == have;
    }
    if let (Some(wanted), Some(have)) = (&notice.bigo_id, &member.bigo_id) {
        return wanted.eq_ignore_ascii_case(have);
    }
    false
}

fn wanted_uid(entry: &Entry) -> Option<u32> {
    entry.member.uid.filter(|_| entry.member.excluded.is_none())
}

/// The failed attempts so far of a subscription to send at `now`: one never
/// sent, or one whose failed attempt is due again.
fn to_send(state: Option<&Subscription>, now: Instant) -> Option<u32> {
    match state {
        None => Some(0),
        Some(&Subscription::Failed {
            failures, retry_at, ..
        }) if retry_at <= now => Some(failures),
        Some(_) => None,
    }
}

/// Effective subscription time on the current connection, if connected and
/// BIGO has confirmed the streamer's subscription for this account.
fn subscribed_at(
    connected_at: Option<Instant>,
    subscriptions: &HashMap<u32, Subscription>,
    entry: &Entry,
) -> Option<Instant> {
    let connected_at = connected_at?;
    let uid = wanted_uid(entry)?;
    match subscriptions.get(&uid) {
        Some(Subscription::Acknowledged(at)) => Some((*at).max(connected_at)),
        _ => None,
    }
}
