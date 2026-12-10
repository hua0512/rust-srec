use platforms_parser::extractor::platforms::bigo::native::listener::LiveNotice;

use super::*;

fn member(uid: u32) -> Member {
    Member {
        uid: Some(uid),
        bigo_id: None,
        avatar_key: None,
        excluded: None,
    }
}

fn notice(uid: Option<u32>) -> LiveNotice {
    LiveNotice {
        uid,
        ..LiveNotice::default()
    }
}

const DEFAULT_CHECK_INTERVAL: Duration = Duration::from_secs(60);
const ACCOUNT_UID: u32 = 100_000_001;

/// A rule with streamers `a` (uid 1) and `b` (uid 2), both subscribed
/// and checked at `now`, so their offline polls are answered.
fn subscribed(now: Instant) -> Rule {
    let mut rule = Rule::default();
    rule.connected(now, ACCOUNT_UID);
    rule.set_streamers(HashMap::from([
        ("a".to_owned(), member(1)),
        ("b".to_owned(), member(2)),
    ]));
    while let Some(uid) = rule.next_subscription(now) {
        rule.subscribed(uid, true, now);
    }
    rule.checked("a", now, false, DEFAULT_CHECK_INTERVAL);
    rule.checked("b", now, false, DEFAULT_CHECK_INTERVAL);
    rule
}

fn due(rule: &mut Rule, now: Instant) -> Vec<String> {
    let mut ids = rule.take_due(now);
    ids.sort();
    ids
}

#[test]
fn offline_polls_are_answered_only_while_subscribed_after_a_real_check() {
    let start = Instant::now();
    let mut rule = Rule::default();
    rule.connected(start, ACCOUNT_UID);
    rule.set_streamers(HashMap::from([("a".to_owned(), member(1))]));
    rule.checked("a", start, false, DEFAULT_CHECK_INTERVAL);
    assert!(!rule.answers_offline("a", start), "not subscribed");

    assert_eq!(rule.next_subscription(start), Some(1));
    let acked = start + Duration::from_secs(1);
    rule.subscribed(1, true, acked);
    // The check before the subscription may have missed a start.
    assert!(!rule.answers_offline("a", acked));

    let checked = acked + Duration::from_secs(1);
    rule.checked("a", checked, false, DEFAULT_CHECK_INTERVAL);
    assert!(rule.answers_offline("a", checked));
    assert!(
        !rule.answers_offline("a", checked + SAFETY_CHECK),
        "safety check due"
    );

    rule.disconnected();
    assert!(!rule.answers_offline("a", checked));
    let reconnected = checked + Duration::from_secs(1);
    rule.connected(reconnected, ACCOUNT_UID);
    // Reconnecting with the same account keeps confirmed subscriptions without
    // resending FOLLOW/LIVE_NOTICE, but still requires a fresh check first.
    assert_eq!(rule.next_subscription(reconnected), None);
    assert!(!rule.answers_offline("a", reconnected), "reconnected");
    assert!(
        !rule.checked("a", reconnected, true, DEFAULT_CHECK_INTERVAL),
        "the start may predate the reconnect, so it is no missed push"
    );
}

#[test]
fn a_streamer_that_was_excluded_is_answered_only_after_a_new_check() {
    let start = Instant::now();
    let mut rule = subscribed(start);
    let streamers = |a| HashMap::from([("a".to_owned(), a), ("b".to_owned(), member(2))]);
    rule.set_streamers(streamers(Member {
        uid: Some(1),
        bigo_id: None,
        avatar_key: None,
        excluded: Some(PollingReason::StreamerDisabled),
    }));
    rule.set_streamers(streamers(member(1)));
    // Re-enabling an excluded streamer drops its cached subscription so it
    // re-confirms with BIGO and needs a fresh check before answering offline.
    assert_eq!(rule.next_subscription(start), Some(1));
    rule.subscribed(1, true, start);
    assert!(!rule.answers_offline("a", start));
    assert!(rule.answers_offline("b", start), "b did not change");
    let checked = start + Duration::from_secs(1);
    rule.checked("a", checked, false, DEFAULT_CHECK_INTERVAL);
    assert!(rule.answers_offline("a", checked));
}

