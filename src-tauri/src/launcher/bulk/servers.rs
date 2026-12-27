use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use tauri::Manager;
use uuid::Uuid;

use super::{Account, Run};
use crate::App;
use crate::error::{AppError, Result};
use crate::launcher::Join;
use crate::launcher::target::is_uuid;
use crate::model::{
    BulkRequest, GameServer, Instance, InstanceState, LaunchTarget, PrivateServer, SameServer, ServerOrder,
};
use crate::roblox_api::types::UserPresence;
use crate::vault::Secret;

const FOLLOW_WAIT: Duration = Duration::from_secs(90);

pub(super) fn server_choice(req: &BulkRequest) -> SameServer {
    if req.target == LaunchTarget::Home { SameServer::Off } else { req.same_server }
}

pub fn choose_server(servers: &[GameServer], n: usize) -> Option<String> {
    let n = i64::try_from(n).ok()?;
    let fullest = |spare: i64| {
        servers
            .iter()
            .filter(|s| is_uuid(&s.id) && s.playing >= 0)
            .filter(|s| i64::from(s.playing) + n + spare <= i64::from(s.max_players))
            .min_by_key(|s| std::cmp::Reverse(s.playing))
    };
    fullest(1).or_else(|| fullest(0)).map(|s| s.id.clone())
}

impl Run {
    pub(super) async fn same_server(&self, req: &BulkRequest) -> (Option<(i64, String)>, Option<i64>) {
        let Some((place_id, cookie)) = self.resolve_place(req).await else { return (None, None) };
        let s = self.app.state::<App>();
        let first = &self.accounts[0];
        if req.same_server == SameServer::FollowFirst {
            return (None, Some(place_id));
        }
        let n = self.accounts.len();
        let why = match pick_server(&s.api, first.id, &cookie, place_id, n).await {
            Ok(Some(job_id)) => return (Some((place_id, job_id)), None),
            Ok(None) => trn!(n, "No server had room for all {n} accounts", "No server had room for all {n} accounts"),
            Err(e) => tr!("The server list couldn't be read ({why})", why = e.message()),
        };
        self.note(tr!("{why}, so the rest follow the first account's server.", why = why));
        (None, Some(place_id))
    }

    async fn resolve_place(&self, req: &BulkRequest) -> Option<(i64, Secret)> {
        let s = self.app.state::<App>();
        let first = &self.accounts[0];
        let resolved = match crate::launcher::account_cookie(&s, first.id) {
            Ok(cookie) => {
                crate::launcher::resolve(&s.api, first.id, &cookie, &req.target).await.map(|(join, _)| (join, cookie))
            }
            Err(e) => Err(e),
        };
        match resolved {
            Ok((Join::Game { place_id, .. }, cookie)) => Some((place_id, cookie)),
            Ok(_) => None,
            Err(e) => {
                self.note(tr!(
                    "The target couldn't be checked ({why}), so each account joins on its own.",
                    why = e.message()
                ));
                None
            }
        }
    }

    pub(super) async fn spread(&self, req: &BulkRequest) -> Option<Spread> {
        let (place_id, cookie) = self.resolve_place(req).await?;
        let s = self.app.state::<App>();
        let order = match req.same_server {
            SameServer::Closest => ServerOrder::BestLatency,
            SameServer::MostFull => ServerOrder::OccupancyDesc,
            SameServer::MostEmpty => ServerOrder::OccupancyAsc,
            _ => ServerOrder::Recommended,
        };
        let public = match server_page(&s.api, self.accounts[0].id, &cookie, place_id, order).await {
            Ok(list) => fresh_first(spread_list(list, req.same_server), &self.recent_servers(place_id)),
            Err(e) => {
                self.note(tr!(
                    "The server list couldn't be read ({why}), so accounts were matched by Roblox on their own.",
                    why = e.message()
                ));
                VecDeque::new()
            }
        };
        Some(Spread { place_id, public })
    }

    fn recent_servers(&self, place_id: i64) -> HashSet<String> {
        let s = self.app.state::<App>();
        let since = crate::commands::now_ms() - RECENT_SERVER_MS;
        let mut recent: HashSet<String> =
            s.db.servers_since(place_id, since)
                .inspect_err(|e| log::debug!("bulk batch {}: server history unreadable: {e}", self.batch_id))
                .unwrap_or_default()
                .into_iter()
                .collect();
        recent
            .extend(s.tracker.list().into_iter().filter(|i| i.state != InstanceState::Exited).filter_map(|i| i.job_id));
        recent
    }

    pub(super) async fn spread_target(&self, a: &Account, sp: &mut Spread, req: &BulkRequest) -> LaunchTarget {
        if req.same_server == SameServer::OwnPrivate {
            match self.own_private(a, sp.place_id).await {
                Some(access_code) => return LaunchTarget::PrivateAccess { place_id: sp.place_id, access_code },
                None => self
                    .note(tr!("{name} has no private server of this game, so it joins a public one.", name = a.name)),
            }
        }
        match sp.public.pop_front() {
            Some(job_id) => LaunchTarget::Server { place_id: sp.place_id, job_id },
            None => {
                self.note(tr!(
                    "Not enough servers with room were listed, so the rest were matched by Roblox on their own."
                ));
                req.target.clone()
            }
        }
    }

    async fn own_private(&self, a: &Account, place_id: i64) -> Option<String> {
        let s = self.app.state::<App>();
        let cookie = crate::launcher::account_cookie(&s, a.id)
            .inspect_err(|e| {
                log::warn!("bulk batch {}: cookie of account {} could not be read: {e}", self.batch_id, a.id)
            })
            .ok()?;
        match s.api.private_servers(a.id, &cookie, place_id, None).await {
            Ok(page) if !page.join_restricted => own_server(&page.servers, a.user_id),
            Ok(_) => None,
            Err(e) => {
                log::warn!("bulk batch {}: private servers of account {} could not be read: {e}", self.batch_id, a.id);
                None
            }
        }
    }

