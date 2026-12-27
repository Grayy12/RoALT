use std::path::Path;
use std::time::Instant;

use tauri::{AppHandle, Emitter, Manager, State};

use super::instances::{close_idle_tray_copies, close_started, retake_multi};
use super::sign_in::record_cookie_error;
use super::{blocking, check_fps, instances_changed, now_ms};
use crate::App;
use crate::error::{AppError, Result};
use crate::launcher::bulk;
use crate::launcher::update;
use crate::model::*;

#[tauri::command]
pub fn target_parse(input: String) -> ParsedInput {
    crate::launcher::target::parse(&input)
}

static PENDING_LINK: std::sync::Mutex<Option<LaunchTarget>> = std::sync::Mutex::new(None);

pub fn open_link(app: &AppHandle, args: impl IntoIterator<Item = String>) -> bool {
    let args: Vec<String> = args.into_iter().collect();
    if let Some(v) = crate::shortcuts::verb(&args) {
        return crate::shortcuts::run(app, v);
    }
    for arg in args {
        let scheme = arg.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
        match scheme.as_deref() {
            Some("roblox-player") => {
                pass_to_roblox(&arg);
                return false;
            }
            Some("roalt") if crate::qa::is_callback(&arg) && arg.len() <= 4096 => {
                crate::qa::callback(app, &arg);
                return true;
            }
            Some(scheme @ ("roalt" | "roblox")) if arg.len() <= 2048 => {
                match crate::launcher::target::parse(&arg) {
                    ParsedInput::Target { target: t }
                        if scheme == "roblox"
                            || matches!(t, LaunchTarget::Place { .. } | LaunchTarget::Server { .. }) =>
                    {
                        *PENDING_LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
                        let _ = app.emit("app://open-link", ());
                    }
                    _ => log::info!("ignored a {scheme}: link that names no game or server"),
                }
                return true;
            }
            _ => {}
        }
    }
    true
}

fn pass_to_roblox(link: &str) {
    #[cfg(windows)]
    if let Some(exe) = crate::launcher::client::roblox_own() {
        match std::process::Command::new(&exe).arg(link).spawn() {
            Ok(_) => log::info!("a Roblox link went on to Roblox's own launcher"),
            Err(e) => log::warn!("a Roblox link couldn't go on to Roblox's own launcher: {e}"),
        }
        return;
    }
    let _ = link;
    log::info!("ignored a roblox-player: link: Roblox's own launcher opens those");
}

#[tauri::command]
pub fn take_pending_link() -> Option<LaunchTarget> {
    PENDING_LINK.lock().unwrap_or_else(|e| e.into_inner()).take()
}

#[tauri::command]
pub async fn user_lookup(s: State<'_, App>, name: String) -> Result<UserRef> {
    let name = name.trim().trim_start_matches('@').to_owned();
    if name.is_empty() {
        return Err(AppError::Invalid(tr!("Type a Roblox username.")));
    }
    let found = s.api.users_by_name(std::slice::from_ref(&name)).await?;
    let u = found
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Invalid(tr!("No Roblox user is called \"{name}\".", name = name)))?;
    Ok(UserRef { user_id: u.id, username: u.name, display_name: u.display_name })
}

#[tauri::command]
pub async fn launch(
    app: AppHandle,
    s: State<'_, App>,
    account_id: i64,
    target: LaunchTarget,
    fps_cap: Option<u32>,
) -> Result<LaunchInfo> {
    let fps_cap = launch_fps(fps_cap)?;
    let _single = s.bulk.begin_single_launch()?;
    Ok(launch_tracked(&app, &s, account_id, target, None, fps_cap, true, None).await?.0)
}

pub(crate) fn track(s: &App, info: &LaunchInfo, target: LaunchTarget, played: bool) -> Instance {
    let instance = if played { s.tracker.register_played(info, target) } else { s.tracker.register(info, target) };
    if let Some(p) = s.db.effective(info.account_id).ok().and_then(|a| a.client_limits) {
        s.tracker.set_limits(&instance.id, p.limits);
        s.tracker.set_anti_afk(&instance.id, p.anti_afk);
    }
    instance
}

