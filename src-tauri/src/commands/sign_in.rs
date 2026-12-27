use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager, State};

use super::{accounts_changed, normalize_cookie, not_too_many, now_ms, reauth, unlocked};
use crate::error::{AppError, Result};
use crate::model::*;
use crate::roblox_api::types::AuthenticatedUser;
use crate::storage::NewAccount;
use crate::vault::{Secret, cookie_aad};
use crate::{App, webview};

pub(super) async fn add_account(app: &AppHandle, s: &App, cookie: Secret) -> Result<AccountSummary> {
    let (user, rotated): (AuthenticatedUser, _) = s.api.authenticated_user(0, &cookie).await?;
    let cookie = rotated.unwrap_or(cookie);
    let blob = s.vault.encrypt(&cookie_aad(user.id), cookie.expose().as_bytes())?;
    let id = s.db.upsert_account(&NewAccount {
        user_id: user.id,
        username: &user.name,
        display_name: &user.display_name,
        cookie: &blob,
        status: AccountStatus::Valid,
        checked_at: Some(now_ms()),
    })?;
    accounts_changed(app);
    s.db.account(id)
}

#[tauri::command]
pub async fn account_add_cookie(app: AppHandle, s: State<'_, App>, cookie: String) -> Result<AccountSummary> {
    unlocked(&s)?;
    add_account(&app, &s, normalize_cookie(&cookie)?).await
}

#[tauri::command]
pub async fn account_add_login(
    app: AppHandle,
    s: State<'_, App>,
    username: Option<String>,
    password: Option<String>,
) -> Result<AccountSummary> {
    unlocked(&s)?;
    let fill = match (username, password.map(Secret::new)) {
        (None, None) => None,
        (Some(username), Some(password)) => Some(login_fill(username, password)?),
        _ => return Err(AppError::Invalid(tr!("Give both a username and a password, or neither."))),
    };
    let cookie = webview::capture_login(&app, &s.data_dir, fill.as_ref()).await?;
    let a = add_account(&app, &s, cookie).await?;
    s.db.set_refreshed(a.id, now_ms())?;
    s.db.account(a.id)
}

#[tauri::command]
pub async fn account_sign_in_again(app: AppHandle, s: State<'_, App>, id: i64) -> Result<AccountSummary> {
    unlocked(&s)?;
    let a = s.db.account(id)?;
    let fill = webview::LoginFill { username: a.username.clone(), password: Secret::new("") };
    let cookie = webview::capture_login(&app, &s.data_dir, Some(&fill)).await?;
    let (u, rotated) = s.api.authenticated_user(0, &cookie).await?;
    resign_target(a.user_id, &a.username, &u)?;
    s.save_cookie(id, &rotated.unwrap_or(cookie))?;
    let now = now_ms();
    s.db.set_status(id, AccountStatus::Valid, now, Some(&u.name), Some(&u.display_name))?;
    s.db.set_refreshed(id, now)?;
    accounts_changed(&app);
    s.db.account(id)
}

fn resign_target(user_id: i64, username: &str, u: &AuthenticatedUser) -> Result<()> {
    if u.id == user_id {
        return Ok(());
    }
    Err(AppError::Invalid(tr!(
        "That signed in as {got}, not {want}. Nothing was changed.",
        got = u.name,
        want = username
    )))
}

fn login_fill(username: String, password: Secret) -> Result<webview::LoginFill> {
    let name = username.trim();
    if name.is_empty() || name.chars().count() > 254 || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::Invalid(tr!("That isn't a Roblox username: use 1 to 254 characters without spaces.")));
    }
    let len = password.expose().chars().count();
    if len == 0 || len > 256 {
        return Err(AppError::Invalid(tr!("The password must be 1 to 256 characters.")));
    }
    Ok(webview::LoginFill { username: name.to_owned(), password })
}

#[tauri::command]
pub fn account_login_cancel(app: AppHandle) {
    webview::close_login(&app);
}

#[tauri::command]
pub async fn accounts_validate(
    app: AppHandle,
    s: State<'_, App>,
    ids: Option<Vec<i64>>,
) -> Result<Vec<AccountSummary>> {
    validate_accounts(&app, &s, ids).await
}