#[test]
fn reconnect_reuses_confirmed_subscriptions_only_for_the_same_account() {
    let start = Instant::now();
    let mut rule = Rule::default();
    rule.connected(start, ACCOUNT_UID);
    rule.set_streamers(HashMap::from([
        ("a".to_owned(), member(1)),
        ("b".to_owned(), member(2)),
        ("c".to_owned(), member(3)),
    ]));
    // Confirm 1, leave 2 in flight (Sent), and fail 3 (refused).
    let mut sent = Vec::new();
    while let Some(uid) = rule.next_subscription(start) {
        sent.push(uid);
    }
    sent.sort();
    assert_eq!(sent, [1, 2, 3]);
    rule.subscribed(1, true, start);
    rule.subscribed(3, false, start);

    rule.disconnected();
    assert_eq!(rule.methods(None).1, 0, "disconnected reports 0 subscribed");

    // Same account reconnects: only the unconfirmed entries (2, 3) are retried.
    let t1 = start + Duration::from_secs(5);
    rule.connected(t1, ACCOUNT_UID);
    assert_eq!(rule.methods(None).1, 1);
    let mut retried = Vec::new();
    while let Some(uid) = rule.next_subscription(t1) {
        retried.push(uid);
    }
    retried.sort();
    assert_eq!(retried, [2, 3]);
    rule.subscribed(2, true, t1);
    rule.subscribed(3, true, t1);

    // Signing in with a different BIGO uid (e.g. cookies swapped in place)
    // clears cached subscriptions and missed-push state for the old account.
    for uid in [1, 2, 3] {
        rule.checked(
            match uid {
                1 => "a",
                2 => "b",
                _ => "c",
            },
            t1,
            false,
            DEFAULT_CHECK_INTERVAL,
        );
    }
    missed(&mut rule, "a", t1 + Duration::from_secs(1));
    missed(&mut rule, "b", t1 + Duration::from_secs(2));
    missed(&mut rule, "c", t1 + Duration::from_secs(3));
    assert!(rule.not_arriving());
    rule.disconnected();
    let t2 = t1 + Duration::from_secs(5);
    rule.connected(t2, ACCOUNT_UID + 1);
    assert!(!rule.not_arriving());
    let mut resubscribed = Vec::new();
    while let Some(uid) = rule.next_subscription(t2) {
        resubscribed.push(uid);
    }
    resubscribed.sort();
    assert_eq!(resubscribed, [1, 2, 3]);
    for uid in [1, 2, 3] {
        rule.subscribed(uid, true, t2);
    }

    // Switching the configured notification account also clears the cache.
    rule.disconnected();
    rule.account_changed();
    rule.connected(t2 + Duration::from_secs(5), ACCOUNT_UID + 1);
    assert!(rule.has_unsent(t2 + Duration::from_secs(5)));
}

#[test]
fn a_push_keeps_checks_real_until_one_reads_live_or_the_limit_passes() {
    let start = Instant::now();
    let mut rule = subscribed(start);
    let push = start + Duration::from_secs(10);
    rule.pushed(&notice(Some(1)), push);
    assert!(!rule.answers_offline("a", push));
    assert!(rule.answers_offline("b", push));

    let mut asked = Vec::new();
    while let Some(at) = rule.next_due() {
        for id in rule.take_due(at) {
            asked.push((id, at - push));
        }
        // A check that still reads offline does not end the push.
        rule.checked("a", at, false, DEFAULT_CHECK_INTERVAL);
    }
    let offsets: Vec<_> = RECHECKS
        .iter()
        .map(|offset| ("a".to_owned(), *offset))
        .collect();
    assert_eq!(asked, offsets);
    assert!(!rule.answers_offline("a", push + Duration::from_secs(90)));
    assert!(rule.answers_offline("a", push + PENDING_LIMIT));

    let again = push + PENDING_LIMIT;
    rule.pushed(&notice(Some(1)), again);
    assert!(
        !rule.checked("a", again, true, DEFAULT_CHECK_INTERVAL),
        "pushed"
    );
    assert_eq!(rule.next_due(), None, "a live check ends the follow-ups");
    assert!(
        rule.checked("b", again, true, DEFAULT_CHECK_INTERVAL),
        "b went live without a push"
    );
    assert!(
        !rule.checked("b", again, true, DEFAULT_CHECK_INTERVAL),
        "b was live already"
    );
    // Ends are not pushed, so polls stay real until one reads offline.
    assert!(!rule.answers_offline("a", again));
    let ended = again + Duration::from_secs(1);
    rule.checked("a", ended, false, DEFAULT_CHECK_INTERVAL);
    assert!(rule.answers_offline("a", ended));
}

