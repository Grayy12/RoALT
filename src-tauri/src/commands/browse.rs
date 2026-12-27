use tauri::State;

use super::{now_ms, stored_cookie};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;
use crate::roblox_api::types::GameDetails;

pub(crate) fn cached_game(s: &App, place_id: i64) -> Option<GameInfo> {
    s.db.cache_get(&format!("game:{place_id}"), i64::MAX / 2, now_ms()).ok().flatten().and_then(|(json, _)| {
        serde_json::from_str::<GameInfo>(&json)
            .inspect_err(|e| log::debug!("cached game {place_id} unreadable: {e}"))
            .ok()
    })
}

pub(crate) fn cached_game_name(s: &App, place_id: i64) -> Option<String> {
    cached_game(s, place_id).map(|g| g.name)
}

#[tauri::command]
pub async fn game_info(s: State<'_, App>, place_id: i64) -> Result<GameInfo> {
    let key = format!("game:{place_id}");
    let ttl = s.db.settings()?.cache_minutes as i64 * 60_000;
    if let Some((json, _)) = s.db.cache_get(&key, ttl, now_ms())?
        && let Ok(info) = serde_json::from_str::<GameInfo>(&json)
            .inspect_err(|e| log::debug!("cached game {place_id} unreadable: {e}"))
    {
        return Ok(info);
    }
    let (universe, icons) =
        tokio::join!(s.api.place_universe(place_id), s.api.place_icons(std::slice::from_ref(&place_id)));
    let universe = universe?.ok_or(AppError::NotFound)?;
    let game =
        s.api.games(&[universe]).await?.into_iter().find(|g| g.universe_id == universe).ok_or(AppError::NotFound)?;
    let info = game_info_of(place_id, game, icons.ok().and_then(|mut i| i.remove(&place_id)));
    if info.icon_url.is_some() {
        let json = serde_json::to_string(&info).map_err(|e| AppError::Internal(e.to_string()))?;
        s.db.cache_put(&key, &json, now_ms())?;
    }
    Ok(info)
}

fn explore_session() -> &'static str {
    static SESSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SESSION.get_or_init(|| uuid::Uuid::new_v4().to_string())
}

pub(super) fn search_query(query: &str) -> Result<&str> {
    let q = query.trim();
    if !(2..=50).contains(&q.chars().count()) {
        return Err(AppError::Invalid(tr!("Type 2 to 50 characters to search for a game.")));
    }
    Ok(q)
}

#[tauri::command]
pub async fn games_search(s: State<'_, App>, query: String) -> Result<GameSearch> {
    let q = search_query(&query)?;
    let key = format!("search:{}", q.to_lowercase());
    let ttl = s.db.settings()?.cache_minutes as i64 * 60_000;
    if let Some((json, _)) = s.db.cache_get(&key, ttl, now_ms())?
        && let Ok(found) =
            serde_json::from_str::<GameSearch>(&json).inspect_err(|e| log::debug!("cached game search unreadable: {e}"))
    {
        return Ok(found);
    }
    let (mut games, players) = s.api.search(q, explore_session()).await?;
    let ids: Vec<i64> = games.iter().map(|g| g.universe_id).collect();
    let (icons, complete) = s.api.game_icons(&ids).await;
    for g in &mut games {
        g.icon_url = icons.get(&g.universe_id).cloned();
    }
    let found = GameSearch { games, players };
    if complete && !(found.games.is_empty() && found.players.is_empty()) {
        let json = serde_json::to_string(&found).map_err(|e| AppError::Internal(e.to_string()))?;
        s.db.cache_put(&key, &json, now_ms())?;
    }
    Ok(found)
}

