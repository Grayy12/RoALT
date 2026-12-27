use std::collections::HashMap;
use std::sync::Arc;

use super::core_sharing::overlap;
use super::{Machine, MainFirst};
use crate::model::{Limits, Settings, TunerMode};

const BUDGET: u32 = 75;
pub(super) const FLOOR: u32 = 25;

pub fn played(s: &crate::App) -> Vec<i64> {
    s.db.full_quality_accounts().unwrap_or_else(|e| {
        log::debug!("could not read the Full quality accounts: {e}");
        Vec::new()
    })
}

pub type Plan = Vec<(String, u32, u64, Limits)>;
pub type Bases = Vec<(String, Option<u8>)>;

pub fn plan_now(
    s: &crate::App,
    v: &Settings,
    clients: &[(String, u32, u64, Limits)],
    throttled: &[String],
) -> (Plan, Bases) {
    let full_quality = played(s);
    let free = s.tracker.free(&full_quality, crate::commands::now_ms());
    let front = crate::instances::process::foreground_pid();
    s.limiter.note_free(&free, front);
    let profiles = s.db.account_profiles().unwrap_or_else(|e| {
        log::debug!("could not read the accounts' profiles: {e}");
        HashMap::new()
    });
    let rules = s.db.game_rules().unwrap_or_else(|e| {
        log::debug!("could not read the game rules: {e}");
        HashMap::new()
    });
    let own = clients
        .iter()
        .filter_map(|c| {
            let i = s.tracker.get(&c.0)?;
            let (rule, p) =
                (i.universe_id.and_then(|u| rules.get(&u)).map(|r| &r.profile), profiles.get(&i.account_id));
            (rule.is_some() || p.is_some()).then(|| (c.0.clone(), crate::performance::layered(v, rule, p).into_owned()))
        })
        .collect();
    let now = crate::commands::now_ms();
    let shield = v.load_shield && s.tracker.first_loading(now);
    let first = main_first(s, v, clients, &full_quality, now);
    let (machine, uncapped) = (Machine::here(clients, &first.mains, v.client_cpu), s.limiter.uncapped());
    let tuned = plan(clients, v, front, machine.clone(), throttled, &free, &uncapped, &own, shield, &first);
    if first.levels.is_empty() {
        return (tuned, Vec::new());
    }
    let base = plan(
        clients,
        v,
        front,
        machine,
        throttled,
        &free,
        &uncapped,
        &own,
        shield,
        &MainFirst { levels: Arc::default(), ..first },
    );
    let bases = tuned
        .iter()
        .zip(&base)
        .filter(|(t, b)| t.3.cpu_cap != b.3.cpu_cap)
        .map(|(t, b)| (t.0.clone(), b.3.cpu_cap))
        .collect();
    (tuned, bases)
}

#[cfg(windows)]
pub fn start_node(s: &crate::App, v: &Settings) -> Option<u16> {
    super::threads_in_every_group()?;
    let main = s.db.main_account().ok()?;
    let clients = s.tracker.clients();
    let is_main = |id: &str| main.is_some() && s.tracker.get(id).map(|i| i.account_id) == main;
    let mains: Vec<u32> = clients.iter().filter(|c| is_main(&c.0)).map(|c| c.1).collect();
    super::cpu_layout::node_to_start_near(&clients, &mains, v.client_cpu)
}

#[cfg(target_os = "macos")]
pub fn start_node(_s: &crate::App, _v: &Settings) -> Option<u16> {
    None
}

