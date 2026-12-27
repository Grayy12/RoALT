use super::alerts::told;
use super::delivery::{GAP, MAX_DESCRIPTION, MAX_QUEUED, MAX_RETRIES, message, retry_after};
use super::events::Choppy;
use super::webhook_config::{HOSTS, masked, parse_webhook};
use super::*;
use crate::instances::Transition;
use crate::instances::tuner::RampEnd;
use crate::model::Instance;
use crate::model::{AccountSummary, CrashKind, DiscordEvents, InstanceState, PingLevel};
use serde_json::json;

const HUNG: &str = "Not responding";
const UNEXPECTED: &str = "Closed unexpectedly";

const TOKEN: &str = "aB3_x-Yz09aB3_x-Yz09aB3_x-Yz09aB3_x-Yz09aB3_x-Yz09aB3_x-Yz09abcd";

#[test]
fn accepts_only_discord_webhooks() {
    for host in HOSTS {
        let raw = format!("  https://{host}/api/webhooks/123456789012345678/{TOKEN}  ");
        let h = parse_webhook(&raw).unwrap();
        assert_eq!(h.url.expose(), raw.trim(), "{host}");
        assert_eq!((h.id.as_str(), masked(&h.id).as_str()), ("123456789012345678", "…5678"));
    }
    assert!(parse_webhook(&format!("https://Discord.com/api/webhooks/1/{TOKEN}")).is_ok());
    for bad in [
        "",
        "discord.com/api/webhooks/1/abc",
        "http://discord.com/api/webhooks/1/abc",
        "https://discord.com.evil.example/api/webhooks/1/abc",
        "https://evil.example/discord.com/api/webhooks/1/abc",
        "https://media.discord.com/api/webhooks/1/abc",
        "https://discord.gg/api/webhooks/1/abc",
        "https://user@discord.com/api/webhooks/1/abc",
        "https://discord.com:8443/api/webhooks/1/abc",
        "https://discord.com/api/webhooks/1",
        "https://discord.com/api/webhooks/1/abc/extra",
        "https://discord.com/api/v10/webhooks/1/abc",
        "https://discord.com/api/webhooks/1/abc?wait=true",
        "https://discord.com/api/webhooks/1/abc#x",
        "https://discord.com/api/webhooks/12a/abc",
        "https://discord.com/api/webhooks/1/ab%20c",
        "https://discord.com/api/webhooks/1/ab.c",
        "https://discord.com/API/webhooks/1/abc",
    ] {
        assert!(parse_webhook(bad).is_err(), "{bad}");
    }
    assert_eq!(masked("12"), "…12");
}

fn inst(state: InstanceState, note: Option<&str>) -> Instance {
    Instance { id: "i".into(), pid: 1, state, note: note.map(Into::into), ..Instance::sample() }
}

#[test]
fn tells_disconnects_hangs_and_crashes_once() {
    use InstanceState::*;
    let t = |b: Instance, a: Instance| change_of(&Transition { before: b, after: a, first_game: false, reason: None });
    assert_eq!(t(inst(InGame, None), inst(Disconnected, None)), Some(CrashKind::Disconnect));
    assert_eq!(t(inst(Disconnected, None), inst(Disconnected, Some(HUNG))), Some(CrashKind::Hang));
    assert_eq!(t(inst(InGame, None), inst(InGame, Some(HUNG))), Some(CrashKind::Hang));
    assert_eq!(t(inst(InGame, Some(HUNG)), inst(InGame, Some(HUNG))), None, "still hung");
    assert_eq!(t(inst(InGame, None), inst(Exited, Some(UNEXPECTED))), Some(CrashKind::Crash));
    assert_eq!(t(inst(Starting, None), inst(Exited, Some(UNEXPECTED))), Some(CrashKind::Crash));
    assert_eq!(t(inst(Disconnected, None), inst(Exited, Some(UNEXPECTED))), None);
    assert_eq!(t(inst(InGame, None), inst(Exited, Some("Closed"))), None);
    assert_eq!(t(inst(InGame, Some(HUNG)), inst(Exited, Some("Closed"))), None);
    assert_eq!(t(inst(Joining, None), inst(Exited, Some("Replaced by another Roblox client"))), None);
    assert_eq!(t(inst(Starting, None), inst(Joining, None)), None);
    assert_eq!(t(inst(Joining, None), inst(InGame, None)), None);
    assert_eq!(t(inst(Disconnected, None), inst(InGame, None)), None, "reconnected");

    let l = |b: Instance, a: Instance| launched(&Transition { before: b, after: a, first_game: true, reason: None });
    assert!(l(inst(Joining, None), inst(InGame, None)));
    assert!(l(inst(Starting, None), inst(InGame, None)));
    assert!(!l(inst(InGame, None), inst(InGame, Some(HUNG))), "already in game");
    assert!(!l(inst(Disconnected, None), inst(InGame, None)), "reconnected");
    let mut rejoined = inst(InGame, None);
    rejoined.rejoins = 1;
    assert!(!l(inst(Joining, None), rejoined), "a rejoin or restart");
    assert!(!l(inst(Joining, None), inst(Exited, Some(UNEXPECTED))));
}