#[tauri::command]
pub async fn games_popular(s: State<'_, App>) -> Result<Vec<GameSort>> {
    const KEY: &str = "popular";
    let ttl = s.db.settings()?.cache_minutes as i64 * 60_000;
    if let Some((json, _)) = s.db.cache_get(KEY, ttl, now_ms())?
        && let Ok(sorts) = serde_json::from_str::<Vec<GameSort>>(&json)
            .inspect_err(|e| log::debug!("cached popular games unreadable: {e}"))
    {
        return Ok(sorts);
    }
    let mut sorts = s.api.popular_games(explore_session()).await?;
    let mut ids: Vec<i64> = sorts.iter().flat_map(|s| s.games.iter().map(|g| g.universe_id)).collect();
    ids.sort_unstable();
    ids.dedup();
    let (icons, complete) = s.api.game_icons(&ids).await;
    for g in sorts.iter_mut().flat_map(|s| s.games.iter_mut()) {
        g.icon_url = icons.get(&g.universe_id).cloned();
    }
    if !sorts.is_empty() && complete {
        let json = serde_json::to_string(&sorts).map_err(|e| AppError::Internal(e.to_string()))?;
        s.db.cache_put(KEY, &json, now_ms())?;
    }
    Ok(sorts)
}

#[tauri::command]
pub async fn game_stats(s: State<'_, App>, universe_id: i64) -> Result<GameStats> {
    let key = format!("gamestats:{universe_id}");
    let ttl = s.db.settings()?.cache_minutes as i64 * 60_000;
    if let Some((json, _)) = s.db.cache_get(&key, ttl, now_ms())?
        && let Ok(stats) = serde_json::from_str::<GameStats>(&json)
            .inspect_err(|e| log::debug!("cached game stats {universe_id} unreadable: {e}"))
    {
        return Ok(stats);
    }
    let one = [universe_id];
    let (game, votes, passes, badges, age, archived, places) = tokio::join!(
        s.api.games(&one),
        s.api.game_votes(universe_id),
        s.api.game_passes(universe_id),
        s.api.game_badges(universe_id),
        s.api.age_rating(universe_id),
        s.api.universe_archived(universe_id),
        s.api.universe_places(universe_id)
    );
    let g = game?.into_iter().find(|g| g.universe_id == universe_id).ok_or(AppError::NotFound)?;
    let part = |what: &str, e: &AppError| log::info!("game {universe_id}: {what} not loaded: {e}");
    let votes = votes.inspect_err(|e| part("votes", e)).ok();
    let passes = passes.inspect_err(|e| part("passes", e)).ok();
    let badges = badges.inspect_err(|e| part("badges", e)).ok();
    let age = age.inspect_err(|e| part("age rating", e)).ok();
    let group_members = match g.group_id {
        Some(id) => match tokio::time::timeout(std::time::Duration::from_secs(3), s.api.group_members(id)).await {
            Ok(r) => r.inspect_err(|e| part("group", e)).ok().flatten(),
            Err(_) => None,
        },
        None => None,
    };
    let complete = votes.as_ref().is_some_and(Option::is_some)
        && passes.as_ref().is_some_and(|l| l.complete)
        && badges.as_ref().is_some_and(|l| l.complete)
        && age.is_some();
    let votes = votes.flatten();
    let stats = GameStats {
        universe_id,
        playing: g.playing,
        visits: g.visits,
        favourites: g.favourites,
        max_players: g.max_players,
        created: g.created,
        updated: g.updated,
        genre: g.genre,
        subgenre: g.subgenre,
        up_votes: votes.map(|v| v.0),
        down_votes: votes.map(|v| v.1),
        more_passes: passes.as_ref().is_some_and(|l| l.more),
        more_badges: badges.as_ref().is_some_and(|l| l.more),
        passes: passes.map(|l| l.items),
        badges: badges.map(|l| l.items),
        age_rating: age.flatten(),
        avatar_type: g.avatar_type,
        copying: g.copying,
        places: places.inspect_err(|e| part("places", e)).ok().filter(|l| !l.more).map(|l| l.items.len() as i64),
        servers: servers_estimate(g.playing, g.max_players),
        group_members,
        archived: archived.inspect_err(|e| part("universe", e)).ok().flatten(),
    };
    if complete {
        let json = serde_json::to_string(&stats).map_err(|e| AppError::Internal(e.to_string()))?;
        s.db.cache_put(&key, &json, now_ms())?;
    }
    Ok(stats)
}

