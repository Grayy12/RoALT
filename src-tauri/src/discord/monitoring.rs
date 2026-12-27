use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::events::{Choppy, Event};
use super::notify;
use super::webhook_config::configured;
use crate::App;
use crate::instances::StatusCounts;

const PC_MEM_PCT: f64 = 90.0;
const PC_MEM_FOR: Duration = Duration::from_secs(60);
const PC_GPU_PCT: f64 = 95.0;
const PC_GPU_FOR: Duration = Duration::from_secs(5 * 60);

const CHOPPY_FOR: Duration = Duration::from_secs(60);
const CHOPPY_EVERY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub struct Sustained {
    since: Option<Instant>,
    told: bool,
}

impl Sustained {
    pub fn step(&mut self, over: bool, now: Instant, hold: Duration) -> bool {
        if !over {
            *self = Self::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let tell = !self.told && now.duration_since(since) >= hold;
        self.told |= tell;
        tell
    }
}

#[derive(Default)]
pub struct ChoppyGate {
    lasting: Sustained,
    told: Option<Instant>,
}

impl ChoppyGate {
    pub fn step(&mut self, held_all: bool, not_alts: bool, now: Instant) -> Option<Choppy> {
        let cause = match (self.lasting.step(held_all, now, CHOPPY_FOR), not_alts) {
            (_, true) => Choppy::NotAlts,
            (true, false) => Choppy::Alts,
            (false, false) => return None,
        };
        let due = self.told.is_none_or(|t| now.saturating_duration_since(t) >= CHOPPY_EVERY);
        due.then(|| {
            self.told = Some(now);
            cause
        })
    }
}

pub(super) async fn queue_pc(app: &AppHandle, memory: &mut Sustained, gpu: &mut Sustained) {
    let s = app.state::<App>();
    let clients = s.tracker.clients();
    if clients.is_empty() || !s.db.settings().is_ok_and(|v| v.discord.pc && (v.remote.alerts || configured(&s))) {
        (*memory, *gpu) = Default::default();
        return;
    }
    let (n, handle) = (clients.len(), app.clone());
    let read = tauri::async_runtime::spawn_blocking(move || {
        let s = handle.state::<App>();
        (s.metrics.system(), s.metrics.sample(&clients))
    })
    .await;
    let Ok((system, sampled)) = read.inspect_err(|e| log::warn!("discord: PC not measured: {e}")) else { return };
    let now = Instant::now();
    if let Some(u) = system.filter(|u| u.mem_total_mb > 0.0) {
        let pct = u.mem_used_mb / u.mem_total_mb * 100.0;
        if memory.step(pct >= PC_MEM_PCT, now, PC_MEM_FOR) {
            notify(app, &[], Event::PcMemory { pct: pct.round() as u32, clients: n });
        }
    }
    if let Some(pct) = sampled.iter().filter_map(|c| c.gpu_pct).reduce(|a, b| a + b).map(|p| p.min(100.0))
        && gpu.step(pct >= PC_GPU_PCT, now, PC_GPU_FOR)
    {
        notify(app, &[], Event::PcGpu { pct: pct.round() as u32, clients: n });
    }
}

pub(super) async fn queue_status(app: &AppHandle) {
    let s = app.state::<App>();
    let every = s.db.settings().map_or(0, |v| v.discord.status_every_min);
    let due = {
        let mut last = s.discord.last_status.lock().unwrap_or_else(|e| e.into_inner());
        let start = *last.get_or_insert_with(Instant::now);
        let due = every > 0 && start.elapsed() >= Duration::from_secs(u64::from(every) * 60);
        if due || every == 0 {
            *last = Some(Instant::now());
        }
        due
    };
    if !due {
        return;
    }
    let StatusCounts { in_game_or_joining: in_game, disconnected, given_up } = s.tracker.status_counts();
    let total = in_game + disconnected + given_up;
    if total == 0 {
        if s.discord.had_clients.swap(false, Ordering::Relaxed) {
            notify(app, &[], Event::Status { in_game: 0, disconnected: 0, given_up: 0, ram_mb: 0.0, cpu_pct: None });
        }
        return;
    }
    s.discord.had_clients.store(true, Ordering::Relaxed);
    let handle = app.clone();
    let m = tauri::async_runtime::spawn_blocking(move || {
        let s = handle.state::<App>();
        s.metrics.sample(&s.tracker.clients())
    })
    .await
    .unwrap_or_else(|e| {
        log::warn!("discord: status metrics failed: {e}");
        Vec::new()
    });
    let ram_mb = m.iter().map(|c| c.memory_mb).sum();
    let cpu: Vec<f64> = m.iter().filter_map(|c| c.cpu_pct).collect();
    let cpu_pct = (!cpu.is_empty()).then(|| cpu.iter().sum());
    notify(app, &[], Event::Status { in_game, disconnected, given_up, ram_mb, cpu_pct });
}
