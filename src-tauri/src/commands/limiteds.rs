use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use super::sign_in::record_cookie_error;
use super::{not_too_many, now_ms, stored_cookie};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;
use crate::roblox_api::types::Holding;
use crate::vault::Secret;

#[tauri::command]
pub async fn player_value(
    app: AppHandle,
    s: State<'_, App>,
    account_id: i64,
    user_id: i64,
    refresh: bool,
) -> Result<PlayerValue> {
    if user_id <= 0 {
        return Err(AppError::NotFound);
    }
    let ttl = s.db.settings()?.cache_minutes as i64 * 60_000;
    let fresh = if refresh { None } else { kept_holdings(&s, user_id, ttl)? };
    let counted = fresh.is_none();
    let held = match fresh {
        Some(h) => h,
        None => {
            let cookie = stored_cookie(&s, account_id)?;
            match count_limiteds(&s, account_id, &cookie, user_id, refresh, || true).await {
                Ok(Some(h)) => h,
                Ok(None) => match kept_holdings(&s, user_id, i64::MAX / 2)? {
                    Some(h) => h,
                    None => return Ok(PlayerValue { private: false, busy: true, value: None }),
                },
                Err(e) if crate::roblox_api::is_private_inventory(&e) => {
                    return Ok(PlayerValue { private: true, busy: false, value: None });
                }
                Err(e) => {
                    record_cookie_error(&app, &s, account_id, &e)?;
                    return Err(e);
                }
            }
        }
    };
    let rolimons =
        if s.db.settings()?.rolimons_values { crate::rolimons::items(&s.db, now_ms(), counted).await } else { None };
    Ok(PlayerValue { private: false, busy: false, value: Some(value_of(&held, rolimons.as_deref())) })
}

#[derive(Serialize, Deserialize)]
pub(super) struct Holdings {
    pub(super) fetched_at: i64,
    pub(super) partial: bool,
    pub(super) items: Vec<Holding>,
}

static COUNTING: std::sync::LazyLock<tokio::sync::Mutex<()>> = std::sync::LazyLock::new(Default::default);

fn kept_holdings(s: &App, user_id: i64, max_age: i64) -> Result<Option<Holdings>> {
    let Some((json, _)) = s.db.cache_get(&format!("value:{user_id}"), max_age, now_ms())? else { return Ok(None) };
    Ok(serde_json::from_str(&json).inspect_err(|e| log::debug!("kept limiteds of user {user_id} unreadable: {e}")).ok())
}

async fn count_limiteds(
    s: &App,
    account_id: i64,
    cookie: &Secret,
    user_id: i64,
    wait: bool,
    keep: impl Fn() -> bool,
) -> Result<Option<Holdings>> {
    let _one = if wait {
        COUNTING.lock().await
    } else {
        match COUNTING.try_lock() {
            Ok(g) => g,
            Err(_) => return Ok(None),
        }
    };
    let list = s.api.collectibles(account_id, cookie, user_id).await?;
    if !list.complete
        && let Some(old) = kept_holdings(s, user_id, i64::MAX / 2)?
    {
        log::info!("user {user_id}: count cut short, the last one stays");
        return Ok(Some(old));
    }
    let held = Holdings { fetched_at: now_ms(), partial: list.more, items: list.items };
    if keep() {
        let json = serde_json::to_string(&held).map_err(|e| AppError::Internal(e.to_string()))?;
        s.db.cache_put(&format!("value:{user_id}"), &json, held.fetched_at)?;
    }
    Ok(Some(held))
}

#[tauri::command]
pub async fn account_value(app: AppHandle, s: State<'_, App>, id: i64, refresh: bool) -> Result<Option<AccountValue>> {
    let a = s.db.account(id)?;
    let held = if refresh {
        let cookie = stored_cookie(&s, id)?;
        let still_here = || s.db.account(id).is_ok_and(|now| now.user_id == a.user_id);
        match count_limiteds(&s, id, &cookie, a.user_id, true, still_here).await {
            Ok(Some(h)) => h,
            Ok(None) => return Ok(None),
            Err(e) => {
                record_cookie_error(&app, &s, id, &e)?;
                return Err(e);
            }
        }
    } else {
        let Some(h) = kept_holdings(&s, a.user_id, i64::MAX / 2)? else { return Ok(None) };
        h
    };
    let rolimons =
        if s.db.settings()?.rolimons_values { crate::rolimons::items(&s.db, now_ms(), refresh).await } else { None };
    Ok(Some(value_of(&held, rolimons.as_deref())))
}

#[tauri::command]
pub async fn accounts_values(s: State<'_, App>, ids: Vec<i64>) -> Result<Vec<(i64, Option<AccountValue>)>> {
    not_too_many(&ids)?;
    let kept = s.db.accounts_cached("value:", Some(ids.as_slice()))?;
    let rolimons =
        if s.db.settings()?.rolimons_values { crate::rolimons::items(&s.db, now_ms(), false).await } else { None };
    Ok(kept
        .into_iter()
        .map(|(id, user_id, cached)| {
            let held = cached.and_then(|(json, _)| {
                serde_json::from_str::<Holdings>(&json)
                    .inspect_err(|e| log::debug!("kept limiteds of user {user_id} unreadable: {e}"))
                    .ok()
            });
            (id, held.map(|h| value_of(&h, rolimons.as_deref())))
        })
        .collect())
}

#[tauri::command]
pub async fn market_items(s: State<'_, App>) -> Result<Option<Market>> {
    if !s.db.settings()?.rolimons_values {
        return Ok(None);
    }
    let Some((at, items)) = crate::rolimons::list(&s.db, now_ms(), true).await else {
        return Ok(Some(Market { fetched_at: None, items: Vec::new() }));
    };
    Ok(Some(Market { fetched_at: Some(at), items: items.iter().map(|(id, item)| (*id, item.clone())).collect() }))
}

#[tauri::command]
pub async fn asset_thumbnails(s: State<'_, App>, mut ids: Vec<i64>) -> Result<Vec<(i64, String)>> {
    ids.truncate(200);
    Ok(s.api.asset_thumbnails(&ids).await?.into_iter().collect())
}

pub(super) const TOP_ITEMS: usize = 10;

pub(super) fn value_of(held: &Holdings, rolimons: Option<&crate::rolimons::Items>) -> AccountValue {
    let mut items: Vec<LimitedItem> = held
        .items
        .iter()
        .map(|h| LimitedItem {
            asset_id: h.asset_id,
            name: h.name.clone(),
            copies: h.copies,
            rap: h.rap,
            rolimons: rolimons.and_then(|r| r.get(&h.asset_id)).cloned(),
        })
        .collect();
    let worth = |i: &LimitedItem| i.rolimons.as_ref().and_then(|r| r.value).unwrap_or(i.rap);
    let total = |each: &dyn Fn(&LimitedItem) -> i64| {
        items.iter().map(|i| each(i).saturating_mul(i64::from(i.copies))).fold(0i64, i64::saturating_add)
    };
    let (rap, value) = (total(&|i| i.rap), rolimons.map(|_| total(&worth)));
    let count = items.iter().map(|i| i.copies).fold(0u32, u32::saturating_add);
    items.sort_by(|a, b| worth(b).cmp(&worth(a)).then(b.copies.cmp(&a.copies)).then_with(|| a.name.cmp(&b.name)));
    items.truncate(TOP_ITEMS);
    AccountValue { count, rap, value, top: items, partial: held.partial, fetched_at: held.fetched_at }
}
