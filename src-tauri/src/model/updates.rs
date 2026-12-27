use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct QaUser {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct QaCode {
    pub code: String,
    pub user: QaUser,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct QaStatus {
    pub visible: bool,
    pub build: bool,
    pub user: Option<QaUser>,
    pub lease_until: Option<i64>,
    pub locked: bool,
    pub pre_qa: bool,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppUpdate {
    pub current: String,
    pub available: Option<String>,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum NewsSource {
    Roalt,
    Devforum,
    Newsroom,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NewsItem {
    pub id: String,
    pub source: NewsSource,
    pub title: String,
    pub summary: String,
    pub url: String,
    pub published: String,
    pub version: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct News {
    pub items: Vec<NewsItem>,
    pub failed: Vec<NewsSource>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Sponsor {
    pub name: String,
    pub text: String,
}

#[derive(Serialize, TS, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Extras {
    pub sponsor: Option<Sponsor>,
    pub supporters: Vec<String>,
    pub stances: BTreeMap<String, Stance>,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum StanceLevel {
    Allowed,
    Tolerated,
    YourCall,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Stance {
    pub level: StanceLevel,
    pub url: Option<String>,
    pub changed: Option<String>,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CopyState {
    Match,
    Mismatch,
    Unlisted,
    Dev,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CopyCheck {
    pub sha256: String,
    pub version: String,
    pub state: Option<CopyState>,
}
