use super::clients::{HANG_FREE_POLLS, LOAD_FREE_MS};
use super::closing::{next_actions, schedule};
use super::following::{WRITER_AFTER_MS, adopt, created_secs, pick_client};
use super::history::{MAX_ENDED, PLAY_GAP_MAX_MS, prune};
use super::layout::{reserve, scaled_down};
use super::persistence::{readoptable, with_unreadable};
use super::relaunch::rescue_target;
use super::run_loop::window_title;
use super::state::{GONE_WAIT_MS, HOME_GONE_MS, WRITER_PROOF_MS, crash_kind, settle, state_of};
use super::*;
use crate::instances::reasons::Policy;
use crate::model::InstanceState::*;
use crate::model::{AccountSummary, PresenceKind, WindowTitles};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;
#[cfg(not(target_os = "linux"))]
use std::time::UNIX_EPOCH;

impl Tracker {
    fn still_wants_rejoin(&self, id: &str) -> bool {
        self.entries().iter().any(|e| e.inst.id == id && !e.closing && e.cause().is_some())
    }
}

const WRONG_ACCOUNT: &str = "Signed in as another account";

#[test]
fn work_areas_shrink_by_their_own_screens_scale() {
    assert_eq!(scaled_down((0, 50, 2880, 1750), 2.0), (0, 25, 1440, 875));
    assert_eq!(scaled_down((-1920, 0, 1920, 1080), 1.0), (-1920, 0, 1920, 1080));
}

#[test]
fn the_layout_preview_changes_nothing() {
    let t = Tracker::new();
    t.set_slots(vec![4], false);
    let (seen, _) = t.preview_slots(&[1, 2]);
    assert_eq!(seen, [1, 2], "nothing runs: slot 0 is free again and the batch follows the list");
    assert_eq!(*t.slots(), [4], "the real slots are untouched");
    t.reserve_slots(&[1, 2], true);
    assert_eq!(*t.slots(), seen, "a real batch gets what the preview showed");
}

#[test]
fn the_layout_preview_marks_only_started_clients_running() {
    let t = Tracker::new();
    t.reserve_slots(&[1, 2], true);
    let (seen, running) = t.preview_slots(&[3]);
    assert_eq!(seen, [1, 2, 3], "the batch still starting keeps its slots");
    assert!(running.is_empty(), "none of its accounts has a client yet");
}

#[test]
fn a_batch_keeps_its_slots_until_it_ends() {
    let t = Tracker::new();
    t.reserve_slots(&[1, 2, 3], true);
    assert_eq!(t.slot_of(9), (3, 4), "a launch during the batch goes after it, not into a pending slot");
    t.end_batch_slots();
    assert!(t.slots().is_empty(), "none of them started: their slots go");
    t.set_slots(vec![7, 8], true);
    assert_eq!((t.slot_of(8), t.fit_n.load(Ordering::Relaxed)), ((1, 2), 2), "Tile's order is the layout's");
}

#[test]
fn layout_slots_follow_the_list() {
    let none = |_| false;
    let mut s = Vec::new();
    reserve(&mut s, &[5, 3, 9], &none);
    assert_eq!(s, [5, 3, 9], "list order, not load order");
    let live = |a| a == 5 || a == 9;
    reserve(&mut s, &[9, 7], &live);
    assert_eq!(s, [5, 7, 9]);
    let only5 = |a| a == 5;
    reserve(&mut s, &[], &only5);
    assert_eq!(s, [5]);
    reserve(&mut s, &[], &none);
    assert!(s.is_empty(), "nothing running: no slots");
}

#[test]
fn kept_spots_stay_with_their_account() {
    let t = Tracker::new();
    t.keep_spots(true, Some(vec![5, 3, 9]));
    t.reserve_slots(&[9, 7], false);
    assert_eq!(*t.slots(), [5, 3, 9, 7], "nothing runs, yet every spot stays; a new account goes last");
    assert_eq!(t.slot_of(3), (1, 4));
    t.set_slots(vec![7, 5], true);
    assert_eq!(*t.slots(), [7, 5, 3, 9], "Tile's order first, the remembered rest after");
    t.keep_spots(false, None);
    t.reserve_slots(&[], false);
    assert!(t.slots().is_empty(), "forgotten once off");
}
const CHALLENGED: &str = "Roblox wants a human check";
const UNEXPECTED: &str = "Closed unexpectedly";
const HUNG: &str = "Not responding";
const BTID: i64 = 5_550_001;
const USER: i64 = 261;

struct Fake(Mutex<Vec<ProcInfo>>, Mutex<Vec<u32>>, Mutex<Vec<u32>>);

impl Fake {
    fn new(procs: &[(u32, u64)]) -> Fake {
        let f = Fake(Mutex::new(Vec::new()), Mutex::new(Vec::new()), Mutex::new(Vec::new()));
        f.set(procs);
        f
    }

    fn set(&self, procs: &[(u32, u64)]) {
        *self.0.lock().unwrap() = procs.iter().map(|&(pid, start_time)| ProcInfo { pid, start_time }).collect();
    }

    fn set_hung(&self, pids: &[u32]) {
        *self.1.lock().unwrap() = pids.to_vec();
    }

    fn set_unreadable(&self, pids: &[u32]) {
        *self.2.lock().unwrap() = pids.to_vec();
    }
}

impl Procs for Fake {
    fn start_time(&self, pid: u32) -> Option<u64> {
        self.0.lock().unwrap().iter().find(|p| p.pid == pid).map(|p| p.start_time)
    }

    fn roblox(&self) -> Vec<ProcInfo> {
        self.0.lock().unwrap().clone()
    }

    fn unreadable_client(&self, pid: u32) -> bool {
        self.2.lock().unwrap().contains(&pid)
    }

    fn hung(&self, pid: u32) -> bool {
        self.1.lock().unwrap().contains(&pid)
    }
}

fn now_ms() -> i64 {
    crate::commands::now_ms()
}

fn info(pid: u32, started_at: i64, via_bootstrapper: bool) -> LaunchInfo {
    LaunchInfo {
        account_id: 1,
        pid,
        browser_tracker_id: BTID,
        place_id: Some(1818),
        started_at,
        via_bootstrapper,
        warning: None,
        fps_cap: None,
        fps_in_force: None,
        fps_source: Default::default(),
        pid_start: None,
        universe_id: None,
        gpu: None,
    }
}

fn target() -> LaunchTarget {
    LaunchTarget::Place { place_id: 1818, launch_data: None }
}

#[test]
fn a_tuner_pick_shows_as_its_source_and_never_lands_in_the_explicit_cap() {
    let t = Tracker::new();
    let picked =
        LaunchInfo { fps_in_force: Some(20), fps_source: crate::model::FpsSource::Tuner, ..info(950, 1, false) };
    let i = t.register(&picked, target());
    assert_eq!((i.fps_cap, i.fps_in_force, i.fps_source), (None, Some(20), crate::model::FpsSource::Tuner));
}

#[test]
fn newest_closable_takes_the_latest_start_left() {
    let t = Tracker::new();
    assert_eq!(t.newest_closable(&[], &[]), None);
    let [one, three, two] =
        [(901, 1), (903, 3), (902, 2)].map(|(pid, at)| t.register(&info(pid, at, false), target()).id);
    assert_eq!(t.newest_closable(&[], &[]).as_deref(), Some(three.as_str()));
    assert_eq!(t.newest_closable(std::slice::from_ref(&three), &[]).as_deref(), Some(two.as_str()));
    t.mark_closing(&two);
    t.entries().iter_mut().find(|e| e.inst.id == three).unwrap().inst.state = Exited;
    assert_eq!(t.newest_closable(&[], &[]).as_deref(), Some(one.as_str()), "not one closing or gone");
    assert_eq!(t.newest_closable(&[], &[1]), None, "not a kept account's");
}

#[test]
fn live_client_per_account() {
    let t = Tracker::new();
    let id = t.register(&info(900, now_ms(), false), target()).id;
    assert!(t.has_live_client(1) && !t.has_live_client(2));
    assert!(t.claim(1).is_none(), "a running account can't be claimed");
    let claim = t.claim(2).unwrap();
    assert!(t.claim(2).is_none(), "nor one being launched");
    drop(claim);
    assert!(t.claim(2).is_some());
    t.entries().iter_mut().find(|e| e.inst.id == id).unwrap().inst.state = Disconnected;
    assert!(!t.has_live_client(1) && t.claim(1).is_some());
}

#[test]
fn a_client_taken_over_is_timed_from_then() {
    let t = Tracker::new();
    let start = now_ms();
    t.register(&LaunchInfo { pid_start: Some(50), ..info(900, start, false) }, target());
    let mut entries = t.entries();
    let e = &mut entries[0];
    settle(e, start);
    let later = start + 100_000;
    adopt(e, ProcInfo { pid: 901, start_time: 60 }, &mut Vec::new());
    settle(e, later);
    assert!(e.runs_free(later + LOAD_FREE_MS - 1), "its whole load is free");
    assert!(!e.runs_free(later + LOAD_FREE_MS));
}

#[test]
fn a_first_load_is_never_memory_throttled() {
    let t = Tracker::new();
    let start = now_ms();
    let a = t.register(&LaunchInfo { pid_start: Some(50), ..info(900, start, false) }, target()).id;
    let set = |f: &dyn Fn(&mut Entry)| f(t.entries().iter_mut().find(|e| e.inst.id == a).unwrap());
    let settled = |now| set(&|e| _ = settle(e, now));
    let throttled = |now| t.throttle(4_096, now).0;
    set(&|e| e.mem_mb = 5_000);

    settled(start);
    assert!(throttled(start + LOAD_FREE_MS - 1).is_empty(), "loading: never throttled");
    assert_eq!(throttled(start + LOAD_FREE_MS), std::slice::from_ref(&a), "stuck loading: throttled again");

    set(&|e| e.facts.in_game = true);
    settled(start + 200_000);
    assert_eq!(throttled(start + 200_000), std::slice::from_ref(&a), "in a game: throttled");

    let tp = start + 3_600_000;
    set(&|e| e.facts.teleporting = true);
    settled(tp);
    assert_eq!(throttled(tp), std::slice::from_ref(&a), "a teleport keeps the throttle, so no new alert");
}

