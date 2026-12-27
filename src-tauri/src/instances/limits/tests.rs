#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};

#[cfg(windows)]
use windows::Win32::Foundation::E_INVALIDARG;
#[cfg(windows)]
use windows::Win32::System::Threading::{GetPriorityClass, GetProcessInformation, PROCESS_QUERY_INFORMATION};

use super::core_sharing::{balanced, hybrid_order, pin, reserve, share_on, spread_on};
use super::cpu_layout::{best_cores, cache_domain, domains};
use super::cpu_layout::{group_to_start_in, node_masks, processors_in};
#[cfg(windows)]
use super::cpu_layout::{l3_caches, packages, topology};
#[cfg(target_os = "linux")]
use super::linux::topology;
#[cfg(target_os = "macos")]
use super::mac::topology;
use super::planning::{FLOOR, effective, plan, shield_cap, throttle_cap};
use super::trimming::{FIRST_TRIM, TRIM_RETRY, grew, memory_line};
#[cfg(windows)]
use super::win32::{
    D3DKMTGetProcessSchedulingPriorityClass, GPU_ABOVE_NORMAL, GPU_BELOW_NORMAL, GPU_NORMAL, IO_LOW, IO_NORMAL,
    PROCESS_IO_PRIORITY, set_io_priority, trim,
};
use super::*;
#[cfg(windows)]
use crate::instances::process::NtQueryInformationProcess;
use crate::instances::process::start_time;
use crate::model::Settings;
#[cfg(windows)]
use windows::Win32::System::JobObjects::{JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JobObjectCpuRateControlInformation};
#[cfg(windows)]
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetProcessAffinityMask, NORMAL_PRIORITY_CLASS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION,
    ProcessPowerThrottling,
};

fn ping() -> (Child, u32, u64) {
    #[cfg(windows)]
    let child = {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        Command::new(std::path::Path::new(&root).join(r"System32\PING.EXE"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap()
    };
    #[cfg(not(windows))]
    let child = Command::new("/bin/sleep").arg("30").stdout(Stdio::null()).spawn().unwrap();
    let (pid, t0) = (child.id(), start_time(child.id()).unwrap());
    (child, pid, t0)
}

#[cfg(windows)]
#[test]
fn caps_and_frees_a_process() {
    let (mut child, pid, t0) = ping();
    let l = Limiter::new();
    let capped = Limits { cpu_cap: Some(15), eco: true, ..Limits::default() };
    l.apply("i", pid, t0, capped).unwrap();
    l.apply("i", pid, t0, Limits { cpu_cap: Some(50), ..Limits::default() }).unwrap();
    l.apply("i", pid, t0, Limits { affinity: Some(1), trim_every_min: Some(5), ..Limits::default() }).unwrap();
    assert_eq!(affinity(pid), 1);
    trim(pid, t0).unwrap();
    assert!(trim(pid, t0 - 10).is_err(), "a reused pid must not be trimmed");
    l.apply("i", pid, t0, Limits::default()).unwrap();
    assert_eq!(affinity(pid), system(), "back to every core");
    if system().count_ones() < 64 {
        assert!(set_affinity(pid, t0, Some(1 << 63)).is_err(), "only cores that don't exist");
    }
    assert!(l.apply("j", pid, t0 - 10, capped).is_err(), "a reused pid must not be limited");
    l.sync(&[]);
    assert!(l.applied.lock().unwrap().is_empty());
    l.apply("i", pid, t0, Limits { cpu_cap: Some(15), eco: true, affinity: Some(1), ..Limits::default() }).unwrap();
    l.release_all();
    assert_eq!(affinity(pid), system(), "every core again at exit");
    assert!(l.applied.lock().unwrap().is_empty());
    child.kill().unwrap();
    child.wait().unwrap();
}

#[cfg(windows)]
fn system() -> u64 {
    let (mut own, mut system) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(windows::Win32::System::Threading::GetCurrentProcess(), &mut own, &mut system) }
        .unwrap();
    system as u64
}

#[cfg(windows)]
fn affinity(pid: u32) -> u64 {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    let (mut own, mut system) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(*h, &mut own, &mut system) }.unwrap();
    own as u64
}

#[cfg(windows)]
fn throttling(pid: u32) -> Option<(u32, u32)> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    let mut s = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    match unsafe {
        GetProcessInformation(
            *h,
            ProcessPowerThrottling,
            (&raw mut s).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    } {
        Err(e) if e.code() == E_INVALIDARG => None,
        r => {
            r.unwrap();
            Some((s.ControlMask, s.StateMask))
        }
    }
}

#[cfg(windows)]
fn io_priority(h: HANDLE) -> u32 {
    let mut priority = u32::MAX;
    let st = unsafe {
        NtQueryInformationProcess(
            h,
            PROCESS_IO_PRIORITY,
            (&raw mut priority).cast(),
            size_of::<u32>() as u32,
            std::ptr::null_mut(),
        )
    };
    assert!(st >= 0, "{st:#x}");
    priority
}

#[cfg(windows)]
#[test]
fn disk_priority_goes_low_and_back_to_normal() {
    let own = unsafe { windows::Win32::System::Threading::GetCurrentProcess() };
    assert!(set_io_priority(own, IO_LOW) >= 0);
    assert_eq!(io_priority(own), IO_LOW);
    assert!(set_io_priority(own, IO_NORMAL) >= 0);
    assert_eq!(io_priority(own), IO_NORMAL);
}

