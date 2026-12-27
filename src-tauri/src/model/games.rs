use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::players::UserRef;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ServerOrder {
    OccupancyDesc,
    OccupancyAsc,
    Recommended,
    BestLatency,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameServer {
    pub id: String,
    pub playing: i32,
    pub max_players: i32,
    pub fps: Option<f64>,
    pub ping: Option<i64>,
    pub friend_count: Option<i32>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ServerPage {
    pub servers: Vec<GameServer>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameInfo {
    pub place_id: i64,
    pub universe_id: i64,
    pub root_place_id: i64,
    pub name: String,
    pub creator: String,
    pub playing: i64,
    pub visits: i64,
    pub max_players: i32,
    pub icon_url: Option<String>,
    pub private_servers: bool,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PrivateServer {
    pub vip_server_id: i64,
    pub name: String,
    pub owner_id: Option<i64>,
    pub owner_name: Option<String>,
    pub playing: i32,
    pub max_players: i32,
    pub job_id: Option<String>,
    pub access_code: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PrivateServerPage {
    pub servers: Vec<PrivateServer>,
    pub next_cursor: Option<String>,
    pub join_restricted: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameSort {
    pub id: String,
    pub name: String,
    pub games: Vec<PopularGame>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PopularGame {
    pub universe_id: i64,
    pub root_place_id: i64,
    pub name: String,
    pub playing: i64,
    pub up_votes: i64,
    pub down_votes: i64,
    pub icon_url: Option<String>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameSearch {
    pub games: Vec<PopularGame>,
    pub players: Vec<UserRef>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameStats {
    pub universe_id: i64,
    pub playing: i64,
    pub visits: i64,
    pub favourites: i64,
    pub max_players: i32,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub genre: Option<String>,
    pub subgenre: Option<String>,
    pub up_votes: Option<i64>,
    pub down_votes: Option<i64>,
    pub passes: Option<Vec<GamePass>>,
    pub badges: Option<Vec<GameBadge>>,
    pub more_passes: bool,
    pub more_badges: bool,
    pub age_rating: Option<AgeRating>,
    pub avatar_type: Option<String>,
    pub copying: Option<bool>,
    pub places: Option<i64>,
    pub servers: Option<i64>,
    pub group_members: Option<i64>,
    pub archived: Option<bool>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgeRating {
    pub label: String,
    pub minimum_age: Option<i64>,
    pub descriptors: Vec<String>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GamePass {
    pub id: i64,
    pub name: String,
    pub price: Option<i64>,
    pub icon_url: Option<String>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameBadge {
    pub id: i64,
    pub name: String,
    pub awarded: i64,
    pub awarded_yesterday: i64,
    pub win_rate: f64,
    pub icon_url: Option<String>,
}
