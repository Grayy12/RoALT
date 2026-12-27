use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex, MutexGuard};

use tauri::{AppHandle, Manager};

use super::process;
use crate::model::Settings;
use crate::one_at_a_time::OneAtATime;
use crate::storage::Db;

const MUTED_KEY: &str = "mute_left_behind";
const WATCH_MS: i64 = 10 * 60_000;

type Client = (u32, u64);

enum Watch {
    WindowSince(i64),
    Unmuted,
}

#[derive(Default)]
struct Strays(HashMap<Client, Watch>);

impl Strays {
    fn due(&mut self, running: &[Client], has_window: &dyn Fn(u32) -> bool, now: i64) -> Vec<Client> {
        self.0.retain(|client, _| running.contains(client));
        for client in running {
            if !self.0.contains_key(client) && has_window(client.0) {
                self.0.insert(*client, Watch::WindowSince(now));
            }
        }
        let waiting = |watch: &Watch| matches!(watch, Watch::WindowSince(at) if now - at < WATCH_MS);
        self.0.iter().filter(|(_, watch)| waiting(watch)).map(|(client, _)| *client).collect()
    }

    fn unmuted(&mut self, client: Client) {
        self.0.insert(client, Watch::Unmuted);
    }
}

fn strays() -> MutexGuard<'static, Strays> {
    static STRAYS: LazyLock<Mutex<Strays>> = LazyLock::new(Mutex::default);
    STRAYS.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_to_mute(db: &Db, v: &Settings) -> bool {
    v.mute_on_launch
        || db.game_rules().is_ok_and(|rules| rules.values().any(|r| r.profile.mute_on_launch == Some(true)))
        || db.groups().is_ok_and(|groups| groups.iter().any(|g| g.defaults.mute_on_launch == Some(true)))
        || db.account_profiles().is_ok_and(|own| own.values().any(|p| p.mute_on_launch == Some(true)))
}

fn mute_remembered(db: &Db) -> bool {
    db.setting_value(MUTED_KEY).is_ok_and(|muted| muted.is_some())
}

fn still_muted(db: &Db, start_time: &dyn Fn(u32) -> Option<u64>) -> Vec<Client> {
    let saved: Vec<Client> = db
        .setting_value(MUTED_KEY)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    saved.into_iter().filter(|&(pid, started)| start_time(pid) == Some(started)).collect()
}

fn save_muted(db: &Db, muted: Option<&[Client]>) {
    let json = muted.and_then(|clients| serde_json::to_string(clients).ok());
    if let Err(e) = db.set_setting_value(MUTED_KEY, json.as_deref()) {
        log::debug!("could not save that Windows may remember a mute: {e}");
    }
}

fn note(db: &Db, v: &Settings, pid: u32, muted: bool, start_time: &dyn Fn(u32) -> Option<u64>) {
    let mut clients = still_muted(db, start_time);
    clients.retain(|client| client.0 != pid);
    if muted {
        clients.extend(start_time(pid).map(|started| (pid, started)));
        save_muted(db, Some(&clients));
    } else if clients.is_empty() && mute_remembered(db) && !set_to_mute(db, v) {
        save_muted(db, None);
    }
}

pub fn set(db: &Db, pid: u32, muted: bool) {
    if let Ok(v) = db.settings() {
        note(db, &v, pid, muted, &process::start_time);
    }
}

pub fn tick(app: &AppHandle, s: &crate::App, v: &Settings) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if s.tracker.awaiting_client() || !(set_to_mute(&s.db, v) || mute_remembered(&s.db)) {
        return;
    }
    let running: Vec<Client> = process::roblox_processes()
        .iter()
        .filter(|p| !s.tracker.follows(p.pid))
        .map(|p| (p.pid, p.start_time))
        .collect();
    let due = strays().due(&running, &|pid| process::main_window(pid).is_some(), crate::commands::now_ms());
    if due.is_empty() {
        return;
    }
    let Some(busy) = OneAtATime::start(&BUSY) else { return };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        let s = app.state::<crate::App>();
        for client in due {
            if !s.tracker.follows(client.0) && super::audio::unmute_now(client.0) {
                log::info!("client {}: opened outside RoALT, so its sound is on", client.0);
                strays().unmuted(client);
                set(&s.db, client.0, false);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::Profile;

    const GAME: Client = (10, 1);

    #[test]
    fn a_client_is_unmuted_once_and_a_mute_set_by_hand_later_stays() {
        let mut s = Strays::default();
        assert_eq!(s.due(&[GAME], &|_| true, 0), [GAME]);
        assert_eq!(s.due(&[GAME], &|_| true, 2_000), [GAME], "no sound session yet: asked again");
        s.unmuted(GAME);
        assert!(s.due(&[GAME], &|_| true, 4_000).is_empty());
        assert!(
            s.due(&[GAME], &|_| false, 6_000).is_empty() && s.due(&[GAME], &|_| true, 8_000).is_empty(),
            "hidden and shown again"
        );
        let reused_pid = (GAME.0, 2);
        assert_eq!(s.due(&[reused_pid], &|_| true, 10_000), [reused_pid]);
    }

    #[test]
    fn the_wait_starts_with_the_window_not_the_process() {
        let mut s = Strays::default();
        assert!(s.due(&[GAME], &|_| false, 0).is_empty(), "Roblox's idle tray copy");
        let opened = 60 * 60_000;
        assert_eq!(s.due(&[GAME], &|_| true, opened), [GAME]);
        assert_eq!(s.due(&[GAME], &|_| true, opened + WATCH_MS - 1), [GAME]);
        assert!(s.due(&[GAME], &|_| true, opened + WATCH_MS).is_empty(), "given up on");
    }

    #[test]
    fn sound_is_left_alone_unless_roalt_may_have_muted_it() {
        let db = Db::open_in_memory().unwrap();
        let v = Settings::default();
        assert!(!set_to_mute(&db, &v) && !mute_remembered(&db));
        assert!(set_to_mute(&db, &Settings { mute_on_launch: true, ..v.clone() }));
        db.set_game_rule(1, "g", &Profile { mute_on_launch: Some(false), ..Default::default() }).unwrap();
        assert!(!set_to_mute(&db, &v));
        db.set_game_rule(1, "g", &Profile { mute_on_launch: Some(true), ..Default::default() }).unwrap();
        assert!(set_to_mute(&db, &v));
    }

    #[test]
    fn a_mute_is_remembered_until_its_client_is_gone_and_another_got_its_sound_back() {
        let db = Db::open_in_memory().unwrap();
        let (off, on) = (Settings::default(), Settings { mute_on_launch: true, ..Settings::default() });
        let both = |pid| [(1, 11), (2, 22)].into_iter().find(|c| c.0 == pid).map(|c| c.1);
        let second_only = |pid| both(pid).filter(|_| pid == 2);
        note(&db, &on, 1, true, &both);
        note(&db, &off, 2, false, &both);
        assert!(mute_remembered(&db), "client 1 still runs muted");
        note(&db, &on, 2, false, &second_only);
        assert!(mute_remembered(&db), "the next client is muted again");
        note(&db, &off, 2, false, &second_only);
        assert!(!mute_remembered(&db));
        note(&db, &on, 1, true, &both);
        note(&db, &off, 1, false, &both);
        assert!(!mute_remembered(&db), "the same client got its sound back");
    }
}