#[test]
fn builds_one_embed_per_message() {
    let crash = Event::Crash { name: "Nova (@nova\\_builds)".into(), place_id: Some(1818), game: None };
    let one = message(std::slice::from_ref(&crash), "", PingLevel::Urgent);
    assert_eq!(one["username"], "RoALT");
    assert_eq!(one["allowed_mentions"]["parse"], json!([]));
    let embeds = one["embeds"].as_array().unwrap();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0]["description"], "💥 **Nova (@nova\\_builds)**: the client crashed (place 1818).");
    assert_eq!(embeds[0]["color"], 0xE5484D);

    let rejoin = Event::Restart { name: "A".into(), cause: CrashKind::Disconnect };
    assert_eq!(message(std::slice::from_ref(&rejoin), "", PingLevel::Urgent)["embeds"][0]["color"], 0xB4F000);
    let batch = Event::BatchDone { total: 3, in_game: 1, done: 1, failed: 1 };
    assert_eq!(batch.line(), "🚀 Batch finished: 1 of 3 in game, 1 done, 1 failed.");
    let status = Event::Status { in_game: 2, disconnected: 0, given_up: 0, ram_mb: 1536.4, cpu_pct: Some(12.6) };
    assert_eq!(status.line(), "📊 2 clients running · 1536 MB RAM · 13% CPU.");
    let split = Event::Status { in_game: 8, disconnected: 2, given_up: 1, ram_mb: 4000.0, cpu_pct: None };
    assert_eq!(split.line(), "📊 8 in game, 2 disconnected, 1 gave up · 4000 MB RAM.");
    let zero = Event::Status { in_game: 0, disconnected: 0, given_up: 0, ram_mb: 0.0, cpu_pct: None };
    assert_eq!(zero.line(), "📊 0 clients running.");
    let launch = Event::Launch { name: "A".into(), place_id: Some(1818), game: None };
    assert_eq!(launch.line(), "🎮 **A**: in game (place 1818).");
    let no_cpu = Event::Status { in_game: 1, disconnected: 0, given_up: 0, ram_mb: 512.0, cpu_pct: None };
    assert_eq!(no_cpu.line(), "📊 1 client running · 512 MB RAM.");
    let gave_up = Event::GaveUp { name: "A".into(), reason: "its old client didn't close.".into() };
    assert_eq!(gave_up.line(), "⛔ **A**: its old client didn't close.");
    assert_eq!(gave_up.severity(), 2);

    let many: Vec<Event> = (0..20).map(|n| Event::Disconnect { name: format!("A{n}"), reason: None }).collect();
    let text = message(&many, "", PingLevel::Urgent)["embeds"][0]["description"].as_str().unwrap().to_owned();
    assert_eq!(text.lines().count(), 16);
    assert!(text.ends_with("…and 5 more.") && text.starts_with("🔌 **A0**"));
    assert_eq!(message(&many, "", PingLevel::Urgent)["embeds"][0]["color"], 0xFFA05C);

    let mut with_report = many.clone();
    with_report.push(Event::Report { lines: vec!["night".into(), "x".repeat(5000)], needs_you: false });
    let text = message(&with_report, "", PingLevel::Urgent)["embeds"][0]["description"].as_str().unwrap().to_owned();
    assert!(text.starts_with("night\n"), "the report is never cut off by the line cap");
    assert_eq!(text.chars().count(), MAX_DESCRIPTION);
}

