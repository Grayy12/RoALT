use std::collections::HashMap;
#[cfg(windows)]
use std::mem::offset_of;
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
use windows::Win32::System::SystemInformation::{
    CACHE_RELATIONSHIP, CacheUnified, CpuSetInformation, GROUP_AFFINITY, GetLogicalProcessorInformationEx,
    GetSystemCpuSetInformation, LOGICAL_PROCESSOR_RELATIONSHIP, PROCESSOR_RELATIONSHIP, RelationCache,
    RelationProcessorPackage, SYSTEM_CPU_SET_INFORMATION, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{
    GetProcessGroupAffinity, GetThreadGroupAffinity, OpenThread, PROCESS_QUERY_LIMITED_INFORMATION,
    THREAD_QUERY_LIMITED_INFORMATION,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
#[cfg(windows)]
use windows::core::Owned;

#[cfg(windows)]
use super::client;
#[cfg(any(windows, test))]
use super::core_sharing::emptiest;
#[cfg(target_os = "linux")]
use super::linux::topology;
#[cfg(target_os = "macos")]
use super::mac::topology;
use super::{Cpu, Domain, GroupCpu, KeptNodes, Lp, Machine, Processor, ProcessorGroup};
use crate::model::Limits;

#[cfg(any(windows, test))]
const FEWEST_THREADS_OF_A_REAL_CPU: u32 = 4;

impl Machine<'static> {
    pub(super) fn here(clients: &[(String, u32, u64, Limits)], mains: &[String], picked: u8) -> Self {
        static KEPT: Mutex<KeptNodes> = Mutex::new(Vec::new());
        let cores = crate::commands::performance::cores();
        let machine: Self = match processor_groups() {
            [only] if only.lps.len() == cores as usize => Self::of(processor_groups(), processors(), picked),
            [] | [_] => Cpu { cores, lps: None }.into(),
            several => {
                let group_of = home_groups(clients)
                    .into_iter()
                    .filter_map(|(pid, number)| Some((pid, several.iter().position(|g| g.number == number)?)))
                    .collect();
                Self { group_of, ..Self::of(several, processors(), picked) }
            }
        };
        machine.keeping_nodes(clients, mains, &mut KEPT.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl ProcessorGroup {
    fn threads(&self) -> u32 {
        self.lps.len() as u32
    }

    #[cfg(any(windows, test))]
    fn within(&self, mask: u64) -> Option<ProcessorGroup> {
        let lps: Vec<Lp> = self.lps.iter().filter(|l| mask >> l.index & 1 == 1).copied().collect();
        let nodes = self.nodes.iter().map(|n| n & mask).filter(|&n| n != 0).collect();
        (!lps.is_empty()).then_some(ProcessorGroup { number: self.number, lps, nodes })
    }
}

impl<'a> Machine<'a> {
    pub(super) fn of(groups: &'a [ProcessorGroup], cpus: &'a [Processor], picked: u8) -> Self {
        let picked = picked_cpu(cpus, picked);
        Self {
            cores: groups.iter().map(ProcessorGroup::threads).sum(),
            several_cpus: cpus.len() > 1,
            groups: groups
                .iter()
                .map(|group| {
                    let part = picked.and_then(|cpu| cpu.parts.iter().find(|p| p.number == group.number));
                    let from = part.unwrap_or(group);
                    let cpu = Cpu { cores: from.threads(), lps: Some(&from.lps) };
                    GroupCpu { cpu, nodes: &from.nodes, only: part.is_some() }
                })
                .collect(),
            group_of: HashMap::new(),
            node_of: HashMap::new(),
        }
    }
}

impl Processor {
    fn threads(&self) -> u32 {
        self.parts.iter().map(ProcessorGroup::threads).sum()
    }
}

fn picked_cpu(cpus: &[Processor], picked: u8) -> Option<&Processor> {
    cpus.get(usize::from(picked).checked_sub(1)?)
}

pub fn cpus() -> Vec<u32> {
    processors().iter().map(Processor::threads).collect()
}

#[cfg(any(windows, test))]
pub(super) fn processors_in(packages: &[Vec<(u16, u64)>], groups: &[ProcessorGroup]) -> Vec<Processor> {
    let mut found: Vec<Processor> = packages
        .iter()
        .map(|masks| Processor {
            parts: masks
                .iter()
                .filter_map(|&(number, mask)| groups.iter().find(|g| g.number == number)?.within(mask))
                .collect(),
        })
        .filter(|cpu| !cpu.parts.is_empty())
        .collect();
    if found.len() < 2 || found.iter().any(|cpu| cpu.threads() < FEWEST_THREADS_OF_A_REAL_CPU) {
        return Vec::new();
    }
    found.sort_by_key(|cpu| cpu.parts.iter().map(|p| (p.number, p.lps[0].index)).min());
    found
}

#[cfg(not(windows))]
fn processors() -> &'static [Processor] {
    &[]
}

#[cfg(windows)]
fn processors() -> &'static [Processor] {
    static PROCESSORS: OnceLock<Vec<Processor>> = OnceLock::new();
    PROCESSORS.get_or_init(|| {
        let found = processors_in(&packages(), processor_groups());
        for (i, cpu) in found.iter().enumerate() {
            let parts: Vec<String> =
                cpu.parts.iter().map(|p| format!("{} threads in group {}", p.lps.len(), p.number)).collect();
            log::info!("CPU {}: {}", i + 1, parts.join(", "));
        }
        found
    })
}

#[cfg(any(windows, test))]
pub(super) fn group_to_start_in(
    groups: &[ProcessorGroup],
    cpus: &[Processor],
    picked: u8,
    homes: &HashMap<u32, u16>,
    mains: &[u32],
) -> Option<(u16, u32)> {
    let seats = picked_cpu(cpus, picked).map_or(groups, |cpu| &cpu.parts);
    let mut seats: Vec<&ProcessorGroup> = seats.iter().collect();
    seats.sort_by_key(|g| mains.iter().any(|pid| homes.get(pid) == Some(&g.number)));
    let count: Vec<usize> =
        seats.iter().map(|g| homes.values().filter(|&&number| number == g.number).count()).collect();
    let sizes: Vec<usize> = seats.iter().map(|g| g.lps.len()).collect();
    let seat = seats[emptiest(&count, &sizes)];
    Some((seat.number, seat.lps.first()?.index))
}

#[cfg(windows)]
pub(super) fn node_to_start_near(clients: &[(String, u32, u64, Limits)], mains: &[u32], picked: u8) -> Option<u16> {
    use windows::Win32::System::Kernel::PROCESSOR_NUMBER;
    use windows::Win32::System::Threading::GetNumaProcessorNodeEx;

    let (group, thread) = group_to_start_in(processor_groups(), processors(), picked, &home_groups(clients), mains)?;
    let at = PROCESSOR_NUMBER { Group: group, Number: thread as u8, Reserved: 0 };
    let mut node = u16::MAX;
    unsafe { GetNumaProcessorNodeEx(&at, &mut node) }
        .inspect_err(|e| log::warn!("processor group {group}: its NUMA node is unknown: {e}"))
        .ok()?;
    log::info!("the next client starts in processor group {group}, near NUMA node {node}");
    Some(node).filter(|&n| n != u16::MAX)
}

pub fn threads_in_every_group() -> Option<u32> {
    match processor_groups() {
        [] | [_] => None,
        several => Some(several.iter().map(|g| g.lps.len() as u32).sum()),
    }
}

#[cfg(not(windows))]
fn processor_groups() -> &'static [ProcessorGroup] {
    static GROUPS: OnceLock<Vec<ProcessorGroup>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        topology().iter().map(|lps| ProcessorGroup { number: 0, lps: lps.clone(), nodes: Vec::new() }).collect()
    })
}