#[test]
fn playtime_counts_in_game_time_and_caps_gaps() {
    let mut p = Played::default();
    assert_eq!(p.step(None, 0, false), None, "not in a game: nothing");
    assert_eq!(p.step(Some(7), 1_000, false), None, "the first poll in a game only starts counting");
    assert_eq!(p.step(Some(7), 2_000, false), None);
    assert_eq!(p.step(Some(7), 3_000, true), Some((7, 2_000)), "a flush hands out what was counted");
    assert_eq!(p.step(Some(7), 3_603_000, false), None, "an hour asleep...");
    assert_eq!(p.step(Some(7), 3_604_000, true), Some((7, PLAY_GAP_MAX_MS + 1_000)), "...counts 5 s");
    assert_eq!(p.step(Some(7), 3_605_000, false), None);
    assert_eq!(p.step(Some(9), 3_606_000, false), Some((7, 1_000)), "a new place hands out the old one's");
    assert_eq!(p.step(Some(9), 3_607_000, false), None);
    assert_eq!(p.step(None, 3_608_000, false), Some((9, 1_000)), "leaving the game hands it out");
    assert_eq!(p.step(None, 3_609_000, true), None, "nothing left");
}

#[test]
fn loading_hung_and_full_quality_clients_run_free() {
    let t = Tracker::new();
    let start = now_ms();
    let a = t.register(&LaunchInfo { pid_start: Some(50), ..info(900, start, false) }, target()).id;
    let free = |now| t.free(&[], now);
    let set = |f: &dyn Fn(&mut Entry)| f(t.entries().iter_mut().find(|e| e.inst.id == a).unwrap());
    let settled = |now| set(&|e| _ = settle(e, now));
    assert!(free(start).is_empty(), "not seen by a poll yet");

    settled(start);
    assert_eq!(free(start + LOAD_FREE_MS - 1), std::slice::from_ref(&a));
    assert!(free(start + LOAD_FREE_MS).is_empty(), "stuck loading: limited again");
    assert!(t.first_loading(start) && t.first_loading(start + REBIND_MS - 1), "a first load shields the others");
    assert!(!t.first_loading(start + REBIND_MS));
    set(&|e| e.inst.held = true);
    assert!(!t.first_loading(start), "held: no shield");
    set(&|e| e.inst.held = false);

    set(&|e| e.facts.in_game = true);
    settled(start + 200_000);
    assert_eq!(t.get(&a).unwrap().state, InGame);
    assert!(free(start + 200_000).is_empty());
    assert!(!t.first_loading(start + 200_000), "in a game: no shield");

    let tp = start + 3_600_000;
    set(&|e| e.facts.teleporting = true);
    settled(tp);
    assert_eq!(t.get(&a).unwrap().state, Joining);
    assert!(!t.first_loading(tp), "a teleport isn't a first load");
    assert_eq!(free(tp + TELEPORT_MS - 1), std::slice::from_ref(&a));
    assert!(free(tp + TELEPORT_MS).is_empty());
    settled(tp + TELEPORT_MS);
    assert_eq!(t.get(&a).unwrap().state, InGame, "the teleport gave up");
    assert!(free(tp + TELEPORT_MS).is_empty());

    let later = tp + 100_000;
    set(&|e| e.hung_polls = HANG_FREE_POLLS - 1);
    assert!(free(later).is_empty());
    set(&|e| e.hung_polls = HANG_FREE_POLLS);
    assert_eq!(free(later), std::slice::from_ref(&a));
    set(&|e| e.hung_polls = 0);

    assert_eq!(t.free(&[1], later), std::slice::from_ref(&a), "Full quality");
    assert!(t.free(&[2], later).is_empty(), "another account");
}

#[test]
fn each_client_is_handed_out_once_when_it_reaches_a_game() {
    let t = Tracker::new();
    let a = t.register(&LaunchInfo { pid_start: Some(50), ..info(900, now_ms(), false) }, target()).id;
    let b = t.register(&LaunchInfo { pid_start: Some(60), ..info(901, now_ms(), true) }, target()).id;
    assert_eq!(t.first_arrived(&|_| true), Vec::<u32>::new(), "still loading: left alone");
    t.entries().iter_mut().for_each(|e| e.inst.state = InGame);
    assert_eq!(t.first_arrived(&|_| false), Vec::<u32>::new(), "no window yet");
    assert_eq!(t.first_arrived(&|_| true), [900], "a bootstrapper isn't the client");
    assert_eq!(t.first_arrived(&|_| true), Vec::<u32>::new(), "once");
    t.entries().iter_mut().find(|e| e.inst.id == b).unwrap().adopted = true;
    assert_eq!(t.first_arrived(&|_| true), [901]);
    assert!(t.set_micro(&a, Some((320, 240))) && t.get(&a).unwrap().micro);
    assert_eq!(t.get(&a).unwrap().micro_size, Some((320, 240)));
    assert!(!t.set_micro("nope", Some((320, 240))));
}

