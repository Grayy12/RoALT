mod core_sharing;
mod cpu_layout;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
mod planning;
mod trimming;
#[cfg(windows)]
mod win32;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use linux::{assign_job, set_affinity, set_tier};
#[cfg(target_os = "macos")]
use mac::{assign_job, set_affinity, set_tier};
use trimming::next_trim;
#[cfg(windows)]
use win32::{new_job, set_affinity, set_tier};
#[cfg(windows)]
use windows::Win32::Foundation::HANDLE;
#[cfg(windows)]
use windows::Win32::System::JobObjects::AssignProcessToJobObject;
#[cfg(windows)]
use windows::Win32::System::Threading::{
    PROCESS_ACCESS_RIGHTS, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
#[cfg(windows)]
use windows::core::Owned;

#[cfg(windows)]
use super::process::{open, started};
use super::tuner::Levels;
#[cfg(windows)]
use crate::error::AppError;
use crate::error::Result;
use crate::model::Limits;

pub use core_sharing::spread;
pub use cpu_layout::{cpus, efficiency_classes, threads_in_every_group};
#[cfg(target_os = "linux")]
pub use linux::reset_followed;
#[cfg(target_os = "linux")]
pub(crate) use linux::set_cap;
#[cfg(target_os = "macos")]
pub use mac::reset_followed;
#[cfg(target_os = "macos")]
pub(crate) use mac::set_cap;
#[cfg(not(target_os = "linux"))]
pub use planning::start_node;
pub use planning::{fair_cap, plan_now, played};
#[cfg(windows)]
pub use win32::reset_followed;
#[cfg(windows)]
pub(crate) use win32::set_cap;

static RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const TRIM_GAP: Duration = Duration::from_secs(120);
const GONE_FOR: Duration = Duration::from_secs(300);

struct TrimFollow {
    why: &'static str,
    pid: u32,
    t0: u64,
    at: Instant,
    done: usize,
}

#[cfg(windows)]
pub(crate) struct Job(Owned<HANDLE>);
#[cfg(not(windows))]
pub(crate) struct Job;

unsafe impl Send for Job {}

impl Job {
    #[cfg(windows)]
    fn duplicate(&self) -> Option<Job> {
        use windows::Win32::Foundation::{DUPLICATE_HANDLE_OPTIONS, DuplicateHandle};
        use windows::Win32::System::{SystemServices::JOB_OBJECT_SET_ATTRIBUTES, Threading::GetCurrentProcess};
        let mut copy = HANDLE::default();
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                *self.0,
                GetCurrentProcess(),
                &mut copy,
                JOB_OBJECT_SET_ATTRIBUTES,
                false,
                DUPLICATE_HANDLE_OPTIONS(0),
            )
        }
        .inspect_err(|e| log::debug!("job handle not copied: {e}"))
        .ok()?;
        Some(Job(unsafe { Owned::new(copy) }))
    }

    #[cfg(not(windows))]
    fn duplicate(&self) -> Option<Job> {
        Some(Job)
    }
}

struct Applied {
    pid: u32,
    t0: u64,
    job: Option<Job>,
    limits: Limits,
    next_trim: Instant,
    last_trim: Option<Instant>,
    baseline: Option<u64>,
    steady: Option<(Instant, u64)>,
    look_at: Instant,
    gap: Duration,
    regrew: bool,
    failed: Option<Limits>,
    cap_failed: bool,
    changed: Option<Instant>,
    trimmed_at: Option<Instant>,
}

impl Applied {
    fn new(pid: u32, t0: u64) -> Applied {
        let now = Instant::now();
        Applied {
            pid,
            t0,
            job: None,
            limits: Limits::default(),
            next_trim: now,
            last_trim: None,
            baseline: None,
            steady: None,
            look_at: now,
            gap: TRIM_GAP,
            regrew: false,
            failed: None,
            cap_failed: false,
            changed: None,
            trimmed_at: None,
        }
    }

