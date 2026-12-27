use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use ts_rs::TS;

use super::protocol::RemoteTarget;
use super::scope::Reach;
use super::{dispatch, emit_changed, is_paused, webpush};
use crate::App;
use crate::commands::{self, now_ms};
use crate::error::{AppError, Result};
use crate::model::{BulkRequest, LaunchTarget, RemoteRole, SameServer};
use crate::storage::{Db, ScheduleRow};
use crate::vault::Vault;

pub const MAX_WAITING: u32 = 20;
const TICK: Duration = Duration::from_secs(15);
const LATE_MS: i64 = 10 * 60_000;
const KEPT_MS: i64 = 14 * 24 * 3_600_000;
const TARGET_AAD: &[u8] = b"roalt.remote_schedule";

#[derive(Deserialize, TS, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[ts(export)]
pub enum RemotePlanned {
    Favourite {
        #[ts(type = "number")]
        favourite_id: i64,
        #[serde(default)]
        #[ts(type = "number[]")]
        account_ids: Vec<i64>,
        #[serde(default)]
        fps_cap: Option<u32>,
    },
    Launch {
        #[ts(type = "number[]")]
        account_ids: Vec<i64>,
        target: LaunchTarget,
        #[serde(default)]
        fps_cap: Option<u32>,
    },
    CloseAll,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ScheduleState {
    Waiting,
    Running,
    Done,
    Missed,
}

impl ScheduleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Missed => "missed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "waiting" => Self::Waiting,
            "running" => Self::Running,
            "done" => Self::Done,
            _ => Self::Missed,
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteSchedule {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub at: i64,
    pub state: ScheduleState,
    pub note: Option<String>,
    pub favourite: Option<String>,
    #[ts(type = "number[]")]
    pub accounts: Vec<i64>,
    #[ts(type = "number | null")]
    pub place_id: Option<i64>,
    pub device: String,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteSchedules {
    pub launches: Vec<RemoteSchedule>,
    #[ts(type = "number | null")]
    pub close_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Stored {
    Favourite { favourite_id: i64, account_ids: Vec<i64>, fps_cap: Option<u32> },
    Launch { account_ids: Vec<i64>, place_id: Option<i64>, fps_cap: Option<u32> },
}

impl Stored {
    fn of(row: &ScheduleRow) -> Option<Self> {
        serde_json::from_str(&row.action)
            .inspect_err(|e| log::warn!("remote: planned launch {} unreadable: {e}", row.id))
            .ok()
    }

    fn accounts(&self, db: &Db) -> Option<Vec<i64>> {
        match self {
            Self::Favourite { favourite_id, account_ids, .. } if account_ids.is_empty() => {
                let fav = db.favourites().ok()?.into_iter().find(|f| f.id == *favourite_id)?;
                commands::favourites::favourite_members(db, &fav.account_ids, &fav.options).ok()
            }
            Self::Favourite { account_ids, .. } | Self::Launch { account_ids, .. } => Some(account_ids.clone()),
        }
    }
}

pub fn accounts_of(db: &Db, id: i64) -> Option<Vec<i64>> {
    let row = db.remote_schedules().ok()?.into_iter().find(|r| r.id == id)?;
    Stored::of(&row)?.accounts(db)
}

pub fn add(app: &AppHandle, device: &str, in_secs: u32, planned: RemotePlanned) -> Result<()> {
    let s = app.state::<App>();
    let now = now_ms();
    let at = now + i64::from(commands::timers::close_at_secs(None, Some(in_secs), now)?) * 1000;
    if matches!(planned, RemotePlanned::CloseAll) {
        commands::timers::close_at_schedule(app.clone(), app.state::<App>(), None, Some(in_secs))?;
        let _ = app.emit("app://close-at", ());
        return Ok(());
    }
    let (action, target) = stored(&s.db, &s.vault, planned)?;
    let action = serde_json::to_string(&action).map_err(|e| AppError::Internal(e.to_string()))?;
    if !s.db.remote_schedule_add(device, at, &action, target.as_deref(), now, MAX_WAITING)? {
        return Err(AppError::Invalid(tr!(
            "This PC already has {n} planned launches. Cancel one first.",
            n = MAX_WAITING
        )));
    }
    emit_changed(app);
    Ok(())
}

fn stored(db: &Db, vault: &Vault, planned: RemotePlanned) -> Result<(Stored, Option<Vec<u8>>)> {
    if vault.is_locked() {
        return Err(AppError::Locked);
    }
    match planned {
        RemotePlanned::Favourite { favourite_id, account_ids, fps_cap } => {
            let action = Stored::Favourite {
                favourite_id,
                account_ids: known(db, account_ids)?,
                fps_cap: commands::launching::launch_fps(fps_cap)?,
            };
            if !db.favourites()?.iter().any(|f| f.id == favourite_id) {
                return Err(AppError::NotFound);
            }
            if action.accounts(db).is_none_or(|ids| ids.is_empty()) {
                return Err(AppError::Invalid(tr!("This favourite has no accounts. Select accounts first.")));
            }
            Ok((action, None))
        }
        RemotePlanned::Launch { account_ids, target, fps_cap } => {
            let account_ids = known(db, account_ids)?;
            if account_ids.is_empty() {
                return Err(AppError::Invalid(tr!("Select the accounts to launch first.")));
            }
            let place_id = RemoteTarget::from(&target).place_id;
            let json = serde_json::to_vec(&target).map_err(|e| AppError::Internal(e.to_string()))?;
            Ok((
                Stored::Launch { account_ids, place_id, fps_cap: commands::launching::launch_fps(fps_cap)? },
                Some(vault.encrypt(TARGET_AAD, &json)?),
            ))
        }
        RemotePlanned::CloseAll => Err(AppError::Internal("closing everything has a timer of its own".into())),
    }
}

fn known(db: &Db, ids: Vec<i64>) -> Result<Vec<i64>> {
    let all: HashSet<i64> = db.accounts()?.into_iter().map(|a| a.id).collect();
    let mut seen = HashSet::new();
    Ok(ids.into_iter().filter(|id| all.contains(id) && seen.insert(*id)).collect())
}

pub fn list(app: &AppHandle, reach: &Reach) -> Result<RemoteSchedules> {
    let s = app.state::<App>();
    let launches = launches(&s.db)?.into_iter().filter(|l| reach.alert(&l.accounts)).collect();
    let close_at = if reach.limited() { None } else { *s.close_at.lock().unwrap_or_else(|e| e.into_inner()) };
    Ok(RemoteSchedules { launches, close_at })
}

pub fn launches(db: &Db) -> Result<Vec<RemoteSchedule>> {
    let rows = db.remote_schedules()?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let (favourites, devices) = (db.favourites()?, db.remote_devices()?);
    let shown = |row: ScheduleRow| {
        let action = Stored::of(&row)?;
        let (favourite, place_id) = match &action {
            Stored::Favourite { favourite_id, .. } => (
                Some(favourites.iter().find(|f| f.id == *favourite_id).map(|f| f.name.clone()).unwrap_or_default()),
                None,
            ),
            Stored::Launch { place_id, .. } => (None, *place_id),
        };
        Some(RemoteSchedule {
            id: row.id,
            at: row.at,
            state: row.state,
            note: row.note,
            favourite,
            accounts: action.accounts(db).unwrap_or_default(),
            place_id,
            device: devices.iter().find(|d| d.id == row.device_id).map(|d| d.label.clone()).unwrap_or_default(),
        })
    };
    Ok(rows.into_iter().filter_map(shown).collect())
}

pub fn cancel(app: &AppHandle, id: i64) -> Result<()> {
    if !app.state::<App>().db.remote_schedule_remove(id)? {
        return Err(AppError::NotFound);
    }
    emit_changed(app);
    Ok(())
}

pub fn cancel_close_all(app: &AppHandle) -> Result<()> {
    commands::timers::close_at_cancel(app.state::<App>())?;
    let _ = app.emit("app://close-at", ());
    Ok(())
}

pub fn reencrypt_targets(db: &Db, vault: &Vault, key: &[u8; 32]) -> Result<Vec<(i64, Vec<u8>)>> {
    let rows = db.remote_schedules()?.into_iter().filter_map(|r| Some((r.id, r.target?)));
    rows.map(|(id, target)| Ok((id, vault.reencrypt_with_key(key, TARGET_AAD, &target)?))).collect()
}

pub fn spawn(app: AppHandle) {
    if let Err(e) =
        app.state::<App>().db.remote_schedules_tidy(now_ms() - KEPT_MS, &tr!("RoALT closed while it was starting."))
    {
        log::warn!("remote: planned launches not tidied: {e}");
    }
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut held: HashMap<i64, String> = HashMap::new();
        loop {
            tick.tick().await;
            run_due(&app, &mut held).await;
        }
    });
}

#[derive(Debug, PartialEq)]
enum Step {
    Run,
    Wait(String),
    Miss(String),
}

fn step(now: i64, at: i64, blocked: Option<String>, held: Option<&String>) -> Step {
    if now - at > LATE_MS {
        return Step::Miss(held.cloned().unwrap_or_else(|| tr!("RoALT was closed or the PC was asleep at that time.")));
    }
    blocked.map_or(Step::Run, Step::Wait)
}

fn blocked(app: &AppHandle) -> Option<String> {
    let s = app.state::<App>();
    if is_paused(app) || !s.db.settings().is_ok_and(|v| v.remote.enabled) {
        return Some(tr!("Remote was paused or off."));
    }
    if s.vault.is_locked() {
        return Some(tr!("RoALT was locked."));
    }
    if s.bulk.any_busy() {
        return Some(tr!("Other launches were still running."));
    }
    s.update.installing().then(commands::launching::installing)
}

async fn run_due(app: &AppHandle, held: &mut HashMap<i64, String>) {
    let s = app.state::<App>();
    let due = match s.db.remote_schedules_due(now_ms()) {
        Ok(due) => due,
        Err(e) => return log::warn!("remote: planned launches unreadable: {e}"),
    };
    held.retain(|id, _| due.iter().any(|r| r.id == *id));
    for row in due {
        let why = match step(now_ms(), row.at, blocked(app), held.get(&row.id)) {
            Step::Wait(why) => {
                held.insert(row.id, why);
                continue;
            }
            Step::Miss(why) => why,
            Step::Run => match start(app, &row).await {
                Ok(()) => continue,
                Err(why) => why,
            },
        };
        log::warn!("remote: planned launch {} missed", row.id);
        finish(app, row.id, ScheduleState::Missed, Some(&why));
        let line = tr!("A launch planned from your phone didn't start: {why}", why = why);
        webpush::tell(app, &row.device_id, &line);
        commands::notice(app, true, line);
    }
}

fn finish(app: &AppHandle, id: i64, state: ScheduleState, note: Option<&str>) {
    if let Err(e) = app.state::<App>().db.remote_schedule_finish(id, state, note) {
        log::warn!("remote: planned launch {id} not marked {}: {e}", state.as_str());
    }
    emit_changed(app);
}

struct Ready {
    reach: Reach,
    action: Stored,
    accounts: Vec<i64>,
}

fn ready(db: &Db, row: &ScheduleRow) -> std::result::Result<Ready, String> {
    let gone = || tr!("Its accounts or its favourite are gone.");
    let device = db.remote_device(&row.device_id).ok().flatten().filter(|d| d.role == RemoteRole::Control);
    let reach = device.ok_or_else(|| tr!("The device that planned it may not launch any more."))?.scope.resolve(db);
    let action = Stored::of(row).ok_or_else(gone)?;
    if let Stored::Favourite { favourite_id, .. } = &action {
        let fav = db.favourites().unwrap_or_default().into_iter().find(|f| f.id == *favourite_id).ok_or_else(gone)?;
        let members =
            commands::favourites::favourite_members(db, &fav.account_ids, &fav.options).map_err(|e| e.message())?;
        if !reach.accounts(&members) {
            return Err(outside());
        }
    }
    let accounts = known(db, action.accounts(db).ok_or_else(gone)?).map_err(|e| e.message())?;
    if accounts.is_empty() {
        return Err(gone());
    }
    if !reach.accounts(&accounts) {
        return Err(outside());
    }
    Ok(Ready { reach, action, accounts })
}

fn outside() -> String {
    tr!("The device that planned it may not use those accounts any more.")
}

async fn start(app: &AppHandle, row: &ScheduleRow) -> std::result::Result<(), String> {
    let s = app.state::<App>();
    let ready = ready(&s.db, row)?;
    if !s.db.remote_schedule_claim(row.id).map_err(|e| e.message())? {
        return Ok(());
    }
    emit_changed(app);
    log::info!("remote: starting planned launch {} for {} account(s)", row.id, ready.accounts.len());
    launch(app, row, ready).await.map_err(|e| e.message())?;
    finish(app, row.id, ScheduleState::Done, None);
    Ok(())
}

async fn launch(app: &AppHandle, row: &ScheduleRow, Ready { reach, action, accounts }: Ready) -> Result<()> {
    let s = app.state::<App>();
    let fps_cap = match action {
        Stored::Favourite { favourite_id, fps_cap, .. } => {
            return dispatch::launch_favourite(app, &reach, favourite_id, accounts, fps_cap).await.map(drop);
        }
        Stored::Launch { fps_cap, .. } => fps_cap,
    };
    let json = s.vault.decrypt(TARGET_AAD, row.target.as_deref().ok_or(AppError::NotFound)?)?;
    let target: LaunchTarget = serde_json::from_slice(&json).map_err(|_| AppError::Crypto)?;
    if let [one] = accounts[..] {
        return commands::launching::launch(app.clone(), app.state::<App>(), one, target, fps_cap).await.map(drop);
    }
    let delay_ms = s.db.settings()?.launch_delay_ms;
    commands::launching::bulk_launch(
        app.clone(),
        BulkRequest { account_ids: accounts, target, delay_ms, same_server: SameServer::Off, fps_cap },
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GroupInput;
    use crate::remote::scope::Scope;
    use crate::storage::RemoteDeviceRow;
    use crate::storage::tests::add as add_account;

    const NOW: i64 = 1_800_000_000_000;

    fn device(db: &Db, id: &str, scope: Scope) {
        let row = RemoteDeviceRow {
            id: id.into(),
            label: "Phone".into(),
            pubkey: id.as_bytes().to_vec(),
            room_token: id.into(),
            role: RemoteRole::Control,
            scope,
            created_at: 1,
            last_seen_at: None,
        };
        db.remote_device_insert(&row, i64::MAX, &[]).unwrap();
    }

    fn plan(db: &Db, device: &str, at: i64, action: &Stored) -> ScheduleRow {
        assert!(
            db.remote_schedule_add(
                device,
                at,
                &serde_json::to_string(action).unwrap(),
                Some(b"sealed"),
                NOW,
                MAX_WAITING
            )
            .unwrap()
        );
        db.remote_schedules().unwrap().into_iter().max_by_key(|r| r.id).unwrap()
    }

    fn launch_of(ids: &[i64]) -> Stored {
        Stored::Launch { account_ids: ids.to_vec(), place_id: Some(1), fps_cap: None }
    }

    #[test]
    fn a_launch_runs_up_to_ten_minutes_late_and_says_why_it_did_not() {
        assert_eq!(step(NOW + LATE_MS, NOW, None, None), Step::Run);
        let locked = || Some("RoALT was locked.".to_owned());
        assert_eq!(step(NOW + 1, NOW, locked(), None), Step::Wait("RoALT was locked.".into()));
        assert_eq!(step(NOW + LATE_MS + 1, NOW, None, locked().as_ref()), Step::Miss("RoALT was locked.".into()));
        let Step::Miss(why) = step(NOW + LATE_MS + 1, NOW, locked(), None) else { panic!("too late") };
        assert!(why.contains("asleep"), "it was locked at the restart, but closed at its time: {why}");
    }

    #[test]
    fn only_twenty_wait_and_each_starts_once() {
        let db = Db::open_in_memory().unwrap();
        device(&db, "d", Scope::All);
        let first = plan(&db, "d", NOW, &launch_of(&[1]));
        for _ in 1..MAX_WAITING {
            plan(&db, "d", NOW + 1, &launch_of(&[1]));
        }
        let add = || db.remote_schedule_add("d", NOW, "{}", None, NOW, MAX_WAITING).unwrap();
        assert!(!add());
        assert_eq!(db.remote_schedules_due(NOW).unwrap().iter().map(|r| r.id).collect::<Vec<_>>(), [first.id]);
        assert!(db.remote_schedule_claim(first.id).unwrap() && !db.remote_schedule_claim(first.id).unwrap());
        assert!(db.remote_schedules_due(NOW).unwrap().is_empty());
        assert!(!db.remote_schedule_remove(first.id).unwrap(), "it is starting");
        assert!(add(), "a started one no longer counts");
    }

    #[test]
    fn a_crash_while_starting_leaves_it_missed_and_old_ones_go() {
        let db = Db::open_in_memory().unwrap();
        device(&db, "d", Scope::All);
        let started = plan(&db, "d", NOW, &launch_of(&[1]));
        let old = plan(&db, "d", NOW - KEPT_MS - 1, &launch_of(&[1]));
        let waiting = plan(&db, "d", NOW - KEPT_MS - 1, &launch_of(&[1]));
        assert!(db.remote_schedule_claim(started.id).unwrap());
        db.remote_schedule_finish(old.id, ScheduleState::Done, None).unwrap();
        db.remote_schedules_tidy(NOW - KEPT_MS, "closed").unwrap();
        let left: Vec<_> = db.remote_schedules().unwrap().into_iter().map(|r| (r.id, r.state, r.note)).collect();
        assert_eq!(
            left,
            [(waiting.id, ScheduleState::Waiting, None), (started.id, ScheduleState::Missed, Some("closed".into()))]
        );
    }

    #[test]
    fn a_revoked_device_takes_its_plans_along_and_a_re_paired_one_keeps_them() {
        let db = Db::open_in_memory().unwrap();
        device(&db, "a", Scope::All);
        device(&db, "b", Scope::All);
        plan(&db, "a", NOW, &launch_of(&[1]));
        let kept = plan(&db, "b", NOW, &launch_of(&[1]));
        assert!(db.remote_device_remove("a").unwrap());
        assert_eq!(db.remote_schedules().unwrap().into_iter().map(|r| r.id).collect::<Vec<_>>(), [kept.id]);
        let row = RemoteDeviceRow {
            id: "b2".into(),
            pubkey: vec![1],
            room_token: "b2".into(),
            ..db.remote_device("b").unwrap().unwrap()
        };
        db.remote_device_insert(&row, 100, &["b".into()]).unwrap();
        db.remote_device_touch_seen("b2", NOW).unwrap();
        assert_eq!(
            db.remote_schedules().unwrap().into_iter().map(|r| (r.id, r.device_id)).collect::<Vec<_>>(),
            [(kept.id, "b2".into())]
        );
    }

    #[test]
    fn everything_is_checked_again_when_its_time_comes() {
        let db = Db::open_in_memory().unwrap();
        let (mine, other) = (add_account(&db, 1), add_account(&db, 2));
        let farm =
            db.save_group(&GroupInput { id: None, name: "Farm".into(), color: None, defaults: None }).unwrap().id;
        db.set_account_groups(mine, &[farm]).unwrap();
        db.set_account_groups(other, &[farm]).unwrap();
        device(&db, "d", Scope::of(Some(vec![farm])));
        let accounts = |row: &ScheduleRow| ready(&db, row).map(|r| r.accounts);
        let both = plan(&db, "d", NOW, &launch_of(&[mine, other]));
        assert_eq!(accounts(&both), Ok(vec![mine, other]));

        let fav = db.save_favourite(None, "Night", b"t", &[mine], false).unwrap();
        let favourite =
            plan(&db, "d", NOW, &Stored::Favourite { favourite_id: fav, account_ids: vec![], fps_cap: None });
        assert_eq!(accounts(&favourite), Ok(vec![mine]));
        let shown = launches(&db).unwrap();
        assert_eq!(
            (shown[1].favourite.as_deref(), &shown[1].accounts[..], &shown[1].device[..]),
            (Some("Night"), &[mine][..], "Phone")
        );

        db.set_account_groups(other, &[]).unwrap();
        assert!(accounts(&both).unwrap_err().contains("may not use those accounts"));
        db.set_account_groups(other, &[farm]).unwrap();
        db.remove_accounts(&[other]).unwrap();
        assert_eq!(accounts(&both), Ok(vec![mine]), "the rest still starts");
        db.remove_favourite(fav).unwrap();
        assert!(accounts(&favourite).unwrap_err().contains("gone"));
        db.remove_accounts(&[mine]).unwrap();
        assert!(accounts(&both).unwrap_err().contains("gone"));
        db.remote_device_update("d", None, Some(RemoteRole::Readonly)).unwrap();
        assert!(accounts(&both).unwrap_err().contains("may not launch"));
    }
}
