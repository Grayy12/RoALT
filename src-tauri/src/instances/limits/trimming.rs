use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use super::linux::trim;
#[cfg(target_os = "macos")]
use super::mac::trim;
#[cfg(windows)]
use super::win32::trim;
use super::{Applied, Limiter, TRIM_GAP, TrimFollow};
use crate::error::Result;
use crate::instances::metrics;

pub(super) const FIRST_TRIM: Duration = Duration::from_secs(120);
const REBOUND: Duration = Duration::from_secs(60);
const LOOK: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_secs(60);
const STEADY_MB: u64 = 25;
const GROWTH_MB: u64 = 150;
pub(super) const TRIM_RETRY: Duration = Duration::from_secs(60);
const TRIM_FOLLOW_SECS: [u64; 3] = [10, 60, 300];

pub(super) fn memory_line(r: &metrics::Reading) -> String {
    format!(
        "working set {} MB, private working set {} MB, commit {} MB",
        r.working_set >> 20,
        r.memory >> 20,
        r.private >> 20
    )
}

impl Applied {
    pub(super) fn trimmed(&mut self, now: Instant, every: u32) {
        self.next_trim = now + Duration::from_secs(u64::from(every) * 60);
        self.last_trim = Some(now);
        self.look_at = now + REBOUND;
        self.forget_memory();
        self.regrew = false;
    }

    fn forget_memory(&mut self) {
        self.baseline = None;
        self.steady = None;
    }
}

impl Limiter {
    pub fn logged_trim(&self, why: &'static str, pid: u32, t0: u64) -> Result<(u64, u64)> {
        let read = || metrics::read(pid, t0);
        let before = read();
        trim(pid, t0).inspect_err(|e| log::warn!("trim of client {pid} ({why}) failed: {e}"))?;
        if let Some(a) =
            self.applied.lock().unwrap_or_else(|e| e.into_inner()).values_mut().find(|a| (a.pid, a.t0) == (pid, t0))
        {
            a.trimmed_at = Some(Instant::now());
        }
        let after = read();
        let line = |r: &Option<metrics::Reading>| r.as_ref().map_or_else(|| "unreadable".to_owned(), memory_line);
        log::info!("trim of client {pid} ({why}): before: {}; right after: {}", line(&before), line(&after));
        self.follows.lock().unwrap_or_else(|e| e.into_inner()).push(TrimFollow {
            why,
            pid,
            t0,
            at: Instant::now(),
            done: 0,
        });
        let mb = |r: Option<metrics::Reading>| r.map_or(0, |r| r.memory >> 20);
        Ok((mb(before), mb(after)))
    }

    pub(super) fn follow_trims(&self, now: Instant, read: impl Fn(u32, u64) -> Option<metrics::Reading>) {
        self.follows.lock().unwrap_or_else(|e| e.into_inner()).retain_mut(|f| {
            let secs = TRIM_FOLLOW_SECS[f.done];
            if now < f.at + Duration::from_secs(secs) {
                return true;
            }
            let Some(r) = read(f.pid, f.t0) else { return false };
            log::info!("trim of client {} ({}): {secs} s later: {}", f.pid, f.why, memory_line(&r));
            f.done += 1;
            f.done < TRIM_FOLLOW_SECS.len()
        });
    }

    pub(super) fn trim_failed(&self, pid: u32, t0: u64, now: Instant) {
        let mut map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = map.values_mut().find(|a| (a.pid, a.t0) == (pid, t0)) {
            a.next_trim = now + TRIM_RETRY;
        }
    }

    pub(super) fn due_trim(&self, now: Instant) -> Option<(u32, u64)> {
        let mut map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        map.values_mut().find_map(|a| {
            let m = a.limits.trim_every_min.filter(|&m| m > 0 && now >= a.next_trim)?;
            if !a.regrew {
                a.gap = TRIM_GAP;
            }
            a.trimmed(now, m);
            Some((a.pid, a.t0))
        })
    }

    pub(super) fn grown_trim(
        &self,
        now: Instant,
        free: impl Fn(&str, u32) -> bool,
        read: impl Fn(u32, u64) -> Option<u64>,
    ) -> Option<(u32, u64)> {
        let mut map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        for (id, a) in map.iter_mut() {
            let (Some(m), Some(last)) = (a.limits.trim_every_min.filter(|&m| m > 0), a.last_trim) else { continue };
            if free(id, a.pid) {
                a.forget_memory();
                a.look_at = now + FIRST_TRIM;
                continue;
            }
            if now < a.look_at {
                continue;
            }
            a.look_at = now + LOOK;
            let Some(memory) = read(a.pid, a.t0) else { continue };
            let steady = |base: u64| memory.abs_diff(base) <= (base / 20).max(STEADY_MB * 1024 * 1024);
            match a.baseline {
                Some(base) if grew(memory, base) => {
                    if now >= last + a.gap {
                        a.gap = (a.gap * 2).min(Duration::from_secs(u64::from(m) * 60));
                        a.trimmed(now, m);
                        return Some((a.pid, a.t0));
                    }
                    a.regrew = true;
                }
                Some(base) if memory < base && !steady(base) => a.forget_memory(),
                Some(_) => {}
                None => match a.steady {
                    Some((since, from)) if steady(from) => {
                        if now >= since + SETTLE {
                            a.baseline = Some(memory);
                        }
                    }
                    _ => a.steady = Some((now, memory)),
                },
            }
        }
        None
    }
}

pub(super) fn next_trim(now: Instant, last: Option<Instant>, every: Option<u32>) -> Instant {
    let settled = now + FIRST_TRIM;
    match (last, every) {
        (Some(t), Some(m)) => settled.max(t + Duration::from_secs(u64::from(m) * 60)),
        _ => settled,
    }
}

pub(super) fn grew(memory: u64, base: u64) -> bool {
    memory > base + (base / 4).max(GROWTH_MB * 1024 * 1024)
}