#[test]
fn a_push_without_a_streamer_wakes_everyone_only_when_unpaired() {
    let start = Instant::now();
    let seconds = |n| start + Duration::from_secs(n);

    // BIGO's pair: the nameless push, then the named one.
    let mut rule = subscribed(start);
    rule.pushed(&notice(None), start);
    rule.pushed(&notice(Some(1)), seconds(1));
    assert_eq!(due(&mut rule, start + PAIR_WINDOW), ["a"]);
    // The other order wakes no one either: only a's follow-ups remain.
    rule.pushed(&notice(None), seconds(2));
    assert_eq!(rule.next_due(), Some(seconds(6)));

    let mut rule = subscribed(start);
    rule.pushed(&notice(None), start);
    assert_eq!(due(&mut rule, seconds(4)), Vec::<String>::new());
    assert_eq!(due(&mut rule, start + PAIR_WINDOW), ["a", "b"]);
    assert!(!rule.answers_offline("b", start + PAIR_WINDOW));
    // Streamers an earlier push still holds are not woken again.
    rule.pushed(&notice(None), seconds(10));
    assert_eq!(due(&mut rule, seconds(20)), Vec::<String>::new());
    assert!(
        !rule.checked("b", seconds(20), true, DEFAULT_CHECK_INTERVAL),
        "a nameless push may have been b's"
    );
}

/// The streamer goes live without a push, and offline again a second
/// later.
fn missed(rule: &mut Rule, streamer_id: &str, at: Instant) {
    assert!(
        rule.checked(streamer_id, at, true, DEFAULT_CHECK_INTERVAL),
        "missed push"
    );
    rule.checked(
        streamer_id,
        at + Duration::from_secs(1),
        false,
        DEFAULT_CHECK_INTERVAL,
    );
}

fn reason(rule: &Rule, streamer_id: &str) -> Option<PollingReason> {
    let (methods, _, _) = rule.methods(None);
    methods
        .into_iter()
        .find(|method| method.streamer_id == streamer_id)
        .and_then(|method| method.reason)
}

