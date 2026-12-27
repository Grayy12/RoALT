use std::path::Path;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;

use super::{FAVOURITE_AAD, blocking, notice, reauth, stored_cookie};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;
use crate::vault::{Secret, cookie_aad, throttle};

#[tauri::command(async)]
pub fn vault_status(s: State<'_, App>) -> Result<VaultStatus> {
    Ok(VaultStatus {
        mode: s.vault.mode(),
        locked: s.vault.is_locked(),
        needs_master_setup: s.db.vault_record()?.is_none(),
        accounts: s.db.account_count()?,
        auto_lock_minutes: s.db.settings()?.auto_lock_minutes,
        has_recovery: s.db.recovery_record()?.is_some(),
    })
}

#[tauri::command]
pub async fn vault_unlock(app: AppHandle, s: State<'_, App>, password: String) -> Result<()> {
    let rec = s.db.vault_record()?.ok_or(AppError::Internal("vault record missing".into()))?;
    let handle = app.clone();
    let ((), failures) = throttle::attempt(&s.db, async move {
        blocking(move || handle.state::<App>().vault.unlock(&rec, &password)).await?
    })
    .await?;
    after_unlock(&app, &s, failures);
    Ok(())
}

pub(crate) fn warm_primary_csrf(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let s = app.state::<App>();
        if s.vault.is_locked() {
            return;
        }
        let target_id = s.db.main_account().ok().flatten().or_else(|| {
            s.db.accounts()
                .ok()
                .and_then(|all| all.into_iter().find(|a| a.status == AccountStatus::Valid).map(|a| a.id))
        });
        if let Some(id) = target_id
            && let Ok(cookie) = stored_cookie(&s, id)
        {
            s.api.warm_csrf(id, &cookie).await;
        }
    });
}

fn after_unlock(app: &AppHandle, s: &App, failures: u32) {
    s.store_rotated_later();
    crate::tray::refresh(app);
    s.remote.notify_lock_state_changed();
    warm_primary_csrf(app);
    if failures > 0 {
        throttle::record(&s.db, SecurityEventKind::UnlockedAfterFailures, None, Some(&failures.to_string()));
        notice(app, true, crate::discord::vault_failures(failures));
        crate::discord::notify(app, &[], crate::discord::Event::VaultFailures { count: failures });
    }
}

#[tauri::command]
pub async fn vault_recover(app: AppHandle, s: State<'_, App>, code: String, new_password: String) -> Result<String> {
    let handle = app.clone();
    let (new_code, failures) = throttle::attempt(&s.db, async {
        let recovery = s.db.recovery_record()?.ok_or(AppError::WrongPassword)?;
        blocking(move || -> Result<String> {
            let s = handle.state::<App>();
            let (rec, new_code, new_recovery) = crate::vault::recover(&recovery, &code, &new_password)?;
            s.db.save_vault_and_recovery(&rec, &new_recovery)?;
            crate::storage::drop_snapshots(&s.data_dir.join(crate::DB_FILE));
            s.vault.unlock(&rec, &new_password)?;
            Ok(new_code.expose().to_owned())
        })
        .await?
    })
    .await?;
    throttle::record(&s.db, SecurityEventKind::RecoveryUsed, None, None);
    after_unlock(&app, &s, failures);
    Ok(new_code)
}

#[tauri::command]
pub async fn vault_recovery_create(app: AppHandle, s: State<'_, App>, current_password: String) -> Result<String> {
    let rec = s.db.vault_record()?.ok_or(AppError::Internal("vault record missing".into()))?;
    if rec.mode != VaultMode::Master {
        return Err(AppError::Invalid(tr!("No master password is set.")));
    }
    let handle = app.clone();
    let (code, _) = throttle::attempt(&s.db, async move {
        blocking(move || -> Result<String> {
            let s = handle.state::<App>();
            s.vault.check_password(&rec, &current_password)?;
            let (code, recovery) = s.vault.seal_recovery()?;
            s.db.save_recovery_record(&recovery)?;
            crate::storage::drop_snapshots(&s.data_dir.join(crate::DB_FILE));
            Ok(code.expose().to_owned())
        })
        .await?
    })
    .await?;
    throttle::record(&s.db, SecurityEventKind::RecoveryCreated, None, None);
    Ok(code)
}

pub(super) fn recovery_file_text(code: &str) -> Result<String> {
    let code = crate::vault::master::normalize_code(code).ok_or_else(not_a_code)?;
    Ok(tr!(
        "RoALT recovery code: {code}\n\nIf you forget your master password, press Forgot password? on the unlock screen and enter this code. \
         It works once, for this Windows user on this PC.\n\nAnyone who finds this file on this PC can open your vault. Keep it on a USB stick, \
         a phone or paper.\n",
        code = code.expose()
    ))
}

fn not_a_code() -> AppError {
    AppError::Invalid(tr!("That isn't a recovery code."))
}

#[tauri::command]
pub async fn vault_recovery_save(path: String, code: String) -> Result<()> {
    crate::vault::backup::write_atomic(Path::new(&path), recovery_file_text(&code)?.as_bytes())
}

#[tauri::command]
pub async fn vault_recovery_copy(app: AppHandle, s: State<'_, App>, code: String) -> Result<()> {
    let code = crate::vault::master::normalize_code(&code).ok_or_else(not_a_code)?;
    copy_secret(&app, &s, code)
}

