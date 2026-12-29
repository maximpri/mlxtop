// SPDX-License-Identifier: MIT
use super::*;
use crate::advisor::HardwareBudget;

fn sample(cards: &[&Board], t: u64) -> Sample {
    super::sample(cards, t, Platform::Linux)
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
        let s = super::sample(&cards, 12, target);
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
