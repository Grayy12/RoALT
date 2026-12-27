use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{App as TauriApp, AppHandle, Manager};

use super::app_window::main_window;
use super::data_location::{DB_FILE, DB_FILES, finish_move};
#[cfg(windows)]
use super::model;
use super::{
    App, autobackup, commands, cookie_export, discord, hotkeys, i18n, instances, launcher, mcp, mods, network,
    platform, qa, remote, roblox_api, rpc, self_update, session, splash, storage, timetable, tray, vault, watch,
    watchdog, webview,
};
use crate::error::AppError;
use crate::model::VaultMode;

pub(crate) fn vault_held_open(app: &AppHandle) -> bool {
    let s = app.state::<App>();
    crate::webview::signing_in(app)
        || s.update.restarting_fleet()
        || (s.tracker.any_running()
            && (crate::discord::configured(&s)
                || s.db
                    .settings()
                    .inspect_err(|e| log::debug!("vault: could not read settings: {e}"))
                    .is_ok_and(|v| v.relaunches_on() || v.anti_afk.enabled)))
}

fn spawn_auto_lock(handle: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let s = handle.state::<App>();
            if s.vault.mode() != VaultMode::Master || s.vault.is_locked() {
                continue;
            }
            if vault_held_open(&handle) {
                s.vault.touch();
                continue;
            }
            let minutes = s.db.settings().map(|v| v.auto_lock_minutes).unwrap_or_else(|e| {
                log::debug!("auto-lock: could not read settings, using 15 min: {e}");
                15
            });
            if minutes > 0 && s.vault.idle() >= Duration::from_secs(minutes as u64 * 60) {
                commands::vault::lock_vault(&handle);
            }
        }
    });
}

pub(super) static LOG_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(super) fn fatal(message: &str) -> ! {
    use std::io::Write;
    log::error!("{message}");
    if let Some(dir) = LOG_DIR.get()
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("roalt.log"))
    {
        let _ = writeln!(f, "[fatal] {message}");
    }
    platform::alert_error(message);
    std::process::exit(1)
}

#[cfg(windows)]
pub(super) fn fatal_webview2() -> ! {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONERROR, MB_YESNO, MessageBoxW, SW_SHOWNORMAL};
    let text = tr!("RoALT couldn't open its window. If this PC was very busy, try starting RoALT again.\n\n\
         Otherwise, RoALT needs the Microsoft Edge WebView2 Runtime. Open Microsoft's download page in your browser now?");
    unsafe {
        if MessageBoxW(None, &windows::core::HSTRING::from(text), windows::core::w!("RoALT"), MB_ICONERROR | MB_YESNO)
            == IDYES
        {
            let _ = ShellExecuteW(
                None,
                windows::core::w!("open"),
                windows::core::w!("https://go.microsoft.com/fwlink/p/?LinkId=2124703"),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
    std::process::exit(1)
}

pub(super) fn panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let at = info.location().map(|l| l.to_string()).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        log::error!("panic in thread {thread} at {at}: {what}");
        log::logger().flush();
        previous(info);
    }));
}

fn set_aside_unreadable(data_dir: &Path) -> bool {
    let secs = commands::now_secs();
    let aside = data_dir.join(format!("unreadable-{secs}"));
    let text = tr!(
        "Windows can't unlock RoALT's database on this account. This happens after a Windows password \
         reset or reinstall, or with a data folder copied from another PC.\n\nStart with an empty \
         database? The old files are kept in {path}.",
        path = aside.display()
    );
    if !platform::confirm_warning(&text) {
        return false;
    }
    let moved = std::fs::create_dir_all(&aside).and_then(|()| {
        DB_FILES
            .iter()
            .filter(|f| data_dir.join(f).exists())
            .try_for_each(|f| std::fs::rename(data_dir.join(f), aside.join(f)))
    });
    match &moved {
        Ok(()) => log::warn!("unreadable database moved to {}", aside.display()),
        Err(e) => log::error!("could not move the unreadable database to {}: {e}", aside.display()),
    }
    moved.is_ok()
}

