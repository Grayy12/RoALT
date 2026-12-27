use super::accounts::cant_launch;
use super::batch_run::{Pace, stop_reason};
use super::progress::{gone, halt, mirror_item, settled, stage_of};
use super::servers::{
    choose_server, fresh_first, own_server, presence_server, server_choice, server_of, spread_list, spread_servers,
    target_for,
};
use super::*;
use crate::model::{
    AccountStatus, AccountSummary, BulkItem, BulkStage, GameServer, Instance, InstanceState, LaunchTarget,
    PrivateServer, SameServer, Standing,
};
use crate::roblox_api::types::UserPresence;
use std::collections::HashSet;

const WRONG_ACCOUNT: &str = "Signed in as another account";
const CHALLENGED: &str = "Roblox wants a human check";

fn guid(n: u8) -> String {
    format!("aaaaaaaa-0000-4000-8000-0000000000{n:02}")
}

fn server(id: &str, playing: i32, max_players: i32) -> GameServer {
    GameServer { id: id.into(), playing, max_players, fps: None, ping: None, friend_count: None }
}

fn instance(state: InstanceState, note: Option<&str>) -> Instance {
    Instance { state, note: note.map(Into::into), ..Instance::sample() }
}

fn accounts(ids: &[i64]) -> Vec<Account> {
    ids.iter().map(|&id| Account { id, user_id: id * 1_000, name: format!("A{id}"), allow_disconnect: false }).collect()
}

fn item(stage: BulkStage, started: bool) -> BulkItem {
    BulkItem { account_id: 1, user_id: 1, stage, instance_id: started.then(|| "i1".into()) }
}

fn failed(message: &str) -> BulkStage {
    BulkStage::Failed { message: message.into() }
}

#[test]
fn choose_server_prefers_the_fullest_with_a_spare_seat() {
    let (a, b, c, d) = (guid(1), guid(2), guid(3), guid(4));
    let list = [server(&c, 20, 35), server(&b, 33, 35), server(&d, 32, 35), server(&a, 30, 35)];
    assert_eq!(choose_server(&list, 3), Some(a.clone()));
    let exact = [server(&b, 33, 35), server(&d, 32, 35), server(&c, 31, 34)];
    assert_eq!(choose_server(&exact, 3), Some(d.clone()));
    assert_eq!(choose_server(&[server(&b, 33, 35), server(&a, 35, 35)], 3), None);
    assert_eq!(choose_server(&[], 1), None);
    assert_eq!(choose_server(&[server(&a, 30, 35), server(&c, 20, 35), server(&a, 30, 35)], 3), Some(a.clone()));
}

#[test]
fn emptiest_skips_the_current_and_full_ones() {
    let (a, b, c, d) = (guid(1), guid(2), guid(3), guid(4));
    let list = [server(&d, 12, 20), server(&a, 1, 20), server(&b, 20, 20), server("x", 0, 20), server(&c, 5, 20)];
    let pick = |list: &[GameServer], seats, skip: &str| emptiest(list, seats, &[skip.to_owned()]).map(|s| s.id);
    assert_eq!(pick(&list, 1, &a), Some(c.clone()));
    assert_eq!(pick(&list, 1, &a.to_uppercase()), Some(c), "job ids compare without case");
    assert_eq!(pick(&[server(&a, 1, 20), server(&b, 20, 20)], 1, &a), None);
    assert_eq!(pick(&[], 1, &a), None);
}

#[test]
fn emptiest_has_room_for_everyone_and_breaks_ties_by_ping() {
    let (a, b, c, d) = (guid(1), guid(2), guid(3), guid(4));
    let pinged = |id: &str, playing, max, ping| GameServer { ping, ..server(id, playing, max) };
    let pick = |list: &[GameServer], seats| emptiest(list, seats, &[]).map(|s| s.id);
    let small = [server(&a, 1, 3), server(&b, 4, 7), server(&c, 6, 20)];
    assert_eq!(pick(&small, 2), Some(a.clone()));
    assert_eq!(pick(&small, 3), Some(b.clone()));
    assert_eq!(pick(&small, 14), Some(c.clone()));
    assert_eq!(pick(&small, 15), None);
    assert_eq!(pick(&[server(&a, -1, 20), server(&b, 0, 20)], 1), Some(b.clone()), "a server with 0 players is valid");
    let tied =
        [pinged(&a, 2, 20, None), pinged(&b, 2, 20, Some(90)), pinged(&c, 2, 20, Some(40)), pinged(&d, 3, 20, Some(5))];
    assert_eq!(pick(&tied, 1), Some(c));
}

