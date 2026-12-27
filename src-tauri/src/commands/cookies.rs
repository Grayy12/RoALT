use std::time::Duration;

use tauri::{AppHandle, State};

use super::sign_in::add_account;
use super::vault::copy_secret;
use super::{accounts_changed, normalize_cookie, now_ms, reauth, stored_cookie, unlocked};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;
use crate::vault::{Secret, throttle};

const COOKIE_MARK: &str = "_|WARNING:-DO-NOT-SHARE-THIS.";

pub(super) fn find_cookies(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some(at) = rest.find(COOKIE_MARK) {
            let tail = &rest[at..];
            let body = tail.find("|_").map_or(COOKIE_MARK.len(), |i| i + 2);
            let end = tail[body..]
                .find(|c: char| !c.is_ascii_graphic() || "\"';,:".contains(c))
                .map_or(tail.len(), |i| body + i);
            let c = &tail[..end];
            if end > body && !out.iter().any(|o| o == c) {
                out.push(c.to_owned());
            }
            rest = &tail[end..];
        }
    }
    out
}

async fn import_cookies(app: &AppHandle, s: &App, cookies: Vec<(Secret, ImportExtras)>) -> Result<ImportReport> {
    let mut report = ImportReport::default();
    let before: Vec<i64> = s.db.accounts()?.iter().map(|a| a.id).collect();
    for (i, (cookie, extras)) in cookies.into_iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        match add_account(app, s, cookie).await {
            Ok(a) => {
                if before.contains(&a.id) {
                    report.updated += 1
                } else {
                    report.added += 1
                }
                let patch = AccountPatch {
                    alias: Some(extras.alias.chars().take(64).collect()).filter(|v: &String| !v.trim().is_empty()),
                    notes: Some(extras.notes.chars().take(2000).collect()).filter(|v: &String| !v.trim().is_empty()),
                    ..Default::default()
                };
                if (patch.alias.is_some() || patch.notes.is_some())
                    && let Err(e) = s.db.update_account(a.id, &patch)
                {
                    log::warn!("import: details of account {} not kept: {e}", a.id);
                }
                let group: String = extras.group.trim().chars().take(64).collect();
                if !group.is_empty()
                    && let Err(e) = s.db.group_by_name_or_create(&group, None).and_then(|g| {
                        let mut ids = a.group_ids.clone();
                        if !ids.contains(&g) {
                            ids.push(g);
                        }
                        s.db.set_account_groups(a.id, &ids)
                    })
                {
                    log::warn!("import: group of account {} not kept: {e}", a.id);
                }
            }
            Err(AppError::Locked) => return Err(AppError::Locked),
            Err(e) => {
                log::info!("import: entry #{} was refused: {e}", i + 1);
                report.failed += 1;
                let who = if !extras.alias.trim().is_empty() {
                    extras.alias.trim().to_owned()
                } else {
                    tr!("Line {n}", n = i + 1)
                };
                report.failures.push(format!("{who}: {}", e.message()));
            }
        }
    }
    accounts_changed(app);
    Ok(report)
}

#[derive(Default)]
pub(super) struct ImportExtras {
    pub(super) alias: String,
    pub(super) notes: String,
    pub(super) group: String,
}

#[tauri::command]
pub async fn accounts_import_cookies(app: AppHandle, s: State<'_, App>, text: String) -> Result<ImportReport> {
    unlocked(&s)?;
    let found = find_cookies(&text);
    if found.is_empty() {
        return Err(AppError::Invalid(tr!(
            "No .ROBLOSECURITY cookies found. Each starts with _|WARNING:-DO-NOT-SHARE-THIS."
        )));
    }
    let total = text.matches(COOKIE_MARK).count();
    let cookies =
        found.iter().map(|c| normalize_cookie(c).map(|c| (c, ImportExtras::default()))).collect::<Result<Vec<_>>>()?;
    let mut report = import_cookies(&app, &s, cookies).await?;
    report.skipped = total.saturating_sub(found.len()) as u32;
    Ok(report)
}

const RAM_ENTROPY: &[u8] = b"ROBLOX ACCOUNT MANAGER | :) | BROUGHT TO YOU BUY ic3w0lf";
const RAM_HEADER: &[u8] = b"Roblox Account Manager created by ic3w0lf22 @ github.com .......";

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RamAccount {
    #[serde(default)]
    security_token: Option<String>,
    #[serde(default)]
    alias: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    group: Option<String>,
}

pub(super) fn ram_accounts(json: &[u8]) -> Result<Vec<(Option<String>, ImportExtras)>> {
    let list: Vec<RamAccount> =
        serde_json::from_slice(json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json)).map_err(|e| {
            log::debug!("RAM AccountData.json unreadable: {:?} at {}:{}", e.classify(), e.line(), e.column());
            AppError::Invalid(tr!("That isn't a Roblox Account Manager AccountData.json."))
        })?;
    Ok(list
        .into_iter()
        .map(|a| {
            let cookie = a.security_token.filter(|t| !t.trim().is_empty());
            let group = a.group.filter(|g| g.trim() != "Default").unwrap_or_default();
            (
                cookie,
                ImportExtras { alias: a.alias.unwrap_or_default(), notes: a.description.unwrap_or_default(), group },
            )
        })
        .collect())
}