#[test]
fn polls_are_real_after_starts_in_a_row_without_a_push_until_one_arrives() {
    let start = Instant::now();
    let seconds = |n| start + Duration::from_secs(n);
    let mut rule = subscribed(start);
    missed(&mut rule, "b", seconds(10));
    missed(&mut rule, "b", seconds(20));
    assert!(rule.answers_offline("a", seconds(25)));

    // Pushes for unmonitored or disabled accounts (including BIGO's companion
    // unnamed frame) must not reset missed_in_a_row.
    rule.pushed(&notice(None), seconds(26));
    rule.pushed(&notice(Some(999)), seconds(27));
    assert_eq!(
        due(&mut rule, seconds(26) + PAIR_WINDOW),
        Vec::<String>::new()
    );

    missed(&mut rule, "a", seconds(32));
    assert!(!rule.answers_offline("a", seconds(35)));

    // An unmonitored push pair while not_arriving keeps polling fallback active.
    rule.pushed(&notice(None), seconds(36));
    rule.pushed(&notice(Some(999)), seconds(37));
    assert!(!rule.answers_offline("a", seconds(37)));

    // A push for a monitored streamer clears missed state and restores offline answers.
    rule.pushed(&notice(Some(2)), seconds(40));
    assert!(rule.answers_offline("a", seconds(40)));
    let t_after_push = seconds(40) + PENDING_LIMIT + SAFETY_CHECK;
    rule.checked("a", t_after_push, false, DEFAULT_CHECK_INTERVAL);
    rule.checked("b", t_after_push, false, DEFAULT_CHECK_INTERVAL);
    missed(&mut rule, "b", t_after_push + Duration::from_secs(10));
    missed(&mut rule, "b", t_after_push + Duration::from_secs(20));
    missed(&mut rule, "b", t_after_push + Duration::from_secs(30));
    assert!(
        rule.answers_offline("a", t_after_push + Duration::from_secs(35)),
        "one streamer that keeps resuming does not trip it"
    );
    missed(&mut rule, "a", t_after_push + Duration::from_secs(40));
    assert!(!rule.answers_offline("a", t_after_push + Duration::from_secs(45)));
    assert_eq!(
        reason(&rule, "a"),
        Some(PollingReason::NotificationsNotArriving)
    );

    // It concerns the account, so a new connection keeps it and re-confirms
    // subscriptions to self-heal in case follows or notices were lost.
    let t_reconnect = t_after_push + Duration::from_secs(60);
    rule.disconnected();
    rule.connected(t_reconnect, ACCOUNT_UID);
    let mut reconfirmed = Vec::new();
    while let Some(uid) = rule.next_subscription(t_reconnect) {
        reconfirmed.push(uid);
        rule.subscribed(uid, true, t_reconnect);
    }
    reconfirmed.sort();
    assert_eq!(reconfirmed, [1, 2]);
    let t_checked = t_reconnect + Duration::from_secs(10);
    rule.checked("a", t_checked, false, DEFAULT_CHECK_INTERVAL);
    rule.checked("b", t_checked, false, DEFAULT_CHECK_INTERVAL);
    assert!(!rule.answers_offline("a", t_checked), "reconnected");
    assert!(
        rule.checked(
            "b",
            t_checked + Duration::from_secs(10),
            true,
            DEFAULT_CHECK_INTERVAL
        ),
        "real polls still find missed pushes"
    );
    rule.checked(
        "b",
        t_checked + Duration::from_secs(11),
        false,
        DEFAULT_CHECK_INTERVAL,
    );

    // An unpaired generic push that finds no monitored streamer live does not
    // clear not_arriving; one that actually catches a monitored streamer live does.
    let t_generic = t_checked + Duration::from_secs(20);
    rule.pushed(&notice(None), t_generic);
    assert_eq!(due(&mut rule, t_generic + PAIR_WINDOW), ["a", "b"]);
    rule.checked("a", t_generic + PAIR_WINDOW, false, DEFAULT_CHECK_INTERVAL);
    rule.checked("b", t_generic + PAIR_WINDOW, false, DEFAULT_CHECK_INTERVAL);
    assert!(rule.not_arriving());

    let t_generic_live = t_generic + PENDING_LIMIT + Duration::from_secs(10);
    rule.pushed(&notice(None), t_generic_live);
    assert_eq!(due(&mut rule, t_generic_live + PAIR_WINDOW), ["a", "b"]);
    assert!(!rule.checked(
        "b",
        t_generic_live + PAIR_WINDOW,
        true,
        DEFAULT_CHECK_INTERVAL
    ));
    assert!(!rule.not_arriving());
    assert!(rule.answers_offline("a", t_generic_live + PAIR_WINDOW + PENDING_LIMIT));
    assert_eq!(reason(&rule, "a"), None);
}

#[test]
fn slower_check_interval_scales_missed_push_window_without_shortening_safety_check() {
    let start = Instant::now();
    let mut rule = subscribed(start);

    // A slow 30-minute check interval scales the missed-push window up so a
    // pushed start that lagged past PENDING_LIMIT and is caught on the next
    // 30-minute check does not falsely count as a missed push.
    let slow_interval = Duration::from_secs(30 * 60);
    let push = start + Duration::from_secs(10);
    rule.pushed(&notice(Some(1)), push);
    assert!(
        !rule.checked("a", push + slow_interval, true, slow_interval),
        "within PENDING_LIMIT + 30 min check interval"
    );
    rule.checked(
        "a",
        push + slow_interval + Duration::from_secs(1),
        false,
        slow_interval,
    );
    assert!(
        rule.checked(
            "a",
            push + PENDING_LIMIT + slow_interval,
            true,
            slow_interval
        ),
        "past PENDING_LIMIT + 30 min check interval counts as missed"
    );

    // A faster check interval never shrinks the window below SAFETY_CHECK.
    let fast_interval = Duration::from_secs(30);
    let mut fast_rule = subscribed(start);
    fast_rule.pushed(&notice(Some(1)), push);
    assert!(
        !fast_rule.checked(
            "a",
            push + PENDING_LIMIT + Duration::from_secs(60),
            true,
            fast_interval,
        ),
        "fast check interval keeps the 10-minute safety floor"
    );
    fast_rule.checked(
        "a",
        push + PENDING_LIMIT + Duration::from_secs(61),
        false,
        fast_interval,
    );
    assert!(
        fast_rule.checked(
            "a",
            push + PENDING_LIMIT + SAFETY_CHECK,
            true,
            fast_interval,
        ),
        "past PENDING_LIMIT + SAFETY_CHECK counts as missed"
    );
}

