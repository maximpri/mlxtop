// SPDX-License-Identifier: MIT
//! Isolated, repeatable workloads for testing the production dashboard.
use crate::host::Platform;
use crate::simulation_mac::Mac;
use crate::{
    domain::{RequestUsage, Sample, TelemetrySource},
    gpu::{Device, Limits, Vendor},
};
use std::{cell::Cell, sync::OnceLock, time::SystemTime};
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
pub(crate) static PREVIEW: OnceLock<Preview> = OnceLock::new();

// Sampling and rendering run on different threads. A paused display can
// show an earlier poll, so each thread uses its own frame's clock for
// timestamps and ages. Native collection and file playback are unaffected.
thread_local! {
    static POLL_TIME: Cell<Option<SystemTime>> = const { Cell::new(None) };
}

pub(crate) fn use_poll_time(sample: &Sample) {
    if PREVIEW.get().is_some_and(|p| !p.recorded()) {
        POLL_TIME.set(sample.wall_at());
    }
}

pub(crate) fn now() -> SystemTime {
    POLL_TIME.get().unwrap_or_else(SystemTime::now)
}

enum Source {
    Generated(Fleet),
    Mac(Mac),
    Recorded(Vec<Sample>),
}

pub(crate) struct Preview {
    pub target: Platform,
    source: Source,
    first: Option<usize>,
}

impl Preview {
    pub fn parse(args: &mut Vec<String>) -> Result<Option<Self>, String> {
        let recording = args.iter().any(|a| a == "--simulate-recording");
        let nvidia = args.iter().any(|a| a == "--simulate-nvidia");
        let mac = args.iter().any(|a| a == "--simulate-mac");
        if recording && (nvidia || mac || !args.iter().any(|a| a == "--simulate-platform")) {
            return Err("use --simulate-recording FILE with --simulate-platform macos, linux or windows, without a synthetic profile".into());
        }
        let target = platform(args)?;
        if (mac && target != Platform::MacOs) || (nvidia && target == Platform::MacOs) {
            return Err(
                "use --simulate-mac for macOS or --simulate-nvidia for Linux and Windows".into(),
            );
        }
        let first = if let Some(i) = args.iter().position(|a| a == "--simulate-at") {
            if !recording && !nvidia && target != Platform::MacOs {
                return Err("--simulate-at requires a simulation or recording".into());
            }
            let n = args
                .get(i + 1)
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|n| *n > 0)
                .ok_or("expected --simulate-at POLL (starting at 1)")?;
            args.drain(i..i + 2);
            Some(n)
        } else {
            None
        };
        let (source, last) = if let Some(i) = args.iter().position(|a| a == "--simulate-recording")
        {
            let path = args
                .get(i + 1)
                .ok_or("expected --simulate-recording FILE")?
                .clone();
            args.drain(i..i + 2);
            check_options(args)?;
            let file =
                std::fs::File::open(&path).map_err(|e| format!("cannot open {path}: {e}"))?;
            let info = file.metadata().map_err(|e| e.to_string())?;
            if !info.is_file() || info.len() > 64 << 20 {
                return Err("choose a local mlxtop recording up to 64 MiB".into());
            }
            let frames = read_recording(std::io::BufReader::new(file), target)?;
            let len = frames.len();
            (Source::Recorded(frames), len)
        } else if target == Platform::MacOs {
            let profile = Mac::parse(args)?;
            check_options(args)?;
            (Source::Mac(profile), 48)
        } else if let Some(fleet) = parse(args)? {
            (Source::Generated(fleet), 48)
        } else {
            return Ok(None);
        };
        if first.is_some_and(|n| n > last) {
            return Err(format!("--simulate-at needs a poll from 1 to {last}"));
        }
        Ok(Some(Self {
            target,
            source,
            first,
        }))
    }

    pub fn recorded(&self) -> bool {
        matches!(self.source, Source::Recorded(_))
    }

    pub fn immediate(&self) -> bool {
        self.first.is_some() || self.recorded()
    }

    pub fn finished(&self, sequence: u64) -> bool {
        matches!(&self.source, Source::Recorded(frames) if sequence >= frames.len() as u64)
    }

    pub fn next(&self, previous: &Sample, thresholds: crate::config::Thresholds) -> Sample {
        let sequence = if previous.sequence == 0 {
            self.first.unwrap_or(1) as u64
        } else {
            previous.sequence + 1
        };
        self.frame(sequence, previous, thresholds)
    }

    // Warm the histories the same way as watching from the first poll.
    // Recorded runs retain their original seek semantics.
    pub fn prime(&self, collector: &mut crate::collector::Collector) {
        if !self.recorded() {
            for t in 1..self.first.unwrap_or(1) {
                collector.observe(self.frame(t as u64, &collector.current, collector.thresholds));
            }
        }
    }

    pub fn host(&self) -> (u64, u64, crate::domain::MetalTelemetry) {
        let first = self.next(&Sample::default(), Default::default());
        let page = if self.target == Platform::MacOs {
            16384
        } else {
            4096
        };
        (first.total_memory, page, first.metal)
    }

    fn frame(
        &self,
        sequence: u64,
        previous: &Sample,
        thresholds: crate::config::Thresholds,
    ) -> Sample {
        match &self.source {
            Source::Generated(fleet) => sample(fleet, sequence, self.target, thresholds),
            Source::Mac(profile) => profile.sample(sequence, previous),
            Source::Recorded(frames) => {
                let mut sample = frames[sequence as usize - 1].clone();
                sample.sequence = sequence;
                sample
            }
        }
    }
}

