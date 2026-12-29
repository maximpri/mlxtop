// SPDX-License-Identifier: MIT
use super::*;
use crate::advisor::HardwareBudget;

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
