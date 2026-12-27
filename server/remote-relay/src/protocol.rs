use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::Role;
use super::alerts::Goodbye;
use super::plus::Tier;
use super::registration::PcHello;

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(super) enum ClientMsg {
    PcHello(PcHello),
    PcPlus {
        token: String,
    },
    PcTokens {
        #[serde(rename = "allowedTokens")]
        allowed_tokens: Vec<String>,
    },
    Arm {
        first: bool,
        items: Vec<serde_json::Value>,
    },
    Disarm,
    Bye {
        why: Goodbye,
    },
    PairOpen {
        #[serde(rename = "pairId")]
        pair_id: String,
        #[serde(rename = "manualCode", default)]
        manual_code: Option<String>,
    },
    PairClose {
        #[serde(rename = "pairId")]
        pair_id: String,
    },
    PairExtend {
        #[serde(rename = "pairId")]
        pair_id: String,
    },
    PairMsg {
        #[serde(rename = "pairId")]
        pair_id: String,
        #[serde(rename = "viewerId")]
        viewer_id: Uuid,
        data: String,
    },
    KickViewer {
        #[serde(rename = "viewerId")]
        viewer_id: Uuid,
        #[serde(default)]
        code: Option<String>,
    },
    PairJoin {
        #[serde(rename = "pairId")]
        pair_id: String,
        data: String,
        #[serde(default)]
        proto: Option<u32>,
    },
    Subscribe {
        pcs: Vec<serde_json::Value>,
        #[serde(default)]
        proto: Option<u32>,
    },
    Unsubscribe {
        #[serde(rename = "pcId")]
        pc_id: Uuid,
    },
    Ping,
}

impl ClientMsg {
    pub(super) fn may_change_purpose(&self) -> bool {
        matches!(self, Self::PcTokens { .. } | Self::PairOpen { .. } | Self::PairJoin { .. } | Self::Subscribe { .. })
    }

    pub(super) fn throttled(&self, role: Role) -> bool {
        match self {
            Self::PcTokens { .. } | Self::PairOpen { .. } | Self::PcPlus { .. } | Self::Arm { .. } => true,
            Self::Subscribe { .. } => !matches!(role, Role::Unregistered),
            _ => false,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(super) enum ServerMsg<'a> {
    PcReady {
        #[serde(rename = "pcId")]
        pc_id: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        tier: Option<Tier>,
        #[serde(skip_serializing_if = "Option::is_none")]
        until: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        alerts: Option<u8>,
        #[serde(rename = "offlineForMs", skip_serializing_if = "Option::is_none")]
        offline_for_ms: Option<u64>,
    },
    Tier {
        tier: Tier,
        #[serde(skip_serializing_if = "Option::is_none")]
        until: Option<u64>,
    },
    PcOnline {
        #[serde(rename = "pcId")]
        pc_id: Uuid,
    },
    PcOffline {
        #[serde(rename = "pcId")]
        pc_id: Uuid,
    },
    PcErr {
        #[serde(rename = "pcId")]
        pc_id: Uuid,
        code: &'a str,
    },
    ViewerJoined {
        #[serde(rename = "viewerId")]
        viewer_id: Uuid,
        #[serde(rename = "deviceId")]
        device_id: Uuid,
        #[serde(rename = "tokenHash")]
        token_hash: &'a str,
    },
    ViewerLeft {
        #[serde(rename = "viewerId")]
        viewer_id: Uuid,
    },
    PairJoined {
        #[serde(rename = "pairId")]
        pair_id: &'a str,
        #[serde(rename = "viewerId")]
        viewer_id: Uuid,
        data: &'a str,
    },
    PairMsg {
        #[serde(rename = "pairId")]
        pair_id: &'a str,
        data: &'a str,
    },
    PairOpened {
        #[serde(rename = "pairId")]
        pair_id: &'a str,
    },
    PairLeft {
        #[serde(rename = "pairId")]
        pair_id: &'a str,
        #[serde(rename = "viewerId")]
        viewer_id: Uuid,
    },
    PcTokensOk,
    PairErr {
        code: &'a str,
    },
    Err {
        code: &'a str,
        #[serde(rename = "pairId", skip_serializing_if = "Option::is_none")]
        pair_id: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        min: Option<&'a str>,
    },
    Pong,
}

pub(super) fn err(code: &str) -> ServerMsg<'_> {
    ServerMsg::Err { code, pair_id: None, min: None }
}

pub fn pc_id_for_secret_hash(secret_hash_hex: &str) -> Uuid {
    let d = Sha256::digest(secret_hash_hex.as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&d[..16]);
    Uuid::from_bytes(b)
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}
