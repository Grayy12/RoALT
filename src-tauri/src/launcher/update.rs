#[cfg(test)]
mod tests;

#[cfg(any(windows, target_os = "macos"))]
use std::fs::File;
#[cfg(any(windows, target_os = "macos"))]
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(any(windows, target_os = "macos"))]
use std::process::Command;
#[cfg(windows)]
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

#[cfg(any(windows, target_os = "macos"))]
use super::authenticode;
use super::client;
use crate::App;
#[cfg(not(target_os = "linux"))]
use crate::commands::blocking;
use crate::commands::{lock, now_secs};
use crate::error::{AppError, Result};
use crate::model::{ActivityKind, InstallProgress, Instance, InstanceState, LaunchTarget, RobloxClient, WindowLayout};
use crate::one_at_a_time::OneAtATime;
#[cfg(not(target_os = "linux"))]
use crate::roblox_api::endpoints;

pub const CLIENT_EVENT: &str = "roblox://client";
pub const INSTALL_EVENT: &str = "roblox://install";
const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
const LIVE_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
#[cfg(windows)]
const MAX_INSTALLER: u64 = 50_000_000;
#[cfg(not(windows))]
const MAX_INSTALLER: u64 = 250_000_000;
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
fn managed_by(name: Option<String>) -> String {
    match name {
        Some(name) => {
            tr!("{name} manages this Roblox install and keeps it up to date; RoALT leaves it alone.", name = name)
        }
        None => tr!(
            "A bootstrapper (e.g. Bloxstrap) manages this Roblox install and keeps it up to date; RoALT leaves it alone."
        ),
    }
}

fn manager_of(exe: &client::ClientExe) -> Option<String> {
    #[cfg(windows)]
    return client::managed_by_bootstrapper(exe).then(|| super::bootstrappers::manager_of(&exe.path)).flatten();
    #[cfg(not(windows))]
    {
        let _ = exe;
        None
    }
}

#[derive(Default)]
pub struct Updater {
    latest: Mutex<Option<String>>,
    latest_at: Mutex<Option<Instant>>,
    sent: Mutex<Option<RobloxClient>>,
    installing: AtomicBool,
    auto_tried: Mutex<Option<String>>,
    probes: Mutex<Vec<(u32, u64, String, u64)>>,
    not_here: Mutex<Option<(String, u64)>>,
    fleet: AtomicBool,
    fleet_tried: Mutex<Option<String>>,
}

const NOT_HERE_FOR: u64 = 30 * 60;

impl Updater {
    pub fn new() -> Self {
        Self::default()
    }

    fn set_latest(&self, v: String) {
        *lock(&self.latest) = Some(v);
        *lock(&self.latest_at) = Some(Instant::now());
    }

    fn fresh_latest(&self) -> Option<String> {
        let fresh = lock(&self.latest_at).is_some_and(|at| at.elapsed() < LIVE_CACHE_TTL);
        fresh.then(|| lock(&self.latest).clone()).flatten()
    }

    fn not_here(&self, live: &str) -> bool {
        lock(&self.not_here).as_ref().is_some_and(|(v, at)| v == live && now_secs().saturating_sub(*at) < NOT_HERE_FOR)
    }

    pub fn installing(&self) -> bool {
        self.installing.load(Ordering::SeqCst)
    }

    fn begin(&self) -> Result<OneAtATime<'_>> {
        OneAtATime::start(&self.installing).ok_or_else(|| AppError::Invalid(tr!("Roblox is already being installed.")))
    }

    pub fn restarting_fleet(&self) -> bool {
        self.fleet.load(Ordering::SeqCst)
    }

    pub fn fleet_tried(&self, latest: Option<&str>) -> bool {
        lock(&self.fleet_tried).as_deref() == latest
    }
}

pub fn is_version(s: &str) -> bool {
    s.strip_prefix("version-")
        .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

pub fn is_live_version(s: &str) -> bool {
    if cfg!(target_os = "macos") {
        s.len() <= 40
            && s.split('.').count() == 4
            && s.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    } else {
        is_version(s)
    }
}

pub fn installed_version(exe: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        let dir = exe.parent()?;
        if !dir.parent()?.file_name()?.eq_ignore_ascii_case("Versions") {
            return None;
        }
        let name = dir.file_name()?.to_str()?.to_ascii_lowercase();
        is_version(&name).then_some(name)
    }
    #[cfg(target_os = "macos")]
    {
        client::bundle_version(exe)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = exe;
        None
    }
}

