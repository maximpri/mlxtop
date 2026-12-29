// SPDX-License-Identifier: MIT
use super::*;
use crate::advisor::HardwareBudget;

fn sample(cards: &[&Board], t: u64) -> Sample {
    super::sample(cards, t, Platform::Linux, Default::default())
}

fn config(spec: &str) -> Fleet {
    let mut args = vec!["--simulate-nvidia".into()];
    args.extend(spec.split_whitespace().map(str::to_owned));
    args.push("--once".into());
    let result = parse(&mut args).unwrap().unwrap();
    assert_eq!(args, ["--once"]);
    result
}

#[test]
fn old_count_and_profile_forms() {
    assert_eq!(list().lines().count(), PROFILES.len() + 3);
    for spec in [
        "0",
        "17",
        "two",
        "1x4090,16xh100",
        "0x4090",
        "abc 2",
        "2x4090,",
        "h100 0",
        "1xH100,1xfake",
    ] {
        let mut args = vec!["--simulate-nvidia".into()];
        args.extend(spec.split_whitespace().map(str::to_owned));
        assert!(parse(&mut args).is_err());
    }
    assert_eq!(config("4"), config("A6000 4"));
    assert_eq!(config("4x4090"), config("rtx-4090 4"));
    assert_eq!(config("4 H100"), config("H100 4"));
    let s = sample(&config("4"), 12);
    assert_eq!(s.gpus.len(), 4);
    assert!(s.has_discrete_gpus());
    assert_ne!(s.gpus[0].utilization, s.gpus[1].utilization);
    assert_eq!(HardwareBudget::from_sample(&s).budget_bytes, 192 << 30);
    assert_eq!(sample(&config("1"), 43).llm_active_requests, Some(0));
}
#[test]
fn every_profile_stays_inside_its_limits() {
    for board in PROFILES {
        assert!(list().contains(board.id));
        let mut count = 0;
        for t in 0..48 {
            let s = sample(&[board], t);
            let g = &s.gpus[0];
            assert_eq!(simulated(g), Some(board));
            assert_eq!(g.total, Some(board.gib << 30));
            assert!(g.used.unwrap() <= g.total.unwrap());
            assert_eq!(
                g.used.unwrap(),
                g.limits.processes.iter().map(|p| p.1).sum::<u64>()
            );
            assert!(g.limits.power_mw.unwrap() <= board.watts * 1000);
            assert!(g.limits.clock_mhz.unwrap() <= board.boost);
            assert_eq!(
                HardwareBudget::from_sample(&s).peak_gb_s,
                Some(board.bandwidth as f64)
            );
            if let Some(first) = s.llm_requests.first() {
                assert!(first.output.unwrap() >= count);
                count = first.output.unwrap();
            }
        }
    }
}

#[test]
fn mixed_vram_and_speed_follow_the_limiting_card() {
    let s = sample(&config("2x4090,1xH100"), 8);
    let h = HardwareBudget::from_sample(&s);
    assert_eq!(h.budget_bytes, 72 << 30);
    assert_eq!(h.discrete_vram_bytes, Some(128 << 30));
    assert!(h.chip_label.contains("mixed"));
    assert_eq!(s.gpus[2].total, Some(80 << 30));
    assert!(s.llm_generation_tps < sample(&config("3xh100"), 8).llm_generation_tps);
    assert_eq!(
        s.llm_generation_tps,
        sample(&config("3x4090"), 8).llm_generation_tps
    );
    assert_eq!(sample(&config("5080 1"), 8).llm_model_size, Some(5 << 30));
}

#[test]
fn previews_follow_the_target_collectors() {
    for (name, target) in [("linux", Platform::Linux), ("windows", Platform::Windows)] {
        let mut args = vec![
            "--simulate-nvidia".into(),
            "2x4090,1xh100".into(),
            "--simulate-platform".into(),
            name.into(),
        ];
        assert_eq!(platform(&mut args).unwrap(), target);
        let cards = parse(&mut args).unwrap().unwrap();
        assert!(args.is_empty());
        let s = super::sample(&cards, 12, target, Default::default());
        let linux = target == Platform::Linux;
        assert_eq!(s.linux_file_paging, linux);
        assert_eq!(s.paging_unavailable, !linux);
        assert_eq!(s.disk.read.is_some(), linux);
        assert_eq!(s.gpus[2].limits.processes.is_empty(), !linux);
        assert_eq!(s.llm_processes.len(), 3);
        assert_eq!(s.llm_prefill_tps, Some(2048.));
        assert_eq!(s.llm_cache_interval_efficiency, Some(50.));
        assert_eq!(crate::gpu_workload::prompt(&s), Some(12288));
        let mut app = crate::tests::test_app(0);
        app.collector.platform = target;
        app.collector.current = s;
        for (w, h) in [(80, 24), (166, 42)] {
            let screen = crate::tests::render_app(&app, w, h);
            for label in [
                "GPU devices",
                "RTX 4090",
                "H100",
                "generation",
                "prefill",
                "KV cache",
                "requests",
            ] {
                assert!(screen.contains(label), "{name} {label}\n{screen}");
            }
            assert!(!screen.contains("compression"), "{screen}");
        }
    }
    assert!(platform(&mut vec!["--simulate-platform".into(), "windows".into()]).is_err());
    assert!(platform(&mut vec![
        "--simulate-platform".into(),
        "bad".into(),
        "--simulate-nvidia".into(),
        "4".into()
    ])
    .is_err());
}