pub(crate) fn installing() -> String {
    tr!("Roblox is being installed. Launch again once it is done.")
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn launch_tracked(
    app: &AppHandle,
    s: &App,
    account_id: i64,
    target: LaunchTarget,
    delay_ms: Option<u32>,
    fps_cap: Option<u32>,
    hold: bool,
    ramp: Option<&crate::instances::tuner::RampLaunch>,
) -> Result<(LaunchInfo, Instance)> {
    let kills = s.bulk.kills();
    let killed = || AppError::Invalid(tr!("Launch cancelled by Stop all."));
    let Some(_claim) = s.tracker.claim(account_id) else {
        let streamer = s.db.settings().is_ok_and(|v| v.streamer_mode);
        let name = s.db.account(account_id).map(|a| bulk::shown_name(&a, streamer)).ok().filter(|n| !n.is_empty());
        let name = name.unwrap_or_else(|| tr!("This account"));
        return Err(AppError::Busy(tr!("{name} is already running. Close its client first.", name = name)));
    };
    if let Some(why) = crate::network::blocked(s) {
        return Err(AppError::Wait(why));
    }
    if s.bulk.measuring() && ramp.is_none() {
        s.tuner.outside_launch();
    }
    let _busy = s.bulk.begin_launch();
    if s.update.installing() {
        return Err(AppError::Wait(installing()));
    }
    if hold {
        if let Some(why) = update::update_hold(s, 0).await {
            return Err(AppError::Wait(why));
        }
        update::publish(app);
    }
    if hold && let Some(why) = no_room(s, account_id) {
        return Err(AppError::Wait(why));
    }
    let v = s.db.settings()?;
    let gap = s.bulk.launch_gap(delay_ms.unwrap_or(v.launch_delay_ms), Instant::now());
    let (wait, slot) = s.bulk.cooldown(gap);
    if !wait.is_zero() {
        log::debug!("launch of account {account_id} waits {wait:?} (launch gap {gap:?})");
    }
    tokio::time::sleep(wait).await;
    if s.bulk.kills() != kills {
        s.bulk.release(slot);
        return Err(killed());
    }
    close_idle_tray_copies(s).await;
    retake_multi(s, &v);
    let launching = s.multi.launching(v.multi_instance && v.protect_shared_login);
    let (card, since) = (crate::launcher::card::show(app, &v, account_id, &target), std::time::SystemTime::now());
    let screen = crate::instances::layout_area(app, &v.launch_monitor);
    log::info!(
        "launch for account {account_id}: picked monitor {:?}, windows go to the work area {screen:?}",
        v.launch_monitor
    );
    let info = match crate::launcher::launch(s, account_id, &target, fps_cap, ramp.and_then(|r| r.pick())).await {
        Ok(info) => {
            #[cfg(windows)]
            if let Some(area) = screen.filter(|_| crate::instances::places::place_for(s, &v, account_id).is_none()) {
                crate::instances::window::open_on(info.pid, area);
            }
            info
        }
        Err(e) => {
            log::warn!("launch failed for account {account_id}: {e}");
            crate::launcher::card::failed(s, card.as_ref(), &e);
            s.bulk.release(slot);
            if e.is_forbidden() {
                s.bulk.refused();
                crate::activity::record(app, Some(account_id), None, ActivityKind::Refused, Some("403"));
            } else if matches!(e, AppError::Challenge | AppError::RateLimited(_)) {
                s.bulk.refused();
            }
            record_cookie_error(app, s, account_id, &e)?;
            return Err(e);
        }
    };
    let instance = track(s, &info, target.clone(), false);
    drop(launching);
    instances_changed(app);
    if s.bulk.kills() != kills {
        if let Some(card) = &card {
            let _ = card.send(aerozine::model::LaunchEvent::Dismiss);
        }
        close_started(s, &instance.id).await;
        return Err(killed());
    }
    crate::launcher::card::follow(app, card, &info, &target, since);
    Ok((info, instance))
}

pub(crate) fn no_room(s: &App, account_id: i64) -> Option<String> {
    let p = crate::instances::metrics::pressure()?;
    let private: Vec<f64> =
        tokio::task::block_in_place(|| s.metrics.sample(&s.tracker.clients())).iter().map(|c| c.private_mb).collect();
    let cost = crate::performance::client_cost(&private);
    if crate::performance::room_for_one(&p, cost) || crate::instances::limits::played(s).contains(&account_id) {
        return None;
    }
    let pct = p.commit_mb * 100 / p.limit_mb;
    log::info!(
        "launch of account {account_id} waits for room: commit {} of {} MB, {} MB free, a client needs about {cost:.0} MB",
        p.commit_mb,
        p.limit_mb,
        p.avail_mb
    );
    Some(tr!(
        "Waiting for room: this PC's memory is {pct}% committed and one more client needs about {gb} GB. Close a client or give Windows a bigger page file.",
        pct = pct,
        gb = format!("{:.1}", cost / 1024.0)
    ))
}

#[tauri::command]
pub async fn roblox_client(app: AppHandle) -> Result<RobloxClient> {
    blocking(move || {
        #[cfg(windows)]
        crate::launcher::bootstrappers::rescan();
        update::publish(&app)
    })
    .await
}

#[tauri::command]
pub async fn roblox_install(app: AppHandle) -> Result<RobloxClient> {
    update::install(&app).await
}

#[tauri::command(async)]
pub fn bulk_launch(app: AppHandle, request: BulkRequest) -> Result<String> {
    bulk::start(app, request)
}

#[tauri::command]
pub fn bulk_cancel(s: State<'_, App>, batch_id: String) -> Result<()> {
    s.bulk.cancel(&batch_id)
}

#[tauri::command]
pub fn bulk_current(s: State<'_, App>) -> Option<BulkProgress> {
    s.bulk.current()
}

#[tauri::command(async)]
pub fn mods_list(s: State<'_, App>) -> Result<crate::mods::library::ModsList> {
    Ok(crate::mods::library::ModsList { mods: crate::mods::library::list(&s.db)?, last: crate::mods::runtime::last() })
}

#[tauri::command]
pub async fn mods_import(app: AppHandle, path: String) -> Result<crate::mods::library::ModImported> {
    blocking(move || crate::mods::library::import(&app.state::<App>().db, Path::new(&path), now_ms())).await?
}

#[tauri::command]
pub async fn mods_export(id: String, path: String) -> Result<()> {
    blocking(move || crate::mods::library::export(&id, Path::new(&path))).await?
}

#[tauri::command(async)]
pub fn mods_export_name(id: String) -> Result<String> {
    crate::mods::library::export_name(&id)
}

#[tauri::command(async)]
pub fn mods_remove(s: State<'_, App>, id: String) -> Result<()> {
    crate::mods::library::remove(&s.db, &id)
}

#[tauri::command(async)]
pub fn mods_set_on(s: State<'_, App>, id: String, on: bool) -> Result<()> {
    crate::mods::library::set_on(&s.db, &id, on)
}

#[tauri::command(async)]
pub fn mods_reorder(s: State<'_, App>, ids: Vec<String>) -> Result<()> {
    if ids.len() > 1000 {
        return Err(AppError::Internal("too many ids".into()));
    }
    crate::mods::library::reorder(&s.db, &ids)
}

pub(crate) fn launch_fps(f: Option<u32>) -> Result<Option<u32>> {
    let f = f.filter(|&f| f != 0);
    if let Some(f) = f {
        check_fps(f)?;
    }
    Ok(f)
}
