use super::*;
use crate::storage::tests::add;

const DAY: i64 = 2_461_400;
const TEN: i64 = 600;

fn at(day: i64, hour: i64, minute: i64) -> LocalTime {
    LocalTime { day, minute: hour * 60 + minute }
}

fn input() -> TimetableInput {
    TimetableInput {
        id: None,
        account_ids: vec![1],
        favourite_ids: vec![10, 20, 30],
        minute_of_day: TEN,
        every_days: 1,
        start_closed: true,
        enabled: true,
    }
}

fn rule() -> TimetableRow {
    planned(input(), None, at(DAY, 9, 0))
}

fn done(rule: TimetableRow, day: i64) -> TimetableRow {
    TimetableRow { last_run_day: Some(day), ..rule }
}

#[test]
fn a_rule_runs_on_its_days_and_goes_through_the_favourites_in_order() {
    let every_second_day = TimetableRow { every_days: 2, ..rule() };
    assert_eq!(due_day(&rule(), at(DAY, 9, 59)), None);
    assert_eq!(due_day(&rule(), at(DAY, 10, 0)), Some(DAY));
    assert_eq!(due_day(&TimetableRow { enabled: false, ..rule() }, at(DAY, 10, 0)), None);
    let days: Vec<_> = (0..7).map(|n| due_day(&every_second_day, at(DAY + n, 10, 0)).is_some()).collect();
    assert_eq!(days, [true, false, true, false, true, false, true]);
    let stops: Vec<_> = [0, 2, 4, 6].map(|n| favourite_on(&every_second_day, DAY + n)).into();
    assert_eq!(stops, [Some(10), Some(20), Some(30), Some(10)]);
}

#[test]
fn a_missed_day_does_not_shift_the_order() {
    let missed_tomorrow = done(rule(), DAY);
    assert_eq!(due_day(&missed_tomorrow, at(DAY + 2, 10, 0)), Some(DAY + 2));
    assert_eq!(favourite_on(&missed_tomorrow, DAY + 2), Some(30));
}

#[test]
fn a_time_skipped_by_the_clock_change_runs_right_after_it() {
    let half_past_two = TimetableRow { minute_of_day: 150, ..rule() };
    assert_eq!(due_day(&half_past_two, at(DAY, 1, 59)), None);
    assert_eq!(due_day(&half_past_two, at(DAY, 3, 0)), Some(DAY));
}

#[test]
fn an_hour_that_comes_twice_runs_once() {
    let half_past_two = TimetableRow { minute_of_day: 150, ..rule() };
    let first = due_day(&half_past_two, at(DAY, 2, 30)).unwrap();
    assert_eq!(due_day(&done(half_past_two, first), at(DAY, 2, 30)), None);
}

#[test]
fn it_waits_up_to_two_hours_even_past_midnight() {
    assert_eq!(due_day(&rule(), at(DAY, 12, 0)), Some(DAY));
    assert_eq!(due_day(&rule(), at(DAY, 12, 1)), None);
    let late_evening = TimetableRow { minute_of_day: 23 * 60 + 30, ..rule() };
    assert_eq!(due_day(&late_evening, at(DAY + 1, 1, 30)), Some(DAY));
    assert_eq!(due_day(&late_evening, at(DAY + 1, 1, 31)), None);
    assert_eq!(due_day(&late_evening, at(DAY, 0, 10)), None, "it starts today, not yesterday");
}

#[test]
fn a_rule_saved_after_its_time_starts_on_the_next_day_with_the_first_favourite() {
    for hour in [10, 11, 20] {
        let late = planned(input(), None, at(DAY, hour, 0));
        assert_eq!(due_day(&late, at(DAY, hour, 1)), None, "{hour}");
        assert_eq!(due_day(&late, at(DAY + 1, 10, 0)), Some(DAY + 1));
        assert_eq!(favourite_on(&late, DAY + 1), Some(10));
    }
}