pub(super) fn init(app: &TauriApp, data_dir: &Path, moved_from: Option<&Path>) -> std::result::Result<(), String> {
    let db_path = data_dir.join(DB_FILE);
    let restored = qa::apply_pending_restore(data_dir).map_err(|e| {
        tr!(
            "RoALT couldn't finish putting back your data from before QA: {why}

Restart RoALT to try again.",
            why = e.message()
        )
    })?;
    let db = loop {
        match storage::Db::open(&db_path) {
            Err(_) if vault::take_key_refused() => {
                if !platform::confirm_warning(&tr!(
                    "RoALT couldn't read its key from your system's keychain or keyring, so it can't open your accounts. Allow RoALT to use it, or unlock it.\n\nTry again?"
                )) {
                    return Err(tr!("RoALT needs its key to open your accounts. Nothing was changed."));
                }
            }
            Err(AppError::Crypto) if set_aside_unreadable(data_dir) => break storage::Db::open(&db_path),
            r => break r,
        }
    }
    .map_err(|e| tr!("RoALT can't open its database {path}: {why}", path = db_path.display(), why = e.message()))?;
    if restored {
        qa::after_restore(&db);
    }
    let record = db.vault_record().map_err(|e| e.message())?;
    let moved_from = moved_from.filter(|_| record.is_some());
    let vault = match record {
        Some(rec) => vault::Vault::open(&rec).map_err(|e| {
            tr!(
                "RoALT can't open its vault on this Windows account ({why}).\n\nIf this data folder came from another PC or \
                 Windows account, rename {path} and import a .roalt backup.",
                why = e.message(),
                path = db_path.display()
            )
        })?,
        None => {
            if !vault::os_keyring_available() {
                log::info!("no OS keyring available: starting in master-password setup mode");
                vault::Vault::create_pending_master()
            } else {
                let (v, rec) = vault::Vault::create().map_err(|e| e.message())?;
                db.save_vault_record(&rec).map_err(|e| e.message())?;
                v
            }
        }
    };
    if let Some(old) = moved_from {
        finish_move(data_dir, old);
    }
    let handle = app.handle().clone();
    let api = roblox_api::Client::new(Arc::new(move |id, cookie| handle.state::<App>().store_rotated(id, cookie)));
    let settings = db.settings().map_err(|e| e.message())?;
    i18n::set(&settings.language);
    #[cfg(windows)]
    launcher::bootstrappers::choose(&settings.bootstrapper);
    let shutdown = commands::timers::pending_shutdown(&db);
    let close_at = commands::timers::pending_close_at(&db);
    let multi = instances::multi::Multi::new();
    if settings.multi_instance
        && let Err(e) = multi.enable().inspect(|()| {
            if settings.protect_shared_login && multi.has_survivors() {
                multi.lock_shared();
            }
        })
    {
        log::info!("multi-instance not active at start: {e}");
    }
    app.manage(App {
        rotated_later: Mutex::new(Vec::new()),
        db,
        vault,
        api,
        data_dir: data_dir.to_owned(),
        copied: Mutex::new(None),
        tracker: instances::Tracker::new(),
        multi,
        limiter: instances::limits::Limiter::new(),
        tuner: instances::tuner::Tuner::new(),
        metrics: instances::metrics::Sampler::new(),
        bulk: launcher::bulk::Bulk::new(),
        discord: discord::Discord::new(),
        update: launcher::update::Updater::new(),
        self_update: self_update::SelfUpdater::new(),
        network: network::Network::new(),
        shutdown: Mutex::new(shutdown),
        close_at: Mutex::new(close_at),
        remote: remote::Remote::new(),
    });
    if let Some(at) = close_at {
        commands::timers::arm_close_at(app.handle(), at);
    }
    instances::tuner::spawn_lease();
    instances::Tracker::spawn(app.handle().clone());
    network::spawn(app.handle().clone());
    let watchdog_restart = std::env::args().any(|a| a == watchdog::TRAY_ARG);
    let locked_restart = watchdog_restart && app.state::<App>().vault.is_locked();
    let background = std::env::args().any(|a| a == mcp::START_ARG);
    let quiet = !locked_restart
        && (!commands::launching::open_link(app.handle(), std::env::args().skip(1)) || watchdog_restart || background);
    if locked_restart {
        notice_soon(
            app.handle(),
            true,
            tr!(
                "RoALT restarted after it stopped responding. Unlock the vault so auto-rejoin and Discord alerts can keep running."
            ),
        );
    } else if watchdog_restart {
        notice_soon(
            app.handle(),
            false,
            tr!("RoALT restarted in the tray after it stopped responding. Your running clients weren't closed."),
        );
    }
    if let Err(e) = commands::settings::set_panic_hotkey(app.handle(), "", &settings.panic_hotkey) {
        notice_soon(
            app.handle(),
            true,
            tr!("{why} The panic hotkey is off; change it in Settings, Automation.", why = e.message()),
        );
    }
    if let Some(e) = hotkeys::sync(app.handle()).into_iter().next() {
        notice_soon(app.handle(), true, e.message());
    }
    #[cfg(target_os = "macos")]
    if let Err(e) = platform::setup_app_menu(app.handle()) {
        log::warn!("no macOS app menu: {e}");
    }
    if let Err(e) = tray::setup(app.handle()) {
        log::warn!("no tray icon: {e}");
    }
    self_update::spawn(app.handle().clone());
    qa::spawn(app.handle().clone());
    app.manage(splash::Pending::default());
    if launcher::links::give_back(&app.state::<App>()) {
        let given_back = if platform::caps().launch_card {
            tr!("Play links on the Roblox website no longer open RoALT. Launches from RoALT use Aerozine.")
        } else {
            tr!("Play links on the Roblox website no longer open RoALT.")
        };
        notice_soon(app.handle(), false, given_back);
    }
    if quiet {
        let (handle, dir, skip, seasonal) =
            (app.handle().clone(), data_dir.to_owned(), settings.skip_splash, settings.seasonal);
        tauri::async_runtime::spawn(async move {
            if let Err(message) = main_window(&handle, &dir, skip, seasonal, true) {
                fatal(&message);
            }
        });
    } else {
        main_window(app.handle(), data_dir, settings.skip_splash, settings.seasonal, false)?;
    }
    #[cfg(windows)]
    if settings.launcher == model::Launcher::Aerozine {
        aerozine::warm();
    }
    spawn_auto_lock(app.handle().clone());
    watchdog::spawn(app.handle().clone());
    if qa::start(&app.state::<App>().db) {
        log::warn!("QA: this QA build is locked; background work stays off until it signs in");
    } else {
        instances::afk::spawn(app.handle().clone());
        session::spawn(app.handle().clone());
        launcher::client_settings::spawn(app.handle().clone());
        discord::spawn(app.handle().clone());
        remote::spawn(app.handle().clone());
        mcp::spawn(app.handle().clone());
        watch::spawn(app.handle().clone());
        rpc::spawn(app.handle().clone());
        launcher::update::spawn(app.handle().clone());
        remind_bandwidth(app.handle().clone());
        autobackup::spawn(app.handle().clone());
        timetable::spawn(app.handle().clone());
        commands::vault::warm_primary_csrf(app.handle());
    }
    let sweep_app = app.handle().clone();
    let sweep_dir = data_dir.to_owned();
    let _ = std::thread::Builder::new().name("startup-sweep".into()).spawn(move || {
        launcher::flags::restore();
        instances::leftovers::sweep();
        webview::sweep_temp_profiles(&sweep_dir);
        webview::sweep_dirty_profiles(&sweep_dir);
        cookie_export::sweep(&sweep_dir);
        let _ = std::fs::remove_dir_all(sweep_dir.join("macros"));
        if let Some(s) = sweep_app.try_state::<App>() {
            if let Ok(accounts) = s.db.accounts() {
                webview::sweep_orphan_profiles(&sweep_dir, &accounts.iter().map(|a| a.id).collect::<Vec<_>>());
            }
            mods::library::sweep(&s.db);
            match s.db.prune_cache(commands::now_ms()) {
                Ok(0) => {}
                Ok(n) => log::info!("cache: {n} old rows dropped"),
                Err(e) => log::warn!("cache: old rows not dropped: {e}"),
            }
        }
    });
    Ok(())
}

