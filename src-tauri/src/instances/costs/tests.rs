use super::*;
use crate::model::GpuAdapter;

fn key(fps: Option<u32>, lane: Gpu, window: Window) -> BucketKey {
    BucketKey { fps: FpsBucket::of(fps), lane, window }
}

fn sample(cores: f64, mb: f64, at: i64) -> Sample {
    Sample { cores, commit_mb: mb, gpu: BTreeMap::from([("RTX 4060".to_owned(), cores * 10.0)]), at }
}

fn fp() -> Fingerprint {
    Fingerprint { threads: 16, ram_mb: 16_000.0, gpus: vec!["Radeon 680M".into(), "RTX 4060".into()] }
}

#[test]
fn keys_split_by_cap_lane_and_window() {
    assert_eq!(
        [None, Some(0), Some(8), Some(10), Some(15), Some(30), Some(45), Some(60), Some(144)].map(FpsBucket::of),
        [
            FpsBucket::Free,
            FpsBucket::Free,
            FpsBucket::To10,
            FpsBucket::To10,
            FpsBucket::To20,
            FpsBucket::To30,
            FpsBucket::To60,
            FpsBucket::To60,
            FpsBucket::Free
        ]
    );
    assert_eq!(key(Some(30), Gpu::PowerSaving, Window::of(false, true)).id(), "30/powerSaving/micro");
    assert_eq!(Window::of(true, true), Window::Minimized);
    let pair = [
        GpuAdapter { name: "Radeon 680M".into(), kind: Gpu::PowerSaving, luid: 1 },
        GpuAdapter { name: "RTX 4060".into(), kind: Gpu::HighPerformance, luid: 2 },
    ];
    assert_eq!(lane(None, None, None), Some(Gpu::Auto));
    assert_eq!(lane(Some(Gpu::PowerSaving), Some("Radeon 680M"), Some(&pair)), Some(Gpu::PowerSaving));
    assert_eq!(
        lane(Some(Gpu::PowerSaving), Some("RTX 4060"), Some(&pair)),
        None,
        "Roblox picked the other card: unconfirmed"
    );
    assert_eq!(lane(Some(Gpu::HighPerformance), None, Some(&pair)), None, "not read from the log yet");
}

#[test]
fn a_bucket_is_the_median_of_its_last_20_windows_and_the_least_recent_bucket_goes_first() {
    let mut m = Model::default();
    let k = key(Some(30), Gpu::Auto, Window::Shown);
    for i in 0..4 {
        m.add(Power::Ac, &k, sample(0.2 + f64::from(i) * 0.1, 800.0, 1_000 + i64::from(i)));
    }
    let c = m.cost(Power::Ac, &k, 2_000).unwrap();
    assert_eq!((c.n, c.confidence), (4, Confidence::Estimated));
    m.add(Power::Ac, &k, sample(5.0, 800.0, 1_010));
    let c = m.cost(Power::Ac, &k, 2_000).unwrap();
    assert_eq!((c.cores, c.n, c.confidence), (0.4, 5, Confidence::Measured), "one outlier never moves the median far");
    assert_eq!(c.gpu["RTX 4060"], 4.0);
    for i in 0..30 {
        m.add(Power::Ac, &k, sample(1.0, 900.0, 2_000 + i));
    }
    let b = &m.power[&Power::Ac].buckets[&k.id()];
    assert_eq!(b.windows.len(), 20);
    assert_eq!(m.cost(Power::Ac, &k, 3_000).unwrap().cores, 1.0, "older windows dropped");
    assert!(m.cost(Power::Battery, &k, 3_000).is_none(), "battery apart");
    assert_eq!(
        m.cost(Power::Ac, &k, 2_000 + FRESH_MS + 100).unwrap().confidence,
        Confidence::Estimated,
        "over 30 days: only a warm start"
    );

    let mut m = Model::default();
    for i in 0..KEPT_BUCKETS as i64 {
        m.power
            .entry(Power::Ac)
            .or_default()
            .buckets
            .insert(format!("{i}"), Bucket { windows: VecDeque::from([sample(0.1, 1.0, i)]), at: i });
    }
    m.add(Power::Ac, &key(Some(60), Gpu::Auto, Window::Shown), sample(0.3, 900.0, 10_000));
    let buckets = &m.power[&Power::Ac].buckets;
    assert_eq!(buckets.len(), KEPT_BUCKETS);
    assert!(!buckets.contains_key("0") && buckets.contains_key("1") && buckets.contains_key("60/auto/shown"));
}

