use super::connection::{METRICS_EVERY, relay_answers_close};
use super::outbound::{LastWord, OUTBOUND_QUEUE, PREVIEW_BACKLOG, oversized};
use super::pairing::{PENDING_DEVICE_MS, pairing_open, sanitize_label};
use super::reconnect::jittered;
use super::viewers::{Bucket, RELEASE_BURST, RPC_BURST, RPC_PER_SEC, join_refusal, kick, refuse_lift};
use super::*;
use crate::commands::now_ms;
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;

#[test]
fn labels_lose_invisible_stacked_and_blank_characters() {
    assert_eq!(sanitize_label("Ph\u{202E}one\u{E0041}\u{2028}  X\u{FE0F}"), "Phone X");
    assert_eq!(sanitize_label("a\u{0301}\u{0301}\u{0301}b"), "a\u{0301}b");
    assert_eq!(sanitize_label("\u{3164}\u{115F}\u{2800}\u{0301}"), "Remote browser");
    assert_eq!(sanitize_label("\u{2066}A\u{2069}\u{061C}\u{0890}\u{0891}\u{2029}\u{E0001}\u{0085}B"), "AB");
    assert_eq!(sanitize_label(&"x".repeat(100)).chars().count(), 64);
    for mark in ['\u{0E31}', '\u{0F71}', '\u{1D165}', '\u{0903}', '\u{20DD}'] {
        assert_eq!(sanitize_label(&format!("a{}b", mark.to_string().repeat(40))), format!("a{mark}b"));
    }
}

#[test]
fn the_relay_message_cap_covers_what_the_relay_may_send() {
    let relay = include_str!("../../../server/remote-relay/src/lib.rs");
    let size = |name: &str| -> usize {
        let line = relay.lines().find(|l| l.starts_with(&format!("pub const {name}: usize = "))).expect(name);
        line.trim_end_matches(';')
            .rsplit(" = ")
            .next()
            .unwrap()
            .split('*')
            .map(|n| n.trim().parse::<usize>().unwrap())
            .product()
    };
    assert!(size("MAX_VIEWER_FRAME") <= MAX_RELAY_MESSAGE);
    assert!(size("MAX_TEXT_FRAME") + 1024 <= MAX_RELAY_MESSAGE);
}

#[test]
fn a_goodbye_overtakes_queued_previews_and_nothing_follows_a_close() {
    let sent: Arc<Mutex<Vec<WsMsg>>> = Arc::default();
    let sink = futures_util::sink::unfold(sent.clone(), |sent, msg| async move {
        sent.lock().unwrap().push(msg);
        Ok::<_, std::io::Error>(sent)
    });
    let one_thread = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    one_thread.block_on(async move {
        let (out, writer) = Outbound::spawn(Box::pin(sink));
        assert!(out.offer(WsMsg::Text("preview".into())));
        out.goodbye(Goodbye::Off, None).await;
        out.close().await;
        out.send(WsMsg::Text("late".into())).await;
        writer.await.unwrap();
    });
    let sent = sent.lock().unwrap();
    let words: Vec<String> = sent.iter().map(|m| m.to_text().unwrap_or_default().to_owned()).collect();
    assert_eq!(words, [Goodbye::Off.message().to_string(), "preview".into(), String::new()]);
    assert!(matches!(sent.last(), Some(WsMsg::Close(_))));
}

