use std::path::Path;

use serde::Serialize;
use ts_rs::TS;

use super::protocol::clip;
use super::scope::Reach;
use crate::App;
use crate::commands;
use crate::error::Result;
use crate::instances::reasons::ReasonAdvice;
use crate::model::{ActivityEvent, ActivityKind, Crash, CrashKind, RemoteRole};

const HISTORY_DAYS: u32 = 14;
const HISTORY_PAGE: u32 = 100;
const LOG_LINES: usize = 60;
const LOG_BYTES: usize = 16 * 1024;

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteHistoryEvent {
    pub id: i64,
    pub at: i64,
    pub account_id: Option<i64>,
    pub kind: ActivityKind,
    pub detail: Option<String>,
}

impl From<ActivityEvent> for RemoteHistoryEvent {
    fn from(e: ActivityEvent) -> Self {
        Self { id: e.id, at: e.at, account_id: e.account_id, kind: e.kind, detail: e.detail.as_deref().map(clip) }
    }
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteHistory {
    pub events: Vec<RemoteHistoryEvent>,
    pub next: Option<i64>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemotePlayDay {
    pub day: i32,
    pub ms: i64,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum RemoteCrashLog {
    Lines { lines: Vec<String> },
    Gone,
    NeedsControl,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteCrashDetail {
    pub id: i64,
    pub account_id: i64,
    pub kind: CrashKind,
    pub at: i64,
    pub uptime_ms: i64,
    pub reason: Option<String>,
    pub verdict: Option<String>,
    pub advice: Option<ReasonAdvice>,
    pub place_id: Option<i64>,
    pub game: Option<String>,
    pub log: RemoteCrashLog,
}

pub fn events(
    s: &App,
    reach: &Reach,
    before: Option<i64>,
    account: Option<i64>,
    kind: Option<ActivityKind>,
) -> Result<RemoteHistory> {
    let since = commands::now_ms() - i64::from(HISTORY_DAYS) * 24 * 3_600_000;
    let (events, next) = s.db.events_page(since, before, reach.only(account).as_deref(), kind, HISTORY_PAGE)?;
    Ok(RemoteHistory { events: events.into_iter().map(Into::into).collect(), next })
}

pub fn playtime(s: &App, reach: &Reach, account: Option<i64>) -> Result<Vec<RemotePlayDay>> {
    let days = s.db.playtime_by_day(commands::now_ms(), HISTORY_DAYS, reach.only(account).as_deref())?;
    Ok(days.into_iter().map(|(day, ms)| RemotePlayDay { day, ms }).collect())
}

pub fn crash(s: &App, role: RemoteRole, crash: Crash) -> Result<RemoteCrashDetail> {
    let path = s.db.crash_log(crash.id).ok();
    Ok(RemoteCrashDetail {
        log: log_of(role, path.as_deref().map(Path::new), || commands::app_data::private_names(s))?,
        id: crash.id,
        account_id: crash.account_id,
        kind: crash.kind,
        at: crash.at,
        uptime_ms: crash.uptime_ms,
        reason: crash.reason.as_deref().map(clip),
        verdict: crash.verdict,
        advice: crash.advice,
        place_id: crash.place_id,
        game: crash.place_id.and_then(|p| commands::browse::cached_game_name(s, p)).as_deref().map(clip),
    })
}

fn log_of(
    role: RemoteRole,
    path: Option<&Path>,
    names: impl FnOnce() -> Result<Vec<String>>,
) -> Result<RemoteCrashLog> {
    let Some(path) = path.filter(|p| p.is_file()) else { return Ok(RemoteCrashLog::Gone) };
    if role == RemoteRole::Readonly {
        return Ok(RemoteCrashLog::NeedsControl);
    }
    Ok(RemoteCrashLog::Lines { lines: newest(crate::diagnostics::clean_tail(path, LOG_LINES, &names()?)) })
}

fn newest(lines: Vec<String>) -> Vec<String> {
    let mut left = LOG_BYTES;
    let mut kept: Vec<String> = lines
        .into_iter()
        .rev()
        .map(|l| l.chars().take(1_000).collect::<String>())
        .take_while(|l| {
            let fits = l.len() < left;
            left = left.saturating_sub(l.len() + 1);
            fits
        })
        .collect();
    kept.reverse();
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_names() -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    #[test]
    fn a_log_is_shown_only_to_full_control_and_only_while_it_exists() {
        let path = std::env::temp_dir().join(format!("roalt-crash-{}.log", uuid::Uuid::new_v4()));
        assert_eq!(log_of(RemoteRole::Control, None, no_names).unwrap(), RemoteCrashLog::Gone);
        assert_eq!(log_of(RemoteRole::Control, Some(&path), no_names).unwrap(), RemoteCrashLog::Gone);
        let mut text: String = (0..200).map(|n| format!("line {n}\n")).collect();
        text.push_str("hello alt_one and My Alias\nthe end\n");
        std::fs::write(&path, text).unwrap();
        let read = |role| log_of(role, Some(&path), || Ok(vec!["alt_one".into(), "My Alias".into()])).unwrap();
        assert_eq!(read(RemoteRole::Readonly), RemoteCrashLog::NeedsControl);
        let RemoteCrashLog::Lines { lines } = read(RemoteRole::Control) else { panic!("lines") };
        assert_eq!((lines.len(), lines.last().map(String::as_str)), (LOG_LINES, Some("the end")));
        assert_eq!(lines[LOG_LINES - 2], "hello … and …");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_long_log_keeps_its_newest_lines_under_the_cap() {
        let lines: Vec<String> = (0..60).map(|n| format!("{n} {}", "é".repeat(5_000))).collect();
        let kept = newest(lines);
        assert!(kept.iter().map(|l| l.len() + 1).sum::<usize>() <= LOG_BYTES);
        assert!(kept.len() > 1 && kept.last().unwrap().starts_with("59 "));
        assert_eq!(newest(vec!["a".into(), "b".into()]), ["a", "b"]);
    }
}
