mod accounts;
mod batch_run;
mod progress;
mod servers;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use progress::new_progress;
use servers::server_choice;
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

use crate::App;
use crate::error::{AppError, Result};
use crate::instances::rejoin::backoff;
use crate::model::{BulkProgress, BulkRequest};

pub(crate) use accounts::{check_accounts, name_of, shown_name};
pub use batch_run::jittered;
pub use servers::emptiest;
pub(crate) use servers::server_page;

const EVENT: &str = "bulk://progress";
const MIN_DELAY: u32 = 2_000;
const MAX_DELAY: u32 = 60_000;
pub(crate) fn cancelled() -> String {
    tr!("Cancelled")
}
fn rejoining() -> String {
    tr!("A rejoin is in progress, try again in a moment.")
}
fn launching() -> String {
    tr!("Another launch is in progress, try again in a moment.")
}
pub(crate) fn measuring() -> String {
    tr!("RoALT is measuring. Wait or press Stop.")
}
const REFUSAL_LASTS: Duration = Duration::from_secs(10 * 60);

pub struct Bulk {
    inner: Mutex<Option<Batch>>,
    rejoining: AtomicUsize,
    launches: AtomicUsize,
    measuring: AtomicUsize,
    last_launch: Mutex<Option<Instant>>,
    kills: AtomicU64,
    refusals: Mutex<(u32, Option<Instant>)>,
}

pub struct Slot {
    at: Instant,
    prev: Option<Instant>,
}

pub struct Busy<'a>(&'a AtomicUsize);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn busy(n: &AtomicUsize) -> Busy<'_> {
    n.fetch_add(1, Ordering::SeqCst);
    Busy(n)
}

struct Batch {
    progress: BulkProgress,
    cancel: Arc<AtomicBool>,
}

impl Bulk {
    pub fn new() -> Bulk {
        Bulk {
            inner: Mutex::new(None),
            rejoining: AtomicUsize::new(0),
            launches: AtomicUsize::new(0),
            measuring: AtomicUsize::new(0),
            last_launch: Mutex::new(None),
            kills: AtomicU64::new(0),
            refusals: Mutex::new((0, None)),
        }
    }

    pub fn refused(&self) {
        let mut r = self.refusals.lock().unwrap_or_else(|e| e.into_inner());
        *r = (r.0.saturating_add(1), Some(Instant::now()));
    }

    pub fn got_through(&self) {
        *self.refusals.lock().unwrap_or_else(|e| e.into_inner()) = (0, None);
    }

    pub fn launch_gap(&self, delay_ms: u32, now: Instant) -> Duration {
        let n = self.recent_refusals(now);
        let wanted = if n > 0 { backoff(delay_ms, n).min(MAX_DELAY) } else { delay_ms };
        Duration::from_millis(u64::from(wanted.saturating_sub(1_000)))
    }

    pub fn slowed(&self, now: Instant) -> bool {
        self.recent_refusals(now) > 0
    }

    fn recent_refusals(&self, now: Instant) -> u32 {
        let (n, at) = *self.refusals.lock().unwrap_or_else(|e| e.into_inner());
        if at.is_some_and(|t| now.duration_since(t) < REFUSAL_LASTS) { n } else { 0 }
    }

    pub fn cooldown(&self, gap: Duration) -> (Duration, Slot) {
        self.reserve(Instant::now(), gap)
    }

    fn reserve(&self, now: Instant, gap: Duration) -> (Duration, Slot) {
        let mut last = self.last_launch.lock().unwrap_or_else(|e| e.into_inner());
        let at = last.map_or(now, |l| (l + gap).max(now));
        let prev = last.replace(at);
        (at - now, Slot { at, prev })
    }

    pub fn release(&self, slot: Slot) {
        let mut last = self.last_launch.lock().unwrap_or_else(|e| e.into_inner());
        if *last == Some(slot.at) {
            *last = slot.prev;
        }
    }

    pub fn kill(&self) {
        self.kills.fetch_add(1, Ordering::SeqCst);
        if let Some(b) = self.batch().as_ref() {
            b.cancel.store(true, Ordering::SeqCst);
        }
    }

    pub fn kills(&self) -> u64 {
        self.kills.load(Ordering::SeqCst)
    }

    pub fn current(&self) -> Option<BulkProgress> {
        self.batch().as_ref().map(|b| b.progress.clone())
    }

    pub fn running(&self) -> bool {
        self.batch().as_ref().is_some_and(|b| !b.progress.done)
    }