#[tauri::command]
pub async fn accounts_import_ram(app: AppHandle, s: State<'_, App>, path: String) -> Result<ImportReport> {
    unlocked(&s)?;
    let meta = std::fs::metadata(&path).map_err(|e| {
        log::warn!("could not read RAM file metadata: {e}");
        AppError::Invalid(tr!("RoALT couldn't read that file."))
    })?;
    if meta.len() > 32 * 1024 * 1024 {
        return Err(AppError::Invalid(tr!("That file is too big to be an AccountData.json.")));
    }
    let data = zeroize::Zeroizing::new(std::fs::read(&path).map_err(|e| {
        log::warn!("could not read RAM file: {e}");
        AppError::Invalid(tr!("RoALT couldn't read that file."))
    })?);
    if data.starts_with(RAM_HEADER) {
        return Err(AppError::Invalid(tr!(
            "This file is locked with a Roblox Account Manager password. Remove the password in Roblox Account Manager, then import again."
        )));
    }
    let entries = match crate::vault::unprotect_with(&data, RAM_ENTROPY)
        .inspect_err(|e| log::debug!("RAM file not DPAPI-readable: {e}"))
    {
        Ok(plain) => ram_accounts(&plain)?,
        Err(_) if data.trim_ascii_start().starts_with(b"[") || data.starts_with(b"\xEF\xBB\xBF") => {
            ram_accounts(&data)?
        }
        Err(_) => {
            return Err(AppError::Invalid(tr!(
                "RoALT couldn't decrypt this file. It must come from Roblox Account Manager on this PC, signed in as the same Windows user."
            )));
        }
    };
    let mut cookies = Vec::new();
    let mut failed = 0;
    for (cookie, extras) in entries {
        match cookie.as_deref().map(normalize_cookie) {
            Some(Ok(c)) => cookies.push((c, extras)),
            _ => failed += 1,
        }
    }
    if failed > 0 {
        log::debug!("RAM import: {failed} entries with a blank or malformed cookie");
    }
    let mut report = import_cookies(&app, &s, cookies).await?;
    report.failed += failed;
    Ok(report)
}

fn reveal_prompt() -> String {
    tr!("Confirm it's you to reveal a Roblox cookie.")
}

#[tauri::command]
pub async fn account_reveal_cookie(
    app: AppHandle,
    s: State<'_, App>,
    id: i64,
    password: Option<String>,
) -> Result<String> {
    reauth(&app, &s, password, &reveal_prompt()).await?;
    let cookie = stored_cookie(&s, id)?.expose().to_owned();
    throttle::record(&s.db, SecurityEventKind::CookieRevealed, Some(id), None);
    Ok(cookie)
}

#[tauri::command]
pub async fn account_copy_cookie(app: AppHandle, s: State<'_, App>, id: i64, password: Option<String>) -> Result<()> {
    reauth(&app, &s, password, &reveal_prompt()).await?;
    copy_secret(&app, &s, stored_cookie(&s, id)?)?;
    throttle::record(&s.db, SecurityEventKind::CookieCopied, Some(id), None);
    Ok(())
}

#[tauri::command]
pub async fn accounts_export_cookies(
    app: AppHandle,
    s: State<'_, App>,
    account_ids: Option<Vec<i64>>,
    password: Option<String>,
) -> Result<CookieExport> {
    reauth(&app, &s, password, &tr!("Confirm it's you to export Roblox cookies.")).await?;
    let mut found = Vec::new();
    let mut skipped = 0u32;
    for a in s.db.accounts()?.into_iter().filter(|a| account_ids.as_ref().is_none_or(|ids| ids.contains(&a.id))) {
        match stored_cookie(&s, a.id) {
            Ok(cookie) => found.push((a.username, cookie)),
            Err(e @ AppError::Locked) => return Err(e),
            Err(e) => {
                log::warn!("cookie export: account {} skipped: {e}", a.id);
                skipped += 1;
            }
        }
    }
    if found.is_empty() {
        return Err(crate::cookie_export::none_to_export());
    }
    let path = crate::cookie_export::write(&s.data_dir, &crate::cookie_export::lines(&found))?;
    log::info!("cookie export: {} account(s) written, {skipped} skipped", found.len());
    throttle::record(&s.db, SecurityEventKind::CookiesExported, None, Some(&found.len().to_string()));
    reveal(&app, &path);
    let forget = path.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(crate::cookie_export::DELETE_AFTER).await;
        crate::cookie_export::forget(&forget);
    });
    Ok(CookieExport {
        path: path.display().to_string(),
        count: found.len() as u32,
        skipped,
        deletes_at: now_ms() + crate::cookie_export::DELETE_AFTER.as_millis() as i64,
    })
}

#[tauri::command]
pub fn cookie_export_delete() -> u32 {
    crate::cookie_export::delete_all() as u32
}

#[tauri::command]
pub fn cookie_export_reveal(app: AppHandle) -> Result<()> {
    let path = crate::cookie_export::newest().ok_or_else(|| AppError::Invalid(tr!("The exported file is gone.")))?;
    reveal(&app, &path);
    Ok(())
}

fn reveal(app: &AppHandle, path: &std::path::Path) {
    use tauri_plugin_opener::OpenerExt;
    if let Err(e) = app.opener().reveal_item_in_dir(path) {
        log::warn!("could not show {} in Explorer: {e}", path.display());
    }
}
