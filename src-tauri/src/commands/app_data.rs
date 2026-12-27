use std::path::Path;

use tauri::{AppHandle, Manager, State};

use super::{blocking, now_ms};
use crate::error::{AppError, Result};
use crate::instances::logwatch;
use crate::model::*;
use crate::{App, webview};

#[tauri::command]
pub fn data_dir_info(s: State<'_, App>) -> DataDir {
    DataDir { path: s.data_dir.display().to_string(), overridden: crate::data_dir_overridden() }
}

#[tauri::command]
pub fn data_dir_open(app: AppHandle, s: State<'_, App>) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(s.data_dir.display().to_string(), None::<&str>)
        .map_err(|e| AppError::Internal(e.to_string()))
}

#[tauri::command]
pub fn logs_open(app: AppHandle, s: State<'_, App>) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    let dir = s.data_dir.join("logs");
    std::fs::create_dir_all(&dir)?;
    app.opener().open_path(dir.display().to_string(), None::<&str>).map_err(|e| AppError::Internal(e.to_string()))
}

#[tauri::command]
pub async fn debug_tail(s: State<'_, App>, lines: u32) -> Result<Vec<String>> {
    let path = s.data_dir.join("logs").join("roalt.log");
    blocking(move || tail(&path, lines.min(10_000) as usize)).await?
}

pub(super) fn tail(path: &Path, n: usize) -> Result<Vec<String>> {
    use std::io::{Read, Seek, SeekFrom};
    const WINDOW: u64 = 4 << 20;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(WINDOW)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    let all: Vec<&str> = text.lines().collect();
    let skip = usize::from(len > WINDOW && !all.is_empty());
    let all = &all[skip..];
    Ok(all[all.len().saturating_sub(n)..].iter().map(|l| l.to_string()).collect())
}

#[tauri::command]
pub fn debug_log(level: String, message: String) {
    let level = match level.as_str() {
        "error" => log::Level::Error,
        "warn" => log::Level::Warn,
        "info" => log::Level::Info,
        _ => log::Level::Debug,
    };
    let mut message = message;
    if message.len() > 4096 {
        let mut end = 4096;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
    }
    log::log!(target: "ui", level, "{message}");
}

#[tauri::command]
pub async fn logs_clean(s: State<'_, App>) -> Result<LogsCleaned> {
    let Some(dir) = logwatch::logs_dir() else {
        log::debug!("logs clean: no Roblox logs folder");
        return Ok(LogsCleaned::default());
    };
    let keep = s.tracker.live_logs();
    blocking(move || logwatch::clean(&dir, &keep)).await
}

#[tauri::command]
pub async fn browser_data_reset(app: AppHandle, s: State<'_, App>) -> Result<bool> {
    let dir = s.data_dir.clone();
    blocking(move || webview::reset_profiles(&app, &dir)).await
}

#[tauri::command]
pub async fn data_dir_move(app: AppHandle, s: State<'_, App>, path: String) -> Result<()> {
    if crate::data_dir_overridden() {
        return Err(AppError::Invalid(tr!("A test run's data folder (ROALT_DATA_DIR) can't be moved.")));
    }
    if s.bulk.any_busy() {
        return Err(AppError::Invalid(tr!(
            "Wait for the running launch, batch or auto-rejoin to finish, then move the data folder."
        )));
    }
    if crate::webview::browsing(&app) {
        return Err(AppError::Invalid(tr!(
            "Close the sign-in and Roblox browser windows first, then move the data folder."
        )));
    }
    let target = crate::move_target(&s.data_dir, &path)?;
    let handle = app.clone();
    let target_for_log = target.clone();
    blocking(move || -> Result<()> {
        let s = handle.state::<App>();
        let empty = std::fs::read_dir(&target).map_or(true, |mut d| d.next().is_none());
        std::fs::create_dir_all(&target)?;
        if empty {
            crate::restrict_to_user(&target);
        }
        s.tracker.persist(&s.db, true);
        let now = now_ms();
        if let Err(e) = s.db.add_playtime(&s.tracker.take_playtime(now, true), now) {
            log::warn!("could not record playtime before the move: {e}");
        }
        let location = crate::Location { data_dir: target.clone(), moved_from: Some(s.data_dir.clone()) };
        let db_dst = target.join(crate::DB_FILE);
        let failed = s.db.copy_to(&db_dst, || crate::write_location(&location).map_err(AppError::from));
        if failed.is_ok() {
            if !empty {
                crate::restrict_file_to_user(&db_dst);
            }
            crate::cookie_export::sweep(&s.data_dir);
            return Ok(());
        }
        for f in crate::DB_FILES {
            if let Err(e) = std::fs::remove_file(target.join(f))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::debug!("could not delete the half-written {f}: {e}");
            }
        }
        failed
    })
    .await??;
    log::info!("database copied to {}; restarting to use it", target_for_log.display());
    app.request_restart();
    Ok(())
}

