// SPDX-License-Identifier: MIT
//! Synthetic Apple silicon hosts for dashboard acceptance tests.
use crate::{
    domain::{LlmProcess, MetalTelemetry, MlxTelemetry, Sample, ThermalLevel, Tone, MIB},
    host::Platform,
    simulation::{swap_bytes, transfer, workload},
};

// Representative CPU/GPU bins, not an inventory of every orderable SKU.
// The first capacity on the first matching row is the profile default.
// See the Apple specifications alongside the bandwidth data in chip_facts.
struct Profile {
    name: &'static str,
    cpu: usize,
    gpu: u16,
    sizes: &'static [u64],
}

const fn chip(name: &'static str, cpu: usize, gpu: u16, sizes: &'static [u64]) -> Profile {
    Profile {
        name,
        cpu,
        gpu,
        sizes,
    }
}

const PROFILES: &[Profile] = &[
    chip("M1", 8, 8, &[8, 16]),
    chip("M1 Pro", 10, 16, &[16, 32]),
    chip("M1 Max", 10, 32, &[32, 64]),
    chip("M1 Ultra", 20, 64, &[64, 128]),
    chip("M2", 8, 10, &[8, 16, 24]),
    chip("M2 Pro", 12, 19, &[16, 32]),
    chip("M2 Max", 12, 38, &[32, 64, 96]),
    chip("M2 Ultra", 24, 76, &[128, 64, 192]),
    chip("M3", 8, 10, &[8, 16, 24]),
    chip("M3 Pro", 12, 18, &[18, 36]),
    chip("M3 Max", 16, 40, &[64, 48, 128]),
    chip("M3 Max", 14, 30, &[36, 96]),
    chip("M3 Ultra", 28, 60, &[96]),
    chip("M3 Ultra", 32, 80, &[256, 512]),
    chip("M4", 10, 10, &[16, 24, 32]),
    chip("M4 Pro", 14, 20, &[24, 48, 64]),
    chip("M4 Max", 16, 40, &[64, 48, 128]),
    chip("M4 Max", 14, 32, &[36]),
    chip("M5", 10, 10, &[16, 24, 32]),
    chip("M5 Pro", 18, 20, &[24, 48, 64]),
    chip("M5 Max", 18, 40, &[64, 48, 128]),
    chip("M5 Max", 18, 32, &[36]),
    chip("M5 Ultra", 30, 64, &[96]),
    chip("M5 Ultra", 36, 80, &[256, 512]),
    chip("M6", 12, 12, &[16]),
    chip("M6", 12, 12, &[24, 32]),
];

impl Profile {
    fn id(&self) -> String {
        self.name.to_ascii_lowercase().replace(' ', "")
    }

    fn bandwidth(&self, gib: u64) -> f64 {
        crate::chip_facts::lookup(self.name, Some(self.gpu), Some(gib << 30))
            .expect("profile has a chip_facts row")
            .gb_s
    }
}

