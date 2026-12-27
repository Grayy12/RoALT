use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, State};

use super::launching::{launch_fps, launch_tracked, track};
use super::{blocking, instances_changed, notice};
use crate::App;
use crate::error::{AppError, Result};
use crate::instances::rejoin;
use crate::launcher::bulk;
use crate::model::*;

#[tauri::command]
pub fn instances_list(s: State<'_, App>) -> Vec<Instance> {
    s.tracker.list()
}

#[tauri::command]
pub async fn instance_close(s: State<'_, App>, id: String, force: bool) -> Result<()> {
    s.tracker.get(&id).ok_or(AppError::NotFound)?;
    s.tracker.end_relaunch(&id);
    let Some(target) = s.tracker.mark_closing(&id) else { return Ok(()) };
    let r = close_all(vec![target], force, grace(&s)).await?.pop().unwrap_or(Ok(()));
    if r.is_err() {
        s.tracker.clear_closing(&id);
    }
    r
}

pub(crate) async fn close_timed(
    app: &AppHandle,
    id: &str,
    message: impl FnOnce(String) -> String + Send,
    detail: &str,
) -> Result<()> {
    let s = app.state::<App>();
    let Some(i) = s.tracker.get(id) else { return Ok(()) };
    s.tracker.end_relaunch(id);
    let Some(target) = s.tracker.mark_closing(id) else { return Ok(()) };
    let r = close_all(vec![target], false, grace(&s)).await?.pop().unwrap_or(Ok(()));
    if r.is_err() {
        s.tracker.clear_closing(id);
    } else {
        let streamer = s.db.settings().is_ok_and(|v| v.streamer_mode);
        let name = s.db.account(i.account_id).map_or_else(|_| tr!("An account"), |a| bulk::shown_name(&a, streamer));
        notice(app, false, message(name));
        crate::activity::record(app, Some(i.account_id), Some(id), ActivityKind::Closed, Some(detail));
    }
    instances_changed(app);
    r
}

#[tauri::command]
pub async fn instance_move(
    app: AppHandle,
    s: State<'_, App>,
    id: String,
    target: LaunchTarget,
    fps_cap: Option<u32>,
) -> Result<LaunchInfo> {
    move_client(&app, &s, &id, target, fps_cap)
        .await?
        .ok_or_else(|| AppError::Invalid(tr!("This account is already in that server.")))
}

