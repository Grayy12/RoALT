use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::performance::Limits;
use super::players::Presence;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum AccountStatus {
    Unknown,
    Valid,
    Invalid,
    Challenged,
}

impl AccountStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Valid => "valid",
            Self::Invalid => "invalid",
            Self::Challenged => "challenged",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "valid" => Self::Valid,
            "invalid" => Self::Invalid,
            "challenged" => Self::Challenged,
            "unknown" => Self::Unknown,
            other => {
                log::debug!("unrecognised account status {other:?}");
                Self::Unknown
            }
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Standing {
    #[default]
    Unknown,
    Good,
    Warned,
    Banned,
}

impl Standing {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Good => "good",
            Self::Warned => "warned",
            Self::Banned => "banned",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "good" => Self::Good,
            "warned" => Self::Warned,
            "banned" => Self::Banned,
            _ => Self::Unknown,
        }
    }

    pub fn worsened_from(self, was: Standing) -> bool {
        matches!((was, self), (Self::Good, Self::Warned | Self::Banned) | (Self::Warned, Self::Banned))
    }
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountSummary {
    pub id: i64,
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    pub alias: String,
    pub notes: String,
    pub favourite: bool,
    pub sort_order: i64,
    pub group_ids: Vec<i64>,
    pub status: AccountStatus,
    pub status_checked_at: Option<i64>,
    pub created_at: i64,
    pub allow_disconnect: bool,
    pub launch_args: Option<String>,
    pub discord_muted: bool,
    pub fps_cap: Option<u32>,
    pub full_quality: bool,
    pub main: bool,
    pub custom_flags: BTreeMap<String, String>,
    pub client_limits: Option<ClientPrefs>,
    pub profile: Option<crate::performance::Profile>,
    pub refreshed_at: Option<i64>,
    pub standing: Standing,
    pub standing_until: Option<i64>,
    pub rejoin_same_server: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ClientPrefs {
    pub limits: Limits,
    pub anti_afk: bool,
}

impl Default for ClientPrefs {
    fn default() -> Self {
        Self { limits: Limits::default(), anti_afk: true }
    }
}

#[derive(Deserialize, TS, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountPatch {
    #[ts(optional)]
    pub alias: Option<String>,
    #[ts(optional)]
    pub notes: Option<String>,
    #[ts(optional)]
    pub favourite: Option<bool>,
    #[ts(optional)]
    pub group_ids: Option<Vec<i64>>,
    #[ts(optional)]
    pub allow_disconnect: Option<bool>,
    #[ts(optional)]
    pub rejoin_same_server: Option<bool>,
    #[ts(optional)]
    pub launch_args: Option<String>,
    #[ts(optional)]
    pub discord_muted: Option<bool>,
    #[ts(optional)]
    pub fps_cap: Option<u32>,
    #[ts(optional)]
    pub full_quality: Option<bool>,
    #[ts(optional)]
    pub main: Option<bool>,
    #[ts(optional)]
    pub custom_flags: Option<BTreeMap<String, String>>,
    #[ts(optional)]
    pub clear_client_limits: Option<bool>,
    #[ts(optional)]
    pub profile: Option<crate::performance::Profile>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Group {
    pub id: i64,
    pub name: String,
    pub color: Option<String>,
    pub sort_order: i64,
    #[serde(default)]
    pub defaults: GroupDefaults,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct GroupDefaults {
    pub fps_cap: Option<u32>,
    pub full_quality: Option<bool>,
    pub launch_args: Option<String>,
    pub discord_muted: Option<bool>,
    pub allow_disconnect: Option<bool>,
    pub rejoin_same_server: Option<bool>,
    pub client: Option<ClientPrefs>,
    pub mute_on_launch: Option<bool>,
}

#[derive(Deserialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GroupInput {
    #[ts(optional)]
    pub id: Option<i64>,
    pub name: String,
    #[ts(optional)]
    pub color: Option<String>,
    #[ts(optional)]
    pub defaults: Option<GroupDefaults>,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Subscription {
    None,
    Premium,
    Plus,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Headshot {
    pub account_id: i64,
    pub url: String,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountInfo {
    pub account_id: i64,
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    pub description: String,
    pub created: Option<String>,
    pub is_banned: bool,
    pub verified_badge: bool,
    pub headshot_url: Option<String>,
    pub robux: Option<i64>,
    pub subscription: Option<Subscription>,
    pub friends: Option<i64>,
    pub followers: Option<i64>,
    pub following: Option<i64>,
    pub email_verified: Option<bool>,
    pub two_step_methods: Option<Vec<String>>,
    #[serde(default)]
    pub pin_enabled: Option<bool>,
    #[serde(default)]
    pub phone_verified: Option<bool>,
    #[serde(default)]
    pub age_checked: Option<bool>,
    pub presence: Option<Presence>,
    pub fetched_at: i64,
    pub unavailable: Vec<String>,
}

#[derive(Serialize, TS, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FriendReport {
    pub added: u32,
    pub already: u32,
    pub failed: u32,
    pub challenged: Vec<i64>,
}

#[derive(Serialize, TS, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SignOutReport {
    pub done: u32,
    pub skipped: Vec<String>,
    pub failed: Vec<String>,
}
