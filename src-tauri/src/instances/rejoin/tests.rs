use super::*;

#[test]
fn a_back_off_waits_at_least_90_seconds() {
    let base = Duration::from_secs(12);
    assert_eq!(first_wait(Policy::BackOff, base), BACK_OFF);
    assert_eq!(first_wait(Policy::BackOff, Duration::from_secs(120)), Duration::from_secs(120));
    assert_eq!(first_wait(Policy::Rejoin, base), base);
    assert_eq!(first_wait(Policy::ToPlace, base), base);
}

#[test]
fn the_breaker_counts_relaunches_within_the_window() {
    let t0: i64 = 1_700_000_000_000;
    let min: i64 = 60_000;
    let window = 10 * min;
    let mut times = VecDeque::new();
    assert_eq!(recent_ms(&mut times, t0, window), 0);
    for m in [0, 4, 8] {
        times.push_back(t0 + m * min);
    }
    assert_eq!(recent_ms(&mut times, t0 + 9 * min, window), 3, "3 in 10 minutes: a breaker of 3 trips");
    assert_eq!(recent_ms(&mut times, t0 + 10 * min, window), 2);
    assert_eq!(recent_ms(&mut times, t0 + 14 * min, window), 1);
    assert_eq!(times.front(), Some(&(t0 + 8 * min)));
    assert_eq!(recent_ms(&mut times, t0 + 60 * min, window), 0);
    assert!(times.is_empty());
}

#[test]
fn persisted_breaker_round_trips_and_prunes_old_entries() {
    let now: i64 = 1_700_000_000_000;
    let entries = vec![(1, VecDeque::from([now - 20_000, now - 5_000])), (2, VecDeque::from([now - 100_000]))];
    let json = encode_recent(&entries, now, 30_000);
    let decoded = decode_recent(&json);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].0, 1);
    assert_eq!(decoded[0].1, VecDeque::from([now - 20_000, now - 5_000]));
    assert!(decode_recent("not valid json").is_empty());
}

#[test]
fn retries_slow_down_to_two_minutes() {
    let secs: Vec<u64> = [0, 1, 2, 3, 4, 40].map(|t| retry_wait(t).as_secs()).to_vec();
    assert_eq!(secs, [15, 30, 60, 120, 120, 120]);
    assert!(RETRY_FOR > 10 * retry_wait(3));
}

#[test]
fn an_outage_slows_retries_and_lifts_the_hour_limit() {
    let secs: Vec<u64> = [0, 1, 2, 3, 4].map(|t| outage_wait(t).as_secs()).to_vec();
    assert_eq!(secs, [60, 120, 300, 600, 600]);
    let min = |m: u64| Duration::from_secs(m * 60);
    assert!(gives_up(min(61), min(61)));
    assert!(!gives_up(min(120), min(1)));
    assert!(!gives_up(min(180), min(59)));
    assert!(gives_up(min(180), min(61)));
    assert!(gives_up(OUTAGE_MAX, Duration::ZERO));
}

#[test]
fn a_wave_needs_three_accounts_within_30_seconds() {
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    let mut one: VecDeque<(Instant, i64)> = [(at(0), 1), (at(1), 1), (at(2), 1)].into();
    assert_eq!(wave(&mut one, at(2)), 1);
    let mut three: VecDeque<(Instant, i64)> = [(at(0), 1), (at(15), 2), (at(30), 3)].into();
    assert_eq!(wave(&mut three, at(30)), WAVE_K);
    let mut spread: VecDeque<(Instant, i64)> = [(at(0), 1), (at(15), 2), (at(31), 3)].into();
    assert_eq!(wave(&mut spread, at(31)), 2);
    assert_eq!(spread.len(), 2, "the old drop is forgotten");
}

#[test]
fn an_outage_forgets_only_its_own_relaunches() {
    let mut entries = vec![(1, VecDeque::from([100, 200, 300])), (2, VecDeque::from([50]))];
    drop_since(&mut entries, 200);
    assert_eq!(entries, vec![(1, VecDeque::from([100])), (2, VecDeque::from([50]))]);
}

#[test]
fn says_it_is_waiting_once_per_outage_not_once_per_client() {
    let t0 = Instant::now();
    assert!(say_waiting(t0));
    assert!(!say_waiting(t0 + Duration::from_secs(1)));
    assert!(!say_waiting(t0 + WAITING_SAY_EVERY - Duration::from_secs(1)));
    assert!(say_waiting(t0 + WAITING_SAY_EVERY));
}

