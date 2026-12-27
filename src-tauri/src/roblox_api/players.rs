use std::collections::HashMap;
use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::images::is_rbxcdn;
use super::types::{
    AuthenticatedUser, CollectiblePage, Data, FriendOnline, FriendStatus, FriendStatusRow, GroupRoleRow, GroupRow,
    Holding, Listed, Presences, RobloxBadgeRow, SocialCounts, UserDetails, UserGamePage, UserPresence,
};
use super::{Client, csv, endpoints, field, json, paged, valid_ids, with_cursor};
use crate::error::{AppError, Result};
use crate::vault::Secret;

const MAX_INVENTORY_PAGES: usize = 50;
#[cfg(not(test))]
const PAGE_GAP: Duration = Duration::from_secs(1);
#[cfg(test)]
const PAGE_GAP: Duration = Duration::from_millis(1);

impl Client {
    pub async fn user_details(&self, account_id: i64, cookie: Option<&Secret>, user_id: i64) -> Result<UserDetails> {
        self.get(endpoints::USER, &endpoints::fill(endpoints::USER, user_id), account_id, cookie).await
    }

    pub async fn social_counts(&self, user_id: i64) -> Result<SocialCounts> {
        let count = move |route: &'static str| async move {
            field::<i64>(self.get(route, &endpoints::fill(route, user_id), 0, None).await?, "count")
        };
        let (friends, followers, following) = tokio::try_join!(
            count(endpoints::FRIENDS_COUNT),
            count(endpoints::FOLLOWERS_COUNT),
            count(endpoints::FOLLOWINGS_COUNT)
        )?;
        Ok(SocialCounts { friends, followers, following })
    }

    pub async fn presence(&self, account_id: i64, cookie: &Secret, user_ids: &[i64]) -> Result<Vec<UserPresence>> {
        let (url, mut out) = (endpoints::PRESENCE, Vec::new());
        for chunk in valid_ids(user_ids).chunks(50) {
            let body = serde_json::json!({ "userIds": chunk });
            let (_, bytes, _) = self.request(Method::POST, url, url, Some(&body), account_id, Some(cookie)).await?;
            out.extend(json::<Presences>(&bytes)?.user_presences);
        }
        Ok(out)
    }

    pub async fn users_by_name(&self, names: &[String]) -> Result<Vec<AuthenticatedUser>> {
        let (url, mut out) = (endpoints::USERS_BY_NAME, Vec::new());
        for chunk in names.chunks(200) {
            let body = serde_json::json!({ "usernames": chunk, "excludeBannedUsers": true });
            let (_, bytes, _) = self.request(Method::POST, url, url, Some(&body), 0, None).await?;
            out.extend(json::<Data<AuthenticatedUser>>(&bytes)?.data);
        }
        Ok(out)
    }

    pub async fn friends_online(&self, account_id: i64, cookie: &Secret, user_id: i64) -> Result<Vec<FriendOnline>> {
        let url = endpoints::fill(endpoints::FRIENDS_ONLINE, user_id);
        Ok(self.get::<Data<FriendOnline>>(endpoints::FRIENDS_ONLINE, &url, account_id, Some(cookie)).await?.data)
    }

    pub async fn friend_statuses(
        &self,
        account_id: i64,
        cookie: &Secret,
        user_id: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, FriendStatus>> {
        let route = endpoints::FRIEND_STATUSES;
        let mut out = HashMap::new();
        for chunk in valid_ids(ids).chunks(50) {
            let url = format!("{}?userIds={}", endpoints::fill(route, user_id), csv(chunk));
            let page: Data<FriendStatusRow> = self.get(route, &url, account_id, Some(cookie)).await?;
            out.extend(page.data.iter().map(|r| (r.id, FriendStatus::of(&r.status))));
        }
        Ok(out)
    }

    pub async fn request_friendship(&self, account_id: i64, cookie: &Secret, target: i64) -> Result<()> {
        let (route, body) = (endpoints::REQUEST_FRIENDSHIP, Value::Object(Default::default()));
        let url = endpoints::fill(route, target);
        self.request(Method::POST, route, &url, Some(&body), account_id, Some(cookie)).await.map(|_| ())
    }

    pub async fn accept_friend(&self, account_id: i64, cookie: &Secret, requester: i64) -> Result<()> {
        let (route, body) = (endpoints::ACCEPT_FRIEND, Value::Object(Default::default()));
        let url = endpoints::fill(route, requester);
        self.request(Method::POST, route, &url, Some(&body), account_id, Some(cookie)).await.map(|_| ())
    }

    pub async fn group_members(&self, group_id: i64) -> Result<Option<i64>> {
        let route = endpoints::GROUP;
        Ok(self.get::<GroupRow>(route, &endpoints::fill(route, group_id), 0, None).await?.member_count)
    }

    pub async fn user_groups(&self, user_id: i64) -> Result<Vec<crate::model::PlayerGroup>> {
        let route = endpoints::USER_GROUPS;
        let rows: Data<GroupRoleRow> = self.get(route, &endpoints::fill(route, user_id), 0, None).await?;
        let mut out: Vec<_> = rows
            .data
            .into_iter()
            .filter_map(|r| {
                let (g, role) = (r.group?, r.role.unwrap_or_default());
                Some(crate::model::PlayerGroup {
                    id: g.id?,
                    name: g.name.unwrap_or_default(),
                    role: role.name.unwrap_or_default(),
                    members: g.member_count.unwrap_or(0),
                })
            })
            .collect();
        out.sort_by_key(|g| std::cmp::Reverse(g.members));
        Ok(out)
    }

    pub async fn group_role(&self, user_id: i64, group_id: i64) -> Result<Option<i64>> {
        let route = endpoints::USER_GROUPS;
        let rows: Data<GroupRoleRow> = self.get(route, &endpoints::fill(route, user_id), 0, None).await?;
        Ok(rows
            .data
            .into_iter()
            .find(|r| r.group.as_ref().and_then(|g| g.id) == Some(group_id))
            .and_then(|r| r.role?.id))
    }

    pub async fn roblox_badges(&self, user_id: i64) -> Result<Vec<crate::model::RobloxBadge>> {
        let route = endpoints::ROBLOX_BADGES;
        let rows: Vec<RobloxBadgeRow> = self.get(route, &endpoints::fill(route, user_id), 0, None).await?;
        Ok(rows
            .into_iter()
            .filter_map(|b| {
                Some(crate::model::RobloxBadge {
                    id: b.id?,
                    name: b.name.unwrap_or_default(),
                    image_url: b.image_url.filter(|u| is_rbxcdn(u)),
                })
            })
            .collect())
    }

    pub async fn user_games(&self, user_id: i64) -> Result<Listed<crate::model::PlayerGame>> {
        let route = endpoints::USER_GAMES;
        paged("player games", 2, Duration::ZERO, |cursor| {
            let url = with_cursor(endpoints::fill(route, user_id), cursor);
            async move {
                let page: UserGamePage = self.get(route, &url, 0, None).await?;
                let rows = page.data.unwrap_or_default().into_iter().filter_map(|g| {
                    Some(crate::model::PlayerGame {
                        universe_id: g.id?,
                        place_id: g.root_place?.id?,
                        name: g.name.unwrap_or_default(),
                        visits: g.place_visits.unwrap_or(0),
                    })
                });
                Ok((rows.collect(), page.next_page_cursor))
            }
        })
        .await
    }

    pub async fn collectibles(&self, account_id: i64, cookie: &Secret, user_id: i64) -> Result<Listed<Holding>> {
        let route = endpoints::COLLECTIBLES;
        let rows = paged("limiteds", MAX_INVENTORY_PAGES, PAGE_GAP, |cursor| {
            let url = with_cursor(endpoints::fill(route, user_id), cursor);
            async move {
                let page: CollectiblePage = self.get(route, &url, account_id, Some(cookie)).await?;
                Ok((page.data.unwrap_or_default(), page.next_page_cursor))
            }
        })
        .await?;
        let mut held: Vec<Holding> = Vec::new();
        let mut at: HashMap<i64, usize> = HashMap::new();
        for r in rows.items {
            let Some(asset_id) = r.asset_id else { continue };
            match at.get(&asset_id) {
                Some(&i) => held[i].copies += 1,
                None => {
                    at.insert(asset_id, held.len());
                    held.push(Holding {
                        asset_id,
                        name: r.name.unwrap_or_default(),
                        copies: 1,
                        rap: r.recent_average_price.unwrap_or(0).max(0),
                    });
                }
            }
        }
        Ok(Listed { items: held, more: rows.more, complete: rows.complete })
    }
}

pub fn is_private_inventory(e: &AppError) -> bool {
    matches!(e, AppError::Roblox(m) if m == "HTTP 403")
}
