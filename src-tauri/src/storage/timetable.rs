use rusqlite::{Connection, Transaction, params};

use super::{Db, found, id_list};
use crate::error::{AppError, Result};
use crate::model::TimetableRun;
use crate::timetable::{LocalTime, without_favourite};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimetableRow {
    pub id: i64,
    pub account_ids: Vec<i64>,
    pub favourite_ids: Vec<i64>,
    pub minute_of_day: i64,
    pub every_days: i64,
    pub starts_on: i64,
    pub start_closed: bool,
    pub enabled: bool,
    pub last_run_day: Option<i64>,
    pub last_run: Option<TimetableRun>,
}

fn rows(c: &Connection) -> Result<Vec<TimetableRow>> {
    let mut st = c.prepare(
        "SELECT id, account_ids, favourite_ids, minute_of_day, every_days, starts_on, start_closed, enabled, \
         last_run_day, last_note FROM timetable ORDER BY id",
    )?;
    let ids = |json: String| serde_json::from_str(&json).unwrap_or_default();
    let rows = st.query_map([], |r| {
        Ok(TimetableRow {
            id: r.get(0)?,
            account_ids: ids(r.get(1)?),
            favourite_ids: ids(r.get(2)?),
            minute_of_day: r.get(3)?,
            every_days: r.get(4)?,
            starts_on: r.get(5)?,
            start_closed: r.get(6)?,
            enabled: r.get(7)?,
            last_run_day: r.get(8)?,
            last_run: r.get::<_, Option<String>>(9)?.and_then(|note| serde_json::from_str(&note).ok()),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Db {
    pub fn timetable(&self) -> Result<Vec<TimetableRow>> {
        rows(&self.reader())
    }

    pub fn timetable_add(&self, rule: &TimetableRow) -> Result<i64> {
        Ok(self.conn().query_row(
            "INSERT INTO timetable (account_ids, favourite_ids, minute_of_day, every_days, starts_on, start_closed, \
             enabled, last_run_day) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id",
            params![
                id_list(&rule.account_ids),
                id_list(&rule.favourite_ids),
                rule.minute_of_day,
                rule.every_days,
                rule.starts_on,
                rule.start_closed,
                rule.enabled,
                rule.last_run_day
            ],
            |r| r.get(0),
        )?)
    }

    pub fn timetable_change(&self, rule: &TimetableRow) -> Result<()> {
        found(self.conn().execute(
            "UPDATE timetable SET account_ids = ?2, favourite_ids = ?3, minute_of_day = ?4, every_days = ?5, \
             starts_on = ?6, start_closed = ?7, enabled = ?8, last_run_day = ?9 WHERE id = ?1",
            params![
                rule.id,
                id_list(&rule.account_ids),
                id_list(&rule.favourite_ids),
                rule.minute_of_day,
                rule.every_days,
                rule.starts_on,
                rule.start_closed,
                rule.enabled,
                rule.last_run_day
            ],
        )?)
    }

    pub fn timetable_remove(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM timetable WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn timetable_claim_day(&self, id: i64, day: i64) -> Result<()> {
        found(self.conn().execute("UPDATE timetable SET last_run_day = ?2 WHERE id = ?1", [id, day])?)
    }

    pub fn timetable_finish(&self, id: i64, run: &TimetableRun) -> Result<()> {
        let note = serde_json::to_string(run).map_err(|e| AppError::Internal(e.to_string()))?;
        self.conn().execute("UPDATE timetable SET last_note = ?2 WHERE id = ?1", params![id, note])?;
        Ok(())
    }
}

pub(super) fn leave_out_account(tx: &Transaction, id: i64) -> Result<()> {
    tx.execute(
        "UPDATE timetable SET account_ids = \
         (SELECT json_group_array(value ORDER BY key) FROM json_each(account_ids) WHERE value <> ?1)",
        [id],
    )?;
    tx.execute("UPDATE timetable SET enabled = 0 WHERE account_ids = '[]'", [])?;
    Ok(())
}

pub(super) fn leave_out_favourite(tx: &Transaction, id: i64, now: LocalTime) -> Result<()> {
    for rule in rows(tx)?.into_iter().filter(|r| r.favourite_ids.contains(&id)) {
        let rule = without_favourite(rule, id, now);
        tx.execute(
            "UPDATE timetable SET favourite_ids = ?2, starts_on = ?3, enabled = ?4 WHERE id = ?1",
            params![rule.id, id_list(&rule.favourite_ids), rule.starts_on, rule.enabled],
        )?;
    }
    Ok(())
}
