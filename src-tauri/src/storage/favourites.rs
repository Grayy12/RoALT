use rusqlite::params;

use super::timetable::leave_out_favourite;
use super::{Db, found};
use crate::error::{AppError, Result};

pub struct FavouriteRow {
    pub id: i64,
    pub name: String,
    pub target: Vec<u8>,
    pub account_ids: Vec<i64>,
    pub in_tray: bool,
    pub sort_order: i64,
    pub options: crate::model::FavouriteOptions,
}

impl Db {
    pub fn favourites(&self) -> Result<Vec<FavouriteRow>> {
        let c = self.reader();
        let mut st = c.prepare("SELECT id, name, target, account_ids, in_tray, sort_order, options FROM favourites ORDER BY sort_order, id")?;
        let rows = st.query_map([], |r| {
            let (id, ids): (i64, String) = (r.get(0)?, r.get(3)?);
            Ok(FavouriteRow {
                id,
                name: r.get(1)?,
                target: r.get(2)?,
                account_ids: serde_json::from_str(&ids)
                    .inspect_err(|e| log::warn!("favourite {id}: corrupt account ids ({e}); using none"))
                    .unwrap_or_default(),
                in_tray: r.get(4)?,
                sort_order: r.get(5)?,
                options: r
                    .get::<_, Option<String>>(6)?
                    .and_then(|j| {
                        serde_json::from_str(&j)
                            .inspect_err(|e| log::warn!("favourite {id}: options unreadable ({e}); using the defaults"))
                            .ok()
                    })
                    .unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_favourite_options(&self, id: i64, options: &crate::model::FavouriteOptions) -> Result<()> {
        let json = if *options == Default::default() {
            None
        } else {
            Some(serde_json::to_string(options).map_err(|e| AppError::Internal(e.to_string()))?)
        };
        found(self.conn().execute("UPDATE favourites SET options = ?2 WHERE id = ?1", params![id, json])?)
    }

    pub fn save_favourite(
        &self,
        id: Option<i64>,
        name: &str,
        target: &[u8],
        account_ids: &[i64],
        in_tray: bool,
    ) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(AppError::Invalid(tr!("Favourite names need 1 to 60 characters.")));
        }
        let ids = serde_json::to_string(account_ids).map_err(|e| AppError::Internal(e.to_string()))?;
        let c = self.conn();
        match id {
            Some(id) => {
                let n = c.execute(
                    "UPDATE favourites SET name = ?2, target = ?3, account_ids = ?4, in_tray = ?5 WHERE id = ?1",
                    params![id, name, target, ids, in_tray],
                )?;
                if n == 0 {
                    return Err(AppError::NotFound);
                }
                Ok(id)
            }
            None => Ok(c.query_row(
                "INSERT INTO favourites (name, target, account_ids, in_tray, sort_order) \
                 VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(sort_order) + 1, 0) FROM favourites)) RETURNING id",
                params![name, target, ids, in_tray],
                |r| r.get(0),
            )?),
        }
    }

    pub fn remove_favourite(&self, id: i64) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM favourites WHERE id = ?1", [id])?;
        leave_out_favourite(&tx, id, crate::timetable::LocalTime::now())?;
        tx.commit()?;
        Ok(())
    }

    pub fn reorder_favourites(&self, ids: &[i64]) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let rest: Vec<i64> = {
            let mut st = tx.prepare("SELECT id FROM favourites ORDER BY sort_order, id")?;
            let all = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
            all.into_iter().filter(|id| !ids.contains(id)).collect()
        };
        for (i, id) in ids.iter().chain(rest.iter()).enumerate() {
            tx.execute("UPDATE favourites SET sort_order = ?2 WHERE id = ?1", params![id, i as i64])?;
        }
        tx.commit()?;
        Ok(())
    }
}