#[tauri::command]
pub async fn vault_lock(app: AppHandle) -> Result<()> {
    if app.state::<App>().vault.mode() == VaultMode::Master {
        blocking(move || lock_vault_now(&app)).await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn vault_set_mode(
    app: AppHandle,
    s: State<'_, App>,
    mode: VaultMode,
    current_password: Option<String>,
    new_password: Option<String>,
) -> Result<()> {
    let existing = s.db.vault_record()?;
    let Some(rec) = existing else {
        if mode != VaultMode::Master {
            return Err(AppError::Invalid(
                "A master password is required when no OS keyring service is available.".into(),
            ));
        }
        let handle = app.clone();
        blocking(move || -> Result<()> {
            let s = handle.state::<App>();
            let new_rec = s.vault.initialize_master(new_password.as_deref())?;
            s.db.save_vault_record(&new_rec)?;
            crate::storage::drop_snapshots(&s.data_dir.join(crate::DB_FILE));
            Ok(())
        })
        .await??;
        throttle::record(&s.db, SecurityEventKind::MasterSet, None, None);
        crate::tray::refresh(&app);
        s.remote.notify_lock_state_changed();
        return Ok(());
    };
    if rec.mode == VaultMode::Dpapi && mode == VaultMode::Master && crate::vault::hello_available().await {
        reauth(&app, &s, None, &tr!("Confirm it's you to set a master password.")).await?;
    }
    let event = match (rec.mode, mode) {
        (VaultMode::Dpapi, VaultMode::Master) => Some(SecurityEventKind::MasterSet),
        (VaultMode::Master, VaultMode::Master) => Some(SecurityEventKind::MasterChanged),
        (VaultMode::Master, VaultMode::Dpapi) => Some(SecurityEventKind::MasterRemoved),
        (VaultMode::Dpapi, VaultMode::Dpapi) => None,
    };
    let handle = app.clone();
    let set = blocking(move || -> Result<()> {
        let s = handle.state::<App>();
        if rec.mode == VaultMode::Dpapi && mode == VaultMode::Master {
            let (new_key, new_rec) = s.vault.prepare_master_rotation(new_password.as_deref())?;
            let cookies: Vec<(i64, Vec<u8>)> = s
                .db
                .all_account_cookies()?
                .into_iter()
                .map(|(id, user_id, blob)| Ok((id, s.vault.reencrypt_with_key(&new_key, &cookie_aad(user_id), &blob)?)))
                .collect::<Result<_>>()?;
            let favourites: Vec<(i64, Vec<u8>)> =
                s.db.favourites()?
                    .into_iter()
                    .map(|row| Ok((row.id, s.vault.reencrypt_with_key(&new_key, FAVOURITE_AAD, &row.target)?)))
                    .collect::<Result<_>>()?;
            let values = [
                (crate::discord::KEY, crate::discord::reencrypt_webhook(&s, &new_key)?),
                (crate::autobackup::PASSWORD_KEY, crate::autobackup::reencrypt_password(&s, &new_key)?),
            ];
            let schedules = crate::remote::schedule::reencrypt_targets(&s.db, &s.vault, &new_key)?;
            s.db.commit_key_rotation(&new_rec, &cookies, &favourites, &schedules, &values)?;
            s.vault.commit_rotation(new_key, VaultMode::Master);
        } else {
            let new_rec = s.vault.rewrap(&rec, mode, current_password.as_deref(), new_password.as_deref())?;
            s.db.save_vault_record(&new_rec)?;
            s.vault.set_mode(mode);
        }
        crate::storage::drop_snapshots(&s.data_dir.join(crate::DB_FILE));
        Ok(())
    });
    throttle::attempt(&s.db, async move { set.await? }).await?;
    if let Some(kind) = event {
        throttle::record(&s.db, kind, None, None);
    }
    crate::tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub fn app_activity(s: State<'_, App>) {
    s.vault.touch();
}

pub(super) fn copy_secret(app: &AppHandle, s: &App, secret: Secret) -> Result<()> {
    let secs = s.db.settings()?.clipboard_clear_seconds.max(5);
    app.clipboard().write_secret(secret.expose().to_owned()).map_err(|e| AppError::Internal(e.to_string()))?;
    *s.copied.lock().unwrap_or_else(|e| e.into_inner()) = Some(secret);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(secs as u64)).await;
        clear_copied_cookie(&app);
    });
    Ok(())
}

pub fn clear_copied_cookie(app: &AppHandle) {
    let s = app.state::<App>();
    let Some(cookie) = s.copied.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    match app.clipboard().read_text() {
        Ok(t) if t == cookie.expose() => {
            if let Err(e) = app.clipboard().clear() {
                log::warn!("could not clear the copied cookie from the clipboard: {e}");
            }
        }
        Ok(_) => {}
        Err(e) => log::warn!("could not read the clipboard to clear the copied cookie: {e}"),
    }
}

pub fn lock_vault(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || lock_vault_now(&app));
}

pub(crate) fn lock_vault_now(app: &AppHandle) {
    clear_copied_cookie(app);
    crate::browse::close_then(app, || {
        let s = app.state::<App>();
        s.rotated_later.lock().unwrap_or_else(|e| e.into_inner()).clear();
        s.vault.lock();
    });
    let _ = app.emit("vault://locked", ());
    crate::tray::refresh(app);
    app.state::<App>().remote.notify_lock_state_changed();
}

#[tauri::command(async)]
pub fn security_events(s: State<'_, App>) -> Result<Vec<SecurityEvent>> {
    s.db.security_events()
}
