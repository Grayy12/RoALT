#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::App;
use crate::commands::{self, now_ms};
use crate::error::{AppError, Result};
use crate::launcher::bulk::shown_name;
use crate::launcher::known_universe;
use crate::model::{
    AccountStatus, AccountSummary, Favourite, Instance, InstanceState, LaunchTarget, Standing, TimetableInput,
    TimetableRule, TimetableRun, TimetableStop,
};
use crate::storage::{Db, TimetableRow};

const TICK: Duration = Duration::from_secs(15);
const BUSY_CHECK: Duration = Duration::from_secs(2);
const TRY_AGAIN: Duration = Duration::from_secs(30);
const DAY_MINUTES: i64 = 24 * 60;
const LATE_MINUTES: i64 = 120;

static STOPPED_RUNS: AtomicU64 = AtomicU64::new(0);

pub fn stop_run() {
    STOPPED_RUNS.fetch_add(1, Ordering::SeqCst);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub day: i64,
    pub minute: i64,
}

impl LocalTime {
    pub fn now() -> Self {
        let (year, month, day, hour, minute, _) = crate::platform::local_now();
        let date = time::Month::try_from(month as u8)
            .and_then(|m| time::Date::from_calendar_date(i32::from(year), m, day as u8));
        Self { day: date.map_or(0, |d| i64::from(d.to_julian_day())), minute: i64::from(hour) * 60 + i64::from(minute) }
    }
}

fn minutes_late(rule: &TimetableRow, day: i64, now: LocalTime) -> i64 {
    (now.day - day) * DAY_MINUTES + now.minute - rule.minute_of_day
}

pub fn due_day(rule: &TimetableRow, now: LocalTime) -> Option<i64> {
    let day = if now.minute >= rule.minute_of_day { now.day } else { now.day - 1 };
    let on_schedule = day >= rule.starts_on && (day - rule.starts_on) % rule.every_days == 0;
    (rule.enabled && on_schedule && rule.last_run_day != Some(day) && minutes_late(rule, day, now) <= LATE_MINUTES)
        .then_some(day)
}

fn first_due(rules: Vec<TimetableRow>, now: LocalTime) -> Option<(TimetableRow, i64)> {
    rules.into_iter().find_map(|rule| due_day(&rule, now).map(|day| (rule, day)))
}

fn favourite_on(rule: &TimetableRow, day: i64) -> Option<i64> {
    let count = rule.favourite_ids.len() as i64;
    let nth = (day - rule.starts_on) / rule.every_days;
    (count > 0).then(|| rule.favourite_ids[nth.rem_euclid(count) as usize])
}

fn next_day(rule: &TimetableRow, now: LocalTime) -> i64 {
    due_day(rule, now).unwrap_or_else(|| {
        let earliest = rule.starts_on.max(now.day + i64::from(now.minute >= rule.minute_of_day));
        let past_turn = (earliest - rule.starts_on) % rule.every_days;
        let day = if past_turn == 0 { earliest } else { earliest + rule.every_days - past_turn };
        if rule.last_run_day == Some(day) { day + rule.every_days } else { day }
    })
}

fn next_stop(rule: &TimetableRow, now: LocalTime) -> Option<TimetableStop> {
    let day = rule.enabled.then(|| next_day(rule, now))?;
    let date = time::Date::from_julian_day(i32::try_from(day).ok()?).ok()?;
    Some(TimetableStop { date: date.to_string(), favourite_id: favourite_on(rule, day)? })
}

pub fn shown(rule: TimetableRow, now: LocalTime) -> TimetableRule {
    TimetableRule {
        id: rule.id,
        next: next_stop(&rule, now),
        account_ids: rule.account_ids,
        favourite_ids: rule.favourite_ids,
        minute_of_day: rule.minute_of_day,
        every_days: rule.every_days,
        start_closed: rule.start_closed,
        enabled: rule.enabled,
        last_run: rule.last_run,
    }
}