#[test]
fn only_an_outage_past_the_grace_period_alerts_once_and_reports_its_end() {
    let start = Instant::now();
    let mut listener = ListenerStatus {
        platform_id: None,
        state: ListenerState::Connecting,
        reason: Some(PollingReason::Disconnected),
        message: None,
        missed_pushes: 0,
        last_missed_at: None,
        outage: None,
        last_restart: None,
    };
    listener.down(start);
    assert!(!listener.take_alert(start + DOWN_ALERT_AFTER - Duration::from_secs(1)));
    assert!(!listener.up(), "a brief drop ends without an alert");

    listener.down(start);
    // Each retry of the same outage keeps its start.
    listener.down(start + Duration::from_secs(60));
    assert_eq!(listener.alert_at(), Some(start + DOWN_ALERT_AFTER));
    assert!(listener.take_alert(start + DOWN_ALERT_AFTER));
    assert!(
        !listener.take_alert(start + DOWN_ALERT_AFTER * 2),
        "once per outage"
    );
    assert_eq!(listener.alert_at(), None);
    assert!(listener.up(), "reconnecting answers the alert");
}

#[tokio::test]
async fn room_lookup_reuses_active_session_only_for_matching_proxy() {
    use platforms_parser::danmaku::DanmuProxy;
    use platforms_parser::extractor::platforms::bigo::native::RoomLookup;
    use srec_core::domain::proxy::ProxyEndpoint;

    let notifications = BigoNotifications::default();
    let proxy_a = DanmuProxy::new(ProxyEndpoint::from_url("http://127.0.0.1:7890")).unwrap();
    let proxy_b = DanmuProxy::new(ProxyEndpoint::from_url("http://127.0.0.1:7891")).unwrap();

    // Disconnected: immediately returns None so callers fall back to guest Linkd.
    assert!(
        notifications
            .join_channel(42, Some(&proxy_a))
            .await
            .is_none()
    );

    let (tx, mut rx) = mpsc::channel(4);
    let guard =
        ActiveSessionGuard::install(&notifications.active_session, Some(proxy_a.clone()), tx);

    // Different proxy or direct route must never use the listener's session.
    assert!(
        notifications
            .join_channel(42, Some(&proxy_b))
            .await
            .is_none()
    );
    assert!(notifications.join_channel(42, None).await.is_none());
    assert!(rx.try_recv().is_err());

    // Matching proxy forwards the request and relays the Linkd answer.
    let lookup = tokio::spawn({
        let proxy_a = proxy_a.clone();
        async move {
            let req = rx.recv().await.expect("expected join request");
            assert_eq!(req.room_id, 42);
            let _ = req.reply.send(Err(NativeError::RoomEnded));
            (rx, proxy_a)
        }
    });
    let result = notifications.join_channel(42, Some(&proxy_a)).await;
    assert!(matches!(result, Some(Err(NativeError::RoomEnded))));
    let (mut rx, proxy_a) = lookup.await.unwrap();

    // Session dropping mid-lookup returns None so the caller can fall back cleanly.
    let mid_drop = tokio::spawn(async move {
        let req = rx.recv().await.expect("expected join request");
        drop(req.reply);
    });
    assert!(
        notifications
            .join_channel(99, Some(&proxy_a))
            .await
            .is_none()
    );
    mid_drop.await.unwrap();

    drop(guard);
    assert!(
        notifications
            .join_channel(42, Some(&proxy_a))
            .await
            .is_none()
    );
}