/// A finite, unstyled rendering of the real Overview. No terminal modes,
/// timers or sampler thread, so this also works on a headless CI runner.
pub(crate) fn screen(
    size: &str,
    out: &mut impl std::io::Write,
) -> Result<(), Box<dyn std::error::Error>> {
    let (width, height) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?)))
        .filter(|(w, h)| (60..=400).contains(w) && (16..=150).contains(h))
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "expected --simulate-screen WIDTHxHEIGHT (60–400 columns and 16–150 rows)",
            )
        })?;
    let config = crate::config::Config {
        baselines: Some(false),
        ..Default::default()
    };
    let mut collector = crate::collector::Collector::new(60, config.clone());
    collector.sample();
    let mut app = crate::app::App::with_sampler(1, 60, config, crate::sampler::Sampler::offline());
    // Alerts must appear in captures without writing terminal control bytes.
    app.bell = || {};
    app.receive_view(collector.view);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))?;
    terminal.draw(|f| app.draw(f))?;
    let buffer = terminal.backend().buffer();
    for y in 0..height {
        for x in 0..width {
            out.write_all(buffer[(x, y)].symbol().as_bytes())?;
        }
        writeln!(out)?;
    }
    Ok(())
}

pub(crate) fn finished(sequence: u64) -> bool {
    PREVIEW.get().is_some_and(|p| p.finished(sequence))
}

fn read_recording(reader: impl std::io::BufRead, target: Platform) -> Result<Vec<Sample>, String> {
    // Keep complete time series. Silently dropping damaged entries would
    // change the chart alignment and could hide the very issue under test.
    let mut frames = Vec::new();
    let skipped = crate::recording::for_each_sample(reader, |s| {
        if frames.len() <= 3600 {
            frames.push(s);
        }
    })
    .map_err(|e| e.to_string())?;
    if skipped != 0 || frames.is_empty() || frames.len() > 3600 {
        return Err("expected 1–3600 complete samples from mlxtop --record".into());
    }
    if target == Platform::MacOs {
        if frames.iter().any(|s| !s.gpus.is_empty()) || !frames.iter().any(Sample::apple_gpu) {
            return Err("expected an Apple silicon recording for --simulate-platform macos".into());
        }
    } else if !frames
        .iter()
        .any(|s| s.gpus.iter().any(|g| g.vendor == Vendor::Nvidia))
    {
        return Err("this recording has no NVIDIA samples".into());
    }
    Ok(frames)
}

pub(crate) fn platform(args: &mut Vec<String>) -> Result<Platform, String> {
    let Some(i) = args.iter().position(|a| a == "--simulate-platform") else {
        return Ok(if args.iter().any(|a| a == "--simulate-mac") {
            Platform::MacOs
        } else if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Linux
        });
    };
    let target = match args.get(i + 1).map(String::as_str) {
        Some("macos" | "mac") => Platform::MacOs,
        Some("linux") => Platform::Linux,
        Some("windows") => Platform::Windows,
        _ => return Err("use --simulate-platform macos, linux or windows".into()),
    };
    if target != Platform::MacOs
        && !args.iter().any(|a| {
            matches!(
                a.as_str(),
                "--simulate-nvidia" | "--simulate-recording" | "--simulate-mac"
            )
        })
    {
        return Err(
            "--simulate-platform requires --simulate-nvidia or --simulate-recording".into(),
        );
    }
    args.drain(i..i + 2);
    Ok(target)
}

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
            p.id,
            p.gib,
            p.bandwidth,
            p.watts,
            if p.id == "pro6000" {
                format!("{} (alias 6000)", p.name)
            } else {
                p.name.into()
            }
        );
    }
    out + "Examples    --simulate-nvidia h100 4   |   --simulate-nvidia 2x4090,1xh100"
}
fn board(name: &str) -> Result<&'static Board, String> {
    let normalized = name.to_ascii_lowercase().replace([' ', '-'], "");
    let id = normalized.strip_prefix("rtx").unwrap_or(&normalized);
    let id = match id {
        "6000" | "6000blackwell" | "pro6000blackwell" => "pro6000",
        other => other,
    };
    PROFILES
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("unknown NVIDIA profile {name:?}. Run --simulate-nvidia list"))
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
    check_options(args)?;
    Ok(Some(fleet))
}