    fn set_job_cap(&mut self, cap: Option<u8>) -> Result<()> {
        if let Some(job) = &self.job {
            return set_cap(job, cap);
        }
        #[cfg(windows)]
        {
            let (pid, t0) = (self.pid, self.t0);
            let h = client(pid, t0, PROCESS_SET_QUOTA | PROCESS_TERMINATE)?;
            let job = new_job()?;
            set_cap(&job, cap)?;
            unsafe { AssignProcessToJobObject(*job.0, *h) }.map_err(|e| failed(pid, e))?;
            self.job = Some(job);
            Ok(())
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            self.job = Some(assign_job(self.pid, self.t0, cap)?);
            Ok(())
        }
    }
}

pub struct Limiter {
    applied: Mutex<HashMap<String, Applied>>,
    free: Mutex<(Vec<String>, Option<u32>)>,
    follows: Mutex<Vec<TrimFollow>>,
    old_jobs: Mutex<Vec<u32>>,
    gone: Mutex<HashMap<String, (Instant, String)>>,
}

impl Limiter {
    pub fn new() -> Limiter {
        Limiter {
            applied: Mutex::new(HashMap::new()),
            free: Mutex::new((Vec::new(), None)),
            follows: Mutex::new(Vec::new()),
            old_jobs: Mutex::new(Vec::new()),
            gone: Mutex::new(HashMap::new()),
        }
    }

    pub fn mark_old_job(&self, pid: u32) {
        self.old_jobs.lock().unwrap_or_else(|e| e.into_inner()).push(pid);
    }

    pub fn at_end(&self, id: &str, pid: u32) -> String {
        if let Some((_, s)) = self.gone.lock().unwrap_or_else(|e| e.into_inner()).remove(id) {
            return s;
        }
        let map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        self.summary_of(id, pid, map.get(id), Instant::now())
    }

    fn summary_of(&self, id: &str, pid: u32, a: Option<&Applied>, now: Instant) -> String {
        let old_job = self.old_jobs.lock().unwrap_or_else(|e| e.into_inner()).contains(&pid);
        let free = {
            let f = self.free.lock().unwrap_or_else(|e| e.into_inner());
            f.1 == Some(pid) || f.0.iter().any(|x| x == id)
        };
        summary(a, old_job, free, now)
    }