#[test]
fn avatar_pairing_bigo_id_matching_and_metadata_updates() {
    let start = Instant::now();
    let seconds = |n| start + Duration::from_secs(n);

    let mut rule = Rule::default();
    rule.connected(start, ACCOUNT_UID);
    let members = |avatar_a: &str| {
        HashMap::from([
            (
                "a".to_owned(),
                Member {
                    uid: Some(1),
                    bigo_id: Some("Alice_Id".to_owned()),
                    avatar_key: Some(avatar_a.to_owned()),
                    excluded: None,
                },
            ),
            (
                "b".to_owned(),
                Member {
                    uid: Some(2),
                    bigo_id: Some("Bob_Id".to_owned()),
                    avatar_key: Some("esx.bigo.sg/b.jpg".to_owned()),
                    excluded: None,
                },
            ),
            (
                "c".to_owned(),
                Member {
                    uid: Some(3),
                    bigo_id: Some("Carol_Id".to_owned()),
                    avatar_key: Some("esx.bigo.sg/c.jpg".to_owned()),
                    excluded: None,
                },
            ),
        ])
    };
    rule.set_streamers(members("esx.bigo.sg/a.jpg"));
    while let Some(uid) = rule.next_subscription(start) {
        rule.subscribed(uid, true, start);
    }
    for id in ["a", "b", "c"] {
        rule.checked(id, start, false, DEFAULT_CHECK_INTERVAL);
    }

    // Updating only avatar_key preserves check history and keeps offline answers active.
    rule.set_streamers(members("esx.bigo.sg/a_v2.jpg"));
    assert!(rule.answers_offline("a", seconds(1)));

    // Simultaneous go-live: a's avatar-only push arrives, then b's named push
    // with b's avatar arrives. b's push must not swallow a's hint; after
    // PAIR_WINDOW, a's hint targets only a (not c) by stored avatar_key.
    rule.pushed(
        &LiveNotice {
            avatars: vec!["esx.bigo.sg/a_v2.jpg".to_owned()],
            dedup_key: Some((525_335, 60, 10)),
            ..LiveNotice::default()
        },
        seconds(10),
    );
    // Duplicate generic frame with the same dedup_key is ignored.
    rule.pushed(
        &LiveNotice {
            avatars: vec!["esx.bigo.sg/a_v2.jpg".to_owned()],
            dedup_key: Some((525_335, 60, 10)),
            ..LiveNotice::default()
        },
        seconds(10),
    );
    rule.pushed(
        &LiveNotice {
            uid: Some(2),
            avatars: vec!["esx.bigo.sg/b.jpg".to_owned()],
            ..LiveNotice::default()
        },
        seconds(11),
    );
    assert_eq!(due(&mut rule, seconds(11)), ["b"]);
    rule.checked("b", seconds(11), true, DEFAULT_CHECK_INTERVAL);
    assert_eq!(due(&mut rule, seconds(10) + PAIR_WINDOW), ["a"]);
    rule.checked("a", seconds(10) + PAIR_WINDOW, true, DEFAULT_CHECK_INTERVAL);
    assert!(rule.answers_offline("c", seconds(10) + PAIR_WINDOW));

    // Paired reverse order: c's named push via bigo_id (case-insensitive)
    // followed by c's avatar-only push pairs cleanly without waking anyone else.
    rule.pushed(
        &LiveNotice {
            bigo_id: Some("carol_id".to_owned()),
            avatars: vec!["esx.bigo.sg/c.jpg".to_owned()],
            ..LiveNotice::default()
        },
        seconds(30),
    );
    assert_eq!(due(&mut rule, seconds(30)), ["c"]);
    rule.pushed(
        &LiveNotice {
            avatars: vec!["esx.bigo.sg/c.jpg".to_owned()],
            dedup_key: Some((525_335, 60, 11)),
            ..LiveNotice::default()
        },
        seconds(31),
    );
    // Clear c's pending rechecks by reading live, then verify no fallback wake fires.
    rule.checked("c", seconds(31), true, DEFAULT_CHECK_INTERVAL);
    rule.checked("a", seconds(31), false, DEFAULT_CHECK_INTERVAL);
    rule.checked("b", seconds(31), false, DEFAULT_CHECK_INTERVAL);
    assert_eq!(
        due(&mut rule, seconds(31) + PAIR_WINDOW),
        Vec::<String>::new()
    );

    // Unpaired push whose avatar matches no stored streamer still falls back
    // to waking all subscribed streamers so a changed avatar never misses live.
    rule.checked("c", seconds(40), false, DEFAULT_CHECK_INTERVAL);
    rule.pushed(
        &LiveNotice {
            avatars: vec!["esx.bigo.sg/unknown_new_avatar.jpg".to_owned()],
            dedup_key: Some((525_335, 60, 12)),
            ..LiveNotice::default()
        },
        seconds(50),
    );
    assert_eq!(due(&mut rule, seconds(50) + PAIR_WINDOW), ["a", "b", "c"]);
}