pub(crate) async fn move_client(
    app: &AppHandle,
    s: &App,
    id: &str,
    target: LaunchTarget,
    fps_cap: Option<u32>,
) -> Result<Option<LaunchInfo>> {
    let fps_cap = launch_fps(fps_cap)?;
    let _single = s.bulk.begin_single_launch()?;
    let kills = s.bulk.kills();
    let inst = s.tracker.get(id).ok_or(AppError::NotFound)?;
    if let Some(why) = crate::network::blocked(s) {
        return Err(AppError::Wait(why));
    }
    let Some(target) = hop_target(s, &inst, target).await? else { return Ok(None) };
    if let Some(why) = crate::launcher::update::update_hold(s, 1).await {
        return Err(AppError::Wait(why));
    }
    crate::launcher::launch_check(s, inst.account_id, &target).await?;
    s.tracker.end_relaunch(id);
    if let Some(pid) = s.tracker.mark_closing(id) {
        if let Err(e) = close_all(vec![pid], false, grace(s)).await?.pop().unwrap_or(Ok(())) {
            s.tracker.clear_closing(id);
            return Err(e);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while s.tracker.get(id).is_some_and(|i| i.state != InstanceState::Exited) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    if s.bulk.kills() != kills {
        return Err(AppError::Invalid(tr!("Launch cancelled by Stop all.")));
    }
    log::info!("moving account {} from instance {id}", inst.account_id);
    let (info, _) =
        launch_tracked(app, s, inst.account_id, target, None, fps_cap.or(inst.fps_cap), false, None).await?;
    Ok(Some(info))
}

pub(super) fn already_in(join: &crate::launcher::Join, job: &str) -> bool {
    matches!(join, crate::launcher::Join::Job { job_id, .. } if job_id.eq_ignore_ascii_case(job))
}

async fn hop_target(s: &App, inst: &Instance, target: LaunchTarget) -> Result<Option<LaunchTarget>> {
    let (Some(place), Some(job)) = (inst.place_id, inst.job_id.as_deref()) else { return Ok(Some(target)) };
    let cookie = crate::launcher::account_cookie(s, inst.account_id)?;
    let (join, _) = crate::launcher::resolve(&s.api, inst.account_id, &cookie, &target).await?;
    match join {
        join if already_in(&join, job) => Ok(None),
        crate::launcher::Join::Game { place_id, launch_data: None } if place_id == place => {
            let servers =
                bulk::server_page(&s.api, inst.account_id, &cookie, place, crate::model::ServerOrder::OccupancyAsc)
                    .await?;
            let other = bulk::emptiest(&servers, 1, &[job.to_owned()]);
            Ok(Some(other.map_or(target, |s| LaunchTarget::Server { place_id, job_id: s.id })))
        }
        _ => Ok(Some(target)),
    }
}

fn grace(s: &App) -> Duration {
    Duration::from_secs(u64::from(
        s.db.settings()
            .inspect_err(|e| log::debug!("could not read settings, close grace 5 s: {e}"))
            .map_or(5, |v| v.close_grace_s),
    ))
}

async fn close_all(targets: Vec<(u32, Option<u64>)>, force: bool, grace: Duration) -> Result<Vec<Result<()>>> {
    blocking(move || {
        std::thread::scope(|sc| {
            let jobs: Vec<_> = targets
                .into_iter()
                .map(|(pid, t0)| sc.spawn(move || crate::instances::process::close(pid, t0, force, grace)))
                .collect();
            jobs.into_iter()
                .map(|j| j.join().unwrap_or_else(|_| Err(AppError::Internal("close panicked".into()))))
                .collect()
        })
    })
    .await
}

pub(crate) async fn close_idle_tray_copies(s: &App) {
    let copies: Vec<_> = crate::instances::process::idle_tray_copies()
        .into_iter()
        .filter(|p| !s.tracker.follows(p.pid))
        .map(|p| (p.pid, Some(p.start_time)))
        .collect();
    if copies.is_empty() {
        return;
    }
    log::info!("closing {} idle Roblox tray process(es)", copies.len());
    match close_all(copies, true, Duration::ZERO).await {
        Ok(results) => results
            .into_iter()
            .filter_map(|r| r.err())
            .for_each(|e| log::warn!("could not close Roblox's tray process: {e}")),
        Err(e) => log::warn!("could not close Roblox's tray processes: {e}"),
    }
}

pub(crate) async fn close_started(s: &App, id: &str) {
    let Some(target) = s.tracker.mark_closing(id) else { return };
    match close_all(vec![target], true, Duration::ZERO).await {
        Ok(results) => results
            .into_iter()
            .filter_map(|r| r.err())
            .for_each(|e| log::warn!("could not close instance {id}, started while everything was closed: {e}")),
        Err(e) => log::warn!("could not close instance {id}, started while everything was closed: {e}"),
    }
}

pub(crate) async fn close_late(s: &App, account_id: i64, pid: u32) {
    let started = s
        .tracker
        .list()
        .into_iter()
        .find(|i| i.account_id == account_id && i.pid == pid && i.state != InstanceState::Exited);
    if let Some(i) = started {
        close_started(s, &i.id).await;
    }
}

const TRAY_COPY_CHECKS: usize = 15;
const TRAY_COPY_GAP: Duration = Duration::from_secs(1);

pub(crate) fn sweep_tray_copies(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for _ in 0..TRAY_COPY_CHECKS {
            tokio::time::sleep(TRAY_COPY_GAP).await;
            close_idle_tray_copies(&app.state::<App>()).await;
        }
    });
}

#[tauri::command]
pub async fn instances_close_all(s: State<'_, App>) -> Result<()> {
    close_for_user(&s).await
}

pub(crate) async fn close_for_user(s: &App) -> Result<()> {
    crate::timetable::stop_run();
    close_running(s).await
}