#[test]
fn six_card_blackwell_mix_uses_the_workstation_profile() {
    let cards = config("4x5090,2x6000");
    assert_eq!(cards, config("4x5090,2xpro6000"));
    assert_ne!(config("6000 2"), config("a6000 2"));
    assert_eq!(config("6000 2"), config("2xrtx-pro-6000"));
    assert!(list().contains("alias 6000"));
    let s = sample(&cards, 20);
    assert_eq!(s.gpus.len(), 6);
    assert_eq!(s.gpus[4].total, Some(96 << 30));
    assert_eq!(
        HardwareBudget::from_sample(&s).discrete_vram_bytes,
        Some(320 << 30)
    );
    assert_eq!(HardwareBudget::from_sample(&s).budget_bytes, 192 << 30);
}

#[test]
fn platform_memory_accounting_matches_paging_and_kv_across_two_cycles() {
    for target in [Platform::Linux, Platform::Windows] {
        for spec in [
            "1x5080",
            "1x4090",
            "2x5090,2x6000",
            "4x5090,2x6000",
            "16xb200",
        ] {
            let fleet = config(spec);
            let mut previous = 0i64;
            for t in 1..=96 {
                let s = super::sample(&fleet, t, target, Default::default());
                assert_eq!(s.swap_growth, s.swap_used as i64 - previous);
                previous = s.swap_used as i64;
                assert!(s.swap_used <= s.swap_total);
                assert_eq!(s.swap_total, 8 << 30);
                let used = crate::memory_composition::segments(&s).unwrap();
                assert_eq!(used.iter().sum::<u64>(), s.total_memory);
                let avail = used[3] + used[4];
                assert_eq!(s.availability, Some((100 * avail / s.total_memory) as u8));
                assert_eq!(
                    s.llm_rss,
                    s.llm_processes.iter().map(|p| p.rss).sum::<u64>()
                );
                if target == Platform::Linux {
                    assert_eq!(s.swap_growth, s.swap_out as i64 - s.swap_in as i64);
                    let vram = s.runtime_vram().unwrap();
                    let used = s.gpus.iter().map(|g| g.used.unwrap()).sum::<u64>();
                    assert_eq!(used, vram + ((fleet.len() as u64) << 30));
                    assert!(vram > s.llm_model_size.unwrap());
                } else {
                    assert!(!s.paging_measured());
                    assert_eq!((s.swap_in, s.swap_out, s.runtime_vram()), (0, 0, None));
                }
                assert!(
                    (0.0..=1.0).contains(&s.llm_extras.kv_occupancy_ratio.unwrap()),
                    "{t} {spec}"
                );
                if (24..=31).contains(&(t % 48)) {
                    assert!(s.memory_tight());
                    assert_eq!(s.swap_growth, 256 << 20);
                } else if (35..=42).contains(&(t % 48)) {
                    assert_eq!(s.swap_growth, -(256 << 20));
                } else {
                    assert_eq!(s.swap_growth, 0);
                }
            }
        }
    }
}

#[test]
fn runtime_vram_needs_matching_unambiguous_device_rows() {
    let mut s = sample(&config("2x5090,2x6000"), 24);
    assert_eq!(s.llm_rss, 4 << 30);
    assert_eq!(s.runtime_vram(), Some(63 << 29));
    assert_eq!(
        crate::gpu::memory_totals(&s.gpus),
        Some((71 << 29, 256 << 30))
    );
    let row = s.gpus[1].limits.processes[0];
    s.gpus[1].limits.processes.push(row);
    assert_eq!(s.runtime_vram(), None);
    s.gpus[1].limits.processes.pop();
    s.gpus[1].limits.processes[0].0 = 8100;
    assert_eq!(s.runtime_vram(), Some(63 << 29));
    s.gpus[1].limits.processes.clear();
    assert_eq!(s.runtime_vram(), None);
}