#[cfg(windows)]
fn gpu_class(pid: u32) -> Option<i32> {
    let h = open(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    let mut class = -1;
    let st = unsafe { D3DKMTGetProcessSchedulingPriorityClass(*h, &mut class) };
    (st >= 0).then_some(class)
}

#[cfg(windows)]
#[test]
fn efficiency_mode_holds_and_goes_back_to_the_system() {
    let (mut child, pid, t0) = ping();
    set_tier(pid, t0, Tier::Eco).unwrap();
    let both = PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
    if let Some(masks) = throttling(pid) {
        assert_eq!(masks, (both, both));
    }
    assert!(matches!(gpu_class(pid), None | Some(GPU_BELOW_NORMAL)));
    let io = || io_priority(*open(pid, PROCESS_QUERY_INFORMATION).unwrap());
    assert_eq!(io(), IO_LOW);
    set_tier(pid, t0, Tier::Normal).unwrap();
    if let Some(masks) = throttling(pid) {
        assert_eq!(masks, (0, 0));
    }
    assert!(matches!(gpu_class(pid), None | Some(GPU_NORMAL)));
    assert_eq!(io(), IO_NORMAL);
    child.kill().unwrap();
    child.wait().unwrap();
}

#[cfg(windows)]
#[test]
fn boost_raises_a_client_and_a_restart_puts_it_back() {
    let (mut child, pid, t0) = ping();
    let l = Limiter::new();
    let priority = || unsafe { GetPriorityClass(*open(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap()) };
    let io = || io_priority(*open(pid, PROCESS_QUERY_INFORMATION).unwrap());
    l.apply("i", pid, t0, Limits { eco: true, ..Limits::default() }).unwrap();
    l.apply("i", pid, t0, Limits { boost: true, ..Limits::default() }).unwrap();
    assert_eq!(l.in_force(), [("i".to_owned(), Limits { boost: true, ..Limits::default() })]);
    assert_eq!(priority(), ABOVE_NORMAL_PRIORITY_CLASS.0);
    if let Some(masks) = throttling(pid) {
        assert_eq!(masks, (PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0));
    }
    assert!(matches!(gpu_class(pid), None | Some(GPU_ABOVE_NORMAL)));
    assert_eq!(io(), IO_NORMAL);
    l.apply("i", pid, t0, Limits { eco: true, ..Limits::default() }).unwrap();
    assert_eq!(priority(), BELOW_NORMAL_PRIORITY_CLASS.0, "straight to efficiency mode");
    l.apply("i", pid, t0, Limits { boost: true, ..Limits::default() }).unwrap();
    reset_followed(pid, t0);
    assert_eq!(priority(), NORMAL_PRIORITY_CLASS.0);
    if let Some(masks) = throttling(pid) {
        assert_eq!(masks, (0, 0));
    }
    child.kill().unwrap();
    child.wait().unwrap();
}

#[cfg(windows)]
#[test]
fn a_followed_client_gets_its_efficiency_mode_and_cores_back() {
    let (mut child, pid, t0) = ping();
    Limiter::new().apply("i", pid, t0, Limits { eco: true, affinity: Some(1), ..Limits::default() }).unwrap();
    reset_followed(pid, t0);
    if let Some(masks) = throttling(pid) {
        assert_eq!(masks, (0, 0));
    }
    assert_eq!(affinity(pid), system());
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_client_back_from_the_front_keeps_its_trim_schedule() {
    let now = Instant::now();
    assert_eq!(next_trim(now, None, Some(15)), now + FIRST_TRIM, "never trimmed");
    let an_hour_ago = now.checked_sub(Duration::from_secs(3600)).unwrap();
    assert_eq!(next_trim(now, Some(an_hour_ago), Some(15)), now + FIRST_TRIM, "overdue, but it settles first");
    assert_eq!(next_trim(now, Some(now), Some(15)), now + Duration::from_secs(15 * 60), "trimmed just now");
    assert_eq!(next_trim(now, Some(now), None), now + FIRST_TRIM);
}

#[test]
fn one_trim_per_sync_and_the_first_after_settling() {
    let l = Limiter::new();
    let every = |m| Limits { trim_every_min: Some(m), ..Limits::default() };
    let now = Instant::now();
    {
        let mut map = l.applied.lock().unwrap();
        for (id, pid, limits) in
            [("a", 1, every(15)), ("b", 2, every(15)), ("off", 3, every(0)), ("none", 4, Limits::default())]
        {
            map.insert(id.to_owned(), Applied { limits, next_trim: now, ..Applied::new(pid, 1) });
        }
    }
    let first = l.due_trim(now).unwrap().0;
    let second = l.due_trim(now).unwrap().0;
    assert!(first != second && first <= 2 && second <= 2, "one each, one a call");
    assert_eq!(l.due_trim(now), None, "not again until its interval has passed");
    assert!(l.due_trim(now + Duration::from_secs(15 * 60)).is_some());

    let (mut child, pid, t0) = ping();
    let l = Limiter::new();
    l.apply("i", pid, t0, every(1)).unwrap();
    let now = Instant::now();
    assert_eq!(l.due_trim(now), None);
    assert_eq!(l.due_trim(now + FIRST_TRIM), Some((pid, t0)));
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn memory_growth_trims_between_the_scheduled_ones() {
    const MB: u64 = 1024 * 1024;
    assert!(!grew(300 * MB, 200 * MB), "under 150 MB");
    assert!(grew(351 * MB, 200 * MB));
    assert!(!grew(1200 * MB, 1000 * MB), "under a quarter");
    assert!(grew(1251 * MB, 1000 * MB));

    let l = Limiter::new();
    let start = Instant::now();
    let every = Limits { trim_every_min: Some(15), ..Limits::default() };
    l.applied.lock().unwrap().insert(
        "a".to_owned(),
        Applied { limits: every, next_trim: start + Duration::from_secs(3600), ..Applied::new(1, 1) },
    );
    let at = |s: u64| start + Duration::from_secs(s);
    let busy = |_: &str, _: u32| false;
    let grown = |s: u64, mb: u64| l.grown_trim(at(s), busy, |_, _| Some(mb * MB));
    let settle = |s: u64, mb: u64| {
        assert_eq!(grown(s, mb), None);
        assert_eq!(grown(s + 60, mb), None);
        assert_eq!(l.applied.lock().unwrap()["a"].baseline, Some(mb * MB));
    };

    assert_eq!(grown(0, 900), None, "never trimmed yet: the schedule goes first");
    l.applied.lock().unwrap().get_mut("a").unwrap().trimmed(at(0), 15);
    assert_eq!(l.grown_trim(at(30), busy, |_, _| panic!("read while it gets its memory back")), None);

    for (s, mb) in [(60, 100), (70, 200), (80, 300), (90, 400), (100, 500), (110, 600), (120, 700)] {
        assert_eq!(grown(s, mb), None);
    }
    assert_eq!(l.applied.lock().unwrap()["a"].baseline, None);

    settle(130, 700);
    assert_eq!(l.grown_trim(at(195), busy, |_, _| panic!("read before the next look")), None);
    assert_eq!(grown(200, 850), None, "under a quarter");
    assert_eq!(grown(210, 850), None);
    assert_eq!(grown(220, 50), None);
    assert_eq!(l.applied.lock().unwrap()["a"].baseline, None);
    assert_eq!(grown(230, 900), None, "not growth");

    settle(240, 700);
    assert_eq!(grown(310, 1000), Some((1, 1)), "grown, 2 min after the last");
    assert_eq!(l.applied.lock().unwrap()["a"].gap, Duration::from_secs(240));

    settle(370, 700);
    assert_eq!(grown(440, 1000), None, "4 min, not 2");
    assert!(l.applied.lock().unwrap()["a"].regrew);
    assert_eq!(grown(550, 1000), Some((1, 1)));
    assert_eq!(l.applied.lock().unwrap()["a"].gap, Duration::from_secs(480));
    assert_eq!(l.applied.lock().unwrap()["a"].next_trim, at(550 + 15 * 60), "the schedule starts over");
    assert!(!l.applied.lock().unwrap()["a"].regrew);

    settle(610, 700);
    assert_eq!(grown(680, 1000), None);
    assert_eq!(l.due_trim(at(1450)), Some((1, 1)));
    assert_eq!(l.applied.lock().unwrap()["a"].gap, Duration::from_secs(480));
    assert_eq!(l.due_trim(at(2350)), Some((1, 1)));
    assert_eq!(l.applied.lock().unwrap()["a"].gap, TRIM_GAP);

    settle(2410, 700);
    assert_eq!(l.grown_trim(at(2480), |_, _| true, |_, _| panic!("free")), None);
    assert_eq!(l.applied.lock().unwrap()["a"].baseline, None);
    assert_eq!(l.grown_trim(at(2490), busy, |_, _| panic!("settling after the front")), None);

    l.applied.lock().unwrap().get_mut("a").unwrap().limits.trim_every_min = None;
    assert_eq!(l.grown_trim(at(9000), busy, |_, _| panic!("no trim set")), None);
}

#[cfg(windows)]
#[test]
fn a_refused_cap_keeps_the_other_limits_and_the_pin() {
    let (mut child, pid, t0) = ping();
    let l = Limiter::new();
    let bad = Limits { cpu_cap: Some(0), affinity: Some(1), trim_every_min: Some(5), eco: true, boost: false };
    assert!(l.apply("i", pid, t0, bad).is_err());
    assert_eq!(l.uncapped(), ["i"]);
    assert_eq!(affinity(pid), 1, "cores set all the same");
    {
        let map = l.applied.lock().unwrap();
        let a = &map["i"];
        assert!(a.limits.eco && a.limits.cpu_cap.is_none() && a.limits.trim_every_min == Some(5));
    }
    l.apply("i", pid, t0, Limits { cpu_cap: None, ..bad }).unwrap();
    assert!(l.uncapped().is_empty());
    assert!(l.apply("i", pid, t0, bad).is_err());
    l.apply("i", pid, t0, Limits { cpu_cap: Some(50), ..bad }).unwrap();
    assert!(l.uncapped().is_empty());
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn affinity_masks_are_clamped() {
    assert_eq!(clamp_affinity(0b1111, 0b0011), Some(0b0011));
    assert_eq!(clamp_affinity(0b1100, 0b0011), None, "no such core");
    assert_eq!(clamp_affinity(0, u64::MAX), None);
    assert_eq!(clamp_affinity(u64::MAX, u64::MAX), Some(u64::MAX));
}

#[test]
fn hybrid_spread_fills_e_cores_first() {
    let p = (0..12).map(|i| Lp { index: i, core: (i / 2 * 2) as u8, class: 1, llc: 0, l3: 0 });
    let e = (12..20).map(|i| Lp { index: i, core: i as u8, class: 0, llc: 0, l3: 0 });
    let lps: Vec<Lp> = p.chain(e).collect();
    let (order, e_count) = hybrid_order(&lps);
    assert_eq!(e_count, 8);
    assert_eq!(order, [12, 13, 14, 15, 16, 17, 18, 19, 0, 2, 4, 6, 8, 10, 1, 3, 5, 7, 9, 11]);

    let four: Vec<u64> = (0..4).map(|i| spread_on(i, 4, &order, e_count).unwrap()).collect();
    assert!(four.iter().all(|m| m.count_ones() == 2 && m & 0xFFF == 0), "E-cores only, two each");
    assert_eq!(four.iter().fold(0, |m, s| m | s), 0xFF << 12);
    assert_eq!(spread_on(0, 2, &order, e_count), Some(0b0101_0101 << 12), "two clients share all E-cores");

    let ten: Vec<u64> = (0..10).map(|i| spread_on(i, 10, &order, e_count).unwrap()).collect();
    assert_eq!(ten.iter().fold(0, |m, s| m | s), 0xF_FFFF);
    assert_eq!(ten.iter().map(|s| s.count_ones()).sum::<u32>(), 20, "no core twice");
    assert_eq!(ten[0], 1 << 12 | 1 << 4, "an E-core, then a P-core's first thread");
    assert_eq!(spread_on(0, 11, &order, e_count), None);
}

const MB: u32 = 1024 * 1024;

fn amd(cores: u32, l3: &[u32]) -> Vec<Lp> {
    let per = 2 * cores / l3.len() as u32;
    (0..2 * cores)
        .map(|i| Lp {
            index: i,
            core: (i / 2 * 2) as u8,
            class: 0,
            llc: (i / per * per) as u8,
            l3: l3[(i / per) as usize],
        })
        .collect()
}

fn whole_cores(from: u32, count: u32) -> Vec<u64> {
    (from..from + count).map(|c| 0b11 << (2 * c)).collect()
}

fn inside_one(mask: u64, domains: &[u64]) -> bool {
    domains.iter().any(|d| mask & !d == 0)
}

#[test]
fn intel_hybrid_keeps_its_spread_and_names_p_cores_best() {
    let p = (0..16).map(|i| Lp { index: i, core: (i / 2 * 2) as u8, class: 1, llc: 0, l3: 36 * MB });
    let e = (16..32).map(|i| Lp { index: i, core: i as u8, class: 0, llc: 0, l3: 36 * MB });
    let mut lps: Vec<Lp> = p.chain(e).collect();
    assert_eq!(best_cores(&lps), whole_cores(0, 8));
    let (order, e_count) = hybrid_order(&lps);
    let before: Vec<Option<u64>> =
        (2..=17).flat_map(|n| (0..n).map(move |i| (i, n))).map(|(i, n)| spread_on(i, n, &order, e_count)).collect();
    let now = |lps: &[Lp]| {
        (2..=17).flat_map(|n| (0..n).map(move |i| (i, n))).map(|(i, n)| share_on(i, n, lps)).collect::<Vec<_>>()
    };
    assert_eq!(now(&lps), before);
    for l in lps.iter_mut().filter(|l| l.class == 0) {
        l.llc = 16;
    }
    assert_eq!(now(&lps), before, "an E-core island with its own cache changes nothing");
}

#[test]
fn dual_ccd_x3d_keeps_clients_inside_one_ccd_and_names_the_cache_ccd_best() {
    let lps = amd(16, &[96 * MB, 32 * MB]);
    let (cache, plain) = (0xFFFF, 0xFFFF_0000);
    assert_eq!(cache_domain(&domains(&lps)), Some(0));
    assert_eq!(best_cores(&lps), whole_cores(0, 8));
    assert_eq!(share_on(0, 2, &lps), Some(plain), "the first client goes to the plain CCD");
    assert_eq!(share_on(1, 2, &lps), Some(cache));
    let three: Vec<u64> = (0..3).map(|i| share_on(i, 3, &lps).unwrap()).collect();
    assert_eq!(three, [0xFF << 16, cache, 0xFF << 24], "two of three on the plain CCD, whole cores");
    for n in 2..=16 {
        let all: Vec<u64> = (0..n).map(|i| share_on(i, n, &lps).unwrap()).collect();
        assert!(all.iter().all(|&m| m != 0 && inside_one(m, &[cache, plain])), "{n} clients never straddle");
        assert_eq!(all.iter().map(|m| m.count_ones()).sum::<u32>(), 32, "{n} clients use every thread once");
        assert!(all.iter().all(|m| m.count_ones() % 2 == 0), "{n} clients get whole cores");
    }
    assert_eq!(share_on(0, 17, &lps), None);
}

#[test]
fn dual_ccd_without_extra_cache_splits_by_ccd_and_has_no_cache_ccd() {
    let lps = amd(16, &[32 * MB, 32 * MB]);
    assert_eq!(cache_domain(&domains(&lps)), None);
    assert_eq!(best_cores(&lps), whole_cores(0, 16));
    assert_eq!((share_on(0, 2, &lps), share_on(1, 2, &lps)), (Some(0xFFFF), Some(0xFFFF_0000)));
    let four: Vec<u64> = (0..4).map(|i| share_on(i, 4, &lps).unwrap()).collect();
    assert_eq!(four, [0xFF, 0xFF << 16, 0xFF00, 0xFF << 24]);
    let six: Vec<u64> = (0..6).map(|i| share_on(i, 6, &lps).unwrap()).collect();
    assert!(six.iter().all(|&m| inside_one(m, &[0xFFFF, 0xFFFF_0000])));
    assert_eq!(six.iter().fold(0, |m, s| m | s), u64::from(u32::MAX));
}

#[test]
fn single_ccd_keeps_the_round_robin_and_names_the_first_cores_best() {
    let lps = amd(8, &[96 * MB]);
    assert_eq!(cache_domain(&domains(&lps)), None);
    assert_eq!(best_cores(&lps), whole_cores(0, 8));
    for n in 2..=9 {
        assert!((0..n).all(|i| share_on(i, n, &lps) == spread(i, n, 16)));
    }
}

#[test]
fn a_cache_ccd_needs_to_be_clearly_bigger() {
    let sized = |l3: &[u32]| domains(&amd(16, l3));
    assert_eq!(cache_domain(&sized(&[32 * MB, 96 * MB])), Some(1));
    assert_eq!(cache_domain(&sized(&[32 * MB, 40 * MB])), None);
    assert_eq!(cache_domain(&sized(&[96 * MB, 0])), None, "an unknown size names nothing");
    assert_eq!(cache_domain(&sized(&[96 * MB, 96 * MB])), None);
}

fn xeon(threads: u32, nodes: u32) -> ProcessorGroup {
    let per = threads / nodes;
    let lps = (0..threads)
        .map(|i| Lp { index: i, core: (i / 2 * 2) as u8, class: 0, llc: (i / per * per) as u8, l3: 25 * MB })
        .collect();
    ProcessorGroup {
        number: 0,
        lps,
        nodes: node_masks(&(0..threads).map(|i| ((i / per) as u8, i)).collect::<Vec<_>>()),
    }
}

fn machine<'a>(groups: &'a [ProcessorGroup], homes: &[(u32, usize)]) -> Machine<'a> {
    Machine { group_of: homes.iter().copied().collect(), ..Machine::of(groups, &[], 0) }
}

fn masks(clients: &[(String, u32, u64, Limits)], machine: Machine<'_>, main: &MainFirst) -> Vec<Option<u64>> {
    masks_keeping(clients, machine, main, &mut Vec::new())
}

fn masks_keeping(
    clients: &[(String, u32, u64, Limits)],
    machine: Machine<'_>,
    main: &MainFirst,
    kept: &mut KeptNodes,
) -> Vec<Option<u64>> {
    let v = Settings { auto_spread: true, ..Settings::default() };
    plan(
        clients,
        &v,
        None,
        machine.keeping_nodes(clients, &main.mains, kept),
        &[],
        &[],
        &[],
        &HashMap::new(),
        false,
        main,
    )
    .into_iter()
    .map(|p| p.3.affinity)
    .collect()
}

fn fleet(n: u32) -> Vec<(String, u32, u64, Limits)> {
    (0..n).map(|i| c(&format!("c{i}"), i + 1)).collect()
}

#[test]
fn two_cpus_in_one_group_keep_every_client_on_one_of_them() {
    let pc = [xeon(40, 2)];
    assert_eq!(pc[0].nodes, [0xF_FFFF, 0xF_FFFF << 20]);
    for n in [2, 7, 20, 21, 50] {
        let all: Vec<u64> = masks(&fleet(n), machine(&pc, &[]), &MainFirst::default()).into_iter().flatten().collect();
        assert_eq!(all.len(), n as usize, "{n} clients all get cores");
        assert!(all.iter().all(|&m| m != 0 && inside_one(m, &pc[0].nodes)), "{n} clients never straddle two CPUs");
        let first = all.iter().filter(|&&m| m & pc[0].nodes[0] != 0).count();
        assert!(first.abs_diff(n as usize - first) <= 1, "{n} clients are balanced");
    }
    let crowded = masks(&fleet(22), machine(&pc, &[]), &MainFirst::default());
    assert!(crowded.iter().all(|m| pc[0].nodes.contains(&m.unwrap())), "too few cores for a share: a whole CPU each");
    assert_eq!(
        masks(&fleet(21), machine(&[xeon(40, 1)], &[]), &MainFirst::default()),
        [None; 21],
        "one CPU: left as it was"
    );
}

#[test]
fn a_client_stays_on_its_cpu_when_another_closes() {
    let pc = [xeon(40, 2)];
    for n in [10, 21, 24] {
        let mut kept = KeptNodes::new();
        let mut on = |clients: &[(String, u32, u64, Limits)]| -> Vec<usize> {
            let got = masks_keeping(clients, machine(&pc, &[]), &MainFirst::default(), &mut kept);
            got.into_iter()
                .map(|m| pc[0].nodes.iter().position(|node| m.unwrap() & !node == 0).expect("one CPU"))
                .collect()
        };
        let mut clients = fleet(n);
        let before = on(&clients);
        clients.remove(0);
        assert_eq!(on(&clients), before[1..], "nobody else of {n} moves");
        clients.push(c("again", 99));
        assert_eq!(*on(&clients).last().unwrap(), before[0], "the one that comes back fills the gap");
    }
}

#[test]
fn the_mains_best_cores_stay_free_on_two_cpus_and_the_other_cpu_takes_more_alts() {
    let pc = [xeon(40, 2)];
    let best = reserve(&pc[0].lps).unwrap();
    assert_eq!(best & !pc[0].nodes[0], 0);
    let main = MainFirst { mains: vec!["c0".to_owned()], ..MainFirst::default() };
    for alts in [1, 6, 15] {
        let got = masks(&fleet(alts + 1), machine(&pc, &[]), &main);
        assert_eq!(got[0], None);
        assert!(
            got[1..].iter().all(|m| m.unwrap() != 0 && m.unwrap() & best == 0 && inside_one(m.unwrap(), &pc[0].nodes)),
            "{alts} alts"
        );
    }
    let got = masks(&fleet(16), machine(&pc, &[]), &main);
    assert_eq!(got[1..].iter().filter(|m| m.unwrap() & pc[0].nodes[1] != 0).count(), 10);
}

#[test]
fn clients_are_moved_only_to_even_out_two_cpus() {
    assert_eq!(balanced(&[None; 3], &[8, 4]), [0, 0, 1], "the bigger one takes more");
    assert_eq!(balanced(&[Some(1), Some(1), None], &[20, 20]), [1, 1, 0]);
    assert_eq!(balanced(&[Some(1), Some(1), Some(0)], &[20, 20]), [1, 1, 0]);
    assert_eq!(balanced(&[Some(1); 4], &[20, 20]), [1, 1, 0, 0], "the newest move");
}

#[test]
fn each_processor_group_shares_its_own_cores() {
    let pc = [xeon(64, 1), xeon(16, 1)];
    let homes = [(1, 0), (2, 1), (3, 0), (4, 1), (5, 1)];
    let six = fleet(6);
    let got = masks(&six, machine(&pc, &homes), &MainFirst::default());
    assert_eq!(
        (got[0].unwrap() | got[2].unwrap(), got[0].unwrap() & got[2].unwrap()),
        (u64::MAX, 0),
        "two share the big group"
    );
    let small: Vec<u64> = [1, 3, 4].map(|k| got[k].unwrap()).to_vec();
    assert_eq!(
        (small.iter().fold(0, |m, s| m | s), small.iter().map(|m| m.count_ones()).sum::<u32>()),
        (0xFFFF, 16),
        "three share the small one"
    );
    assert_eq!(got[5], None, "its group is unknown");
    assert_eq!(
        masks(&six[..2], machine(&pc, &homes), &MainFirst::default()),
        [None, None],
        "one in each group: nothing to share"
    );

    let mut picked = fleet(3);
    picked[0].3.affinity = Some(0b1);
    let got = masks(&picked, machine(&pc, &[(1, 1), (2, 1), (3, 1)]), &MainFirst::default());
    assert_eq!(got[0], Some(0b1), "picked by hand");
    assert_eq!(got[1..], masks(&fleet(3), machine(&pc, &[(1, 1), (2, 1), (3, 1)]), &MainFirst::default())[1..]);
}

#[test]
fn the_best_cores_are_kept_only_in_the_mains_group() {
    let pc = [xeon(40, 1), xeon(40, 1)];
    let clients = [c("main", 1), c("a", 2), c("b", 3), c("d", 4), c("e", 5)];
    let main = MainFirst { mains: vec!["main".to_owned()], ..MainFirst::default() };
    let got = masks(&clients, machine(&pc, &[(1, 0), (2, 0), (3, 1), (4, 1)]), &main);
    let best = reserve(&pc[0].lps).unwrap();
    assert_eq!((got[0], got[1]), (None, Some(((1 << 40) - 1) & !best)));
    assert_eq!(got[2].unwrap() | got[3].unwrap(), (1 << 40) - 1);
    assert_eq!(got[4], None);
}

fn plans(
    clients: &[(String, u32, u64, Limits)],
    v: &Settings,
    front: Option<u32>,
    machine: Machine<'_>,
    main: &MainFirst,
) -> Vec<Limits> {
    let machine = machine.keeping_nodes(clients, &main.mains, &mut Vec::new());
    plan(clients, v, front, machine, &[], &[], &[], &HashMap::new(), false, main).into_iter().map(|p| p.3).collect()
}

const FIRST_CPU: u64 = 0xF_FFFF;
const SECOND_CPU: u64 = FIRST_CPU << 20;

fn two_xeons() -> ([ProcessorGroup; 1], Vec<Processor>) {
    let groups = [xeon(40, 2)];
    let cpus = processors_in(&[vec![(0, SECOND_CPU)], vec![(0, FIRST_CPU)]], &groups);
    (groups, cpus)
}

#[test]
fn processors_are_read_from_the_packages() {
    let (_, cpus) = two_xeons();
    let seen: Vec<_> = cpus.iter().map(|c| (c.parts[0].lps.len(), c.parts[0].nodes.clone())).collect();
    assert_eq!(seen, [(20, vec![FIRST_CPU]), (20, vec![SECOND_CPU])], "CPU 1 is the one with the first threads");

    let groups = [xeon(64, 1), ProcessorGroup { number: 1, ..xeon(32, 1) }];
    assert!(processors_in(&[vec![(0, u64::MAX), (1, 0xFFFF_FFFF)]], &groups).is_empty(), "one big CPU in two groups");
    let cpus = processors_in(&[vec![(0, u64::MAX), (1, 0xFFFF)], vec![(1, 0xFFFF_0000)]], &groups);
    let parts: Vec<Vec<_>> = cpus.iter().map(|c| c.parts.iter().map(|p| (p.number, p.lps.len())).collect()).collect();
    assert_eq!(parts, [vec![(0, 64), (1, 16)], vec![(1, 16)]]);
    assert!(processors_in(&[vec![(0, 0xF)], vec![(7, 0xF)]], &groups).is_empty(), "a group nobody listed");
    let one_core_sockets: Vec<_> = (0..8).map(|i| vec![(0, 1 << i)]).collect();
    assert!(processors_in(&one_core_sockets, &[xeon(8, 1)]).is_empty(), "how a virtual PC names its cores");
}

#[test]
fn a_picked_cpu_holds_every_client() {
    let (groups, cpus) = two_xeons();
    let main = MainFirst { mains: vec!["c0".to_owned()], ..MainFirst::default() };
    for (picked, cpu) in [(1, FIRST_CPU), (2, SECOND_CPU)] {
        for auto_spread in [false, true] {
            for n in [1, 2, 6, 30] {
                let v = Settings { auto_spread, ..Settings::default() };
                for main in [&main, &MainFirst::default()] {
                    let got = plans(&fleet(n), &v, Some(2), Machine::of(&groups, &cpus, picked), main);
                    assert!(
                        got.iter().all(|l| l.affinity.is_some_and(|m| m != 0 && m & !cpu == 0)),
                        "CPU {picked}, {n} clients, spread {auto_spread}: {got:x?}"
                    );
                    if n > 1 {
                        assert_eq!(got[1].affinity, Some(cpu), "the client in front gets the whole CPU");
                    }
                }
            }
        }
    }
    let mut by_hand = fleet(2);
    by_hand[0].3.affinity = Some(0b1);
    let got = plans(&by_hand, &Settings::default(), None, Machine::of(&groups, &cpus, 2), &MainFirst::default());
    assert_eq!((got[0].affinity, got[1].affinity), (Some(0b1), Some(SECOND_CPU)), "cores picked by hand win");
}

#[test]
fn a_client_without_its_cap_stays_on_the_picked_cpu() {
    let (groups, cpus) = two_xeons();
    let v = Settings { auto_spread: true, ..Settings::default() };
    let clients = fleet(30);
    let uncapped: Vec<String> = clients.iter().map(|c| c.0.clone()).collect();
    let machine = Machine::of(&groups, &cpus, 2);
    let none = MainFirst::default();
    for p in plan(&clients, &v, None, machine, &[], &[], &uncapped, &HashMap::new(), false, &none) {
        let m = p.3.affinity.unwrap();
        assert!(m != 0 && m & !SECOND_CPU == 0, "{m:#x}");
    }
}

#[test]
fn automatic_keeps_each_client_on_one_cpu_without_spreading_cores() {
    let (groups, cpus) = two_xeons();
    let v = Settings::default();
    let on = |n, picked, cpus| -> Vec<Option<u64>> {
        plans(&fleet(n), &v, None, Machine::of(&groups, cpus, picked), &MainFirst::default())
            .iter()
            .map(|l| l.affinity)
            .collect()
    };
    let balanced = [Some(FIRST_CPU), Some(SECOND_CPU), Some(FIRST_CPU), Some(SECOND_CPU)];
    assert_eq!(on(4, 0, &cpus), balanced);
    assert_eq!(on(4, 9, &cpus), balanced, "a CPU that is gone counts as Automatic");
    assert_eq!(on(1, 0, &cpus), [None], "alone, it may use both");
    assert_eq!(on(4, 0, &[]), [None; 4], "one CPU with two nodes is left as it was");
}

#[test]
fn a_new_pick_moves_the_clients() {
    let (groups, cpus) = two_xeons();
    let clients = fleet(4);
    let mut kept = KeptNodes::new();
    let mut nodes = |picked| {
        let machine = Machine::of(&groups, &cpus, picked).keeping_nodes(&clients, &[], &mut kept);
        let v = Settings::default();
        plan(&clients, &v, None, machine, &[], &[], &[], &HashMap::new(), false, &MainFirst::default())
            .into_iter()
            .map(|p| p.3.affinity.unwrap())
            .collect::<Vec<_>>()
    };
    let spread = nodes(0);
    assert_eq!(nodes(2), [SECOND_CPU; 4]);
    assert_eq!(nodes(1), [FIRST_CPU; 4]);
    assert_eq!(nodes(0), spread);
}

#[test]
fn caps_fit_the_picked_cpu() {
    let (groups, cpus) = two_xeons();
    let v = Settings { fair_cap: true, ..Settings::default() };
    let cap = |picked| {
        plans(&fleet(5), &v, None, Machine::of(&groups, &cpus, picked), &MainFirst::default())[0].cpu_cap.unwrap()
    };
    assert_eq!((cap(0), cap(1)), (15, 7), "five clients share half the PC");
}

#[test]
fn a_new_client_starts_in_the_emptiest_group_and_away_from_the_main() {
    let groups = [xeon(64, 1), ProcessorGroup { number: 1, ..xeon(64, 1) }];
    let cpus = processors_in(&[vec![(0, u64::MAX)], vec![(1, u64::MAX)]], &groups);
    let next = |picked, homes: &[(u32, u16)], mains: &[u32]| {
        group_to_start_in(&groups, &cpus, picked, &homes.iter().copied().collect(), mains).unwrap().0
    };
    assert_eq!(next(0, &[], &[]), 0);
    assert_eq!(next(0, &[(1, 0)], &[]), 1);
    assert_eq!(next(0, &[(1, 0), (2, 1)], &[1]), 1, "a tie goes away from the main");
    assert_eq!(next(0, &[(1, 0), (2, 1), (3, 1)], &[1]), 0);
    assert_eq!(next(2, &[(1, 1), (2, 1)], &[]), 1, "the picked CPU, however full");
    assert_eq!(next(3, &[(1, 0)], &[]), 1, "a CPU that is gone counts as Automatic");
}

#[test]
fn clients_in_a_group_the_picked_cpu_lacks_are_left_there() {
    let groups = [xeon(64, 1), ProcessorGroup { number: 1, ..xeon(64, 1) }];
    let cpus = processors_in(&[vec![(0, u64::MAX)], vec![(1, u64::MAX)]], &groups);
    let machine = Machine { group_of: HashMap::from([(1, 0), (2, 1)]), ..Machine::of(&groups, &cpus, 2) };
    let got = plans(&fleet(2), &Settings::default(), None, machine, &MainFirst::default());
    assert_eq!((got[0].affinity, got[1].affinity), (None, Some(u64::MAX)));
}

#[cfg(windows)]
#[test]
fn the_packages_cover_every_thread() {
    let threads: u32 = packages().iter().flatten().map(|(_, mask)| mask.count_ones()).sum();
    assert!(threads as usize >= std::thread::available_parallelism().map_or(1, |n| n.get()));
}

#[test]
fn the_cpu_topology_reads() {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    assert!(topology().as_ref().is_none_or(|t| t.len() <= n));
    assert!(efficiency_classes().len() <= 64);
    #[cfg(windows)]
    assert!(l3_caches().iter().all(|&(_, mask, size)| mask != 0 && size > 0));
}

#[test]
fn auto_spread_shares_cores_round_robin() {
    assert_eq!(spread(0, 2, 8), Some(0b0101_0101));
    assert_eq!(spread(1, 2, 8), Some(0b1010_1010));
    assert_eq!(spread(0, 3, 6), Some(0b00_1001));
    assert_eq!((spread(2, 3, 4), spread(0, 3, 5), spread(4, 6, 4), spread(0, u32::MAX, 8)), (None, None, None, None));
    assert_eq!(spread(1, 32, 200), Some(0b10 | 1 << 33), "at most 64 cores");
    assert_eq!(spread(1, 33, 200), None);
    let all: Vec<u64> = (0..3).map(|i| spread(i, 3, 12).unwrap()).collect();
    assert_eq!(all.iter().fold(0, |m, s| m | s), 0xFFF);
    assert_eq!(all.iter().map(|s| s.count_ones()).sum::<u32>(), 12);
    assert_eq!(pin(2, 3, 4), 0b0100);
    assert_eq!(pin(0, 3, 4), 0b1001);
    assert_eq!((pin(0, 6, 4), pin(4, 6, 4), pin(5, 6, 4)), (1, 1, 2));
    assert_eq!(pin(63, 100, 200), 1 << 63, "at most 64 cores");
}

#[test]
fn the_summary_says_what_was_done_to_a_client_and_when() {
    let now = Instant::now() + Duration::from_secs(1000);
    assert_eq!(
        summary(None, false, true, now),
        "CPU cap none, efficiency mode off, boost off, cores all, trim every off; limits last set never, last trimmed never; in a job from before a RoALT restart: false; in front or played: true"
    );
    let mut a = Applied::new(7, 9);
    a.limits = Limits { cpu_cap: Some(25), eco: true, affinity: Some(0xF), trim_every_min: Some(10), boost: false };
    (a.changed, a.trimmed_at) = (Some(now - Duration::from_secs(312)), Some(now - Duration::from_secs(4)));
    assert_eq!(
        summary(Some(&a), true, false, now),
        "CPU cap 25 %, efficiency mode on, boost off, cores 0xf, trim every 10 min; limits last set 312 s before, last trimmed 4 s before; in a job from before a RoALT restart: true; in front or played: false"
    );
}

#[test]
fn a_client_sync_forgets_is_summed_up_once_while_the_tracker_waits_to_give_it_up() {
    let l = Limiter::new();
    let mut a = Applied::new(7, 9);
    a.limits.cpu_cap = Some(40);
    l.applied.lock().unwrap().insert("i".into(), a);
    l.mark_old_job(7);
    assert!(
        l.at_end("i", 7).starts_with("CPU cap 40 %") && l.at_end("i", 7).contains("restart: true"),
        "still running"
    );
    for _ in 0..3 {
        l.sync(&[]);
    }
    assert!(l.applied.lock().unwrap().is_empty() && l.old_jobs.lock().unwrap().is_empty());
    let end = l.at_end("i", 7);
    assert!(end.starts_with("CPU cap 40 %") && end.contains("restart: true"), "{end}");
    assert!(l.at_end("i", 7).starts_with("CPU cap none"), "taken once");
    l.gone.lock().unwrap().insert("j".into(), (Instant::now() - GONE_FOR, "old".into()));
    l.sync(&[]);
    assert!(l.gone.lock().unwrap().is_empty());
}

#[test]
fn a_failed_trim_comes_again_soon() {
    let limiter = Limiter::new();
    let mut a = Applied::new(7, 9);
    a.limits.trim_every_min = Some(60);
    let now = Instant::now();
    a.next_trim = now;
    limiter.applied.lock().unwrap().insert("i".into(), a);
    assert_eq!(limiter.due_trim(now), Some((7, 9)));
    assert_eq!(limiter.due_trim(now + TRIM_RETRY), None, "the next is an interval away");
    limiter.trim_failed(7, 9, now);
    assert_eq!(limiter.due_trim(now + TRIM_RETRY), Some((7, 9)), "sooner after a failure");
}

#[test]
fn a_trim_is_followed_until_its_last_measurement() {
    let limiter = Limiter::new();
    let at = Instant::now();
    limiter.follows.lock().unwrap().push(TrimFollow { why: "test", pid: 1, t0: 2, at, done: 0 });
    let r = super::super::metrics::Reading {
        cpu: 0,
        memory: 2 << 20,
        working_set: 3 << 20,
        private: 5 << 20,
        read: 0,
        write: 0,
    };
    assert_eq!(memory_line(&r), "working set 3 MB, private working set 2 MB, commit 5 MB");
    let left = || limiter.follows.lock().unwrap().first().map(|f| f.done);
    limiter.follow_trims(at + Duration::from_secs(9), |_, _| Some(r));
    assert_eq!(left(), Some(0), "not yet");
    for (secs, done) in [(10, Some(1)), (60, Some(2)), (300, None)] {
        limiter.follow_trims(at + Duration::from_secs(secs), |_, _| Some(r));
        assert_eq!(left(), done, "at {secs} s");
    }
    limiter.follows.lock().unwrap().push(TrimFollow { why: "test", pid: 1, t0: 2, at, done: 0 });
    limiter.follow_trims(at + Duration::from_secs(10), |_, _| None);
    assert_eq!(left(), None);
}

#[test]
fn the_fair_cap_divides_the_budget_above_a_floor() {
    assert_eq!(fair_cap(1, 8), 75);
    assert_eq!(fair_cap(3, 8), 25);
    assert_eq!(fair_cap(10, 8), 7);
    assert_eq!(fair_cap(50, 8), 4, "at least a quarter of a core: 3 % of 8 would be less");
    assert_eq!(fair_cap(50, 16), 2);
    assert_eq!(fair_cap(500, 64), 1, "never 0: Windows has no such rate");
    assert_eq!((fair_cap(0, 1), fair_cap(200, 1)), (75, 25));
}

#[test]
fn adaptive_limits_background_clients_and_manual_ones_win() {
    let bg = Limits { cpu_cap: Some(25), eco: true, ..Limits::default() };
    let mut v = Settings { adaptive: crate::model::Adaptive { enabled: true, background: bg }, ..Settings::default() };
    let none = Limits::default();
    let mine = Limits { cpu_cap: Some(50), ..Limits::default() };
    assert_eq!(effective(none, false, &v, None, None), bg, "in the background");
    assert_eq!(effective(none, true, &v, None, None), none, "in front: lifted");
    assert_eq!(effective(mine, false, &v, None, None), Limits { cpu_cap: Some(50), eco: true, ..Limits::default() });
    let cores = Limits { affinity: Some(0b11), ..Limits::default() };
    assert_eq!(
        effective(cores, false, &v, None, None),
        Limits { cpu_cap: Some(25), eco: true, affinity: Some(0b11), ..Limits::default() }
    );
    v.adaptive.enabled = false;
    assert_eq!(effective(mine, false, &v, None, None), mine, "adaptive off");
    assert_eq!(effective(none, false, &v, None, None), none, "off");

    v.trim_every_min = 15;
    let filled = effective(none, false, &v, Some(0b11), None);
    assert_eq!((filled.trim_every_min, filled.affinity), (Some(15), Some(0b11)));
    let own = Limits { trim_every_min: Some(0), affinity: Some(0b100), ..Limits::default() };
    assert_eq!(effective(own, false, &v, Some(0b11), None), own, "its own trim (off) and cores");

    assert_eq!(effective(none, true, &v, Some(0b11), Some(5)), none);
    assert_eq!(effective(mine, true, &v, Some(0b11), Some(5)), mine);

    assert_eq!(effective(none, false, &v, None, Some(5)).cpu_cap, Some(5));
    assert_eq!(effective(mine, false, &v, None, Some(5)).cpu_cap, Some(50));
    v.adaptive.enabled = true;
    assert_eq!(effective(none, false, &v, None, Some(5)).cpu_cap, Some(5));
    assert_eq!(effective(none, false, &v, None, Some(60)).cpu_cap, Some(25));

    v.auto_spread = true;
    let c = |id: &str, pid| (id.to_owned(), pid, 1, none);
    let no_own = HashMap::new();
    let lighter = Settings {
        adaptive: crate::model::Adaptive { enabled: true, background: Limits { cpu_cap: Some(10), ..none } },
        ..v.clone()
    };
    let p = plan(
        &[c("a", 10), c("b", 20)],
        &v,
        None,
        cpu(4),
        &[],
        &[],
        &[],
        &HashMap::from([("b".to_owned(), lighter)]),
        false,
        &MainFirst::default(),
    );
    assert_eq!((p[0].3.cpu_cap, p[1].3.cpu_cap), (Some(25), Some(10)));
    let rule = crate::performance::Profile {
        adaptive: Some(crate::model::Adaptive { enabled: true, background: Limits { cpu_cap: Some(15), ..none } }),
        ..Default::default()
    };
    let ruled = crate::performance::layered(&v, Some(&rule), None).into_owned();
    let p = plan(
        &[c("a", 10), c("b", 20)],
        &v,
        None,
        cpu(4),
        &[],
        &[],
        &[],
        &HashMap::from([("a".to_owned(), ruled)]),
        false,
        &MainFirst::default(),
    );
    assert_eq!((p[0].3.cpu_cap, p[1].3.cpu_cap), (Some(15), Some(25)), "a game rule's background limits");
    let p = plan(&[c("a", 10), c("b", 20)], &v, Some(20), cpu(4), &[], &[], &[], &no_own, false, &MainFirst::default());
    assert_eq!(p[0].3, Limits { trim_every_min: Some(15), affinity: Some(0b0101), ..bg });
    assert_eq!(p[1].3, none);
    assert_eq!(
        plan(&[c("a", 10)], &v, None, cpu(4), &[], &[], &[], &no_own, false, &MainFirst::default())[0].3.affinity,
        None
    );

    v.fair_cap = true;
    let p = plan(
        &[c("a", 10), c("b", 20), c("c", 30)],
        &v,
        None,
        cpu(6),
        &[],
        &["b".to_owned()],
        &[],
        &no_own,
        false,
        &MainFirst::default(),
    );
    assert_eq!(p[0].3.cpu_cap, Some(25));
    assert_eq!(p[1].3, none);
    v.fair_cap = false;

    let three = [c("a", 10), c("b", 20), c("c", 30)];
    assert_eq!(
        plan(&three, &v, None, cpu(4), &[], &[], &[], &no_own, false, &MainFirst::default())[0].3.affinity,
        None
    );
    assert_eq!(
        plan(&three, &v, None, cpu(4), &[], &[], &["a".to_owned()], &no_own, false, &MainFirst::default())[0]
            .3
            .affinity,
        Some(0b1001)
    );

    v.mem_throttle = crate::model::MemThrottle { mb: 4_096, cpu_cap: 10 };
    let held = ["b".to_owned()];
    let p =
        plan(&[c("a", 10), c("b", 20)], &v, Some(20), cpu(4), &held, &[], &[], &no_own, false, &MainFirst::default());
    assert_eq!((p[0].3.cpu_cap, p[1].3.cpu_cap), (Some(25), Some(10)));
    let tight = Limits { cpu_cap: Some(5), ..none };
    assert_eq!(
        plan(
            &[("b".to_owned(), 20, 1, tight)],
            &v,
            None,
            cpu(4),
            &held,
            &[],
            &[],
            &no_own,
            false,
            &MainFirst::default()
        )[0]
        .3
        .cpu_cap,
        Some(5),
        "its own tighter cap"
    );
    v.mem_throttle.mb = 0;
    assert_eq!(
        plan(&[c("b", 20)], &v, Some(20), cpu(4), &held, &[], &[], &no_own, false, &MainFirst::default())[0].3.cpu_cap,
        None,
        "off"
    );
}

#[test]
fn the_load_shield_tightens_only_the_clients_that_are_not_free() {
    for (n, cores) in [(1, 1), (1, 4), (2, 4), (7, 4), (7, 16), (40, 64), (u32::MAX, 2)] {
        let s = shield_cap(n, cores);
        assert!(s <= fair_cap(n, cores) && (1..=100).contains(&s));
        assert!(u32::from(s) >= FLOOR.div_ceil(cores).min(100));
    }
    let v = Settings::default();
    let none = Limits::default();
    let own = Limits { cpu_cap: Some(80), ..none };
    let clients = [
        ("a".to_owned(), 10, 1, none),
        ("front".to_owned(), 20, 1, none),
        ("free".to_owned(), 30, 1, none),
        ("own".to_owned(), 40, 1, own),
    ];
    let free = ["free".to_owned()];
    let off = plan(&clients, &v, Some(20), cpu(4), &[], &free, &[], &HashMap::new(), false, &MainFirst::default());
    let on = plan(&clients, &v, Some(20), cpu(4), &[], &free, &[], &HashMap::new(), true, &MainFirst::default());
    assert_eq!(off[0].3.cpu_cap, None);
    assert_eq!(on[0].3.cpu_cap, Some(shield_cap(4, 4)));
    assert_eq!(on[1..], off[1..], "front, free and own caps as they were");
    let mut fair = v.clone();
    fair.fair_cap = true;
    assert_eq!(
        plan(&clients, &fair, None, cpu(4), &[], &free, &[], &HashMap::new(), true, &MainFirst::default())[0].3.cpu_cap,
        Some(shield_cap(4, 4)),
        "tighter than the fair cap"
    );
}

fn cpu(cores: u32) -> Cpu<'static> {
    Cpu { cores, lps: None }
}

fn c(id: &str, pid: u32) -> (String, u32, u64, Limits) {
    (id.to_owned(), pid, 1, Limits::default())
}

fn main_first(levels: &[(&str, u8, Option<u8>)]) -> MainFirst {
    let levels = levels
        .iter()
        .map(|(id, level, cap)| ((*id).to_owned(), super::super::tuner::Lv { level: *level, cap: *cap }))
        .collect();
    MainFirst { mains: vec!["main".to_owned()], loading: Vec::new(), levels: Arc::new(levels) }
}

#[test]
fn the_main_runs_free_and_boosted_whatever_holds_the_others() {
    let bg = Limits { cpu_cap: Some(25), eco: true, ..Limits::default() };
    let v = Settings {
        fair_cap: true,
        adaptive: crate::model::Adaptive { enabled: true, background: bg },
        mem_throttle: crate::model::MemThrottle { mb: 4_096, cpu_cap: 10 },
        ..Settings::default()
    };
    let own = Limits { cpu_cap: Some(40), eco: true, trim_every_min: Some(5), affinity: Some(0b11), boost: false };
    let clients = [("main".to_owned(), 10, 1, own), c("alt", 20), c("front", 30)];
    let throttled = ["main".to_owned(), "alt".to_owned()];
    let p = plan(&clients, &v, Some(30), cpu(4), &throttled, &[], &[], &HashMap::new(), true, &main_first(&[]));
    assert_eq!(
        p[0].3,
        Limits { affinity: Some(0b11), boost: true, ..Limits::default() },
        "its own cores, nothing else"
    );
    assert_eq!(p[1].3.cpu_cap, Some(10));
    assert!(p.iter().skip(1).all(|x| !x.3.boost));
    let off = plan(&clients, &v, Some(30), cpu(4), &throttled, &[], &[], &HashMap::new(), true, &MainFirst::default());
    assert_eq!((off[0].3.cpu_cap, off[0].3.boost), (Some(10), false), "without Main first it is held like any other");
    let asked = [("alt".to_owned(), 20, 1, Limits { boost: true, ..Limits::default() })];
    assert!(
        !plan(&asked, &v, Some(20), cpu(4), &[], &[], &[], &HashMap::new(), false, &MainFirst::default())[0].3.boost,
        "only the main is boosted"
    );
}

#[test]
fn the_best_cores_are_kept_for_the_main_only_while_the_alts_have_room() {
    assert_eq!(reserve(&amd(8, &[32 * MB])), Some(0xF), "2 of 8 cores");
    assert_eq!(reserve(&amd(4, &[16 * MB])), Some(0b11));
    assert_eq!(reserve(&amd(2, &[8 * MB])), None, "too few to share");
    assert_eq!(reserve(&amd(16, &[96 * MB, 32 * MB])), Some(0xFF), "on the cache CCD");
    let p = (0..16).map(|i| Lp { index: i, core: (i / 2 * 2) as u8, class: 1, llc: 0, l3: 36 * MB });
    let e = (16..32).map(|i| Lp { index: i, core: i as u8, class: 0, llc: 0, l3: 36 * MB });
    let hybrid: Vec<Lp> = p.chain(e).collect();
    assert_eq!(reserve(&hybrid), Some(0xFF), "4 P-cores");
    for lps in [&amd(16, &[96 * MB, 32 * MB]), &hybrid] {
        let cpu = Cpu { cores: 32, lps: Some(lps) };
        for n in 1..=12 {
            let all: Vec<u64> = (0..n).map(|i| cpu.share(i, n, true).unwrap()).collect();
            assert!(all.iter().all(|&m| m != 0 && m & 0xFF == 0), "{n} alts off the best cores");
        }
    }
    let x3d = amd(16, &[96 * MB, 32 * MB]);
    assert!(
        (0..6)
            .all(|i| inside_one(Cpu { cores: 32, lps: Some(&x3d) }.share(i, 6, true).unwrap(), &[0xFFFF, 0xFFFF_0000]))
    );

    let lps = amd(8, &[32 * MB]);
    let here = Cpu { cores: 16, lps: Some(&lps) };
    let mut v = Settings { auto_spread: true, ..Settings::default() };
    let fleet = |alts: u32| {
        std::iter::once(c("main", 1)).chain((0..alts).map(|k| c(&format!("alt{k}"), 10 + k))).collect::<Vec<_>>()
    };
    let four = fleet(4);
    let p = plan(&four, &v, None, here, &[], &[], &[], &HashMap::new(), false, &main_first(&[]));
    assert_eq!(p[0].3.affinity, None, "the main keeps every core");
    let alts: Vec<u64> = p[1..].iter().map(|x| x.3.affinity.unwrap()).collect();
    assert!(alts.iter().all(|m| m & 0xF == 0));
    assert_eq!(alts.iter().fold(0, |m, a| m | a), 0xFFF0);
    let p = plan(&fleet(7), &v, None, here, &[], &[], &[], &HashMap::new(), false, &main_first(&[]));
    assert_eq!(p[1].3.affinity, share_on(0, 7, &lps), "7 alts don't fit in 12 threads: the usual spread");
    let p = plan(&four, &v, None, here, &[], &[], &[], &HashMap::new(), false, &MainFirst::default());
    assert!(p.iter().any(|x| x.3.affinity.unwrap() & 0xF != 0), "nothing kept without a main");
    let uncapped = ["alt0".to_owned()];
    let p = plan(&four, &v, None, here, &[], &[], &uncapped, &HashMap::new(), false, &main_first(&[]));
    assert_eq!(p[1].3.affinity, Some(pin(0, 4, 16) & 0xFFF0), "a refused cap is pinned off the best cores too");
    v.auto_spread = false;
    let p = plan(&four, &v, None, here, &[], &[], &[], &HashMap::new(), false, &main_first(&[]));
    assert!(p[1..].iter().all(|x| x.3.affinity == Some(0xFFF0)), "no spread: every alt gets all the rest");
    assert!(
        plan(&four, &v, None, here, &[], &[], &[], &HashMap::new(), false, &MainFirst::default())
            .iter()
            .all(|x| x.3.affinity.is_none())
    );
}

#[test]
fn tuner_levels_hold_back_only_eligible_alts_and_compose_as_a_min() {
    let none = Limits::default();
    let mut v = Settings { auto_spread: true, ..Settings::default() };
    let own = |cpu_cap, affinity| Limits { cpu_cap, affinity, ..none };
    let clients = [
        c("main", 10),
        c("alt", 20),
        c("front", 30),
        c("free", 40),
        ("cap".to_owned(), 50, 1, own(Some(80), None)),
        ("cores".to_owned(), 60, 1, own(None, Some(0b1))),
        c("eco", 70),
        c("refused", 80),
    ];
    let free = ["free".to_owned()];
    let refused = ["refused".to_owned()];
    let mut levels: Vec<(&str, u8, Option<u8>)> =
        ["alt", "front", "free", "cap", "cores", "refused"].iter().map(|id| (*id, 2, Some(8))).collect();
    levels.push(("eco", 1, None));
    let calm = plan(&clients, &v, Some(30), cpu(16), &[], &free, &refused, &HashMap::new(), false, &main_first(&[]));
    let held =
        plan(&clients, &v, Some(30), cpu(16), &[], &free, &refused, &HashMap::new(), false, &main_first(&levels));
    assert_eq!(held[0], calm[0], "MAIN is never held back");
    assert_eq!(held[1].3, Limits { cpu_cap: Some(8), eco: true, ..calm[1].3 });
    assert!(
        calm[1].3.affinity.is_some() && held[6].3.affinity == calm[6].3.affinity,
        "eco leaves the cores as they were"
    );
    assert_eq!(held[2..6], calm[2..6], "in front, free, its own cap, its own cores: left alone");
    assert_eq!(held[6].3, Limits { eco: true, ..calm[6].3 });
    assert_eq!(held[7].3, Limits { eco: true, ..calm[7].3 }, "a refused cap stays at eco");

    let alt = |v: &Settings, throttled: &[String], shield| {
        plan(&clients, v, Some(30), cpu(16), throttled, &free, &refused, &HashMap::new(), shield, &main_first(&levels))
            [1]
        .3
        .cpu_cap
    };
    v.mem_throttle = crate::model::MemThrottle { mb: 4_096, cpu_cap: 5 };
    assert_eq!(alt(&v, &["alt".to_owned()], false), Some(5), "the memory throttle is tighter");
    v.mem_throttle.mb = 0;
    v.fair_cap = true;
    assert_eq!((fair_cap(8, 16), alt(&v, &[], false)), (9, Some(8)), "tighter than the fair cap");
    assert_eq!((shield_cap(8, 16), alt(&v, &[], true)), (4, Some(4)), "the load shield is tighter");
}

#[cfg(windows)]
#[test]
fn the_lease_puts_base_caps_back_and_the_next_sync_reapplies() {
    use windows::Win32::System::JobObjects::QueryInformationJobObject;
    let rate = |l: &Limiter| {
        let map = l.applied.lock().unwrap();
        let mut info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
        unsafe {
            QueryInformationJobObject(
                Some(*map["i"].job.as_ref().unwrap().0),
                JobObjectCpuRateControlInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                None,
            )
        }
        .unwrap();
        let rate = unsafe { info.Anonymous.CpuRate };
        rate / 100
    };
    let (mut child, pid, t0) = ping();
    let l = Limiter::new();
    l.apply("i", pid, t0, Limits { cpu_cap: Some(10), ..Limits::default() }).unwrap();
    l.lease(&[("i".to_owned(), Some(30))]);
    let touched = super::super::tuner::restore_leased();
    assert_eq!(rate(&l), 30, "back on its base cap");
    assert_eq!(touched, [("i".to_owned(), Some(30))]);
    l.resync(&touched);
    l.apply("i", pid, t0, Limits { cpu_cap: Some(10), ..Limits::default() }).unwrap();
    assert_eq!(rate(&l), 10, "the Limiter knew the lease moved it, so the Tuner cap is set again");
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn loading_alts_get_efficiency_mode_but_no_cap_while_a_main_runs() {
    let v = Settings { fair_cap: true, ..Settings::default() };
    let clients = [c("main", 10), c("loading", 20), c("front", 30)];
    let loading = ["loading".to_owned(), "front".to_owned()];
    let first = MainFirst { loading: loading.to_vec(), ..main_first(&[]) };
    let p = plan(&clients, &v, Some(30), cpu(4), &[], &loading, &[], &HashMap::new(), true, &first);
    assert_eq!(p[1].3, Limits { eco: true, ..Limits::default() });
    assert_eq!(p[2].3, Limits::default(), "in front: free");
    let before = plan(&clients, &v, Some(30), cpu(4), &[], &loading, &[], &HashMap::new(), true, &MainFirst::default());
    assert_eq!(before[1].3, Limits::default(), "free while it loads without a main");
}

#[test]
fn throttle_cap_only_tightens() {
    assert_eq!((throttle_cap(None, 10), throttle_cap(Some(50), 10), throttle_cap(Some(5), 10)), (10, 10, 5));
}