fn check_options(args: &[String]) -> Result<(), String> {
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
    Ok(())
}

// The simulated pressure episode starts as the third request arrives. One
// poll advances one simulated second, including when replayed more slowly.
pub(crate) fn swap_bytes(phase: u64) -> u64 {
    phase
        .saturating_sub(23)
        .min(8)
        .min(42u64.saturating_sub(phase))
        * (256 << 20)
}

pub(crate) fn transfer(phase: u64) -> i64 {
    swap_bytes(phase) as i64 - swap_bytes(phase.saturating_sub(1)) as i64
}

fn memory(s: &mut Sample, phase: u64, windows: bool, thresholds: crate::config::Thresholds) {
    let gib = 1u64 << 30;
    let total = 128 * gib;
    let ramp = phase
        .saturating_sub(20)
        .min(4)
        .min(38u64.saturating_sub(phase));
    let used = (34 + ramp * 22) * gib;
    let available = total - used;
    let swap_total = 8 * gib;
    let swap_used = swap_bytes(phase);
    if windows {
        let reading = crate::host::WindowsReading {
            total,
            available,
            swap_total,
            swap_used,
            ..Default::default()
        };
        crate::platform::sample_windows_memory(Some(&reading), s, thresholds);
    } else {
        // Supply /proc values to the production collector without consulting
        // the host. Reclaimable cache is part of MemAvailable on Linux.
        struct Meminfo(String);
        impl crate::host::Host for Meminfo {
            fn command(&self, _: &str, _: &[&str]) -> Option<String> {
                None
            }
            fn read_dir(&self, _: &std::path::Path) -> Vec<std::path::PathBuf> {
                vec![]
            }
            fn read_file(&self, path: &std::path::Path) -> Option<String> {
                (path == std::path::Path::new("/proc/meminfo")).then(|| self.0.clone())
            }
        }
        let cache = (8 * gib).min(available / 2);
        let meminfo = Meminfo(format!(
            "MemTotal: {} kB\nMemFree: {} kB\nMemAvailable: {} kB\nAnonPages: {} kB\nCached: {} kB\nSwapTotal: {} kB\nSwapFree: {} kB\n",
            total / 1024, (available - cache) / 1024, available / 1024, used / 1024,
            cache / 1024, swap_total / 1024, (swap_total - swap_used) / 1024
        ));
        crate::platform::sample_linux_memory(&meminfo, s, 4096, total, thresholds);
        s.swap_in = (-transfer(phase)).max(0) as u64;
        s.swap_out = transfer(phase).max(0) as u64;
        s.linux_file_paging = s.rate_ready;
    }
    s.swap_growth = transfer(phase);
}

/// Simulate a runtime with 2 MiB cache blocks. The first poll of each
/// prefill reads metadata. The second restores its cached prefix. A new
/// 4096-token chunk is saved after prefill. Evict those chunks on wrap.
fn ssd(t: u64) -> crate::domain::SsdCache {
    let cycle = t / 48;
    let phase = t % 48;
    let saves = (phase + 10) / 12;
    let restored: u64 = (1..4).filter(|i| phase > 12 * i).sum();
    crate::domain::SsdCache {
        used: (8 << 30) + saves * (128 << 20),
        capacity: 64 << 30,
        loads: (cycle * 6 + restored) * 64,
        saves: (cycle * 4 + saves) * 64,
        evictions: cycle * 4 * 64,
        ..Default::default()
    }
}