#[test]
fn spread_servers_hands_out_each_server_with_room_once() {
    let (a, b, c, d) = (guid(1), guid(2), guid(3), guid(4));
    let list = [
        server(&a, 10, 20),
        server(&b, 19, 20),
        server(&c, 0, 8),
        server(&a, 10, 20),
        server("not-a-guid", 1, 20),
        server(&guid(5), -1, 20),
        server(&d, 18, 20),
    ];
    let kept = [a.clone(), c.clone(), d.clone()];
    assert_eq!(spread_servers(&list, false), kept, "list order kept (Closest)");
    let mut shuffled: Vec<String> = spread_servers(&list, true).into();
    shuffled.sort();
    assert_eq!(shuffled, kept, "shuffled, the same servers");
    assert!(spread_servers(&[], true).is_empty());
}

#[test]
fn spread_list_orders_by_player_count() {
    let (a, b, c, d) = (guid(1), guid(2), guid(3), guid(4));
    let list = vec![server(&b, 10, 20), server(&a, 2, 20), server(&d, 19, 20), server(&c, 15, 20)];
    assert_eq!(spread_list(list.clone(), SameServer::MostEmpty), [a.clone(), b.clone(), c.clone()]);
    let recent: HashSet<String> = [a.to_uppercase()].into();
    assert_eq!(
        fresh_first(spread_list(list.clone(), SameServer::MostEmpty), &recent),
        [b.clone(), c.clone(), a.clone()]
    );
    assert_eq!(
        fresh_first(spread_list(list.clone(), SameServer::MostEmpty), &HashSet::new()),
        [a.clone(), b.clone(), c.clone()]
    );
    assert_eq!(spread_list(list.clone(), SameServer::MostFull), [c.clone(), b.clone(), a.clone()]);
    assert_eq!(spread_list(list, SameServer::Closest), [b, a, c], "Closest keeps the list's order");
}

#[test]
fn own_server_is_one_this_user_owns_and_can_join() {
    let ps = |owner: Option<i64>, code: Option<&str>| PrivateServer {
        vip_server_id: 1,
        name: "S".into(),
        owner_id: owner,
        owner_name: None,
        playing: 0,
        max_players: 10,
        job_id: None,
        access_code: code.map(Into::into),
    };
    let list = [ps(Some(7), Some("friend")), ps(Some(5), None), ps(Some(5), Some("mine")), ps(Some(5), Some("second"))];
    assert_eq!(own_server(&list, 5), Some("mine".into()));
    assert_eq!(own_server(&list, 9), None);
    assert_eq!(own_server(&[ps(None, Some("x"))], 5), None);
}

#[test]
fn choose_server_skips_ids_that_are_not_guids() {
    let bad = ["not-a-guid", "", "aaaaaaaa-0000-4000-8000-00000000001", "aaaaaaaa_0000_4000_8000_000000000001"];
    let mut list: Vec<GameServer> = bad.iter().map(|id| server(id, 30, 35)).collect();
    assert_eq!(choose_server(&list, 2), None);
    list.push(server(&guid(9), 5, 35));
    assert_eq!(choose_server(&list, 2), Some(guid(9)));
    assert_eq!(choose_server(&[server(&guid(1), -5, 10)], 2), None);
}

