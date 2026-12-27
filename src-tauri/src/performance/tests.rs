use super::*;

#[test]
fn a_launch_waits_only_when_commit_is_nearly_full_and_ram_is_short() {
    use crate::instances::metrics::Pressure;
    let p = |commit_mb, limit_mb, avail_mb| Pressure { commit_mb, limit_mb, avail_mb };
    assert!(!room_for_one(&p(15_000, 16_000, 800), 1_500.0), "over 90% and little RAM");
    assert!(room_for_one(&p(15_000, 16_000, 4_000), 1_500.0), "a managed page file grows into free RAM");
    assert!(room_for_one(&p(10_000, 16_000, 800), 1_500.0), "plenty of commit");
    assert!(room_for_one(&p(0, 0, 0), 1_500.0), "unreadable");
    assert_eq!(client_cost(&[]), FALLBACK_CLIENT_MB);
    assert_eq!(client_cost(&[1_000.0, 2_000.0]), 1_500.0);
}

#[test]
fn an_accounts_profile_goes_over_settings_except_what_clients_share() {
    let v = Settings { fps_cap: 60, fair_cap: false, trim_every_min: 30, ..Settings::default() };
    assert_eq!(*overlay(&v, None), v);
    let p = Profile {
        fps_cap: Some(10),
        tiny_on_launch: Some(true),
        mem_restart_mb: Some(2048),
        fair_cap: Some(true),
        trim_every_min: Some(5),
        ..Profile::default()
    };
    let own = overlay(&v, Some(&p));
    assert_eq!((own.fps_cap, own.tiny_on_launch, own.mem_restart_mb), (10, true, 2048));
    assert_eq!((own.fair_cap, own.trim_every_min), (false, 30), "shared by every client: the ones in Settings");
    assert_eq!(own.low_graphics, v.low_graphics, "not in the profile: as it is");
    let kept = per_client(p);
    assert_eq!((kept.fps_cap, kept.fair_cap, kept.trim_every_min), (Some(10), None, None));
}

#[test]
fn an_accounts_profile_beats_a_game_rule_which_beats_settings() {
    let v = Settings { fps_cap: 60, fair_cap: false, trim_every_min: 30, ..Settings::default() };
    assert!(matches!(layered(&v, None, None), std::borrow::Cow::Borrowed(_)));
    let rule = Profile {
        fps_cap: Some(10),
        tiny_on_launch: Some(true),
        fair_cap: Some(true),
        trim_every_min: Some(5),
        ..Profile::default()
    };
    let own = Profile { fps_cap: Some(30), ..Profile::default() };
    let both = layered(&v, Some(&rule), Some(&own));
    assert_eq!((both.fps_cap, both.tiny_on_launch), (30, true));
    assert_eq!(layered(&v, Some(&rule), None).fps_cap, 10);
    assert_eq!(layered(&v, None, Some(&own)).fps_cap, 30);
    assert_eq!((both.fair_cap, both.trim_every_min), (false, 30), "shared by every client: the ones in Settings");
}

#[test]
fn mute_follows_the_account_then_its_group_then_main_then_the_rule_then_settings() {
    let muting = Settings { mute_on_launch: true, ..Settings::default() };
    let quiet = Settings::default();
    let says = |mute| Profile { mute_on_launch: Some(mute), ..Profile::default() };
    let silent = Profile { fps_cap: Some(30), ..Profile::default() };
    assert!(mute_for(&muting, None, None, None, false));
    assert!(!mute_for(&quiet, None, None, None, false));
    assert!(!mute_for(&muting, None, None, None, true), "the main switch leaves main alone");
    assert!(!mute_for(&muting, Some(&says(true)), None, None, true), "so does a game rule");
    assert!(mute_for(&quiet, Some(&says(true)), None, Some(&silent), false));
    assert!(!mute_for(&muting, Some(&says(false)), None, None, false));
    assert!(!mute_for(&muting, Some(&says(true)), Some(false), None, false));
    assert!(mute_for(&quiet, None, Some(true), None, true), "a group that says so mutes main too");
    assert!(!mute_for(&muting, Some(&says(true)), Some(true), Some(&says(false)), false));
    assert!(mute_for(&quiet, None, Some(false), Some(&says(true)), true));
}

