use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CrashKind {
    Crash,
    Disconnect,
    Hang,
    Mem,
    Timed,
}

impl CrashKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Crash => "crash",
            Self::Disconnect => "disconnect",
            Self::Hang => "hang",
            Self::Mem => "mem",
            Self::Timed => "timed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "disconnect" => Self::Disconnect,
            "timed" => Self::Timed,
            "hang" => Self::Hang,
            "mem" => Self::Mem,
            "crash" => Self::Crash,
            other => {
                log::debug!("unrecognised crash kind {other:?}");
                Self::Crash
            }
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ActivityKind {
    Launch,
    Drop,
    Crash,
    Hang,
    SignIn,
    Restart,
    GaveUp,
    Breaker,
    Throttled,
    Refused,
    BatchDone,
    AfkBlocked,
    AfkMissed,
    Held,
    Closed,
    Outage,
    Recovered,
    Woke,
    FleetUpdated,
    Tuned,
    Agent,
    Unlocked,
}

impl ActivityKind {
    pub(super) const ALL: [Self; 22] = [
        Self::Launch,
        Self::Drop,
        Self::Crash,
        Self::Hang,
        Self::SignIn,
        Self::Restart,
        Self::GaveUp,
        Self::Breaker,
        Self::Throttled,
        Self::Refused,
        Self::BatchDone,
        Self::AfkBlocked,
        Self::AfkMissed,
        Self::Held,
        Self::Closed,
        Self::Outage,
        Self::Recovered,
        Self::Woke,
        Self::FleetUpdated,
        Self::Tuned,
        Self::Agent,
        Self::Unlocked,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Drop => "drop",
            Self::Crash => "crash",
            Self::Hang => "hang",
            Self::SignIn => "sign_in",
            Self::Restart => "restart",
            Self::GaveUp => "gave_up",
            Self::Breaker => "breaker",
            Self::Throttled => "throttled",
            Self::Refused => "refused",
            Self::BatchDone => "batch_done",
            Self::AfkBlocked => "afk_blocked",
            Self::AfkMissed => "afk_missed",
            Self::Held => "held",
            Self::Closed => "closed",
            Self::Outage => "outage",
            Self::Recovered => "recovered",
            Self::Woke => "woke",
            Self::FleetUpdated => "fleet_updated",
            Self::Tuned => "tuned",
            Self::Agent => "agent",
            Self::Unlocked => "unlocked",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ActivityEvent {
    pub id: i64,
    pub at: i64,
    pub account_id: Option<i64>,
    pub instance_id: Option<String>,
    pub kind: ActivityKind,
    pub detail: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NightRow {
    pub account_id: i64,
    pub drops: u32,
    pub rejoined: u32,
    pub restarts: u32,
    pub gave_up: u32,
    pub sign_in: bool,
    pub last_reason: Option<String>,
    pub needs_you: bool,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NightReport {
    pub from: i64,
    pub to: i64,
    pub rows: Vec<NightRow>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlaytimeRow {
    pub account_id: i64,
    pub place_id: i64,
    pub ms: i64,
    pub last_played: i64,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ServerVisit {
    pub place_id: i64,
    pub job_id: String,
    pub private: bool,
    #[ts(type = "number")]
    pub joined_at: i64,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlayedServer {
    pub place_id: i64,
    pub job_id: String,
    pub private: bool,
    pub joined_at: i64,
    pub account_ids: Vec<i64>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlaytimeDay {
    pub account_id: i64,
    pub day: i32,
    pub ms: i64,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Crash {
    pub id: i64,
    pub instance_id: String,
    pub account_id: i64,
    pub kind: CrashKind,
    pub at: i64,
    pub uptime_ms: i64,
    pub reason: Option<String>,
    pub place_id: Option<i64>,
    pub has_log: bool,
    pub verdict: Option<String>,
    pub advice: Option<crate::instances::reasons::ReasonAdvice>,
}
