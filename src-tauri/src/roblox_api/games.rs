use std::collections::HashMap;
use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::types::{
    AgeRecommendation, BadgePage, Data, Game, GameDetails, IdPage, Listed, PassPage, UniverseRow, VoteRow,
};
use super::{Client, csv, endpoints, field, json, paged, types, valid_ids, with_cursor};
use crate::error::Result;
use crate::launcher::uri;

const MAX_LIST_PAGES: usize = 5;

impl Client {
    pub async fn universe_root_places(&self, universe_ids: &[i64]) -> Result<HashMap<i64, (i64, String)>> {
        Ok(self.games(universe_ids).await?.into_iter().map(|g| (g.universe_id, (g.root_place_id, g.name))).collect())
    }

    pub async fn place_universe(&self, place_id: i64) -> Result<Option<i64>> {
        if place_id <= 0 {
            return Ok(None);
        }
        let route = endpoints::PLACE_UNIVERSE;
        field(self.get(route, &endpoints::fill(route, place_id), 0, None).await?, "universeId")
    }

    pub async fn games(&self, universe_ids: &[i64]) -> Result<Vec<GameDetails>> {
        let mut out = Vec::new();
        for chunk in valid_ids(universe_ids).chunks(50) {
            let url = endpoints::fill(endpoints::GAMES, csv(chunk));
            let page: Data<Game> = self.get(endpoints::GAMES, &url, 0, None).await?;
            let (rows, before) = (page.data.len(), out.len());
            out.extend(page.data.into_iter().filter_map(|g| {
                let group_id = g.creator.as_ref().filter(|c| c.kind.as_deref() == Some("Group")).and_then(|c| c.id);
                let creator_verified = g.creator.as_ref().is_some_and(|c| c.verified);
                Some(GameDetails {
                    universe_id: g.id?,
                    root_place_id: g.root_place_id?,
                    name: g.name.unwrap_or_default(),
                    creator: g.creator.and_then(|c| c.name).unwrap_or_default(),
                    creator_verified,
                    group_id,
                    avatar_type: g
                        .universe_avatar_type
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .filter(|s| !s.is_empty()),
                    copying: g.copying_allowed,
                    playing: g.playing.unwrap_or_default(),
                    visits: g.visits.unwrap_or_default(),
                    max_players: g.max_players.unwrap_or_default(),
                    private_servers: g.create_vip_servers_allowed.unwrap_or_default(),
                    favourites: g.favorited_count.unwrap_or_default(),
                    created: g.created,
                    updated: g.updated,
                    genre: g.genre_l1.or(g.genre).filter(|s| !s.is_empty() && s != "All"),
                    subgenre: g.genre_l2.filter(|s| !s.is_empty()),
                })
            }));
            if out.len() - before < rows {
                log::debug!("games: {} of {rows} row(s) without id or rootPlaceId", rows - (out.len() - before));
            }
        }
        Ok(out)
    }

    pub async fn popular_games(&self, session_id: &str) -> Result<Vec<crate::model::GameSort>> {
        let url = endpoints::fill(endpoints::EXPLORE_SORTS, session_id);
        Ok(popular_of(self.get(endpoints::EXPLORE_SORTS, &url, 0, None).await?))
    }

    pub async fn search(
        &self,
        q: &str,
        session_id: &str,
    ) -> Result<(Vec<crate::model::PopularGame>, Vec<crate::model::UserRef>)> {
        let url = endpoints::fill(&endpoints::fill(endpoints::OMNI_SEARCH, uri::encode(q)), session_id);
        Ok(search_of(self.get(endpoints::OMNI_SEARCH, &url, 0, None).await?))
    }

    pub async fn game_votes(&self, universe_id: i64) -> Result<Option<(i64, i64)>> {
        let route = endpoints::GAME_VOTES;
        let rows: Data<VoteRow> = self.get(route, &endpoints::fill(route, universe_id), 0, None).await?;
        Ok(rows
            .data
            .into_iter()
            .find(|r| r.id == Some(universe_id))
            .map(|r| (r.up_votes.unwrap_or(0), r.down_votes.unwrap_or(0))))
    }

    pub async fn game_passes(&self, universe_id: i64) -> Result<Listed<crate::model::GamePass>> {
        let route = endpoints::GAME_PASSES;
        let mut list = paged("game passes", MAX_LIST_PAGES, Duration::ZERO, |token| {
            let mut url = endpoints::fill(route, universe_id);
            if let Some(t) = token {
                url.push_str("&pageToken=");
                url.push_str(&uri::encode(&t));
            }
            async move {
                let page: PassPage = self.get(route, &url, 0, None).await?;
                let rows = page.game_passes.unwrap_or_default().into_iter().filter_map(|p| {
                    Some(crate::model::GamePass {
                        id: p.id?,
                        name: p.display_name.or(p.name).unwrap_or_default(),
                        price: p.price.filter(|_| p.is_for_sale == Some(true)),
                        icon_url: None,
                    })
                });
                Ok((rows.collect(), page.next_page_token))
            }
        })
        .await?;
        let (icons, complete) =
            self.thumbnails(endpoints::PASS_ICONS, &list.items.iter().map(|p| p.id).collect::<Vec<_>>()).await;
        for p in &mut list.items {
            p.icon_url = icons.get(&p.id).cloned();
        }
        list.complete &= complete;
        Ok(list)
    }