    pub fn in_force(&self) -> Vec<(String, Limits)> {
        self.applied.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(id, a)| (id.clone(), a.limits)).collect()
    }

    pub fn apply(&self, id: &str, pid: u32, t0: u64, limits: Limits) -> Result<()> {
        let mut map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        let a = map.entry(id.to_owned()).or_insert_with(|| Applied::new(pid, t0));
        if (a.pid, a.t0) != (pid, t0) {
            *a = Applied::new(pid, t0);
        }
        let mut r = Ok(());
        if limits.cpu_cap.is_none() {
            a.cap_failed = false;
        }
        if (limits.cpu_cap, limits.eco, limits.boost, limits.affinity)
            != (a.limits.cpu_cap, a.limits.eco, a.limits.boost, a.limits.affinity)
        {
            a.changed = Some(Instant::now());
        }
        if limits.cpu_cap != a.limits.cpu_cap {
            let done = a.set_job_cap(limits.cpu_cap);
            a.cap_failed = done.is_err();
            if done.is_ok() {
                a.limits.cpu_cap = limits.cpu_cap;
            }
            r = r.and(done);
        }
        let tier = Tier::of(&limits);
        if tier != Tier::of(&a.limits) {
            let done = set_tier(pid, t0, tier);
            if done.is_ok() {
                (a.limits.eco, a.limits.boost) = (limits.eco, limits.boost);
            }
            r = r.and(done);
        }
        if limits.affinity != a.limits.affinity {
            let done = set_affinity(pid, t0, limits.affinity);
            if done.is_ok() {
                a.limits.affinity = limits.affinity;
            }
            r = r.and(done);
        }
        if limits.trim_every_min != a.limits.trim_every_min {
            let now = Instant::now();
            a.limits.trim_every_min = limits.trim_every_min;
            a.next_trim = next_trim(now, a.last_trim, limits.trim_every_min);
        }
        r
    }

    pub fn uncapped(&self) -> Vec<String> {
        self.applied
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, a)| a.cap_failed)
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn note_free(&self, ids: &[String], front: Option<u32>) {
        *self.free.lock().unwrap_or_else(|e| e.into_inner()) = (ids.to_vec(), front);
    }

    pub fn release_all(&self) {
        RELEASED.store(true, std::sync::atomic::Ordering::Relaxed);
        let applied = std::mem::take(&mut *self.applied.lock().unwrap_or_else(|e| e.into_inner()));
        for (id, a) in applied {
            let mut r = Ok(());
            if let Some(job) = a.job.as_ref().filter(|_| a.limits.cpu_cap.is_some()) {
                r = r.and(set_cap(job, None).inspect_err(|e| log::debug!("instance {id}: CPU cap not taken off: {e}")));
            }
            if Tier::of(&a.limits) != Tier::Normal {
                r = r.and(
                    set_tier(a.pid, a.t0, Tier::Normal)
                        .inspect_err(|e| log::debug!("instance {id}: efficiency mode or boost not taken off: {e}")),
                );
            }
            if a.limits.affinity.is_some() {
                r = r.and(
                    set_affinity(a.pid, a.t0, None)
                        .inspect_err(|e| log::debug!("instance {id}: cores not given back: {e}")),
                );
            }
            if let Err(e) = r {
                log::warn!("could not take the limits off instance {id}: {e}");
            }
        }
    }

    pub fn lease(&self, bases: &[(String, Option<u8>)]) {
        let map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        let list = bases
            .iter()
            .filter_map(|(id, base)| map.get(id).filter(|a| a.job.is_some()).map(|a| (id.clone(), a.pid, a.t0, *base)))
            .collect();
        super::tuner::lease_set(list, |id| map.get(id)?.job.as_ref()?.duplicate());
    }

    fn resync(&self, touched: &[(String, Option<u8>)]) {
        let mut map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        for (id, base) in touched {
            if let Some(a) = map.get_mut(id) {
                a.limits.cpu_cap = *base;
            }
        }
    }

    pub fn sync(&self, clients: &[(String, u32, u64, Limits)]) {
        if RELEASED.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        self.resync(&super::tuner::take_touched());
        let now = Instant::now();
        {
            let mut map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
            let running = |id: &str| clients.iter().any(|c| c.0 == id);
            let mut gone = self.gone.lock().unwrap_or_else(|e| e.into_inner());
            gone.retain(|_, (at, _)| now.saturating_duration_since(*at) < GONE_FOR);
            for (id, a) in map.iter().filter(|(id, _)| !running(id)) {
                gone.insert(id.clone(), (now, self.summary_of(id, a.pid, Some(a), now)));
            }
            drop(gone);
            map.retain(|id, _| running(id));
        }
        self.old_jobs.lock().unwrap_or_else(|e| e.into_inner()).retain(|pid| clients.iter().any(|c| c.1 == *pid));
        for (id, pid, t0, limits) in clients {
            let failed = {
                let map = self.applied.lock().unwrap_or_else(|e| e.into_inner());
                map.get(id).is_some_and(|a| a.pid == *pid && a.failed == Some(*limits))
            };
            if failed {
                continue;
            }
            let r = self.apply(id, *pid, *t0, *limits);
            if let Err(e) = &r {
                log::warn!("could not apply limits to instance {id}: {e}");
            }
            if let Some(a) = self.applied.lock().unwrap_or_else(|e| e.into_inner()).get_mut(id) {
                a.failed = r.is_err().then_some(*limits);
            }
        }
        let free = self.free.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let is_free = |id: &str, pid: u32| free.1 == Some(pid) || free.0.iter().any(|f| f == id);
        if let Some((pid, t0)) = self
            .due_trim(now)
            .or_else(|| self.grown_trim(now, is_free, |pid, t0| super::metrics::read(pid, t0).map(|r| r.memory)))
            && self.logged_trim("scheduled", pid, t0).is_err()
        {
            self.trim_failed(pid, t0, now);
        }
        self.follow_trims(now, super::metrics::read);
    }
}

