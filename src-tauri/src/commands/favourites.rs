use tauri::{AppHandle, Emitter, Manager, State};

use super::settings::set_settings_on_main;
use super::{FAVOURITE_AAD, check_fps, not_too_many, unlocked};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;

pub(crate) fn favourite_accounts(s: &App, f: &Favourite) -> Result<Vec<i64>> {
    favourite_members(&s.db, &f.account_ids, &f.options)
}

pub(crate) fn favourite_members(
    db: &crate::storage::Db,
    account_ids: &[i64],
    options: &crate::model::FavouriteOptions,
) -> Result<Vec<i64>> {
    let mut ids = account_ids.to_vec();
    if !options.group_ids.is_empty() {
        let members = db.accounts()?.into_iter().filter(|a| a.group_ids.iter().any(|g| options.group_ids.contains(g)));
        for a in members {
            if !ids.contains(&a.id) {
                ids.push(a.id);
            }
        }
    }
    Ok(ids)
}

pub(crate) fn favourite_of(s: &App, row: crate::storage::FavouriteRow) -> Result<Favourite> {
    let json = s.vault.decrypt(FAVOURITE_AAD, &row.target)?;
    let target = serde_json::from_slice(&json).map_err(|e| {
        log::warn!("favourite {} target unreadable: {:?} at {}:{}", row.id, e.classify(), e.line(), e.column());
        AppError::Crypto
    })?;
    Ok(Favourite {
        id: row.id,
        name: row.name,
        target,
        account_ids: row.account_ids,
        in_tray: row.in_tray,
        sort_order: row.sort_order,
        options: row.options,
    })
}

#[tauri::command(async)]
pub fn favourites_list(s: State<'_, App>) -> Result<Vec<Favourite>> {
    s.db.favourites()?.into_iter().map(|r| favourite_of(&s, r)).collect()
}

#[tauri::command]
pub fn favourite_save(app: AppHandle, s: State<'_, App>, input: FavouriteInput) -> Result<Favourite> {
    not_too_many(&input.account_ids)?;
    let json =
        zeroize::Zeroizing::new(serde_json::to_vec(&input.target).map_err(|e| AppError::Internal(e.to_string()))?);
    let blob = s.vault.encrypt(FAVOURITE_AAD, &json)?;
    if let Some(o) = &input.options {
        if let Some(fps) = o.fps_cap {
            check_fps(fps)?;
        }
        not_too_many(&o.group_ids)?;
        if let Some(p) = &o.profile {
            crate::performance::check(p, &s.db.settings()?)?;
        }
    }
    if let Some(o) = &input.options {
        let had = match input.id {
            Some(id) => {
                s.db.favourites()?.into_iter().find(|f| f.id == id).map(|f| f.options.hotkey).unwrap_or_default()
            }
            None => String::new(),
        };
        let key = o.hotkey.trim();
        let changed: &[&str] = if key.is_empty() || key == had.trim() { &[] } else { &[key] };
        crate::hotkeys::try_change(&app, None, Some((input.id, key)), changed)?;
    }
    let saved = s.db.save_favourite(input.id, &input.name, &blob, &input.account_ids, input.in_tray).and_then(|id| {
        if let Some(o) = &input.options {
            s.db.set_favourite_options(id, o)?;
        }
        Ok(id)
    });
    crate::hotkeys::sync(&app);
    let id = saved?;
    crate::tray::refresh(&app);
    let row = s.db.favourites()?.into_iter().find(|f| f.id == id).ok_or(AppError::NotFound)?;
    favourite_of(&s, row)
}

pub(crate) fn apply_favourite_profile(app: &AppHandle, profile: Option<&crate::performance::Profile>) -> Result<()> {
    let Some(p) = profile else { return Ok(()) };
    let mut patch = crate::performance::patch_of(p);
    if let Some(a) = &mut patch.adaptive {
        a.background.affinity = app.state::<App>().db.settings()?.adaptive.background.affinity;
    }
    set_settings_on_main(app, patch)?;
    let _ = app.emit("settings://changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn favourite_apply_profile(app: AppHandle, s: State<'_, App>, id: i64) -> Result<()> {
    let row = s.db.favourites()?.into_iter().find(|f| f.id == id).ok_or(AppError::NotFound)?;
    apply_favourite_profile(&app, row.options.profile.as_ref())
}

#[tauri::command(async)]
pub fn favourite_remove(app: AppHandle, s: State<'_, App>, id: i64) -> Result<()> {
    unlocked(&s)?;
    s.db.remove_favourite(id)?;
    crate::timetable::changed(&app);
    crate::shortcuts::forget(&s, id);
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = crate::hotkeys::sync(&h);
    });
    crate::tray::refresh(&app);
    Ok(())
}

#[tauri::command(async)]
pub fn favourites_reorder(app: AppHandle, s: State<'_, App>, ids: Vec<i64>) -> Result<()> {
    unlocked(&s)?;
    not_too_many(&ids)?;
    s.db.reorder_favourites(&ids)?;
    crate::tray::refresh(&app);
    Ok(())
}