#[test]
fn other_hardware_drops_what_was_learned() {
    let mut m = Model::default();
    m.add(Power::Ac, &key(None, Gpu::Auto, Window::Shown), sample(0.3, 900.0, 1));
    let (m, reset) = m.for_pc(fp());
    assert!(!reset && m.power.contains_key(&Power::Ac));
    let (same, reset) = m.clone().for_pc(Fingerprint { ram_mb: 15_900.0, ..fp() });
    assert!(!reset && same.power.contains_key(&Power::Ac), "RAM read 1 % lower is the same PC");
    for other in [
        Fingerprint { threads: 8, ..fp() },
        Fingerprint { ram_mb: 32_000.0, ..fp() },
        Fingerprint { gpus: vec!["RTX 4060".into()], ..fp() },
    ] {
        let (m, reset) = m.clone().for_pc(other.clone());
        assert!(reset && m.power.is_empty() && m.fp == Some(other));
    }
}

fn base() -> RoomIn {
    RoomIn {
        threads: 16,
        other_cores: 2.0,
        main_cores: 3.0,
        alt_cores: 1.6,
        commit_mb: 20_000.0,
        limit_mb: 40_000.0,
        avail_mb: 6_000.0,
        gpu_used: Some(40.0),
        gpu_cost: Some(5.0),
        smooth_most: None,
        n: 4,
    }
}

fn cost(cores: f64, mb: f64) -> Cost {
    Cost { cores, commit_mb: mb, gpu: BTreeMap::new(), n: 6, confidence: Confidence::Measured }
}

#[test]
fn room_is_the_tightest_resource() {
    let c = cost(0.4, 1_000.0);
    assert_eq!(
        room(&base(), &c),
        Some(Room { more: 9, limit: RoomLimit::Gpu, confidence: Confidence::Measured }),
        "gpu (85-40)/5 = 9"
    );
    assert_eq!(
        room(&RoomIn { gpu_cost: Some(0.2), ..base() }, &c).unwrap().limit,
        RoomLimit::Ram,
        "a tiny GPU cost never limits; ram (36000-20000-1024)/1000 = 14"
    );
    assert_eq!(
        room(&RoomIn { gpu_used: None, avail_mb: 30_000.0, limit_mb: 80_000.0, ..base() }, &c),
        Some(Room { more: 17, limit: RoomLimit::Cpu, confidence: Confidence::Measured }),
        "cpu (13.6-6.6)/0.4 = 17"
    );
    let tight = RoomIn { commit_mb: 34_000.0, avail_mb: 2_600.0, ..base() };
    assert_eq!(
        room(&tight, &c),
        Some(Room { more: 1, limit: RoomLimit::Ram, confidence: Confidence::Measured }),
        "commit (36000-34000-1024)/1000 = 0, avail (2600-1536)/1000 = 1: the larger, as room_for_one"
    );
    let neither = RoomIn { commit_mb: 36_000.0, avail_mb: 1_000.0, ..base() };
    assert_eq!(room(&neither, &c).unwrap().more, 0);
    let smooth = RoomIn { smooth_most: Some(6), ..base() };
    assert_eq!(room(&smooth, &c), Some(Room { more: 2, limit: RoomLimit::Smooth, confidence: Confidence::Measured }));
    assert_eq!(room(&RoomIn { smooth_most: Some(2), ..base() }, &c).unwrap().more, 0, "never below zero");
    assert_eq!(
        room(&base(), &Cost { confidence: Confidence::Estimated, ..c.clone() }).unwrap().confidence,
        Confidence::Estimated
    );
    assert!(room(&RoomIn { gpu_used: None, ..base() }, &cost(0.0, 0.0)).is_none(), "nothing to divide by");
}

#[test]
fn the_smooth_curve_limits_only_below_a_count_seen_to_squeeze_more_than_once_per_10_minutes() {
    let mut m = Model::default();
    for _ in 0..1200 {
        m.observe(Power::Ac, 4, 1.0 / 60.0, false);
    }
    assert_eq!(m.smooth_most(Power::Ac), None, "only ever ran 4, all smooth: not limited by smoothness");
    let mut m = Model::default();
    for _ in 0..610 {
        m.observe(Power::Ac, 3, 1.0 / 60.0, false);
    }
    m.observe(Power::Ac, 3, 0.0, true);
    for _ in 0..300 {
        m.observe(Power::Ac, 5, 1.0 / 60.0, false);
    }
    for _ in 0..1200 {
        m.observe(Power::Ac, 4, 1.0 / 60.0, false);
    }
    for _ in 0..3 {
        m.observe(Power::Ac, 4, 0.0, true);
    }
    assert_eq!(m.smooth_most(Power::Ac), Some(3), "4 had 1.5 episodes per 10 min; 5 only 5 min");
    assert_eq!(m.smooth_most(Power::Battery), None);
}

