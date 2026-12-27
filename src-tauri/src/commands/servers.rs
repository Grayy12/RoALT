use tauri::{AppHandle, State};

use super::sign_in::record_cookie_error;
use super::{presence_of, stored_cookie};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;

#[tauri::command]
pub async fn target_place(
    app: AppHandle,
    s: State<'_, App>,
    target: LaunchTarget,
    account_id: Option<i64>,
) -> Result<i64> {
    let no_game = || AppError::Invalid(tr!("That link doesn't lead to a game."));
    match &target {
        LaunchTarget::Place { place_id, .. }
        | LaunchTarget::Server { place_id, .. }
        | LaunchTarget::PrivateLink { place_id, .. }
        | LaunchTarget::PrivateAccess { place_id, .. } => Ok(*place_id),
        LaunchTarget::Universe { universe_id } => crate::launcher::root_place(&s.api, *universe_id).await,
        LaunchTarget::ShareLink { .. } | LaunchTarget::ShareLinkV2 { .. } => {
            let id = account_id
                .ok_or_else(|| AppError::Invalid(tr!("Pick an account first: share links open as an account.")))?;
            let cookie = stored_cookie(&s, id)?;
            match crate::launcher::resolve(&s.api, id, &cookie, &target).await {
                Ok((join, _)) => join.place_id().ok_or_else(no_game),
                Err(e) => {
                    record_cookie_error(&app, &s, id, &e)?;
                    Err(e)
                }
            }
        }
        LaunchTarget::FollowUser { .. } | LaunchTarget::Home => Err(no_game()),
    }
}

#[tauri::command]
pub async fn private_servers_list(
    app: AppHandle,
    s: State<'_, App>,
    place_id: i64,
    account_id: i64,
    cursor: Option<String>,
) -> Result<PrivateServerPage> {
    let cookie = stored_cookie(&s, account_id)?;
    let page = s.api.private_servers(account_id, &cookie, place_id, cursor.as_deref()).await;
    if let Err(e) = &page {
        record_cookie_error(&app, &s, account_id, e)?;
    }
    page
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn servers_list(
    app: AppHandle,
    s: State<'_, App>,
    place_id: i64,
    order: ServerOrder,
    exclude_full: bool,
    limit: u8,
    cursor: Option<String>,
    account_id: Option<i64>,
) -> Result<ServerPage> {
    let cookie = account_id.map(|id| stored_cookie(&s, id)).transpose()?;
    let id = account_id.unwrap_or(0);
    let page = s.api.servers_public(id, cookie.as_ref(), place_id, order, exclude_full, limit, cursor.as_deref()).await;
    if let (Err(e), Some(id)) = (&page, account_id) {
        record_cookie_error(&app, &s, id, e)?;
    }
    page
}

#[tauri::command]
pub async fn servers_emptiest(
    app: AppHandle,
    s: State<'_, App>,
    place_id: i64,
    account_ids: Vec<i64>,
) -> Result<GameServer> {
    let asker = *account_ids.first().ok_or_else(|| AppError::Invalid(tr!("Pick at least one account.")))?;
    let cookie = stored_cookie(&s, asker)?;
    let page = s.api.servers_public(asker, Some(&cookie), place_id, ServerOrder::OccupancyAsc, true, 100, None).await;
    if let Err(e) = &page {
        record_cookie_error(&app, &s, asker, e)?;
    }
    let joined: Vec<String> = s
        .tracker
        .list()
        .into_iter()
        .filter(|i| i.state != InstanceState::Exited && account_ids.contains(&i.account_id))
        .filter_map(|i| i.job_id)
        .collect();
    crate::launcher::bulk::emptiest(&page?.servers, account_ids.len(), &joined)
        .ok_or_else(|| AppError::Invalid(tr!("No public server has room for all the chosen accounts right now.")))
}

fn presence_kind(s: Option<&str>) -> PresenceKind {
    match s {
        Some("InGame") => PresenceKind::InGame,
        Some("Online") => PresenceKind::Online,
        Some("InStudio") => PresenceKind::Studio,
        Some("Offline") => PresenceKind::Offline,
        None => PresenceKind::Unknown,
        Some(other) => {
            log::debug!("unrecognised friend presence {other:?}");
            PresenceKind::Unknown
        }
    }
}

#[tauri::command]
pub async fn join_candidates(app: AppHandle, s: State<'_, App>, account_id: i64) -> Result<Vec<JoinCandidate>> {
    let me = s.db.account(account_id)?;
    let cookie = stored_cookie(&s, account_id)?;
    let friends = match s.api.friends_online(account_id, &cookie, me.user_id).await {
        Ok(f) => f,
        Err(e) if record_cookie_error(&app, &s, account_id, &e)? => return Err(e),
        Err(e) => {
            log::info!("friends online for account {account_id} failed: {e}");
            Vec::new()
        }
    };
    let mut out: Vec<JoinCandidate> = friends
        .into_iter()
        .map(|f| {
            let p = f.presence.unwrap_or_default();
            JoinCandidate {
                user_id: f.id,
                username: f.name,
                display_name: f.display_name,
                account_id: None,
                presence: Presence {
                    kind: presence_kind(p.user_presence_type.as_deref()),
                    last_location: p.last_location,
                    place_id: p.place_id,
                    root_place_id: p.root_place_id,
                    universe_id: p.universe_id,
                    game_id: p.game_instance_id,
                },
            }
        })
        .collect();
    use futures_util::stream::{self, StreamExt};
    let others: Vec<_> =
        s.db.accounts()?
            .into_iter()
            .filter(|a| a.id != account_id && a.status == AccountStatus::Valid)
            .filter_map(|a| match stored_cookie(&s, a.id) {
                Ok(c) => Some((a, c)),
                Err(e) => {
                    log::debug!("join candidates: cookie of account {} unusable: {e}", a.id);
                    None
                }
            })
            .collect();
    let api = &s.api;
    let resolved: Vec<Option<JoinCandidate>> = stream::iter(others)
        .map(|(a, c)| async move {
            let rows = api.presence(a.id, &c, &[a.user_id]).await.ok()?;
            let p = rows.into_iter().find(|p| p.user_id == a.user_id)?;
            Some(JoinCandidate {
                user_id: a.user_id,
                username: a.username,
                display_name: a.display_name,
                account_id: Some(a.id),
                presence: presence_of(p),
            })
        })
        .buffer_unordered(8)
        .collect()
        .await;
    for cand in resolved.into_iter().flatten() {
        out.retain(|f| f.user_id != cand.user_id);
        out.push(cand);
    }
    Ok(out)
}