#[test]
fn alerts_left_at_a_relay_are_taken_back_only_once_it_says_so() {
    let identity = PcIdentity::generate();
    let visit = |answers: &'static [&'static str]| {
        tauri::async_runtime::block_on(async {
            let relay = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}", relay.local_addr().unwrap());
            let visit = tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(relay.accept().await.unwrap().0).await.unwrap();
                let hello = ws.next().await.unwrap().unwrap();
                for answer in answers {
                    ws.send(WsMsg::Text((*answer).into())).await.unwrap();
                }
                if answers.is_empty() {
                    return (hello, None);
                }
                (hello, ws.next().await.and_then(std::result::Result::ok))
            });
            let ready = ArmedRelay::new(&url, &identity).visit().await;
            (ready, visit.await.unwrap())
        })
    };
    let hello = WsMsg::Text(pc_hello(&identity, &[]).to_string().into());

    let (ready, heard) = visit(&[r#"{"t":"pong"}"#, r#"{"t":"pc_ready","offlineForMs":240000}"#]);
    assert_eq!(ready.unwrap()["offlineForMs"], 240_000, "the phone still hears that the PC is back");
    assert_eq!(heard.0, hello);
    assert!(matches!(heard.1, Some(WsMsg::Close(_))));

    let (ready, heard) = visit(&[]);
    assert_eq!((ready, heard.0), (None, hello), "gone before it answered");
}

#[test]
fn a_goodbye_counts_as_heard_only_when_the_relay_answers_the_close() {
    type Heard = std::result::Result<WsMsg, ()>;
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    let late = WsMsg::Text("late".into());
    let answered = |said: Vec<Heard>, then_silent: bool| {
        let said = futures_util::stream::iter(said);
        let silent = futures_util::stream::pending();
        rt.block_on(async {
            if then_silent {
                relay_answers_close(&mut said.chain(silent)).await
            } else {
                relay_answers_close(&mut said.boxed()).await
            }
        })
    };
    assert!(answered(vec![Ok(late.clone()), Ok(WsMsg::Close(None))], true));
    assert!(!answered(vec![Ok(late.clone())], true), "a dead link");
    assert!(!answered(vec![Ok(late), Err(())], false), "a broken link");
}

#[test]
fn a_goodbye_waits_until_it_is_sent_but_never_long() {
    let remote = Arc::new(Remote::new());
    let began = Instant::now();
    remote.goodbye(Goodbye::Sleep);
    assert!(began.elapsed() < GOODBYE_MAX, "nobody to tell");

    let (tx, mut signals) = mpsc::unbounded_channel();
    remote.lock().ctrl_tx = Some(tx);
    let leaving = std::thread::spawn({
        let remote = remote.clone();
        move || remote.goodbye_at_exit(Goodbye::Restart)
    });
    let Some(ControlSignal::Bye { why, until_sent }) = signals.blocking_recv() else { panic!("a goodbye") };
    assert!(remote.exiting() && !leaving.is_finished());
    let (out, _queued, mut spoken) = Outbound::lanes();
    tauri::async_runtime::block_on(out.goodbye(why, Some(until_sent)));
    assert!(!leaving.is_finished(), "queued is not sent");
    assert!(matches!(spoken.try_recv(), Ok(LastWord(Goodbye::Restart, _))));
    leaving.join().unwrap();

    let began = Instant::now();
    remote.goodbye(Goodbye::Off);
    assert!((GOODBYE_MAX..GOODBYE_MAX * 4).contains(&began.elapsed()), "a stuck connection is given up on");
}

#[test]
fn a_burst_of_list_changes_queues_one_broadcast() {
    let remote = Remote::new();
    let (tx, mut rx) = mpsc::unbounded_channel();
    remote.lock().ctrl_tx = Some(tx);
    remote.notify_accounts_changed();
    assert!(rx.try_recv().is_err(), "nobody is watching");
    remote.lock().connected_viewers.insert(Uuid::new_v4(), Uuid::new_v4());
    for _ in 0..100 {
        remote.notify_accounts_changed();
        remote.notify_instances_changed();
    }
    assert!(matches!(rx.try_recv(), Ok(ControlSignal::Broadcast)));
    assert!(rx.try_recv().is_err());
    let due = std::mem::take(&mut remote.lock().broadcasts);
    assert!(due.accounts && due.instances && !due.lock_state);
    remote.notify_lock_state_changed();
    assert!(matches!(rx.try_recv(), Ok(ControlSignal::Broadcast)));
}

#[test]
fn a_pending_device_spends_only_time_the_pc_was_awake_connected_and_unpaused() {
    let db = crate::storage::Db::open_in_memory().unwrap();
    let row = crate::storage::RemoteDeviceRow {
        id: Uuid::new_v4().to_string(),
        label: "Phone".into(),
        pubkey: vec![4; 65],
        room_token: "token".into(),
        role: RemoteRole::Readonly,
        scope: Scope::All,
        created_at: 1,
        last_seen_at: None,
    };
    db.remote_device_insert(&row, PENDING_DEVICE_MS, &[]).unwrap();
    let t0 = Instant::now();
    let mut first = PendingClock::new(t0);
    assert!(
        first.spend(&db, t0 + Duration::from_secs(3600), true).is_empty(),
        "an hour asleep counts as one late tick"
    );
    assert!(first.spend(&db, t0 + Duration::from_secs(3603), false).is_empty(), "paused");
    let mut second = PendingClock::new(t0);
    let ticks = u32::try_from(PENDING_DEVICE_MS / 3_000).unwrap();
    for n in 1..ticks - 2 {
        assert!(second.spend(&db, t0 + METRICS_EVERY * n, true).is_empty(), "tick {n}");
    }
    assert_eq!(
        second.spend(&db, t0 + METRICS_EVERY * (ticks - 2), true),
        ["Phone"],
        "a new connection brings no time back"
    );
}

#[test]
fn a_pairing_never_opens_while_remote_is_paused() {
    let remote = Remote::new();
    remote.lock().paused = true;
    assert!(remote.open_pairing(ActivePairing::new(i64::MAX)).is_err());
    assert!(remote.lock().pairing.is_none());
    remote.lock().paused = false;
    assert!(matches!(remote.open_pairing(ActivePairing::new(i64::MAX)), Ok(None)));
}

#[test]
fn a_session_turned_away_for_pause_or_crowding_says_so() {
    assert_eq!(join_refusal(true, true), Some("paused"));
    assert_eq!(join_refusal(false, true), Some("device_sessions"));
    assert_eq!(join_refusal(false, false), None);
    let kicked: serde_json::Value = match kick(Uuid::nil(), Some("paused")) {
        WsMsg::Text(t) => serde_json::from_str(&t).unwrap(),
        _ => unreachable!(),
    };
    assert_eq!(kicked["code"], "paused");
}

#[test]
fn pausing_closes_an_open_pairing() {
    let remote = Remote::new();
    let (tx, mut rx) = mpsc::unbounded_channel();
    remote.lock().ctrl_tx = Some(tx);
    let joiner = Uuid::new_v4();
    let mut p = ActivePairing::new(i64::MAX);
    p.joiner = Some(joiner);
    let pair = p.pair_id.clone();
    remote.lock().pairing = Some(p);
    remote.pause(true);
    assert!(remote.lock().pairing.is_none() && remote.lock().paused);
    assert!(matches!(rx.try_recv(), Ok(ControlSignal::SendPairMsg { viewer_id, .. }) if viewer_id == joiner));
    assert!(matches!(rx.try_recv(), Ok(ControlSignal::ClosePair { pair_id }) if pair_id == pair));
    assert!(matches!(rx.try_recv(), Ok(ControlSignal::Pause)));
    remote.lock().pairing = Some(ActivePairing::new(i64::MAX));
    remote.pause(false);
    assert!(remote.lock().pairing.is_some(), "resuming leaves a pairing alone");
}

#[test]
fn each_session_of_a_device_gets_its_own_first_refused_lift() {
    let t0 = Instant::now();
    let mut releases = Bucket::new(t0, 1.0, 0.0);
    let (mut a, mut b) = (false, false);
    assert_eq!(refuse_lift(&mut releases, &mut a, t0), None);
    assert_eq!(refuse_lift(&mut releases, &mut a, t0), Some(true));
    assert_eq!(refuse_lift(&mut releases, &mut a, t0), Some(false));
    assert_eq!(refuse_lift(&mut releases, &mut b, t0), Some(true), "another session's input is let go of too");
    assert_eq!(refuse_lift(&mut releases, &mut b, t0), Some(false));
}

#[test]
fn an_aborted_or_expired_pairing_is_not_open() {
    let mut p = ActivePairing::new(i64::MAX);
    assert!(pairing_open(&p));
    p.stage = PairStage::Aborted;
    assert!(!pairing_open(&p));
    assert!(!pairing_open(&ActivePairing::new(now_ms() - 1)));
}

#[test]
fn the_old_default_relay_means_the_default() {
    let default = RemoteSettings::default().relay_url;
    assert_eq!(validate_relay_url(LEGACY_RELAY_URL).unwrap(), default);
    assert_eq!(validate_relay_url(" ").unwrap(), default);
    assert!(is_official_relay(&default) && !is_official_relay("wss://relay.example/ws"));
    assert!(validate_relay_url("ws://relay.example/ws").is_err());
}

#[test]
fn every_build_takes_a_custom_wss_relay() {
    assert_eq!(validate_relay_url(" wss://relay.example/ws/remote ").unwrap(), "wss://relay.example/ws/remote");
    assert_eq!(validate_relay_url("ws://127.0.0.1:8788/ws/remote").unwrap(), "ws://127.0.0.1:8788/ws/remote");
    assert!(validate_relay_url("https://relay.example/ws").is_err());
    assert!(validate_relay_url("wss://relay.example/custom").is_err());
    assert_eq!(validate_relay_url("WSS://Relay.Example/ws/remote").unwrap(), "wss://relay.example/ws/remote");
    assert_eq!(validate_relay_url("ws://[::1]:8788/ws/remote").unwrap(), "ws://[::1]:8788/ws/remote");
    let default = RemoteSettings::default().relay_url;
    assert_eq!(validate_relay_url("WSS://Remote.roalt.dev/ws/remote/").unwrap(), default);
    assert!(validate_relay_url("not a url").is_err());
}

#[test]
fn oversized_answers_become_short_errors() {
    let huge = RemoteEvent::RpcResult { req_id: 9, ok: true, data: None, error: None, code: None };
    assert!(matches!(oversized(&huge, 1 << 20), Some(RemoteEvent::RpcResult { req_id: 9, ok: false, .. })));
    assert!(matches!(
        oversized(&RemoteEvent::InstancesUpdated { batch: 0, instances: vec![] }, 1 << 20),
        Some(RemoteEvent::Notice { error: true, .. })
    ));
}

#[test]
fn previews_never_take_more_than_their_backlog() {
    let (out, _queued, _spoken) = Outbound::lanes();
    let offered = (0..OUTBOUND_QUEUE).filter(|_| out.offer(WsMsg::Text("p".into()))).count();
    assert_eq!(offered, PREVIEW_BACKLOG);
    assert!(out.queue.try_send(WsMsg::Text("ack".into())).is_ok(), "control frames still get in");
}

#[test]
fn rpc_bucket_allows_a_burst_then_its_rate() {
    let t0 = Instant::now();
    let mut b = Bucket::new(t0, RPC_BURST, RPC_PER_SEC);
    assert_eq!((0..40).filter(|_| b.take(t0)).count(), RPC_BURST as usize);
    assert!(!b.take(t0));
    assert!(b.take(t0 + Duration::from_millis(100)));
    assert!(!b.take(t0 + Duration::from_millis(100)));
    assert_eq!((0..40).filter(|_| b.take(t0 + Duration::from_secs(60))).count(), RPC_BURST as usize);
}

#[test]
fn lifts_have_a_budget_of_their_own() {
    let t0 = Instant::now();
    let mut budget = DeviceBudget::new(t0);
    while budget.inputs.take(t0) {}
    assert_eq!(
        (0..1000).filter(|_| budget.releases.take(t0)).count(),
        RELEASE_BURST as usize,
        "moves never use up lifts, and lifts are capped"
    );
    assert!(budget.releases.take(t0 + Duration::from_millis(10)));
}

#[test]
fn frames_over_the_relay_cap_are_refused() {
    assert!(fits_frame(MAX_WIRE_FRAME - BIN_HEADER_LEN - SEAL_OVERHEAD));
    assert!(!fits_frame(MAX_WIRE_FRAME - BIN_HEADER_LEN - SEAL_OVERHEAD + 1));
    assert!(fits_frame(preview::MAX_JPEG + 300));
}

#[test]
fn reconnect_waits_are_spread_up_to_their_cap() {
    let cap = Duration::from_secs(8);
    let waits: Vec<Duration> = (0..200).map(|_| jittered(cap)).collect();
    assert!(waits.iter().all(|w| *w >= Duration::from_millis(500) && *w < cap + Duration::from_millis(500)));
    assert!(waits.iter().any(|w| *w < cap / 2) && waits.iter().any(|w| *w > cap / 2));
}