pub fn with_past_turn_done(mut rule: TimetableRow, now: LocalTime) -> TimetableRow {
    rule.last_run_day = due_day(&rule, now).or(rule.last_run_day);
    rule
}

pub fn planned(input: TimetableInput, old: Option<TimetableRow>, now: LocalTime) -> TimetableRow {
    let last_run_day = old.as_ref().and_then(|o| o.last_run_day);
    let kept_turns = old.filter(|o| o.favourite_ids == input.favourite_ids && o.every_days == input.every_days);
    let today_is_over = now.minute >= input.minute_of_day || last_run_day == Some(now.day);
    let rule = TimetableRow {
        id: input.id.unwrap_or_default(),
        starts_on: kept_turns.map_or(now.day + i64::from(today_is_over), |o| o.starts_on),
        account_ids: input.account_ids,
        favourite_ids: input.favourite_ids,
        minute_of_day: input.minute_of_day,
        every_days: input.every_days,
        start_closed: input.start_closed,
        enabled: input.enabled,
        last_run_day,
        last_run: None,
    };
    with_past_turn_done(rule, now)
}

pub fn without_favourite(mut rule: TimetableRow, id: i64, now: LocalTime) -> TimetableRow {
    let Some(gone) = rule.favourite_ids.iter().position(|&f| f == id) else { return rule };
    let day = next_day(&rule, now);
    let turn = ((day - rule.starts_on) / rule.every_days).rem_euclid(rule.favourite_ids.len() as i64);
    rule.favourite_ids.remove(gone);
    let turn = if turn > gone as i64 { turn - 1 } else { turn };
    rule.starts_on = day - rule.every_days * (turn % rule.favourite_ids.len().max(1) as i64);
    rule.enabled &= !rule.favourite_ids.is_empty();
    rule
}

pub fn changed(app: &AppHandle) {
    let _ = app.emit("timetable://changed", ());
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut runs = Vec::new();
        loop {
            tick.tick().await;
            if let Err(e) = start_due(&app, &mut runs).await {
                log::warn!("timetable: {e}");
            }
            for mut run in std::mem::take(&mut runs) {
                if run.try_at > Instant::now() || !run.go(&app).await {
                    runs.push(run);
                }
            }
        }
    });
}

fn must_wait(s: &App) -> bool {
    s.vault.is_locked()
        || s.bulk.any_busy()
        || s.update.installing()
        || s.update.restarting_fleet()
        || s.self_update.installing()
}

fn stops(s: &App) -> (u64, u64) {
    (s.bulk.kills(), STOPPED_RUNS.load(Ordering::SeqCst))
}

async fn start_due(app: &AppHandle, runs: &mut Vec<Run>) -> Result<()> {
    let s = app.state::<App>();
    let stops_before = stops(&s);
    while !must_wait(&s) {
        let Some((rule, day)) = first_due(s.db.timetable()?, LocalTime::now()) else { break };
        s.db.timetable_claim_day(rule.id, day)?;
        if stops(&s) == stops_before {
            let id = rule.id;
            for older in runs.iter_mut() {
                older.left.retain(|a| !rule.account_ids.contains(a));
            }
            match Run::new(&s, rule, day, stops_before) {
                Ok(mut run) => {
                    if !run.go(app).await {
                        runs.push(run);
                    }
                }
                Err(e) => {
                    log::warn!("timetable: rule {id} not run: {e}");
                    commands::notice(app, true, tr!("A timetable couldn't start: {why}", why = e.message()));
                }
            }
        }
        changed(app);
    }
    Ok(())
}

struct Run {
    rule: TimetableRow,
    day: i64,
    favourite: Favourite,
    stops_before: (u64, u64),
    left: Vec<i64>,
    closed_for_it: HashSet<i64>,
    result: TimetableRun,
    try_at: Instant,
}