#[cfg(not(windows))]
fn home_groups(_clients: &[(String, u32, u64, Limits)]) -> HashMap<u32, u16> {
    HashMap::new()
}

#[cfg(windows)]
fn home_groups(clients: &[(String, u32, u64, Limits)]) -> HashMap<u32, u16> {
    static KNOWN: Mutex<Vec<(u32, u64, Option<u16>)>> = Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|k| clients.iter().any(|c| (c.1, c.2) == (k.0, k.1)));
    for &(_, pid, t0, _) in clients {
        let at = known.iter().position(|k| (k.0, k.1) == (pid, t0));
        if at.is_some_and(|i| known[i].2.is_some()) {
            continue;
        }
        let group = home_group(pid, t0);
        match (group, at) {
            (Some(number), _) => log::info!("client {pid}: runs in processor group {number}"),
            (None, None) => {
                log::info!("client {pid}: its processor group isn't known yet, so its cores are left alone")
            }
            (None, Some(_)) => {}
        }
        match at {
            Some(i) => known[i].2 = group,
            None => known.push((pid, t0, group)),
        }
    }
    known.iter().filter_map(|k| Some((k.0, k.2?))).collect()
}

#[cfg(windows)]
fn home_group(pid: u32, t0: u64) -> Option<u16> {
    let h = client(pid, t0, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut groups = [0u16; 32];
    let mut count = groups.len() as u16;
    unsafe { GetProcessGroupAffinity(*h, &mut count, groups.as_mut_ptr()) }.ok().ok()?;
    if count == 1 { Some(groups[0]) } else { window_thread_group(pid) }
}

#[cfg(windows)]
fn window_thread_group(pid: u32) -> Option<u16> {
    let (hwnd, _) = crate::instances::process::main_window(pid)?;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    let thread = unsafe { Owned::new(OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid).ok()?) };
    let mut affinity = GROUP_AFFINITY::default();
    unsafe { GetThreadGroupAffinity(*thread, &mut affinity) }.ok().ok()?;
    Some(affinity.Group)
}

