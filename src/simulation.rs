// SPDX-License-Identifier: MIT
//! A deterministic, isolated GPU dashboard demonstration.
use crate::{
    domain::{RequestUsage, Sample, TelemetrySource},
    gpu::{Device, Limits, Vendor},
};
use std::sync::OnceLock;
pub(crate) static COUNT: OnceLock<u32> = OnceLock::new();

pub(crate) fn parse(args: &mut Vec<String>) -> Result<Option<u32>, String> {
    let Some(i) = args.iter().position(|a| a == "--simulate-nvidia") else {
        return Ok(None);
    };
    let n = args
        .get(i + 1)
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|v| (1..=16).contains(v))
        .ok_or("--simulate-nvidia needs a card count from 1 to 16")?;
    args.drain(i..=i + 1);
    if args.iter().any(|a| {
        !matches!(
            a.as_str(),
            "-1" | "--once" | "--json" | "-i" | "--interval" | "-n" | "--history" | "--help" | "-h"
        ) && a.parse::<u64>().is_err()
    }) {
        return Err(
            "simulation supports dashboard, interval, history and static reports only".into(),
        );
    }
    Ok(Some(n))
}

pub(crate) fn sample(n: u32, t: u64) -> Sample {
    let gib = 1u64 << 30;
    let cards: Vec<_> = (0..n)
        .map(|i| {
            let phase = (t % 48 + i as u64 * 3) % 48;
            let load = match phase {
                0..=7 => 20 + phase * 9,
                8..=35 => 96 - (phase * 7 + i as u64) % 14,
                36..=41 => 72 - (phase - 36) * 10,
                _ => 4,
            };
            let held = (25 + i as u64 % 4) * gib + load * gib / 9;
            Device {
                index: i,
                uuid: format!("SIM-NVIDIA-{i}"),
                vendor: Vendor::Nvidia,
                name: "SIM NVIDIA RTX A6000".into(),
                utilization: Some(load as u8),
                used: Some(held),
                total: Some(48 * gib),
                temperature: Some(35 + load / 3),
                throttle_reasons: None,
                unified: false,
                limits: Limits {
                    power_mw: Some(25000 + load * 2700),
                    power_cap_mw: Some(300000),
                    clock_mhz: Some(210 + load as u32 * 16),
                    clock_max_mhz: Some(1800),
                    memory_clock_mhz: Some(if load > 10 { 8001 } else { 405 }),
                    fan_target_percent: Some(30 + load as u32 / 3),
                    memory_busy: Some((load * 9 / 10) as u8),
                    link_gen: Some(if load > 10 { 4 } else { 1 }),
                    link_width: Some(16),
                    processes: vec![(8100 + i, held - gib), (9000, gib)],
                    ..Default::default()
                },
            }
        })
        .collect();
    let now = std::time::SystemTime::now();
    let provider = "vLLM";
    let model = "SIMULATED-32B";
    let phase = t % 48;
    let running = if phase >= 42 { 0 } else { 1 + phase / 12 };
    let requests = (0..running)
        .map(|i| RequestUsage {
            provider: provider.into(),
            model: model.into(),
            id: format!("sim-{}-{i}", t / 48),
            prompt: 4096 * (i + 1),
            output: Some((phase - i * 12) * 32),
            ..Default::default()
        })
        .collect();
    Sample {
        sequence: t,
        updated: "SIMULATION".into(),
        ts: crate::collector::epoch_millis(now),
        total_memory: 128 * gib,
        resident_memory: Some(42 * gib),
        availability: Some(67),
        pressure: "GREEN".into(),
        pressure_meaning: "normal".into(),
        gpu_util: crate::gpu::peak_utilization(&cards),
        gpus: cards,
        llm_provider: provider.into(),
        llm_status: if running > 0 { "processing" } else { "idle" }.into(),
        llm_count: 1,
        llm_model: model.into(),
        llm_model_size: Some(20 * gib),
        llm_source: TelemetrySource::Live,
        llm_observed_at: Some(now),
        llm_generation_tps: Some(32. * running as f64),
        llm_generation_tps_live: running > 0,
        llm_active_requests: Some(running),
        llm_requests: requests,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo() {
        for n in ["0", "17", "two"] {
            assert!(parse(&mut vec!["--simulate-nvidia".into(), n.into()]).is_err())
        }
        let mut a = vec!["--simulate-nvidia".into(), "4".into(), "--once".into()];
        assert_eq!(parse(&mut a).unwrap(), Some(4));
        assert_eq!(a, ["--once"]);
        let s = sample(4, 12);
        assert_eq!(s.gpus.len(), 4);
        assert!(s.has_discrete_gpus());
        assert_ne!(s.gpus[0].utilization, s.gpus[1].utilization);
        assert_eq!(
            crate::advisor::HardwareBudget::from_sample(&s).budget_bytes,
            192 << 30
        );
        assert_eq!(sample(1, 43).llm_active_requests, Some(0));
    }
}