impl Run {
    fn new(s: &App, rule: TimetableRow, day: i64, stops_before: (u64, u64)) -> Result<Self> {
        let favourite_id = favourite_on(&rule, day).ok_or(AppError::NotFound)?;
        let row = s.db.favourites()?.into_iter().find(|f| f.id == favourite_id).ok_or(AppError::NotFound)?;
        let favourite = commands::favourites::favourite_of(s, row)?;
        let accounts = rule.account_ids.len();
        log::info!("timetable: rule {} moves {accounts} account(s) to favourite {favourite_id}", rule.id);
        Ok(Self {
            left: rule.account_ids.clone(),
            closed_for_it: HashSet::new(),
            result: TimetableRun { at: now_ms(), favourite: favourite.name.clone(), moved: 0, skipped: Vec::new() },
            try_at: Instant::now(),
            rule,
            day,
            favourite,
            stops_before,
        })
    }

    async fn go(&mut self, app: &AppHandle) -> bool {
        let s = app.state::<App>();
        for account_id in std::mem::take(&mut self.left) {
            let in_time = self.wait_for_turn(&s).await;
            let Some(accounts) = accounts_now(&s.db, &self.rule, self.day) else { return self.end_early() };
            if !accounts.contains(&account_id) {
                continue;
            }
            let step = if in_time { self.step(app, &s, account_id).await } else { Ok(Step::Skipped) };
            if stops(&s) != self.stops_before {
                log::info!("timetable: rule {} stopped", self.rule.id);
                if let Ok(Step::Arrived(Some(pid))) = step {
                    commands::instances::close_late(&s, account_id, pid).await;
                }
                return true;
            }
            if accounts_now(&s.db, &self.rule, self.day).is_none() {
                return self.end_early();
            }
            match step {
                Ok(Step::Arrived(_)) => self.result.moved += 1,
                Ok(Step::LeftClosed) => {}
                Ok(Step::Skipped) => self.result.skipped.push(account_id),
                Err(e) if e.temporary() && self.in_time() => {
                    log::info!("timetable: account {account_id} waits: {e}");
                    self.left.push(account_id);
                }
                Err(e) => {
                    log::warn!("timetable: account {account_id} not moved: {e}");
                    self.result.skipped.push(account_id);
                }
            }
        }
        self.try_at = Instant::now() + TRY_AGAIN;
        self.save(app, &s);
        self.left.is_empty()
    }

    fn end_early(&self) -> bool {
        log::info!("timetable: rule {} was changed during its run", self.rule.id);
        true
    }

    fn save(&self, app: &AppHandle, s: &App) {
        let skipped = [self.result.skipped.as_slice(), &self.left].concat();
        let so_far = TimetableRun { skipped, ..self.result.clone() };
        if let Err(e) = s.db.timetable_finish(self.rule.id, &so_far) {
            log::warn!("timetable: the result of rule {} wasn't stored: {e}", self.rule.id);
        }
        changed(app);
        if self.left.is_empty()
            && let Some(text) = summary(&self.result, &names(s, &self.result.skipped))
        {
            commands::notice(app, self.result.moved == 0, text);
        }
    }

    fn in_time(&self) -> bool {
        minutes_late(&self.rule, self.day, LocalTime::now()) <= LATE_MINUTES
    }

    async fn wait_for_turn(&self, s: &App) -> bool {
        while must_wait(s) {
            if stops(s) != self.stops_before || !self.in_time() {
                return false;
            }
            tokio::time::sleep(BUSY_CHECK).await;
        }
        stops(s) == self.stops_before && self.in_time()
    }