pub(crate) async fn validate_accounts(app: &AppHandle, s: &App, ids: Option<Vec<i64>>) -> Result<Vec<AccountSummary>> {
    use futures_util::StreamExt;
    let ids = match ids {
        Some(ids) => ids,
        None => s.db.account_ids()?,
    };
    let stop = AtomicBool::new(false);
    let checked: Vec<Checked> = futures_util::stream::iter(ids)
        .map(|id| validate_one(app, s, id, &stop))
        .buffer_unordered(VALIDATE_AT_ONCE)
        .collect()
        .await;
    let (mut answered, mut last_err) = (0, None);
    for c in checked {
        match c {
            Checked::Hard(e) => {
                accounts_changed(app);
                return Err(e);
            }
            Checked::Answered => answered += 1,
            Checked::Failed(e) => last_err = Some(e),
            Checked::Skipped => {}
        }
    }
    accounts_changed(app);
    match last_err {
        Some(e) if answered == 0 => Err(e),
        _ => s.db.accounts(),
    }
}

const VALIDATE_AT_ONCE: usize = 4;

enum Checked {
    Skipped,
    Answered,
    Failed(AppError),
    Hard(AppError),
}

async fn validate_one(app: &AppHandle, s: &App, id: i64, stop: &AtomicBool) -> Checked {
    if stop.load(Ordering::Relaxed) {
        return Checked::Skipped;
    }
    check_one(app, s, id).await.unwrap_or_else(|e| {
        stop.store(true, Ordering::Relaxed);
        Checked::Hard(e)
    })
}

async fn check_one(app: &AppHandle, s: &App, id: i64) -> Result<Checked> {
    let (user_id, blob) = match s.db.account_cookie(id) {
        Err(AppError::NotFound) => return Ok(Checked::Skipped),
        r => r?,
    };
    let cookie = s
        .vault
        .decrypt_secret(&cookie_aad(user_id), &blob)
        .inspect_err(|e| log::warn!("could not decrypt the cookie of account {id}: {e}"))?;
    let now = now_ms();
    let before = s.db.account(id).ok();
    let was = before.as_ref().map(|a| a.status);
    let banned = before.as_ref().is_some_and(|a| a.standing == Standing::Banned);
    let stored = match s.api.authenticated_user(id, &cookie).await {
        Ok((u, _)) if u.id == user_id => {
            if was == Some(AccountStatus::Challenged) {
                account_unlocked(app, id);
            }
            let r = s.db.set_status(id, AccountStatus::Valid, now, Some(&u.name), Some(&u.display_name));
            if r.is_ok() {
                update_standing(app, s, id, &cookie, before.map_or(Standing::Unknown, |a| a.standing)).await;
            }
            r
        }
        Ok(_) => s.db.set_status(id, AccountStatus::Invalid, now, None, None),
        Err(AppError::CookieInvalid | AppError::BoundSessionRequired) => {
            s.db.set_status(id, AccountStatus::Invalid, now, None, None)
        }
        Err(AppError::Challenge) if !banned => s.db.set_status(id, AccountStatus::Challenged, now, None, None),
        Err(e) => {
            log::warn!("could not validate account {id}: {e}");
            return Ok(Checked::Failed(e));
        }
    };
    match stored {
        Err(AppError::NotFound) => return Ok(Checked::Skipped),
        r => r?,
    }
    if let Ok(a) = s.db.account(id)
        && a.status != AccountStatus::Valid
        && was.is_some_and(|w| w != a.status)
    {
        record_sign_in(app, id, a.status);
    }
    Ok(Checked::Answered)
}

async fn update_standing(app: &AppHandle, s: &App, id: i64, cookie: &Secret, was: Standing) {
    let v = match s.api.not_approved(id, cookie).await {
        Ok(v) => v,
        Err(e) => return log::debug!("could not read the standing of account {id}: {e}"),
    };
    let (standing, until) = crate::roblox_api::standing_of(&v, now_ms());
    if standing != was {
        log::info!("account {id} standing {was:?} -> {standing:?} ({})", v["punishmentTypeDescription"]);
    }
    if let Err(e) = s.db.set_standing(id, standing, until) {
        return log::warn!("could not store the standing of account {id}: {e}");
    }
    if standing.worsened_from(was) {
        crate::discord::standing(app, id, standing, until);
    }
}