#[test]
fn manual_restart_clears_missed_state_and_subscriptions_with_cooldown() {
    let start = Instant::now();
    let notifications = BigoNotifications::default();
    let mut restart_rx = notifications.restart.subscribe();

    // Ignored while disabled or without a usable account, without consuming cooldown.
    assert!(!notifications.reconnect_at(start));
    notifications.set_listener(ListenerState::Error, Some(PollingReason::NoAccount), None);
    assert!(!notifications.reconnect_at(start));
    notifications.set_listener(
        ListenerState::Error,
        Some(PollingReason::AccountUnusable),
        None,
    );
    assert!(!notifications.reconnect_at(start));
    assert!(!restart_rx.has_changed().unwrap());

    // Connected with subscribed streamers: hitting NOT_ARRIVING_AFTER via
    // `checked()` emits a single automatic Refresh signal without clearing
    // missed state or consuming the manual restart cooldown.
    notifications.set_listener(ListenerState::Connected, None, None);
    *notifications.rule.lock() = subscribed(start);
    notifications.checked(
        "a",
        start + Duration::from_secs(10),
        true,
        DEFAULT_CHECK_INTERVAL,
    );
    notifications.checked(
        "b",
        start + Duration::from_secs(20),
        true,
        DEFAULT_CHECK_INTERVAL,
    );
    assert!(!restart_rx.has_changed().unwrap());
    notifications.checked(
        "a",
        start + Duration::from_secs(25),
        false,
        DEFAULT_CHECK_INTERVAL,
    );
    notifications.checked(
        "a",
        start + Duration::from_secs(30),
        true,
        DEFAULT_CHECK_INTERVAL,
    );
    assert!(restart_rx.has_changed().unwrap());
    assert_eq!(
        *restart_rx.borrow_and_update(),
        RestartSignal {
            generation: 1,
            kind: RestartKind::Refresh,
        }
    );
    // Subsequent misses while already in fallback do not trigger extra refreshes.
    notifications.checked(
        "b",
        start + Duration::from_secs(32),
        false,
        DEFAULT_CHECK_INTERVAL,
    );
    notifications.checked(
        "b",
        start + Duration::from_secs(35),
        true,
        DEFAULT_CHECK_INTERVAL,
    );
    assert!(!restart_rx.has_changed().unwrap());
    assert!(notifications.rule.lock().not_arriving());
    assert_eq!(
        notifications.status().reason,
        Some(PollingReason::NotificationsNotArriving)
    );

    // Manual restart resets missed state, clears cached subscriptions, and signals listeners.
    let restart_at = start + Duration::from_secs(40);
    assert!(notifications.reconnect_at(restart_at));
    assert!(restart_rx.has_changed().unwrap());
    assert_eq!(
        *restart_rx.borrow_and_update(),
        RestartSignal {
            generation: 2,
            kind: RestartKind::Manual,
        }
    );
    assert_eq!(notifications.status().reason, None);
    {
        let mut rule = notifications.rule.lock();
        assert!(!rule.not_arriving());
        let mut resubs = Vec::new();
        while let Some(uid) = rule.next_subscription(restart_at) {
            resubs.push(uid);
        }
        resubs.sort();
        assert_eq!(resubs, [1, 2]);
    }

    // Repeated requests during cooldown are ignored; accepted once cooldown passes.
    assert!(!notifications.reconnect_at(restart_at + RESTART_COOLDOWN - Duration::from_secs(1)));
    assert!(!restart_rx.has_changed().unwrap());
    assert!(notifications.reconnect_at(restart_at + RESTART_COOLDOWN));
    assert_eq!(
        *restart_rx.borrow_and_update(),
        RestartSignal {
            generation: 3,
            kind: RestartKind::Manual,
        }
    );
}