pub fn outdated(version: Option<&str>, latest: Option<&str>) -> bool {
    matches!((version, latest), (Some(v), Some(l)) if v != l)
}

pub fn may_auto_update(enabled: bool, c: &RobloxClient, clients_running: usize, busy: bool) -> bool {
    enabled && c.outdated && c.path.is_some() && !c.bootstrapper && clients_running == 0 && !busy
}

#[allow(clippy::too_many_arguments)]
pub fn may_restart_fleet(
    enabled: bool,
    c: &RobloxClient,
    tracked_live: usize,
    roblox_running: usize,
    loading: usize,
    away: bool,
    busy: bool,
    tried: bool,
) -> bool {
    enabled
        && c.path.is_some()
        && !c.bootstrapper
        && tracked_live > 0
        && tracked_live == roblox_running
        && loading == 0
        && away
        && !busy
        && !tried
}

fn fleet_plan(list: &[Instance]) -> Vec<(i64, LaunchTarget, Option<u32>)> {
    let mut plan: Vec<&Instance> = Vec::new();
    for i in list.iter().filter(|i| i.state != InstanceState::Exited) {
        match plan.iter_mut().find(|p| p.account_id == i.account_id) {
            Some(p) if p.started_at < i.started_at => *p = i,
            Some(_) => {}
            None => plan.push(i),
        }
    }
    plan.into_iter().map(|i| (i.account_id, i.return_target(), i.fps_cap)).collect()
}