    pub async fn game_badges(&self, universe_id: i64) -> Result<Listed<crate::model::GameBadge>> {
        let route = endpoints::GAME_BADGES;
        let mut list = paged("badges", MAX_LIST_PAGES, Duration::ZERO, |cursor| {
            let url = with_cursor(endpoints::fill(route, universe_id), cursor);
            async move {
                let page: BadgePage = self.get(route, &url, 0, None).await?;
                let rows =
                    page.data.unwrap_or_default().into_iter().filter(|b| b.enabled != Some(false)).filter_map(|b| {
                        let stats = b.statistics.unwrap_or_default();
                        Some(crate::model::GameBadge {
                            id: b.id?,
                            name: b.display_name.or(b.name).unwrap_or_default(),
                            awarded: stats.awarded_count.unwrap_or(0),
                            awarded_yesterday: stats.past_day_awarded_count.unwrap_or(0),
                            win_rate: stats
                                .win_rate_percentage
                                .filter(|r| r.is_finite())
                                .unwrap_or(0.0)
                                .clamp(0.0, 1.0),
                            icon_url: None,
                        })
                    });
                Ok((rows.collect(), page.next_page_cursor))
            }
        })
        .await?;
        let (icons, complete) =
            self.thumbnails(endpoints::BADGE_ICONS, &list.items.iter().map(|b| b.id).collect::<Vec<_>>()).await;
        for b in &mut list.items {
            b.icon_url = icons.get(&b.id).cloned();
        }
        list.complete &= complete;
        Ok(list)
    }

    pub async fn age_rating(&self, universe_id: i64) -> Result<Option<crate::model::AgeRating>> {
        let url = endpoints::AGE_RATING;
        let body = serde_json::json!({ "universeId": universe_id.to_string() });
        let (_, bytes, _) = self.request(Method::POST, url, url, Some(&body), 0, None).await?;
        let details = json::<AgeRecommendation>(&bytes)?.age_recommendation_details.unwrap_or_default();
        let Some(label) = details.summary.and_then(|s| s.age_recommendation) else { return Ok(None) };
        let Some(name) = label.display_name.filter(|n| !n.is_empty()) else { return Ok(None) };
        let descriptors = details
            .descriptor_usages
            .into_iter()
            .filter(|u| u.contains != Some(false))
            .filter_map(|u| u.descriptor?.display_name.filter(|n| !n.is_empty()))
            .collect();
        Ok(Some(crate::model::AgeRating { label: name, minimum_age: label.minimum_age, descriptors }))
    }

    pub async fn universe_archived(&self, universe_id: i64) -> Result<Option<bool>> {
        let route = endpoints::UNIVERSE;
        Ok(self.get::<UniverseRow>(route, &endpoints::fill(route, universe_id), 0, None).await?.is_archived)
    }

    pub async fn universe_places(&self, universe_id: i64) -> Result<Listed<i64>> {
        let route = endpoints::UNIVERSE_PLACES;
        paged("places", 2, Duration::ZERO, |cursor| {
            let url = with_cursor(endpoints::fill(route, universe_id), cursor);
            async move {
                let page: IdPage = self.get(route, &url, 0, None).await?;
                Ok((page.data.unwrap_or_default().into_iter().filter_map(|r| r.id).collect(), page.next_page_cursor))
            }
        })
        .await
    }
}

pub(super) fn popular_of(page: types::ExploreSorts) -> Vec<crate::model::GameSort> {
    page.sorts
        .into_iter()
        .filter(|s| s.content_type == "Games" && !s.sort_id.is_empty())
        .map(|s| crate::model::GameSort {
            id: s.sort_id,
            name: s.sort_display_name,
            games: s
                .games
                .into_iter()
                .filter(|g| !g.is_sponsored)
                .filter_map(|g| {
                    Some(crate::model::PopularGame {
                        universe_id: g.universe_id.filter(|&id| id > 0)?,
                        root_place_id: g.root_place_id.filter(|&id| id > 0)?,
                        name: g.name,
                        playing: g.player_count,
                        up_votes: g.total_up_votes,
                        down_votes: g.total_down_votes,
                        icon_url: None,
                    })
                })
                .collect(),
        })
        .filter(|s| !s.games.is_empty())
        .collect()
}

const SEARCH_GAMES: usize = 8;
const SEARCH_PLAYERS: usize = 3;

pub(super) fn search_of(v: Value) -> (Vec<crate::model::PopularGame>, Vec<crate::model::UserRef>) {
    let page: types::OmniSearch = serde_json::from_value(v).unwrap_or_default();
    let mut games = Vec::new();
    let mut players = Vec::new();
    for group in page.search_results {
        let rows = group.contents.into_iter();
        match group.content_group_type.as_str() {
            "Game" => games.extend(
                rows.filter_map(|c| serde_json::from_value::<types::ExploreGame>(c).ok())
                    .filter(|g| !g.is_sponsored)
                    .filter_map(|g| {
                        Some(crate::model::PopularGame {
                            universe_id: g.universe_id.filter(|&id| id > 0)?,
                            root_place_id: g.root_place_id.filter(|&id| id > 0)?,
                            name: g.name,
                            playing: g.player_count,
                            up_votes: g.total_up_votes,
                            down_votes: g.total_down_votes,
                            icon_url: None,
                        })
                    }),
            ),
            "User" => {
                players.extend(rows.filter_map(|c| serde_json::from_value::<types::OmniUser>(c).ok()).filter_map(|u| {
                    Some(crate::model::UserRef {
                        user_id: u.content_id.filter(|&id| id > 0)?,
                        username: Some(u.username).filter(|n| !n.is_empty())?,
                        display_name: u.display_name,
                    })
                }))
            }
            _ => {}
        }
    }
    let mut seen = std::collections::HashSet::new();
    games.retain(|g| seen.insert(g.universe_id));
    games.truncate(SEARCH_GAMES);
    players.truncate(SEARCH_PLAYERS);
    (games, players)
}