#[test]
fn preview_selects_a_specific_poll_without_relabeling_or_fabricating_recorded_measurements() {
    let parse_preview =
        |s: &str| Preview::parse(&mut s.split_whitespace().map(str::to_owned).collect());
    for bad in [
        "--simulate-at 1",
        "--simulate-nvidia 4 --simulate-at 49",
        "--simulate-nvidia 4 --simulate-at 0",
        "--simulate-recording file",
        "--simulate-recording file --simulate-platform linux --simulate-nvidia 4",
        "--simulate-recording file --simulate-platform linux --record output",
    ] {
        assert!(parse_preview(bad).is_err(), "{bad}");
    }
    let preview =
        parse_preview("--simulate-nvidia 4x5090,2x6000 --simulate-platform linux --simulate-at 29")
            .unwrap()
            .unwrap();
    let s = preview.next(&Sample::default(), Default::default());
    assert_eq!((s.sequence, s.swap_out), (29, 256 << 20));
    assert!(preview.immediate());
    let mut t = preview.next(&s, Default::default());
    t.gpus[0].used = Some(12345);
    t.gpus[1].used = Some(12345);
    t.gpus[0].uuid = "GPU-driver-uuid".into();
    t.gpus[0].utilization = None;
    t.swap_in = 56789;
    let mut file = Vec::new();
    for frame in [s, t] {
        serde_json::to_writer(&mut file, &frame).unwrap();
        file.push(b'\n');
    }
    let captured = Preview {
        target: Platform::Linux,
        source: Source::Recorded(read_recording(&file[..], Platform::Linux).unwrap()),
        first: None,
    };
    let one = captured.next(&Sample::default(), Default::default());
    assert!(!captured.finished(one.sequence));
    let two = captured.next(&one, Default::default());
    assert!(captured.finished(two.sequence));
    assert_eq!(two.gpus[0].used, Some(12345));
    assert_eq!(two.gpus[0].utilization, None);
    assert_eq!(two.swap_in, 56789);
    assert!(two.llm_processes.is_empty());
    // The second frame has inconsistent device totals, so a recorded
    // allocation cannot be used to fill the gap.
    assert_eq!(one.runtime_vram(), Some(117 << 28));
    assert_eq!(two.runtime_vram(), None);
    file.extend_from_slice(b"bad\n");
    assert!(read_recording(&file[..], Platform::Linux).is_err());
    assert!(read_recording(&b"{}"[..], Platform::Linux).is_err());
}

#[test]
fn simulated_clock_and_cache_deltas_match_the_displayed_rates() {
    let cards = config("4x5090,2x6000");
    let mut before = sample(&cards, 1);
    for t in 2..=96 {
        let s = sample(&cards, t);
        assert_eq!(s.ts.unwrap() - before.ts.unwrap(), 1000);
        assert!(s.llm_requests.iter().all(|r| r.observed_at == s.wall_at()));
        let utc = s.ts.unwrap() / 1000;
        assert_eq!(
            s.updated,
            format!(
                "{:02}:{:02}:{:02}",
                utc / 3600 % 24,
                utc / 60 % 60,
                utc % 60
            )
        );
        assert_eq!(s.utc_offset, Some(0));
        let (now, then) = (s.ssd_cache.unwrap(), before.ssd_cache.unwrap());
        assert_eq!(s.disk.loads, now.loads - then.loads);
        assert_eq!(s.disk.saves, now.saves - then.saves);
        assert_eq!(s.disk.evictions, now.evictions - then.evictions);
        assert_eq!(
            now.used + (s.disk.evictions << 21),
            then.used + s.disk.write.unwrap()
        );
        assert_eq!(s.disk.write.unwrap(), s.disk.saves << 21);
        assert_eq!(
            s.disk.read.unwrap(),
            (s.disk.loads << 21)
                + if s.llm_prefill_tps == Some(2048.) {
                    64 << 20
                } else {
                    0
                }
        );
        before = s;
    }
}

#[test]
fn replay_requires_the_right_gpu_family() {
    let mut args = vec!["--simulate-mac".into()];
    let preview = Preview::parse(&mut args).unwrap().unwrap();
    let mac = preview.next(&Sample::default(), Default::default());
    let file = serde_json::to_vec(&mac).unwrap();
    assert!(read_recording(&file[..], Platform::MacOs).unwrap()[0].apple_gpu());
    assert!(read_recording(&file[..], Platform::Linux).is_err());
    let cards = serde_json::to_vec(&sample(&config("2x4090"), 24)).unwrap();
    assert!(read_recording(&cards[..], Platform::MacOs).is_err());
}
