use rusqlite::{OptionalExtension, params};

use super::Db;
use crate::error::{AppError, Result};

pub type AccountCacheRow = (i64, i64, Option<(String, i64)>);

impl Db {
    pub fn cache_get(&self, key: &str, max_age_ms: i64, now: i64) -> Result<Option<(String, i64)>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT value, fetched_at FROM cache WHERE key = ?1 AND fetched_at >= ?2",
                params![key, now - max_age_ms],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn accounts_cached(&self, prefix: &str, only: Option<&[i64]>) -> Result<Vec<AccountCacheRow>> {
        let only = only.map(serde_json::to_string).transpose().map_err(|e| AppError::Internal(e.to_string()))?;
        let c = self.reader();
        let mut st = c.prepare(
            "SELECT a.id, a.user_id, c.value, c.fetched_at FROM accounts a LEFT JOIN cache c ON c.key = ?1 || a.user_id \
             WHERE ?2 IS NULL OR a.id IN (SELECT value FROM json_each(?2)) \
             ORDER BY a.is_main DESC, a.sort_order, a.id",
        )?;
        let rows = st.query_map(params![prefix, only], |r| {
            let cached = match (r.get::<_, Option<String>>(2)?, r.get::<_, Option<i64>>(3)?) {
                (Some(value), Some(at)) => Some((value, at)),
                _ => None,
            };
            Ok((r.get(0)?, r.get(1)?, cached))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn cache_put(&self, key: &str, value: &str, fetched_at: i64) -> Result<()> {
        self.writer().execute(
            "INSERT OR REPLACE INTO cache (key, value, fetched_at) VALUES (?1, ?2, ?3)",
            params![key, value, fetched_at],
        )?;
        Ok(())
    }

    pub fn prune_cache(&self, now: i64) -> Result<usize> {
        const DAY_MS: i64 = 24 * 3_600_000;
        let c = self.conn();
        let mut gone = 0;
        for (from, to) in [("player:", "player;"), ("gamestats:", "gamestats;"), ("search:", "search;")] {
            gone += c.execute(
                "DELETE FROM cache WHERE key >= ?1 AND key < ?2 AND fetched_at < ?3",
                params![from, to, now - DAY_MS],
            )?;
        }
        gone += c.execute(
            "DELETE FROM cache WHERE key >= 'value:' AND key < 'value;' \
             AND CAST(substr(key, 7) AS INTEGER) NOT IN (SELECT user_id FROM accounts) AND fetched_at < ?1",
            [now - 30 * DAY_MS],
        )?;
        Ok(gone)
    }

    pub fn save_tracked(&self, rows: &[(String, String)]) -> Result<()> {
        let mut conn = self.writer();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM tracked", [])?;
        {
            let mut st = tx.prepare_cached("INSERT INTO tracked (instance_id, data) VALUES (?1, ?2)")?;
            for (id, data) in rows {
                st.execute(params![id, data])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn tracked(&self) -> Result<Vec<String>> {
        let c = self.reader();
        let mut st = c.prepare("SELECT data FROM tracked")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