#[test]
fn alerts_name_the_game_and_the_reason() {
    let crash = Event::Crash { name: "A".into(), place_id: Some(1818), game: Some("Sky Islands".into()) };
    assert_eq!(crash.line(), "💥 **A**: the client crashed in Sky Islands.");
    let launch = Event::Launch { name: "A".into(), place_id: Some(1818), game: Some("Sky Islands".into()) };
    assert_eq!(launch.line(), "🎮 **A**: in Sky Islands.");
    let idle =
        Event::Disconnect { name: "A".into(), reason: Some(reason_words("Sending disconnect with reason: 278")) };
    assert_eq!(idle.line(), "🔌 **A**: disconnected by Roblox (idle for 20 minutes).");
    assert_eq!(reason_words("Disconnection Notification. Reason: 267"), "kicked by the game");
    assert_eq!(reason_words("Lost connection with reason : 999"), "error 999");
    assert_eq!(reason_words(crate::instances::reasons::STUCK), "stuck out of a server");
    assert_eq!(reason_words("Connection closed by *server*"), "Connection closed by \\*server\\*", "markdown kept out");
    assert_eq!(reason_words(&"x".repeat(200)).len(), 80);

    let sign_in = Event::SignIn { name: "A".into(), note: "Roblox wants a human check".into() };
    assert_eq!(sign_in.line(), "🔐 **A**: Roblox wants a human check.");
    assert_eq!(sign_in.severity(), 1, "a sign-in problem pings");
    assert_eq!(Event::Throttled { name: "A".into() }.line(), "🐢 **A**: slowed down, it uses too much memory.");
    assert_eq!(Event::Update { version: "1.2.0".into() }.line(), "⬆️ RoALT 1.2.0 is out.");

    let v = DiscordEvents::default();
    assert!(sign_in.wanted(&v) && Event::Update { version: "1.2.0".into() }.wanted(&v));
    assert!(!Event::Throttled { name: "A".into() }.wanted(&v));
}

#[test]
fn something_lasting_is_told_once_until_it_stops() {
    let (mut s, t0, hold) = (Sustained::default(), Instant::now(), Duration::from_secs(60));
    let at = |secs| t0 + Duration::from_secs(secs);
    assert!(!s.step(true, at(0), hold) && !s.step(true, at(59), hold), "not for long enough yet");
    assert!(s.step(true, at(60), hold), "lasted");
    assert!(!s.step(true, at(70), hold) && !s.step(true, at(600), hold), "told once");
    assert!(!s.step(false, at(610), hold));
    assert!(!s.step(true, at(620), hold) && !s.step(true, at(679), hold), "counts from when it began again");
    assert!(s.step(true, at(680), hold), "and is told again");
    let mut s = Sustained::default();
    assert!(!s.step(true, at(0), hold) && !s.step(false, at(30), hold) && !s.step(true, at(61), hold));
    assert_eq!(
        Event::PcMemory { pct: 93, clients: 12 }.line(),
        "🧠 This PC's memory is 93% full (clients running: 12)."
    );
    assert_eq!(
        Event::Restart { name: "A".into(), cause: CrashKind::Timed }.line(),
        "⏱️ **A**: restarted on its timer."
    );
    let v = DiscordEvents::default();
    assert!(!Event::PcGpu { pct: 99, clients: 1 }.wanted(&v), "opt-in");
}

#[test]
fn a_choppy_main_is_told_after_a_minute_and_at_most_every_half_hour() {
    let (mut g, t0) = (ChoppyGate::default(), Instant::now());
    let at = |secs| t0 + Duration::from_secs(secs);
    assert_eq!(g.step(true, false, at(0)), None);
    assert_eq!(g.step(true, false, at(59)), None, "not for a minute yet");
    assert_eq!(g.step(true, false, at(60)), Some(Choppy::Alts));
    assert_eq!(g.step(true, false, at(200)), None, "told once while it lasts");
    assert_eq!(g.step(false, true, at(300)), None, "half an hour between alerts");
    assert_eq!(g.step(false, false, at(400)), None);
    assert_eq!(g.step(true, false, at(500)), None);
    assert_eq!(g.step(true, false, at(560)), None, "lasted again, but too soon");
    assert_eq!(g.step(false, true, at(60 + 1800)), Some(Choppy::NotAlts), "NotAlts is told at once");
    assert_eq!(g.step(false, true, at(60 + 3599)), None);
    let mut g = ChoppyGate::default();
    assert_eq!(g.step(true, false, at(0)), None);
    assert_eq!(g.step(false, false, at(30)), None);
    assert_eq!(g.step(true, false, at(31)), None);
    assert_eq!(g.step(true, false, at(90)), None, "counts from when it began again");
    assert_eq!(g.step(true, false, at(91)), Some(Choppy::Alts));
}

