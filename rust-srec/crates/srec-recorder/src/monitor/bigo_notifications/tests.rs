use platforms_parser::extractor::platforms::bigo::native::listener::{LiveNotice, Refusal};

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
/// and read offline at `now`.
fn subscribed(now: Instant) -> Rule {
    let mut rule = Rule::default();
    rule.connected(now, ACCOUNT_UID);
    rule.set_streamers(HashMap::from([
        ("a".to_owned(), member(1)),
        ("b".to_owned(), member(2)),
    ]));
    while let Some(uid) = rule.next_subscription(now) {
        rule.subscribed(uid, Ok(()), now);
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
fn a_start_that_may_predate_the_subscription_or_connection_is_no_missed_push() {
    let start = Instant::now();
    let seconds = |n| start + Duration::from_secs(n);
    let mut rule = Rule::default();
    rule.connected(start, ACCOUNT_UID);
    rule.set_streamers(HashMap::from([("a".to_owned(), member(1))]));
    rule.checked("a", start, false, DEFAULT_CHECK_INTERVAL);
    assert_eq!(rule.next_subscription(start), Some(1));
    rule.subscribed(1, Ok(()), seconds(1));
    assert!(
        !rule.checked("a", seconds(2), true, DEFAULT_CHECK_INTERVAL),
        "last read offline before the subscription"
    );
    rule.checked("a", seconds(3), false, DEFAULT_CHECK_INTERVAL);
    missed(&mut rule, "a", seconds(4));

    rule.disconnected();
    rule.connected(seconds(10), ACCOUNT_UID);
    // Reconnecting with the same account keeps confirmed subscriptions without
    // resending FOLLOW/LIVE_NOTICE.
    assert_eq!(rule.next_subscription(seconds(10)), None);
    assert!(
        !rule.checked("a", seconds(10), true, DEFAULT_CHECK_INTERVAL),
        "last read offline before the reconnect"
    );
}

#[test]
fn a_streamer_that_was_excluded_starts_without_check_history() {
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
    // re-confirms with BIGO.
    assert_eq!(rule.next_subscription(start), Some(1));
    rule.subscribed(1, Ok(()), start);
    let checked = start + Duration::from_secs(1);
    assert!(
        !rule.checked("a", checked, true, DEFAULT_CHECK_INTERVAL),
        "the start may predate re-enabling"
    );
    assert!(
        rule.checked("b", checked, true, DEFAULT_CHECK_INTERVAL),
        "b did not change"
    );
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
    rule.subscribed(1, Ok(()), start);
    rule.subscribed(3, Err(Refusal::Follow(Some(5))), start);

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
    rule.subscribed(2, Ok(()), t1);
    rule.subscribed(3, Ok(()), t1);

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
        rule.subscribed(uid, Ok(()), t2);
    }

    // Switching the configured notification account also clears the cache.
    rule.disconnected();
    rule.account_changed();
    rule.connected(t2 + Duration::from_secs(5), ACCOUNT_UID + 1);
    assert!(rule.has_unsent(t2 + Duration::from_secs(5)));
}

#[test]
fn a_push_asks_for_checks_until_one_reads_live() {
    let start = Instant::now();
    let mut rule = subscribed(start);
    let push = start + Duration::from_secs(10);
    rule.pushed(&notice(Some(1)), push);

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
fn pushes_count_as_not_arriving_after_starts_in_a_row_without_one() {
    let start = Instant::now();
    let seconds = |n| start + Duration::from_secs(n);
    let mut rule = subscribed(start);
    missed(&mut rule, "b", seconds(10));
    missed(&mut rule, "b", seconds(20));
    assert!(!rule.not_arriving());

    // Pushes for unmonitored or disabled accounts (including BIGO's companion
    // unnamed frame) must not reset missed_in_a_row.
    rule.pushed(&notice(None), seconds(26));
    rule.pushed(&notice(Some(999)), seconds(27));
    assert_eq!(
        due(&mut rule, seconds(26) + PAIR_WINDOW),
        Vec::<String>::new()
    );

    missed(&mut rule, "a", seconds(32));
    assert!(rule.not_arriving());

    // An unmonitored push pair does not clear missed state.
    rule.pushed(&notice(None), seconds(36));
    rule.pushed(&notice(Some(999)), seconds(37));
    assert!(rule.not_arriving());

    // A push for a monitored streamer clears missed state.
    rule.pushed(&notice(Some(2)), seconds(40));
    assert!(!rule.not_arriving());
    let t_after_push =
        seconds(40) + missed_push_window(DEFAULT_CHECK_INTERVAL, rule.safety_check());
    rule.checked("a", t_after_push, false, DEFAULT_CHECK_INTERVAL);
    rule.checked("b", t_after_push, false, DEFAULT_CHECK_INTERVAL);
    missed(&mut rule, "b", t_after_push + Duration::from_secs(10));
    missed(&mut rule, "b", t_after_push + Duration::from_secs(20));
    missed(&mut rule, "b", t_after_push + Duration::from_secs(30));
    assert!(
        !rule.not_arriving(),
        "one streamer that keeps resuming does not trip it"
    );
    missed(&mut rule, "a", t_after_push + Duration::from_secs(40));
    assert!(rule.not_arriving());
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
        rule.subscribed(uid, Ok(()), t_reconnect);
    }
    reconfirmed.sort();
    assert_eq!(reconfirmed, [1, 2]);
    let t_checked = t_reconnect + Duration::from_secs(10);
    rule.checked("a", t_checked, false, DEFAULT_CHECK_INTERVAL);
    rule.checked("b", t_checked, false, DEFAULT_CHECK_INTERVAL);
    assert!(rule.not_arriving(), "reconnected");
    assert!(
        rule.checked(
            "b",
            t_checked + Duration::from_secs(10),
            true,
            DEFAULT_CHECK_INTERVAL
        ),
        "checks still find missed pushes"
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
fn answers_offline_honors_configurable_safety_check_and_resumes_polling_on_failure() {
    let start = Instant::now();
    let mut rule = subscribed(start);

    // Default safety check is 10 minutes: offline polls are suppressed until
    // the configured interval elapses, then one real check runs.
    assert_eq!(rule.safety_check(), DEFAULT_SAFETY_CHECK);
    assert!(rule.answers_offline("a", start + DEFAULT_SAFETY_CHECK - Duration::from_secs(1)));
    assert!(!rule.answers_offline("a", start + DEFAULT_SAFETY_CHECK));

    // User-configured shorter safety check takes effect immediately.
    let custom = Duration::from_secs(120);
    rule.set_safety_check(custom);
    assert!(rule.answers_offline("a", start + custom - Duration::from_secs(1)));
    assert!(!rule.answers_offline("a", start + custom));

    // A real offline check refreshes the safety-check window.
    let check_at = start + custom;
    rule.checked("a", check_at, false, DEFAULT_CHECK_INTERVAL);
    assert!(rule.answers_offline("a", check_at + custom - Duration::from_secs(1)));

    // Pending push or live observation disables offline suppression.
    let push_at = check_at + Duration::from_secs(10);
    rule.pushed(&notice(Some(1)), push_at);
    assert!(!rule.answers_offline("a", push_at + Duration::from_secs(1)));
    rule.checked(
        "a",
        push_at + Duration::from_secs(5),
        true,
        DEFAULT_CHECK_INTERVAL,
    );
    assert!(!rule.answers_offline("a", push_at + Duration::from_secs(6)));
    rule.checked(
        "a",
        push_at + Duration::from_secs(30),
        false,
        DEFAULT_CHECK_INTERVAL,
    );
    assert!(rule.answers_offline("a", push_at + Duration::from_secs(31)));

    // Disconnect immediately falls back to polling; after reconnect, one real
    // check is required before offline suppression resumes.
    rule.disconnected();
    assert!(!rule.answers_offline("a", push_at + Duration::from_secs(32)));
    let reconnect_at = push_at + Duration::from_secs(40);
    rule.connected(reconnect_at, ACCOUNT_UID);
    assert!(!rule.answers_offline("a", reconnect_at + Duration::from_secs(1)));
    rule.checked(
        "a",
        reconnect_at + Duration::from_secs(2),
        false,
        DEFAULT_CHECK_INTERVAL,
    );
    assert!(rule.answers_offline("a", reconnect_at + Duration::from_secs(3)));

    // Once pushes stop arriving, polling takes over until a real push arrives.
    rule.checked(
        "b",
        reconnect_at + Duration::from_secs(2),
        false,
        DEFAULT_CHECK_INTERVAL,
    );
    let after_window = reconnect_at + missed_push_window(DEFAULT_CHECK_INTERVAL, custom);
    missed(&mut rule, "a", after_window);
    missed(&mut rule, "b", after_window + Duration::from_secs(10));
    missed(&mut rule, "a", after_window + Duration::from_secs(20));
    assert!(rule.not_arriving());
    assert!(!rule.answers_offline("a", after_window + Duration::from_secs(25)));

    // Option parsing defaults, clamps, and ignores invalid values.
    assert_eq!(notification_settings(None).2, DEFAULT_SAFETY_CHECK);
    assert_eq!(
        notification_settings(Some(
            r#"{"batch_detection":true,"notification_safety_check_secs":300}"#
        ))
        .2,
        Duration::from_secs(300)
    );
    assert_eq!(
        notification_settings(Some(r#"{"notification_safety_check_secs":0}"#)).2,
        DEFAULT_SAFETY_CHECK
    );
    assert_eq!(
        notification_settings(Some(r#"{"notification_safety_check_secs":999999}"#)).2,
        Duration::from_secs(MAX_SAFETY_CHECK_SECS)
    );
}

#[test]
fn a_pushed_start_found_by_the_next_routine_check_is_no_missed_push() {
    let start = Instant::now();
    let push = start + Duration::from_secs(10);
    for (safety_check, interval) in [
        (DEFAULT_SAFETY_CHECK, Duration::from_secs(30)),
        (DEFAULT_SAFETY_CHECK, Duration::from_secs(30 * 60)),
        (Duration::from_secs(180), Duration::from_secs(30)),
    ] {
        // The profile API read the pushed start offline until PENDING_LIMIT,
        // and the next real check came after max(safety_check, interval).
        let window_end = push + PENDING_LIMIT + safety_check.max(interval);
        let last_inside = window_end - Duration::from_secs(1);
        let mut rule = subscribed(start);
        rule.set_safety_check(safety_check);
        rule.pushed(&notice(Some(1)), push);
        assert!(
            !rule.checked("a", last_inside, true, interval),
            "safety={safety_check:?} interval={interval:?}: the push was this start's"
        );

        let mut rule = subscribed(start);
        rule.set_safety_check(safety_check);
        rule.pushed(&notice(Some(1)), push);
        assert!(
            rule.checked("a", window_end, true, interval),
            "safety={safety_check:?} interval={interval:?}: too late to be this start's push"
        );
    }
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
    let guard = ActiveSessionGuard::install(
        &notifications.active_session,
        123_456_789,
        Some(proxy_a.clone()),
        tx,
    );

    // Different proxy or direct route must never use the listener's session.
    assert_eq!(notifications.session_uid(Some(&proxy_a)), Some(123_456_789));
    assert_eq!(notifications.session_uid(Some(&proxy_b)), None);
    assert_eq!(notifications.session_uid(None), None);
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
        rule.subscribed(uid, Ok(()), start);
    }
    for id in ["a", "b", "c"] {
        rule.checked(id, start, false, DEFAULT_CHECK_INTERVAL);
    }

    // Updating only avatar_key preserves check history.
    rule.set_streamers(members("esx.bigo.sg/a_v2.jpg"));
    missed(&mut rule, "a", seconds(1));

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

#[test]
fn notice_audit_enables_global_once_and_stops_on_terminal_conditions() {
    use platforms_parser::extractor::platforms::bigo::native::linkd::ShowNoticeEntry;

    let full_page = |all_enabled: bool, next_offset: i64, last_page: bool| ShowNoticePage {
        all_enabled,
        next_offset,
        limit: SHOW_NOTICE_PAGE_LIMIT,
        last_page,
        entries: (0..SHOW_NOTICE_PAGE_LIMIT as u32)
            .map(|i| ShowNoticeEntry {
                uid: 100 + i,
                enabled: i % 2 == 0,
            })
            .collect(),
    };

    // Disabled global switch on page 0 requests global enable once and paginates.
    let mut audit = NoticeAudit::start();
    assert_eq!(
        audit.on_page(&full_page(false, 20, false)),
        NoticeAuditStep {
            enable_global: true,
            next_offset: Some(20),
            finished: false,
        }
    );
    // Page 1 with same offset (non-advancing cursor) stops safely and does not
    // re-request global enable even if `all_enabled` is still false.
    assert_eq!(
        audit.on_page(&full_page(false, 20, false)),
        NoticeAuditStep {
            enable_global: false,
            next_offset: None,
            finished: true,
        }
    );
    assert_eq!(audit.first_page_all_enabled, Some(false));
    assert_eq!(audit.pages, 2);
    assert_eq!(audit.total_entries, 40);
    assert_eq!(audit.enabled_entries, 20);

    // Late pages after completion or error are ignored.
    assert_eq!(
        audit.on_page(&full_page(false, 40, false)),
        NoticeAuditStep {
            enable_global: false,
            next_offset: None,
            finished: false,
        }
    );

    // Stops at MAX_SHOW_NOTICE_PAGES even if the server never sets `last_page`.
    let mut capped = NoticeAudit::start();
    for page_idx in 0..MAX_SHOW_NOTICE_PAGES {
        let step = capped.on_page(&full_page(true, (page_idx as i64 + 1) * 20, false));
        assert!(!step.enable_global);
        if page_idx + 1 < MAX_SHOW_NOTICE_PAGES {
            assert_eq!(step.next_offset, Some((page_idx as i64 + 1) * 20));
            assert!(!step.finished);
        } else {
            assert_eq!(step.next_offset, None);
            assert!(step.finished);
        }
    }

    // Error stops the audit without panicking or further paging.
    let mut errored = NoticeAudit::start();
    errored.on_error();
    assert_eq!(
        errored.on_page(&full_page(false, 20, false)),
        NoticeAuditStep {
            enable_global: false,
            next_offset: None,
            finished: false,
        }
    );
}

#[test]
fn pending_push_bypasses_batch_until_live_or_expired_and_batch_offline_tracks_misses() {
    let start = Instant::now();
    let mut rule = subscribed(start);

    // A named push marks the streamer pending so status probes bypass cached
    // batch offline results until either live is confirmed or PENDING_LIMIT elapses.
    rule.pushed(
        &LiveNotice {
            uid: Some(1),
            ..LiveNotice::default()
        },
        start + Duration::from_secs(5),
    );
    assert!(rule.has_pending_push("a", start + Duration::from_secs(5)));
    assert!(rule.has_pending_push("a", start + Duration::from_secs(60)));
    assert!(!rule.has_pending_push("b", start + Duration::from_secs(5)));
    assert!(!rule.has_pending_push("a", start + Duration::from_secs(5) + PENDING_LIMIT));

    // Confirming live clears pending immediately.
    rule.checked(
        "a",
        start + Duration::from_secs(6),
        true,
        DEFAULT_CHECK_INTERVAL,
    );
    assert!(!rule.has_pending_push("a", start + Duration::from_secs(7)));

    // A subsequent offline observation (e.g. from batch precheck) resets
    // `last_live` so a later unpushed live transition is still counted as missed.
    let offline_at = start
        + Duration::from_secs(5)
        + missed_push_window(DEFAULT_CHECK_INTERVAL, rule.safety_check());
    rule.checked("a", offline_at, false, DEFAULT_CHECK_INTERVAL);
    assert!(rule.checked(
        "a",
        offline_at + Duration::from_secs(60),
        true,
        DEFAULT_CHECK_INTERVAL,
    ));
}

#[test]
fn switching_account_resets_refresh_outage_and_diagnostics() {
    #[derive(Default)]
    struct RecordingAlerts {
        alerts: Mutex<Vec<RuntimeAlert>>,
    }

    impl RuntimeAlertSink for RecordingAlerts {
        fn emit(self: Arc<Self>, alert: RuntimeAlert) {
            self.alerts.lock().push(alert);
        }
    }

    let start = Instant::now();
    let notifications = BigoNotifications::default();
    let sink = Arc::new(RecordingAlerts::default());
    let _ = notifications.alerts.set(sink.clone());

    let account_settings = |id: &str, version: i64| Settings::Account {
        id: id.to_owned(),
        version,
        route: ResolvedRoute::default(),
    };

    let mut account = None;
    let mut backoff = FIRST_BACKOFF;
    let mut last_refresh = None;
    notifications.apply_account_change(
        &mut account,
        &account_settings("acct-a", 1),
        &mut backoff,
        &mut last_refresh,
    );
    assert_eq!(account.as_deref(), Some("acct-a"));

    // Populate Account A with confirmed subscriptions, missed pushes, an
    // alerted outage, an error message, elevated backoff, and a recent refresh.
    *notifications.rule.lock() = subscribed(start);
    notifications.set_listener(ListenerState::Connected, None, None);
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
    {
        let mut listener = notifications.listener.lock();
        listener.state = ListenerState::Error;
        listener.reason = Some(PollingReason::SignedOut);
        listener.message = Some("Account A signed out".to_owned());
        listener.down(start);
        assert!(listener.take_alert(start + DOWN_ALERT_AFTER));
    }
    backoff = MAX_REFUSED_BACKOFF;
    last_refresh = Some(start);
    let alerts_before_switch = sink.alerts.lock().len();

    // Updating the same profile (e.g. version bump from refresh_profile) must
    // keep refresh cooldown, outage, diagnostics, and cached subscriptions.
    notifications.apply_account_change(
        &mut account,
        &account_settings("acct-a", 2),
        &mut backoff,
        &mut last_refresh,
    );
    assert_eq!(last_refresh, Some(start));
    assert_eq!(backoff, MAX_REFUSED_BACKOFF);
    let status_same = notifications.status();
    assert_eq!(status_same.message.as_deref(), Some("Account A signed out"));
    assert_eq!(status_same.missed_pushes, 3);
    assert!(status_same.last_missed_at.is_some());
    assert!(status_same.down_since.is_some());
    assert!(notifications.rule.lock().not_arriving());

    // Switching directly to Account B clears Account A's refresh cooldown,
    // outage timer (without emitting a restored alert), error message,
    // missed-push diagnostics, and cached subscriptions.
    notifications.apply_account_change(
        &mut account,
        &account_settings("acct-b", 1),
        &mut backoff,
        &mut last_refresh,
    );
    assert_eq!(account.as_deref(), Some("acct-b"));
    assert_eq!(last_refresh, None);
    assert_eq!(backoff, FIRST_BACKOFF);
    assert_eq!(
        sink.alerts.lock().len(),
        alerts_before_switch,
        "switching accounts must not emit a spurious restored alert"
    );
    let status_switched = notifications.status();
    assert_eq!(status_switched.message, None);
    assert_eq!(status_switched.missed_pushes, 0);
    assert_eq!(status_switched.last_missed_at, None);
    assert_eq!(status_switched.down_since, None);
    assert_eq!(notifications.listener.lock().alert_at(), None);
    assert!(!notifications.rule.lock().not_arriving());

    // Account B connects and must re-subscribe (FOLLOW + LIVE_NOTICE) every
    // monitored streamer with a stored uid.
    let t_b = start + Duration::from_secs(60);
    notifications.on_connected(t_b, ACCOUNT_UID + 1);
    {
        let mut rule = notifications.rule.lock();
        let mut resubs = Vec::new();
        while let Some(uid) = rule.next_subscription(t_b) {
            resubs.push(uid);
            rule.subscribed(uid, Ok(()), t_b);
        }
        resubs.sort();
        assert_eq!(resubs, [1, 2]);
        rule.checked("a", t_b, false, DEFAULT_CHECK_INTERVAL);
    }
    notifications.checked(
        "a",
        t_b + Duration::from_secs(10),
        true,
        DEFAULT_CHECK_INTERVAL,
    );
    assert_eq!(notifications.status().missed_pushes, 1);

    // Reconnecting the same profile with the same BIGO uid preserves
    // missed_pushes and confirmed subscriptions.
    notifications.rule.lock().disconnected();
    let t_same_uid = t_b + Duration::from_secs(20);
    notifications.on_connected(t_same_uid, ACCOUNT_UID + 1);
    assert_eq!(notifications.status().missed_pushes, 1);
    assert_eq!(
        notifications.rule.lock().next_subscription(t_same_uid),
        None
    );

    // Replacing cookies in place on the same profile with another BIGO account
    // resets missed_pushes/last_missed_at and clears cached subscriptions.
    notifications.rule.lock().disconnected();
    let t_other_uid = t_b + Duration::from_secs(30);
    notifications.on_connected(t_other_uid, ACCOUNT_UID + 2);
    let status_swapped = notifications.status();
    assert_eq!(status_swapped.missed_pushes, 0);
    assert_eq!(status_swapped.last_missed_at, None);
    let mut swapped_resubs = Vec::new();
    {
        let mut rule = notifications.rule.lock();
        while let Some(uid) = rule.next_subscription(t_other_uid) {
            swapped_resubs.push(uid);
        }
    }
    swapped_resubs.sort();
    assert_eq!(swapped_resubs, [1, 2]);
}

#[test]
fn ticket_refused_maps_to_refused_backoff() {
    use reqwest::StatusCode;

    for status in [
        StatusCode::FORBIDDEN,
        StatusCode::PRECONDITION_FAILED,
        StatusCode::TOO_MANY_REQUESTS,
    ] {
        assert!(matches!(
            ticket_error(NativeError::TicketRefused(status), false),
            Ended::Refused(_)
        ));
        assert!(matches!(
            ticket_error(NativeError::TicketRefused(status), true),
            Ended::Refused(_)
        ));
    }
    assert!(matches!(
        ticket_error(NativeError::SignedOut, true),
        Ended::SignedOut(_)
    ));
    assert!(matches!(
        ticket_error(NativeError::Timeout("ticket"), false),
        Ended::Failed(_)
    ));
}

#[test]
fn consecutive_subscribe_refusals_pause_follow_bursts() {
    let start = Instant::now();
    let mut rule = Rule::default();
    rule.set_streamers(HashMap::from([
        ("s1".into(), member(1)),
        ("s2".into(), member(2)),
        ("s3".into(), member(3)),
        ("s4".into(), member(4)),
        ("s5".into(), member(5)),
    ]));
    rule.connected(start, ACCOUNT_UID);

    // First two refusals back off only their own uids and allow other
    // streamers to continue subscribing.
    let first = rule.next_subscription(start).unwrap();
    let outcome = rule
        .subscribed(first, Err(Refusal::Follow(Some(5))), start)
        .unwrap();
    assert_eq!(outcome.retry_in, FIRST_SUBSCRIBE_RETRY);
    assert_eq!(outcome.burst_pause, None);
    assert!(rule.has_unsent(start));

    let second = rule.next_subscription(start).unwrap();
    let outcome = rule
        .subscribed(second, Err(Refusal::Follow(Some(5))), start)
        .unwrap();
    assert_eq!(outcome.burst_pause, None);
    assert!(rule.has_unsent(start));

    // The third consecutive refusal pauses further follow bursts for 30s.
    let third = rule.next_subscription(start).unwrap();
    let outcome = rule
        .subscribed(third, Err(Refusal::Follow(Some(5))), start)
        .unwrap();
    assert_eq!(outcome.burst_pause, Some(FIRST_SUBSCRIBE_RETRY));
    assert!(!rule.has_unsent(start));
    assert_eq!(rule.next_subscription(start), None);
    assert_eq!(rule.next_retry(start), Some(start + FIRST_SUBSCRIBE_RETRY));

    // When the pause expires, a fourth consecutive refusal doubles the pause
    // to 60s.
    let after_first_pause = start + FIRST_SUBSCRIBE_RETRY;
    assert!(rule.has_unsent(after_first_pause));
    let fourth = rule.next_subscription(after_first_pause).unwrap();
    let outcome = rule
        .subscribed(fourth, Err(Refusal::Follow(Some(5))), after_first_pause)
        .unwrap();
    assert_eq!(outcome.burst_pause, Some(FIRST_SUBSCRIBE_RETRY * 2));
    assert!(!rule.has_unsent(after_first_pause));
    assert_eq!(
        rule.next_retry(after_first_pause),
        Some(after_first_pause + FIRST_SUBSCRIBE_RETRY * 2)
    );

    // An accepted subscription clears the burst pause and resumes immediately.
    let after_second_pause = after_first_pause + FIRST_SUBSCRIBE_RETRY * 2;
    let probe = rule.next_subscription(after_second_pause).unwrap();
    assert_eq!(rule.subscribed(probe, Ok(()), after_second_pause), None);
    assert!(rule.has_unsent(after_second_pause));
    assert!(rule.next_subscription(after_second_pause).is_some());
}

#[test]
fn follow_limit_pauses_immediately_and_blocklist_refusals_stay_isolated() {
    let start = Instant::now();
    let mut rule = Rule::default();
    rule.set_streamers(HashMap::from([
        ("s1".into(), member(1)),
        ("s2".into(), member(2)),
        ("s3".into(), member(3)),
        ("s4".into(), member(4)),
    ]));
    rule.connected(start, ACCOUNT_UID);

    // Blocklist refusals (codes 2 and 4) back off only that streamer to
    // MAX_SUBSCRIBE_RETRY and do not trip the global burst pause even across
    // three consecutive blocked targets.
    for code in [2, 4, 2] {
        let uid = rule.next_subscription(start).unwrap();
        let outcome = rule
            .subscribed(uid, Err(Refusal::Follow(Some(code))), start)
            .unwrap();
        assert_eq!(outcome.retry_in, MAX_SUBSCRIBE_RETRY);
        assert_eq!(outcome.burst_pause, None);
    }
    assert!(rule.has_unsent(start));

    // Follow-limit refusal (code 6) pauses further follow attempts immediately
    // for MAX_SUBSCRIBE_RETRY on the very first occurrence.
    let capped = rule.next_subscription(start).unwrap();
    let outcome = rule
        .subscribed(
            capped,
            Err(Refusal::Follow(Some(Refusal::FOLLOW_LIMIT_REACHED))),
            start,
        )
        .unwrap();
    assert_eq!(outcome.retry_in, MAX_SUBSCRIBE_RETRY);
    assert_eq!(outcome.burst_pause, Some(MAX_SUBSCRIBE_RETRY));
    assert!(!rule.has_unsent(start));
    assert_eq!(rule.next_retry(start), Some(start + MAX_SUBSCRIBE_RETRY));
}

#[test]
fn linkd_login_restrictions_and_kicks_map_to_distinct_reconnect_policies() {
    assert!(matches!(
        connect_error(NativeError::AuthRejected { result: 527 }),
        Ended::SignedOut(_)
    ));
    assert!(matches!(
        connect_error(NativeError::LoginRestricted(
            LoginRestriction::UserBlacklist
        )),
        Ended::Blocked(_)
    ));
    assert!(matches!(
        connect_error(NativeError::LoginRestricted(LoginRestriction::AppBlacklist)),
        Ended::Blocked(_)
    ));
    assert!(matches!(
        connect_error(NativeError::LoginRestricted(
            LoginRestriction::ExceedUserLimits
        )),
        Ended::Refused(_)
    ));

    assert!(matches!(
        event_error(NativeError::Kicked(LinkdKick::Im { cause: 12 })),
        Ended::Refused(_)
    ));
    for cause in [
        GlobalKickCause::Blacklist,
        GlobalKickCause::UserFrozen,
        GlobalKickCause::AccountFrozen,
        GlobalKickCause::AccountDeletedOrConflict,
        GlobalKickCause::AccountHacked,
    ] {
        assert!(
            matches!(
                event_error(NativeError::Kicked(LinkdKick::Global { cause })),
                Ended::Blocked(_)
            ),
            "{cause:?}"
        );
    }
    for cause in [
        GlobalKickCause::OtherLogin,
        GlobalKickCause::LowLevelLogin,
        GlobalKickCause::WebLogin,
    ] {
        assert!(
            matches!(
                event_error(NativeError::Kicked(LinkdKick::Global { cause })),
                Ended::Evicted(_)
            ),
            "{cause:?}"
        );
    }
    assert!(matches!(
        event_error(NativeError::Kicked(LinkdKick::Global {
            cause: GlobalKickCause::CookieExpired,
        })),
        Ended::SignedOut(_)
    ));
    assert!(matches!(
        event_error(NativeError::LinkdOverloaded { level: 2 }),
        Ended::Failed(_)
    ));
}
