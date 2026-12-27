use std::collections::{HashMap, HashSet};

use tauri::{AppHandle, State};

use super::{not_too_many, unlocked};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::{TimetableInput, TimetableRule};
use crate::storage::{Db, TimetableRow};
use crate::timetable::{LocalTime, changed, planned, shown, with_past_turn_done};
use crate::vault::backup::BackupTimetableRule;

pub(crate) const MAX_RULES: usize = 50;

#[tauri::command(async)]
pub fn timetable_list(s: State<'_, App>) -> Result<Vec<TimetableRule>> {
    let now = LocalTime::now();
    Ok(s.db.timetable()?.into_iter().map(|rule| shown(rule, now)).collect())
}

#[tauri::command(async)]
pub fn timetable_save(app: AppHandle, s: State<'_, App>, input: TimetableInput) -> Result<()> {
    unlocked(&s)?;
    save(&s.db, input, LocalTime::now())?;
    changed(&app);
    Ok(())
}

#[tauri::command(async)]
pub fn timetable_remove(app: AppHandle, s: State<'_, App>, id: i64) -> Result<()> {
    unlocked(&s)?;
    s.db.timetable_remove(id)?;
    changed(&app);
    Ok(())
}

pub(super) fn save(db: &Db, input: TimetableInput, now: LocalTime) -> Result<()> {
    let input = checked(db, input)?;
    let rules = db.timetable()?;
    match input.id {
        Some(id) => {
            let old = rules.into_iter().find(|r| r.id == id).ok_or(AppError::NotFound)?;
            db.timetable_change(&planned(input, Some(old), now))
        }
        None if rules.len() >= MAX_RULES => {
            Err(AppError::Invalid(tr!("You can have at most {n} timetables. Delete one first.", n = MAX_RULES)))
        }
        None => db.timetable_add(&planned(input, None, now)).map(drop),
    }
}

fn checked(db: &Db, input: TimetableInput) -> Result<TimetableInput> {
    not_too_many(&input.account_ids)?;
    not_too_many(&input.favourite_ids)?;
    let accounts = db.accounts()?.into_iter().map(|a| a.id).collect();
    let favourites = db.favourites()?.into_iter().map(|f| f.id).collect();
    let input = TimetableInput {
        account_ids: known_once(input.account_ids, &accounts),
        favourite_ids: known_once(input.favourite_ids, &favourites),
        ..input
    };
    if input.account_ids.is_empty() {
        return Err(AppError::Invalid(tr!("Pick at least one account.")));
    }
    if input.favourite_ids.is_empty() {
        return Err(AppError::Invalid(tr!("Pick at least one favourite.")));
    }
    if !valid_time(input.minute_of_day) {
        return Err(AppError::Invalid(tr!("Pick a time.")));
    }
    if !valid_gap(input.every_days) {
        return Err(AppError::Invalid(tr!("A timetable can run every 1 to 30 days.")));
    }
    Ok(input)
}

fn known_once(ids: Vec<i64>, known: &HashSet<i64>) -> Vec<i64> {
    let mut seen = HashSet::new();
    ids.into_iter().filter(|id| known.contains(id) && seen.insert(*id)).collect()
}

fn valid_time(minute_of_day: i64) -> bool {
    (0..24 * 60).contains(&minute_of_day)
}

fn valid_gap(every_days: i64) -> bool {
    (1..=30).contains(&every_days)
}

pub(super) fn valid_backup(rules: &[BackupTimetableRule]) -> bool {
    rules.len() <= MAX_RULES && rules.iter().all(|r| valid_time(r.minute_of_day) && valid_gap(r.every_days))
}

pub(super) fn to_backup(db: &Db, user_of: &HashMap<i64, i64>) -> Result<Vec<BackupTimetableRule>> {
    let favourites: HashMap<i64, String> = db.favourites()?.into_iter().map(|f| (f.id, f.name)).collect();
    let rules = db.timetable()?.into_iter().map(|r| BackupTimetableRule {
        user_ids: r.account_ids.iter().filter_map(|id| user_of.get(id).copied()).collect(),
        favourites: r.favourite_ids.iter().filter_map(|id| favourites.get(id).cloned()).collect(),
        minute_of_day: r.minute_of_day,
        every_days: r.every_days,
        starts_on: r.starts_on,
        start_closed: r.start_closed,
        enabled: r.enabled,
    });
    Ok(rules.collect())
}

pub(super) fn restore(db: &Db, rules: &[BackupTimetableRule], now: LocalTime) -> Result<()> {
    let favourites = db.favourites()?;
    let mut here = db.timetable()?;
    for r in rules {
        let account_ids: Vec<i64> =
            r.user_ids.iter().filter_map(|&user| db.account_id_for_user(user).ok().flatten()).collect();
        let favourite_ids: Vec<i64> =
            r.favourites.iter().filter_map(|name| Some(favourites.iter().find(|f| f.name == *name)?.id)).collect();
        let already_here = here.iter().any(|h| {
            (&h.account_ids, &h.favourite_ids, h.minute_of_day, h.every_days)
                == (&account_ids, &favourite_ids, r.minute_of_day, r.every_days)
        });
        if already_here || here.len() >= MAX_RULES {
            continue;
        }
        let rule = TimetableRow {
            id: 0,
            enabled: r.enabled && !account_ids.is_empty() && !favourite_ids.is_empty(),
            account_ids,
            favourite_ids,
            minute_of_day: r.minute_of_day,
            every_days: r.every_days,
            starts_on: r.starts_on.clamp(0, now.day + 1),
            start_closed: r.start_closed,
            last_run_day: None,
            last_run: None,
        };
        let rule = with_past_turn_done(rule, now);
        db.timetable_add(&rule)?;
        here.push(rule);
    }
    Ok(())
}
