mod alerts;
mod delivery;
mod events;
mod monitoring;
mod webhook_config;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use delivery::deliver;
use monitoring::{queue_pc, queue_status};
use tauri::{AppHandle, Manager};

use crate::App;

pub use alerts::{
    afk_blocked, batch_done, change_of, launched, name_of, reason_words, sign_in, standing, throttled, transitions,
};
pub(crate) use alerts::{named, named_in};
pub use delivery::test;
pub use events::Event;
pub(crate) use events::vault_failures;
pub use monitoring::{ChoppyGate, Sustained};
pub(crate) use webhook_config::KEY;
pub use webhook_config::{configured, parse_ping, reencrypt_webhook, set, status, stored_url};

#[derive(Default)]
pub struct Outbox {
    queue: VecDeque<Event>,
    not_before: Option<Instant>,
    retries: u32,
}

pub struct Discord {
    queued: tokio::sync::Notify,
    outbox: Mutex<Outbox>,
    http: std::result::Result<reqwest::Client, String>,
    last_status: Mutex<Option<Instant>>,
    configured_cache: Mutex<Option<bool>>,
    had_clients: AtomicBool,
    locked_warned: AtomicBool,
}

impl Discord {
    pub fn new() -> Discord {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.without_url().to_string())
            .inspect_err(|e| log::error!("discord: http client unavailable: {e}"));
        Discord {
            queued: tokio::sync::Notify::new(),
            outbox: Mutex::default(),
            http,
            last_status: Mutex::new(None),
            configured_cache: Mutex::new(None),
            had_clients: AtomicBool::new(false),
            locked_warned: AtomicBool::new(false),
        }
    }

    fn outbox(&self) -> MutexGuard<'_, Outbox> {
        self.outbox.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Default for Discord {
    fn default() -> Self {
        Self::new()
    }
}

pub fn notify(app: &AppHandle, about: &[i64], event: Event) -> bool {
    crate::remote::webpush::notify(app, about, &event);
    let s = app.state::<App>();
    if !configured(&s) {
        return false;
    }
    let wanted =
        s.db.settings()
            .inspect_err(|e| log::warn!("discord: event dropped, settings unreadable: {e}"))
            .is_ok_and(|v| event.wanted(&v.discord));
    if !wanted {
        return false;
    }
    if s.vault.is_locked() {
        if !s.discord.locked_warned.swap(true, Ordering::Relaxed) {
            log::warn!("discord: alerts paused while the vault is locked");
        }
        return false;
    }
    s.discord.locked_warned.store(false, Ordering::Relaxed);
    s.discord.outbox().push(event);
    s.discord.queued.notify_one();
    true
}
const PC_EVERY: Duration = Duration::from_secs(10);
const TOGETHER: Duration = Duration::from_millis(500);

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let (mut memory, mut gpu, mut looked) = (Sustained::default(), Sustained::default(), Instant::now());
        loop {
            let s = app.state::<App>();
            let until_pc = PC_EVERY.saturating_sub(looked.elapsed());
            let wait = s.discord.outbox().due_in(Instant::now()).map_or(until_pc, |due| due.min(until_pc));
            if tokio::time::timeout(wait, s.discord.queued.notified()).await.is_ok() {
                tokio::time::sleep(TOGETHER).await;
            }
            if looked.elapsed() >= PC_EVERY {
                looked = Instant::now();
                let hooked = configured(&s);
                if hooked {
                    crate::activity::queue_report(&app);
                }
                if hooked || s.db.settings().is_ok_and(|v| v.remote.alerts) {
                    queue_status(&app).await;
                    queue_pc(&app, &mut memory, &mut gpu).await;
                } else {
                    (memory, gpu) = Default::default();
                }
            }
            let events = s.discord.outbox().take(Instant::now());
            if !events.is_empty() {
                deliver(&s, events).await;
            }
        }
    });
}
