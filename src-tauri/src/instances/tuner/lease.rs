use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{STALE_AFTER, lock};
use crate::instances::limits::Job;

struct Leased {
    id: String,
    pid: u32,
    t0: u64,
    job: Job,
    base: Option<u8>,
}

struct Lease {
    jobs: Vec<Leased>,
    freeze_until: Option<Instant>,
}

static LEASE: Mutex<Lease> = Mutex::new(Lease { jobs: Vec::new(), freeze_until: None });
static TOUCHED: Mutex<Vec<(String, Option<u8>)>> = Mutex::new(Vec::new());
pub(super) static LAST_TICK: Mutex<Option<Instant>> = Mutex::new(None);
pub(super) static STALE: AtomicBool = AtomicBool::new(false);

pub(super) fn lease_freeze(until: Option<Instant>) {
    lock(&LEASE).freeze_until = until;
}

pub fn stamp() {
    *lock(&LAST_TICK) = Some(Instant::now());
}

pub fn lease_set(list: Vec<(String, u32, u64, Option<u8>)>, dup: impl Fn(&str) -> Option<Job>) {
    lock(&LAST_TICK).get_or_insert_with(Instant::now);
    let mut lease = lock(&LEASE);
    lease
        .jobs
        .retain(|j| list.iter().any(|(id, pid, t0, base)| (&j.id, j.pid, j.t0, j.base) == (id, *pid, *t0, *base)));
    for (id, pid, t0, base) in list {
        if lease.jobs.iter().any(|j| j.id == id) {
            continue;
        }
        match dup(&id) {
            Some(job) => lease.jobs.push(Leased { id, pid, t0, job, base }),
            None => log::debug!("tuner lease: no job to keep for instance {id}"),
        }
    }
}

pub(super) fn due(now: Instant, last_tick: Option<Instant>, freeze_until: Option<Instant>, any: bool) -> bool {
    any && (last_tick.is_some_and(|t| now.saturating_duration_since(t) > STALE_AFTER)
        || freeze_until.is_some_and(|f| now >= f))
}

pub fn lease_release() {
    let restored = restore_leased();
    if restored.is_empty() {
        return;
    }
    lock(&TOUCHED).extend(restored);
    STALE.store(true, Ordering::Release);
    log::warn!("tuner lease: the Tuner's caps were taken back to their base");
}

pub(crate) fn restore_leased() -> Vec<(String, Option<u8>)> {
    let jobs = {
        let mut lease = lock(&LEASE);
        lease.freeze_until = None;
        std::mem::take(&mut lease.jobs)
    };
    jobs.into_iter()
        .map(|j| {
            if let Err(e) = crate::instances::limits::set_cap(&j.job, j.base) {
                log::warn!("tuner lease: instance {} kept its Tuner cap: {e}", j.id);
            }
            (j.id, j.base)
        })
        .collect()
}

pub fn take_touched() -> Vec<(String, Option<u8>)> {
    std::mem::take(&mut *lock(&TOUCHED))
}

pub fn spawn_lease() {
    let started = std::thread::Builder::new().name("tuner-lease".into()).spawn(|| {
        loop {
            let freeze = lock(&LEASE).freeze_until;
            let wait = freeze.map_or(Duration::from_secs(1), |f| {
                f.saturating_duration_since(Instant::now()).min(Duration::from_secs(1))
            });
            std::thread::sleep(wait.max(Duration::from_millis(50)));
            let last = *lock(&LAST_TICK);
            let go = {
                let lease = lock(&LEASE);
                due(Instant::now(), last, lease.freeze_until, !lease.jobs.is_empty())
            };
            if go {
                lease_release();
            }
        }
    });
    if let Err(e) = started {
        log::error!("tuner lease: could not start its thread: {e}");
    }
}
