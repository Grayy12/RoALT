use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::launch::{FpsSource, LaunchTarget};
use super::performance::{Gpu, Limits};

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum InstanceState {
    Starting,
    Joining,
    InGame,
    AtHome,
    Disconnected,
    Exited,
}

impl InstanceState {
    pub fn arrived(self) -> bool {
        matches!(self, Self::InGame | Self::AtHome)
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Instance {
    pub id: String,
    pub account_id: i64,
    pub pid: u32,
    pub state: InstanceState,
    pub target: LaunchTarget,
    pub place_id: Option<i64>,
    pub job_id: Option<String>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub via_bootstrapper: bool,
    pub note: Option<String>,
    pub rejoins: u32,
    pub limits: Limits,
    pub anti_afk: bool,
    pub afk_at: Option<i64>,
    pub throttled: bool,
    pub micro: bool,
    #[serde(default)]
    #[ts(skip)]
    pub micro_size: Option<(u32, u32)>,
    pub fps_cap: Option<u32>,
    #[serde(default)]
    pub fps_in_force: Option<u16>,
    #[serde(default)]
    pub fps_source: FpsSource,
    #[serde(default, skip_deserializing)]
    pub relaunching: bool,
    #[serde(default, skip_deserializing)]
    pub relaunch_problem: Option<String>,
    #[serde(default)]
    pub sign_in_problem: bool,
    #[serde(default, skip_deserializing)]
    pub applied_limits: Limits,
    #[serde(default)]
    pub held: bool,
    #[serde(default, skip_deserializing)]
    pub advice: Option<crate::instances::reasons::ReasonAdvice>,
    #[serde(default, skip_deserializing)]
    pub next: Vec<NextAction>,
    #[serde(default)]
    #[ts(skip)]
    pub universe_id: Option<i64>,
    #[serde(default)]
    pub gpu: Option<Gpu>,
    #[serde(default)]
    pub gpu_adapter: Option<String>,
    #[serde(default, skip_deserializing)]
    pub tuned: Option<crate::instances::tuner::Tuned>,
}

impl Instance {
    pub fn return_target(&self) -> LaunchTarget {
        match (&self.target, self.place_id) {
            (LaunchTarget::Home, Some(place_id)) => LaunchTarget::Place { place_id, launch_data: None },
            (target, _) => target.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum NextKind {
    AntiAfk,
    Restart,
    Close,
    Relaunch,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NextAction {
    pub kind: NextKind,
    pub at: i64,
}

#[cfg(test)]
impl Instance {
    pub fn sample() -> Self {
        Self {
            id: "i1".into(),
            account_id: 1,
            pid: 100,
            state: InstanceState::InGame,
            target: LaunchTarget::Place { place_id: 1818, launch_data: None },
            place_id: Some(1818),
            job_id: None,
            started_at: 0,
            ended_at: None,
            via_bootstrapper: false,
            note: None,
            rejoins: 0,
            limits: Limits::default(),
            anti_afk: true,
            afk_at: None,
            throttled: false,
            micro: false,
            micro_size: None,
            fps_cap: None,
            fps_in_force: None,
            fps_source: FpsSource::Roblox,
            relaunching: false,
            relaunch_problem: None,
            sign_in_problem: false,
            applied_limits: Limits::default(),
            held: false,
            advice: None,
            next: Vec::new(),
            universe_id: None,
            gpu: None,
            gpu_adapter: None,
            tuned: None,
        }
    }
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MultiInstanceStatus {
    pub enabled: bool,
    pub active: bool,
    pub protect_shared_login: bool,
    pub blocked_by: Vec<u32>,
    pub message: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Bootstrapper {
    pub name: String,
    pub path: String,
    pub handler: bool,
    pub launchable: bool,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RobloxClient {
    pub path: Option<String>,
    pub bootstrapper: bool,
    pub bootstrapper_name: Option<String>,
    pub bootstrappers: Vec<Bootstrapper>,
    pub version: Option<String>,
    pub latest: Option<String>,
    pub outdated: bool,
    pub build: Option<String>,
    pub multi: MultiHealth,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "camelCase")]
#[ts(export)]
pub enum MultiHealth {
    Untested,
    Ok { clients: u32 },
    Broken,
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(tag = "stage", rename_all = "camelCase")]
#[ts(export)]
pub enum InstallProgress {
    Downloading { percent: u8 },
    Verifying,
    Installing,
    Done,
    Error { message: String },
}