pub(crate) enum SessionOp {
    Refresh,
    SignOutOthers,
}

#[tauri::command]
pub async fn accounts_sign_out_others(
    app: AppHandle,
    s: State<'_, App>,
    ids: Vec<i64>,
    password: Option<String>,
) -> Result<SignOutReport> {
    unlocked(&s)?;
    not_too_many(&ids)?;
    swap_blocked(webview::browsing(&app), false)?;
    if s.vault.mode() == VaultMode::Master {
        reauth(&app, &s, password, "").await?;
    }
    let mut report = SignOutReport::default();
    for (i, id) in ids.into_iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        unlocked(&s)?;
        s.vault.touch();
        let Ok(name) = s.db.account(id).map(|a| a.username) else { continue };
        if has_client(&s, id) {
            report.skipped.push(name);
            continue;
        }
        match swap_session(&app, &s, id, SessionOp::SignOutOthers).await {
            Ok(()) => report.done += 1,
            Err(AppError::Locked) => return Err(AppError::Locked),
            Err(e) => report.failed.push(format!("{name}: {}", e.message())),
        }
    }
    Ok(report)
}

fn has_client(s: &App, id: i64) -> bool {
    s.tracker.list().iter().any(|i| i.account_id == id && i.state != InstanceState::Exited)
}

pub(crate) async fn swap_session(app: &AppHandle, s: &App, id: i64, op: SessionOp) -> Result<()> {
    unlocked(s)?;
    swap_blocked(webview::browsing(app), has_client(s, id))?;
    let _claim = s.tracker.claim(id).ok_or_else(client_running)?;
    let (user_id, blob) = s.db.account_cookie(id)?;
    s.db.set_cookie(id, &blob)?;
    let old = s.vault.decrypt_secret(&cookie_aad(user_id), &blob)?;
    let fresh = match op {
        SessionOp::Refresh => s.api.refresh_session(&old).await,
        SessionOp::SignOutOthers => s.api.sign_out_others(&old).await,
    };
    let done = match fresh {
        Ok(fresh) => {
            save_swapped(s, id, &fresh).await?;
            s.db.set_refreshed(id, now_ms())?;
            confirm_swapped(s, id, user_id, &fresh).await
        }
        Err(e) => Err(e),
    };
    if let Err(e) = &done {
        log::info!("session swap of account {id} failed: {e}");
        let _ = validate_accounts(app, s, Some(vec![id])).await;
    }
    accounts_changed(app);
    done
}

fn swap_blocked(browsing: bool, live_client: bool) -> Result<()> {
    if browsing {
        return Err(AppError::Wait(tr!("Close Browse and the Roblox sign-in window first.")));
    }
    if live_client {
        return Err(client_running());
    }
    Ok(())
}

fn client_running() -> AppError {
    AppError::Invalid(tr!("it already has a client running"))
}