#[test]
fn a_changed_rule_never_runs_at_once() {
    let old = TimetableRow { minute_of_day: 20 * 60, ..rule() };
    let earlier = planned(input(), Some(old.clone()), at(DAY + 1, 11, 0));
    assert_eq!(due_day(&earlier, at(DAY + 1, 11, 0)), None);
    assert_eq!((next_day(&earlier, at(DAY + 1, 11, 0)), earlier.starts_on), (DAY + 2, DAY), "it keeps its turns");

    let off = TimetableRow { enabled: false, ..rule() };
    assert_eq!(due_day(&planned(input(), Some(off), at(DAY, 10, 30)), at(DAY, 10, 30)), None);

    let ran_today = done(rule(), DAY + 1);
    let new_list = TimetableInput { favourite_ids: vec![40, 50], minute_of_day: 18 * 60, ..input() };
    let restarted = planned(new_list, Some(ran_today), at(DAY + 1, 11, 0));
    let next = next_day(&restarted, at(DAY + 1, 11, 0));
    assert_eq!((next, favourite_on(&restarted, next)), (DAY + 2, Some(40)));
}

#[test]
fn the_next_stop_is_the_one_that_will_run() {
    let every_third_day = TimetableRow { every_days: 3, ..rule() };
    let next = |rule: &TimetableRow, now| next_stop(rule, now).map(|s| (s.date, s.favourite_id));
    assert_eq!(next(&every_third_day, at(DAY, 9, 0)), Some(("2026-12-25".into(), 10)));
    assert_eq!(next(&every_third_day, at(DAY, 11, 0)), Some(("2026-12-25".into(), 10)), "waiting to run");
    assert_eq!(next(&done(every_third_day.clone(), DAY), at(DAY, 11, 0)), Some(("2026-12-28".into(), 20)));
    assert_eq!(next(&every_third_day, at(DAY, 13, 0)), Some(("2026-12-28".into(), 20)), "too late today");
    assert_eq!(next(&TimetableRow { enabled: false, ..rule() }, at(DAY, 9, 0)), None);
    assert_eq!(next(&TimetableRow { favourite_ids: vec![], ..rule() }, at(DAY, 9, 0)), None);
}

#[test]
fn two_rules_at_one_time_run_one_after_the_other_in_list_order() {
    let mut rules = [1, 2].map(|id| TimetableRow { id, ..rule() }).to_vec();
    let first = |rules: &Vec<TimetableRow>| first_due(rules.clone(), at(DAY, 10, 0)).map(|(r, _)| r.id);
    assert_eq!(first(&rules), Some(1));
    rules[0].last_run_day = Some(DAY);
    assert_eq!(first(&rules), Some(2));
    rules[1].last_run_day = Some(DAY);
    assert_eq!(first(&rules), None);
}

#[test]
fn clients_you_control_and_accounts_that_cannot_play_are_left_alone() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    let good = AccountSummary { status: AccountStatus::Valid, ..db.account(id).unwrap() };
    let client = Instance::sample();
    let to = LaunchTarget::Universe { universe_id: 7 };
    assert_eq!(plan(&good, Some(&client), false, &to), Plan::Move(client.id.clone()));
    assert_eq!(plan(&good, Some(&Instance { held: true, ..client.clone() }), true, &to), Plan::Skip);
    assert_eq!(plan(&good, None, true, &to), Plan::Start);
    assert_eq!(plan(&good, None, false, &to), Plan::LeaveClosed);
    let banned = AccountSummary { standing: Standing::Banned, ..good.clone() };
    let signed_out = AccountSummary { status: AccountStatus::Invalid, ..good.clone() };
    let checked_by_roblox = AccountSummary { status: AccountStatus::Challenged, ..good };
    for account in [banned, signed_out, checked_by_roblox] {
        assert_eq!(plan(&account, Some(&client), true, &to), Plan::Skip);
        assert_eq!(plan(&account, None, true, &to), Plan::Skip);
        assert_eq!(plan(&account, None, false, &to), Plan::LeaveClosed);
    }
}

