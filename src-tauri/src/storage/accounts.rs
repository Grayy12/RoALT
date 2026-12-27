use rusqlite::{Connection, OptionalExtension, Row, params};

use super::groups::with_group_defaults;
use super::timetable::leave_out_account;
use super::{Db, found, invalid};
use crate::commands::now_ms;
use crate::error::{AppError, Result};
use crate::model::{AccountPatch, AccountStatus, AccountSummary, Standing};

pub struct NewAccount<'a> {
    pub user_id: i64,
    pub username: &'a str,
    pub display_name: &'a str,
    pub cookie: &'a [u8],
    pub status: AccountStatus,
    pub checked_at: Option<i64>,
}

pub struct AccountMeta {
    pub alias: String,
    pub notes: String,
    pub favourite: bool,
}
const MAX_ALIAS: usize = 64;
const MAX_NOTES: usize = 2000;

const ACCOUNT_SELECT: &str = "SELECT a.id, a.user_id, a.username, a.display_name, a.alias, a.notes, \
     a.favourite, a.sort_order, \
     (SELECT group_concat(ag.group_id ORDER BY g.sort_order, g.id) \
        FROM account_groups ag JOIN groups g ON g.id = ag.group_id WHERE ag.account_id = a.id), \
     a.status, a.status_checked_at, a.created_at, a.allow_disconnect, a.launch_args, a.discord_muted, a.fps_cap, a.full_quality, a.is_main, \
     a.custom_flags, a.client_limits, a.profile, a.refreshed_at, a.standing, a.standing_until, a.rejoin_same_server \
     FROM accounts a";

