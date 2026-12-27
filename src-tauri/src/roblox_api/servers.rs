use reqwest::Method;

use super::types::{PrivateServerList, ServerList, ShareLinkResolution, ShareLinkV2};
use super::{Client, endpoints, field, json};
use crate::error::{AppError, Result};
use crate::launcher::uri;
use crate::vault::Secret;

impl Client {
    pub async fn resolve_share_link(
        &self,
        account_id: i64,
        cookie: &Secret,
        code: &str,
        link_type: &str,
    ) -> Result<ShareLinkResolution> {
        let (url, body) = (endpoints::SHARE_LINK, serde_json::json!({ "linkId": code, "linkType": link_type }));
        let (_, bytes, _) = self.request(Method::POST, url, url, Some(&body), account_id, Some(cookie)).await?;
        json(&bytes)
    }

    pub async fn resolve_share_link_v2(&self, account_id: i64, cookie: &Secret, code: &str) -> Result<ShareLinkV2> {
        let (url, body) = (endpoints::SHARE_LINK_V2, serde_json::json!({ "linkId": code }));
        let (_, bytes, _) = self.request(Method::POST, url, url, Some(&body), account_id, Some(cookie)).await?;
        json(&bytes)
    }

    pub async fn join_refused(&self, account_id: i64, cookie: &Secret, place_id: i64) -> Result<bool> {
        const UNAUTHORIZED: i64 = 12;
        let url = endpoints::JOIN_GAME;
        let attempt = uuid::Uuid::new_v4().to_string();
        let body = serde_json::json!({ "placeId": place_id, "isTeleport": false, "gameJoinAttemptId": attempt });
        let (_, bytes, _) = self.request(Method::POST, url, url, Some(&body), account_id, Some(cookie)).await?;
        Ok(field::<i64>(json(&bytes)?, "status")? == UNAUTHORIZED)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn servers_public(
        &self,
        account_id: i64,
        cookie: Option<&Secret>,
        place_id: i64,
        order: crate::model::ServerOrder,
        exclude_full: bool,
        limit: u8,
        cursor: Option<&str>,
    ) -> Result<crate::model::ServerPage> {
        use crate::model::{GameServer, ServerOrder, ServerPage};
        if ![10, 25, 50, 100].contains(&limit) {
            return Err(AppError::Invalid(tr!("A server page holds 10, 25, 50 or 100 servers.")));
        }
        let order_by = match order {
            ServerOrder::OccupancyDesc => "OccupancyDesc",
            ServerOrder::OccupancyAsc => "OccupancyAsc",
            ServerOrder::Recommended => "Recommended",
            ServerOrder::BestLatency => "BestLatency",
        };
        let route = endpoints::SERVERS_PUBLIC;
        let mut url = format!(
            "{}?orderBy={order_by}&excludeFullGames={exclude_full}&limit={limit}",
            endpoints::fill(route, place_id)
        );
        if let Some(c) = cursor.filter(|c| !c.is_empty()) {
            url.push_str("&cursor=");
            url.push_str(&uri::encode(c));
        }
        let list: ServerList = self.get(route, &url, account_id, cookie).await?;
        if list.data.is_none() {
            log::debug!("servers_public: place {place_id} answer has no data");
        }
        let rows = list.data.unwrap_or_default();
        let total = rows.len();
        let servers: Vec<GameServer> = rows
            .into_iter()
            .filter_map(|r| {
                Some(GameServer {
                    id: r.id.filter(|id| crate::launcher::target::is_uuid(id))?,
                    playing: r.playing?,
                    max_players: r.max_players?,
                    fps: r.fps,
                    ping: r.ping,
                    friend_count: r.friend_count,
                })
            })
            .collect();
        if servers.len() < total {
            log::debug!("servers_public: place {place_id}: {} of {total} row(s) dropped", total - servers.len());
        }
        Ok(ServerPage { servers, next_cursor: list.next_page_cursor.filter(|c| !c.is_empty()) })
    }

    pub async fn private_servers(
        &self,
        account_id: i64,
        cookie: &Secret,
        place_id: i64,
        cursor: Option<&str>,
    ) -> Result<crate::model::PrivateServerPage> {
        use crate::launcher::target::is_uuid;
        use crate::model::{PrivateServer, PrivateServerPage};
        let route = endpoints::SERVERS_PRIVATE;
        let mut url = endpoints::fill(route, place_id) + "?sortOrder=Desc&excludeFullGames=false";
        if let Some(c) = cursor.filter(|c| !c.is_empty()) {
            url.push_str("&cursor=");
            url.push_str(&uri::encode(c));
        }
        let list: PrivateServerList = self.get(route, &url, account_id, Some(cookie)).await?;
        let rows = list.data.unwrap_or_default();
        let total = rows.len();
        let (mut bad_job, mut bad_code) = (0usize, 0usize);
        let servers: Vec<PrivateServer> = rows
            .into_iter()
            .filter_map(|r| {
                let (owner_id, owner_name) = r.owner.map_or((None, None), |o| (o.id, o.name));
                bad_job += usize::from(r.id.as_deref().is_some_and(|id| !is_uuid(id)));
                bad_code += usize::from(r.access_code.as_deref().is_some_and(|c| !is_uuid(c)));
                Some(PrivateServer {
                    vip_server_id: r.vip_server_id?,
                    name: r.name.unwrap_or_default(),
                    owner_id,
                    owner_name,
                    playing: r.playing.unwrap_or_default(),
                    max_players: r.max_players.unwrap_or_default(),
                    job_id: r.id.filter(|id| is_uuid(id)),
                    access_code: r.access_code.filter(|code| is_uuid(code)),
                })
            })
            .collect();
        if servers.len() < total || bad_job + bad_code > 0 {
            log::debug!(
                "private_servers: place {place_id}: {} of {total} row(s) without vipServerId, {bad_job} job id(s) and {bad_code} access code(s) not GUIDs",
                total - servers.len()
            );
        }
        Ok(PrivateServerPage {
            servers,
            next_cursor: list.next_page_cursor.filter(|c| !c.is_empty()),
            join_restricted: list.game_join_restricted.unwrap_or_default(),
        })
    }
}