#[test]
fn jitter_stays_within_a_second_of_the_clamped_delay() {
    for _ in 0..500 {
        let ms = |d| jittered(d).as_millis();
        assert!((5_000..=7_000).contains(&ms(6_000)));
        assert!((1_000..=3_000).contains(&ms(0)));
        assert!((1_000..=3_000).contains(&ms(2_000)));
        assert!((59_000..=61_000).contains(&ms(u32::MAX)));
    }
    let spread: std::collections::HashSet<u128> = (0..50).map(|_| jittered(6_000).as_millis()).collect();
    assert!(spread.len() > 1, "jitter is random");
}

#[test]
fn a_refusal_slows_every_launch_for_a_while() {
    let b = Bulk::new();
    let now = Instant::now();
    assert_eq!(b.launch_gap(6_000, now), Duration::from_secs(5), "as ever, less the jitter");
    assert_eq!(b.launch_gap(0, now), Duration::ZERO);
    b.refused();
    let now = Instant::now();
    assert_eq!(b.launch_gap(6_000, now), Duration::from_secs(11));
    b.refused();
    assert_eq!(b.launch_gap(6_000, now), Duration::from_secs(23));
    for _ in 0..30 {
        b.refused();
    }
    assert_eq!(b.launch_gap(6_000, now), Duration::from_secs(59), "never past the longest delay");
    assert_eq!(
        b.launch_gap(6_000, now + REFUSAL_LASTS + Duration::from_secs(1)),
        Duration::from_secs(5),
        "forgotten in time"
    );
    assert!(b.slowed(now));
    assert!(!b.slowed(now + REFUSAL_LASTS + Duration::from_secs(1)));
    b.got_through();
    assert_eq!(b.launch_gap(6_000, Instant::now()), Duration::from_secs(5), "over once a client gets through");
    assert!(!b.slowed(Instant::now()));
}

#[test]
fn refusals_slow_the_batch_and_two_in_a_row_stop_it() {
    let mut pace = Pace::default();
    assert_eq!(pace.delay(6_000), 6_000);
    assert!(!pace.refused(), "tried once more");
    assert_eq!(pace.delay(6_000), 12_000);
    pace.got_through();
    assert!(!pace.refused(), "another account, after one got through");
    assert_eq!(pace.delay(6_000), 24_000, "still slower");
    assert!(pace.refused(), "twice in a row");
}

#[test]
fn a_refused_client_fails_its_item_without_stopping_the_batch() {
    let a = accounts(&[1]).remove(0);
    let mut it = item(BulkStage::Joining, true);
    assert_eq!(
        mirror_item(&mut it, &instance(InstanceState::Joining, Some("Roblox refused the sign-in (error 403)")), &a),
        None
    );
    assert_eq!(it.stage, failed("Roblox refused the sign-in (error 403)"));
}

#[test]
fn stages_mirror_the_instance() {
    use InstanceState::*;
    assert_eq!(stage_of(&instance(Starting, None), false), BulkStage::Starting);
    assert_eq!(stage_of(&instance(Joining, None), false), BulkStage::Joining);
    assert_eq!(stage_of(&instance(InGame, None), false), BulkStage::InGame);
    assert_eq!(stage_of(&instance(AtHome, None), false), BulkStage::AtHome);
    assert_eq!(stage_of(&instance(Disconnected, None), false), failed("Disconnected"));
    assert_eq!(stage_of(&instance(Exited, None), false), failed("Closed"));
    assert_eq!(stage_of(&instance(Exited, Some("Closed unexpectedly")), false), failed("Closed unexpectedly"));
    assert_eq!(
        stage_of(&instance(Disconnected, Some("Roblox wants a human check")), false),
        failed("Roblox wants a human check")
    );
}

#[test]
fn a_disconnect_is_done_when_the_account_allows_it() {
    use InstanceState::*;
    assert_eq!(stage_of(&instance(Disconnected, None), true), BulkStage::Done);
    assert_eq!(stage_of(&instance(Disconnected, Some("Not responding")), true), BulkStage::Done);
    assert_eq!(stage_of(&instance(InGame, None), true), BulkStage::InGame);
    assert_eq!(stage_of(&instance(Exited, Some("Closed unexpectedly")), true), failed("Closed unexpectedly"));
    let mut a = accounts(&[1]).remove(0);
    a.allow_disconnect = true;
    let mut it = item(BulkStage::InGame, true);
    assert_eq!(mirror_item(&mut it, &instance(Disconnected, None), &a), None);
    assert_eq!(it.stage, BulkStage::Done);
    let req = BulkRequest {
        account_ids: vec![1],
        target: LaunchTarget::FollowUser { user_id: 1 },
        delay_ms: 0,
        same_server: SameServer::Off,
        fps_cap: None,
    };
    let mut p = new_progress("b".into(), &req, &[a]);
    p.items[0] = it;
    assert!(settled(&p));
}