pub(crate) fn list() -> String {
    let mut out = String::from("Apple silicon simulation · * default memory\nCHIP       CPU  GPU       BW    UNIFIED MEMORY (GiB)\n");
    let mut last = "";
    for p in PROFILES {
        let sizes = p
            .sizes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                if i == 0 && last != p.name {
                    format!("{n}*")
                } else {
                    n.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!(
            "{:<10} {:>3}  {:>3} {:>4.0} GB/s   {sizes}\n",
            p.id(),
            p.cpu,
            p.gpu,
            p.bandwidth(p.sizes[0])
        );
        last = p.name;
    }
    out + "Example    --simulate-mac m4max 64    (default)\n"
}

#[derive(Clone, Copy)]
pub(crate) struct Mac {
    profile: &'static Profile,
    gib: u64,
}

impl Mac {
    pub(crate) fn parse(args: &mut Vec<String>) -> Result<Self, String> {
        let mut spec = String::from("m4max");
        let mut size = None;
        if let Some(i) = args.iter().position(|a| a == "--simulate-mac") {
            args.remove(i);
            if args.get(i).is_some_and(|v| !v.starts_with('-')) {
                spec = args.remove(i).to_ascii_lowercase().replace([' ', '-'], "");
                if let Some((id, ram)) = spec.split_once(':') {
                    size = Some(ram.to_owned());
                    spec = id.to_owned();
                } else if args.get(i).is_some_and(|v| !v.starts_with('-')) {
                    size = Some(args.remove(i).to_ascii_lowercase());
                }
            }
        }
        let id = spec.strip_prefix("apple").unwrap_or(&spec);
        let requested = size
            .as_deref()
            .map(|v| {
                v.strip_suffix("gib")
                    .or_else(|| v.strip_suffix("gb"))
                    .unwrap_or(v)
                    .parse::<u64>()
                    .map_err(|_| "expected unified memory in GiB, e.g. --simulate-mac m4max 64")
            })
            .transpose()?;
        let profile = PROFILES
            .iter()
            .find(|p| p.id() == id && requested.is_none_or(|n| p.sizes.contains(&n)))
            .ok_or("unknown Mac chip or unsupported memory size. Run --simulate-mac list")?;
        Ok(Self {
            profile,
            gib: requested.unwrap_or(profile.sizes[0]),
        })
    }

    pub(crate) fn sample(self, t: u64, previous: &Sample) -> Sample {
        let profile = self.profile;
        let phase = t % 48;
        let total = self.gib << 30;
        let weights = match self.gib {
            8 => 2,
            9..=31 => 5,
            _ => 20,
        };
        let pool = if weights == 20 { 4096 } else { 2048 };
        let mut s = workload(
            t,
            Platform::MacOs,
            weights,
            pool,
            profile.bandwidth(self.gib),
        );
        // The GPU shares physical pages with the host. The MLX allocator
        // grows with occupied KV blocks, then releases them at idle.
        let kv = (pool * 32 - s.llm_kv_free_tokens.unwrap()) * 32768;
        let running = s.llm_active_requests.unwrap();
        let prefill = s.llm_prefill_tokens_done.is_some();
        let workspace = (running * 32 + if prefill { 256 } else { 0 }) * MIB;
        let active = (weights << 30) + kv + workspace;
        let cache = 128 * MIB;
        let alloc = active + cache;
        let limit = total * if self.gib <= 24 { 67 } else { 75 } / 100;
        let load = if running == 0 {
            3
        } else if transfer(phase) != 0 {
            52
        } else if prefill {
            98
        } else {
            84 + phase % 12
        };
        let name = format!("Apple {}", profile.name);
        s.total_memory = total;
        s.cpu_capacity = std::num::NonZeroUsize::new(profile.cpu);
        s.gpu_util = Some(load as u8);
        s.gpu_alloc = Some(alloc);
        s.gpu_in_use = Some(active);
        s.metal = MetalTelemetry {
            device_name: Some(name.clone()),
            architecture: Some("arm64".into()),
            gpu_cores: Some(profile.gpu),
            resource_limit: Some(limit),
            renderer_util: s.gpu_util,
            ..Default::default()
        };
        s.thermal = "nominal".into();
        s.thermal_state.level = Some(ThermalLevel::Nominal);
        s.cpu_celsius = Some(38 + load / 5);
        s.gpu_celsius = Some(35 + load / 3);
        let gpu_mw = u64::from(profile.gpu) * (20 + 6 * load);
        s.soc = Some(crate::ioreport::SocReading {
            gpu_mw: Some(gpu_mw),
            gpu: Some(crate::ioreport::Activity {
                busy: load as u8,
                ..Default::default()
            }),
            ..Default::default()
        });
        s.system_power_mw = Some(gpu_mw + 5000 + load * 35);
        s.llm_count = 1;
        s.llm_pid = 8100;
        s.llm_top = "omlx".into();
        s.llm_cpu = if running == 0 {
            1.
        } else {
            12. + 8. * running as f64
        };
        s.llm_rss = 256 * MIB;
        s.llm_model_memory = s.llm_model_size;
        s.llm_model_memory_max = Some(limit);
        s.llm_kv_free_bytes = s.llm_kv_free_tokens.map(|n| n * 32768);
        let footprint = alloc + s.llm_rss;
        s.mlx = MlxTelemetry {
            active_memory: Some(active),
            cache_memory: Some(cache),
            device_name: Some(name),
            architecture: Some("arm64".into()),
            memory_size: Some(total),
            recommended_working_set: Some(limit),
            resource_limit: Some(limit),
            process_footprint: Some(footprint),
            ..Default::default()
        };
        let last = previous.process_memory.as_ref();
        s.process_memory_growth = last.map(|p| footprint as i64 - p.footprint as i64);
        s.process_memory = Some(crate::process_memory::Reading {
            pid: s.llm_pid,
            started: 1,
            resident: s.llm_rss,
            footprint,
            peak: last.map_or(footprint, |p| p.peak.max(footprint)),
            disk_read: None,
            disk_written: None,
            at: std::time::Instant::now(),
        });
        s.llm_processes = vec![LlmProcess {
            pid: s.llm_pid,
            name: s.llm_top.clone(),
            command: "omlx serve".into(),
            rss: s.llm_rss,
            cpu: s.llm_cpu,
            memory_percent: Some(100. * s.llm_rss as f64 / total as f64),
            state: if running > 0 { "R" } else { "S" }.into(),
            pageins: None,
            pagein_rate: None,
            footprint: Some(footprint),
            gpu_time_ns: None,
            gpu_percent: Some(load as f64),
        }];
        memory(&mut s, phase, alloc);
        s
    }
}

fn memory(s: &mut Sample, phase: u64, alloc: u64) {
    let ramp = |p: u64| p.saturating_sub(20).min(4).min(38u64.saturating_sub(p));
    let step = ramp(phase);
    let total = s.total_memory;
    s.vm_available = true;
    s.wired = alloc + 768 * MIB;
    s.compressor = (128 + 96 * step) * MIB;
    s.compressed_logical = s.compressor * 2;
    let prev = ramp(phase.saturating_sub(1));
    s.compress = step.saturating_sub(prev) * 192 * MIB;
    s.decompress = prev.saturating_sub(step) * 192 * MIB;
    // Model an independent host allocation during the pressure episode.
    let base = s.wired + s.compressor + 768 * MIB + total / 32;
    let used = base + (total * 95 / 100 - base) * step / 4;
    s.anonymous = used - s.wired - s.compressor;
    s.file_backed = ((total - used) / 2).min(4 << 30);
    s.resident_memory = Some(used + s.file_backed);
    s.availability = Some(((total - used) * 100 / total) as u8);
    let (label, meaning, tone) = match step {
        4 => ("RED", "critical", Tone::Red),
        3 => ("YELLOW", "warning", Tone::Yellow),
        _ => ("GREEN", "normal", Tone::Green),
    };
    s.pressure = label.into();
    s.pressure_meaning = meaning.into();
    s.pressure_tone = tone;
    s.swap_available = true;
    s.swap_total = 8 << 30;
    s.swap_used = swap_bytes(phase);
    s.swap_growth = transfer(phase);
    s.swap_out = s.swap_growth.max(0) as u64;
    s.swap_in = (-s.swap_growth).max(0) as u64;
}

#[cfg(test)]
#[path = "tests/simulation_mac.rs"]
mod tests;