#[test]
fn a_steady_window_closes_after_30_s_and_restarts_on_any_change() {
    let mut s = Steady::default();
    let t = Instant::now();
    let at = |secs: u64| t + Duration::from_secs(secs);
    let k = key(Some(30), Gpu::Auto, Window::Shown);
    assert_eq!(s.feed("a", 1, 0, Some(k), 0, at(0)), None);
    assert_eq!(s.feed("a", 1, 100_000_000, Some(k), 0, at(20)), None);
    assert_eq!(s.feed("a", 1, 150_000_000, Some(k), 0, at(30)), Some(0.5));
    assert_eq!(s.feed("a", 1, 150_000_000, Some(k), 1, at(40)), None, "a level change restarts it");
    assert_eq!(s.feed("a", 1, 180_000_000, Some(k), 1, at(70)), Some(0.1));
    assert_eq!(s.feed("a", 1, 180_000_000, Some(k), 2, at(80)), None, "L2 is never steady");
    assert_eq!(s.feed("a", 1, 180_000_000, None, 0, at(90)), None);
    assert_eq!(s.feed("a", 1, 210_000_000, Some(k), 0, at(100)), None, "a batch or loading broke it");
    assert_eq!(
        s.feed("a", 1, 210_000_000, Some(key(None, Gpu::Auto, Window::Minimized)), 0, at(110)),
        None,
        "minimized: a new key"
    );
    assert_eq!(s.feed("a", 2, 0, Some(key(None, Gpu::Auto, Window::Minimized)), 0, at(141)), None, "a new process");
    assert_eq!(s.feed("a", 1, 0, None, 0, at(150)), None);
    assert!(s.open.is_empty(), "an unconfirmed lane is never stored");
}

#[test]
fn presets_take_only_measured_buckets_for_their_cap_and_window() {
    let mut m = Model::default();
    for i in 0..5 {
        m.add(Power::Ac, &key(Some(30), Gpu::HighPerformance, Window::Shown), sample(0.3, 900.0, i));
        m.add(Power::Ac, &key(Some(10), Gpu::Auto, Window::Micro), sample(0.1, 600.0, i));
    }
    for i in 0..3 {
        m.add(Power::Ac, &key(None, Gpu::Auto, Window::Shown), sample(0.9, 1_400.0, i));
    }
    assert_eq!(m.preset_cost(Power::Ac, FpsBucket::To30, Window::Shown, 10), Some((900.0, 0.3)));
    assert_eq!(m.preset_cost(Power::Ac, FpsBucket::To10, Window::Micro, 10), Some((600.0, 0.1)));
    assert_eq!(m.preset_cost(Power::Ac, FpsBucket::Free, Window::Shown, 10), None, "3 windows: estimate only");
    assert_eq!(m.preset_cost(Power::Battery, FpsBucket::To30, Window::Shown, 10), None);
    let near = m.nearest(Power::Ac, &key(Some(30), Gpu::Auto, Window::Shown), 10).unwrap();
    assert_eq!(
        (near.cores, near.confidence),
        (0.3, Confidence::Estimated),
        "same cap and window, other lane: an estimate"
    );
}

#[test]
fn the_model_survives_a_json_round_trip_and_reads_an_empty_one() {
    let mut m = Model { fp: Some(fp()), ..Model::default() };
    m.add(Power::Battery, &key(Some(20), Gpu::Auto, Window::Minimized), sample(0.2, 700.0, 5));
    m.observe(Power::Battery, 2, 1.5, true);
    m.keep_usual(Power::Battery, SavedUsual { avg_ms: 16.7, tail_ms: 21.0, main_account: 3, at: 9 });
    let raw = serde_json::to_string(&m).unwrap();
    assert!(raw.contains("\"battery\"") && raw.contains("\"20/auto/minimized\""));
    assert_eq!(serde_json::from_str::<Model>(&raw).unwrap(), m);
    assert_eq!(serde_json::from_str::<Model>("{}").unwrap(), Model::default());
    assert_eq!(m.usual(Power::Battery, 3, 10).map(|u| u.tail_ms), Some(21.0));
    assert!(m.usual(Power::Battery, 4, 10).is_none(), "another MAIN");
    assert!(m.usual(Power::Battery, 3, 9 + FRESH_MS).is_none(), "too old");
}