#[test]
fn a_client_that_is_already_there_stays_open() {
    let place = LaunchTarget::Place { place_id: 5, launch_data: None };
    let client = |state, target: &LaunchTarget, place_id| Instance {
        state,
        target: target.clone(),
        place_id,
        ..Instance::sample()
    };
    let there = |c: &Instance, target| already_there(c, target);
    assert!(there(&client(InstanceState::InGame, &place, Some(5)), &place));
    assert!(there(&client(InstanceState::InGame, &LaunchTarget::Home, Some(5)), &place), "joined from home");
    assert!(there(&client(InstanceState::AtHome, &LaunchTarget::Home, None), &LaunchTarget::Home));
    assert!(!there(&client(InstanceState::InGame, &LaunchTarget::Home, Some(5)), &LaunchTarget::Home));
    assert!(!there(&client(InstanceState::InGame, &place, Some(6)), &place), "went to another game by itself");
    assert!(!there(&client(InstanceState::Joining, &place, None), &place));
    assert!(!there(&client(InstanceState::Disconnected, &place, Some(5)), &place));
    for moving in &[LaunchTarget::FollowUser { user_id: 1 }, LaunchTarget::Server { place_id: 5, job_id: "a".into() }] {
        assert!(!there(&client(InstanceState::InGame, moving, Some(5)), moving));
    }
}

#[test]
fn a_deleted_favourite_does_not_shift_the_order() {
    let every_third_day = TimetableRow { every_days: 3, ..rule() };
    for (day, gone, next) in [(1, 10, 20), (1, 20, 30), (1, 30, 20), (4, 30, 10), (4, 10, 30), (7, 10, 20)] {
        let now = at(DAY + day, 9, 0);
        let before = done(every_third_day.clone(), DAY + day - 1);
        let after = without_favourite(before.clone(), gone, now);
        assert_eq!(next_day(&after, now), next_day(&before, now), "{gone} on day {day}");
        assert_eq!(favourite_on(&after, next_day(&after, now)), Some(next), "{gone} on day {day}");
    }
    let last = without_favourite(TimetableRow { favourite_ids: vec![10], ..rule() }, 10, at(DAY, 9, 0));
    assert_eq!((last.favourite_ids, last.enabled), (vec![], false));
}

#[test]
fn a_run_ends_when_its_rule_is_changed_off_or_gone() {
    let db = Db::open_in_memory().unwrap();
    let running = TimetableRow { id: db.timetable_add(&rule()).unwrap(), ..rule() };
    assert_eq!(accounts_now(&db, &running, DAY).as_ref(), Some(&running.account_ids));
    db.timetable_change(&TimetableRow { minute_of_day: 5, ..running.clone() }).unwrap();
    assert_eq!(accounts_now(&db, &running, DAY).as_ref(), Some(&running.account_ids));
    db.timetable_change(&TimetableRow { favourite_ids: vec![20], ..running.clone() }).unwrap();
    assert_eq!(accounts_now(&db, &running, DAY), None);
    db.timetable_change(&TimetableRow { enabled: false, ..running.clone() }).unwrap();
    assert_eq!(accounts_now(&db, &running, DAY), None);
    db.timetable_remove(running.id).unwrap();
    assert_eq!(accounts_now(&db, &running, DAY), None);
}

#[test]
fn the_result_names_who_was_left_out() {
    let run = |moved| TimetableRun { at: 1, favourite: "Server 2".into(), moved, skipped: vec![] };
    assert_eq!(summary(&run(2), "").as_deref(), Some("Timetable: 2 accounts moved to Server 2."));
    assert_eq!(summary(&run(1), "Nova").as_deref(), Some("Timetable: 1 account moved to Server 2. Skipped: Nova."));
    assert_eq!(summary(&run(0), "Nova").as_deref(), Some("Timetable: not moved to Server 2: Nova."));
    assert_eq!(summary(&run(0), ""), None);
}
