use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Db, found, invalid, scope_column};
use crate::commands::now_ms;
use crate::error::{AppError, Result};
use crate::model::{AccountSummary, Group, GroupDefaults, GroupInput};
use crate::remote::scope::Scope;

const MAX_GROUP_NAME: usize = 40;

const GROUP_SELECT: &str = "SELECT id, name, color, sort_order, defaults FROM groups";

impl Db {
    pub fn full_quality_accounts(&self) -> Result<Vec<i64>> {
        let groups = self.groups()?;
        let c = self.reader();
        let mut st = c.prepare_cached("SELECT id FROM accounts WHERE full_quality = 1")?;
        let mut ids: Vec<i64> = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        if groups.iter().any(|g| g.defaults.full_quality.is_some()) {
            let mut st = c.prepare_cached("SELECT account_id, group_id FROM account_groups")?;
            let pairs: Vec<(i64, i64)> =
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            let mut members: Vec<i64> = pairs.iter().map(|p| p.0).collect();
            members.sort_unstable();
            members.dedup();
            for account in members {
                if ids.contains(&account) {
                    continue;
                }
                let says =
                    groups.iter().filter(|g| pairs.contains(&(account, g.id))).find_map(|g| g.defaults.full_quality);
                if says == Some(true) {
                    ids.push(account);
                }
            }
        }
        Ok(ids)
    }

