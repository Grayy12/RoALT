use rusqlite::{OptionalExtension, Row, params};

use super::{Db, scope_column};
use crate::error::Result;
use crate::model::RemoteRole;
use crate::remote::schedule::ScheduleState;
use crate::remote::scope::Scope;

#[derive(Debug, PartialEq)]
pub struct FirstSession {
    pub replaced: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct RemoteDeviceRow {
    pub id: String,
    pub label: String,
    pub pubkey: Vec<u8>,
    pub room_token: String,
    pub role: RemoteRole,
    pub scope: Scope,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct ScheduleRow {
    pub id: i64,
    pub device_id: String,
    pub at: i64,
    pub action: String,
    pub target: Option<Vec<u8>>,
    pub state: ScheduleState,
    pub note: Option<String>,
}

impl Db {
    pub fn remote_devices(&self) -> Result<Vec<RemoteDeviceRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!("{REMOTE_DEVICE_SELECT} ORDER BY created_at DESC"))?;
        let rows = st.query_map([], remote_device_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remote_device(&self, id: &str) -> Result<Option<RemoteDeviceRow>> {
        Ok(self
            .conn()
            .query_row(&format!("{REMOTE_DEVICE_SELECT} WHERE id = ?1"), [id], remote_device_row)
            .optional()?)
    }

    pub fn remote_device_insert(&self, d: &RemoteDeviceRow, pending_ms: i64, replaces: &[String]) -> Result<()> {
        let role_str = match d.role {
            RemoteRole::Control => "control",
            RemoteRole::Readonly => "readonly",
        };
        let replaces = (!replaces.is_empty()).then(|| replaces.join(" "));
        self.conn().execute(
            "INSERT INTO remote_devices (id, label, pubkey, room_token, role, created_at, last_seen_at, pending_ms, replaces, scope) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![d.id, d.label, d.pubkey, d.room_token, role_str, d.created_at, d.last_seen_at, pending_ms, replaces, d.scope.to_column()],
        )?;
        Ok(())
    }

    pub fn remote_device_set_push(&self, id: &str, push: Option<&str>) -> Result<bool> {
        Ok(self.conn().execute("UPDATE remote_devices SET push = ?1 WHERE id = ?2", params![push, id])? > 0)
    }

    pub fn remote_device_set_scope(&self, id: &str, scope: &Scope) -> Result<bool> {
        Ok(self.conn().execute("UPDATE remote_devices SET scope = ?1 WHERE id = ?2", params![scope.to_column(), id])?
            > 0)
    }

    pub fn remote_device_pushes(&self) -> Result<Vec<(String, String, Scope)>> {
        let c = self.conn();
        let mut st =
            c.prepare("SELECT id, push, scope FROM remote_devices WHERE push IS NOT NULL ORDER BY last_seen_at DESC")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, scope_column(r, 2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remote_device_remove(&self, id: &str) -> Result<bool> {
        let n = self.conn().execute("DELETE FROM remote_devices WHERE id = ?1", [id])?;
        Ok(n > 0)
    }

    pub fn remote_device_update(&self, id: &str, label: Option<&str>, role: Option<RemoteRole>) -> Result<bool> {
        let c = self.conn();
        let mut changed = 0;
        if let Some(lbl) = label {
            let clean: String = lbl.trim().chars().take(64).collect();
            if !clean.is_empty() {
                changed += c.execute("UPDATE remote_devices SET label = ?1 WHERE id = ?2", params![clean, id])?;
            }
        }
        if let Some(r) = role {
            let role_str = match r {
                RemoteRole::Control => "control",
                RemoteRole::Readonly => "readonly",
            };
            changed += c.execute("UPDATE remote_devices SET role = ?1 WHERE id = ?2", params![role_str, id])?;
        }
        Ok(changed > 0)
    }

    pub fn remote_device_touch_seen(&self, id: &str, at: i64) -> Result<Option<FirstSession>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let pending: Option<Option<String>> = tx
            .query_row("SELECT replaces FROM remote_devices WHERE id = ?1 AND pending_ms IS NOT NULL", [id], |r| {
                r.get(0)
            })
            .optional()?;
        tx.execute(
            "UPDATE remote_devices SET last_seen_at = ?1, pending_ms = NULL, replaces = NULL WHERE id = ?2",
            params![at, id],
        )?;
        let mut replaced = Vec::new();
        for old in pending.iter().flatten().flat_map(|ids| ids.split_whitespace()).filter(|old| *old != id) {
            tx.execute("UPDATE remote_schedules SET device_id = ?1 WHERE device_id = ?2", [id, old])?;
            if tx.execute("DELETE FROM remote_devices WHERE id = ?1", [old])? > 0 {
                replaced.push(old.to_owned());
            }
        }
        tx.commit()?;
        Ok(pending.map(|_| FirstSession { replaced }))
    }

    pub fn remote_schedule_add(
        &self,
        device: &str,
        at: i64,
        action: &str,
        target: Option<&[u8]>,
        now: i64,
        most: u32,
    ) -> Result<bool> {
        let added = self.conn().execute(
            "INSERT INTO remote_schedules (device_id, at, action, target, created_at) SELECT ?1, ?2, ?3, ?4, ?5 \
             WHERE (SELECT COUNT(*) FROM remote_schedules WHERE state = 'waiting') < ?6",
            params![device, at, action, target, now, most],
        )?;
        Ok(added > 0)
    }

    pub fn remote_schedules(&self) -> Result<Vec<ScheduleRow>> {
        self.schedules_where("1 = ?1", 1)
    }

    pub fn remote_schedules_due(&self, now: i64) -> Result<Vec<ScheduleRow>> {
        self.schedules_where("state = 'waiting' AND at <= ?1", now)
    }

    fn schedules_where(&self, filter: &str, value: i64) -> Result<Vec<ScheduleRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT id, device_id, at, action, target, state, note FROM remote_schedules WHERE {filter} ORDER BY at, id"
        ))?;
        let rows = st.query_map([value], |r| {
            Ok(ScheduleRow {
                id: r.get(0)?,
                device_id: r.get(1)?,
                at: r.get(2)?,
                action: r.get(3)?,
                target: r.get(4)?,
                state: ScheduleState::parse(&r.get::<_, String>(5)?),
                note: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remote_schedule_claim(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn()
            .execute("UPDATE remote_schedules SET state = 'running' WHERE id = ?1 AND state = 'waiting'", [id])?
            > 0)
    }

    pub fn remote_schedule_finish(&self, id: i64, state: ScheduleState, note: Option<&str>) -> Result<()> {
        self.conn().execute(
            "UPDATE remote_schedules SET state = ?2, note = ?3 WHERE id = ?1",
            params![id, state.as_str(), note],
        )?;
        Ok(())
    }

    pub fn remote_schedule_remove(&self, id: i64) -> Result<bool> {
        Ok(self.conn().execute("DELETE FROM remote_schedules WHERE id = ?1 AND state != 'running'", [id])? > 0)
    }

    pub fn remote_schedules_tidy(&self, before: i64, interrupted: &str) -> Result<()> {
        let c = self.conn();
        c.execute("UPDATE remote_schedules SET state = 'missed', note = ?1 WHERE state = 'running'", [interrupted])?;
        c.execute("DELETE FROM remote_schedules WHERE state IN ('done', 'missed') AND at < ?1", [before])?;
        Ok(())
    }

    pub fn remote_pending_ids(&self) -> Result<Vec<String>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT id FROM remote_devices WHERE pending_ms IS NOT NULL")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remote_devices_spend_pending(&self, ms: i64) -> Result<Vec<String>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute("UPDATE remote_devices SET pending_ms = pending_ms - ?1 WHERE pending_ms IS NOT NULL", [ms])?;
        let labels = tx
            .prepare("DELETE FROM remote_devices WHERE pending_ms <= 0 RETURNING label")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        tx.commit()?;
        Ok(labels)
    }
}

const REMOTE_DEVICE_SELECT: &str =
    "SELECT id, label, pubkey, room_token, role, created_at, last_seen_at, scope FROM remote_devices";

fn remote_device_row(r: &Row) -> rusqlite::Result<RemoteDeviceRow> {
    Ok(RemoteDeviceRow {
        id: r.get(0)?,
        label: r.get(1)?,
        pubkey: r.get(2)?,
        room_token: r.get(3)?,
        role: parse_remote_role(&r.get::<_, String>(4)?),
        created_at: r.get(5)?,
        last_seen_at: r.get(6)?,
        scope: scope_column(r, 7)?,
    })
}

pub(super) fn parse_remote_role(raw: &str) -> RemoteRole {
    if raw == "control" { RemoteRole::Control } else { RemoteRole::Readonly }
}