async fn save_swapped(s: &App, id: i64, fresh: &Secret) -> Result<()> {
    let mut tries = 1;
    loop {
        match s.save_cookie(id, fresh) {
            Ok(()) => return Ok(()),
            Err(e) if tries < 3 => log::warn!("could not store the new cookie of account {id}, retrying: {e}"),
            Err(e) => {
                log::error!("new cookie of account {id} not stored, kept until the next unlock: {e}");
                s.rotated_later.lock().unwrap_or_else(|e| e.into_inner()).push((id, fresh.clone()));
                return Err(e);
            }
        }
        tries += 1;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn confirm_swapped(s: &App, id: i64, user_id: i64, fresh: &Secret) -> Result<()> {
    let (u, _) = s.api.authenticated_user(id, fresh).await?;
    if u.id != user_id {
        return Err(AppError::CookieInvalid);
    }
    s.db.set_status(id, AccountStatus::Valid, now_ms(), Some(&u.name), Some(&u.display_name))
}

pub(crate) fn record_cookie_error(app: &AppHandle, s: &App, id: i64, e: &AppError) -> Result<bool> {
    let before = s.db.account(id).ok();
    let status = match e {
        AppError::CookieInvalid | AppError::BoundSessionRequired => AccountStatus::Invalid,
        AppError::Challenge if before.as_ref().is_some_and(|a| a.standing == Standing::Banned) => return Ok(false),
        AppError::Challenge => AccountStatus::Challenged,
        _ => return Ok(false),
    };
    log::info!("account {id} marked {status:?}: {e}");
    let news = before.is_some_and(|a| a.status != status);
    s.db.set_status(id, status, now_ms(), None, None)?;
    accounts_changed(app);
    if news {
        record_sign_in(app, id, status);
    }
    Ok(true)
}

fn account_unlocked(app: &AppHandle, id: i64) {
    crate::instances::rejoin::unlocked(id);
    crate::activity::record(app, Some(id), None, ActivityKind::Unlocked, None);
}

pub(crate) fn client_sign_in(app: &AppHandle, s: &App, id: i64, passed: bool) {
    let (from, to) = if passed {
        (AccountStatus::Challenged, AccountStatus::Valid)
    } else {
        (AccountStatus::Valid, AccountStatus::Challenged)
    };
    match s.db.account(id) {
        Ok(a) if a.status == from && a.standing != Standing::Banned => {}
        _ => return,
    }
    log::info!(
        "account {id} marked {to:?}: its client {}",
        if passed { "reached a game" } else { "got a human check" }
    );
    match s.db.set_status(id, to, now_ms(), None, None) {
        Ok(()) => accounts_changed(app),
        Err(e) => log::warn!("could not mark account {id} {to:?}: {e}"),
    }
}

fn record_sign_in(app: &AppHandle, id: i64, status: AccountStatus) {
    let note = if status == AccountStatus::Challenged {
        crate::instances::challenged()
    } else {
        tr!("The saved sign-in no longer works. Sign in again")
    };
    crate::activity::record(app, Some(id), None, ActivityKind::SignIn, Some(&note));
    crate::discord::sign_in(app, id, note);
}

pub(crate) fn keep_session_cookie(app: &AppHandle, id: i64, user_id: i64, last: Secret) {
    tauri::async_runtime::block_on(async move {
        let s = app.state::<App>();
        let was = match s.db.account(id) {
            Ok(a) if a.user_id == user_id => a.status,
            Ok(_) | Err(AppError::NotFound) => return,
            Err(e) => {
                log::debug!("Browse for account {id}: could not read the account: {e}");
                return;
            }
        };
        match s.api.authenticated_user(0, &last).await {
            Ok((u, rotated)) if u.id == user_id => {
                if was == AccountStatus::Challenged {
                    account_unlocked(app, id);
                }
                s.store_rotated(id, rotated.unwrap_or(last));
                if let Err(e) =
                    s.db.set_status(id, AccountStatus::Valid, now_ms(), Some(&u.name), Some(&u.display_name))
                {
                    log::warn!("could not mark account {id} valid after Browse: {e}");
                }
            }
            Ok(_) => log::warn!("Browse for account {id} ended signed in as another user; cookie not changed"),
            Err(e) => log::warn!("Browse for account {id} ended with an unusable cookie ({e}); cookie not changed"),
        }
        accounts_changed(app);
    });
}

#[cfg(test)]
mod swap_tests {
    use crate::error::AppError;

    #[test]
    fn swap_blocked_waits_for_browse_and_refuses_a_live_client() {
        assert!(super::swap_blocked(false, false).is_ok());
        assert!(matches!(super::swap_blocked(true, false), Err(AppError::Wait(_))));
        assert!(matches!(super::swap_blocked(true, true), Err(AppError::Wait(_))));
        assert!(matches!(super::swap_blocked(false, true), Err(AppError::Invalid(_))));
    }

    #[test]
    fn resign_target_refuses_another_user() {
        let u = super::AuthenticatedUser { id: 7, name: "other".into(), display_name: "Other".into() };
        assert!(super::resign_target(7, "bob", &u).is_ok());
        match super::resign_target(8, "bob", &u) {
            Err(AppError::Invalid(m)) => assert!(m.contains("other") && m.contains("bob"), "{m}"),
            r => panic!("{r:?}"),
        }
    }
}