#[test]
fn tuner_alerts_are_opt_in_and_say_what_happened() {
    let mut v = DiscordEvents::default();
    let choppy = Event::MainChoppy { name: "Nova".into(), low: 31, usual: 60, cause: Choppy::Alts };
    let done = Event::TunerDone { n: 4, end: RampEnd::Ram };
    assert!(!choppy.wanted(&v) && !done.wanted(&v), "off by default");
    v.tuner = true;
    assert!(choppy.wanted(&v) && done.wanted(&v));
    assert_eq!((choppy.severity(), done.severity()), (1, 0));
    assert_eq!(
        choppy.line(),
        "📉 **Nova** (MAIN) runs choppy: 1% low 31 FPS, usually 60. The alts are already held back as far as they go."
    );
    let not_alts = Event::MainChoppy { name: "Nova".into(), low: 31, usual: 60, cause: Choppy::NotAlts };
    assert_eq!(
        not_alts.line(),
        "📉 **Nova** (MAIN) runs choppy: 1% low 31 FPS, usually 60. Holding the alts back didn't help, so the game or this PC is the cause."
    );
    assert_eq!(
        done.line(),
        "🧪 Find my limit is done. Alts that ran with MAIN smooth: 4. One more would fill this PC's memory."
    );
    assert_eq!(
        Event::TunerDone { n: 6, end: RampEnd::AllFit }.line(),
        "🧪 Find my limit is done. Alts that ran with MAIN smooth: 6. Every account it was given fit."
    );
    assert_eq!(
        Event::TunerDone { n: 2, end: RampEnd::NoJoin }.line(),
        "🧪 Find my limit stopped early. Alts that ran with MAIN smooth: 2."
    );
}

#[test]
fn parses_pings() {
    for (raw, want) in
        [("", ""), ("  ", ""), (" 123 ", "<@123>"), ("<@123>", "<@123>"), ("<@!123>", "<@123>"), ("<@&9>", "<@&9>")]
    {
        assert_eq!(parse_ping(raw).unwrap(), want, "{raw}");
    }
    for bad in ["abc", "<@&>", "<@>", "@everyone", "<@12a>", "<#123>", "<@123", "12 3", &"1".repeat(26)] {
        assert!(parse_ping(bad).is_err(), "{bad}");
    }
}

#[test]
fn pings_only_when_something_went_wrong() {
    let crash = [Event::Crash { name: "A".into(), place_id: None, game: None }];
    let m = message(&crash, "<@123>", PingLevel::Urgent);
    assert_eq!(m["content"], "<@123>");
    assert_eq!(m["allowed_mentions"], json!({ "parse": [], "users": ["123"] }));
    let m = message(&crash, "<@&9>", PingLevel::Urgent);
    assert_eq!(m["allowed_mentions"], json!({ "parse": [], "roles": ["9"] }));
    let news = [
        Event::Launch { name: "A".into(), place_id: None, game: None },
        Event::Restart { name: "A".into(), cause: CrashKind::Crash },
    ];
    assert_eq!(message(&news, "<@123>", PingLevel::Warnings).get("content"), None);
    assert_eq!(
        message(&crash, "", PingLevel::Urgent),
        json!({ "username": "RoALT", "allowed_mentions": { "parse": [] }, "embeds": message(&crash, "<@1>", PingLevel::Urgent)["embeds"] })
    );
    let mixed = [news[0].clone(), Event::Disconnect { name: "B".into(), reason: None }];
    assert_eq!(message(&mixed, "<@123>", PingLevel::Urgent).get("content"), None);
    assert_eq!(message(&mixed, "<@123>", PingLevel::Warnings)["content"], "<@123>");
}