pub(super) fn servers_estimate(playing: i64, max_players: i32) -> Option<i64> {
    let size = i64::from(max_players);
    (size > 0).then(|| (playing.max(0) + size - 1) / size)
}

#[tauri::command]
pub async fn player_stats(s: State<'_, App>, account_id: i64, user_id: i64) -> Result<PlayerStats> {
    if user_id <= 0 {
        return Err(AppError::NotFound);
    }
    let cookie = stored_cookie(&s, account_id)
        .inspect_err(|e| log::debug!("player {user_id}: no cookie for presence: {e}"))
        .ok();
    let presence = async {
        let c = cookie.as_ref()?;
        let p = s
            .api
            .presence(account_id, c, &[user_id])
            .await
            .inspect_err(|e| log::debug!("player {user_id}: presence not loaded: {e}"))
            .ok()?;
        p.into_iter().find(|p| p.user_id == user_id).map(|p| PlayerPresence {
            kind: p.user_presence_type,
            place: p.last_location.filter(|l| p.user_presence_type == 2 && !l.is_empty()),
        })
    };
    let key = format!("player:{user_id}");
    let ttl = s.db.settings()?.cache_minutes as i64 * 60_000;
    if let Some((json, _)) = s.db.cache_get(&key, ttl, now_ms())?
        && let Ok(mut stats) = serde_json::from_str::<PlayerStats>(&json)
            .inspect_err(|e| log::debug!("cached player {user_id} unreadable: {e}"))
    {
        stats.presence = presence.await;
        return Ok(stats);
    }
    let one = [user_id];
    let (user, counts, groups, badges, games, headshot, presence) = tokio::join!(
        s.api.user_details(0, None, user_id),
        s.api.social_counts(user_id),
        s.api.user_groups(user_id),
        s.api.roblox_badges(user_id),
        s.api.user_games(user_id),
        s.api.headshots(&one),
        presence
    );
    let u = user?;
    let part = |what: &str, e: &AppError| log::info!("player {user_id}: {what} not loaded: {e}");
    let counts = counts.inspect_err(|e| part("counts", e)).ok();
    let groups = groups.inspect_err(|e| part("groups", e)).ok();
    let badges = badges.inspect_err(|e| part("badges", e)).ok();
    let games = games.inspect_err(|e| part("games", e)).ok();
    let headshot_url = headshot.inspect_err(|e| part("headshot", e)).ok().and_then(|mut h| h.remove(&user_id));
    let complete =
        counts.is_some() && groups.is_some() && badges.is_some() && games.as_ref().is_some_and(|l| l.complete);
    let mut stats = PlayerStats {
        user_id,
        name: u.name,
        display_name: u.display_name,
        verified: u.has_verified_badge,
        banned: u.is_banned,
        created: u.created,
        headshot_url,
        friends: counts.map(|c| c.friends),
        followers: counts.map(|c| c.followers),
        following: counts.map(|c| c.following),
        presence: None,
        groups,
        badges,
        more_games: games.as_ref().is_some_and(|l| l.more),
        games: games.map(|l| l.items),
    };
    if complete {
        let json = serde_json::to_string(&stats).map_err(|e| AppError::Internal(e.to_string()))?;
        s.db.cache_put(&key, &json, now_ms())?;
    }
    stats.presence = presence;
    Ok(stats)
}

pub(super) fn game_info_of(place_id: i64, g: GameDetails, icon_url: Option<String>) -> GameInfo {
    GameInfo {
        place_id,
        universe_id: g.universe_id,
        root_place_id: g.root_place_id,
        name: g.name,
        creator: g.creator,
        playing: g.playing,
        visits: g.visits,
        max_players: g.max_players,
        icon_url,
        private_servers: g.private_servers,
    }
}