#[test]
fn only_what_can_pass_by_itself_is_tried_again() {
    let passing = [
        AppError::Network("x".into()),
        AppError::RateLimited(5),
        AppError::Roblox("HTTP 503".into()),
        AppError::Roblox("no ticket".into()),
        AppError::Locked,
        AppError::Wait("x".into()),
        AppError::Busy("x".into()),
    ];
    for e in passing {
        assert!(e.temporary(), "{e}");
    }
    for e in [
        AppError::CookieInvalid,
        AppError::Challenge,
        AppError::BoundSessionRequired,
        AppError::NotFound,
        AppError::Invalid("x".into()),
        AppError::Roblox("HTTP 403".into()),
    ] {
        assert!(!e.temporary(), "{e}");
    }
}

#[test]
fn an_unlocked_account_cools_down_for_a_day() {
    let list = [(7, 1_000), (8, 0)];
    assert!(cooling(&list, 7, 1_000 + RECENT_KEEP_MS - 1));
    assert!(!cooling(&list, 7, 1_000 + RECENT_KEEP_MS));
    assert!(!cooling(&list, 9, 1_000));
}

#[test]
fn the_backoff_doubles_and_is_capped() {
    assert_eq!(backoff(6_000, 0), 6_000);
    assert_eq!(backoff(6_000, 1), 12_000);
    assert_eq!(backoff(6_000, 3), 48_000);
    assert_eq!(backoff(6_000, 40), backoff(6_000, 16));
    assert_eq!(backoff(u32::MAX, 1), u32::MAX, "saturates");
    assert!((59_000..=61_000).contains(&jittered(backoff(6_000, 5)).as_millis()));
}

#[test]
fn server_rejoin_falls_back_to_place_when_flagged() {
    let srv = LaunchTarget::Server { place_id: 1818, job_id: "job-1".into() };
    let r = |target: &LaunchTarget, fallback_place| Rejoin {
        from: "i".into(),
        account_id: 1,
        target: target.clone(),
        rejoins: 1,
        cause: CrashKind::Disconnect,
        fallback_place,
        policy: Policy::Rejoin,
        last_server: None,
        rescue: None,
        outage: false,
    };
    assert_eq!(effective_target(&r(&srv, false), false), srv);
    assert_eq!(effective_target(&r(&srv, true), true), LaunchTarget::Place { place_id: 1818, launch_data: None });
    let place = LaunchTarget::Place { place_id: 1818, launch_data: Some("hi".into()) };
    assert_eq!(effective_target(&r(&place, true), false), place, "non-Server targets stay untouched");

    let last = LaunchTarget::Server { place_id: 1818, job_id: "job-2".into() };
    let lost = Rejoin { last_server: Some(last.clone()), ..r(&place, true) };
    assert_eq!(effective_target(&lost, true), last, "the account opted in");
    assert_eq!(effective_target(&lost, false), place);
    assert_eq!(
        effective_target(&Rejoin { cause: CrashKind::Crash, ..lost.clone() }, true),
        place,
        "a crash keeps its target"
    );

    let siblings = LaunchTarget::Server { place_id: 1919, job_id: "job-3".into() };
    let rescued = Rejoin { rescue: Some(siblings.clone()), ..lost };
    assert_eq!(effective_target(&rescued, true), siblings, "a failed teleport follows its siblings first");
    assert_eq!(effective_target(&Rejoin { last_server: None, ..rescued }, false), siblings);
}

#[test]
fn disconnects_follow_auto_rejoin_and_the_rest_auto_restart() {
    let v = |auto_rejoin, auto_restart_on_crash| Settings { auto_rejoin, auto_restart_on_crash, ..Settings::default() };
    assert!(enabled(&v(true, false), CrashKind::Disconnect));
    assert!(!enabled(&v(true, false), CrashKind::Crash) && !enabled(&v(true, false), CrashKind::Hang));
    assert!(enabled(&v(false, true), CrashKind::Crash) && enabled(&v(false, true), CrashKind::Hang));
    assert!(!enabled(&v(false, true), CrashKind::Disconnect));
    assert!(!enabled(&v(true, true), CrashKind::Mem));
    assert!(enabled(&Settings { mem_restart_mb: 4_096, ..Settings::default() }, CrashKind::Mem));
}