#[test]
fn launches_are_spaced_out_by_the_cooldown() {
    let b = Bulk::new();
    let (t0, gap) = (Instant::now(), Duration::from_secs(5));
    assert_eq!(b.reserve(t0, gap).0, Duration::ZERO, "the first goes at once");
    assert_eq!(b.reserve(t0 + Duration::from_secs(1), gap).0, Duration::from_secs(4));
    let (wait, slot) = b.reserve(t0 + Duration::from_secs(1), gap);
    assert_eq!(wait, Duration::from_secs(9));
    b.release(slot);
    assert_eq!(b.reserve(t0 + Duration::from_secs(1), gap).0, Duration::from_secs(9));
    let (_, slot) = b.reserve(t0 + Duration::from_secs(1), gap);
    b.reserve(t0 + Duration::from_secs(1), gap);
    b.release(slot);
    assert_eq!(b.reserve(t0 + Duration::from_secs(1), gap).0, Duration::from_secs(24));
    assert_eq!(b.reserve(t0 + Duration::from_secs(60), gap).0, Duration::ZERO);
    assert_eq!(Bulk::new().cooldown(gap).0, Duration::ZERO);
}

#[test]
fn a_rejoin_holds_off_single_launches_and_waits_for_a_batch() {
    let b = Bulk::new();
    assert!(b.check_single_launch().is_ok() && !b.any_busy());
    let launch = b.begin_launch();
    assert!(b.any_busy() && b.check_single_launch().is_ok());
    assert!(matches!(b.begin_single_launch(), Err(AppError::Busy(m)) if m == launching()));
    drop(launch);
    let single = b.begin_single_launch().unwrap();
    assert!(b.begin_single_launch().is_err());
    drop(single);
    let rejoin = b.begin_rejoin().unwrap();
    assert!(matches!(b.check_single_launch(), Err(AppError::Busy(m)) if m == rejoining()));
    assert!(b.any_busy());
    drop(rejoin);
    assert!(b.check_single_launch().is_ok() && !b.any_busy());

    let req = BulkRequest {
        account_ids: vec![1],
        target: LaunchTarget::Place { place_id: 1, launch_data: None },
        delay_ms: 0,
        same_server: SameServer::PickFirst,
        fps_cap: None,
    };
    let progress = new_progress("b".into(), &req, &accounts(&[1]));
    *b.batch() = Some(Batch { progress, cancel: Arc::new(AtomicBool::new(false)) });
    assert!(b.begin_rejoin().is_none() && b.any_busy());
}

#[test]
fn measuring_refuses_user_launches_and_waits_for_launches_to_finish() {
    let b = Bulk::new();
    let launch = b.begin_launch();
    assert!(b.begin_measuring().is_err(), "a launch is still going");
    drop(launch);
    let run = b.begin_measuring().unwrap();
    assert!(b.measuring() && b.any_busy() && !b.any_launching());
    assert!(matches!(b.begin_measuring(), Err(AppError::Invalid(m)) if m == measuring()));
    assert!(matches!(b.check_single_launch(), Err(AppError::Invalid(m)) if m == measuring()));
    assert!(matches!(b.check_user_launch(), Err(AppError::Invalid(m)) if m == measuring()));
    assert!(b.begin_rejoin().is_some(), "automatic rejoins still go ahead");
    drop(run);
    assert!(!b.measuring() && b.check_single_launch().is_ok());
}