fn notice_soon(app: &AppHandle, error: bool, message: String) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        commands::notice(&app, error, message);
    });
}

fn remind_bandwidth(handle: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        if commands::limits::bandwidth(&handle.state::<App>())
            .inspect_err(|e| log::debug!("bandwidth reminder: could not read the limit: {e}"))
            .is_ok_and(|b| b.kbps > 0 && !b.active)
        {
            commands::notice(
                &handle,
                true,
                tr!(
                    "The Roblox bandwidth limit is off: Windows clears it when it restarts. Apply it again in Settings > Performance > Network."
                ),
            );
        }
    });
}

#[cfg(target_os = "linux")]
pub(super) fn configure_desktop_graphics() {
    if std::env::var("ROALT_DESKTOP_GRAPHICS").as_deref() == Ok("0") {
        return;
    }
    let force = std::env::var("ROALT_DESKTOP_GRAPHICS").as_deref() == Ok("1");
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"));
    if !force && !wayland {
        return;
    }
    unsafe {
        if std::env::var_os("GDK_BACKEND").is_none() && std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()) {
            std::env::set_var("GDK_BACKEND", "x11");
            std::env::set_var("ROALT_SET_GDK_BACKEND", "1");
        }
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
            std::env::set_var("ROALT_SET_WEBKIT_DMABUF", "1");
        }
        if std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
            std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
            std::env::set_var("ROALT_SET_WEBKIT_COMPOSITING", "1");
        }
        let nvidia = Path::new("/proc/driver/nvidia/version").exists();
        let no_dri = std::fs::read_dir("/dev/dri").is_err();
        if (nvidia || no_dri) && std::env::var_os("LIBGL_ALWAYS_SOFTWARE").is_none() {
            std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
            std::env::set_var("ROALT_SET_LIBGL_SW", "1");
        }
    }
}