pub(crate) fn sample(
    fleet: &[&Board],
    t: u64,
    platform: Platform,
    thresholds: crate::config::Thresholds,
) -> Sample {
    let windows = platform == Platform::Windows;
    let gib = 1u64 << 30;
    let n = fleet.len();
    let min_bw = fleet.iter().map(|p| p.bandwidth).min().unwrap();
    let min_ram = fleet.iter().map(|p| p.gib).min().unwrap();
    let small = min_ram * (n as u64) < 24;
    let weights = if small { 5 } else { 20 };
    // Fixed weights and a preallocated KV pool are sharded in whole MiB.
    // Split any remainder across the first ranks. Per-rank workspace and
    // the independent process on each card are separate allocations.
    let pool_mib = if small || min_ram * (n as u64) == 24 {
        2048
    } else {
        4096
    };
    let mut s = workload(t, platform, weights, pool_mib, bandwidth(min_bw, n));
    let running = s.llm_active_requests.unwrap_or_default();
    let transferring = transfer(t % 48) != 0;
    let model_mib = weights * 1024 + pool_mib;
    let ranks = n as u64;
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
                let load = if transferring { load * 55 / 100 } else { load };
                (load * min_bw / p.bandwidth).max(3)
            };
            let shard_mib = model_mib / ranks + u64::from((idx as u64) < model_mib % ranks);
            let fixed_mib = shard_mib + 512;
            let worker = (fixed_mib
                + transient_mib(&s, p.gib * 1024 - fixed_mib - 1024, ranks, small))
                << 20;
            let held = worker + gib;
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
                    // Waiting for another shard reduces utilization without
                    // implying a GPU clock limit. Busy cards keep their boost.
                    clock_mhz: Some(if load < 20 {
                        210
                    } else {
                        p.boost * (80 + load as u32 / 5) / 100
                    }),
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
                    processes: if windows {
                        Vec::new()
                    } else {
                        vec![(8100 + i, worker), (9000, gib)]
                    },
                    ..Default::default()
                },
            }
        })
        .collect();
    let workers: Vec<_> = (0..n)
        .map(|i| {
            let name = if windows { "python.exe" } else { "vllm-worker" };
            crate::domain::LlmProcess {
                pid: 8100 + i as u32,
                name: name.into(),
                command: format!("{name} --rank {i}"),
                rss: gib,
                cpu: if running > 0 { 12. } else { 1. },
                memory_percent: Some(100. / 128.),
                state: "R".into(),
                pageins: None,
                pagein_rate: None,
                footprint: None,
                gpu_time_ns: None,
                gpu_percent: None,
            }
        })
        .collect();
    s.gpu_util = crate::gpu::peak_utilization(&cards);
    s.thermal =
        crate::platform::linux_thermal_label(cards.iter().filter_map(|g| g.temperature).max());
    s.gpus = cards;
    s.cpu_capacity = std::num::NonZeroUsize::new(32);
    s.llm_count = n as u32;
    s.llm_cpu = workers.iter().map(|p| p.cpu).sum();
    s.llm_rss = workers.iter().map(|p| p.rss).sum();
    s.llm_pid = workers[0].pid;
    s.llm_top.clone_from(&workers[0].name);
    s.llm_processes = workers;
    s.recorded_runtime_vram = s.runtime_vram();
    memory(&mut s, t % 48, windows, thresholds);
    s
}

/// Temporary allocations per rank above the resident model, KV pool and
/// persistent workspace. Active sequences need buffers, prefill adds
/// activations and loading a prefix needs staging space until the copy ends.
/// Scale the buffers down together on constrained cards, leaving 25% of
/// the remaining space free. KV occupancy never gets charged a second time.
fn transient_mib(s: &Sample, free: u64, ranks: u64, small: bool) -> u64 {
    let slots = s.llm_active_requests.unwrap_or_default() * 128;
    let prefill = if s.llm_prefill_tokens_done.is_some() {
        1024
    } else {
        0
    };
    let staging = (s.disk.loads * 2).div_ceil(ranks);
    let requested = slots + prefill + staging;
    let peak = 4 * 128 + 1024 + 384;
    let budget = (free * 3 / 4).min(if small { peak / 2 } else { peak });
    requested * budget / peak
}