#[cfg(windows)]
pub(super) fn topology() -> &'static Option<Vec<Lp>> {
    static TOPOLOGY: OnceLock<Option<Vec<Lp>>> = OnceLock::new();
    TOPOLOGY.get_or_init(|| processor_groups().iter().find(|g| g.number == 0).map(|g| g.lps.clone()))
}

#[cfg(any(windows, test))]
pub(super) fn node_masks(nodes: &[(u8, u32)]) -> Vec<u64> {
    let mut masks: Vec<(u8, u64)> = Vec::new();
    for &(node, index) in nodes {
        match masks.iter_mut().find(|m| m.0 == node) {
            Some(m) => m.1 |= 1 << index,
            None => masks.push((node, 1 << index)),
        }
    }
    masks.sort_unstable_by_key(|m| m.0);
    masks.into_iter().map(|m| m.1).collect()
}

#[cfg(windows)]
fn processor_groups() -> &'static [ProcessorGroup] {
    static GROUPS: OnceLock<Vec<ProcessorGroup>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        let mut len = 0u32;
        let _ = unsafe { GetSystemCpuSetInformation(None, 0, &mut len, None, None) };
        let mut buf = vec![0u8; len as usize];
        if !unsafe { GetSystemCpuSetInformation(Some(buf.as_mut_ptr().cast()), len, &mut len, None, None) }.as_bool() {
            return Vec::new();
        }
        let caches = l3_caches();
        let mut found: Vec<(u16, u8, Lp)> = Vec::new();
        let mut off = 0;
        while off + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= (len as usize).min(buf.len()) {
            let e = unsafe { buf.as_ptr().add(off).cast::<SYSTEM_CPU_SET_INFORMATION>().read_unaligned() };
            if e.Size == 0 {
                break;
            }
            off += e.Size as usize;
            let c = unsafe { e.Anonymous.CpuSet };
            if e.Type == CpuSetInformation && c.LogicalProcessorIndex < 64 {
                let index = u32::from(c.LogicalProcessorIndex);
                let l3 = caches.iter().find(|(group, mask, _)| *group == c.Group && mask >> index & 1 == 1).map_or(0, |&(_, _, size)| size);
                found.push((c.Group, c.NumaNodeIndex, Lp { index, core: c.CoreIndex, class: c.EfficiencyClass, llc: c.LastLevelCacheIndex, l3 }));
            }
        }
        let mut numbers: Vec<u16> = found.iter().map(|f| f.0).collect();
        numbers.sort_unstable();
        numbers.dedup();
        let groups: Vec<ProcessorGroup> = numbers
            .into_iter()
            .map(|number| {
                let mine = || found.iter().filter(move |f| f.0 == number);
                let nodes: Vec<(u8, u32)> = mine().map(|f| (f.1, f.2.index)).collect();
                ProcessorGroup { number, lps: mine().map(|f| f.2).collect(), nodes: node_masks(&nodes) }
            })
            .collect();
        for ProcessorGroup { number, lps, nodes } in &groups {
            let domains = domains(lps);
            log::info!(
                "CPU layout, processor group {number}: {} threads, {} last-level caches{}, best cores {:#x}, {} NUMA node(s) {nodes:#x?}",
                lps.len(),
                domains.len(),
                if hybrid(lps) { ", hybrid" } else if cache_domain(&domains).is_some() { ", one with extra cache" } else { "" },
                best_cores(lps).iter().fold(0, |m, c| m | c),
                nodes.len(),
            );
        }
        groups
    })
}

#[cfg(windows)]
fn each_relation(relation: LOGICAL_PROCESSOR_RELATIONSHIP, mut seen: impl FnMut(&[u8])) {
    let mut len = 0u32;
    let _ = unsafe { GetLogicalProcessorInformationEx(relation, None, &mut len) };
    let mut buf = vec![0u8; len as usize];
    if unsafe { GetLogicalProcessorInformationEx(relation, Some(buf.as_mut_ptr().cast()), &mut len) }.is_err() {
        return;
    }
    let body = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let size_at = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size);
    let mut rest = &buf[..(len as usize).min(buf.len())];
    while let Some(size) = rest.get(size_at..size_at + size_of::<u32>()) {
        let size = u32::from_ne_bytes([size[0], size[1], size[2], size[3]]) as usize;
        if size <= body || size > rest.len() {
            break;
        }
        seen(&rest[body..size]);
        rest = &rest[size..];
    }
}

