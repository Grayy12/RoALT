use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimetableRule {
    pub id: i64,
    pub account_ids: Vec<i64>,
    pub favourite_ids: Vec<i64>,
    pub minute_of_day: i64,
    pub every_days: i64,
    pub start_closed: bool,
    pub enabled: bool,
    pub next: Option<TimetableStop>,
    pub last_run: Option<TimetableRun>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimetableStop {
    pub date: String,
    pub favourite_id: i64,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimetableRun {
    pub at: i64,
    pub favourite: String,
    pub moved: u32,
    pub skipped: Vec<i64>,
}

#[derive(Deserialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimetableInput {
    #[ts(optional)]
    pub id: Option<i64>,
    pub account_ids: Vec<i64>,
    pub favourite_ids: Vec<i64>,
    pub minute_of_day: i64,
    pub every_days: i64,
    pub start_closed: bool,
    pub enabled: bool,
}