#[test]
fn a_profile_round_trips() {
    let v = Settings {
        fps_cap: 30,
        mem_restart_mb: 2048,
        fair_cap: true,
        gpu: Gpu::HighPerformance,
        ..Settings::default()
    };
    let p = parse(&of(&v, Some(5), 1), &Settings::default()).unwrap();
    assert_eq!(p.fps_cap, Some(30));
    assert_eq!(p.mem_restart_mb, Some(2048));
    assert_eq!(p.lighter_rendering, Some(true));
    assert_eq!((p.fair_cap, p.preview_fps), (Some(true), Some(5)));
    let mut applied = Settings::default();
    crate::commands::performance::apply_performance(&mut applied, &patch_of(&p)).unwrap();
    assert_eq!(applied, v, "applying it gives the same settings");
}

#[test]
fn a_profile_from_before_park_minimized_went_still_loads() {
    let v = Settings::default();
    let old = of(&v, None, 1).replacen("\"fpsCap\":", "\"parkMinimized\":true,\"fpsCap\":", 1);
    assert!(old.contains("parkMinimized"));
    assert_eq!(parse(&old, &v).unwrap().fps_cap, Some(v.fps_cap));
}

#[test]
fn refuses_what_isnt_a_valid_profile() {
    let s = Settings::default();
    for bad in ["", "not json", "{}", r#"{"format":"roalt-backup","version":1}"#, "[1]"] {
        assert!(parse(bad, &s).is_err(), "{bad}");
    }
    assert!(parse(r#"{"format":"roalt-performance","version":2}"#, &s).is_err(), "newer");
    assert!(
        parse(r#"{"format":"roalt-performance","version":1,"settings":{"fpsCap":2}}"#, &s).is_err(),
        "out of range"
    );
    assert!(parse(r#"{"format":"roalt-performance","version":1,"settings":{"memRestartMb":100}}"#, &s).is_err());
    assert!(parse(&"x".repeat(MAX_BYTES + 1), &s).is_err(), "too big");
}

#[test]
fn reads_benchmark_settings_codes() {
    let s = Settings::default();
    let parked = parse(
        "LAB1-eyJmcHNDYXAiOjEwLCJsb3dHcmFwaGljcyI6dHJ1ZSwibWluaW1pemVPbkxhdW5jaCI6dHJ1ZSwibXV0ZU9uTGF1bmNoIjp0cnVlfQ",
        &s,
    )
    .unwrap();
    assert_eq!(
        (parked.fps_cap, parked.low_graphics, parked.minimize_on_launch, parked.mute_on_launch),
        (Some(10), Some(true), Some(true), Some(true))
    );
    assert_eq!(parked.micro_width, None);
    let watch = parse("  LAB1-eyJmcHNDYXAiOjE1LCJsb3dHcmFwaGljcyI6dHJ1ZSwidGlueU9uTGF1bmNoIjp0cnVlLCJtaWNyb1dpZHRoIjoyNDAsIm1pY3JvSGVpZ2h0IjoxODAsIm11dGVPbkxhdW5jaCI6dHJ1ZX0\n", &s).unwrap();
    assert_eq!((watch.micro_width, watch.micro_height, watch.tiny_on_launch), (Some(240), Some(180), Some(true)));
    for bad in ["LAB1-", "LAB1-!!!", "LAB1-W10", "LAB2-eyJmcHNDYXAiOjEwfQ"] {
        assert!(parse(bad, &s).is_err(), "{bad}");
    }
    let out_of_range = format!("LAB1-{}", URL_SAFE_NO_PAD.encode(r#"{"fpsCap":2}"#));
    assert!(parse(&out_of_range, &s).is_err());
}

#[test]
fn what_isnt_in_it_stays_out_and_cores_dont_travel() {
    let text = r#"{"format":"roalt-performance","version":1,"settings":{"fpsCap":15,"adaptive":{"enabled":true,"background":{"cpuCap":25,"eco":true,"affinity":1}}}}"#;
    let p = parse(text, &Settings::default()).unwrap();
    assert_eq!(p.adaptive.unwrap().background.affinity, None);
    let json = serde_json::to_value(
        parse(r#"{"format":"roalt-performance","version":1,"settings":{"fpsCap":15}}"#, &Settings::default()).unwrap(),
    )
    .unwrap();
    assert_eq!(json, serde_json::json!({ "fpsCap": 15 }), "no nulls for the UI to save");
}

#[test]
fn carries_only_performance_settings() {
    let text = r#"{"format":"roalt-performance","version":1,"settings":{"fpsCap":15,"launchArgs":"--evil","panicHotkey":"Ctrl+A","previewFps":45},"extra":1}"#;
    let p = parse(text, &Settings::default()).unwrap();
    assert_eq!(
        p,
        Profile { fps_cap: Some(15), ..Default::default() },
        "unknown keys and a bad preview rate are dropped"
    );
    let patch = patch_of(&p);
    assert!(patch.launch_args.is_none() && patch.panic_hotkey.is_none());
}

#[test]
fn specs_fit_fewer_clients_as_presets_get_heavier() {
    let (r, source) = spec_rooms(16_384.0, 3_072.0, 12, 0.5, &NO_TUNER, &MeasuredRooms::new());
    assert_eq!(source, PresetSources::default());
    assert_eq!(r.max_alts, 18);
    assert_eq!(r.balanced, 12);
    assert_eq!(r.defaults, 7);
    assert!(r.max_alts >= r.balanced && r.balanced >= r.defaults);
}

#[test]
fn specs_of_a_full_pc_fit_none() {
    let none = MeasuredRooms::new();
    assert_eq!(spec_rooms(8_192.0, 8_000.0, 4, 0.0, &NO_TUNER, &none).0, PresetRooms::default());
    assert_eq!(spec_rooms(16_384.0, 0.0, 4, 4.0, &NO_TUNER, &none).0, PresetRooms::default(), "the CPU is full");
    assert_eq!(spec_rooms(0.0, 0.0, 0, 0.0, &NO_TUNER, &none).0, PresetRooms::default(), "nothing read");
}

const NO_TUNER: [Option<(f64, f64)>; 3] = [None; 3];

#[test]
fn a_measured_preset_replaces_only_its_guess_on_the_same_pc() {
    let m = Measured { per_mb: 1_000.0, per_cores: 0.5, at: 1, ram_mb: 16_384.0, cores: 12 };
    let rooms = MeasuredRooms::from([("maxAlts".to_owned(), m)]);
    let bench = PresetSources { max_alts: RoomSource::Bench, ..PresetSources::default() };
    let (guessed, _) = spec_rooms(16_384.0, 3_072.0, 12, 0.5, &NO_TUNER, &MeasuredRooms::new());
    let (r, source) = spec_rooms(16_384.0, 3_072.0, 12, 0.5, &NO_TUNER, &rooms);
    assert_eq!(source, bench);
    assert_eq!(r.max_alts, 10, "RAM: (0.85 * 16384 - 3072) / 1000");
    assert_eq!((r.balanced, r.defaults), (guessed.balanced, guessed.defaults));
    let close = spec_rooms(16_100.0, 3_072.0, 12, 0.5, &NO_TUNER, &rooms);
    assert_eq!(close.1, bench, "within 2 % of the RAM");
    for (ram, cores) in [(32_768.0, 12), (16_384.0, 16)] {
        let (other, source) = spec_rooms(ram, 3_072.0, cores, 0.5, &NO_TUNER, &rooms);
        assert_eq!(source, PresetSources::default(), "{ram} MB, {cores} threads: another PC");
        assert_eq!(other, spec_rooms(ram, 3_072.0, cores, 0.5, &NO_TUNER, &MeasuredRooms::new()).0);
    }
    let zero = MeasuredRooms::from([("maxAlts".to_owned(), Measured { per_mb: 0.0, ..m })]);
    assert_eq!(spec_rooms(16_384.0, 3_072.0, 12, 0.5, &NO_TUNER, &zero).1, PresetSources::default());
}

#[test]
fn the_tuner_beats_the_benchmark_which_beats_the_guess() {
    let m = Measured { per_mb: 1_000.0, per_cores: 0.5, at: 1, ram_mb: 16_384.0, cores: 12 };
    let rooms = MeasuredRooms::from([("maxAlts".to_owned(), m), ("balanced".to_owned(), m)]);
    let tuner = [Some((500.0, 0.25)), None, None];
    let (r, source) = spec_rooms(16_384.0, 3_072.0, 12, 0.5, &tuner, &rooms);
    assert_eq!(
        source,
        PresetSources { max_alts: RoomSource::Tuner, balanced: RoomSource::Bench, defaults: RoomSource::Guess }
    );
    assert_eq!(r.max_alts, 21, "RAM: (0.85 * 16384 - 3072) / 500");
    assert_eq!(r.balanced, 10);
    assert_eq!(r.defaults, spec_rooms(16_384.0, 3_072.0, 12, 0.5, &NO_TUNER, &MeasuredRooms::new()).0.defaults);
    let (r, source) = spec_rooms(32_768.0, 3_072.0, 16, 0.5, &tuner, &rooms);
    assert_eq!(source.max_alts, RoomSource::Tuner, "the Tuner's costs are this PC's already");
    assert!(r.max_alts > 0);
}

#[test]
fn measured_rooms_saved_before_the_tuner_still_read() {
    let old = r#"{"maxAlts":{"per_mb":1000.0,"per_cores":0.5,"at":1700000000000,"ram_mb":16384.0,"cores":12}}"#;
    let rooms: MeasuredRooms = serde_json::from_str(old).unwrap();
    assert_eq!(
        rooms["maxAlts"],
        Measured { per_mb: 1_000.0, per_cores: 0.5, at: 1_700_000_000_000, ram_mb: 16_384.0, cores: 12 }
    );
    assert_eq!(spec_rooms(16_384.0, 3_072.0, 12, 0.5, &NO_TUNER, &rooms).1.max_alts, RoomSource::Bench);
}

#[test]
fn only_two_clients_with_costs_are_worth_saving() {
    let b = pc(8, 16.0, 2, 1_200.0, 0.4);
    assert!(worth_saving(&b));
    assert!(!worth_saving(&Bench { clients: 1, ..b.clone() }));
    assert!(!worth_saving(&Bench { per_mb: 0.0, ..b.clone() }));
    assert!(!worth_saving(&Bench { per_cores: 0.0, ..b }));
}

#[test]
fn measured_rooms_round_trip() {
    let rooms = MeasuredRooms::from([(
        "balanced".to_owned(),
        Measured { per_mb: 900.5, per_cores: 0.25, at: 1_700_000_000_000, ram_mb: 16_302.4, cores: 8 },
    )]);
    let back: MeasuredRooms = serde_json::from_str(&serde_json::to_string(&rooms).unwrap()).unwrap();
    assert_eq!(back, rooms);
}

#[test]
fn small_video_memory_is_integrated() {
    assert!(integrated(128.0));
    assert!(integrated(0.0));
    assert!(!integrated(4_096.0));
}

fn pc(cores: u32, ram_gb: f64, clients: u32, per_mb: f64, per_cores: f64) -> Bench {
    Bench {
        cores,
        ram_mb: ram_gb * 1024.0,
        clients,
        background: clients,
        per_mb,
        peak_private_mb: per_mb * 1.3,
        per_cores,
        other_mb: 1500.0,
        other_cores: 0.5,
        ..Bench::default()
    }
}

fn find(a: &Advice, id: SuggestionId) -> Option<&Profile> {
    a.suggestions.iter().find(|s| s.id == id).map(|s| &s.profile)
}

#[test]
fn plenty_of_room_caps_fps_and_spreads() {
    let a = suggest(&pc(16, 32.0, 2, 1000.0, 0.5), &Settings::default(), None);
    assert_eq!((a.n, a.tier), (2, Tier::Light));
    assert_eq!(find(&a, SuggestionId::FpsCap).unwrap().fps_cap, Some(60));
    assert!(find(&a, SuggestionId::AutoSpread).is_some());
    for id in [
        SuggestionId::FairCap,
        SuggestionId::MemThrottle,
        SuggestionId::MemRestart,
        SuggestionId::Adaptive,
        SuggestionId::PreviewFps,
    ] {
        assert!(find(&a, id).is_none(), "{id:?}");
    }
}

#[test]
fn over_the_limit_turns_on_the_heavy_ones() {
    let a = suggest(&pc(4, 8.0, 6, 1000.0, 0.5), &Settings::default(), None);
    assert_eq!(a.tier, Tier::Over);
    assert_eq!(find(&a, SuggestionId::FpsCap).unwrap().fps_cap, Some(10));
    let tiny = find(&a, SuggestionId::TinyOnLaunch).unwrap();
    assert_eq!((tiny.micro_width, tiny.micro_height), (Some(240), Some(180)));
    assert_eq!(find(&a, SuggestionId::MinimizeOnLaunch).unwrap().minimize_on_launch, Some(true));
    assert_eq!(find(&a, SuggestionId::MuteOnLaunch).unwrap().mute_on_launch, Some(true));
    assert_eq!(find(&a, SuggestionId::Adaptive).unwrap().adaptive.unwrap().background.cpu_cap, Some(10));
    assert!(find(&a, SuggestionId::FairCap).is_some());
    assert_eq!(find(&a, SuggestionId::TrimEveryMin).unwrap().trim_every_min, Some(15));
    assert!(find(&a, SuggestionId::MemThrottle).unwrap().mem_throttle.unwrap().mb >= 512);
    assert!(find(&a, SuggestionId::MemRestart).is_none(), "under all the RAM, no long-run crashes");
    assert_eq!(find(&a, SuggestionId::PreviewFps).unwrap().preview_fps, Some(0), "previews Off");
    assert!(find(&a, SuggestionId::AutoSpread).is_none(), "4 cores can't give 6 clients two each");
}

#[test]
fn a_busy_gpu_lowers_the_fps_cap_a_step() {
    let b = Bench { gpu_peak: Some(85.0), ..pc(16, 32.0, 2, 1000.0, 0.5) };
    let a = suggest(&b, &Settings::default(), None);
    let s = a.suggestions.iter().find(|s| s.id == SuggestionId::FpsCap).unwrap();
    assert_eq!((s.profile.fps_cap, s.params.get("gpu")), (Some(30), Some(&85.0)));
}

#[test]
fn refused_caps_get_no_fair_cap_but_pinning() {
    let b = Bench { caps: Caps::Refused, ..pc(4, 8.0, 6, 1000.0, 0.5) };
    let a = suggest(&b, &Settings::default(), None);
    assert!(find(&a, SuggestionId::FairCap).is_none());
    assert_eq!(find(&a, SuggestionId::Adaptive).unwrap().adaptive.unwrap().background.cpu_cap, None);
    assert!(find(&a, SuggestionId::AutoSpread).is_some());
    assert!(find(&a, SuggestionId::MemThrottle).is_none(), "it holds by a CPU cap");
}

#[test]
fn the_throttle_stays_under_a_restart_limit_thats_on() {
    let v = Settings { mem_restart_mb: 2048, ..Settings::default() };
    let b = Bench { mem_restarts: 1, peak_private_mb: 2000.0, ..pc(16, 32.0, 2, 1000.0, 0.5) };
    let mb = find(&suggest(&b, &v, None), SuggestionId::MemThrottle).unwrap().mem_throttle.unwrap().mb;
    assert!((512..2048).contains(&mb), "{mb}");
    let v = Settings { mem_restart_mb: 600, ..Settings::default() };
    assert!(find(&suggest(&b, &v, None), SuggestionId::MemThrottle).is_none(), "no room under it");
}

#[test]
fn memory_restarts_seen_throttle_and_trim_but_long_crashes_restart() {
    let b = Bench { mem_restarts: 2, ..pc(16, 32.0, 2, 1000.0, 0.5) };
    let a = suggest(&b, &Settings::default(), None);
    assert_eq!(find(&a, SuggestionId::TrimEveryMin).unwrap().trim_every_min, Some(15));
    assert!(find(&a, SuggestionId::MemThrottle).is_some());
    assert!(find(&a, SuggestionId::MemRestart).is_none(), "its own restarts don't justify restarts");

    let b = Bench { long_crashes: 2, ..pc(4, 8.0, 6, 3000.0, 0.5) };
    let a = suggest(&b, &Settings::default(), None);
    let throttle = find(&a, SuggestionId::MemThrottle).unwrap().mem_throttle.unwrap().mb;
    let restart = find(&a, SuggestionId::MemRestart).unwrap().mem_restart_mb.unwrap();
    assert!(restart >= throttle + 512 && (512..=65_536).contains(&throttle) && (512..=65_536).contains(&restart));
}

#[test]
fn a_window_layout_gets_no_tiny() {
    let v = Settings { window_layout: WindowLayout::Fit, ..Settings::default() };
    assert!(find(&suggest(&pc(4, 8.0, 6, 1000.0, 0.5), &v, None), SuggestionId::TinyOnLaunch).is_none());
}

#[test]
fn stronger_settings_stay() {
    let v = Settings { fps_cap: 5, trim_every_min: 5, ..Settings::default() };
    let a = suggest(&pc(4, 8.0, 6, 1000.0, 0.5), &v, None);
    assert!(find(&a, SuggestionId::FpsCap).is_none() && find(&a, SuggestionId::TrimEveryMin).is_none());
}

#[test]
fn room_never_goes_negative_nor_divides_by_zero() {
    let b = Bench { other_mb: 30_000.0, ..pc(8, 16.0, 2, 1000.0, 0.0) };
    let a = suggest(&b, &Settings::default(), Some(3));
    assert_eq!((a.n, a.room), (3, Some(0)));
    assert!(a.ram_ratio.is_finite() && a.cpu_ratio.is_finite());
    let a = suggest(&Bench::default(), &Settings::default(), Some(0));
    assert_eq!((a.n, a.room), (1, None));
    assert!(a.ram_ratio.is_finite() && a.cpu_ratio.is_finite());
}

#[test]
fn every_suggestion_on_any_pc_is_valid() {
    let v = Settings::default();
    for cores in [2, 4, 8, 16, 32] {
        for ram_gb in [4.0, 8.0, 16.0, 64.0] {
            for per_mb in [300.0, 1000.0, 2000.0, 4000.0] {
                for caps in [Caps::Works, Caps::Refused, Caps::Unknown] {
                    for n in 1..=40 {
                        let b = Bench {
                            caps,
                            gpu_peak: Some(f64::from(n) * 3.0),
                            mem_restarts: n % 2,
                            long_crashes: n % 3,
                            ..pc(cores, ram_gb, n, per_mb, 0.4)
                        };
                        let a = suggest(&b, &v, None);
                        let mut all = v.clone();
                        for s in &a.suggestions {
                            check(&s.profile, &v).unwrap();
                            all = applied(&s.profile, &all).unwrap();
                            assert!(s.profile.adaptive.is_none_or(|a| a.background.affinity.is_none()));
                            assert!(s.profile.fps_cap.is_none_or(|f| f % 5 == 0));
                            assert!(s.profile.preview_fps.is_none_or(|f| PREVIEW_FPS.contains(&f)));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_benchmark_splits_background_from_free() {
    use crate::model::{ClientMetrics, SystemUsage};
    let m = |cpu, mb, gpu| ClientMetrics {
        instance_id: String::new(),
        pid: 1,
        cpu_pct: Some(cpu),
        memory_mb: mb,
        private_mb: mb * 2.0,
        read_bps: None,
        write_bps: None,
        gpu_pct: gpu,
        gpu_mem_mb: None,
        fps: None,
        fps_low: None,
        frame_why: None,
    };
    let round = |gpu| Round {
        games: vec![(m(5.0, 1000.0, gpu), true), (m(20.0, 2000.0, Some(30.0)), false)],
        clients_mb: 3000.0,
        clients_cpu: 25.0,
        system: SystemUsage { cpu_pct: Some(40.0), mem_used_mb: 7000.0, mem_total_mb: 16_384.0 },
    };
    let b = measured(&[round(Some(10.0)), round(None)], 8);
    assert_eq!((b.clients, b.background, b.ram_mb), (2, 1, 16_384.0));
    assert_eq!((b.per_mb, b.peak_private_mb), (1500.0, 4000.0));
    assert!((b.per_cores - 0.4).abs() < 1e-9, "the background client's 5 % of 8 cores");
    assert!((b.free_cores - 1.6).abs() < 1e-9, "the played client's 20 % of 8 cores");
    assert!((b.other_cores - 1.2).abs() < 1e-9 && b.other_mb == 4000.0);
    assert_eq!(b.gpu_peak, Some(40.0));
    assert_eq!(measured(&[], 8).per_mb, 0.0);
}

#[test]
fn the_played_clients_cpu_counts() {
    use crate::model::{ClientMetrics, SystemUsage};
    let m = |cpu| ClientMetrics {
        instance_id: String::new(),
        pid: 1,
        cpu_pct: Some(cpu),
        memory_mb: 500.0,
        private_mb: 600.0,
        read_bps: None,
        write_bps: None,
        gpu_pct: None,
        gpu_mem_mb: None,
        fps: None,
        fps_low: None,
        frame_why: None,
    };
    let mut games = vec![(m(50.0), false)];
    games.extend((0..5).map(|_| (m(5.0), true)));
    let round = Round {
        games,
        clients_mb: 3000.0,
        clients_cpu: 75.0,
        system: SystemUsage { cpu_pct: Some(85.0), mem_used_mb: 8000.0, mem_total_mb: 65_536.0 },
    };
    let b = measured(&[round], 4);
    let a = suggest(&b, &Settings::default(), None);
    assert_eq!(a.tier, Tier::Over, "{}", a.cpu_ratio);
    assert_eq!(a.room, Some(6), "1 played + (3.4 - 0.4 - 2) / 0.2 background");
}

#[test]
fn fewer_clients_than_played_count_only_the_kept_ones() {
    let b = Bench { free_cores: 2.0, background: 2, ..pc(4, 64.0, 4, 500.0, 0.5) };
    let a = suggest(&b, &Settings::default(), Some(1));
    assert!((a.cpu_ratio - (1.0 + 0.5) / 4.0).abs() < 1e-9, "{}", a.cpu_ratio);
    let a = suggest(&b, &Settings::default(), Some(3));
    assert!((a.cpu_ratio - (2.0 + 0.5 + 0.5) / 4.0).abs() < 1e-9, "{}", a.cpu_ratio);
}

fn crash(
    account_id: i64,
    kind: crate::model::CrashKind,
    at: i64,
    minutes: i64,
    reason: Option<&str>,
    place_id: Option<i64>,
) -> crate::model::Crash {
    crate::model::Crash {
        id: 0,
        instance_id: String::new(),
        account_id,
        kind,
        at,
        uptime_ms: minutes * 60_000,
        reason: reason.map(str::to_owned),
        place_id,
        has_log: false,
        verdict: None,
        advice: None,
    }
}

#[test]
fn two_idle_kicks_in_one_game_offer_anti_afk_under_their_median() {
    use crate::model::{AntiAfk, CrashKind::Disconnect};
    let now = 10 * INSIGHT_WINDOW_MS;
    let kick = |minutes, reason| crash(1, Disconnect, now - 1000, minutes, Some(reason), Some(42));
    let two = [kick(10, "Sending disconnect with reason: 267"), kick(12, "Disconnection Notification. Reason: 267")];
    let v = Settings::default();
    let got = insights(&two, &[], &v, now, &[]);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].id, got[0].key.as_str(), got[0].place_id), (InsightId::IdleKick, "idleKick:42", Some(42)));
    assert_eq!(got[0].anti_afk, Some(AntiAfk { enabled: true, interval_min: 9 }));
    assert_eq!((got[0].params["n"], got[0].params["minutes"]), (2.0, 11.0));

    let on = Settings { anti_afk: AntiAfk { enabled: true, interval_min: 5 }, ..Settings::default() };
    assert!(insights(&two, &[], &on, now, &[]).is_empty(), "anti-AFK already presses in time");
    let slow = Settings { anti_afk: AntiAfk { enabled: true, interval_min: 15 }, ..Settings::default() };
    assert_eq!(insights(&two, &[], &slow, now, &[])[0].anti_afk, Some(AntiAfk { enabled: true, interval_min: 9 }));
    assert!(insights(&two[..1], &[], &v, now, &[]).is_empty(), "one kick");
    let other = [kick(10, "Sending disconnect with reason: 279"), kick(12, "Sending disconnect with reason: 279")];
    assert!(insights(&other, &[], &v, now, &[]).is_empty(), "not a game kick");
    let old = two.clone().map(|c| crate::model::Crash { at: now - INSIGHT_WINDOW_MS - 1, ..c });
    assert!(insights(&old, &[], &v, now, &[]).is_empty(), "older than a week");
    assert!(insights(&two, &[], &v, now, &["idleKick:42".into()]).is_empty(), "dismissed");
    let quick = [kick(1, "Sending disconnect with reason: 267"), kick(2, "Sending disconnect with reason: 267")];
    assert_eq!(insights(&quick, &[], &v, now, &[])[0].anti_afk, Some(AntiAfk { enabled: true, interval_min: 1 }));
    for c in insights(&quick, &[], &v, now, &[]).iter().chain(&got).filter_map(|i| i.anti_afk) {
        assert!((1..=19).contains(&c.interval_min));
    }
}

#[test]
fn three_memory_restarts_in_a_group_offer_its_accounts_the_lighter_profile() {
    use crate::model::CrashKind::{Crash, Mem};
    let now = 10 * INSIGHT_WINDOW_MS;
    let v = Settings { low_graphics: false, ..Settings::default() };
    let accounts = vec![(1, vec![7]), (2, vec![7, 8]), (3, vec![8]), (4, vec![])]
        .into_iter()
        .map(|(id, g)| (id, g, None))
        .collect::<Vec<_>>();
    let three =
        [crash(1, Mem, now, 300, None, None), crash(2, Mem, now, 300, None, None), crash(1, Mem, now, 300, None, None)];
    let got = insights(&three, &accounts, &v, now, &[]);
    assert_eq!(got.len(), 1);
    let i = &got[0];
    assert_eq!(
        (i.id, i.key.as_str(), i.group_id, i.account_ids.as_slice()),
        (InsightId::GroupMemory, "groupMem:7", Some(7), &[1, 2][..])
    );
    assert_eq!(i.params["n"], 3.0);
    let p = i.profile.as_ref().unwrap();
    check(p, &v).unwrap();
    assert_eq!(
        (p.low_graphics, p.lighter_rendering, p.render_flags.map(|f| f.texture)),
        (Some(true), Some(true), Some(TextureQuality::Lowest))
    );

    assert!(insights(&three[..2], &accounts, &v, now, &[]).is_empty(), "two");
    let crashes = three.clone().map(|c| crate::model::Crash { kind: Crash, ..c });
    assert!(insights(&crashes, &accounts, &v, now, &[]).is_empty(), "not memory restarts");
    assert!(insights(&three, &accounts, &v, now, &["groupMem:7".into()]).is_empty(), "dismissed");
    let fixed: Vec<_> = accounts.iter().map(|(id, g, _)| (*id, g.clone(), Some(p.clone()))).collect();
    assert!(insights(&three, &fixed, &v, now, &[]).is_empty(), "already lighter");
    assert!(insights(&three, &accounts, &Settings::default(), now, &[]).is_empty(), "Settings already lighter");
}

#[test]
fn dismissing_keeps_the_newest_hundred_once_each() {
    let many: Vec<String> = (0..MAX_DISMISSED).map(|i| i.to_string()).collect();
    let kept = dismiss(many, "5".into());
    assert_eq!((kept.len(), kept.last().map(String::as_str)), (MAX_DISMISSED, Some("5")));
    let kept = dismiss(kept, "new".into());
    assert_eq!((kept.len(), kept[0].as_str(), kept.last().map(String::as_str)), (MAX_DISMISSED, "1", Some("new")));
}