#[test]
fn names_escape_markdown_and_mentions() {
    let a = AccountSummary {
        id: 1,
        user_id: 2,
        username: "nova_builds".into(),
        display_name: "*Nova* @everyone".into(),
        alias: "secret alias".into(),
        notes: String::new(),
        favourite: false,
        sort_order: 0,
        group_ids: vec![],
        status: crate::model::AccountStatus::Valid,
        status_checked_at: None,
        created_at: 0,
        allow_disconnect: false,
        launch_args: None,
        discord_muted: false,
        full_quality: false,
        main: false,
        custom_flags: Default::default(),
        client_limits: None,
        profile: None,
        fps_cap: None,
        refreshed_at: None,
        standing: Default::default(),
        standing_until: None,
        rejoin_same_server: false,
    };
    assert_eq!(name_of(Some(&a), 1), "\\*Nova\\* \\@everyone (\\@nova\\_builds)");
    assert_eq!(name_of(None, 7), "Account 7");
}

#[test]
fn toggles_pick_events() {
    let mut v = DiscordEvents::default();
    let mem = Event::Restart { name: "A".into(), cause: CrashKind::Mem };
    let crash_restart = Event::Restart { name: "A".into(), cause: CrashKind::Crash };
    let status = Event::Status { in_game: 1, disconnected: 0, given_up: 0, ram_mb: 1.0, cpu_pct: Some(1.0) };
    let launch = Event::Launch { name: "A".into(), place_id: None, game: None };
    assert!(mem.wanted(&v) && crash_restart.wanted(&v) && !status.wanted(&v) && !launch.wanted(&v));
    v.launch = true;
    assert!(launch.wanted(&v));
    v.mem_restart = false;
    assert!(!mem.wanted(&v) && crash_restart.wanted(&v));
    v.status_every_min = 30;
    assert!(status.wanted(&v));
    let woke = Event::Woke { slept_min: 310, clients: 9, relaunching: 3 };
    assert!(woke.wanted(&v));
    v.disconnect = false;
    assert!(!woke.wanted(&v), "follows the disconnect toggle");
    assert_eq!(woke.line(), "💤 The PC slept for 310 min. 3 of 9 clients are being relaunched.");
    let (down, back) = (Event::Outage { clients: 4 }, Event::Recovered { minutes: 12 });
    assert!(!down.wanted(&v) && !back.wanted(&v), "follow the disconnect toggle");
    v.disconnect = true;
    assert!(down.wanted(&v) && back.wanted(&v));
    assert_eq!((down.severity(), back.severity()), (2, 0));
    assert_eq!(
        down.line(),
        "🌐 Roblox or the connection seems to be down (clients dropped at once: 4). RoALT waits and brings them back."
    );
    assert_eq!(back.line(), "✅ Back after 12 min: clients are coming back.");
    assert_eq!(told(Some(CrashKind::Disconnect), true), None, "held back during an outage");
    assert_eq!(told(Some(CrashKind::Disconnect), false), Some(CrashKind::Disconnect));
    assert_eq!(told(Some(CrashKind::Crash), true), Some(CrashKind::Crash));
    let fleet = |started| Event::FleetUpdated { version: Some("version-aaaaaaaaaaaaaaaa".into()), started, total: 3 };
    assert!(fleet(3).wanted(&v));
    assert_eq!((fleet(3).severity(), fleet(2).severity()), (0, 1));
    assert_eq!(fleet(2).line(), "⬆️ Roblox updated to version-aaaaaaaaaaaaaaaa. Clients started again: 2 of 3.");
    let failed = Event::FleetUpdated { version: None, started: 3, total: 3 };
    assert_eq!(failed.severity(), 1);
    assert_eq!(failed.line(), "⚠️ Roblox couldn't be updated. Clients started again: 3 of 3.");
    v.restart = false;
    assert!(!fleet(3).wanted(&v), "follows the restart toggle");
    let broken = Event::MultiBroken { version: "version-aaaaaaaaaaaaaaaa".into() };
    assert!(broken.wanted(&v));
    assert_eq!(broken.severity(), 2);
    assert_eq!(
        broken.line(),
        "⚠️ Roblox version-aaaaaaaaaaaaaaaa closed a client when another one started: multi-instance may not work on this build."
    );
    v.crash = false;
    assert!(!broken.wanted(&v), "follows the crash toggle");
    let vault = Event::VaultFailures { count: 5 };
    assert!(!vault.wanted(&v), "off by default");
    v.vault = true;
    assert!(vault.wanted(&v));
    assert_eq!(vault.severity(), 2);
    assert_eq!(vault.line(), "🔐 Wrong master password or recovery code tries before this unlock: 5.");
}