#[test]
fn a_client_the_user_plays_keeps_its_window() {
    let t = Tracker::new();
    t.register_played(&LaunchInfo { pid_start: Some(50), ..info(900, now_ms(), false) }, target());
    t.entries().iter_mut().for_each(|e| e.inst.state = InGame);
    assert_eq!(t.first_arrived(&|_| true), Vec::<u32>::new(), "no minimize, tiny, mute or layout");
    assert_eq!(t.clients().len(), 1, "followed all the same");
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("roalt-tracker-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn append(path: &Path, msgs: &[String]) {
    use std::io::Write;
    let mut f = std::fs::File::options().create(true).append(true).open(path).unwrap();
    for m in msgs {
        writeln!(f, "2026-10-19T09:08:03.437Z,0.437181,0a50,6,Info {m}").unwrap();
    }
}

fn btid_line(btid: i64) -> String {
    format!("[FLog::LogWin32BTId] LogWin32BTId, App, web launch, websiteBTId is {btid}")
}

fn join_lines(user: i64) -> Vec<String> {
    vec![
        "[FLog::Output] ! Joining game '0d6c3f4e-5b2a-4c1d-9e8f-7a6b5c4d3e2f' place 1818 at 10.9.2.90".into(),
        format!("[FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:1818, join_time:0.68, userid:{user},"),
    ]
}

fn replicator() -> String {
    "[FLog::Network] Replicator created: 000000007A26CF00".into()
}

fn user_of(_: i64) -> Option<i64> {
    Some(USER)
}

fn state(t: &Tracker, id: &str) -> (InstanceState, Option<String>, u32) {
    let i = t.get(id).unwrap();
    (i.state, i.note, i.pid)
}

fn note(s: &str) -> Option<String> {
    Some(s.into())
}

#[test]
fn states_from_facts() {
    let f = |set: fn(&mut LogFacts)| {
        let mut f = LogFacts::default();
        set(&mut f);
        f
    };
    let none = LogFacts::default();
    let in_game = f(|f| f.in_game = true);
    assert_eq!(state_of(&none, false, false, false, Some(USER)), (Starting, None));
    assert_eq!(state_of(&none, true, false, false, Some(USER)), (Joining, None));
    assert_eq!(state_of(&in_game, true, false, false, Some(USER)), (InGame, None));
    let dropped = f(|f| {
        f.in_game = true;
        f.disconnected = true;
    });
    assert_eq!(state_of(&dropped, true, false, false, Some(USER)), (Disconnected, None));

    let other = f(|f| f.user_id = Some(USER + 1));
    assert_eq!(state_of(&other, true, false, false, Some(USER)), (Joining, note("Signed in as another account")));
    assert_eq!(state_of(&other, true, false, false, None), (Joining, None));
    assert_eq!(state_of(&f(|f| f.user_id = Some(USER)), true, false, false, Some(USER)), (Joining, None));
    let challenged = f(|f| f.challenged = true);
    assert_eq!(state_of(&challenged, true, false, false, Some(USER)), (Joining, note("Roblox wants a human check")));
    let mut refused = LogFacts::default();
    refused.auth_failed = true;
    assert_eq!(
        state_of(&refused, true, false, false, Some(USER)),
        (Joining, note("Roblox refused the sign-in (error 403)"))
    );
    assert_eq!(
        state_of(&refused, true, true, false, Some(USER)),
        (Exited, note("Roblox refused the sign-in (error 403)"))
    );
    assert_eq!(state_of(&refused, true, true, true, Some(USER)), (Exited, note("Closed")));

    let teleport = f(|f| (f.in_game, f.teleporting, f.disconnected) = (true, true, true));
    assert_eq!(state_of(&teleport, true, false, false, Some(USER)), (Joining, None), "not a disconnect");
    let failed = f(|f| (f.in_game, f.disconnected) = (true, true));
    assert_eq!(state_of(&failed, true, false, false, Some(USER)), (Disconnected, None));

    let replaced = f(|f| f.replaced = true);
    assert_eq!(state_of(&replaced, true, true, false, Some(USER)), (Exited, note("Replaced by another Roblox client")));
    assert_eq!(state_of(&replaced, true, true, true, Some(USER)), (Exited, note("Closed")));
    assert_eq!(state_of(&in_game, true, true, false, Some(USER)), (Exited, note("Closed unexpectedly")));
    assert_eq!(state_of(&in_game, true, true, true, Some(USER)), (Exited, note("Closed")));
    assert_eq!(state_of(&other, true, true, false, Some(USER)), (Exited, note("Signed in as another account")));
    assert_eq!(state_of(&challenged, false, true, false, Some(USER)), (Exited, note("Roblox wants a human check")));
}

#[test]
fn lists_running_first_and_keeps_30_ended() {
    let t = Tracker::new();
    let ids: Vec<String> = (0..40).map(|n| t.register(&info(100 + n, 1_000 + n as i64, false), target()).id).collect();
    {
        let mut v = t.entries();
        for (n, e) in v.iter_mut().enumerate().take(35) {
            e.inst.state = Exited;
            e.inst.ended_at = Some(if n == 0 { 99_999 } else { 5_000 + n as i64 });
        }
        prune(&mut v);
    }
    let list = t.list();
    assert_eq!(list.len(), 35);
    let running: Vec<&str> = list[..5].iter().map(|i| i.id.as_str()).collect();
    assert_eq!(running, ids[35..].iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(list[5].id, ids[0]);
    assert_eq!(list[6].id, ids[34]);
    assert_eq!(list.last().unwrap().id, ids[6]);

    t.mark_closing(&ids[0]);
    assert!(!t.entries().iter().any(|e| e.closing));
    t.clear_ended();
    assert_eq!(t.list().len(), 5);
}

#[test]
fn follows_a_client_from_start_to_exit() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);

    assert!(poll(start + 1_000).is_empty());
    assert_eq!(state(&t, &id), (Starting, None, 100));

    let log = dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_last.log");
    append(&dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_CrashHandler_last.log"), &[btid_line(BTID)]);
    append(&log, &[btid_line(BTID)]);
    assert!(!poll(start + 2_000).is_empty());
    assert_eq!(state(&t, &id), (Joining, None, 100));
    assert!(poll(start + 3_000).is_empty());

    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    assert!(!poll(start + 4_000).is_empty());
    let i = t.get(&id).unwrap();
    assert_eq!(
        (i.state, i.job_id.as_deref(), i.place_id),
        (InGame, Some("0d6c3f4e-5b2a-4c1d-9e8f-7a6b5c4d3e2f"), Some(1818))
    );
    assert_eq!(t.afk_clients().iter().map(|c| (c.pid, c.since)).collect::<Vec<_>>(), [(100, start + 4_000)]);
    t.mark_afk(&id, start + 4_500);
    assert_eq!(t.afk_clients()[0].since, start + 4_500);
    let account = t.get(&id).unwrap().account_id;
    t.set_account_anti_afk(account + 1, false);
    assert_eq!(t.afk_clients().len(), 1, "another account's choice");
    t.set_account_anti_afk(account, false);
    assert!(t.afk_clients().is_empty());
    t.set_account_anti_afk(account, true);
    assert!(t.set_anti_afk(&id, false) && t.afk_clients().is_empty());

    append(&log, &["[FLog::Network] Disconnection Notification. Reason: 267".into()]);
    let moved = poll(start + 5_000);
    assert_eq!(moved.iter().map(|m| (m.before.state, m.after.state)).collect::<Vec<_>>(), [(InGame, Disconnected)]);
    assert_eq!(state(&t, &id).0, Disconnected);
    assert_eq!(t.get(&id).map(|i| (i.anti_afk, i.afk_at)), Some((false, Some(start + 4_500))));

    procs.set(&[]);
    assert!(!poll(start + 6_000).is_empty());
    assert_eq!(state(&t, &id), (Exited, note("Closed unexpectedly"), 100));
    assert_eq!(t.get(&id).unwrap().ended_at, Some(start + 6_000));
    assert!(poll(start + 7_000).is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_quiet_client_roblox_says_is_out_of_a_server_is_stuck() {
    const MIN: i64 = 60_000;
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    let log = dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_last.log");
    append(&log, &[btid_line(BTID)]);
    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    poll(start + 1_000);
    assert_eq!(state(&t, &id).0, InGame);
    let picked = |now: i64| t.stuck_candidates(now).into_iter().map(|c| c.0).collect::<Vec<_>>();
    assert!(picked(start + 5 * MIN).is_empty(), "under 5 min in a game");
    let at = start + 6 * MIN;
    assert_eq!(picked(at), std::slice::from_ref(&id));
    type Skip = (&'static str, fn(&mut Entry));
    let skips: [Skip; 4] = [
        ("teleporting", |e| e.facts.teleporting = true),
        ("held", |e| e.inst.held = true),
        ("closing", |e| e.closing = true),
        ("log grew under 3 min ago", |e| e.log_grew_at += 4 * MIN),
    ];
    for (why, skip) in skips {
        let kept = t.entries()[0].clone();
        skip(&mut t.entries()[0]);
        assert!(picked(at).is_empty(), "{why}");
        t.entries()[0] = kept;
    }
    let strikes = || t.entries()[0].stuck_strikes;

    t.stuck_seen(&id, PresenceKind::Online, at);
    assert_eq!(strikes(), 1);
    assert!(picked(at + MIN).is_empty(), "checked under 2 min ago");
    append(&log, &["[FLog::Output] still playing".into()]);
    poll(at + MIN);
    assert_eq!((strikes(), state(&t, &id).0), (0, InGame), "a log line resets the strikes");

    let at = at + 5 * MIN;
    t.stuck_seen(&id, PresenceKind::Unknown, at);
    assert_eq!(strikes(), 0, "an unknown presence doesn't count");
    t.stuck_seen(&id, PresenceKind::Online, at);
    t.stuck_seen(&id, PresenceKind::InGame, at);
    assert_eq!(strikes(), 0, "in a game resets");
    t.stuck_seen(&id, PresenceKind::Online, at);
    poll(at + 1_000);
    assert_eq!(state(&t, &id).0, InGame, "one strike isn't enough");
    t.stuck_seen(&id, PresenceKind::Offline, at + 2 * MIN);
    let moved = poll(at + 2 * MIN + 1_000);
    assert_eq!(moved.iter().map(|m| (m.before.state, m.after.state)).collect::<Vec<_>>(), [(InGame, Disconnected)]);
    assert_eq!(moved[0].reason.as_deref(), Some(super::super::reasons::STUCK));
    assert!(t.get(&id).unwrap().advice.is_some());
    assert_eq!(t.take_rejoins().iter().map(|r| r.cause).collect::<Vec<_>>(), [CrashKind::Disconnect]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn notes_the_wrong_account_and_a_requested_close() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    let log = dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_last.log");
    append(&log, &[btid_line(BTID)]);
    append(&log, &join_lines(USER + 1));
    t.poll(Some(&dir), &procs, &user_of, start + 1_000);
    assert_eq!(state(&t, &id), (Joining, note("Signed in as another account"), 100));

    t.mark_closing(&id);
    procs.set(&[]);
    t.poll(Some(&dir), &procs, &user_of, start + 2_000);
    assert_eq!(state(&t, &id), (Exited, note("Closed"), 100));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn readopts_only_the_same_running_client() {
    let old = Tracker::new();
    let start = now_ms();
    let a = old.register(&LaunchInfo { pid_start: Some(50), ..info(900, start, false) }, target()).id;
    old.register(&LaunchInfo { pid_start: Some(60), ..info(901, start, true) }, target());
    old.entries()[0].offset = 4_096;
    old.entries()[0].facts.in_game = true;
    old.entries()[0].in_game_at = Some(start + 9);
    old.entries()[0].window_seen = true;
    assert!(
        old.set_limits(&a, Limits { cpu_cap: Some(20), ..Limits::default() }).is_some() && old.set_anti_afk(&a, false)
    );
    let saved = old.saved();
    assert_eq!(saved.len(), 1);
    let json = serde_json::to_string(&saved).unwrap();
    let saved: Vec<Saved> = serde_json::from_str(&json).unwrap();
    assert_eq!(saved, old.saved(), "JSON round trip");

    let p = |pid, start_time| ProcInfo { pid, start_time };
    let fresh = Tracker::new();
    assert!(readoptable(&saved[0], &[p(900, 50)], &fresh.entries()));
    assert!(!readoptable(&saved[0], &[], &fresh.entries()), "gone");
    assert!(!readoptable(&saved[0], &[p(900, 51)], &fresh.entries()), "pid reused");
    assert!(!readoptable(&saved[0], &[p(900, 50)], &old.entries()), "already followed");

    assert_eq!(fresh.readopt(saved.clone(), &[p(900, 50)], &[]), [(900, 50)]);
    assert_eq!(fresh.readopt(saved, &[p(900, 50)], &[]), [], "not twice");
    let e = fresh.entries()[0].clone();
    assert_eq!((e.offset, e.facts.in_game, e.in_game_at, e.window_seen), (4_096, true, Some(start + 9), true));
    assert_eq!(fresh.get(&a), old.get(&a), "the UI sees it as before");
    assert_eq!(fresh.clients().len(), 1, "limits apply to it again");
}

#[test]
fn launch_steps_still_run_when_roalt_restarts_while_a_client_loads() {
    let old = Tracker::new();
    old.register(&LaunchInfo { pid_start: Some(50), ..info(900, now_ms(), false) }, target());
    let running = [ProcInfo { pid: 900, start_time: 50 }];
    let restarted = |saved: Vec<Saved>| {
        let t = Tracker::new();
        t.readopt(saved, &running, &[]);
        t.entries().iter_mut().for_each(|e| e.inst.state = InGame);
        t.first_arrived(&|_| true)
    };
    assert_eq!(restarted(old.saved()), [900]);

    let mut from_an_older_roalt = serde_json::to_value(old.saved()).unwrap();
    from_an_older_roalt[0].as_object_mut().unwrap().remove("window_seen").unwrap();
    assert!(restarted(serde_json::from_value(from_an_older_roalt).unwrap()).is_empty());
}

#[test]
fn a_client_that_cant_be_read_is_followed_again_after_a_restart() {
    let old = Tracker::new();
    old.register(&LaunchInfo { pid_start: Some(50), ..info(900, now_ms(), false) }, target());
    let saved = old.saved();
    let p = |pid, start_time| ProcInfo { pid, start_time };
    assert!(with_unreadable(&saved, vec![], |_| false).is_empty(), "gone");
    assert_eq!(with_unreadable(&saved, vec![], |pid| pid == 900), [p(900, 50)], "at its saved start time");
    assert_eq!(
        with_unreadable(&saved, vec![p(900, 51)], |_| true),
        [p(900, 51)],
        "readable: another process took the pid"
    );
    let fresh = Tracker::new();
    assert_eq!(fresh.readopt(saved.clone(), &with_unreadable(&saved, vec![], |_| true), &[]), [(900, 50)]);
}

#[test]
fn a_reused_pid_is_not_the_client() {
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, 10)]);
    t.poll(None, &procs, &user_of, start + 1_000);
    procs.set(&[(100, 20)]);
    t.poll(None, &procs, &user_of, start + 121_000);
    assert_eq!(state(&t, &id).0, Exited);
}

fn old_log(path: &Path, secs: u64) {
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut times = std::fs::FileTimes::new().set_modified(std::time::SystemTime::now() - Duration::from_secs(2));
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(UNIX_EPOCH + Duration::from_secs(secs));
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::FileTimesExt;
        times = times.set_created(UNIX_EPOCH + Duration::from_secs(secs));
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = secs;
    std::fs::File::options().write(true).open(path).unwrap().set_times(times).unwrap();
}

#[test]
fn rebinds_after_an_updater_relaunch() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms() - 10_000;
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let other = t.register(&LaunchInfo { browser_tracker_id: BTID + 1, ..info(300, start, false) }, target()).id;
    let procs = Fake::new(&[(100, secs), (300, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);

    let old = dir.join("0.743.0.7431134_20261024T120000Z_Player_AAAAA_last.log");
    append(&old, &[btid_line(BTID), "[FLog::UpdateController] Update check thread: updateRequired TRUE".into()]);
    old_log(&old, secs);
    poll(start + 1_000);
    assert_eq!(state(&t, &id), (Joining, None, 100));

    procs.set(&[(300, secs)]);
    poll(start + 5_000);
    assert_eq!(state(&t, &id), (Joining, None, 100));

    let new = dir.join("0.744.0.7441080_20261024T120010Z_Player_BBBBB_last.log");
    append(&new, &[btid_line(BTID)]);
    append(&new, &join_lines(USER));
    procs.set(&[(300, secs), (200, secs + 10)]);
    poll(start + 12_000);
    assert_eq!(state(&t, &id), (Joining, None, 200));
    append(&new, &[replicator()]);
    poll(start + 13_000);
    assert_eq!(state(&t, &id), (InGame, None, 200));
    assert_eq!(state(&t, &other), (Starting, None, 300));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_dead_clients_own_log_is_not_a_relaunch() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, secs)]);
    t.poll(Some(&dir), &procs, &user_of, start + 1_000);

    let own = dir.join("0.743.0.7431134_20261024T120000Z_Player_AAAAA_last.log");
    append(&own, &[btid_line(BTID)]);
    old_log(&own, secs);
    procs.set(&[(400, secs + 1)]);
    t.poll(Some(&dir), &procs, &user_of, start + 2_000);
    assert_eq!(state(&t, &id), (Joining, None, 100));
    std::fs::remove_dir_all(&dir).unwrap();
}

fn in_game_client(dir: &Path, start: i64) -> (Tracker, String, Fake, PathBuf) {
    let t = Tracker::new();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    let log = dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_last.log");
    append(&log, &[btid_line(BTID)]);
    append(&log, &join_lines(USER));
    append(&log, &["[FLog::Network] Replicator created".to_owned()]);
    t.poll(Some(dir), &procs, &user_of, start + 1_000);
    assert_eq!(state(&t, &id), (InGame, None, 100));
    (t, id, procs, log)
}

#[test]
fn a_client_that_cant_be_read_but_runs_isnt_closed() {
    let dir = temp_dir();
    let start = now_ms() - 600_000;
    let (t, id, procs, _) = in_game_client(&dir, start);
    procs.set(&[]);
    procs.set_unreadable(&[100]);
    t.poll(Some(&dir), &procs, &user_of, start + 2_000);
    t.poll(Some(&dir), &procs, &user_of, start + 300_000);
    assert_eq!(state(&t, &id), (InGame, None, 100));
    assert!(t.take_crashes().is_empty());
    procs.set_unreadable(&[]);
    t.poll(Some(&dir), &procs, &user_of, start + 301_000);
    assert_eq!(state(&t, &id), (Exited, note("Closed unexpectedly"), 100));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_start_time_unread_at_launch_is_read_later() {
    let t = Tracker::new();
    let start = now_ms() - 600_000;
    let launched = LaunchInfo { pid_start: Some(0), ..info(100, start, false) };
    let id = t.register(&launched, target()).id;
    let procs = Fake::new(&[(100, 555)]);
    t.poll(None, &procs, &user_of, start + 300_000);
    assert_eq!(state(&t, &id).0, Starting);
    procs.set(&[(100, 556)]);
    t.poll(None, &procs, &user_of, start + 301_000);
    assert_eq!(state(&t, &id).0, Exited);
}

#[test]
fn a_log_that_grows_after_its_process_went_means_a_running_client() {
    let dir = temp_dir();
    let start = now_ms() - 600_000;
    let (t, id, procs, log) = in_game_client(&dir, start);
    procs.set(&[]);
    let gone = start + 2_000;
    t.entries().iter_mut().for_each(|e| e.died_at = Some(gone));
    append(&log, &["[FLog::Network] still here".to_owned()]);
    t.poll(Some(&dir), &procs, &user_of, gone + WRITER_AFTER_MS);
    assert_eq!(state(&t, &id), (InGame, None, 100), "the log grew after it went");
    assert!(t.take_crashes().is_empty());

    procs.set(&[(200, created_secs(&log).unwrap())]);
    t.poll(Some(&dir), &procs, &user_of, gone + WRITER_AFTER_MS + 1_000);
    assert_eq!(state(&t, &id), (InGame, None, 200));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn only_the_client_started_with_the_log_is_picked() {
    let p = |pid, start_time| ProcInfo { pid, start_time };
    let procs = [p(1, 100), p(2, 104), p(3, 200), p(4, 106)];
    assert_eq!(pick_client(&procs, Some(105), 90, &[]).map(|c| c.pid), Some(2), "the closest in time");
    assert_eq!(pick_client(&procs, Some(105), 90, &[2]).map(|c| c.pid), Some(4), "not one already followed");
    assert_eq!(pick_client(&procs, Some(105), 105, &[]).map(|c| c.pid), Some(4), "not one from before the launch");
    assert_eq!(pick_client(&[p(5, 100)], Some(110), 90, &[]).map(|c| c.pid), Some(5));
    assert_eq!(pick_client(&procs, Some(150), 90, &[]), None);
    assert_eq!(pick_client(&procs, None, 90, &[]), None, "no log, no claim");
}

#[test]
fn adopts_bootstrapper_client_by_user_id_when_btid_is_missing_and_startup_is_slow() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms() - 10_000;
    let secs = (start / 1000) as u64;
    let id = t.register(&info(900, start, true), target()).id;
    let procs = Fake::new(&[(901, secs)]);
    let log = dir.join("0.744.0.7441080_20261024T120008Z_Player_NOBTID_last.log");
    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    old_log(&log, secs + 8);
    t.poll(Some(&dir), &procs, &user_of, start + 9_000);
    assert_eq!(state(&t, &id), (InGame, None, 901));
    assert_eq!(t.window_pid_of(&id, &procs), Some(901));
    procs.set(&[(901, secs + 30)]);
    assert_eq!(t.window_pid_of(&id, &procs), None, "another process got the PID before the next poll");
    procs.set(&[]);
    procs.set_unreadable(&[901]);
    assert_eq!(t.window_pid_of(&id, &procs), Some(901), "an elevated client that runs on");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_crashing_clients_last_words_prove_nothing() {
    let dir = temp_dir();
    let start = now_ms() - 600_000;
    let (t, id, procs, log) = in_game_client(&dir, start);
    procs.set(&[]);
    append(&log, &["[FLog::Network] last words".to_owned()]);
    t.poll(Some(&dir), &procs, &user_of, start + 2_000);
    assert_eq!(state(&t, &id), (Exited, note("Closed unexpectedly"), 100));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_log_that_stops_growing_ends_the_client_after_all() {
    let dir = temp_dir();
    let start = now_ms() - 600_000;
    let (t, id, procs, log) = in_game_client(&dir, start);
    procs.set(&[]);
    let gone = start + 2_000;
    t.entries().iter_mut().for_each(|e| e.died_at = Some(gone));
    append(&log, &["[FLog::Network] still here".to_owned()]);
    t.poll(Some(&dir), &procs, &user_of, gone + WRITER_AFTER_MS);
    assert_eq!(state(&t, &id).0, InGame);
    t.poll(Some(&dir), &procs, &user_of, gone + WRITER_AFTER_MS + WRITER_PROOF_MS);
    assert_eq!(state(&t, &id), (Exited, note("Closed unexpectedly"), 100));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_client_gone_before_the_game_is_given_up_on_after_a_wait() {
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[]);
    t.poll(None, &procs, &user_of, start + 1_000);
    assert_eq!(state(&t, &id).0, Starting);
    let given_up = REBIND_MS.min(1_000 + GONE_WAIT_MS);
    t.poll(None, &procs, &user_of, start + given_up - 1_000);
    assert_eq!(state(&t, &id).0, Starting);
    t.poll(None, &procs, &user_of, start + given_up);
    assert_eq!(state(&t, &id), (Exited, note("Closed unexpectedly"), 100));
    let ended = t.take_crashes().remove(0);
    assert_eq!(
        (ended.uptime_ms, ended.died_after_ms),
        (given_up, Some(1_000)),
        "when it really went, not when it was given up on"
    );
}

#[test]
fn a_joining_client_whose_launcher_went_is_kept_while_its_log_grows() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    let log = dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_last.log");
    append(&log, &[btid_line(BTID)]);
    t.poll(Some(&dir), &procs, &user_of, start + 1_000);
    procs.set(&[]);
    let gone = start + 2_000;
    t.poll(Some(&dir), &procs, &user_of, gone);
    append(&log, &["[FLog::Network] still here".to_owned()]);
    t.poll(Some(&dir), &procs, &user_of, gone + WRITER_AFTER_MS);
    t.poll(Some(&dir), &procs, &user_of, gone + GONE_WAIT_MS + 1_000);
    assert_eq!(state(&t, &id).0, Joining);
    assert!(t.take_crashes().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn adopts_the_client_behind_a_bootstrapper() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(900, start, true), target()).id;
    let procs = Fake::new(&[(900, secs), (50, secs - 600)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    assert_eq!(state(&t, &id), (Starting, None, 900));

    procs.set(&[(50, secs - 600), (901, secs + 1)]);
    poll(start + 3_000);
    assert_eq!(state(&t, &id), (Starting, None, 900));
    #[cfg(windows)]
    assert!(t.awaiting_client() && !t.follows(901), "its bootstrapper is gone and the client isn't linked yet");
    append(&dir.join("0.744.0.7441080_20261024T120002Z_Player_CCCCC_last.log"), &[btid_line(BTID)]);
    poll(start + 4_000);
    assert_eq!(state(&t, &id), (Joining, None, 901));
    procs.set(&[(50, secs - 600)]);
    poll(start + 5_000);
    assert_eq!(state(&t, &id).0, Joining);
    assert!(t.get(&id).unwrap().via_bootstrapper);
    #[cfg(windows)]
    assert!(!t.awaiting_client());
    poll(start + 121_000);
    assert_eq!(state(&t, &id), (Exited, note("Closed unexpectedly"), 901));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn closing_a_bootstrapper_leaves_its_client_running() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(900, start, true), target()).id;
    let procs = Fake::new(&[(900, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    assert_eq!(t.mark_closing(&id), Some((900, Some(secs))));

    procs.set(&[(901, secs + 1)]);
    poll(start + 3_000);
    assert_eq!(state(&t, &id), (Starting, None, 900));
    append(&dir.join("0.744.0.7441080_20261024T120002Z_Player_DDDDD_last.log"), &[btid_line(BTID)]);
    poll(start + 4_000);
    assert_eq!(state(&t, &id), (Joining, None, 901));
    assert_eq!(t.mark_closing(&id), Some((901, Some(secs + 1))));
    procs.set(&[]);
    poll(start + 5_000);
    assert_eq!(state(&t, &id), (Exited, note("Closed"), 901));

    let empty = temp_dir();
    let poll = |now: i64| t.poll(Some(&empty), &procs, &user_of, now);
    let id = t.register(&info(910, start, true), target()).id;
    procs.set(&[(910, secs)]);
    poll(start + 1_000);
    t.mark_closing(&id);
    procs.set(&[]);
    poll(start + 2_000);
    assert_eq!(state(&t, &id).0, Starting);
    poll(start + 8_000);
    assert_eq!(state(&t, &id), (Exited, note("Closed"), 910));
    assert_eq!(t.mark_closing(&id), None);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&empty).unwrap();
}

#[test]
fn rejoins_disconnects_and_restarts_crashes_and_hangs() {
    use CrashKind::*;
    let base = Tracker::new().register(&info(100, 0, false), target());
    let inst = |state, note: Option<&str>| Instance { state, note: note.map(Into::into), ..base.clone() };
    let facts = |disconnected, left| {
        let mut f = LogFacts::default();
        (f.disconnected, f.left) = (disconnected, left);
        f
    };
    let (kicked, none) = (facts(true, false), facts(false, false));
    let wants_rejoin = |i: &Instance, f: &LogFacts, hung| {
        wants_rejoin(i, f, hung, i.state == Exited && i.note.as_deref() == Some(UNEXPECTED))
    };
    assert_eq!(wants_rejoin(&inst(Disconnected, None), &kicked, false), Some(Disconnect));
    assert_eq!(
        wants_rejoin(&inst(Exited, Some(UNEXPECTED)), &kicked, false),
        Some(Disconnect),
        "closed by itself after the kick"
    );
    assert_eq!(wants_rejoin(&inst(Disconnected, None), &facts(true, true), false), None, "the player left");
    assert_eq!(wants_rejoin(&inst(Exited, Some(UNEXPECTED)), &facts(true, true), false), None, "left, then closed");
    assert_eq!(wants_rejoin(&inst(Exited, Some(UNEXPECTED)), &none, false), Some(Crash));
    let mut replaced = none.clone();
    replaced.replaced = true;
    assert_eq!(wants_rejoin(&inst(Exited, Some(UNEXPECTED)), &replaced, false), None);
    for n in ["Closed", WRONG_ACCOUNT, CHALLENGED, "Gave up after 3 restarts"] {
        assert_eq!(wants_rejoin(&inst(Exited, Some(n)), &kicked, false), None, "{n}");
        assert_eq!(wants_rejoin(&inst(InGame, Some(n)), &none, true), None, "hung, {n}");
    }
    assert_eq!(wants_rejoin(&inst(Disconnected, Some(CHALLENGED)), &kicked, false), None);
    for state in [Starting, Joining, InGame] {
        assert_eq!(wants_rejoin(&inst(state, None), &none, false), None, "{state:?}");
        assert_eq!(wants_rejoin(&inst(state, Some(HUNG)), &none, true), Some(Hang), "{state:?}");
    }
    assert_eq!(wants_rejoin(&inst(Disconnected, Some(HUNG)), &kicked, true), Some(Hang));
    assert_eq!(wants_rejoin(&inst(Exited, Some("Closed")), &none, true), None, "a hung client RoALT closed");
}

#[test]
fn what_ended_badly() {
    let facts = |disconnected, left| {
        let mut f = LogFacts::default();
        (f.disconnected, f.left) = (disconnected, left);
        f
    };
    assert_eq!(crash_kind(&facts(false, false), false, Some(UNEXPECTED)), Some(CrashKind::Crash));
    assert_eq!(crash_kind(&facts(true, false), false, Some("Closed")), Some(CrashKind::Disconnect));
    assert_eq!(crash_kind(&facts(false, false), true, Some("Closed")), Some(CrashKind::Hang));
    for note in ["Closed", "Replaced by another Roblox client", WRONG_ACCOUNT, CHALLENGED] {
        assert_eq!(crash_kind(&facts(false, false), false, Some(note)), None, "{note}");
    }
    assert_eq!(crash_kind(&facts(true, true), false, Some(UNEXPECTED)), None, "the player left");
}

#[test]
fn hands_out_each_disconnect_once() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let launch = |pid: u32, account_id: i64| LaunchInfo {
        account_id,
        browser_tracker_id: BTID + i64::from(pid),
        ..info(pid, start, false)
    };
    let follow = LaunchTarget::FollowUser { user_id: 42 };
    let kicked = t.register(&launch(100, 7), follow.clone()).id;
    let left = t.register(&launch(200, 1), target()).id;
    let closed = t.register(&launch(300, 1), target()).id;
    t.set_rejoins(&kicked, 1, &follow);
    let log = |pid: u32| dir.join(format!("0.744.0.7441080_20261024T1200{pid}Z_Player_R{pid}_last.log"));
    for pid in [100, 200, 300] {
        append(&log(pid), &[btid_line(BTID + i64::from(pid))]);
        append(&log(pid), &join_lines(USER));
        append(&log(pid), &[replicator()]);
    }
    let procs = Fake::new(&[(100, secs), (200, secs), (300, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    assert_eq!(state(&t, &kicked).0, InGame);
    assert!(t.take_rejoins().is_empty());

    append(&log(100), &["[FLog::Network] Sending disconnect with reason: 267".into()]);
    append(&log(200), &["[FLog::Network] Disconnection Notification. Reason: 285".into()]);
    procs.set(&[(100, secs), (200, secs)]);
    poll(start + 2_000);
    assert_eq!(state(&t, &kicked).0, Disconnected);
    assert_eq!(state(&t, &closed), (Exited, note("Closed unexpectedly"), 300));
    let crash = Rejoin {
        from: closed.clone(),
        account_id: 1,
        target: target(),
        rejoins: 1,
        cause: CrashKind::Crash,
        fallback_place: false,
        policy: Policy::Rejoin,
        last_server: None,
        rescue: None,
        outage: false,
    };
    let kick = Rejoin {
        from: kicked.clone(),
        account_id: 7,
        target: follow.clone(),
        rejoins: 2,
        cause: CrashKind::Disconnect,
        fallback_place: true,
        policy: Policy::Rejoin,
        last_server: None,
        rescue: None,
        outage: false,
    };
    assert_eq!(t.take_rejoins(), vec![kick, crash]);
    assert!(t.take_rejoins().is_empty());
    let ended = t.take_crashes();
    assert_eq!(
        ended.iter().map(|c| (c.instance_id.as_str(), c.kind)).collect::<Vec<_>>(),
        [(closed.as_str(), CrashKind::Crash)]
    );
    assert_eq!((ended[0].reason.as_ref(), ended[0].uptime_ms, ended[0].log.as_ref()), (None, 2_000, Some(&log(300))));
    poll(start + 3_000);
    assert!(t.take_rejoins().is_empty());

    append(&log(100), &join_lines(USER));
    append(&log(100), &[replicator()]);
    poll(start + 4_000);
    assert!(t.take_rejoins().is_empty());
    append(&log(100), &["[FLog::Network] Lost connection with reason : You have been kicked from the game".into()]);
    poll(start + 5_000);
    assert_eq!(t.take_rejoins().len(), 1);
    assert_eq!(state(&t, &left).0, Disconnected);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_held_client_is_left_alone_until_given_back() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let log = dir.join("0.744.0.7441080_20261024T1200100Z_Player_R100_last.log");
    append(&log, &[btid_line(BTID)]);
    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    let procs = Fake::new(&[(100, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    assert_eq!(t.afk_clients().len(), 1);

    assert!(t.set_held(&id, true));
    assert!(t.afk_clients().is_empty(), "no anti-AFK");
    assert_eq!(t.free(&[], start + 1_000), std::slice::from_ref(&id), "no limits, no timers");
    append(&log, &["[FLog::Network] Sending disconnect with reason: 267".into()]);
    poll(start + 2_000);
    assert!(t.take_rejoins().is_empty(), "no rejoin while held");
    assert!(t.set_held(&id, false));
    assert_eq!(t.take_rejoins().len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_waiting_relaunch_ends_with_close_all_a_clear_or_a_newer_launch() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    procs.set(&[]);
    poll(start + 200_000);
    assert_eq!(t.take_rejoins().len(), 1);
    assert!(!t.relaunch_wanted(&id, false), "no task at work");

    assert!(t.begin_relaunch(&id, start));
    assert!(!t.begin_relaunch(&id, start) && t.is_relaunching(&id));
    poll(start + 201_000);
    assert!(t.relaunch_wanted(&id, false));
    t.entries()[0].closing = true;
    assert!(!t.relaunch_wanted(&id, false));
    assert!(t.relaunch_wanted(&id, true));
    t.entries()[0].closing = false;

    for pid in 0..(MAX_ENDED as u32 + 2) {
        let other = t
            .register(
                &LaunchInfo {
                    account_id: 50 + i64::from(pid),
                    browser_tracker_id: BTID + 10 + i64::from(pid),
                    ..info(1_000 + pid, start, false)
                },
                target(),
            )
            .id;
        let mut entries = t.entries();
        let e = entries.iter_mut().find(|e| e.inst.id == other).unwrap();
        (e.inst.state, e.inst.ended_at) = (Exited, Some(start + 300_000 + i64::from(pid)));
    }
    prune(&mut t.entries());
    assert_eq!(t.entries().iter().filter(|e| e.inst.state == Exited).count(), MAX_ENDED + 1);
    assert!(t.get(&id).is_some());
    t.end_relaunch(&id);
    prune(&mut t.entries());
    assert!(t.get(&id).is_none());

    let second = t
        .register(&LaunchInfo { account_id: 2, browser_tracker_id: BTID + 1, ..info(200, start + 1, false) }, target())
        .id;
    procs.set(&[(200, secs)]);
    poll(start + 400_000);
    procs.set(&[]);
    poll(start + 600_000);
    assert!(t.begin_relaunch(&second, start) && t.relaunch_wanted(&second, false));
    assert_eq!(t.relaunches_open(), 0, "ended: nothing to close");
    t.cancel_relaunches();
    assert!(!t.relaunch_wanted(&second, false) && !t.relaunch_wanted(&second, true) && !t.is_relaunching(&second));
    assert!(t.begin_relaunch(&second, start + 1));
    assert!(!t.relaunch_wanted(&second, false), "handed out after Close all: counts as closed by the user");
    t.entries().iter_mut().find(|e| e.inst.id == second).unwrap().closing = false;

    let older =
        t.register(&LaunchInfo { account_id: 2, browser_tracker_id: BTID + 3, ..info(202, start, false) }, target()).id;
    t.entries().iter_mut().find(|e| e.inst.id == older).unwrap().inst.state = Exited;
    assert!(t.relaunch_wanted(&second, false));
    t.set_relaunch_problem(&second, Some("no network".into()));
    let newer = t
        .register(&LaunchInfo { account_id: 2, browser_tracker_id: BTID + 2, ..info(201, start + 2, false) }, target())
        .id;
    assert!(!t.relaunch_wanted(&second, true));
    assert_eq!(t.get(&second).unwrap().relaunch_problem, None, "the new client ended the wait");
    t.entries().iter_mut().find(|e| e.inst.id == newer).unwrap().inst.state = Exited;
    assert!(!t.relaunch_wanted(&second, true));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_recovered_client_loses_its_gave_up_note() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let log = dir.join("0.744.0.7441080_20261024T120100Z_Player_R100_last.log");
    append(&log, &[btid_line(BTID)]);
    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    let procs = Fake::new(&[(100, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    append(&log, &["[FLog::Network] Sending disconnect with reason: 267".into()]);
    poll(start + 2_000);
    assert_eq!(t.take_rejoins().len(), 1);
    t.begin_relaunch(&id, start);
    t.set_relaunch_problem(&id, Some("no network".into()));
    t.give_up(&id, "Gave up".into());
    poll(start + 3_000);
    assert_eq!(state(&t, &id).1, note("Gave up"));
    assert!(t.take_rejoins().is_empty(), "still the same trouble");

    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    poll(start + 4_000);
    assert!(t.take_rejoins().is_empty());
    assert_eq!(t.get(&id).unwrap().relaunch_problem, None, "back in a game: nothing to wait for");
    poll(start + 5_000);
    assert_eq!(state(&t, &id), (InGame, None, 100));
    append(&log, &["[FLog::Network] Sending disconnect with reason: 267".into()]);
    poll(start + 6_000);
    assert_eq!(t.take_rejoins().len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_disconnect_code_picks_the_rejoin_policy() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let launch = |pid: u32| LaunchInfo { browser_tracker_id: BTID + i64::from(pid), ..info(pid, start, false) };
    let banned = t.register(&launch(100), target()).id;
    let shut = t.register(&launch(200), target()).id;
    let log = |pid: u32| dir.join(format!("0.744.0.7441080_20261024T1200{pid}Z_Player_R{pid}_last.log"));
    for pid in [100, 200] {
        append(&log(pid), &[btid_line(BTID + i64::from(pid))]);
        append(&log(pid), &join_lines(USER));
        append(&log(pid), &[replicator()]);
    }
    let procs = Fake::new(&[(100, secs), (200, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    assert_eq!(t.get(&banned).unwrap().advice, None);
    append(&log(100), &["[FLog::Network] Sending disconnect with reason: 600".into()]);
    append(
        &log(200),
        &["[FLog::Network] Connection closed by server for reason: RCC: 288 (DisconnectServerShutdown)".into()],
    );
    poll(start + 2_000);
    let got = t.take_rejoins();
    let of = |id: &str| got.iter().find(|r| r.from == id).map(|r| (r.policy, r.fallback_place));
    assert_eq!(of(&banned), Some((Policy::Never, false)));
    assert_eq!(of(&shut), Some((Policy::ToPlace, true)));
    assert!(t.get(&banned).unwrap().advice.is_some_and(|a| !a.what.is_empty()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_failed_teleport_follows_most_siblings() {
    let fav = target();
    let other = LaunchTarget::Place { place_id: 42, launch_data: None };
    let sib = |target: &LaunchTarget, job: &str| Sibling { target: target.clone(), place_id: 1919, job_id: job.into() };
    let server = |job: &str| Some(LaunchTarget::Server { place_id: 1919, job_id: job.into() });
    let live = [sib(&fav, "B"), sib(&fav, "C"), sib(&fav, "B"), sib(&other, "X"), sib(&other, "X"), sib(&other, "X")];
    assert_eq!(rescue_target(&fav, Some("A"), &live), server("B"), "most siblings, other targets ignored");
    assert_eq!(rescue_target(&fav, Some("A"), &live[..2]), server("C"), "the newest breaks a tie");
    assert_eq!(rescue_target(&fav, Some("A"), &[]), None);
    assert_eq!(rescue_target(&fav, Some("A"), &[sib(&fav, "A")]), None, "only at the failed job");
    assert_eq!(rescue_target(&LaunchTarget::Place { place_id: 7, launch_data: None }, Some("A"), &live), None);
}

#[test]
fn a_timed_out_teleport_rejoins_where_its_siblings_went() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let launch = |pid: u32| LaunchInfo { browser_tracker_id: BTID + i64::from(pid), ..info(pid, start, false) };
    let [failed, moved, stayed] = [100, 200, 300].map(|pid| t.register(&launch(pid), target()).id);
    let log = |pid: u32| dir.join(format!("0.744.0.7441080_20261024T1200{pid}Z_Player_R{pid}_last.log"));
    for pid in [100, 200, 300] {
        append(&log(pid), &[btid_line(BTID + i64::from(pid))]);
        append(&log(pid), &join_lines(USER));
        append(&log(pid), &[replicator()]);
    }
    let procs = Fake::new(&[(100, secs), (200, secs), (300, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    let teleport =
        "[FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl = ...".to_string();
    append(&log(100), std::slice::from_ref(&teleport));
    append(
        &log(200),
        &[
            teleport,
            "[FLog::Output] ! Joining game 'bbbbbbbb-5b2a-4c1d-9e8f-7a6b5c4d3e2f' place 1919 at 10.9.2.91".into(),
            replicator(),
        ],
    );
    poll(start + 2_000);
    append(&log(100), &["[FLog::Network] Sending disconnect with reason: 277".into()]);
    poll(start + 3_000);
    assert!(t.take_rejoins().is_empty(), "still teleporting");
    poll(start + 2_000 + TELEPORT_MS);
    let got = t.take_rejoins();
    assert_eq!(got.iter().map(|r| &r.from).collect::<Vec<_>>(), [&failed]);
    assert_eq!(
        got[0].rescue,
        Some(LaunchTarget::Server { place_id: 1919, job_id: "bbbbbbbb-5b2a-4c1d-9e8f-7a6b5c4d3e2f".into() })
    );
    assert_eq!([&moved, &stayed].map(|id| t.get(id).unwrap().state), [InGame, InGame]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_public_server_is_kept_for_a_same_server_rejoin() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let launch = |pid: u32| LaunchInfo { browser_tracker_id: BTID + i64::from(pid), ..info(pid, start, false) };
    let [lost, kicked, moved, loading] = [100, 200, 300, 400].map(|pid| t.register(&launch(pid), target()).id);
    let log = |pid: u32| dir.join(format!("0.744.0.7441080_20261024T1200{pid}Z_Player_R{pid}_last.log"));
    for pid in [100, 200, 300, 400] {
        append(&log(pid), &[btid_line(BTID + i64::from(pid))]);
    }
    for pid in [100, 200, 300] {
        append(&log(pid), &join_lines(USER));
        append(&log(pid), &[replicator()]);
    }
    let procs = Fake::new(&[(100, secs), (200, secs), (300, secs), (400, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    assert_eq!(t.take_servers(true).len(), 3);
    append(
        &log(300),
        &["[FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl = ...".into()],
    );
    poll(start + 1_500);
    append(
        &log(300),
        &[
            "[FLog::Output] ! Joining game 'aaaaaaaa-5b2a-4c1d-9e8f-7a6b5c4d3e2f' place 1818 at 10.9.2.91".into(),
            replicator(),
        ],
    );
    poll(start + 2_000);
    assert!(matches!(t.take_servers(true)[..], [(_, ref v)] if v.private));
    for (pid, code) in [(100, 277), (200, 267), (300, 277), (400, 277)] {
        append(&log(pid), &[format!("[FLog::Network] Sending disconnect with reason: {code}")]);
    }
    poll(start + 3_000);
    let got = t.take_rejoins();
    let of = |id: &str| got.iter().find(|r| r.from == id).and_then(|r| r.last_server.clone());
    assert_eq!(
        of(&lost),
        Some(LaunchTarget::Server { place_id: 1818, job_id: "0d6c3f4e-5b2a-4c1d-9e8f-7a6b5c4d3e2f".into() })
    );
    assert_eq!(of(&kicked), None, "a game kick");
    assert_eq!(of(&moved), None, "a teleport's destination");
    assert_eq!(of(&loading), None, "never reached a game");
    std::fs::remove_dir_all(&dir).unwrap();
}

fn home_client(dir: &Path, start: i64) -> (Tracker, String, Fake, PathBuf) {
    let t = Tracker::new();
    let launch = LaunchInfo { place_id: None, ..info(100, start, false) };
    let id = t.register(&launch, LaunchTarget::Home).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    let log = dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_last.log");
    append(&log, &[btid_line(BTID)]);
    t.poll(Some(dir), &procs, &user_of, start + 1_000);
    assert_eq!(state(&t, &id), (AtHome, None, 100));
    (t, id, procs, log)
}

#[test]
fn a_home_page_client_shows_the_game_it_joins_until_it_leaves() {
    let dir = temp_dir();
    let start = now_ms();
    let (t, id, procs, log) = home_client(&dir, start);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    assert_eq!(t.first_arrived(&|_| true), [100], "placed once it is on the home page");
    assert!(t.afk_clients().is_empty());

    let leaving = "[FLog::SingleSurfaceApp] leaveUGCGameInternal";
    for (n, goodbye) in [leaving, "[FLog::Network] Disconnection Notification. Reason: 285"].into_iter().enumerate() {
        let at = start + 10_000 * (n as i64 + 1);
        append(&log, &join_lines(USER));
        append(&log, &[replicator()]);
        poll(at);
        let i = t.get(&id).unwrap();
        assert_eq!((i.state, i.place_id, i.job_id.is_some()), (InGame, Some(1818), true));

        append(&log, &[goodbye.to_owned()]);
        poll(at + 1_000);
        let i = t.get(&id).unwrap();
        assert_eq!((i.state, i.place_id, i.job_id, i.note), (AtHome, None, None, None), "{goodbye}");
        assert!(t.take_rejoins().is_empty());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_home_page_client_that_ends_was_closed() {
    let dir = temp_dir();
    let start = now_ms();
    let (t, id, procs, _) = home_client(&dir, start);
    procs.set(&[]);
    t.poll(Some(&dir), &procs, &user_of, start + 5_000);
    t.poll(Some(&dir), &procs, &user_of, start + 5_000 + HOME_GONE_MS);
    assert_eq!(state(&t, &id), (Exited, note("Closed"), 100));
    assert!(t.take_rejoins().is_empty() && t.take_crashes().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_game_joined_from_the_home_page_is_the_one_rejoined() {
    let dir = temp_dir();
    let start = now_ms();
    let (t, id, procs, log) = home_client(&dir, start);
    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    t.poll(Some(&dir), &procs, &user_of, start + 2_000);
    append(&log, &["[FLog::Network] Sending disconnect with reason: 267".into()]);
    t.poll(Some(&dir), &procs, &user_of, start + 3_000);
    assert_eq!(state(&t, &id).0, Disconnected);
    assert_eq!(t.take_rejoins().into_iter().map(|r| r.target).collect::<Vec<_>>(), [target()]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_home_page_client_signed_in_as_someone_else_says_so() {
    let dir = temp_dir();
    let start = now_ms();
    let (t, id, procs, log) = home_client(&dir, start);
    append(&log, &join_lines(USER + 1));
    append(&log, &[replicator()]);
    t.poll(Some(&dir), &procs, &user_of, start + 2_000);
    assert_eq!(state(&t, &id), (InGame, note(WRONG_ACCOUNT), 100));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_closed_client_is_not_rejoined() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let log = dir.join("0.744.0.7441080_20261024T120100Z_Player_R100_last.log");
    append(&log, &[btid_line(BTID)]);
    append(&log, &join_lines(USER));
    append(&log, &[replicator()]);
    let procs = Fake::new(&[(100, secs)]);
    let poll = |now: i64| t.poll(Some(&dir), &procs, &user_of, now);
    poll(start + 1_000);
    t.set_rejoins(&id, 5, &target());
    append(&log, &["[FLog::Network] Sending disconnect with reason: 267".into()]);
    poll(start + 2_000);
    assert_eq!(
        t.take_rejoins(),
        vec![Rejoin {
            from: id.clone(),
            account_id: 1,
            target: target(),
            rejoins: 6,
            cause: CrashKind::Disconnect,
            fallback_place: true,
            policy: Policy::Rejoin,
            last_server: None,
            rescue: None,
            outage: false
        }]
    );
    assert!(t.still_wants_rejoin(&id));

    t.mark_closing(&id);
    assert!(!t.still_wants_rejoin(&id));
    procs.set(&[]);
    poll(start + 3_000);
    assert_eq!(state(&t, &id).1, note("Closed"));
    assert!(!t.still_wants_rejoin(&id));
    let ended = t.take_crashes();
    assert_eq!((ended.len(), ended[0].kind), (1, CrashKind::Disconnect));
    assert_eq!(ended[0].reason.as_deref(), Some("Sending disconnect with reason: 267"));
    t.clear_ended();
    assert!(!t.still_wants_rejoin(&id));

    let crashed = t.register(&LaunchInfo { browser_tracker_id: BTID + 1, ..info(200, start, false) }, target()).id;
    procs.set(&[(200, secs)]);
    poll(start + 4_000);
    procs.set(&[]);
    poll(start + 200_000);
    assert!(t.still_wants_rejoin(&crashed));
    t.entries().iter_mut().find(|e| e.inst.id == crashed).unwrap().inst.note = Some("Unerwartet geschlossen".into());
    assert!(t.still_wants_rejoin(&crashed));
    t.mark_all_closing();
    assert!(!t.still_wants_rejoin(&crashed));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn only_clients_that_went_down_and_stay_down_count_as_fallen() {
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let add =
        |pid: u32, account_id: i64| t.register(&LaunchInfo { account_id, ..info(pid, start, false) }, target()).id;
    let (crashed, closed, runs) = (add(100, 1), add(101, 2), add(102, 3));
    let procs = Fake::new(&[(100, secs), (101, secs), (102, secs)]);
    let poll = |n: i64| t.poll(None, &procs, &user_of, start + n * 1_000);
    let fallen = |n: i64| t.fallen(start + n * 1_000).into_iter().map(|i| i.id).collect::<Vec<_>>();
    poll(1);
    assert!(fallen(1).is_empty());
    t.mark_closing(&closed);
    procs.set(&[(102, secs)]);
    poll(400);
    assert_eq!((state(&t, &crashed).0, state(&t, &closed).0, state(&t, &runs).0), (Exited, Exited, Starting));
    assert_eq!(fallen(400), std::slice::from_ref(&crashed));
    assert!(fallen(400 + 24 * 3_600).is_empty(), "a day later it is old news");

    assert!(t.begin_relaunch(&crashed, start));
    assert!(fallen(400).is_empty(), "it is coming back by itself");
    t.end_relaunch(&crashed);
    t.give_up(&crashed, "Gave up".into());
    assert_eq!(fallen(400), [crashed]);
    t.register(&LaunchInfo { account_id: 1, ..info(103, start + 500_000, false) }, target());
    assert!(fallen(400).is_empty(), "its account runs again");
}

#[test]
fn a_hung_client_is_restarted_once_and_given_up_on() {
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, secs)]);
    let poll = |n: i64| t.poll(None, &procs, &user_of, start + n * 1_000);
    poll(1);
    procs.set_hung(&[100]);
    for n in 2..=i64::from(HANG_POLLS) {
        poll(n);
    }
    assert_eq!(state(&t, &id).1, None, "not yet");
    assert!(t.take_rejoins().is_empty());
    poll(i64::from(HANG_POLLS) + 1);
    assert_eq!(state(&t, &id), (Starting, note(HUNG), 100));
    assert_eq!(t.take_rejoins().iter().map(|r| r.cause).collect::<Vec<_>>(), [CrashKind::Hang]);
    assert!(t.take_rejoins().is_empty() && t.still_wants_rejoin(&id));

    procs.set_hung(&[]);
    poll(40);
    assert_eq!(state(&t, &id).1, None);
    assert!(!t.still_wants_rejoin(&id) && t.take_rejoins().is_empty());

    procs.set_hung(&[100]);
    for n in 41..=41 + i64::from(HANG_POLLS) {
        poll(n);
    }
    assert_eq!(t.take_rejoins().len(), 1);
    t.give_up(&id, "Gave up after 3 restarts".into());
    poll(80);
    assert_eq!(state(&t, &id).1, note("Gave up after 3 restarts"));
    assert!(!t.still_wants_rejoin(&id));

    procs.set(&[]);
    poll(200);
    assert_eq!(state(&t, &id), (Exited, note("Gave up after 3 restarts"), 100));
    let ended = t.take_crashes();
    assert_eq!((ended.len(), ended[0].kind, ended[0].reason.as_deref()), (1, CrashKind::Hang, Some(HUNG)));
}

#[test]
fn samples_during_a_batch_reach_the_throttle_but_not_the_restart() {
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    t.poll(None, &procs, &user_of, start + 1_000);
    for _ in 0..MEM_STRIKES + 1 {
        t.check_memory(&|_| 4_096, false, &|_, _| Some(5_000));
    }
    assert!(t.take_rejoins().is_empty(), "restarts wait for the batch");
    assert_eq!(t.throttle(4_096, start + 1_000 + LOAD_FREE_MS).0, [id], "the throttle doesn't");
}

#[test]
fn what_is_in_force_reaches_the_instance() {
    let t = Tracker::new();
    let id = t.register(&info(100, now_ms(), false), target()).id;
    let on = Limits { eco: true, ..Limits::default() };
    assert!(t.set_in_force(&[(id.clone(), on)]));
    assert_eq!(t.get(&id).unwrap().applied_limits, on);
    assert!(!t.set_in_force(&[(id.clone(), on)]), "no change");
    assert!(t.set_in_force(&[]), "nothing in force any more");
    assert_eq!(t.get(&id).unwrap().applied_limits, Limits::default());
}

#[test]
fn a_client_over_its_memory_limit_is_restarted_once() {
    let t = Tracker::new();
    let start = now_ms();
    let secs = (start / 1000) as u64;
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, secs)]);
    t.poll(None, &procs, &user_of, start + 1_000);
    let mb = Mutex::new(5_000u64);
    let read = |_: u32, _: u64| Some(*mb.lock().unwrap());
    t.check_memory(&|_| 4_096, true, &read);
    t.check_memory(&|_| 4_096, true, &read);
    assert!(t.take_rejoins().is_empty(), "two samples aren't enough");
    *mb.lock().unwrap() = 1_000;
    t.check_memory(&|_| 4_096, true, &read);
    *mb.lock().unwrap() = 5_000;
    for _ in 0..MEM_STRIKES {
        t.check_memory(&|_| 4_096, true, &read);
    }
    t.poll(None, &procs, &user_of, start + 2_000);
    assert_eq!(t.take_rejoins().iter().map(|r| r.cause).collect::<Vec<_>>(), [CrashKind::Mem]);
    assert!(t.take_rejoins().is_empty() && t.still_wants_rejoin(&id));
    t.check_memory(&|_| 0, true, &read);
    assert!(!t.still_wants_rejoin(&id), "turned off");
    for _ in 0..MEM_STRIKES {
        t.check_memory(&|_| 4_096, true, &read);
    }

    t.mark_restart(&id, Some(CrashKind::Mem));
    procs.set(&[]);
    t.poll(None, &procs, &user_of, start + 3_000);
    assert_eq!(state(&t, &id).1, note("Closed"));
    let ended = t.take_crashes();
    assert_eq!(
        (ended.len(), ended[0].kind, ended[0].reason.as_deref()),
        (1, CrashKind::Mem, Some("Commit size reached 5000 MB"))
    );
}

#[test]
fn a_client_that_ran_its_hours_is_restarted_on_its_timer() {
    const HOUR: i64 = 3_600_000;
    let dir = temp_dir();
    let start = now_ms();
    let (t, id, procs, _log) = in_game_client(&dir, start);
    t.check_uptime(2, start + HOUR, &[], false);
    assert!(t.take_rejoins().is_empty(), "not yet");
    t.check_uptime(2, start + 2 * HOUR, std::slice::from_ref(&id), false);
    assert!(t.take_rejoins().is_empty(), "skipped");
    t.check_uptime(2, start + 2 * HOUR, &[], true);
    assert!(t.take_rejoins().is_empty(), "held");
    t.check_uptime(2, start + 2 * HOUR, &[], false);
    assert_eq!(t.take_rejoins().iter().map(|r| r.cause).collect::<Vec<_>>(), [CrashKind::Timed]);
    assert!(t.take_rejoins().is_empty() && t.still_wants_rejoin(&id), "handed out once");
    t.check_uptime(2, start + 2 * HOUR, &[], true);
    assert!(t.still_wants_rejoin(&id));
    t.check_uptime(0, 0, &[], false);
    assert!(!t.still_wants_rejoin(&id), "turned off");
    t.check_uptime(2, start + 2 * HOUR, &[], false);
    assert!(!t.still_wants_rejoin(&id), "its next turn is a period after the last");
    t.check_uptime(2, start + 4 * HOUR, &[], false);
    assert!(t.still_wants_rejoin(&id));

    assert!(t.close_due(3, start + 2 * HOUR, &[]).is_empty());
    assert_eq!(t.close_due(2, start + 2 * HOUR, &[]), std::slice::from_ref(&id));
    assert!(t.close_due(2, start + 2 * HOUR, std::slice::from_ref(&id)).is_empty(), "skipped");
    assert!(t.close_due(0, start + 99 * HOUR, &[]).is_empty(), "off");
    let next = t.register(&info(200, start + 2 * HOUR, false), target()).id;
    assert!(!t.close_due(2, start + 3 * HOUR, &[]).contains(&next), "a new run");
    t.carry_session(&next, &id);
    assert!(t.close_due(2, start + 3 * HOUR, &[]).contains(&next), "the same run, relaunched");

    t.mark_restart(&id, Some(CrashKind::Timed));
    procs.set(&[]);
    t.poll(Some(&dir), &procs, &user_of, start + 2 * HOUR + 1_000);
    let ended = t.take_crashes();
    let mine: Vec<_> = ended.iter().filter(|e| e.instance_id == id).collect();
    assert_eq!(
        (mine.len(), mine[0].kind, mine[0].reason.as_deref()),
        (1, CrashKind::Timed, Some("Restarted on its timer after 2 h"))
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn timed_restarts_take_turns() {
    const HOUR: i64 = 3_600_000;
    assert_eq!(schedule(&[0, 0, 0], 6 * HOUR, 2 * HOUR, None), [6 * HOUR, 8 * HOUR, 10 * HOUR]);
    assert_eq!(
        schedule(&[0, 5 * HOUR], 6 * HOUR, 2 * HOUR, None),
        [6 * HOUR, 11 * HOUR],
        "a late starter keeps its own time"
    );
    assert_eq!(
        schedule(&[0, 0], 6 * HOUR, 2 * HOUR, Some(5 * HOUR)),
        [7 * HOUR, 9 * HOUR],
        "the last restart pushes the first slot"
    );

    let t = Tracker::new();
    let start = now_ms();
    let first = t.register(&info(100, start, false), target()).id;
    let second = t.register(&info(200, start + 1, false), target()).id;
    let set = |id: &str, state: InstanceState| {
        t.entries().iter_mut().filter(|e| e.inst.id == id).for_each(|e| e.inst.state = state)
    };
    let timed = |id: &str| t.entries().iter().any(|e| e.inst.id == id && e.timed);
    set(&first, InGame);
    set(&second, InGame);
    t.check_uptime(2, start + 3 * HOUR, &[], false);
    assert!(timed(&first) && !timed(&second), "one at a time, the oldest first");
    t.check_uptime(2, start + 3 * HOUR, &[], false);
    assert!(!timed(&second), "not while one is under way");
    set(&first, InstanceState::Exited);
    t.check_uptime(2, start + 3 * HOUR + HOUR / 2, &[], false);
    assert!(!timed(&second), "a gap after the last one");
    let loading = t.register(&info(300, start + 3 * HOUR, false), target()).id;
    set(&loading, InstanceState::Joining);
    t.check_uptime(2, start + 4 * HOUR, &[], false);
    assert!(!timed(&second), "not while a client joins");
    set(&loading, InGame);
    t.give_up(&second, "Gave up".into());
    t.check_uptime(2, start + 4 * HOUR, &[], false);
    assert!(!timed(&second) && !timed(&loading), "one RoALT gave up on is left out");
    t.entries().iter_mut().filter(|e| e.inst.id == second).for_each(|e| e.inst.note = None);
    t.check_uptime(2, start + 4 * HOUR, &[], false);
    assert!(timed(&second) && !timed(&loading));
    t.check_uptime(2, start + 4 * HOUR, &[], false);
    let at = |id: &str| t.entries().iter().find(|e| e.inst.id == id).and_then(|e| e.restart_at);
    assert_eq!((at(&second), at(&loading)), (None, Some(start + 5 * HOUR)), "the next one's time is shown");
    t.check_uptime(0, start + 4 * HOUR, &[], false);
    assert_eq!((timed(&second), at(&loading)), (false, None), "turned off");

    let t = Tracker::new();
    let first = t.register(&info(100, start, false), target()).id;
    let second = t.register(&info(200, start + 1, false), target()).id;
    let timed = |id: &str| t.entries().iter().any(|e| e.inst.id == id && e.timed);
    t.entries().iter_mut().for_each(|e| e.inst.state = InGame);
    t.check_uptime(2, start + 3 * HOUR, &[], false);
    assert!(timed(&first));
    assert!(
        t.take_rejoins().iter().any(|r| r.from == first),
        "handed out, then dropped (its account allows disconnects)"
    );
    t.check_uptime(2, start + 3 * HOUR + HOUR / 2, &[], false);
    assert!(!timed(&second), "the gap still holds");
    t.check_uptime(2, start + 4 * HOUR, &[], false);
    assert!(timed(&second), "a dropped one doesn't block the others");
}

#[test]
fn next_actions_say_what_comes_next() {
    use crate::model::{NextKind::*, Settings};
    const MIN: i64 = 60_000;
    let mut v = Settings::default();
    v.anti_afk.enabled = true;
    v.anti_afk.interval_min = 10;
    let mut e = Entry::new(Instance { started_at: 1_000, ..Instance::sample() }, BTID, None, true);
    let kinds = |e: &Entry, v: &Settings, fq: bool| {
        next_actions(e, v, fq).into_iter().map(|n| (n.kind, n.at)).collect::<Vec<_>>()
    };
    assert_eq!(kinds(&e, &v, false), [], "no anti-AFK before it reached a game");
    e.in_game_at = Some(5_000);
    assert_eq!(
        kinds(&e, &v, false),
        [(AntiAfk, super::super::afk::due_at(5_000, 10))],
        "counted from reaching the game"
    );
    e.inst.afk_at = Some(9_000);
    assert_eq!(kinds(&e, &v, false), [(AntiAfk, super::super::afk::due_at(9_000, 10))], "then from the last press");
    e.inst.anti_afk = false;
    assert_eq!(kinds(&e, &v, false), [], "opted out");
    e.inst.anti_afk = true;
    v.anti_afk.enabled = false;
    assert_eq!(kinds(&e, &v, false), [], "off in Settings");

    e.restart_at = Some(7 * MIN);
    v.close_after_h = 1;
    assert_eq!(
        kinds(&e, &v, false),
        [(Restart, 7 * MIN), (Close, 1_000 + 60 * MIN)],
        "soonest first, close from the run's start"
    );
    assert_eq!(kinds(&e, &v, true), [(Restart, 7 * MIN)], "Full quality skips the close timer");
    e.inst.state = InstanceState::Disconnected;
    e.relaunch_at = Some(2 * MIN);
    assert_eq!(kinds(&e, &v, false), [(Relaunch, 2 * MIN), (Close, 1_000 + 60 * MIN)], "no restart out of a game");
    e.stop_relaunch();
    assert_eq!(kinds(&e, &v, false), [(Close, 1_000 + 60 * MIN)], "relaunch only while it waits");
    e.inst.held = true;
    v.anti_afk.enabled = true;
    assert_eq!(kinds(&e, &v, false), [], "held: nothing");
    e.inst.held = false;
    e.closing = true;
    assert_eq!(kinds(&e, &v, false), [], "closing: nothing");

    let t = Tracker::new();
    let first = t.register(&info(100, 1_000, false), target()).id;
    let second = t.register(&info(200, 50 * MIN, false), target()).id;
    t.carry_session(&second, &first);
    assert!(t.set_next(&v, &[]));
    assert!(!t.set_next(&v, &[]), "nothing changed");
    assert_eq!(
        t.get(&second).unwrap().next,
        [crate::model::NextAction { kind: Close, at: 1_000 + 60 * MIN }],
        "a relaunch keeps its run's close time"
    );
}

#[test]
fn a_user_close_over_the_memory_limit_is_not_a_memory_restart() {
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    t.poll(None, &procs, &user_of, start + 1_000);
    for _ in 0..MEM_STRIKES {
        t.check_memory(&|_| 4_096, true, &|_, _| Some(5_000));
    }
    t.mark_closing(&id);
    procs.set(&[]);
    t.poll(None, &procs, &user_of, start + 2_000);
    assert!(t.take_crashes().is_empty());
}

#[test]
fn a_replaced_client_ends_at_once() {
    let dir = temp_dir();
    let t = Tracker::new();
    let start = now_ms();
    let id = t.register(&info(100, start, false), target()).id;
    let procs = Fake::new(&[(100, (start / 1000) as u64)]);
    let log = dir.join("0.744.0.7441080_20261024T120000Z_Player_ABCDE_last.log");
    append(&log, &[btid_line(BTID)]);
    t.poll(Some(&dir), &procs, &user_of, start + 1_000);
    append(
        &log,
        &[
            "[FLog::WndProcessCheck] WindowsAppReloadTelemetry EventWaitResultUpdate".into(),
            "[FLog::Systray] Main thread: Received close main window request".into(),
        ],
    );
    procs.set(&[]);
    t.poll(Some(&dir), &procs, &user_of, start + 2_000);
    assert_eq!(state(&t, &id), (Exited, note("Replaced by another Roblox client"), 100));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn window_titles_name_the_account_and_game() {
    let mut a = AccountSummary {
        id: 1,
        user_id: 2,
        username: "nova_alt01".into(),
        display_name: "Nova Alt".into(),
        alias: String::new(),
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
    assert_eq!(window_title(WindowTitles::Off, &a, Some("Blox Fruits"), false), None);
    assert_eq!(
        window_title(WindowTitles::Alias, &a, None, false).as_deref(),
        Some("Nova Alt - Roblox"),
        "no alias: the display name"
    );
    assert_eq!(
        window_title(WindowTitles::Username, &a, Some("Blox Fruits"), false).as_deref(),
        Some("nova_alt01 · Blox Fruits - Roblox")
    );
    a.alias = "Alt 3".into();
    assert_eq!(
        window_title(WindowTitles::Alias, &a, Some("Blox Fruits"), false).as_deref(),
        Some("Alt 3 · Blox Fruits - Roblox")
    );
    a.alias = "é".repeat(80);
    let long = window_title(WindowTitles::Alias, &a, Some(&"g".repeat(80)), false).unwrap();
    assert_eq!(long, format!("{} · {} - Roblox", "é".repeat(60), "g".repeat(60)));
    a.alias = " ".into();
    let hidden = window_title(WindowTitles::Username, &a, Some("Blox Fruits"), true).unwrap();
    assert!(!hidden.contains("nova_alt01") && !hidden.contains("Nova Alt"), "{hidden}");
    assert_eq!(hidden, format!("{} · Blox Fruits - Roblox", tr!("Account {id}", id = 1)));
    a.alias = "Alt 3".into();
    assert_eq!(window_title(WindowTitles::Username, &a, None, true).as_deref(), Some("Alt 3 - Roblox"));
    assert_eq!(window_title(WindowTitles::Off, &a, None, true), None);
}
