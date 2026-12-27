use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::process;
use super::window::{self, ROBLOX_MIN, Rect, Small, Stand};
use crate::model::{Settings, WindowLayout};
use crate::storage::Db;

const PLACES_KEY: &str = "window_places";
const GRIP: (i64, i64) = (120, 40);
const HUNG_TRIES: u32 = 10;
const HUNG_WAIT: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedPlace {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pub small: Small,
    maximized: bool,
}

impl SavedPlace {
    fn rect(&self) -> Rect {
        (self.x, self.y, self.w, self.h)
    }

    fn centre_is_in(&self, (x, y, w, h): Rect) -> bool {
        let inside = |at: i32, size: i32, from: i32, len: i32| {
            let centre = i64::from(at) + i64::from(size) / 2;
            (i64::from(from)..i64::from(from) + i64::from(len)).contains(&centre)
        };
        inside(self.x, self.w, x, w) && inside(self.y, self.h, y, h)
    }

    fn usable(&self, screens: &[Rect]) -> bool {
        let overlap = |a: i32, a_len: i64, b: i32, b_len: i32| {
            (i64::from(a) + a_len).min(i64::from(b) + i64::from(b_len)) - i64::from(a.max(b))
        };
        self.w > 0
            && self.h > 0
            && screens.iter().any(|s| {
                overlap(self.x, self.w.into(), s.0, s.2) >= GRIP.0.min(self.w.into())
                    && overlap(self.y, GRIP.1, s.1, s.3) >= GRIP.1
            })
    }

    pub fn before_tiny(self) -> Self {
        Self { maximized: false, ..self }
    }
}

fn next_place(stand: Stand, saved: Option<&SavedPlace>) -> SavedPlace {
    match stand {
        Stand::Normal((x, y, w, h), small) => SavedPlace { x, y, w, h, small, maximized: false },
        Stand::Maximized(area) => match saved.filter(|p| p.centre_is_in(area)) {
            Some(place) => SavedPlace { maximized: true, ..*place },
            None => {
                let (w, h) = (ROBLOX_MIN.0 as i32, ROBLOX_MIN.1 as i32);
                SavedPlace {
                    x: area.0 + (area.2 - w) / 2,
                    y: area.1 + ((area.3 - h) / 2).max(0),
                    w,
                    h,
                    small: None,
                    maximized: true,
                }
            }
        },
    }
}

#[derive(Default)]
struct Places {
    saved: Option<HashMap<i64, SavedPlace>>,
    last_seen: HashMap<i64, Stand>,
    displaced: HashMap<i64, Option<Stand>>,
}

impl Places {
    fn saved(&mut self, db: &Db) -> &mut HashMap<i64, SavedPlace> {
        self.saved.get_or_insert_with(|| {
            let mut saved: HashMap<i64, SavedPlace> = db
                .setting_value(PLACES_KEY)
                .ok()
                .flatten()
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default();
            if let Ok(accounts) = db.accounts() {
                saved.retain(|id, _| accounts.iter().any(|a| a.id == *id));
            }
            saved
        })
    }

    fn left_where_it_was_put(&mut self, account: i64, stand: Stand) -> bool {
        let Some(put) = self.displaced.get_mut(&account) else { return false };
        if *put.get_or_insert(stand) == stand {
            return true;
        }
        self.displaced.remove(&account);
        false
    }

    fn see(&mut self, db: &Db, seen: &[(i64, Stand)], screens: &[Rect]) -> bool {
        let mut changed = false;
        for &(account, stand) in seen {
            if self.last_seen.insert(account, stand) != Some(stand) {
                continue;
            }
            let before = self.saved(db).get(&account).copied();
            if before.is_some_and(|place| !place.usable(screens)) {
                self.displaced.entry(account).or_default();
            }
            if self.left_where_it_was_put(account, stand) {
                continue;
            }
            let place = next_place(stand, before.as_ref());
            self.saved(db).insert(account, place);
            changed |= before != Some(place);
        }
        self.last_seen.retain(|account, _| seen.iter().any(|s| s.0 == *account));
        changed
    }
}

