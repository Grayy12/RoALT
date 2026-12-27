use rusqlite::{Connection, OptionalExtension, params};

use super::Db;
use crate::commands::now_ms;
use crate::error::Result;
use crate::model::VaultMode;
use crate::vault::{Kdf, RecoveryRecord, VaultRecord};

impl Db {
    pub fn vault_record(&self) -> Result<Option<VaultRecord>> {
        let sql = "SELECT mode, wrapped_key, kdf_salt, kdf_m_kib, kdf_t, kdf_p FROM vault WHERE id = 1";
        let rec = self
            .conn()
            .query_row(sql, [], |r| {
                let mode = match r.get::<_, String>(0)?.as_str() {
                    "master" => VaultMode::Master,
                    "dpapi" => VaultMode::Dpapi,
                    other => {
                        log::warn!("unknown vault mode {other:?}; treating it as dpapi");
                        VaultMode::Dpapi
                    }
                };
                let kdf = match (r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?) {
                    (Some(salt), Some(m_kib), Some(t), Some(p)) => Some(Kdf { salt, m_kib, t, p }),
                    _ => None,
                };
                Ok(VaultRecord { mode, wrapped_key: r.get(1)?, kdf })
            })
            .optional()?;
        Ok(rec)
    }

    pub fn save_vault_record(&self, rec: &VaultRecord) -> Result<()> {
        self.save_vault(rec, None)
    }

    pub fn save_vault_and_recovery(&self, rec: &VaultRecord, recovery: &RecoveryRecord) -> Result<()> {
        self.save_vault(rec, Some(recovery))
    }

    fn save_vault(&self, rec: &VaultRecord, recovery: Option<&RecoveryRecord>) -> Result<()> {
        let (mode, kdf) = match rec.mode {
            VaultMode::Dpapi => ("dpapi", None),
            VaultMode::Master => ("master", rec.kdf.as_ref()),
        };
        let mut c = self.conn();
        let _ = c.execute_batch("PRAGMA secure_delete = ON;");
        let res = (|| -> Result<()> {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT OR REPLACE INTO vault (id, mode, wrapped_key, kdf_salt, kdf_m_kib, kdf_t, kdf_p) \
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    mode,
                    rec.wrapped_key,
                    kdf.map(|k| &k.salt),
                    kdf.map(|k| k.m_kib),
                    kdf.map(|k| k.t),
                    kdf.map(|k| k.p)
                ],
            )?;
            if rec.mode == VaultMode::Dpapi {
                tx.execute("DELETE FROM vault_recovery", [])?;
            }
            if let Some(r) = recovery {
                write_recovery(&tx, r)?;
            }
            tx.commit()?;
            flush_old_wraps(&c)
        })();
        let _ = c.execute_batch("PRAGMA secure_delete = OFF;");
        res
    }

    pub fn recovery_record(&self) -> Result<Option<RecoveryRecord>> {
        let sql = "SELECT wrapped_key, kdf_salt, kdf_m_kib, kdf_t, kdf_p FROM vault_recovery WHERE id = 1";
        let rec = self
            .reader()
            .query_row(sql, [], |r| {
                Ok(RecoveryRecord {
                    wrapped_key: r.get(0)?,
                    kdf: Kdf { salt: r.get(1)?, m_kib: r.get(2)?, t: r.get(3)?, p: r.get(4)? },
                })
            })
            .optional()?;
        Ok(rec)
    }

    pub fn save_recovery_record(&self, recovery: &RecoveryRecord) -> Result<()> {
        let c = self.conn();
        let _ = c.execute_batch("PRAGMA secure_delete = ON;");
        let res = write_recovery(&c, recovery).and_then(|()| flush_old_wraps(&c));
        let _ = c.execute_batch("PRAGMA secure_delete = OFF;");
        res
    }

    pub fn commit_key_rotation(
        &self,
        rec: &VaultRecord,
        cookies: &[(i64, Vec<u8>)],
        favourites: &[(i64, Vec<u8>)],
        schedules: &[(i64, Vec<u8>)],
        values: &[(&str, Option<String>)],
    ) -> Result<()> {
        let (mode, kdf) = match rec.mode {
            VaultMode::Dpapi => ("dpapi", None),
            VaultMode::Master => ("master", rec.kdf.as_ref()),
        };
        let now = now_ms();
        let mut c = self.conn();
        let _ = c.execute_batch("PRAGMA secure_delete = ON;");
        let res = (|| -> Result<()> {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT OR REPLACE INTO vault (id, mode, wrapped_key, kdf_salt, kdf_m_kib, kdf_t, kdf_p) \
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    mode,
                    rec.wrapped_key,
                    kdf.map(|k| &k.salt),
                    kdf.map(|k| k.m_kib),
                    kdf.map(|k| k.t),
                    kdf.map(|k| k.p)
                ],
            )?;
            tx.execute("DELETE FROM vault_recovery", [])?;
            for (id, blob) in cookies {
                tx.execute("UPDATE accounts SET cookie = ?2, updated_at = ?3 WHERE id = ?1", params![id, blob, now])?;
            }
            for (id, blob) in favourites {
                tx.execute("UPDATE favourites SET target = ?2 WHERE id = ?1", params![id, blob])?;
            }
            for (id, blob) in schedules {
                tx.execute("UPDATE remote_schedules SET target = ?2 WHERE id = ?1", params![id, blob])?;
            }
            for (key, value) in values {
                if let Some(value) = value {
                    tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", params![key, value])?;
                }
            }
            tx.commit()?;
            if values.iter().any(|(k, v)| *k == "settings" && v.is_some()) {
                *self.settings_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
            }
            flush_old_wraps(&c)
        })();
        let _ = c.execute_batch("PRAGMA secure_delete = OFF;");
        res
    }
}

fn write_recovery(c: &Connection, r: &RecoveryRecord) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO vault_recovery (id, wrapped_key, kdf_salt, kdf_m_kib, kdf_t, kdf_p) \
         VALUES (1, ?1, ?2, ?3, ?4, ?5)",
        params![r.wrapped_key, r.kdf.salt, r.kdf.m_kib, r.kdf.t, r.kdf.p],
    )?;
    Ok(())
}

fn flush_old_wraps(c: &Connection) -> Result<()> {
    match c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0)) {
        Ok(0) => {}
        Ok(_) => log::warn!("database journal not flushed after a vault change: busy"),
        Err(e) => log::warn!("database journal not flushed after a vault change: {e}"),
    }
    Ok(())
}