fn summary(a: Option<&Applied>, old_job: bool, free: bool, now: Instant) -> String {
    let ago = |t: Option<Instant>| {
        t.map_or_else(|| "never".to_owned(), |t| format!("{} s before", now.saturating_duration_since(t).as_secs()))
    };
    let l = a.map(|a| a.limits).unwrap_or_default();
    format!(
        "CPU cap {}, efficiency mode {}, boost {}, cores {}, trim every {}; limits last set {}, last trimmed {}; in a job from before a RoALT restart: {old_job}; in front or played: {free}",
        l.cpu_cap.map_or_else(|| "none".to_owned(), |c| format!("{c} %")),
        if l.eco { "on" } else { "off" },
        if l.boost { "on" } else { "off" },
        l.affinity.map_or_else(|| "all".to_owned(), |m| format!("{m:#x}")),
        l.trim_every_min.filter(|&m| m > 0).map_or_else(|| "off".to_owned(), |m| format!("{m} min")),
        ago(a.and_then(|a| a.changed)),
        ago(a.and_then(|a| a.trimmed_at)),
    )
}

#[derive(Default)]
struct MainFirst {
    mains: Vec<String>,
    loading: Vec<String>,
    levels: Arc<Levels>,
}

#[derive(Clone, Copy)]
struct Cpu<'a> {
    cores: u32,
    lps: Option<&'a [Lp]>,
}

#[derive(Clone)]
struct GroupCpu<'a> {
    cpu: Cpu<'a>,
    nodes: &'a [u64],
    only: bool,
}

type KeptNodes = Vec<(u32, u64, u64)>;

#[derive(Clone)]
struct Machine<'a> {
    cores: u32,
    several_cpus: bool,
    groups: Vec<GroupCpu<'a>>,
    group_of: HashMap<u32, usize>,
    node_of: HashMap<u32, u64>,
}

#[derive(Clone, Copy)]
struct Lp {
    index: u32,
    core: u8,
    class: u8,
    llc: u8,
    l3: u32,
}

struct ProcessorGroup {
    number: u16,
    lps: Vec<Lp>,
    nodes: Vec<u64>,
}

struct Processor {
    parts: Vec<ProcessorGroup>,
}

struct Domain {
    l3: u32,
    cores: Vec<u64>,
}

#[cfg(any(windows, target_os = "linux", test))]
pub fn clamp_affinity(mask: u64, system: u64) -> Option<u64> {
    Some(mask & system).filter(|&m| m != 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tier {
    Eco,
    Normal,
    Boost,
}

impl Tier {
    fn of(l: &Limits) -> Tier {
        match (l.boost, l.eco) {
            (true, _) => Tier::Boost,
            (false, true) => Tier::Eco,
            (false, false) => Tier::Normal,
        }
    }
}

#[cfg(windows)]
fn client(pid: u32, t0: u64, rights: PROCESS_ACCESS_RIGHTS) -> Result<Owned<HANDLE>> {
    let h = open(pid, rights | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)
        .ok_or_else(|| AppError::Internal(tr!("Could not reach Roblox (process {pid}).", pid = pid)))?;
    if started(*h) != Some(t0) {
        return Err(AppError::Invalid(tr!("That client has closed.")));
    }
    Ok(h)
}

#[cfg(windows)]
fn failed(pid: u32, e: windows::core::Error) -> AppError {
    AppError::Internal(tr!("Could not limit Roblox (process {pid}): {why}", pid = pid, why = e.message()))
}