#[test]
fn only_a_locked_vault_a_refusal_for_now_or_a_wrong_account_stops_the_batch() {
    assert!(stop_reason(&AppError::Locked).unwrap().contains("Unlock"));
    let hold = "Roblox has an update. Close your clients first, then launch.";
    assert_eq!(stop_reason(&AppError::Wait(hold.into())).as_deref(), Some(hold));
    assert_eq!(stop_reason(&AppError::Busy("Alt 1 is already running.".into())), None);
    for e in [
        AppError::Challenge,
        AppError::CookieInvalid,
        AppError::Network("x".into()),
        AppError::Roblox("HTTP 500".into()),
    ] {
        assert_eq!(stop_reason(&e), None, "{e}");
    }

    let alt = Account { id: 1, user_id: 1, name: "Alt 1".into(), allow_disconnect: true };
    let mut it = item(BulkStage::Starting, true);
    assert_eq!(mirror_item(&mut it, &instance(InstanceState::InGame, None), &alt), None);
    assert_eq!(it.stage, BulkStage::InGame);
    let why = mirror_item(&mut it, &instance(InstanceState::Joining, Some(WRONG_ACCOUNT)), &alt).unwrap();
    assert!(why.starts_with("Alt 1's client signed in as another account"), "{why}");
    assert_eq!(it.stage, failed(WRONG_ACCOUNT));
    assert_eq!(mirror_item(&mut it, &instance(InstanceState::Joining, Some(CHALLENGED)), &alt), None);
    assert_eq!(it.stage, failed(CHALLENGED));
    let replaced = "Replaced by another Roblox client";
    assert_eq!(mirror_item(&mut it, &instance(InstanceState::Joining, Some(replaced)), &alt), None);
    assert_eq!(it.stage, BulkStage::Joining);

    let mut it = item(BulkStage::Joining, true);
    gone(&mut it);
    assert_eq!(it.stage, failed("Closed"));
    let mut it = item(failed("Kicked"), true);
    gone(&mut it);
    assert_eq!(it.stage, failed("Kicked"));
}

#[test]
fn presence_counts_only_in_game_in_the_same_game() {
    let row = |kind: i64, place: i64, root: i64| UserPresence {
        user_id: 1,
        user_presence_type: kind,
        last_location: None,
        place_id: Some(place),
        root_place_id: Some(root),
        game_id: Some(guid(1)),
        universe_id: None,
    };
    assert_eq!(presence_server(&row(2, 1818, 1818), 1818), Some((1818, guid(1))));
    assert_eq!(presence_server(&row(2, 77, 1818), 1818), Some((77, guid(1))));
    assert_eq!(presence_server(&row(2, 5, 5), 1818), None, "another game");
    assert_eq!(presence_server(&row(1, 1818, 1818), 1818), None, "online, not in game");
    assert_eq!(presence_server(&row(3, 1818, 1818), 1818), None, "in Studio");
}

#[test]
fn halting_cancels_only_what_has_not_launched() {
    let req = BulkRequest {
        account_ids: vec![1, 2, 3, 4, 5],
        target: LaunchTarget::Place { place_id: 1818, launch_data: None },
        delay_ms: 6_000,
        same_server: SameServer::Off,

        fps_cap: None,
    };
    let mut p = new_progress("b".into(), &req, &accounts(&req.account_ids));
    assert_eq!(p.items[4].user_id, 5_000);
    p.items[0] = item(BulkStage::InGame, true);
    p.items[1] = item(failed("HTTP 500"), false);
    p.items[2] = item(BulkStage::Ticket, false);
    let fresh = p.clone();
    halt(&mut p, cancelled());
    let stages: Vec<_> = p.items.iter().map(|i| i.stage.clone()).collect();
    let cancelled = BulkStage::Cancelled;
    assert_eq!(stages, [BulkStage::InGame, failed("HTTP 500"), cancelled.clone(), cancelled.clone(), cancelled]);
    assert_eq!((p.stopped.as_deref(), p.done), (Some("Cancelled"), false));

    let mut stopped = fresh.clone();
    halt(&mut stopped, "The vault locked. Unlock it.".into());
    assert_eq!(
        stopped.stopped.as_deref(),
        Some("The vault locked. Unlock it, then launch the accounts that were cancelled.")
    );
    let mut settled = fresh;
    settled.items.iter_mut().for_each(|i| i.stage = BulkStage::InGame);
    halt(&mut settled, "The vault locked. Unlock it.".into());
    assert_eq!(settled.stopped.as_deref(), Some("The vault locked. Unlock it."));
}

