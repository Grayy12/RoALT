use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{Db, cipher, key_path};
use crate::error::{AppError, Result};

impl Db {
    pub fn snapshot_as(&self, name: &str) -> Result<PathBuf> {
        let file =
            self.file.as_ref().ok_or_else(|| AppError::Internal("an in-memory database has no snapshots".into()))?;
        let dir = snapshot_dir(file);
        std::fs::create_dir_all(&dir)?;
        let to = dir.join(name);
        export_to(&self.writer(), file, &to)?;
        Ok(to)
    }

    pub fn copy_to<T>(&self, path: &Path, then: impl FnOnce() -> Result<T>) -> Result<T> {
        if path.exists() {
            return Err(AppError::Invalid(tr!("That folder already has a RoALT database.")));
        }
        let conn = self.conn();
        match &self.file {
            Some(file) => export_to(&conn, file, path)?,
            None => {
                let path = path.to_str().ok_or_else(|| AppError::Invalid(tr!("That folder's name can't be used.")))?;
                conn.execute("VACUUM INTO ?1", [path])?;
            }
        }
        let out = then();
        drop(conn);
        out
    }
}

const KEEP_SNAPSHOTS: usize = 3;

pub fn snapshot_dir(db: &Path) -> PathBuf {
    db.with_file_name("snapshots")
}

pub fn drop_snapshots(db: &Path) {
    match std::fs::remove_dir_all(snapshot_dir(db)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => log::warn!("database snapshots not deleted: {e}"),
        _ => {}
    }
}

fn export_to(conn: &Connection, file: &Path, to: &Path) -> Result<()> {
    let key = cipher::read_key(file)?;
    let partial = to.with_extension("db.partial");
    let _ = std::fs::remove_file(&partial);
    cipher::export(conn, &partial, &key)?;
    cipher::write_key(&key_path(to), &key)?;
    std::fs::rename(&partial, to)?;
    Ok(())
}

pub(super) fn snapshot(conn: &Connection, file: &Path, version: i64) -> Result<()> {
    let dir = snapshot_dir(file);
    std::fs::create_dir_all(&dir)?;
    let to =
        dir.join(format!("roalt-v{version}-{}.db", crate::cookie_export::stamp(crate::cookie_export::local_now())));
    export_to(conn, file, &to)?;
    log::info!("database snapshot before migrating: {}", to.display());
    let names: Vec<String> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    for name in stale_snapshots(&names, KEEP_SNAPSHOTS) {
        let old = dir.join(&name);
        if let Err(e) = std::fs::remove_file(&old).and_then(|()| std::fs::remove_file(key_path(&old))) {
            log::warn!("old database snapshot {name} not deleted: {e}");
        }
    }
    Ok(())
}

pub(super) fn stale_snapshots(names: &[String], keep: usize) -> Vec<String> {
    let mut snaps: Vec<&String> = names.iter().filter(|n| n.starts_with("roalt-v") && n.ends_with(".db")).collect();
    snaps.sort_by_key(|n| n.splitn(3, '-').nth(2).unwrap_or_default().to_owned());
    let stale = snaps.len().saturating_sub(keep);
    snaps.into_iter().take(stale).cloned().collect()
}