pub async fn restart_fleet(app: AppHandle) {
    let s = app.state::<App>();
    let Some(_restarting) = OneAtATime::start(&s.update.fleet) else { return };
    let latest = lock(&s.update.latest).clone();
    lock(&s.update.fleet_tried).clone_from(&latest);
    let kills = s.bulk.kills();
    let plan = fleet_plan(&s.tracker.list());
    log::info!("restarting {} client(s) for Roblox's update to {latest:?}", plan.len());
    crate::commands::notice(
        &app,
        false,
        tr!("Roblox has an update: closing every client, updating Roblox and starting them again."),
    );
    if let Err(e) = crate::commands::instances::close_running(&s).await {
        log::warn!("fleet restart: could not close the clients: {e}");
    }
    crate::commands::instances::close_idle_tray_copies(&s).await;
    let closed_by = Instant::now() + Duration::from_secs(30);
    while !crate::instances::process::roblox_processes().is_empty() && Instant::now() < closed_by {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let installed = install(&app).await;
    if let Err(e) = &installed {
        crate::commands::notice(&app, true, tr!("Roblox couldn't be updated: {why}", why = e.message()));
    }
    let laid_out = s.db.settings().is_ok_and(|v| v.window_layout != WindowLayout::Off);
    if laid_out {
        s.tracker.reserve_slots(&plan.iter().map(|p| p.0).collect::<Vec<_>>(), true);
    }
    let mut started = 0;
    for (account_id, target, fps_cap) in &plan {
        if s.bulk.kills() != kills {
            break;
        }
        match crate::commands::launching::launch_tracked(
            &app,
            &s,
            *account_id,
            target.clone(),
            None,
            *fps_cap,
            false,
            None,
        )
        .await
        {
            Ok(_) => started += 1,
            Err(e) => log::warn!("fleet restart: account {account_id} not started: {e}"),
        }
    }
    if laid_out {
        crate::instances::layout_batch_done(&app);
    }
    crate::commands::instances_changed(&app);
    let version = installed.ok().and_then(|c| c.version);
    crate::activity::record(&app, None, None, ActivityKind::FleetUpdated, Some(&format!("{started}/{}", plan.len())));
    crate::discord::notify(&app, &[], crate::discord::Event::FleetUpdated { version, started, total: plan.len() });
}

pub fn installer_url(version: &str) -> Option<String> {
    #[cfg(windows)]
    {
        is_version(version).then(|| format!("{}{version}-RobloxPlayerInstaller.exe", endpoints::SETUP))
    }
    #[cfg(target_os = "macos")]
    {
        let sub = if cfg!(target_arch = "aarch64") { "mac/arm64/" } else { "mac/" };
        is_version(version).then(|| format!("{}{sub}{version}-RobloxPlayer.zip", endpoints::SETUP))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = version;
        None
    }
}

fn bootstrapper_would_close(installed: Option<&str>, live: &[Option<&str>], running: usize) -> bool {
    let mut known = live.iter().flatten().peekable();
    running > 0 && known.peek().is_some() && known.all(|l| outdated(installed, Some(l)))
}

async fn channel_version(s: &App) -> Option<String> {
    let channel = client::channel()?;
    s.api
        .client_version_on(&channel)
        .await
        .inspect_err(|e| log::info!("bootstrapper check: version of channel {channel} unknown: {e}"))
        .ok()
}

pub async fn update_hold(s: &App, closing: usize) -> Option<String> {
    let exe = client::find().ok()?;
    let running = crate::instances::process::roblox_processes().len().saturating_sub(closing);
    if running == 0 {
        return None;
    }
    if let Some(installed) = client::bootstrapper_version(&exe) {
        let (production, channel) = (production_version(s).await, channel_version(s).await);
        if !bootstrapper_would_close(Some(&installed), &[production.as_deref(), channel.as_deref()], running) {
            return None;
        }
        log::info!(
            "launch held: the bootstrapper has {installed}, Roblox's live is {production:?} (production) and {channel:?} (channel {:?}), {running} client(s) running",
            client::channel()
        );
        return Some(tr!(
            "Roblox has an update, and your bootstrapper (e.g. Bloxstrap) would close every running client to install it. Close your clients first, then launch."
        ));
    }
    if client::managed_by_bootstrapper(&exe) {
        return None;
    }
    let live = production_version(s).await?;
    if client::installed_build(&live).is_some() || not_here(s, &live) {
        return None;
    }
    Some(tr!(
        "Roblox has an update, and installing it would close every running client. Close your clients first, then launch."
    ))
}

pub fn note_started(s: &App, exe: &client::ClientExe, production: bool, pid: u32, started: u64) {
    let Some(live) = lock(&s.update.latest).clone() else { return };
    if !production || exe.bootstrapper || pid == 0 || client::installed_build(&live).is_some() {
        return;
    }
    let mut probes = lock(&s.update.probes);
    probes.retain(|(p, t, _, _)| crate::instances::process::start_time(*p) == Some(*t));
    probes.push((pid, started, live, now_secs()));
}

fn not_here(s: &App, live: &str) -> bool {
    if s.update.not_here(live) {
        return true;
    }
    if crate::instances::process::installer_running() || !not_rolled_out(live, &probe_results(s)) {
        return false;
    }
    log::info!(
        "Roblox lists {live} as live, but a client RoALT started asking for it got into a game on an older build: not rolled out to this PC yet, launches go on"
    );
    *lock(&s.update.not_here) = Some((live.to_owned(), now_secs()));
    true
}

fn probe_results(s: &App) -> Vec<(String, Option<String>, bool)> {
    let probes = lock(&s.update.probes).clone();
    let list = s.tracker.list();
    let now = now_secs();
    probes
        .into_iter()
        .filter(|(pid, t, _, noted)| {
            now.saturating_sub(*noted) < NOT_HERE_FOR && crate::instances::process::start_time(*pid) == Some(*t)
        })
        .map(|(pid, _, asked, _)| {
            let now = crate::instances::process::exe_path(pid).and_then(|e| installed_version(&e));
            let in_game = list.iter().any(|i| i.pid == pid && i.state == crate::model::InstanceState::InGame);
            (asked, now, in_game)
        })
        .collect()
}

fn not_rolled_out(live: &str, probes: &[(String, Option<String>, bool)]) -> bool {
    probes.iter().any(|(asked, now, in_game)| asked == live && *in_game && now.as_deref().is_some_and(|v| v != live))
}

async fn production_version(s: &App) -> Option<String> {
    if let Some(cached) = s.update.fresh_latest() {
        return Some(cached);
    }
    match s.api.client_version().await {
        Ok(v) => {
            s.update.set_latest(v.clone());
            Some(v)
        }
        Err(e) => {
            log::info!("launch: Roblox version check failed, using the last one known: {e}");
            lock(&s.update.latest).clone()
        }
    }
}

pub async fn launch_client(s: &App) -> Result<(client::ClientExe, bool, bool)> {
    let exe = client::find()?;
    let managed = client::managed_by_bootstrapper(&exe);
    let live = if managed { None } else { production_version(s).await };
    let chosen = launch_choice(exe, managed, live.as_deref(), client::installed_build);
    log::info!(
        "launching {} (production: {}, bootstrapper manages this install: {managed}, Roblox's live version: {live:?}, channel: {:?}, roblox-player handler: {:?})",
        chosen.0.path.display(),
        chosen.1,
        client::channel(),
        client::handler(),
    );
    let updates = chosen.1 && live.as_deref().is_some_and(|v| client::installed_build(v).is_none());
    if updates {
        log::warn!(
            "Roblox's live version isn't installed: the updated client won't have this launch's graphics flags, which go in the old version's folder"
        );
    }
    Ok((chosen.0, chosen.1, updates))
}

fn launch_choice(
    exe: client::ClientExe,
    managed: bool,
    live: Option<&str>,
    installed: impl FnOnce(&str) -> Option<PathBuf>,
) -> (client::ClientExe, bool) {
    let Some(live) = live.filter(|_| !managed) else { return (exe, false) };
    match installed(live) {
        Some(path) => (client::ClientExe { path, bootstrapper: false }, true),
        None => (exe, true),
    }
}

pub fn client(s: &App) -> RobloxClient {
    let exe = client::find().ok();
    let bootstrapper = exe.as_ref().is_some_and(client::managed_by_bootstrapper);
    let version = exe.as_ref().filter(|_| !bootstrapper).and_then(|e| installed_version(&e.path));
    let latest = lock(&s.update.latest).clone();
    let stale = latest.as_deref().is_some_and(|l| client::installed_build(l).is_none() && !not_here(s, l));
    let build = version.clone().or_else(|| exe.as_ref().and_then(client::bootstrapper_version));
    RobloxClient {
        bootstrapper_name: exe.as_ref().and_then(manager_of),
        #[cfg(windows)]
        bootstrappers: super::bootstrappers::list(),
        #[cfg(not(windows))]
        bootstrappers: Vec::new(),
        path: exe.map(|e| e.path.display().to_string()),
        bootstrapper,
        outdated: stale && outdated(version.as_deref(), latest.as_deref()),
        version,
        latest,
        multi: crate::instances::multi::health(&s.db, build.as_deref()),
        build,
    }
}

pub fn publish(app: &AppHandle) -> RobloxClient {
    let s = app.state::<App>();
    let c = client(&s);
    let mut sent = lock(&s.update.sent);
    if sent.as_ref() != Some(&c) {
        let _ = app.emit(CLIENT_EVENT, &c);
        *sent = Some(c.clone());
    }
    c
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        loop {
            check(&app).await;
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

async fn check(app: &AppHandle) {
    let s = app.state::<App>();
    match s.api.client_version().await {
        Ok(v) => s.update.set_latest(v),
        Err(e) => log::info!("Roblox version check failed: {e}"),
    }
    let c = publish(app);
    let enabled =
        s.db.settings()
            .inspect_err(|e| log::warn!("auto-update: settings unreadable, skipped: {e}"))
            .is_ok_and(|v| v.auto_update);
    let running = crate::instances::process::roblox_processes().len();
    if !may_auto_update(
        enabled,
        &c,
        running,
        s.bulk.any_busy() || s.update.installing() || s.self_update.installing() || s.update.restarting_fleet(),
    ) {
        return;
    }
    {
        let mut tried = lock(&s.update.auto_tried);
        if *tried == c.latest {
            return;
        }
        tried.clone_from(&c.latest);
    }
    log::info!("auto-update: {:?} → {:?}", c.version, c.latest);
    match install(app).await {
        Ok(c) => crate::commands::notice(
            app,
            false,
            match c.version.as_deref() {
                Some(v) => tr!("Roblox was updated to {version}.", version = v),
                None => tr!("Roblox was updated to the latest version."),
            },
        ),
        Err(e) => crate::commands::notice(app, true, tr!("Roblox couldn't be updated: {why}", why = e.message())),
    }
}

pub async fn install(app: &AppHandle) -> Result<RobloxClient> {
    let s = app.state::<App>();
    let installing = s.update.begin()?;
    let result = run_install(app, &s).await;
    drop(installing);
    let _ = app.emit(
        INSTALL_EVENT,
        match &result {
            Ok(()) => InstallProgress::Done,
            Err(e) => InstallProgress::Error { message: e.message() },
        },
    );
    if let Err(e) = &result {
        log::warn!("Roblox install failed: {e}");
    }
    result.map(|()| publish(app))
}

async fn run_install(app: &AppHandle, s: &App) -> Result<()> {
    if s.bulk.any_busy() {
        return Err(AppError::Invalid(tr!(
            "Wait for the running launch, batch or auto-rejoin to finish, then install Roblox."
        )));
    }
    if let Some(exe) = client::find().ok().filter(client::managed_by_bootstrapper) {
        return Err(AppError::Invalid(managed_by(manager_of(&exe))));
    }
    #[cfg(windows)]
    {
        let use_turbo =
            s.db.settings().is_ok_and(|v| v.launcher == crate::model::Launcher::Aerozine && v.aerozine_turbo);
        if use_turbo {
            let app_cb = app.clone();
            let last_pct = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(255));
            let opts = aerozine::updater::UpdateOptions::default_for(&s.data_dir);
            let installed = aerozine::updater::ensure_latest(&opts, move |p| match p.stage {
                aerozine::updater::UpdateStage::Checking => {
                    let _ = app_cb.emit(INSTALL_EVENT, InstallProgress::Downloading { percent: 0 });
                }
                aerozine::updater::UpdateStage::Downloading => {
                    let pct = ((p.downloaded_bytes.saturating_mul(100)) / p.total_bytes.max(1)).min(100) as u8;
                    if last_pct.swap(pct, Ordering::Relaxed) != pct {
                        let _ = app_cb.emit(INSTALL_EVENT, InstallProgress::Downloading { percent: pct });
                    }
                }
                aerozine::updater::UpdateStage::Verifying => {
                    let _ = app_cb.emit(INSTALL_EVENT, InstallProgress::Verifying);
                }
                aerozine::updater::UpdateStage::Done => {}
            })
            .await;
            match installed {
                Ok(res) => {
                    aerozine::updater::update_roblox_env_registry(&res.version, &res.exe);
                    s.update.set_latest(res.version.clone());
                    log::info!(
                        "Aerozine Turbo updater staged {} in {} ms ({} CAS hits, {} bytes downloaded)",
                        res.version,
                        res.elapsed_ms,
                        res.cas_hits,
                        res.downloaded_bytes
                    );
                    return Ok(());
                }
                Err(why) => {
                    log::warn!("Aerozine Turbo updater failed ({why}); falling back to Roblox's official installer");
                }
            }
        }
    }
    if !crate::instances::process::roblox_processes().is_empty() {
        return Err(AppError::Invalid(tr!("Close every Roblox client first: installing Roblox ends them.")));
    }
    let emit = |p: InstallProgress| {
        let _ = app.emit(INSTALL_EVENT, p);
    };
    emit(InstallProgress::Downloading { percent: 0 });
    let (version, upload) = s.api.client_version_and_upload().await?;
    s.update.set_latest(version.clone());
    let url = installer_url(&upload).ok_or_else(|| AppError::Roblox("unexpected version name".into()))?;

    let dir = TempDir::new("roalt-install-")?;
    let mut shown = 0;
    let bytes = s
        .api
        .download(&url, MAX_INSTALLER, |got, total| {
            let percent = total.map_or(0, |t| (got.saturating_mul(100) / t.max(1)).min(100) as u8);
            if percent != shown {
                shown = percent;
                emit(InstallProgress::Downloading { percent });
            }
        })
        .await?;
    #[cfg(windows)]
    {
        let exe = dir.0.join("RobloxPlayerInstaller.exe");
        File::create_new(&exe)?.write_all(&bytes)?;
        drop(bytes);
        let pinned = crate::platform::open_pinned_read(&exe)?;

        emit(InstallProgress::Verifying);
        let checked = exe.clone();
        blocking(move || authenticode::verify(&checked, authenticode::ROBLOX)).await??;

        emit(InstallProgress::Installing);
        log::info!("running Roblox's installer ({version}, signature checked)");
        let code = blocking(move || run(&exe, INSTALL_TIMEOUT)).await??;
        drop(pinned);
        if code == Some(0) {
            log::info!("Roblox's installer exited with {code:?}");
        } else {
            log::warn!("Roblox's installer exited with {code:?}");
        }
    }
    #[cfg(target_os = "macos")]
    {
        let zip_path = dir.0.join("RobloxPlayer.zip");
        File::create_new(&zip_path)?.write_all(&bytes)?;
        drop(bytes);
        let stage = dir.0.join("stage");
        std::fs::create_dir_all(&stage)?;
        emit(InstallProgress::Verifying);
        let (zp, st) = (zip_path.clone(), stage.clone());
        blocking(move || -> Result<()> {
            let status = Command::new("/usr/bin/ditto")
                .args(["-xk"])
                .arg(&zp)
                .arg(&st)
                .status()
                .map_err(|e| AppError::Internal(tr!("Could not start Roblox's installer: {why}", why = e)))?;
            if !status.success() {
                return Err(AppError::Internal(tr!(
                    "Could not start Roblox's installer: {why}",
                    why = "ditto extract failed"
                )));
            }
            let app_bundle =
                ["RobloxPlayer.app", "Roblox.app"].iter().map(|n| st.join(n)).find(|p| p.is_dir()).ok_or_else(
                    || {
                        AppError::Internal(tr!(
                            "Could not start Roblox's installer: {why}",
                            why = "missing Roblox.app in archive"
                        ))
                    },
                )?;
            authenticode::verify(&app_bundle, authenticode::ROBLOX)?;
            Ok(())
        })
        .await??;

        emit(InstallProgress::Installing);
        log::info!("installing macOS Roblox ({version}, signature checked)");
        let st2 = stage.clone();
        blocking(move || -> Result<()> {
            let app_bundle =
                ["RobloxPlayer.app", "Roblox.app"].iter().map(|n| st2.join(n)).find(|p| p.is_dir()).unwrap();
            let dest = PathBuf::from("/Applications/Roblox.app");
            let target = if can_write_dir(Path::new("/Applications")) {
                dest
            } else {
                let user_apps = crate::platform::home_dir()
                    .map(|h| h.join("Applications"))
                    .ok_or_else(|| AppError::Internal("Applications folder unavailable".into()))?;
                std::fs::create_dir_all(&user_apps)?;
                user_apps.join("Roblox.app")
            };
            let backup = target.with_extension("app.old");
            let _ = std::fs::remove_dir_all(&backup);
            if target.exists() {
                std::fs::rename(&target, &backup)?;
            }
            let status = Command::new("/usr/bin/ditto").arg(&app_bundle).arg(&target).status()?;
            if !status.success() {
                if backup.exists() {
                    let _ = std::fs::rename(&backup, &target);
                }
                return Err(AppError::Internal(tr!(
                    "Could not start Roblox's installer: {why}",
                    why = "failed to copy Roblox.app"
                )));
            }
            let _ = std::fs::remove_dir_all(&backup);
            Ok(())
        })
        .await??;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (&dir, &bytes);
        Err(AppError::Invalid(
            "Roblox on Linux is updated through Sober (flatpak update org.vinegarhq.Sober) or Cordial.".into(),
        ))
    }
    #[cfg(not(target_os = "linux"))]
    match client::find() {
        Ok(e) => {
            let installed = installed_version(&e.path);
            if installed.as_deref() != Some(version.as_str()) {
                return Err(AppError::Internal(match installed.as_deref() {
                    Some(v) => tr!("Roblox's installer finished, but Roblox is still on {version}.", version = v),
                    None => tr!("Roblox's installer finished, but Roblox is still on an unknown version."),
                }));
            }
            Ok(())
        }
        Err(_) => Err(AppError::Internal(tr!(
            "Roblox's installer finished, but Roblox wasn't found. Install it from roblox.com."
        ))),
    }
}

#[cfg(windows)]
fn run(exe: &Path, timeout: Duration) -> Result<Option<i32>> {
    let dir = exe.parent().ok_or_else(|| AppError::Internal("installer folder unknown".into()))?;
    let mut child = Command::new(exe)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| AppError::Internal(tr!("Could not start Roblox's installer: {why}", why = e)))?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.code());
        }
        if Instant::now() > deadline {
            if let Err(e) = child.kill() {
                log::warn!("could not end Roblox's installer (pid {}): {e}", child.id());
            }
            if let Err(e) = child.wait() {
                log::warn!("could not wait for Roblox's installer (pid {}): {e}", child.id());
            }
            return Err(AppError::Internal(tr!(
                "Roblox's installer took over 10 minutes and was stopped. Try again, or install Roblox from roblox.com."
            )));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(target_os = "macos")]
fn can_write_dir(dir: &Path) -> bool {
    let probe = dir.join(format!(".roalt-write-{}", uuid::Uuid::new_v4()));
    if std::fs::File::create(&probe).is_ok() {
        let _ = std::fs::remove_file(&probe);
        true
    } else {
        false
    }
}

pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(prefix: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("{prefix}{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            log::warn!("could not delete {}: {e}", self.0.display());
        }
    }
}
