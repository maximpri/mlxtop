// SPDX-License-Identifier: MIT
//! A deterministic, isolated GPU dashboard demonstration.
use crate::{
    domain::{RequestUsage, Sample, TelemetrySource},
    gpu::{Device, Limits, Vendor},
};
use std::sync::OnceLock;
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Board {
    id: &'static str,
    name: &'static str,
    gib: u64,
    pub(crate) bandwidth: u64,
    watts: u64,
    boost: u32,
    gen: u8,
    fan: bool,
}
type Fleet = Vec<&'static Board>;
pub(crate) static FLEET: OnceLock<Fleet> = OnceLock::new();

// Nominal board limits. Clock traces are illustrative. See the linked specifications in the guide.
const PROFILES: &[Board] = &[
    Board {
        id: "a6000",
        name: "RTX A6000",
        gib: 48,
        bandwidth: 768,
        watts: 300,
        boost: 1800,
        gen: 4,
        fan: true,
    },
    Board {
        id: "3090",
        name: "RTX 3090",
        gib: 24,
        bandwidth: 936,
        watts: 350,
        boost: 1695,
        gen: 4,
        fan: true,
    },
    Board {
        id: "4090",
        name: "RTX 4090",
        gib: 24,
        bandwidth: 1008,
        watts: 450,
        boost: 2520,
        gen: 4,
        fan: true,
    },
    Board {
        id: "5080",
        name: "RTX 5080",
        gib: 16,
        bandwidth: 960,
        watts: 360,
        boost: 2620,
        gen: 5,
        fan: true,
    },
    Board {
        id: "5090",
        name: "RTX 5090",
        gib: 32,
        bandwidth: 1792,
        watts: 575,
        boost: 2410,
        gen: 5,
        fan: true,
    },
    Board {
        id: "pro6000",
        name: "RTX PRO 6000 Blackwell",
        gib: 96,
        bandwidth: 1792,
        watts: 600,
        boost: 2600,
        gen: 5,
        fan: true,
    },
    Board {
        id: "l40s",
        name: "L40S",
        gib: 48,
        bandwidth: 864,
        watts: 350,
        boost: 2520,
        gen: 4,
        fan: false,
    },
    Board {
        id: "a100",
        name: "A100 SXM 80GB",
        gib: 80,
        bandwidth: 2039,
        watts: 400,
        boost: 1410,
        gen: 4,
        fan: false,
    },
    Board {
        id: "h100",
        name: "H100 SXM 80GB",
        gib: 80,
        bandwidth: 3350,
        watts: 700,
        boost: 1980,
        gen: 5,
        fan: false,
    },
    Board {
        id: "h200",
        name: "H200 SXM 141GB",
        gib: 141,
        bandwidth: 4800,
        watts: 700,
        boost: 1980,
        gen: 5,
        fan: false,
    },
    Board {
        id: "b200",
        name: "B200 SXM 180GB",
        gib: 180,
        bandwidth: 8000,
        watts: 1000,
        boost: 1830,
        gen: 5,
        fan: false,
    },
];
pub(crate) fn list() -> String {
    let mut out = String::from("NVIDIA simulation · nominal limits per card\nID          VRAM       BW       CAP   MODEL\n");
    for p in PROFILES {
        out += &format!(
            "{:<9} {:>3} GiB {:>4} GB/s {:>4} W   {}\n",
            p.id, p.gib, p.bandwidth, p.watts, p.name
        );
    }
    out + "Examples    --simulate-nvidia h100 4   |   --simulate-nvidia 2x4090,1xh100"
}
fn board(name: &str) -> Result<&'static Board, String> {
    let normalized = name.to_ascii_lowercase().replace([' ', '-'], "");
    let id = normalized.strip_prefix("rtx").unwrap_or(&normalized);
    PROFILES
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "unknown NVIDIA profile. Run --simulate-nvidia list".into())
}
pub(crate) fn simulated(gpu: &Device) -> Option<&'static Board> {
    let id = gpu.uuid.strip_prefix("SIM-NVIDIA-")?.split_once('-')?.0;
    PROFILES.iter().find(|p| p.id == id)
}
// Per-card bandwidth limits the synchronized step. Model synchronization
// overhead explicitly so more cards cannot give unlimited linear scaling.
fn bandwidth(min_bw: u64, n: usize) -> f64 {
    min_bw as f64 * n as f64 / (1.0 + 0.10 * (n - 1) as f64)
}
pub(crate) fn limits(gpus: &[Device]) -> Option<(u64, f64)> {
    let mut min_bw = u64::MAX;
    let mut min_ram = u64::MAX;
    if gpus.is_empty() {
        return None;
    }
    for g in gpus {
        let p = simulated(g)?;
        min_bw = min_bw.min(p.bandwidth);
        min_ram = min_ram.min(p.gib);
    }
    Some((
        (min_ram * gpus.len() as u64) << 30,
        bandwidth(min_bw, gpus.len()),
    ))
}
pub(crate) fn parse(args: &mut Vec<String>) -> Result<Option<Fleet>, String> {
    let Some(i) = args.iter().position(|a| a == "--simulate-nvidia") else {
        return Ok(None);
    };
    let error = "use --simulate-nvidia MODEL COUNT or 2x4090,1xh100 (1–16 cards total)";
    let spec = args.get(i + 1).ok_or(error)?.to_ascii_lowercase();
    let mut take = 2;
    let mut fleet = Vec::new();
    let mut add = |name: &str, qty: &str| -> Result<(), String> {
        let n = qty
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0 && *n <= 16 - fleet.len())
            .ok_or("NVIDIA card count must total 1 to 16")?;
        fleet.extend(std::iter::repeat_n(board(name)?, n));
        Ok(())
    };
    if spec.contains(',')
        || spec
            .split_once('x')
            .is_some_and(|(n, _)| n.parse::<usize>().is_ok())
    {
        for entry in spec.split(',') {
            let (n, name) = entry.split_once('x').ok_or(error)?;
            add(name, n)?;
        }
    } else if let Some(qty) = args.get(i + 2).filter(|a| !a.starts_with('-')) {
        if spec.parse::<usize>().is_ok_and(|n| n <= 16) && board(qty).is_ok() {
            add(qty, &spec)?;
        } else {
            add(&spec, qty)?;
        }
        take += 1;
    } else if spec.parse::<usize>().is_ok() {
        add("a6000", &spec)?;
    } else {
        return Err(error.into());
    }
    args.drain(i..i + take);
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
    Ok(Some(fleet))
}