    async fn step(&mut self, app: &AppHandle, s: &App, account_id: i64) -> Result<Step> {
        let account = s.db.effective(account_id)?;
        let client = s
            .tracker
            .list()
            .into_iter()
            .find(|i| i.account_id == account_id && (i.state != InstanceState::Exited || i.relaunching));
        let (target, fps_cap) = (self.favourite.target.clone(), self.favourite.options.fps_cap);
        let start_closed = self.rule.start_closed || self.closed_for_it.contains(&account_id);
        match plan(&account, client.as_ref(), start_closed, &target) {
            Plan::LeaveClosed => Ok(Step::LeftClosed),
            Plan::Skip => Ok(Step::Skipped),
            Plan::Stay => Ok(Step::Arrived(None)),
            Plan::Move(id) => {
                let moved = commands::instances::move_client(app, s, &id, target, fps_cap).await;
                if moved.is_err() && s.tracker.get(&id).is_none_or(|i| i.state == InstanceState::Exited) {
                    self.closed_for_it.insert(account_id);
                }
                Ok(Step::Arrived(moved?.map(|info| info.pid)))
            }
            Plan::Start if s.tracker.any_running() && !s.db.settings()?.multi_instance => {
                Err(AppError::Invalid(tr!("Turn on multi-instance to launch several accounts.")))
            }
            Plan::Start => commands::launching::launch(app.clone(), app.state::<App>(), account_id, target, fps_cap)
                .await
                .map(|info| Step::Arrived(Some(info.pid))),
        }
    }
}

fn accounts_now(db: &Db, rule: &TimetableRow, day: i64) -> Option<Vec<i64>> {
    let same_turn = |r: &TimetableRow| r.id == rule.id && r.enabled && favourite_on(r, day) == favourite_on(rule, day);
    db.timetable().ok()?.into_iter().find(same_turn).map(|r| r.account_ids)
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Arrived(Option<u32>),
    LeftClosed,
    Skipped,
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Move(String),
    Stay,
    Start,
    LeaveClosed,
    Skip,
}

fn already_there(client: &Instance, target: &LaunchTarget) -> bool {
    let in_game_of = |wanted: i64| {
        client.place_id.is_some_and(|place| {
            place == wanted || known_universe(place).is_some_and(|u| known_universe(wanted) == Some(u))
        })
    };
    let there = match (client.state, target) {
        (InstanceState::AtHome, LaunchTarget::Home) => true,
        (
            InstanceState::InGame,
            LaunchTarget::Place { place_id, .. }
            | LaunchTarget::PrivateLink { place_id, .. }
            | LaunchTarget::PrivateAccess { place_id, .. },
        ) => in_game_of(*place_id),
        (InstanceState::InGame, LaunchTarget::Universe { universe_id }) => {
            client.place_id.and_then(known_universe) == Some(*universe_id)
        }
        _ => false,
    };
    there && client.return_target() == *target
}

fn plan(account: &AccountSummary, client: Option<&Instance>, start_closed: bool, target: &LaunchTarget) -> Plan {
    let can_play = account.standing != Standing::Banned
        && !matches!(account.status, AccountStatus::Invalid | AccountStatus::Challenged);
    match client {
        None if !start_closed => Plan::LeaveClosed,
        Some(c) if already_there(c, target) => Plan::Stay,
        Some(c) if c.held => Plan::Skip,
        _ if !can_play => Plan::Skip,
        Some(c) => Plan::Move(c.id.clone()),
        None => Plan::Start,
    }
}

fn names(s: &App, account_ids: &[i64]) -> String {
    let streamer = s.db.settings().is_ok_and(|v| v.streamer_mode);
    let named: Vec<String> =
        account_ids.iter().filter_map(|&id| Some(shown_name(&s.db.account(id).ok()?, streamer))).collect();
    named.join(", ")
}

fn summary(run: &TimetableRun, skipped: &str) -> Option<String> {
    let moved = (run.moved > 0).then(|| {
        trn!(
            run.moved,
            "Timetable: {n} account moved to {name}.",
            "Timetable: {n} accounts moved to {name}.",
            name = run.favourite
        )
    });
    let left = (!skipped.is_empty())
        .then(|| tr!("Timetable: not moved to {name}: {accounts}.", name = run.favourite, accounts = skipped));
    match (moved, left) {
        (Some(moved), Some(_)) => Some(format!("{moved} {}", tr!("Skipped: {accounts}.", accounts = skipped))),
        (moved, left) => moved.or(left),
    }
}
