use std::collections::HashMap;
use std::sync::{Arc, MutexGuard};

use rusqlite::{OptionalExtension, params};

use super::{Db, readable_settings};
use crate::commands::now_ms;
use crate::error::{AppError, Result};
use crate::model::Settings;

impl Db {
    pub fn game_rules(&self) -> Result<std::collections::HashMap<i64, crate::model::GameRule>> {
        if let Some(cached) = self.rules_cache.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return Ok((**cached).clone());
        }
        let c = self.writer();
        if let Some(cached) = self.rules_cache.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return Ok((**cached).clone());
        }
        let mut st = c.prepare("SELECT universe_id, name, profile FROM game_rules")?;
        let rows: Vec<(i64, String, String)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        let map: HashMap<i64, crate::model::GameRule> = rows
            .into_iter()
            .filter_map(|(universe_id, name, j)| {
                Some((
                    universe_id,
                    crate::model::GameRule { universe_id, name, profile: serde_json::from_str(&j).ok()? },
                ))
            })
            .collect();
        *self.rules_cache.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(map.clone()));
        Ok(map)
    }

    pub fn game_rule_for(&self, i: &crate::model::Instance) -> Option<crate::performance::Profile> {
        self.game_rules().ok()?.remove(&i.universe_id?).map(|r| r.profile)
    }

    pub fn set_game_rule(&self, universe_id: i64, name: &str, profile: &crate::performance::Profile) -> Result<()> {
        let json = serde_json::to_string(profile).map_err(|e| AppError::Internal(e.to_string()))?;
        let sql = "INSERT OR REPLACE INTO game_rules (universe_id, name, profile, created_at) VALUES (?1, ?2, ?3, ?4)";
        let c = self.writer();
        c.execute(sql, params![universe_id, name, json, now_ms()])?;
        *self.rules_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }

    pub fn remove_game_rule(&self, universe_id: i64) -> Result<()> {
        let c = self.writer();
        c.execute("DELETE FROM game_rules WHERE universe_id = ?1", [universe_id])?;
        *self.rules_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }

    pub fn settings(&self) -> Result<Settings> {
        if let Some(cached) = self.settings_cache.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return Ok((**cached).clone());
        }
        let c = self.writer();
        if let Some(cached) = self.settings_cache.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return Ok((**cached).clone());
        }
        let sql = "SELECT value FROM settings WHERE key = 'settings'";
        let json: Option<String> = c.query_row(sql, [], |r| r.get(0)).optional()?;
        let parsed: Settings = json
            .and_then(|j| {
                serde_json::from_str(&j)
                    .inspect_err(|e| {
                        log::error!(
                            "stored settings are corrupt ({:?} at {}:{}); keeping what can be read",
                            e.classify(),
                            e.line(),
                            e.column()
                        )
                    })
                    .ok()
                    .or_else(|| readable_settings(&j))
            })
            .unwrap_or_default();
        *self.settings_cache.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(parsed.clone()));
        Ok(parsed)
    }

    pub fn settings_change(&self) -> MutexGuard<'_, ()> {
        self.settings_change.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let json = serde_json::to_string(s).map_err(|e| AppError::Internal(e.to_string()))?;
        let c = self.writer();
        c.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('settings', ?1)", [json])?;
        *self.settings_cache.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(s.clone()));
        Ok(())
    }

    pub fn setting_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self.reader().query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting_value(&self, key: &str, value: Option<&str>) -> Result<()> {
        let c = self.writer();
        match value {
            Some(v) => c.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", params![key, v])?,
            None => c.execute("DELETE FROM settings WHERE key = ?1", [key])?,
        };
        if key == "settings" {
            *self.settings_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
        }
        Ok(())
    }

    pub fn blob(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.reader().query_row("SELECT data FROM blobs WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_blob(&self, key: &str, data: Option<&[u8]>) -> Result<()> {
        match data {
            Some(d) => {
                self.writer().execute("INSERT OR REPLACE INTO blobs (key, data) VALUES (?1, ?2)", params![key, d])?
            }
            None => self.writer().execute("DELETE FROM blobs WHERE key = ?1", [key])?,
        };
        Ok(())
    }
}
