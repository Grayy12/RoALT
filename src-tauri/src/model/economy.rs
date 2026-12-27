use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlayerValue {
    pub private: bool,
    pub busy: bool,
    pub value: Option<AccountValue>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountValue {
    pub count: u32,
    pub rap: i64,
    pub value: Option<i64>,
    pub top: Vec<LimitedItem>,
    pub partial: bool,
    pub fetched_at: i64,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LimitedItem {
    pub asset_id: i64,
    pub name: String,
    pub copies: u32,
    pub rap: i64,
    pub rolimons: Option<RolimonsItem>,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RolimonsItem {
    pub name: String,
    pub rap: Option<i64>,
    pub value: Option<i64>,
    pub demand: Option<u8>,
    pub trend: Option<u8>,
    pub projected: bool,
    pub hyped: bool,
    pub rare: bool,
    pub acronym: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Market {
    pub fetched_at: Option<i64>,
    pub items: Vec<(i64, RolimonsItem)>,
}

#[derive(Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RobuxKind {
    Purchase,
    Sale,
    GroupPayout,
    PremiumStipend,
}

impl RobuxKind {
    pub fn path(self) -> &'static str {
        match self {
            Self::Purchase => "Purchase",
            Self::Sale => "Sale",
            Self::GroupPayout => "GroupPayout",
            Self::PremiumStipend => "PremiumStipend",
        }
    }
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RobuxTransaction {
    pub created: Option<String>,
    pub amount: i64,
    pub what: String,
    pub who: String,
    pub pending: bool,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RobuxTotals {
    pub incoming: Option<i64>,
    pub outgoing: Option<i64>,
    pub pending: Option<i64>,
}