pub(super) fn main_first(
    s: &crate::App,
    v: &Settings,
    clients: &[(String, u32, u64, Limits)],
    full_quality: &[i64],
    now: i64,
) -> MainFirst {
    if v.tuner.mode != TunerMode::Auto {
        return MainFirst { levels: s.tuner.levels(), ..MainFirst::default() };
    }
    let main = s.db.main_account().unwrap_or_else(|e| {
        log::debug!("could not read the main account: {e}");
        None
    });
    let account = |id: &str| s.tracker.get(id).filter(|i| !i.held).map(|i| i.account_id);
    let mains: Vec<String> =
        clients.iter().filter(|c| main.is_some() && account(&c.0) == main).map(|c| c.0.clone()).collect();
    if mains.is_empty() {
        return MainFirst::default();
    }
    let loading = s
        .tracker
        .loading(now)
        .into_iter()
        .filter(|id| account(id).is_some_and(|a| !full_quality.contains(&a)))
        .collect();
    MainFirst { mains, loading, levels: s.tuner.levels() }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan<'a>(
    clients: &[(String, u32, u64, Limits)],
    v: &Settings,
    foreground: Option<u32>,
    machine: impl Into<Machine<'a>>,
    throttled: &[String],
    free: &[String],
    uncapped: &[String],
    own: &HashMap<String, Settings>,
    shield: bool,
    main: &MainFirst,
) -> Vec<(String, u32, u64, Limits)> {
    let n = clients.len() as u32;
    let machine = machine.into();
    let cores = machine.cores;
    let crowd = machine.crowd(n);
    let fair = v.fair_cap.then(|| fair_cap(crowd, cores));
    let homes: Vec<Option<usize>> = clients.iter().map(|c| machine.home(c.1)).collect();
    clients
        .iter()
        .zip(&homes)
        .map(|((id, pid, t0, manual), home)| {
            let group = home.map(|h| &machine.groups[h]);
            let picked = group.and_then(|group| group.picked());
            if main.mains.contains(id) {
                let affinity = manual.affinity.or(picked);
                return (id.clone(), *pid, *t0, Limits { affinity, boost: true, ..Limits::default() });
            }
            let manual = Limits { boost: false, ..*manual };
            let neighbours = || clients.iter().zip(&homes).filter(|(_, h)| *h == home).map(|(c, _)| &c.0);
            let first = neighbours().any(|id| main.mains.contains(id));
            let place =
                |among: Vec<&String>| (among.iter().position(|a| *a == id).unwrap_or(0) as u32, among.len() as u32);
            let (i, spread_n) = place(neighbours().filter(|id| !main.mains.contains(id)).collect());
            let shared = neighbours().count() > 1;
            let node = machine.node_of.get(pid).copied();
            let share = group.and_then(|group| match v.auto_spread && shared {
                true if uncapped.contains(id) => {
                    let m = group.cpu.pin(i, spread_n);
                    let m = group.cpu.off_best().filter(|_| first).map_or(m, |open| overlap(m, open));
                    Some(node.map_or(m, |node| overlap(node, m)))
                }
                true => match node {
                    Some(node) => {
                        let (i, n) = place(
                            clients
                                .iter()
                                .filter(|c| machine.home(c.1) == *home && machine.node_of.get(&c.1) == Some(&node))
                                .map(|c| &c.0)
                                .collect(),
                        );
                        Some(group.share_in(node, i, n, first))
                    }
                    None => group.cpu.share(i, spread_n, first),
                },
                false => match node {
                    Some(node) if shared && machine.several_cpus => Some(group.all_of(node, first)),
                    _ if first => group.cpu.off_best(),
                    _ => None,
                },
            });
            let is_free = foreground == Some(*pid) || free.contains(id);
            let mut l = effective(manual, is_free, own.get(id).unwrap_or(v), share, fair);
            if main.loading.contains(id) && foreground != Some(*pid) {
                l = Limits { eco: true, affinity: manual.affinity.or(share), ..manual };
            }
            if v.mem_throttle.mb > 0 && throttled.contains(id) {
                l.cpu_cap = Some(throttle_cap(l.cpu_cap, v.mem_throttle.cpu_cap));
            }
            if shield && !is_free && manual.cpu_cap.is_none() {
                l.cpu_cap = Some(throttle_cap(l.cpu_cap, shield_cap(crowd, cores)));
            }
            if let Some(t) = main
                .levels
                .get(id)
                .filter(|t| t.level > 0 && !is_free && manual.cpu_cap.is_none() && manual.affinity.is_none())
            {
                l.eco = true;
                if let Some(cap) = t.cap.filter(|_| !uncapped.contains(id)) {
                    l.cpu_cap = Some(throttle_cap(l.cpu_cap, cap));
                }
            }
            l.affinity = l.affinity.or(picked);
            (id.clone(), *pid, *t0, l)
        })
        .collect()
}

pub fn effective(manual: Limits, free: bool, v: &Settings, share: Option<u64>, fair: Option<u8>) -> Limits {
    if free {
        return manual;
    }
    let bg = if v.adaptive.enabled { v.adaptive.background } else { Limits::default() };
    let mut l = Limits {
        cpu_cap: manual.cpu_cap.or(bg.cpu_cap),
        eco: manual.eco || bg.eco,
        affinity: manual.affinity.or(bg.affinity),
        trim_every_min: manual.trim_every_min.or(bg.trim_every_min),
        boost: false,
    };
    if l.trim_every_min.is_none() && v.trim_every_min > 0 {
        l.trim_every_min = Some(v.trim_every_min);
    }
    if l.affinity.is_none() {
        l.affinity = share;
    }
    if let Some(f) = fair.filter(|_| manual.cpu_cap.is_none()) {
        l.cpu_cap = Some(throttle_cap(l.cpu_cap, f));
    }
    l
}

pub fn throttle_cap(own: Option<u8>, throttle: u8) -> u8 {
    own.map_or(throttle, |c| c.min(throttle))
}

pub fn fair_cap(n: u32, cores: u32) -> u8 {
    (BUDGET / n.max(1)).max(FLOOR.div_ceil(cores.max(1))).clamp(1, 100) as u8
}

pub fn shield_cap(n: u32, cores: u32) -> u8 {
    fair_cap(n.saturating_mul(2), cores)
}