pub(crate) fn private_names(s: &App) -> Result<Vec<String>> {
    let accounts =
        s.db.accounts()?.into_iter().flat_map(|a| [a.username, a.display_name, a.alias, a.user_id.to_string()]);
    let favourites = s.db.favourites()?.into_iter().map(|f| f.name);
    Ok(accounts.chain(favourites).collect())
}

fn diagnostics_sources(s: &App) -> Result<crate::diagnostics::Sources> {
    let v = s.db.settings()?;
    let multi = s.multi.status(v.multi_instance, v.protect_shared_login);
    let fflags = match v.custom_flags_scope {
        FlagScope::Global => crate::diagnostics::fflag_names(v.custom_flags.keys()),
        FlagScope::Account => {
            crate::diagnostics::fflag_names(s.db.accounts()?.iter().flat_map(|a| a.custom_flags.keys()))
        }
    };
    let head = format!(
        "RoALT {} on {}\nRemote Desktop session: {}, GPU: {}\nMulti-instance: {}, lock held: {}{}\nPerformance: {}\nCustom FFlags: {fflags}\n",
        env!("CARGO_PKG_VERSION"),
        crate::platform::os_version_line(),
        crate::session::remote(),
        crate::instances::gpu::adapter().map_or_else(|| "none found".to_owned(), |(name, _)| name),
        v.multi_instance,
        multi.active,
        multi.message.map(|m| format!(" ({m}; blocked by {:?})", multi.blocked_by)).unwrap_or_default(),
        crate::performance::of(&v, None, now_ms()),
    );
    #[cfg(target_os = "linux")]
    let head = head + &crate::platform::linux_setup();
    let names = private_names(s)?;
    let mut roblox_logs = s.tracker.live_logs();
    for crash in s.db.crashes()?.iter().filter(|c| c.has_log).take(5) {
        if let Ok(path) = s.db.crash_log(crash.id) {
            let path = std::path::PathBuf::from(path);
            if !roblox_logs.contains(&path) {
                roblox_logs.push(path);
            }
        }
    }
    roblox_logs.truncate(5);
    Ok(crate::diagnostics::Sources { head, roalt_log: s.data_dir.join("logs").join("roalt.log"), roblox_logs, names })
}

#[tauri::command]
pub async fn diagnostics_text(s: State<'_, App>) -> Result<String> {
    let src = diagnostics_sources(&s)?;
    blocking(move || crate::diagnostics::report(&src, crate::diagnostics::FOR_CLIPBOARD)).await
}

#[tauri::command]
pub async fn diagnostics_save(s: State<'_, App>, path: String) -> Result<()> {
    let src = diagnostics_sources(&s)?;
    let text = blocking(move || crate::diagnostics::report(&src, crate::diagnostics::FOR_FILE)).await?;
    crate::vault::backup::write_atomic(Path::new(&path), text.as_bytes())
}