pub(crate) async fn close_running(s: &App) -> Result<()> {
    s.tracker.cancel_relaunches();
    let running: Vec<Instance> = s.tracker.list().into_iter().filter(|i| i.state != InstanceState::Exited).collect();
    let (ids, targets): (Vec<String>, Vec<_>) =
        running.into_iter().filter_map(|i| Some((i.id.clone(), s.tracker.mark_closing(&i.id)?))).unzip();
    for (id, r) in ids.iter().zip(close_all(targets, false, grace(s)).await?) {
        if let Err(e) = r {
            log::warn!("could not close Roblox client of instance {id}: {e}");
            s.tracker.clear_closing(id);
        }
    }
    Ok(())
}

#[tauri::command]
pub fn instance_stop_relaunch(app: AppHandle, s: State<'_, App>, id: String) {
    s.tracker.end_relaunch(&id);
    rejoin::retry_now();
    instances_changed(&app);
}

#[tauri::command]
pub fn instances_retry_relaunch() {
    rejoin::retry_now();
}

#[tauri::command]
pub fn relaunch_outage() -> Option<i64> {
    rejoin::outage_since()
}

#[tauri::command]
pub fn instances_clear_ended(app: AppHandle, s: State<'_, App>) {
    s.tracker.clear_ended();
    instances_changed(&app);
}

#[tauri::command]
pub async fn multi_instance_status(app: AppHandle) -> Result<MultiInstanceStatus> {
    blocking(move || {
        let s = app.state::<App>();
        let v = s.db.settings()?;
        retake_multi(&s, &v);
        Ok(s.multi.status(v.multi_instance, v.protect_shared_login))
    })
    .await?
}

pub(crate) fn retake_multi(s: &App, v: &Settings) {
    if v.multi_instance && !s.multi.is_active() && s.multi.enable().is_ok() {
        protect_running(s, v);
    }
}

pub(super) fn protect_running(s: &App, v: &Settings) {
    if v.protect_shared_login && (s.multi.in_flight() || s.tracker.any_running() || s.multi.has_survivors()) {
        s.multi.lock_shared();
    }
}

#[tauri::command]
pub async fn multi_instance_set(app: AppHandle, enabled: bool) -> Result<MultiInstanceStatus> {
    blocking(move || {
        let s = app.state::<App>();
        let change = s.db.settings_change();
        let mut v = s.db.settings()?;
        v.multi_instance = enabled;
        s.db.save_settings(&v)?;
        drop(change);
        if enabled {
            s.multi.clear_holders_cache();
            match s.multi.enable() {
                Ok(()) => protect_running(&s, &v),
                Err(e) => log::info!("multi-instance not active yet: {e}"),
            }
        } else {
            s.multi.disable();
        }
        Ok(s.multi.status(v.multi_instance, v.protect_shared_login))
    })
    .await?
}

#[tauri::command]
pub async fn multi_instance_take_over(app: AppHandle) -> Result<MultiInstanceStatus> {
    blocking(move || {
        let s = app.state::<App>();
        let v = s.db.settings()?;
        if !v.multi_instance {
            return Err(AppError::Invalid(tr!("Turn on multi-instance first.")));
        }
        s.multi.take_over()?;
        protect_running(&s, &v);
        follow_outside(&app, &s);
        Ok(s.multi.status(v.multi_instance, v.protect_shared_login))
    })
    .await?
}