#[test]
fn the_night_report_is_one_embed_orange_when_someone_needs_you() {
    let mut v = DiscordEvents::default();
    let calm = Event::Report { lines: vec!["a".into(), "b".into()], needs_you: false };
    assert!(!calm.wanted(&v), "off by default");
    v.report_at = "07:00".into();
    assert!(calm.wanted(&v));
    assert_eq!(
        calm.line(),
        "a
b"
    );
    assert_eq!(message(std::slice::from_ref(&calm), "", PingLevel::Urgent)["embeds"][0]["color"], 0xB4F000);
    let stuck = Event::Report { lines: vec!["a".into()], needs_you: true };
    assert_eq!(message(&[stuck], "", PingLevel::Urgent)["embeds"][0]["color"], 0xFFA05C);
}

#[test]
fn coalesces_and_waits_between_messages() {
    let t0 = Instant::now();
    let ev = |n: usize| Event::Disconnect { name: format!("A{n}"), reason: None };
    let mut o = Outbox::default();
    assert!(o.take(t0).is_empty() && o.due_in(t0).is_none());
    o.push(ev(0));
    o.push(ev(1));
    assert_eq!(o.take(t0), [ev(0), ev(1)], "everything queued goes in one message");
    o.sent(t0);
    o.push(ev(2));
    assert!(o.take(t0 + Duration::from_millis(1_999)).is_empty(), "at most one message per 2 s");
    o.push(ev(3));
    assert_eq!(o.take(t0 + GAP), [ev(2), ev(3)]);

    o.push(ev(4));
    o.retry(vec![ev(2), ev(3)], t0, Duration::from_secs(7));
    assert!(o.take(t0 + Duration::from_secs(6)).is_empty());
    assert_eq!(o.due_in(t0 + Duration::from_secs(6)), Some(Duration::from_secs(1)));
    assert_eq!(o.due_in(t0 + Duration::from_secs(9)), Some(Duration::ZERO));
    o.sent(t0 + Duration::from_secs(1));
    assert!(o.take(t0 + Duration::from_secs(6)).is_empty(), "a test message doesn't cut Discord's wait short");
    assert_eq!(o.take(t0 + Duration::from_secs(7)), [ev(2), ev(3), ev(4)]);
    o.retry(vec![ev(5)], t0, Duration::ZERO);
    assert!(o.take(t0 + Duration::from_millis(1_999)).is_empty());

    let mut o = Outbox::default();
    (0..60).for_each(|n| o.push(ev(n)));
    let out = o.take(t0);
    assert_eq!((out.len(), out.first(), out.last()), (MAX_QUEUED, Some(&ev(10)), Some(&ev(59))));
    let mut o = Outbox::default();
    let waits: Vec<Option<u64>> =
        (0..=MAX_RETRIES).map(|_| o.network_retry(vec![ev(1)], t0).map(|d| d.as_secs())).collect();
    assert_eq!(waits, [Some(30), Some(60), Some(120), Some(240), Some(300), Some(300), None]);
}

#[test]
fn honours_retry_after() {
    assert_eq!(
        retry_after(r#"{"message":"You are being rate limited.","retry_after":3.5,"global":false}"#, None),
        Duration::from_millis(3_500)
    );
    assert_eq!(retry_after("", Some("9")), Duration::from_secs(9));
    assert_eq!(retry_after(r#"{"retry_after":0.2}"#, Some("9")), GAP, "never under 2 s");
    assert_eq!(retry_after("not json", None), Duration::from_secs(5));
    assert_eq!(retry_after(r#"{"retry_after":99999}"#, None), Duration::from_secs(600));
    assert_eq!(retry_after(r#"{"retry_after":-1}"#, Some("x")), Duration::from_secs(5));
}