    pub(super) async fn followed(
        &self,
        a: &Account,
        instance_id: &str,
        place_id: i64,
    ) -> std::result::Result<Option<(i64, String)>, String> {
        let known =
            |i: Instance| i.job_id.is_some() || matches!(i.state, InstanceState::Disconnected | InstanceState::Exited);
        if let Some(why) = self.wait(FOLLOW_WAIT, || self.instance(instance_id).is_none_or(known)).await {
            return Err(why);
        }
        let inst = self.instance(instance_id);
        if let Some(found) = inst.as_ref().and_then(|i| server_of(i.place_id, i.job_id.as_deref())) {
            return Ok(Some(found));
        }
        let s = self.app.state::<App>();
        let cookie = match crate::launcher::account_cookie(&s, a.id) {
            Ok(cookie) => cookie,
            Err(e) => {
                log::warn!("bulk batch {}: cookie of account {} could not be read: {e}", self.batch_id, a.id);
                return Ok(None);
            }
        };
        let rows = s.api.presence(a.id, &cookie, &[a.user_id]).await.unwrap_or_default();
        Ok(rows.iter().find(|p| p.user_id == a.user_id).and_then(|p| presence_server(p, place_id)))
    }
}

async fn pick_server(
    api: &crate::roblox_api::Client,
    account_id: i64,
    cookie: &Secret,
    place_id: i64,
    n: usize,
) -> Result<Option<String>> {
    Ok(choose_server(&server_page(api, account_id, cookie, place_id, ServerOrder::Recommended).await?, n))
}

pub fn emptiest(servers: &[GameServer], seats: usize, skip: &[String]) -> Option<GameServer> {
    let has_room = |s: &GameServer| {
        usize::try_from(s.max_players.saturating_sub(s.playing)).is_ok_and(|free| free >= seats.max(1))
    };
    servers
        .iter()
        .filter(|s| {
            is_uuid(&s.id) && s.playing >= 0 && has_room(s) && !skip.iter().any(|id| id.eq_ignore_ascii_case(&s.id))
        })
        .min_by_key(|s| (s.playing, s.ping.unwrap_or(i64::MAX)))
        .cloned()
}

pub(crate) async fn server_page(
    api: &crate::roblox_api::Client,
    account_id: i64,
    cookie: &Secret,
    place_id: i64,
    order: ServerOrder,
) -> Result<Vec<GameServer>> {
    let list = |order| api.servers_public(account_id, Some(cookie), place_id, order, true, 100, None);
    let page = match list(order).await {
        Err(AppError::Invalid(_)) => list(ServerOrder::OccupancyDesc).await?,
        r => r?,
    };
    Ok(page.servers)
}

pub(super) struct Spread {
    place_id: i64,
    public: VecDeque<String>,
}

pub fn spread_list(mut servers: Vec<GameServer>, mode: SameServer) -> VecDeque<String> {
    match mode {
        SameServer::MostFull => servers.sort_by_key(|s| std::cmp::Reverse(s.playing)),
        SameServer::MostEmpty => servers.sort_by_key(|s| s.playing),
        _ => {}
    }
    spread_servers(&servers, matches!(mode, SameServer::RandomPublic | SameServer::OwnPrivate))
}

const RECENT_SERVER_MS: i64 = 3_600_000;

pub fn fresh_first(servers: VecDeque<String>, recent: &HashSet<String>) -> VecDeque<String> {
    let is_recent = |id: &String| recent.iter().any(|r| r.eq_ignore_ascii_case(id));
    let (old, fresh): (Vec<String>, Vec<String>) = servers.into_iter().partition(is_recent);
    fresh.into_iter().chain(old).collect()
}

pub fn spread_servers(servers: &[GameServer], shuffle: bool) -> VecDeque<String> {
    let mut seen = HashSet::new();
    let mut ids: Vec<String> = servers
        .iter()
        .filter(|s| is_uuid(&s.id) && s.playing >= 0 && i64::from(s.playing) + 2 <= i64::from(s.max_players))
        .filter(|s| seen.insert(s.id.as_str()))
        .map(|s| s.id.clone())
        .collect();
    if shuffle {
        ids.sort_by_cached_key(|_| Uuid::new_v4().as_u128());
    }
    ids.into()
}

pub(super) fn own_server(servers: &[PrivateServer], user_id: i64) -> Option<String> {
    servers.iter().filter(|p| p.owner_id == Some(user_id)).find_map(|p| p.access_code.clone())
}

pub(super) fn presence_server(p: &UserPresence, place_id: i64) -> Option<(i64, String)> {
    const IN_GAME: i64 = 2;
    let same_game = p.place_id == Some(place_id) || p.root_place_id == Some(place_id);
    if p.user_presence_type == IN_GAME && same_game { server_of(p.place_id, p.game_id.as_deref()) } else { None }
}

pub(super) fn server_of(place_id: Option<i64>, job_id: Option<&str>) -> Option<(i64, String)> {
    let job_id = job_id.filter(|j| is_uuid(j))?;
    Some((place_id.filter(|&p| p > 0)?, job_id.to_owned()))
}

pub(super) fn target_for(given: &LaunchTarget, server: Option<&(i64, String)>) -> LaunchTarget {
    match server {
        Some((place_id, job_id)) => LaunchTarget::Server { place_id: *place_id, job_id: job_id.clone() },
        None => given.clone(),
    }
}