fn measured(m: &mut Model, k: BucketKey, cores: f64, mb: f64) {
    for i in 0..5 {
        m.add(Power::Ac, &k, Sample { cores, commit_mb: mb, gpu: BTreeMap::new(), at: i });
    }
}

#[test]
fn a_suggestion_needs_a_20_percent_saving_or_one_more_alt_and_only_moves_free_knobs() {
    let now = key(None, Gpu::Auto, Window::Shown);
    let none = |_: &BucketKey, _: &Cost| Some(3);
    let mut m = Model::default();
    measured(&mut m, now, 1.0, 1_000.0);
    measured(&mut m, key(Some(30), Gpu::Auto, Window::Shown), 0.81, 990.0);
    assert_eq!(
        m.lighter(Power::Ac, &now, true, true, RoomLimit::Cpu, 3, none, 10),
        None,
        "19% less CPU and no more room"
    );
    measured(&mut m, key(Some(20), Gpu::Auto, Window::Shown), 0.79, 990.0);
    let got = m.lighter(Power::Ac, &now, true, true, RoomLimit::Cpu, 3, none, 10).unwrap();
    assert_eq!(got.key, key(Some(20), Gpu::Auto, Window::Shown));
    assert!((got.saving - 0.21).abs() < 1e-9);
    assert_eq!(
        m.lighter(Power::Ac, &now, true, true, RoomLimit::Ram, 3, none, 10),
        None,
        "the saving counts on the limiting resource"
    );
    let one_more = |k: &BucketKey, _: &Cost| Some(if k.fps == FpsBucket::To30 { 4 } else { 3 });
    assert_eq!(
        m.lighter(Power::Ac, &now, true, true, RoomLimit::Ram, 3, one_more, 10).map(|l| (l.key.fps, l.more)),
        Some((FpsBucket::To30, 4)),
        "+1 room is enough"
    );
    assert_eq!(m.lighter(Power::Ac, &now, false, true, RoomLimit::Cpu, 3, none, 10), None, "the user set an FPS cap");
    measured(&mut m, key(None, Gpu::PowerSaving, Window::Shown), 0.5, 1_000.0);
    assert_eq!(
        m.lighter(Power::Ac, &now, false, true, RoomLimit::Cpu, 3, none, 10).map(|l| l.key.lane),
        Some(Gpu::PowerSaving)
    );
    assert_eq!(
        m.lighter(Power::Ac, &now, false, false, RoomLimit::Cpu, 3, none, 10),
        None,
        "the user chose a graphics card"
    );
    measured(&mut m, key(Some(10), Gpu::Auto, Window::Minimized), 0.1, 500.0);
    assert_eq!(
        m.lighter(Power::Ac, &key(Some(10), Gpu::Auto, Window::Shown), true, true, RoomLimit::Cpu, 3, none, 10),
        None,
        "another window, and no measured base"
    );
    let mut thin = Model::default();
    measured(&mut thin, now, 1.0, 1_000.0);
    thin.add(Power::Ac, &key(Some(10), Gpu::Auto, Window::Shown), sample(0.1, 500.0, 1));
    assert_eq!(
        thin.lighter(Power::Ac, &now, true, true, RoomLimit::Cpu, 3, none, 10),
        None,
        "an estimate never suggests"
    );
}

#[test]
fn a_dismissed_suggestion_stays_hidden_for_24_hours_and_picks_survive_json() {
    let mut m = Model::default();
    m.hide("1818/20/auto/shown", 1_000);
    assert!(m.hidden("1818/20/auto/shown", 1_000 + HIDE_MS - 1));
    assert!(!m.hidden("1818/20/auto/shown", 1_000 + HIDE_MS));
    assert!(!m.hidden("other", 1_000));
    m.hide("next", 1_000 + HIDE_MS);
    assert_eq!(m.hidden.len(), 1, "expired ones are dropped");
    m.launch.insert(77, SavedPick { fps_cap: Some(20), gpu: Some(Gpu::PowerSaving), place_id: Some(1818), at: 5 });
    let raw = serde_json::to_string(&m).unwrap();
    assert_eq!(serde_json::from_str::<Model>(&raw).unwrap(), m);
    assert_eq!(BucketKey::parse("20/powerSaving/micro"), Some(key(Some(20), Gpu::PowerSaving, Window::Micro)));
    assert_eq!(BucketKey::parse("20/powerSaving/micro/x"), None);
    assert_eq!(BucketKey::parse("7"), None);
}
