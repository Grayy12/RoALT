use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::performance::Gpu;

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[ts(export)]
pub enum LaunchTarget {
    Place { place_id: i64, launch_data: Option<String> },
    Server { place_id: i64, job_id: String },
    PrivateLink { place_id: i64, link_code: String },
    PrivateAccess { place_id: i64, access_code: String },
    ShareLink { code: String, link_type: String },
    ShareLinkV2 { code: String },
    Universe { universe_id: i64 },
    FollowUser { user_id: i64 },
    Home,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[ts(export)]
pub enum ParsedInput {
    Target { target: LaunchTarget },
    JobIdOnly { job_id: String },
    Username { name: String },
    Invalid { reason: String },
    Unsupported { reason: String },
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Favourite {
    pub id: i64,
    pub name: String,
    pub target: LaunchTarget,
    pub account_ids: Vec<i64>,
    pub in_tray: bool,
    pub sort_order: i64,
    pub options: FavouriteOptions,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct FavouriteOptions {
    pub same_server: Option<SameServer>,
    pub fps_cap: Option<u32>,
    pub group_ids: Vec<i64>,
    pub hotkey: String,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<crate::performance::Profile>,
}

#[derive(Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ShortcutPlace {
    Desktop,
    Start,
}

#[derive(Deserialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FavouriteInput {
    #[ts(optional)]
    pub id: Option<i64>,
    pub name: String,
    pub target: LaunchTarget,
    pub account_ids: Vec<i64>,
    pub in_tray: bool,
    #[ts(optional)]
    pub options: Option<FavouriteOptions>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LaunchInfo {
    pub account_id: i64,
    pub pid: u32,
    pub browser_tracker_id: i64,
    pub place_id: Option<i64>,
    pub started_at: i64,
    pub via_bootstrapper: bool,
    pub warning: Option<String>,
    pub fps_cap: Option<u32>,
    #[serde(skip)]
    #[ts(skip)]
    pub fps_in_force: Option<u16>,
    #[serde(skip)]
    #[ts(skip)]
    pub fps_source: FpsSource,
    #[serde(skip)]
    #[ts(skip)]
    pub pid_start: Option<u64>,
    #[serde(skip)]
    #[ts(skip)]
    pub universe_id: Option<i64>,
    #[serde(skip)]
    #[ts(skip)]
    pub gpu: Option<Gpu>,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FpsSource {
    Explicit,
    Own,
    Profile,
    Rule,
    Group,
    Global,
    Tuner,
    #[default]
    Roblox,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SameServer {
    #[default]
    Off,
    PickFirst,
    FollowFirst,
    OwnPrivate,
    RandomPublic,
    Closest,
    MostFull,
    MostEmpty,
}

impl SameServer {
    pub fn spreads(self) -> bool {
        matches!(self, Self::OwnPrivate | Self::RandomPublic | Self::Closest | Self::MostFull | Self::MostEmpty)
    }
}

#[derive(Deserialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BulkRequest {
    pub account_ids: Vec<i64>,
    pub target: LaunchTarget,
    pub delay_ms: u32,
    pub same_server: SameServer,
    #[serde(default)]
    pub fps_cap: Option<u32>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum BulkStage {
    Queued,
    Ticket,
    Starting,
    Joining,
    InGame,
    AtHome,
    Done,
    Failed { message: String },
    Cancelled,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BulkItem {
    pub account_id: i64,
    pub user_id: i64,
    pub stage: BulkStage,
    pub instance_id: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BulkProgress {
    pub batch_id: String,
    pub target: LaunchTarget,
    pub same_server: SameServer,
    pub delay_ms: u32,
    pub job_id: Option<String>,
    pub items: Vec<BulkItem>,
    pub stopped: Option<String>,
    pub done: bool,
    pub note: Option<String>,
}