fn follow_outside(app: &AppHandle, s: &App) {
    use crate::instances::{LOG_SKEW_SECS, logwatch, process};
    let (Some(dir), Ok(accounts)) = (logwatch::logs_dir(), s.db.accounts()) else { return };
    let (mut followed, mut left) = (0, 0);
    for p in process::roblox_processes().into_iter().filter(|p| !s.tracker.follows(p.pid)) {
        let mut facts = logwatch::LogFacts::default();
        let read = logwatch::log_started_at(&dir, p.start_time, LOG_SKEW_SECS)
            .and_then(|log| logwatch::read_new(&log, 0, &mut facts, |_, _| {}).ok().map(|offset| (log, offset)));
        let account = facts.user_id.and_then(|u| accounts.iter().find(|a| a.user_id == u));
        let found = read.is_some();
        let (Some((log, offset)), Some(account), Some(place_id)) = (read, account, facts.place_id) else {
            let (joined, known) = (facts.user_id.is_some(), account.is_some());
            log::info!(
                "take-over: client {} not followed (log found: {found}, in a game: {joined}, RoALT's account: {known})",
                p.pid
            );
            left += 1;
            continue;
        };
        let info = LaunchInfo {
            account_id: account.id,
            pid: p.pid,
            browser_tracker_id: facts.browser_tracker_id.unwrap_or(0),
            place_id: Some(place_id),
            started_at: i64::try_from(p.start_time * 1000).unwrap_or(0),
            via_bootstrapper: false,
            warning: None,
            fps_cap: None,
            fps_in_force: None,
            fps_source: Default::default(),
            pid_start: Some(p.start_time),
            universe_id: None,
            gpu: crate::instances::process::exe_path(p.pid).as_deref().and_then(crate::mods::lanes::of),
        };
        let inst = track(s, &info, LaunchTarget::Place { place_id, launch_data: None }, true);
        s.tracker.bind_log(&inst.id, log, offset, facts);
        s.multi.adopt(&[(p.pid, p.start_time)]);
        log::info!("take-over: client {} is account {}'s: followed as instance {}", p.pid, account.id, inst.id);
        followed += 1;
    }
    if followed > 0 {
        instances_changed(app);
    }
    if left > 0 {
        notice(
            app,
            false,
            tr!(
                "A Roblox client that isn't in a game yet, or plays a Roblox user RoALT doesn't have, isn't shown in Overview."
            ),
        );
    }
}

#[tauri::command]
pub async fn roblox_close_all(s: State<'_, App>) -> Result<MultiInstanceStatus> {
    crate::timetable::stop_run();
    close_roblox(&s, false, false).await
}

#[tauri::command]
pub async fn panic_kill(s: State<'_, App>) -> Result<MultiInstanceStatus> {
    kill_all(&s).await
}

pub(crate) async fn kill_all(s: &App) -> Result<MultiInstanceStatus> {
    log::info!("kill all Roblox");
    aerozine::dismiss();
    s.bulk.kill();
    s.tracker.mark_all_closing();
    for r in close_all(s.tracker.bootstrappers(), true, Duration::ZERO).await? {
        if let Err(e) = r {
            log::warn!("could not close a bootstrapper: {e}");
        }
    }
    close_roblox(s, true, true).await
}

async fn close_roblox(s: &App, force: bool, keep_closing: bool) -> Result<MultiInstanceStatus> {
    s.tracker.cancel_relaunches();
    for i in s.tracker.list() {
        s.tracker.mark_closing(&i.id);
    }
    let procs = crate::instances::process::roblox_processes();
    let targets = procs.iter().map(|p| (p.pid, Some(p.start_time))).collect();
    for (p, r) in procs.iter().zip(close_all(targets, force, grace(s)).await?) {
        if let Err(e) = r {
            log::warn!("could not close Roblox process {}: {e}", p.pid);
            for i in
                s.tracker.list().iter().filter(|i| !keep_closing && i.pid == p.pid && i.state != InstanceState::Exited)
            {
                s.tracker.clear_closing(&i.id);
            }
        }
    }
    let v = s.db.settings()?;
    s.multi.clear_holders_cache();
    retake_multi(s, &v);
    if v.multi_instance && !s.multi.is_active() {
        let helpers = s.multi.roblox_helper_holders();
        if !helpers.is_empty() {
            for ((pid, _), r) in helpers.iter().zip(close_all(helpers.clone(), force, grace(s)).await?) {
                if let Err(e) = r {
                    log::warn!("could not close Roblox helper process {pid}: {e}");
                }
            }
            s.multi.clear_holders_cache();
            retake_multi(s, &v);
        }
    }
    Ok(s.multi.status(v.multi_instance, v.protect_shared_login))
}