pub(crate) fn sample(fleet: &[&Board], t: u64) -> Sample {
    let gib = 1u64 << 30;
    let n = fleet.len();
    let min_bw = fleet.iter().map(|p| p.bandwidth).min().unwrap();
    let min_ram = fleet.iter().map(|p| p.gib).min().unwrap();
    let small = min_ram * (n as u64) < 24;
    let weights = if small { 5 } else { 20 };
    let phase = t % 48;
    let running = if phase >= 42 { 0 } else { 1 + phase / 12 };
    let base = bandwidth(min_bw, n) * 1e9 * 0.60 / (weights * gib) as f64;
    let rate = |others: u64| base / (1.0 + 0.65 * others as f64);
    let speed = rate(running.saturating_sub(1));
    // Integrate at each previous concurrency level, so a new arrival
    // cannot reduce an existing request's generated-token count.
    let generated = |i: u64| {
        (i * 12..phase)
            .map(|tick| rate(tick / 12))
            .sum::<f64>()
            .round() as u64
    };
    let cards: Vec<_> = fleet
        .iter()
        .enumerate()
        .map(|(idx, p)| {
            let i = idx as u32;
            let phase = (t % 48 + i as u64 * 3) % 48;
            let load = match phase {
                0..=7 => 20 + phase * 9,
                8..=35 => 96 - (phase * 7 + i as u64) % 14,
                36..=41 => 72 - (phase - 36) * 10,
                _ => 4,
            };
            let load = if running == 0 {
                3
            } else {
                (load * min_bw / p.bandwidth).max(3)
            };
            let held = (weights * gib + load * gib / 40) / (n as u64) + gib;
            Device {
                index: i,
                uuid: format!("SIM-NVIDIA-{}-{i}", p.id),
                vendor: Vendor::Nvidia,
                name: format!("SIM NVIDIA {}", p.name),
                utilization: Some(load as u8),
                used: Some(held),
                total: Some(p.gib * gib),
                temperature: Some(35 + load / 3),
                throttle_reasons: None,
                unified: false,
                limits: Limits {
                    power_mw: Some(p.watts * (80 + load * 9)),
                    power_cap_mw: Some(p.watts * 1000),
                    clock_mhz: Some(210 + (p.boost - 210) * load as u32 / 100),
                    clock_max_mhz: Some(p.boost),
                    memory_clock_mhz: (p.id == "a6000").then_some(if load > 10 {
                        8001
                    } else {
                        405
                    }),
                    fan_target_percent: p.fan.then_some(30 + load as u32 / 3),
                    memory_busy: Some((load * 9 / 10) as u8),
                    link_gen: Some(if load > 10 { p.gen } else { 1 }),
                    link_width: Some(16),
                    link_gen_max: Some(p.gen),
                    link_width_max: Some(16),
                    processes: vec![(8100 + i, held - gib), (9000, gib)],
                    ..Default::default()
                },
            }
        })
        .collect();
    let now = std::time::SystemTime::now();
    let provider = "vLLM";
    let model = if small {
        "SIMULATED-8B"
    } else {
        "SIMULATED-32B"
    };
    let requests = (0..running)
        .map(|i| RequestUsage {
            provider: provider.into(),
            model: model.into(),
            id: format!("sim-{}-{i}", t / 48),
            prompt: 4096 * (i + 1),
            output: Some(generated(i)),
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
        llm_model_size: Some(weights * gib),
        llm_source: TelemetrySource::Live,
        llm_observed_at: Some(now),
        llm_generation_tps: Some(speed * running as f64),
        llm_generation_tps_live: running > 0,
        llm_active_requests: Some(running),
        llm_requests: requests,
        ..Default::default()
    }
}

#[cfg(test)]
#[path = "tests/simulation.rs"]
mod tests;
