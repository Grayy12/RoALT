mod accounts;
mod cache;
mod cipher;
mod events;
mod favourites;
mod groups;
mod history;
mod remote;
mod settings;
mod snapshots;
mod timetable;
mod vault;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use rusqlite::{Connection, Row, params};
use rusqlite_migration::{M, Migrations};
use snapshots::snapshot;

use crate::error::{AppError, Result};
use crate::model::Settings;
use crate::remote::scope::Scope;

pub use accounts::{AccountMeta, NewAccount, check_meta};
pub use events::NewEvent;
pub use favourites::FavouriteRow;
pub use groups::{group_mute, with_group_defaults};
pub use history::NewCrash;
#[cfg(test)]
pub use remote::FirstSession;
pub use remote::{RemoteDeviceRow, ScheduleRow};
pub use snapshots::{drop_snapshots, snapshot_dir};
pub use timetable::TimetableRow;

pub struct Db {
    conn: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next_reader: AtomicUsize,
    settings_cache: RwLock<Option<Arc<Settings>>>,
    rules_cache: RwLock<Option<Arc<HashMap<i64, crate::model::GameRule>>>>,
    settings_change: Mutex<()>,
    file: Option<PathBuf>,
    found_version: i64,
}

pub fn key_path(db: &Path) -> PathBuf {
    cipher::beside(db, ".key")
}

const PUBLIC_GUARD_OFF_ONCE: &str = "public_guard_default_v2";
const BACKGROUND_COVER_ONCE: &str = "background_cover_v2";
const TUNER_FROM_MAIN_FIRST_ONCE: &str = "tuner_from_main_first";
const ADVANCED_FOR_EXISTING_ONCE: &str = "advanced_for_existing";

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        cipher::resume(path)?;
        let key = if key_path(path).exists() {
            cipher::read_key(path)?
        } else if path.exists() {
            cipher::migrate(path)?
        } else {
            cipher::new_key(&key_path(path))?
        };
        let conn = Connection::open(path)?;
        cipher::unlock(&conn, &key)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; \
             PRAGMA synchronous = NORMAL; \
             PRAGMA temp_store = MEMORY; \
             PRAGMA cache_size = -16000; \
             PRAGMA secure_delete = OFF; \
             PRAGMA mmap_size = 0;",
        )?;
        let db = Db::init_with_key(conn, Some(path.to_owned()), Some(&key));
        drop(key);
        db
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.reader().query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub fn found_version(&self) -> i64 {
        self.found_version
    }

    pub fn open_in_memory() -> Result<Db> {
        Db::init(Connection::open_in_memory()?, None)
    }

    fn init(conn: Connection, file: Option<PathBuf>) -> Result<Db> {
        Db::init_with_key(conn, file, None)
    }

    fn init_with_key(mut conn: Connection, file: Option<PathBuf>, key: Option<&[u8]>) -> Result<Db> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = OFF; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -16000; PRAGMA mmap_size = 0;")?;
        let found_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if let Some(file) = &file
            && (1..STEPS.len() as i64).contains(&found_version)
            && let Err(e) = snapshot(&conn, file, found_version)
        {
            log::error!("no snapshot before migrating the database from version {found_version}: {e}");
        }
        migrations().to_latest(&mut conn).map_err(|e| {
            log::error!("database migration failed: {e}");
            match e {
                rusqlite_migration::Error::MigrationDefinition(
                    rusqlite_migration::MigrationDefinitionError::DatabaseTooFarAhead,
                ) => AppError::Invalid(tr!(
                    "This data was saved by a newer RoALT. Install the newest RoALT to open it. Nothing was changed."
                )),
                e => AppError::Storage(e.to_string()),
            }
        })?;
        let mut readers = Vec::new();
        if let (Some(path), Some(k)) = (&file, key) {
            for _ in 0..3 {
                if let Ok(rc) = Connection::open(path)
                    && cipher::unlock(&rc, k).is_ok()
                {
                    let _ = rc.busy_timeout(Duration::from_secs(5));
                    let _ = rc.execute_batch("PRAGMA query_only = ON; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -8000; PRAGMA mmap_size = 0;");
                    readers.push(Mutex::new(rc));
                }
            }
        }
        let db = Db {
            conn: Mutex::new(conn),
            readers,
            next_reader: AtomicUsize::new(0),
            settings_cache: RwLock::new(None),
            rules_cache: RwLock::new(None),
            settings_change: Mutex::new(()),
            file,
            found_version,
        };
        db.run_startup_once_migrations()?;
        Ok(db)
    }

    fn run_startup_once_migrations(&self) -> Result<()> {
        let mut present: HashMap<String, String> = HashMap::new();
        {
            let c = self.reader();
            let mut st = c.prepare("SELECT key, value FROM settings WHERE key IN (?1, ?2, ?3, ?4, 'settings')")?;
            let rows = st.query_map(
                params![
                    PUBLIC_GUARD_OFF_ONCE,
                    BACKGROUND_COVER_ONCE,
                    TUNER_FROM_MAIN_FIRST_ONCE,
                    ADVANCED_FOR_EXISTING_ONCE
                ],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )?;
            for row in rows {
                let (k, v) = row?;
                present.insert(k, v);
            }
        }
        if present.contains_key(PUBLIC_GUARD_OFF_ONCE)
            && present.contains_key(BACKGROUND_COVER_ONCE)
            && present.contains_key(TUNER_FROM_MAIN_FIRST_ONCE)
            && present.contains_key(ADVANCED_FOR_EXISTING_ONCE)
        {
            if let Some(j) = present.get("settings") {
                let parsed =
                    serde_json::from_str::<Settings>(j).ok().or_else(|| readable_settings(j)).unwrap_or_default();
                *self.settings_cache.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(parsed));
            }
            return Ok(());
        }
        self.public_guard_off_once()?;
        self.background_cover_once()?;
        self.tuner_from_main_first_once()?;
        self.advanced_for_existing_once()?;
        Ok(())
    }

    fn public_guard_off_once(&self) -> Result<()> {
        if self.setting_value(PUBLIC_GUARD_OFF_ONCE)?.is_some() {
            return Ok(());
        }
        if let Some(mut s) = self.setting_value("settings")?.and_then(|j| serde_json::from_str::<Settings>(&j).ok())
            && !s.allow_public_networks
        {
            s.allow_public_networks = true;
            self.save_settings(&s)?;
        }
        self.set_setting_value(PUBLIC_GUARD_OFF_ONCE, Some("1"))
    }

    fn background_cover_once(&self) -> Result<()> {
        if self.setting_value(BACKGROUND_COVER_ONCE)?.is_some() {
            return Ok(());
        }
        let cover = Settings::default().background_dim;
        if let Some(mut s) = self.setting_value("settings")?.and_then(|j| serde_json::from_str::<Settings>(&j).ok())
            && s.background_dim > cover
        {
            s.background_dim = cover;
            self.save_settings(&s)?;
        }
        self.set_setting_value(BACKGROUND_COVER_ONCE, Some("1"))
    }

    fn tuner_from_main_first_once(&self) -> Result<()> {
        if self.setting_value(TUNER_FROM_MAIN_FIRST_ONCE)?.is_some() {
            return Ok(());
        }
        let raw = self.setting_value("settings")?.and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok());
        if raw.as_ref().and_then(|j| j.get("mainFirst")).and_then(serde_json::Value::as_bool) == Some(true) {
            let mut s = self.settings()?;
            s.tuner.mode = crate::model::TunerMode::Auto;
            self.save_settings(&s)?;
        }
        self.set_setting_value(TUNER_FROM_MAIN_FIRST_ONCE, Some("1"))
    }

    fn advanced_for_existing_once(&self) -> Result<()> {
        if self.setting_value(ADVANCED_FOR_EXISTING_ONCE)?.is_some() {
            return Ok(());
        }
        if !self.accounts()?.is_empty() {
            self.save_settings(&Settings { advanced_mode: true, ..self.settings()? })?;
        }
        self.set_setting_value(ADVANCED_FOR_EXISTING_ONCE, Some("1"))
    }

    fn writer(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| {
            log::warn!("database lock was poisoned by an earlier panic; recovering");
            self.conn.clear_poison();
            e.into_inner()
        })
    }

    fn reader(&self) -> MutexGuard<'_, Connection> {
        if self.readers.is_empty() {
            return self.writer();
        }
        let i = self.next_reader.fetch_add(1, Ordering::Relaxed) % self.readers.len();
        self.readers[i].lock().unwrap_or_else(|e| {
            self.readers[i].clear_poison();
            e.into_inner()
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        #[cfg(test)]
        {
            *self.settings_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
            *self.rules_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
        }
        self.writer()
    }
}