fn places() -> MutexGuard<'static, Places> {
    static PLACES: LazyLock<Mutex<Places>> = LazyLock::new(Mutex::default);
    PLACES.lock().unwrap_or_else(|e| e.into_inner())
}

fn laid_out(layout: WindowLayout, full_quality: &[i64], account: i64) -> bool {
    layout != WindowLayout::Off && !full_quality.contains(&account)
}

pub fn tick(s: &crate::App, v: &Settings) {
    if !v.remember_places {
        return;
    }
    let full_quality = super::limits::played(s);
    let seen: Vec<(i64, Stand)> = s
        .tracker
        .arrived_windows()
        .into_iter()
        .filter(|&(account, pid)| !laid_out(v.window_layout, &full_quality, account) && !process::hung(pid))
        .filter_map(|(account, pid)| Some((account, window::stand_of(pid)?)))
        .collect();
    let mut places = places();
    if places.see(&s.db, &seen, &window::screens()) {
        let json = serde_json::to_string(places.saved(&s.db)).unwrap_or_default();
        if let Err(e) = s.db.set_setting_value(PLACES_KEY, Some(&json)) {
            log::warn!("could not save where the client windows are: {e}");
        }
    }
}

pub fn place_for(s: &crate::App, v: &Settings, account: i64) -> Option<SavedPlace> {
    if !v.remember_places || laid_out(v.window_layout, &super::limits::played(s), account) {
        return None;
    }
    let place = places().saved(&s.db).get(&account).copied()?;
    place.usable(&window::screens()).then_some(place)
}

pub fn put_back(id: &str, account: i64, pid: u32, place: SavedPlace) -> bool {
    places().displaced.insert(account, None);
    let done = move_back(id, pid, place);
    if done {
        places().displaced.remove(&account);
    }
    done
}

fn move_back(id: &str, pid: u32, place: SavedPlace) -> bool {
    for _ in 0..HUNG_TRIES {
        if process::hung(pid) {
            std::thread::sleep(HUNG_WAIT);
            continue;
        }
        let Some(stand) = window::stand_of(pid) else { return false };
        if next_place(stand, Some(&place)) == place {
            return true;
        }
        if let Err(e) = window::place(id, pid, place.rect(), place.small) {
            log::debug!("instance {id}: not put back where it was: {e}");
            return false;
        }
        if place.maximized {
            window::maximize(pid);
        }
        return true;
    }
    false
}