    pub fn groups(&self) -> Result<Vec<Group>> {
        let c = self.reader();
        let mut st = c.prepare_cached(&format!("{GROUP_SELECT} ORDER BY sort_order, id"))?;
        Ok(st.query_map([], group_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_group(&self, g: &GroupInput) -> Result<Group> {
        let c = self.conn();
        let id = write_group(&c, g.id, &g.name, g.color.as_deref())?;
        if let Some(d) = &g.defaults {
            write_group_defaults(&c, id, d)?;
        }
        Ok(c.query_row(&format!("{GROUP_SELECT} WHERE id = ?1"), [id], group_row)?)
    }

    pub fn set_group_defaults(&self, id: i64, d: &GroupDefaults) -> Result<()> {
        write_group_defaults(&self.conn(), id, d)
    }

    pub fn effective(&self, id: i64) -> Result<AccountSummary> {
        Ok(with_group_defaults(self.account(id)?, &self.groups()?))
    }

    pub fn remove_group(&self, id: i64) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM groups WHERE id = ?1", [id])?;
        let limited: Vec<(String, Scope)> = {
            let mut st = tx.prepare("SELECT id, scope FROM remote_devices WHERE scope IS NOT NULL")?;
            st.query_map([], |r| Ok((r.get(0)?, scope_column(r, 1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for (device, scope) in limited {
            if let Scope::Groups(mut groups) = scope
                && groups.remove(&id)
            {
                tx.execute(
                    "UPDATE remote_devices SET scope = ?1 WHERE id = ?2",
                    params![Scope::Groups(groups).to_column(), device],
                )?;
            }
        }
        let with_options: Vec<(i64, String)> = {
            let mut st = tx.prepare("SELECT id, options FROM favourites WHERE options IS NOT NULL")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for (favourite, json) in with_options {
            let Ok(mut o) = serde_json::from_str::<crate::model::FavouriteOptions>(&json) else { continue };
            if o.group_ids.contains(&id) {
                o.group_ids.retain(|g| *g != id);
                let json = (o != Default::default())
                    .then(|| serde_json::to_string(&o))
                    .transpose()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                tx.execute("UPDATE favourites SET options = ?2 WHERE id = ?1", params![favourite, json])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn clear_group_overrides(&self, group_id: i64) -> Result<u32> {
        let g = self.groups()?.into_iter().find(|g| g.id == group_id).ok_or(AppError::NotFound)?;
        let d = &g.defaults;
        let mut sets = Vec::new();
        if d.fps_cap.is_some() {
            sets.push("fps_cap = NULL");
        }
        if d.launch_args.is_some() {
            sets.push("launch_args = NULL");
        }
        if d.client.is_some() {
            sets.push("client_limits = NULL");
        }
        if d.full_quality.is_some() {
            sets.push("full_quality = 0");
        }
        if d.allow_disconnect.is_some() {
            sets.push("allow_disconnect = 0");
        }
        if d.rejoin_same_server.is_some() {
            sets.push("rejoin_same_server = 0");
        }
        if d.discord_muted.is_some() {
            sets.push("discord_muted = 0");
        }
        if d.mute_on_launch.is_some() {
            sets.push("profile = CASE WHEN json_valid(profile) THEN NULLIF(json_remove(profile, '$.muteOnLaunch'), '{}') ELSE profile END");
        }
        if sets.is_empty() {
            return Ok(0);
        }
        let sql = format!(
            "UPDATE accounts SET {}, updated_at = ?2 WHERE id IN (SELECT account_id FROM account_groups WHERE group_id = ?1)",
            sets.join(", ")
        );
        let n = self.conn().execute(&sql, params![group_id, now_ms()])?;
        Ok(n as u32)
    }

    pub fn group_by_name_or_create(&self, name: &str, color: Option<&str>) -> Result<i64> {
        let c = self.conn();
        let sql = "SELECT id FROM groups WHERE name = ?1";
        match c.query_row(sql, [name.trim()], |r| r.get(0)).optional()? {
            Some(id) => Ok(id),
            None => write_group(&c, None, name, color),
        }
    }

    pub fn group_members(&self) -> Result<Vec<(i64, i64)>> {
        let c = self.reader();
        let mut st = c.prepare("SELECT account_id, group_id FROM account_groups")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn group_row(r: &Row) -> rusqlite::Result<Group> {
    let defaults = r.get::<_, Option<String>>(4)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    Ok(Group { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, sort_order: r.get(3)?, defaults })
}

pub(super) fn color(c: Option<&str>) -> Result<Option<String>> {
    match c.map(str::trim) {
        None | Some("") => Ok(None),
        Some(c) if c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()) => {
            Ok(Some(c.to_ascii_lowercase()))
        }
        Some(_) => Err(invalid(tr!("Colour must look like #a1b2c3."))),
    }
}

pub fn group_mute(a: &AccountSummary, groups: &[Group]) -> Option<bool> {
    groups.iter().filter(|g| a.group_ids.contains(&g.id)).find_map(|g| g.defaults.mute_on_launch)
}

pub fn with_group_defaults(mut a: AccountSummary, groups: &[Group]) -> AccountSummary {
    let mine: Vec<&GroupDefaults> =
        groups.iter().filter(|g| a.group_ids.contains(&g.id)).map(|g| &g.defaults).collect();
    let switch =
        |own: bool, of: fn(&GroupDefaults) -> Option<bool>| own || mine.iter().find_map(|d| of(d)).unwrap_or(false);
    a.full_quality = switch(a.full_quality, |d| d.full_quality);
    a.discord_muted = switch(a.discord_muted, |d| d.discord_muted);
    a.allow_disconnect = switch(a.allow_disconnect, |d| d.allow_disconnect);
    a.rejoin_same_server = switch(a.rejoin_same_server, |d| d.rejoin_same_server);
    a.fps_cap = a.fps_cap.or_else(|| mine.iter().find_map(|d| d.fps_cap));
    a.launch_args = a.launch_args.or_else(|| mine.iter().find_map(|d| d.launch_args.clone()));
    a.client_limits = a.client_limits.or_else(|| mine.iter().find_map(|d| d.client));
    a
}

fn write_group_defaults(c: &Connection, id: i64, d: &GroupDefaults) -> Result<()> {
    let d = GroupDefaults {
        fps_cap: d.fps_cap.filter(|f| *f > 0),
        launch_args: d.launch_args.as_deref().map(str::trim).filter(|a| !a.is_empty()).map(str::to_owned),
        client: d.client.filter(|p| *p != Default::default()),
        ..d.clone()
    };
    let json = (d != GroupDefaults::default())
        .then(|| serde_json::to_string(&d))
        .transpose()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    found(c.execute("UPDATE groups SET defaults = ?2 WHERE id = ?1", params![id, json])?)
}

fn write_group(c: &Connection, id: Option<i64>, name: &str, color_in: Option<&str>) -> Result<i64> {
    let name = name.trim();
    if !(1..=MAX_GROUP_NAME).contains(&name.chars().count()) {
        return Err(invalid(tr!("Group names need 1 to {max} characters.", max = MAX_GROUP_NAME)));
    }
    let color = color(color_in)?;
    let sql = "SELECT EXISTS (SELECT 1 FROM groups WHERE name = ?1 AND id IS NOT ?2)";
    if c.query_row(sql, params![name, id], |r| r.get::<_, bool>(0))? {
        return Err(invalid(tr!("A group called \"{name}\" already exists.", name = name)));
    }
    match id {
        None => {
            let sql = "INSERT INTO groups (name, color, sort_order) \
                 VALUES (?1, ?2, (SELECT COALESCE(MAX(sort_order) + 1, 0) FROM groups)) RETURNING id";
            Ok(c.query_row(sql, params![name, color], |r| r.get(0))?)
        }
        Some(id) => {
            found(c.execute("UPDATE groups SET name = ?2, color = ?3 WHERE id = ?1", params![id, name, color])?)?;
            Ok(id)
        }
    }
}
