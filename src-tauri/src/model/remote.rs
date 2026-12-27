use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct RemoteSettings {
    pub enabled: bool,
    pub pc_name: String,
    pub block_on_public_network: bool,
    #[serde(deserialize_with = "relay_url")]
    pub relay_url: String,
    pub allow_view_previews: bool,
    pub alerts: bool,
    pub offline_alerts: bool,
}

pub const LEGACY_RELAY_URL: &str = "wss://roalt.dev/ws/remote";

fn relay_url<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    let url = String::deserialize(d)?;
    Ok(if url.trim() == LEGACY_RELAY_URL { RemoteSettings::default().relay_url } else { url })
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            pc_name: String::new(),
            block_on_public_network: false,
            relay_url: "wss://remote.roalt.dev/ws/remote".into(),
            allow_view_previews: true,
            alerts: false,
            offline_alerts: true,
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum RemoteRole {
    Control,
    Readonly,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteDevice {
    pub id: String,
    pub label: String,
    pub role: RemoteRole,
    #[ts(type = "Array<number> | null")]
    pub groups: Option<Vec<i64>>,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number | null")]
    pub last_seen_at: Option<i64>,
    pub connected: bool,
    pub pending: bool,
    pub push: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RemoteState {
    Off,
    Idle,
    Connecting,
    Connected,
    PausedPublic,
    Error,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemotePairPending {
    pub viewer_id: String,
    pub device_id: String,
    pub label: String,
    pub sas: Option<String>,
    pub approved: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemotePairSession {
    pub pair_id: String,
    pub qr_url: Option<String>,
    pub manual_code: String,
    #[ts(type = "number")]
    pub expires_at: i64,
    pub pending: Option<RemotePairPending>,
    pub aborted: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RemoteTier {
    Free,
    Grace,
    Plus,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemotePlan {
    pub tier: RemoteTier,
    #[ts(type = "number | null")]
    pub until: Option<i64>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemotePlusPc {
    pub pc_id: String,
    pub label: String,
    #[ts(type = "number")]
    pub last_seen: i64,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RemotePlusProblem {
    NotPaid,
    InvalidKey,
    PcLimit,
    Unreachable,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemotePlusStatus {
    pub plan: Option<RemotePlan>,
    pub has_key: bool,
    pub paid: bool,
    #[ts(type = "number | null")]
    pub renews_at: Option<i64>,
    #[ts(type = "number | null")]
    pub ends_at: Option<i64>,
    pub problem: Option<RemotePlusProblem>,
    pub pcs: Vec<RemotePlusPc>,
    pub waiting: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteStatus {
    pub state: RemoteState,
    pub pc_id: Option<String>,
    pub pc_name: String,
    pub relay_url: String,
    pub error: Option<String>,
    pub devices: Vec<RemoteDevice>,
    pub active_viewers: u32,
    pub watching: u32,
    pub paused: bool,
    pub pairing: Option<RemotePairSession>,
    pub plus: Option<RemotePlusStatus>,
    pub planned: Vec<crate::remote::schedule::RemoteSchedule>,
    pub offline_alerts: Option<bool>,
}