#[test]
fn settled_once_every_started_client_is_in_game_or_ended() {
    let req = BulkRequest {
        account_ids: vec![1, 2],
        target: LaunchTarget::FollowUser { user_id: 1 },
        delay_ms: 500,
        same_server: SameServer::PickFirst,
        fps_cap: None,
    };
    let accounts = accounts(&req.account_ids);
    let mut p = new_progress("b".into(), &req, &accounts);
    assert_eq!(p.delay_ms, 2_000);
    assert_eq!(new_progress("b".into(), &BulkRequest { delay_ms: 90_000, ..req.clone() }, &accounts).delay_ms, 60_000);
    assert!(p.items.iter().all(|i| i.stage == BulkStage::Queued && i.instance_id.is_none()));
    assert!(settled(&p), "nothing started");
    p.items = vec![item(BulkStage::InGame, true), item(BulkStage::Joining, true)];
    assert!(!settled(&p));
    p.items[1] = item(failed("Closed"), true);
    assert!(settled(&p));
    p.items[1] = item(BulkStage::AtHome, true);
    assert!(settled(&p));
    p.items[1] = item(failed("HTTP 500"), false);
    assert!(settled(&p));
}

#[test]
fn the_home_page_has_no_servers_to_pick_from() {
    let req = |target| BulkRequest {
        account_ids: vec![1, 2],
        target,
        delay_ms: 2_000,
        same_server: SameServer::PickFirst,
        fps_cap: None,
    };
    assert_eq!(server_choice(&req(LaunchTarget::Home)), SameServer::Off);
    assert_eq!(server_choice(&req(LaunchTarget::FollowUser { user_id: 1 })), SameServer::PickFirst);
}

#[test]
fn the_rest_go_to_the_known_server_else_the_given_target() {
    let job = guid(7);
    assert_eq!(server_of(Some(1818), Some(&job)), Some((1818, job.clone())));
    assert_eq!(server_of(None, Some(&job)), None);
    assert_eq!(server_of(Some(0), Some(&job)), None);
    assert_eq!(server_of(Some(1818), None), None);
    assert_eq!(server_of(Some(1818), Some("1818' place 1")), None);

    let given = LaunchTarget::Place { place_id: 1818, launch_data: Some("x".into()) };
    assert_eq!(target_for(&given, None), given);
    let server = target_for(&given, Some(&(4483381587, job.clone())));
    assert_eq!(server, LaunchTarget::Server { place_id: 4483381587, job_id: job });
}

#[test]
fn accounts_are_named_and_checked_like_the_ui() {
    let mut a = AccountSummary {
        id: 1,
        user_id: 2,
        username: "nova_alt01".into(),
        display_name: "Nova Alt".into(),
        alias: "Alt 01".into(),
        notes: String::new(),
        favourite: false,
        sort_order: 0,
        group_ids: vec![],
        status: AccountStatus::Valid,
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
    assert_eq!(name_of(&a), "Alt 01");
    a.alias.clear();
    assert_eq!(name_of(&a), "Nova Alt");
    a.display_name = " ".into();
    assert_eq!(name_of(&a), "nova_alt01");
    assert_eq!(cant_launch(&a), None);
    a.standing = Standing::Warned;
    assert_eq!(cant_launch(&a), None);
    a.standing = Standing::Banned;
    assert_eq!(cant_launch(&a).as_deref(), Some("Roblox banned it."));
    a.standing = Standing::Good;
    for s in [AccountStatus::Invalid, AccountStatus::Challenged, AccountStatus::Unknown] {
        a.status = s;
        assert!(cant_launch(&a).is_some(), "{s:?}");
    }
}
