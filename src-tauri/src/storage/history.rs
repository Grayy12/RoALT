use rusqlite::{OptionalExtension, params};

use super::{Db, id_list};
use crate::error::{AppError, Result};
use crate::model::{Crash, CrashKind, PlayedServer, PlaytimeDay, PlaytimeRow, ServerVisit};

const MAX_CRASHES: i64 = 200;
pub(super) const MAX_SERVERS: i64 = 50;
const PLAYTIME_DAYS: i64 = 90;

pub struct NewCrash<'a> {
    pub instance_id: &'a str,
    pub account_id: i64,
    pub kind: CrashKind,
    pub at: i64,
    pub uptime_ms: i64,
    pub reason: Option<&'a str>,
    pub place_id: Option<i64>,
    pub log_path: Option<&'a str>,
}

impl Db {
    pub fn add_server(&self, account_id: i64, v: &ServerVisit) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let latest: Option<String> = tx
            .query_row(
                "SELECT job_id FROM server_history WHERE account_id = ?1 ORDER BY id DESC LIMIT 1",
                [account_id],
                |r| r.get(0),
            )
            .optional()?;
        if latest.as_deref() != Some(&v.job_id) {
            tx.execute(
                "INSERT INTO server_history (account_id, place_id, job_id, private, joined_at) \
                 SELECT ?1, ?2, ?3, ?4, ?5 WHERE EXISTS (SELECT 1 FROM accounts WHERE id = ?1)",
                params![account_id, v.place_id, v.job_id, v.private, v.joined_at],
            )?;
            tx.execute(
                "DELETE FROM server_history WHERE account_id = ?1 AND id NOT IN \
                 (SELECT id FROM server_history WHERE account_id = ?1 ORDER BY id DESC LIMIT ?2)",
                params![account_id, MAX_SERVERS],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn servers_since(&self, place_id: i64, since: i64) -> Result<Vec<String>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT DISTINCT job_id FROM server_history WHERE place_id = ?1 AND joined_at >= ?2")?;
        Ok(st.query_map([place_id, since], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn servers(&self, account_id: i64) -> Result<Vec<ServerVisit>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT place_id, job_id, private, joined_at FROM server_history WHERE account_id = ?1 ORDER BY id DESC",
        )?;
        let rows = st.query_map([account_id], |r| {
            Ok(ServerVisit { place_id: r.get(0)?, job_id: r.get(1)?, private: r.get(2)?, joined_at: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn recent_servers(&self) -> Result<Vec<PlayedServer>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT place_id, job_id, MAX(private), MAX(joined_at), group_concat(DISTINCT account_id) FROM server_history \
             GROUP BY place_id, job_id ORDER BY MAX(joined_at) DESC, MAX(id) DESC LIMIT 30",
        )?;
        let rows = st.query_map([], |r| {
            let ids: String = r.get(4)?;
            Ok(PlayedServer {
                place_id: r.get(0)?,
                job_id: r.get(1)?,
                private: r.get(2)?,
                joined_at: r.get(3)?,
                account_ids: ids.split(',').filter_map(|s| s.parse().ok()).collect(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_playtime(&self, rows: &[(i64, i64, i64)], at: i64) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (account_id, place_id, ms) in rows {
            tx.execute(
                "INSERT INTO playtime (account_id, place_id, ms, last_played) \
                 SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM accounts WHERE id = ?1) \
                 ON CONFLICT (account_id, place_id) DO UPDATE SET ms = ms + excluded.ms, last_played = MAX(last_played, excluded.last_played)",
                params![account_id, place_id, ms, at],
            )?;
            tx.execute(
                "INSERT INTO playtime_days (account_id, day, ms) \
                 SELECT ?1, CAST(strftime('%Y%m%d', ?3 / 1000, 'unixepoch', 'localtime') AS INTEGER), ?2 \
                 WHERE EXISTS (SELECT 1 FROM accounts WHERE id = ?1) \
                 ON CONFLICT (account_id, day) DO UPDATE SET ms = ms + excluded.ms",
                params![account_id, ms, at],
            )?;
        }
        tx.execute(
            "DELETE FROM playtime_days WHERE day < CAST(strftime('%Y%m%d', ?1 / 1000 - ?2 * 86400, 'unixepoch', 'localtime') AS INTEGER)",
            params![at, PLAYTIME_DAYS],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn playtime_days(&self) -> Result<Vec<PlaytimeDay>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT account_id, day, ms FROM playtime_days ORDER BY day, account_id")?;
        let rows = st.query_map([], |r| Ok(PlaytimeDay { account_id: r.get(0)?, day: r.get(1)?, ms: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn playtime_by_day(&self, now: i64, days: u32, accounts: Option<&[i64]>) -> Result<Vec<(i32, i64)>> {
        let c = self.reader();
        let mut st = c.prepare(
            "WITH RECURSIVE back(n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM back WHERE n + 1 < ?2), \
             days(day) AS (SELECT CAST(strftime('%Y%m%d', ?1 / 1000, 'unixepoch', 'localtime', '-' || n || ' days') AS INTEGER) FROM back) \
             SELECT days.day, COALESCE(SUM(p.ms), 0) FROM days LEFT JOIN playtime_days p \
             ON p.day = days.day AND (?3 IS NULL OR p.account_id IN (SELECT value FROM json_each(?3))) \
             GROUP BY days.day ORDER BY days.day",
        )?;
        let rows = st.query_map(params![now, days, accounts.map(id_list)], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn crash_cells(&self) -> Result<Vec<[String; 7]>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT COALESCE(strftime('%Y-%m-%d %H:%M:%S', c.at / 1000, 'unixepoch', 'localtime'), ''), a.username, c.kind, \
             CAST(c.uptime_ms / 1000 AS TEXT), COALESCE(CAST(c.place_id AS TEXT), ''), COALESCE(c.reason, ''), COALESCE(c.verdict, '') \
             FROM crashes c JOIN accounts a ON a.id = c.account_id ORDER BY c.id DESC",
        )?;
        let rows =
            st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?]))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn playtime_day_cells(&self) -> Result<Vec<[String; 3]>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT printf('%04d-%02d-%02d', d.day / 10000, d.day / 100 % 100, d.day % 100), a.username, CAST(CAST(ROUND(d.ms / 60000.0) AS INTEGER) AS TEXT) \
             FROM playtime_days d JOIN accounts a ON a.id = d.account_id ORDER BY d.day, a.sort_order",
        )?;
        let rows = st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_crash_verdict(&self, instance_id: &str, verdict: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE crashes SET verdict = ?2 WHERE id = (SELECT MAX(id) FROM crashes WHERE instance_id = ?1)",
            params![instance_id, verdict],
        )?;
        Ok(())
    }

    pub fn playtime(&self) -> Result<Vec<PlaytimeRow>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT account_id, place_id, ms, last_played FROM playtime ORDER BY ms DESC")?;
        let rows = st.query_map([], |r| {
            Ok(PlaytimeRow { account_id: r.get(0)?, place_id: r.get(1)?, ms: r.get(2)?, last_played: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_crash(&self, c: &NewCrash) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO crashes (instance_id, account_id, kind, at, uptime_ms, reason, place_id, log_path) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![c.instance_id, c.account_id, c.kind.as_str(), c.at, c.uptime_ms, c.reason, c.place_id, c.log_path],
        )?;
        tx.execute(
            "DELETE FROM crashes WHERE id NOT IN (SELECT id FROM crashes ORDER BY id DESC LIMIT ?1)",
            [MAX_CRASHES],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn crashes(&self) -> Result<Vec<Crash>> {
        let c = self.reader();
        let mut st = c.prepare(
            "SELECT id, instance_id, account_id, kind, at, uptime_ms, reason, place_id, log_path IS NOT NULL, verdict \
             FROM crashes ORDER BY id DESC",
        )?;
        let rows = st.query_map([], |r| {
            let reason: Option<String> = r.get(6)?;
            Ok(Crash {
                id: r.get(0)?,
                instance_id: r.get(1)?,
                account_id: r.get(2)?,
                kind: {
                    let s: String = r.get(3)?;
                    let kind = CrashKind::parse(&s);
                    if kind.as_str() != s {
                        log::debug!("unknown crash kind {s:?}");
                    }
                    kind
                },
                at: r.get(4)?,
                uptime_ms: r.get(5)?,
                place_id: r.get(7)?,
                has_log: r.get(8)?,
                verdict: r.get(9)?,
                advice: reason.as_deref().and_then(crate::instances::reasons::advice),
                reason,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn crash_log(&self, id: i64) -> Result<String> {
        let path: Option<String> =
            self.reader().query_row("SELECT log_path FROM crashes WHERE id = ?1", [id], |r| r.get(0))?;
        path.ok_or(AppError::NotFound)
    }
}