    pub fn begin_rejoin(&self) -> Option<Busy<'_>> {
        let batch = self.batch();
        (!batch.as_ref().is_some_and(|b| !b.progress.done)).then(|| busy(&self.rejoining))
    }

    pub fn begin_launch(&self) -> Busy<'_> {
        busy(&self.launches)
    }

    pub fn measuring(&self) -> bool {
        self.measuring.load(Ordering::SeqCst) > 0
    }

    pub fn check_user_launch(&self) -> Result<()> {
        if self.measuring() { Err(AppError::Invalid(measuring())) } else { Ok(()) }
    }

    pub fn begin_measuring(&self) -> Result<Busy<'_>> {
        self.check_user_launch()?;
        if self.any_busy() {
            return Err(AppError::Invalid(tr!("Wait for the launches to finish first.")));
        }
        self.measuring
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| AppError::Invalid(measuring()))?;
        Ok(Busy(&self.measuring))
    }

    pub fn check_single_launch(&self) -> Result<()> {
        self.check_user_launch()?;
        if self.running() {
            Err(AppError::Busy(tr!("A batch is still running.")))
        } else if self.rejoining.load(Ordering::SeqCst) > 0 {
            Err(AppError::Busy(rejoining()))
        } else {
            Ok(())
        }
    }

    pub fn begin_single_launch(&self) -> Result<Busy<'_>> {
        self.check_single_launch()?;
        self.launches
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| AppError::Busy(launching()))?;
        Ok(Busy(&self.launches))
    }

    pub fn any_launching(&self) -> bool {
        self.running() || [&self.rejoining, &self.launches].iter().any(|n| n.load(Ordering::SeqCst) > 0)
    }

    pub fn any_busy(&self) -> bool {
        self.any_launching() || self.measuring()
    }

    pub fn cancel(&self, batch_id: &str) -> Result<()> {
        match self.batch().as_ref() {
            Some(b) if b.progress.batch_id == batch_id => {
                b.cancel.store(true, Ordering::SeqCst);
                Ok(())
            }
            _ => Err(AppError::NotFound),
        }
    }

    fn batch(&self) -> MutexGuard<'_, Option<Batch>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Default for Bulk {
    fn default() -> Self {
        Self::new()
    }
}

pub fn start(app: AppHandle, mut req: BulkRequest) -> Result<String> {
    req.fps_cap = crate::commands::launching::launch_fps(req.fps_cap)?;
    req.same_server = server_choice(&req);
    crate::instances::rejoin::cooling_last(&mut req.account_ids);
    let s = app.state::<App>();
    let ids = &req.account_ids;
    let streamer = s.db.settings().is_ok_and(|v| v.streamer_mode);
    let checked = check_accounts(&s, ids, streamer)?;
    s.bulk.check_user_launch()?;
    let played = crate::instances::limits::played(&s);
    let laid_out: Vec<i64> = ids.iter().copied().filter(|id| !played.contains(id)).collect();
    let accounts: Vec<Account> = checked
        .iter()
        .map(|a| Account {
            id: a.id,
            user_id: a.user_id,
            name: shown_name(a, streamer),
            allow_disconnect: a.allow_disconnect,
        })
        .collect();
    if ids.len() > 1 && !s.multi.is_active() {
        let v = s.db.settings()?;
        if !v.multi_instance {
            return Err(AppError::Invalid(tr!("Turn on multi-instance to launch several accounts.")));
        }
        s.multi.enable()?;
    }

    let progress = new_progress(Uuid::new_v4().to_string(), &req, &accounts);
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut batch = s.bulk.batch();
        if batch.as_ref().is_some_and(|b| !b.progress.done) {
            return Err(AppError::Invalid(tr!("A batch is already running.")));
        }
        if s.bulk.rejoining.load(Ordering::SeqCst) > 0 {
            return Err(AppError::Busy(rejoining()));
        }
        let last = batch.replace(Batch { progress: progress.clone(), cancel: cancel.clone() });
        if s.update.installing() {
            *batch = last;
            return Err(AppError::Invalid(crate::commands::launching::installing()));
        }
    }
    if s.db.settings().is_ok_and(|v| v.window_layout != crate::model::WindowLayout::Off) {
        s.tracker.reserve_slots(&laid_out, true);
    }
    let _ = app.emit(EVENT, &progress);
    crate::tray::batch_progress(&app, &progress, s.bulk.slowed(Instant::now()));
    s.remote.notify_bulk_progress(progress.clone());
    log::info!("bulk batch {}: {} account(s)", progress.batch_id, accounts.len());
    let run = Run { app: app.clone(), batch_id: progress.batch_id.clone(), cancel, accounts };
    tauri::async_runtime::spawn(run.run(req));
    Ok(progress.batch_id)
}

struct Account {
    id: i64,
    user_id: i64,
    name: String,
    allow_disconnect: bool,
}

struct Run {
    app: AppHandle,
    batch_id: String,
    cancel: Arc<AtomicBool>,
    accounts: Vec<Account>,
}