/// One scripted workload shared by both hardware models.
pub(crate) fn workload(
    t: u64,
    platform: Platform,
    weights: u64,
    pool_mib: u64,
    bandwidth: f64,
) -> Sample {
    let gib = 1u64 << 30;
    let phase = t % 48;
    let running = if phase >= 42 { 0 } else { 1 + phase / 12 };
    let base = bandwidth * 1e9 * 0.60 / (weights * gib) as f64;
    let rate = |tick: u64| {
        let factor = if transfer(tick) == 0 { 1.0 } else { 0.55 };
        factor * base / (1.0 + 0.65 * (tick / 12) as f64)
    };
    let speed = rate(phase);
    // Integrate at each previous concurrency level, so a new arrival
    // cannot reduce an existing request's generated-token count.
    let generated = |i: u64| (i * 12 + 2..phase).map(rate).sum::<f64>().round() as u64;
    // Keep the journal, charts and rate deltas on the same simulated clock
    // even when the dashboard is paused or advancing at a slower interval.
    // A stable noon UTC epoch makes successive CI captures comparable.
    let now = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_735_732_800 + t);
    let ts = crate::collector::epoch_millis(now);
    let utc = ts.unwrap_or_default() / 1000;
    let provider = if platform == Platform::MacOs {
        "oMLX"
    } else {
        "vLLM"
    };
    let model = match weights {
        2 => "SIMULATED-3B",
        5 => "SIMULATED-8B",
        _ => "SIMULATED-32B",
    };
    // New arrivals restore their prefix, then prefill 4096 tokens over two ticks.
    let entering = running > 0 && phase % 12 < 2;
    let decoding = running - u64::from(entering);
    let done = (phase % 12 + 1) * 2048;
    let cached = running.saturating_sub(1) * 4096;
    let waiting = u64::from(phase < 36 && phase % 12 >= 10);
    let requests: Vec<_> = (0..running + waiting)
        .map(|i| RequestUsage {
            provider: provider.into(),
            model: model.into(),
            id: format!("sim-{}-{i}", t / 48),
            observed_at: Some(now),
            prompt: 4096 * (i + 1),
            queued: i >= running,
            cached: (i < running).then_some(i * 4096),
            prefilled: (entering && i + 1 == running).then_some(cached + done),
            output: (i < running).then(|| generated(i)),
            output_tps: (i < decoding).then_some(speed),
            ttft_ms: (i < decoding && phase > i * 12 + 2).then(|| {
                let wait = if i == 0 { 0 } else { 2000 };
                2000 + wait + (1000. / rate(i * 12 + 2)).round() as u64
            }),
            ..Default::default()
        })
        .collect();
    let kv_tokens: u64 = requests
        .iter()
        .filter(|r| !r.queued)
        .map(|r| r.prefilled.unwrap_or(r.prompt) + r.output.unwrap_or(0))
        .sum();
    // The fixture assumes a compressed cache at 32 KiB per token.
    let kv_capacity = pool_mib * 32;
    // Two seconds for uncached prefill plus the first decode step. A
    // request which arrived at tick 10 waited two ticks for its slot.
    let ttft = 2000. + 1000. / speed + if running > 1 { 2000. } else { 0. };
    let reuse = (running > 0).then(|| 100. * (running - 1) as f64 / (running + 1) as f64);
    let cache = ssd(t);
    let mut disk =
        crate::collector::disk_activity(None, None, Some(cache), t.checked_sub(1).map(ssd));
    if platform != Platform::Windows && t > 1 {
        disk.read = Some((disk.loads * 2 + if entering { 64 } else { 0 }) << 20);
        disk.write = Some(disk.saves * (2 << 20));
    }
    Sample {
        sequence: t,
        rate_ready: t > 1,
        llm_prefix_hit_rate: reuse,
        llm_latency: Some(crate::domain::Latency {
            first_token: (decoding > 0).then_some((ttft, Some(ttft * 1.10))),
            inter_token: (decoding > 0).then_some((1000. / speed, Some(1450. / speed))),
        }),
        updated: format!(
            "{:02}:{:02}:{:02}",
            utc / 3600 % 24,
            utc / 60 % 60,
            utc % 60
        ),
        utc_offset: Some(0),
        ts,
        llm_provider: provider.into(),
        llm_status: if running > 0 { "processing" } else { "idle" }.into(),
        llm_model: model.into(),
        llm_model_size: Some(weights * gib),
        llm_source: TelemetrySource::Live,
        llm_observed_at: Some(now),
        llm_generation_tps: Some(speed * decoding as f64),
        llm_waiting_requests: Some(waiting),
        llm_max_concurrent: Some(4),
        llm_prefill_tps: Some(if entering { 2048. } else { 0. }),
        llm_prefill_tps_live: running > 0,
        llm_prefill_tokens_done: entering.then_some(done),
        llm_prefill_tokens_expected: entering.then_some(4096),
        llm_cache_interval_efficiency: entering
            .then(|| 100. * cached as f64 / (running * 4096) as f64),
        llm_cache_efficiency: reuse,
        llm_kv_free_tokens: Some(kv_capacity.saturating_sub(kv_tokens)),
        llm_extras: crate::domain::EngineExtras {
            kv_occupancy_ratio: Some(kv_tokens as f64 / kv_capacity as f64),
            ..Default::default()
        },
        ssd_cache: Some(cache),
        disk,
        llm_generation_tps_live: running > 0,
        llm_active_requests: Some(running),
        llm_requests: requests,
        ..Default::default()
    }
}

#[cfg(test)]
#[path = "tests/simulation.rs"]
mod tests;
