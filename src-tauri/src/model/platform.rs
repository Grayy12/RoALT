use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NetworkStatus {
    pub public: bool,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LogsCleaned {
    pub files: u32,
    #[ts(type = "number")]
    pub bytes: u64,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MonitorInfo {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DataDir {
    pub path: String,
    pub overridden: bool,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Feature {
    Roblox,
    News,
    Extras,
    Online,
    Rolimons,
    Discord,
    Update,
    Remote,
    Push,
    Qa,
    Bench,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HostUse {
    pub host: String,
    pub feature: Feature,
    pub count: u32,
    pub last_at: i64,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CheckId {
    WindowsRestart,
    UpdateHold,
    SignIn,
    Rejoin,
    Alerts,
    Commit,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CheckLevel {
    Fail,
    Warn,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Check {
    pub id: CheckId,
    pub level: CheckLevel,
    pub detail: Option<String>,
    pub count: Option<u32>,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OsCheckId {
    Commit,
    PowerPlan,
    BackgroundRecording,
    RemoteGpu,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OsCheck {
    pub id: OsCheckId,
    pub ok: bool,
    pub params: BTreeMap<String, f64>,
    pub undo: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum PlatformOs {
    Windows,
    Macos,
    Linux,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlatformCaps {
    pub os: PlatformOs,
    pub multi_instance: bool,
    pub live_previews: bool,
    pub overlay_thumbs: bool,
    pub window_control: bool,
    pub window_min_resize: bool,
    pub anti_afk: bool,
    pub remote_input: bool,
    pub cpu_hard_cap: bool,
    pub eco_mode: bool,
    pub core_affinity: bool,
    pub cpus: Vec<u32>,
    pub memory_trim: bool,
    pub per_client_mute: bool,
    pub frame_timing: bool,
    pub gpu_lanes: bool,
    pub bandwidth_limit: bool,
    pub mods: bool,
    pub ram_import: bool,
    pub os_biometric: bool,
    pub os_keyring: bool,
    pub spend_lock_strict: bool,
    pub desktop_shortcuts: bool,
    pub jump_list: bool,
    pub system_shutdown: bool,
    pub boot_checks: bool,
    pub launch_card: bool,
    pub global_hotkeys: bool,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MacPermissions {
    pub screen_recording: bool,
    pub accessibility: bool,
}