impl Db {
    pub fn accounts(&self) -> Result<Vec<AccountSummary>> {
        let c = self.reader();
        let mut st = c.prepare(&format!("{ACCOUNT_SELECT} ORDER BY a.is_main DESC, a.sort_order, a.id"))?;
        Ok(st.query_map([], account_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn account_count(&self) -> Result<u32> {
        Ok(self.reader().query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))?)
    }

    pub fn account_ids(&self) -> Result<Vec<i64>> {
        let c = self.reader();
        let mut st = c.prepare("SELECT id FROM accounts ORDER BY is_main DESC, sort_order, id")?;
        Ok(st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn main_account(&self) -> Result<Option<i64>> {
        let c = self.reader();
        let mut st = c.prepare_cached("SELECT id FROM accounts WHERE is_main = 1")?;
        Ok(st.query_row([], |r| r.get(0)).optional()?)
    }

    pub fn account(&self, id: i64) -> Result<AccountSummary> {
        Ok(self.reader().query_row(&format!("{ACCOUNT_SELECT} WHERE a.id = ?1"), [id], account_row)?)
    }

    pub fn account_id_for_user(&self, user_id: i64) -> Result<Option<i64>> {
        let sql = "SELECT id FROM accounts WHERE user_id = ?1";
        Ok(self.conn().query_row(sql, [user_id], |r| r.get(0)).optional()?)
    }

    pub fn upsert_account(&self, a: &NewAccount) -> Result<i64> {
        let sql = "INSERT INTO accounts \
             (id, user_id, username, display_name, cookie, status, status_checked_at, sort_order, created_at, updated_at) \
             VALUES (MAX((SELECT COALESCE(MAX(id), 0) FROM accounts), \
                         (SELECT COALESCE(CAST(MAX(value) AS INTEGER), 0) FROM settings WHERE key = 'last_account_id')) + 1, \
                     ?1, ?2, ?3, ?4, ?5, ?6, (SELECT COALESCE(MAX(sort_order) + 1, 0) FROM accounts), ?7, ?7) \
             ON CONFLICT (user_id) DO UPDATE SET username = excluded.username, \
             display_name = excluded.display_name, cookie = excluded.cookie, status = excluded.status, \
             status_checked_at = excluded.status_checked_at, updated_at = excluded.updated_at \
             RETURNING id";
        let p = params![a.user_id, a.username, a.display_name, a.cookie, a.status.as_str(), a.checked_at, now_ms()];
        Ok(self.conn().query_row(sql, p, |r| r.get(0))?)
    }

    pub fn set_client_limits(&self, id: i64, prefs: Option<&crate::model::ClientPrefs>) -> Result<()> {
        let json = prefs.map(serde_json::to_string).transpose().map_err(|e| AppError::Internal(e.to_string()))?;
        found(self.conn().execute("UPDATE accounts SET client_limits = ?2 WHERE id = ?1", params![id, json])?)
    }

    pub fn remember_client_prefs(&self, id: i64, prefs: crate::model::ClientPrefs) -> Result<()> {
        let own = AccountSummary { client_limits: None, ..self.account(id)? };
        let inherited = with_group_defaults(own, &self.groups()?).client_limits.unwrap_or_default();
        self.set_client_limits(id, (inherited != prefs).then_some(&prefs))
    }

    pub fn account_profiles(&self) -> Result<std::collections::HashMap<i64, crate::performance::Profile>> {
        let c = self.reader();
        let mut st = c.prepare("SELECT id, profile FROM accounts WHERE profile IS NOT NULL")?;
        let rows: Vec<(i64, String)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows.into_iter().filter_map(|(id, j)| Some((id, serde_json::from_str(&j).ok()?))).collect())
    }

    pub fn set_meta(&self, id: i64, meta: &AccountMeta) -> Result<()> {
        write_meta(&self.conn(), id, meta)
    }

    pub fn update_account(&self, id: i64, patch: &AccountPatch) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let sql = "SELECT alias, notes, favourite FROM accounts WHERE id = ?1";
        let mut m =
            tx.query_row(sql, [id], |r| Ok(AccountMeta { alias: r.get(0)?, notes: r.get(1)?, favourite: r.get(2)? }))?;
        if let Some(v) = &patch.alias {
            m.alias = v.clone();
        }
        if let Some(v) = &patch.notes {
            m.notes = v.clone();
        }
        if let Some(v) = patch.favourite {
            m.favourite = v;
        }
        write_meta(&tx, id, &m)?;
        if let Some(ids) = &patch.group_ids {
            replace_groups(&tx, id, ids)?;
        }
        if let Some(v) = patch.allow_disconnect {
            tx.execute("UPDATE accounts SET allow_disconnect = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = patch.rejoin_same_server {
            tx.execute("UPDATE accounts SET rejoin_same_server = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = &patch.launch_args {
            let v = Some(v.trim()).filter(|v| !v.is_empty());
            tx.execute("UPDATE accounts SET launch_args = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = patch.discord_muted {
            tx.execute("UPDATE accounts SET discord_muted = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = patch.fps_cap {
            tx.execute("UPDATE accounts SET fps_cap = ?2 WHERE id = ?1", params![id, Some(v).filter(|&v| v != 0)])?;
        }
        if let Some(v) = patch.full_quality {
            tx.execute("UPDATE accounts SET full_quality = ?2 WHERE id = ?1", params![id, v])?;
        }
        if patch.clear_client_limits == Some(true) {
            tx.execute("UPDATE accounts SET client_limits = NULL WHERE id = ?1", [id])?;
        }
        if let Some(v) = &patch.custom_flags {
            let json = if v.is_empty() {
                None
            } else {
                Some(serde_json::to_string(v).map_err(|e| AppError::Internal(e.to_string()))?)
            };
            tx.execute("UPDATE accounts SET custom_flags = ?2 WHERE id = ?1", params![id, json])?;
        }
        if let Some(v) = &patch.profile {
            let json = if *v == Default::default() {
                None
            } else {
                Some(serde_json::to_string(v).map_err(|e| AppError::Internal(e.to_string()))?)
            };
            tx.execute("UPDATE accounts SET profile = ?2 WHERE id = ?1", params![id, json])?;
        }
        if let Some(v) = patch.main {
            if v {
                tx.execute("UPDATE accounts SET is_main = 0 WHERE id <> ?1 AND is_main = 1", [id])?;
            }
            tx.execute("UPDATE accounts SET is_main = ?2 WHERE id = ?1", params![id, v])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn account_cookie(&self, id: i64) -> Result<(i64, Vec<u8>)> {
        let sql = "SELECT user_id, cookie FROM accounts WHERE id = ?1";
        Ok(self.reader().query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    pub fn all_account_cookies(&self) -> Result<Vec<(i64, i64, Vec<u8>)>> {
        let c = self.reader();
        let mut st = c.prepare("SELECT id, user_id, cookie FROM accounts")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_cookie(&self, id: i64, blob: &[u8]) -> Result<()> {
        let sql = "UPDATE accounts SET cookie = ?2, updated_at = ?3 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, blob, now_ms()])?)
    }

    pub fn set_refreshed(&self, id: i64, at: i64) -> Result<()> {
        found(self.conn().execute("UPDATE accounts SET refreshed_at = ?2 WHERE id = ?1", params![id, at])?)
    }

    pub fn set_standing(&self, id: i64, standing: Standing, until: Option<i64>) -> Result<()> {
        let sql = "UPDATE accounts SET standing = ?2, standing_until = ?3 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, standing.as_str(), until])?)
    }

    pub fn set_status(
        &self,
        id: i64,
        status: AccountStatus,
        checked_at: i64,
        username: Option<&str>,
        display_name: Option<&str>,
    ) -> Result<()> {
        let sql = "UPDATE accounts SET status = ?2, status_checked_at = ?3, username = COALESCE(?4, username), \
             display_name = COALESCE(?5, display_name), updated_at = ?6 WHERE id = ?1";
        found(self.conn().execute(sql, params![id, status.as_str(), checked_at, username, display_name, now_ms()])?)
    }

    pub fn reorder_accounts(&self, ids: &[i64]) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let current: Vec<i64> = tx
            .prepare("SELECT id FROM accounts ORDER BY sort_order, id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut order: Vec<i64> = Vec::with_capacity(current.len());
        for id in ids.iter().chain(&current) {
            if current.contains(id) && !order.contains(id) {
                order.push(*id);
            }
        }
        for (i, id) in order.iter().enumerate() {
            tx.execute("UPDATE accounts SET sort_order = ?1 WHERE id = ?2", params![i as i64, id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_accounts(&self, ids: &[i64]) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        for id in ids {
            tx.execute(
                "DELETE FROM cache WHERE key IN \
                 (SELECT 'info:' || user_id FROM accounts WHERE id = ?1 \
                  UNION ALL SELECT 'headshot:' || user_id FROM accounts WHERE id = ?1 \
                  UNION ALL SELECT 'value:' || user_id FROM accounts WHERE id = ?1)",
                [id],
            )?;
            tx.execute(
                "INSERT INTO settings (key, value) VALUES ('last_account_id', ?1) ON CONFLICT (key) \
                 DO UPDATE SET value = MAX(CAST(value AS INTEGER), ?1)",
                [id],
            )?;
            tx.execute("UPDATE favourites SET account_ids = (SELECT json_group_array(value) FROM json_each(account_ids) WHERE value <> ?1)", [id])?;
            leave_out_account(&tx, *id)?;
            tx.execute("DELETE FROM events WHERE stream = 'activity' AND account_id = ?1", [id])?;
            tx.execute("DELETE FROM accounts WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_account_groups(&self, account_id: i64, group_ids: &[i64]) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        found(tx.execute("UPDATE accounts SET updated_at = ?2 WHERE id = ?1", [account_id, now_ms()])?)?;
        replace_groups(&tx, account_id, group_ids)?;
        tx.commit()?;
        Ok(())
    }
}

fn account_row(r: &Row) -> rusqlite::Result<AccountSummary> {
    let groups: Option<String> = r.get(8)?;
    Ok(AccountSummary {
        id: r.get(0)?,
        user_id: r.get(1)?,
        username: r.get(2)?,
        display_name: r.get(3)?,
        alias: r.get(4)?,
        notes: r.get(5)?,
        favourite: r.get(6)?,
        sort_order: r.get(7)?,
        group_ids: groups.map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default(),
        status: {
            let s: String = r.get(9)?;
            let status = AccountStatus::parse(&s);
            if status.as_str() != s {
                log::debug!("unknown account status {s:?}");
            }
            status
        },
        status_checked_at: r.get(10)?,
        created_at: r.get(11)?,
        allow_disconnect: r.get(12)?,
        launch_args: r.get(13)?,
        discord_muted: r.get(14)?,
        fps_cap: r.get(15)?,
        full_quality: r.get(16)?,
        main: r.get(17)?,
        custom_flags: {
            let json: Option<String> = r.get(18)?;
            json.and_then(|j| {
                serde_json::from_str(&j)
                    .inspect_err(|e| log::warn!("account custom flags unreadable, none used: {e}"))
                    .ok()
            })
            .unwrap_or_default()
        },
        client_limits: {
            let json: Option<String> = r.get(19)?;
            json.and_then(|j| {
                serde_json::from_str(&j)
                    .inspect_err(|e| log::warn!("account client limits unreadable, none used: {e}"))
                    .ok()
            })
        },
        profile: {
            let json: Option<String> = r.get(20)?;
            json.and_then(|j| {
                serde_json::from_str(&j).inspect_err(|e| log::warn!("account profile unreadable, none used: {e}")).ok()
            })
        },
        refreshed_at: r.get(21)?,
        standing: Standing::parse(&r.get::<_, String>(22)?),
        standing_until: r.get(23)?,
        rejoin_same_server: r.get(24)?,
    })
}

pub fn check_meta(m: &AccountMeta) -> Result<()> {
    if m.alias.trim().chars().count() > MAX_ALIAS {
        return Err(invalid(tr!("Alias can be at most {max} characters.", max = MAX_ALIAS)));
    }
    if m.notes.chars().count() > MAX_NOTES {
        return Err(invalid(tr!("Notes can be at most {max} characters.", max = MAX_NOTES)));
    }
    Ok(())
}

fn write_meta(c: &Connection, id: i64, m: &AccountMeta) -> Result<()> {
    check_meta(m)?;
    let alias = m.alias.trim();
    let sql = "UPDATE accounts SET alias = ?2, notes = ?3, favourite = ?4, updated_at = ?5 WHERE id = ?1";
    found(c.execute(sql, params![id, alias, m.notes, m.favourite, now_ms()])?)
}

fn replace_groups(c: &Connection, account_id: i64, group_ids: &[i64]) -> Result<()> {
    c.execute("DELETE FROM account_groups WHERE account_id = ?1", [account_id])?;
    for &gid in group_ids {
        let exists: bool = c.query_row("SELECT EXISTS (SELECT 1 FROM groups WHERE id = ?1)", [gid], |r| r.get(0))?;
        if !exists {
            return Err(invalid(tr!("That group no longer exists.")));
        }
        c.execute("INSERT OR IGNORE INTO account_groups (account_id, group_id) VALUES (?1, ?2)", [account_id, gid])?;
    }
    Ok(())
}