#[cfg(windows)]
fn group_masks(record: &[u8], at: usize, count: u16) -> impl Iterator<Item = (u16, u64)> + '_ {
    record
        .get(at..)
        .unwrap_or_default()
        .as_chunks::<{ size_of::<GROUP_AFFINITY>() }>()
        .0
        .iter()
        .take(usize::from(count.max(1)))
        .map(|bytes| {
            let m = unsafe { bytes.as_ptr().cast::<GROUP_AFFINITY>().read_unaligned() };
            (m.Group, m.Mask as u64)
        })
}

#[cfg(windows)]
pub(super) fn l3_caches() -> Vec<(u16, u64, u32)> {
    let mut caches = Vec::new();
    each_relation(RelationCache, |record| {
        if record.len() < size_of::<CACHE_RELATIONSHIP>() {
            return;
        }
        let c = unsafe { record.as_ptr().cast::<CACHE_RELATIONSHIP>().read_unaligned() };
        if c.Level == 3 && c.Type == CacheUnified {
            let masks = group_masks(record, offset_of!(CACHE_RELATIONSHIP, Anonymous), c.GroupCount);
            caches.extend(masks.map(|(group, mask)| (group, mask, c.CacheSize)));
        }
    });
    caches
}

#[cfg(windows)]
pub(super) fn packages() -> Vec<Vec<(u16, u64)>> {
    let mut packages = Vec::new();
    each_relation(RelationProcessorPackage, |record| {
        if record.len() < size_of::<PROCESSOR_RELATIONSHIP>() {
            return;
        }
        let p = unsafe { record.as_ptr().cast::<PROCESSOR_RELATIONSHIP>().read_unaligned() };
        packages.push(group_masks(record, offset_of!(PROCESSOR_RELATIONSHIP, GroupMask), p.GroupCount).collect());
    });
    packages
}

pub fn efficiency_classes() -> Vec<u8> {
    let Some(t) = topology().as_ref().filter(|t| hybrid(t)) else { return Vec::new() };
    let mut classes = vec![0; t.iter().map(|l| l.index as usize + 1).max().unwrap_or(0)];
    for l in t {
        classes[l.index as usize] = l.class;
    }
    classes
}

pub(super) fn hybrid(lps: &[Lp]) -> bool {
    lps.iter().any(|l| l.class != lps[0].class)
}

fn core_masks<'a>(lps: impl Iterator<Item = &'a Lp>) -> Vec<u64> {
    let mut by_index: Vec<&Lp> = lps.collect();
    by_index.sort_by_key(|l| l.index);
    let mut cores: Vec<(u8, u64)> = Vec::new();
    for l in by_index {
        match cores.iter_mut().find(|c| c.0 == l.core) {
            Some(c) => c.1 |= 1 << l.index,
            None => cores.push((l.core, 1 << l.index)),
        }
    }
    cores.into_iter().map(|(_, m)| m).collect()
}

pub(super) fn domains(lps: &[Lp]) -> Vec<Domain> {
    let mut llcs: Vec<u8> = lps.iter().map(|l| l.llc).collect();
    llcs.sort_unstable();
    llcs.dedup();
    llcs.into_iter()
        .map(|llc| {
            let mine = || lps.iter().filter(move |l| l.llc == llc);
            Domain { l3: mine().map(|l| l.l3).max().unwrap_or(0), cores: core_masks(mine()) }
        })
        .collect()
}

pub(super) fn cache_domain(domains: &[Domain]) -> Option<usize> {
    let mut sizes: Vec<(u32, usize)> = domains.iter().enumerate().map(|(d, x)| (x.l3, d)).collect();
    sizes.sort_unstable_by_key(|s| std::cmp::Reverse(s.0));
    match sizes[..] {
        [(big, d), (next, _), ..] if next > 0 && u64::from(big) * 2 >= u64::from(next) * 3 => Some(d),
        _ => None,
    }
}

pub(super) fn best_cores(lps: &[Lp]) -> Vec<u64> {
    if hybrid(lps) {
        let top = lps.iter().map(|l| l.class).max().unwrap_or(0);
        return core_masks(lps.iter().filter(|l| l.class == top));
    }
    let mut domains = domains(lps);
    match cache_domain(&domains) {
        Some(d) => domains.swap_remove(d).cores,
        None => core_masks(lps.iter()),
    }
}