fn scope_column(r: &Row, at: usize) -> rusqlite::Result<Scope> {
    Ok(Scope::from_column(r.get::<_, Option<String>>(at)?.as_deref()))
}

const STEPS: [&str; 28] = [
    include_str!("migrations/001_init.sql"),
    include_str!("migrations/002_account_options.sql"),
    include_str!("migrations/003_crashes.sql"),
    include_str!("migrations/004_discord_mute.sql"),
    include_str!("migrations/005_fps_cap.sql"),
    include_str!("migrations/006_tracked.sql"),
    include_str!("migrations/007_full_quality.sql"),
    include_str!("migrations/008_server_history.sql"),
    include_str!("migrations/009_vault_recovery.sql"),
    include_str!("migrations/010_main_account.sql"),
    include_str!("migrations/011_macros.sql"),
    include_str!("migrations/012_drop_macros.sql"),
    include_str!("migrations/013_custom_flags.sql"),
    include_str!("migrations/014_playtime.sql"),
    include_str!("migrations/015_client_limits.sql"),
    include_str!("migrations/016_favourite_options.sql"),
    include_str!("migrations/017_history.sql"),
    include_str!("migrations/018_group_defaults.sql"),
    include_str!("migrations/019_account_profile.sql"),
    include_str!("migrations/020_remote.sql"),
    include_str!("migrations/021_remote_role_default.sql"),
    include_str!("migrations/022_remote_pending.sql"),
    include_str!("migrations/023_remote_pending_time.sql"),
    include_str!("migrations/024_foundation.sql"),
    include_str!("migrations/025_remote_push.sql"),
    include_str!("migrations/026_blobs.sql"),
    include_str!("migrations/027_remote_features.sql"),
    include_str!("migrations/028_timetable.sql"),
];

fn migrations() -> Migrations<'static> {
    Migrations::new(STEPS.iter().map(|s| M::up(s)).collect())
}

fn found(changed: usize) -> Result<()> {
    if changed == 0 { Err(AppError::NotFound) } else { Ok(()) }
}

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::Invalid(msg.into())
}

fn readable_settings(json: &str) -> Option<Settings> {
    let stored: serde_json::Map<String, serde_json::Value> = serde_json::from_str(json).ok()?;
    let mut good = serde_json::to_value(Settings::default()).ok()?;
    for (k, v) in stored {
        let mut next = good.clone();
        next[&k] = v;
        if serde_json::from_value::<Settings>(next.clone()).is_ok() {
            good = next;
        } else {
            log::warn!("setting {k} unreadable: using its default");
        }
    }
    serde_json::from_value(good).ok()
}

fn id_list(ids: &[i64]) -> String {
    serde_json::json!(ids).to_string()
}