pub fn forget(db: &Db) {
    *places() = Places::default();
    if let Err(e) = db.set_setting_value(PLACES_KEY, None) {
        log::warn!("could not forget where the client windows were: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AccountStatus;
    use crate::storage::NewAccount;

    const LEFT: Rect = (0, 0, 1920, 1080);
    const RIGHT: Rect = (1920, 0, 2560, 1440);

    fn at(x: i32, y: i32, w: i32, h: i32) -> SavedPlace {
        SavedPlace { x, y, w, h, small: None, maximized: false }
    }

    #[test]
    fn a_place_needs_a_title_bar_to_grab_on_a_screen() {
        let screens = [LEFT, RIGHT];
        assert!(at(100, 100, 900, 700).usable(&screens));
        assert!(at(-7, 0, 900, 700).usable(&screens), "snapped to the left edge, with its invisible border outside");
        assert!(at(-780, 300, 900, 700).usable(&screens) && !at(-781, 300, 900, 700).usable(&screens));
        assert!(at(300, 1040, 900, 700).usable(&screens) && !at(300, 1041, 900, 700).usable(&screens));
        assert!(!at(100, -41, 900, 700).usable(&screens), "its title bar is above the screen");
        assert!(at(4380, 0, 100, 90).usable(&screens) && !at(4380, 0, 100, 90).usable(&[LEFT]), "that monitor is gone");
        assert!(
            !at(i32::MAX, i32::MAX, i32::MAX, i32::MAX).usable(&screens)
                && !at(0, 0, 0, 0).usable(&screens)
                && !at(0, 0, 900, 700).usable(&[])
        );
    }

    #[test]
    fn a_maximized_window_keeps_its_last_normal_place_on_the_same_screen() {
        let before = SavedPlace { small: Some((300, 200)), ..at(100, 100, 316, 239) };
        let maximized = next_place(Stand::Maximized((-8, -8, 1936, 1056)), Some(&before));
        assert_eq!(maximized, SavedPlace { maximized: true, ..before });
        assert_eq!(next_place(Stand::Normal((5, 6, 900, 700), None), Some(&maximized)), at(5, 6, 900, 700));

        let moved = next_place(Stand::Maximized((1912, -8, 2576, 1416)), Some(&before));
        assert!(moved.maximized && moved.centre_is_in(RIGHT) && moved.usable(&[RIGHT]));
        assert_eq!(moved, next_place(Stand::Maximized((1912, -8, 2576, 1416)), None));
    }

    #[test]
    fn a_place_is_kept_once_it_was_seen_twice_and_survives_a_restart() {
        let db = Db::open_in_memory().unwrap();
        let someone = NewAccount {
            user_id: 7,
            username: "u",
            display_name: "U",
            cookie: b"c",
            status: AccountStatus::Valid,
            checked_at: None,
        };
        let account = db.upsert_account(&someone).unwrap();
        let (first, second) = (Stand::Normal((1, 2, 900, 700), None), Stand::Normal((50, 60, 900, 700), None));
        let mut places = Places::default();
        let mut see = |stand: Option<Stand>| places.see(&db, stand.map(|s| (account, s)).as_slice(), &[LEFT]);
        assert!(!see(Some(first)), "still being dragged, perhaps");
        assert!(see(Some(first)) && !see(Some(first)), "written once");
        assert!(!see(Some(second)) && !see(None) && !see(Some(second)), "minimized in between");
        assert_eq!(places.saved(&db).get(&account), Some(&at(1, 2, 900, 700)));

        let json =
            serde_json::to_string(&HashMap::from([(account, at(1, 2, 900, 700)), (account + 1, at(3, 4, 900, 700))]))
                .unwrap();
        db.set_setting_value(PLACES_KEY, Some(&json)).unwrap();
        assert_eq!(
            *Places::default().saved(&db),
            HashMap::from([(account, at(1, 2, 900, 700))]),
            "the other account was removed"
        );
        db.set_setting_value(PLACES_KEY, Some("{ damaged")).unwrap();
        assert!(Places::default().saved(&db).is_empty());
    }

    #[test]
    fn a_window_that_could_not_go_back_keeps_its_place_until_it_is_moved() {
        let db = Db::open_in_memory().unwrap();
        let (home, stuck, moved) = (
            Stand::Normal((2000, 60, 900, 700), None),
            Stand::Normal((0, 0, 900, 700), None),
            Stand::Normal((300, 60, 900, 700), None),
        );
        let twice = |places: &mut Places, stand, screens: &[Rect]| {
            places.see(&db, &[(1, stand)], screens);
            places.see(&db, &[(1, stand)], screens);
            places.saved(&db)[&1]
        };
        let mut places = Places::default();
        assert_eq!(twice(&mut places, home, &[LEFT, RIGHT]), at(2000, 60, 900, 700));

        places.displaced.insert(1, None);
        assert_eq!(twice(&mut places, stuck, &[LEFT, RIGHT]), at(2000, 60, 900, 700), "hung while it was put back");
        assert_eq!(twice(&mut places, moved, &[LEFT, RIGHT]), at(300, 60, 900, 700));

        twice(&mut places, home, &[LEFT, RIGHT]);
        assert_eq!(
            twice(&mut places, stuck, &[LEFT]),
            at(2000, 60, 900, 700),
            "Windows moved it when its monitor went away"
        );
        assert_eq!(twice(&mut places, stuck, &[LEFT, RIGHT]), at(2000, 60, 900, 700), "the monitor is back");
        assert_eq!(twice(&mut places, moved, &[LEFT]), at(300, 60, 900, 700));
    }

    #[test]
    fn a_layout_places_every_client_but_the_full_quality_ones() {
        assert!(
            laid_out(WindowLayout::Fit, &[2], 1)
                && !laid_out(WindowLayout::Fit, &[2], 2)
                && !laid_out(WindowLayout::Off, &[], 1)
        );
    }
}
