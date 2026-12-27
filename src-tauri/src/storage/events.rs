use rusqlite::params;

use super::{Db, id_list};
use crate::error::Result;
use crate::model::{ActivityEvent, ActivityKind, SecurityEvent, SecurityEventKind};

const ACTIVITY_MS: i64 = 14 * 24 * 3_600_000;
const MAX_ACTIVITY_ROWS: i64 = 5000;
const MAX_SECURITY_EVENTS: i64 = 500;
const MAX_TUNER_EVENTS: i64 = 1000;

pub struct NewEvent<'a> {
    pub at: i64,
    pub account_id: Option<i64>,
    pub instance_id: Option<&'a str>,
    pub kind: ActivityKind,
    pub detail: Option<&'a str>,
}

impl Db {
    pub fn add_event(&self, e: &NewEvent) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO events (stream, at, account_id, instance_id, kind, detail) VALUES ('activity', ?1, ?2, ?3, ?4, ?5)",
            params![e.at, e.account_id, e.instance_id, e.kind.as_str(), e.detail],
        )?;
        tx.execute("DELETE FROM events WHERE stream = 'activity' AND at < ?1", [e.at - ACTIVITY_MS])?;
        tx.commit()?;
        Ok(())
    }

    pub fn events(&self, since: i64) -> Result<Vec<ActivityEvent>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, at, account_id, instance_id, kind, detail FROM events \
             WHERE stream = 'activity' AND at >= ?1 ORDER BY at DESC, id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![since, MAX_ACTIVITY_ROWS], |r| {
            let kind: String = r.get(4)?;
            let Some(kind) = ActivityKind::parse(&kind) else { return Ok(None) };
            Ok(Some(ActivityEvent {
                id: r.get(0)?,
                at: r.get(1)?,
                account_id: r.get(2)?,
                instance_id: r.get(3)?,
                kind,
                detail: r.get(5)?,
            }))
        })?;
        Ok(rows.filter_map(Result::transpose).collect::<rusqlite::Result<_>>()?)
    }

    pub fn events_page(
        &self,
        since: i64,
        before: Option<i64>,
        accounts: Option<&[i64]>,
        kind: Option<ActivityKind>,
        limit: u32,
    ) -> Result<(Vec<ActivityEvent>, Option<i64>)> {
        let c = self.reader();
        let mut st = c.prepare(
            "SELECT id, at, account_id, instance_id, kind, detail FROM events \
             WHERE stream = 'activity' AND at >= ?1 AND id < ?2 AND (?3 IS NULL OR kind = ?3) \
             AND (?4 IS NULL OR account_id IN (SELECT value FROM json_each(?4))) ORDER BY id DESC LIMIT ?5",
        )?;
        let rows = st.query_map(
            params![
                since,
                before.unwrap_or(i64::MAX),
                kind.map(ActivityKind::as_str),
                accounts.map(id_list),
                limit + 1
            ],
            |r| {
                let id: i64 = r.get(0)?;
                let kind: String = r.get(4)?;
                let Some(kind) = ActivityKind::parse(&kind) else { return Ok((id, None)) };
                Ok((
                    id,
                    Some(ActivityEvent {
                        id,
                        at: r.get(1)?,
                        account_id: r.get(2)?,
                        instance_id: r.get(3)?,
                        kind,
                        detail: r.get(5)?,
                    }),
                ))
            },
        )?;
        let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next = rows.last().filter(|_| more).map(|(id, _)| *id);
        Ok((rows.into_iter().filter_map(|(_, e)| e).collect(), next))
    }

    pub fn add_security_event(
        &self,
        kind: SecurityEventKind,
        account_id: Option<i64>,
        detail: Option<&str>,
        at: i64,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO events (stream, at, account_id, kind, detail) VALUES ('security', ?1, ?2, ?3, ?4)",
            params![at, account_id, kind.as_str(), detail],
        )?;
        tx.execute(
            "DELETE FROM events WHERE stream = 'security' AND id NOT IN (SELECT id FROM events WHERE stream = 'security' ORDER BY id DESC LIMIT ?1)",
            [MAX_SECURITY_EVENTS],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn add_tuner_event(&self, kind: &str, detail: &str, at: i64) -> Result<i64> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO events (stream, at, kind, detail) VALUES ('tuner', ?1, ?2, ?3)",
            params![at, kind, detail],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "DELETE FROM events WHERE stream = 'tuner' AND id NOT IN (SELECT id FROM events WHERE stream = 'tuner' ORDER BY id DESC LIMIT ?1)",
            [MAX_TUNER_EVENTS],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn tuner_events(&self, before_id: Option<i64>, limit: u32) -> Result<Vec<(i64, String)>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT id, detail FROM events WHERE stream = 'tuner' AND id < ?1 AND detail IS NOT NULL ORDER BY id DESC LIMIT ?2")?;
        let rows = st.query_map(params![before_id.unwrap_or(i64::MAX), limit], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn security_events(&self) -> Result<Vec<SecurityEvent>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, at, account_id, kind, detail FROM events WHERE stream = 'security' ORDER BY id DESC",
        )?;
        let rows = st.query_map([], |r| {
            let kind: String = r.get(3)?;
            let Some(kind) = SecurityEventKind::parse(&kind) else { return Ok(None) };
            Ok(Some(SecurityEvent { id: r.get(0)?, at: r.get(1)?, account_id: r.get(2)?, kind, detail: r.get(4)? }))
        })?;
        Ok(rows.filter_map(Result::transpose).collect::<rusqlite::Result<_>>()?)
    }

    pub fn event_cells(&self) -> Result<Vec<[String; 5]>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT COALESCE(strftime('%Y-%m-%d %H:%M:%S', e.at / 1000, 'unixepoch', 'localtime'), ''), COALESCE(a.username, ''), e.kind, \
             COALESCE(e.instance_id, ''), COALESCE(e.detail, '') \
             FROM events e LEFT JOIN accounts a ON a.id = e.account_id WHERE e.stream = 'activity' ORDER BY e.at DESC, e.id DESC",
        )?;
        let rows = st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?]))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
