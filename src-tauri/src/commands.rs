pub mod accounts;
pub mod app;
pub mod app_data;
pub mod backups;
pub mod browse;
pub mod client_windows;
pub mod cookies;
pub mod favourites;
pub mod history;
pub mod instances;
pub mod launching;
pub mod limiteds;
pub mod limits;
pub mod performance;
pub mod remote;
pub mod servers;
pub mod settings;
pub mod sign_in;
pub mod timers;
pub mod timetable;
pub mod tuner;
pub mod vault;

#[cfg(test)]
mod tests;

use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};

use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;
use crate::roblox_api::types::UserPresence;
use crate::vault::{Secret, cookie_aad, throttle};

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn accounts_changed(app: &AppHandle) {
    let _ = app.emit("accounts://changed", ());
    app.state::<App>().remote.notify_accounts_changed();
    crate::tray::refresh(app);
}

fn normalize_cookie(raw: &str) -> Result<Secret> {
    let v = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    let v = v.strip_prefix(".ROBLOSECURITY=").unwrap_or(v).trim_end_matches(';').trim();
    if v.is_empty() || v.len() > 8192 || !v.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AppError::Invalid(tr!("That doesn't look like a .ROBLOSECURITY cookie.")));
    }
    Ok(Secret::new(v))
}

pub(crate) fn unlocked(s: &App) -> Result<()> {
    if s.vault.is_locked() { Err(AppError::Locked) } else { Ok(()) }
}

fn not_too_many(ids: &[i64]) -> Result<()> {
    if ids.len() > 20_000 { Err(AppError::Internal("too many ids".into())) } else { Ok(()) }
}

async fn reauth(app: &AppHandle, s: &App, password: Option<String>, prompt: &str) -> Result<()> {
    match s.vault.mode() {
        VaultMode::Master => {
            let rec = s.db.vault_record()?.ok_or(AppError::Internal("vault record missing".into()))?;
            let pw = password.ok_or(AppError::WrongPassword)?;
            let handle = app.clone();
            throttle::attempt(&s.db, async move {
                blocking(move || handle.state::<App>().vault.check_password(&rec, &pw)).await?
            })
            .await
            .map(|_| ())
        }
        VaultMode::Dpapi => {
            let window = app.get_webview_window("main").ok_or(AppError::Internal("no main window".into()))?;
            crate::vault::windows_hello(&window, prompt).await
        }
    }
}

pub(crate) fn stored_cookie(s: &App, id: i64) -> Result<Secret> {
    let (user_id, blob) = s.db.account_cookie(id)?;
    s.vault.decrypt_secret(&cookie_aad(user_id), &blob)
}

fn presence_of(p: UserPresence) -> Presence {
    Presence {
        kind: PresenceKind::from_code(p.user_presence_type),
        last_location: p.last_location,
        place_id: p.place_id,
        root_place_id: p.root_place_id,
        universe_id: p.universe_id,
        game_id: p.game_id,
    }
}

pub fn notice(app: &AppHandle, error: bool, message: impl Into<String>) {
    let message = message.into();
    if error {
        log::warn!("notice: {message}");
    } else {
        log::info!("notice: {message}");
    }
    let _ = app.emit("app://notice", Notice { error, message });
}

pub fn instances_changed(app: &AppHandle) {
    let _ = app.emit("instances://changed", ());
    crate::tray::refresh(app);
    app.state::<App>().remote.notify_instances_changed();
}

fn check_fps(f: u32) -> Result<()> {
    if f != 0 && !crate::launcher::client_settings::RANGE.contains(&f) {
        return Err(AppError::Invalid(tr!("The FPS cap must be 0 (off) or 5 to 360.")));
    }
    Ok(())
}

fn check_limits(l: &Limits) -> Result<()> {
    if l.cpu_cap.is_some_and(|c| !(1..=100).contains(&c)) {
        return Err(AppError::Invalid(tr!("The CPU limit must be between 1 and 100 %.")));
    }
    if l.trim_every_min.is_some_and(|m| m > 24 * 60) {
        return Err(AppError::Invalid(tr!("Trimming can be at most once a day apart.")));
    }
    if l.affinity == Some(0) {
        return Err(AppError::Invalid(tr!("Pick at least one CPU core.")));
    }
    Ok(())
}

pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| AppError::Internal(e.to_string()))
}

fn check_window_size((w, h): (u32, u32)) -> Result<()> {
    if !(16..=7680).contains(&w) || !(16..=4320).contains(&h) {
        return Err(AppError::Invalid(tr!("A window can be 16 to 7680 pixels wide and 16 to 4320 high.")));
    }
    Ok(())
}
const FAVOURITE_AAD: &[u8] = b"roalt.favourite";

fn check_group_defaults(d: &GroupDefaults) -> Result<()> {
    if let Some(f) = d.fps_cap {
        check_fps(f)?;
    }
    if let Some(a) = &d.launch_args {
        crate::launcher::launch_args(a)?;
    }
    if let Some(p) = &d.client {
        check_limits(&p.limits)?;
    }
    Ok(())
}
