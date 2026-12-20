// SPDX-License-Identifier: MIT
//! Health classification and generation slowdowns; no terminal rendering.
//!
//! A slowdown is found by anomaly detection (`crate::anomaly`): generation
//! speed unusually far below its usual value, three samples running. Its
//! reason is whatever else is unusual at the same time. The usual value is
//! that of similar work, compared like with like: per verify pass when a
//! draft's tokens per pass are counted, and at the same depth when the
//! model's facts say what a pass reads. Where usual speeds are kept across
//! runs (`crate::baseline_store`), work this run has not yet done
//! is judged against earlier runs' from its first sample, until it has
//! a usual speed of its own.
use crate::anomaly::{median, Usual, LEARN_SAMPLES, WINDOW};
use crate::baseline_store::{Band, Baselines, BelowEarlier, Follow, Kind, Per, Seed};
use crate::config::{Thresholds, PAGING_ACTIVE_ENTER_RATE};
use crate::domain::{
    CorrelationCause, CorrelationInsight, CorrelationKey, DiskActivity, DropEnd, DropEpisode,
    Phase, Sample, TelemetrySource, ThermalState, ThroughputDirection, Tone, MIB, SLOW_SAMPLES,
};
use crate::formatting::{
    bytes, compact_tokens, llm_generation_rate_label, llm_prefill_rate_label, percent, rate,
    signed_rate,
};
use std::collections::VecDeque;
use std::time::SystemTime;

/// A generating request that goes this long without a token has stalled:
/// at 20–90 tok/s a healthy decode produces one every 50 ms or so.
pub(crate) const STALL_SECONDS: f64 = 1.5;
/// Runtime storage traffic worth naming. A decoding runtime touches its disk
/// only to load or save prompt cache; weights are already in memory.
pub(crate) const DISK_ACTIVE_RATE: u64 = 16 * MIB;
/// Generation is slow when it is unusually far below its usual speed, and
/// by at least this share of it and this many tok/s.
pub(crate) const SLOW_SHARE: f64 = 0.20;
pub(crate) const SLOW_MIN_TPS: f64 = 2.0;
/// A slowdown with nothing else unusual becomes the usual speed after this
/// long, and one whose request has been idle this long is over.
pub(crate) const SETTLE_SECONDS: f64 = 30.0;
/// A slowdown with the same reason as one seen within this long is the same
/// story: the Journal does not tell it again.
pub(crate) const SAME_STORY_SECONDS: f64 = 60.0;

#[derive(Clone, Default)]
pub(crate) struct CorrelationObservation {
    pub(crate) generation_tps: Option<f64>,
    pub(crate) gpu_util: Option<u8>,
    pub(crate) renderer_util: Option<u8>,
    pub(crate) tiler_util: Option<u8>,
    pub(crate) paging_rate: u64,
    pub(crate) compression_rate: u64,
    pub(crate) pressure: u8,
    /// What macOS says about heat; unknown off macOS.
    pub(crate) thermal: ThermalState,
    /// A GPU card is held back for heat (NVIDIA clock-limit reasons);
    /// `None` when no card reports why its clocks are held.
    pub(crate) gpu_heat: Option<bool>,
    /// Apple Silicon GPU clock held below 90% of max while >= 90% busy, or
    /// discrete GPU power/hardware/clock throttling while busy.
    pub(crate) clock_held: Option<(u32, u32)>,
    pub(crate) gpu_throttled: bool,
    pub(crate) model_memory: Option<u64>,
    pub(crate) model_memory_max: Option<u64>,
    pub(crate) metal_in_use: Option<u64>,
    pub(crate) metal_alloc: Option<u64>,
    pub(crate) active_requests: Option<u64>,
    pub(crate) waiting_requests: Option<u64>,
    /// Running requests reading their prompt, and writing their answer.
    pub(crate) prefilling: u64,
    pub(crate) generating: u64,
    /// The largest prompt among requests prefilling.
    pub(crate) prefill_prompt: Option<u64>,
    pub(crate) at: Option<SystemTime>,
    /// Time since any listed writer produced a token, when every writer reports its age.
    pub(crate) stalled_for: Option<f64>,
    /// Tokens written so far, when one request is generating.
    pub(crate) output_tokens: Option<u64>,
    /// The runtime's storage reads and writes per second, and SSD-cache
    /// blocks it loaded, saved and evicted since the previous sample.
    pub(crate) disk: DiskActivity,
    pub(crate) ssd_full: bool,
    disk_counters_available: bool,
    /// CPU the runtime's processes use, in percent of one core.
    pub(crate) cpu: Option<f64>,
    /// The share of draft tokens accepted since the last poll.
    pub(crate) draft_acceptance: Option<f64>,
    /// Tokens a verify pass emitted since the last poll, when a draft
    /// proposes them and the runtime counts them: the text's share of the
    /// speed.
    pub(crate) tokens_per_pass: Option<f64>,
    /// What a pass of the model reads, from its facts: its weights, and the
    /// KV cache each token of context adds. Unknown for an MoE model with a
    /// draft: a pass that verifies several tokens reads the experts each of
    /// them routes to.
    pub(crate) pass_weights: Option<u64>,
    pub(crate) kv_per_token: Option<u64>,
    /// Tokens held by the requests writing an answer (prompt and output so
    /// far, together), when the runtime lists its requests.
    pub(crate) context: Option<u64>,
    /// Requests the runtime recomputed for want of KV cache since the
    /// previous sample: the rise of its count, unknown when either reading
    /// is missing or the count went back (the runtime restarted).
    pub(crate) preempted: Option<f64>,
    /// Who is writing: the generating requests' ids, or, where the runtime
    /// lists none, how many are active. Empty when nothing is.
    pub(crate) writers: Vec<String>,
}

impl CorrelationObservation {
    /// The runtime says no answer is being written: it counts no request
    /// active, or lists only prompts being read. Decode counters that still
    /// grew are the last tokens of a request that finished between polls,
    /// not a speed to judge (2026-12-07: such a sample, with the GPU at 1%
    /// once the engine was idle, became a red "GPU is waiting" slowdown).
    pub(crate) fn nothing_writing(&self) -> bool {
        self.generating == 0 && (self.active_requests == Some(0) || self.prefilling > 0)
    }

    /// The runtime is idle: no request active, none reading, none waiting.
    pub(crate) fn idle(&self) -> bool {
        self.active_requests == Some(0)
            && self.prefilling == 0
            && self.waiting_requests.unwrap_or(0) == 0
    }

    /// The runtime's disk work in this sample, in words, when it is enough to
    /// matter: storage traffic above the active rate, or SSD-cache blocks moved.
    pub(crate) fn disk_label(&self) -> Option<String> {
        let mut parts = Vec::new();
        let disk = &self.disk;
        if let Some(read) = disk.read.filter(|read| *read >= DISK_ACTIVE_RATE) {
            // Mostly an n-gram table the runtime streams by design.
            let what = if disk.table.saturating_mul(2) >= read {
                "n-gram table read"
            } else {
                "disk read"
            };
            parts.push(format!("{what} {}", rate(read)));
        }
        if let Some(write) = disk.write.filter(|write| *write >= DISK_ACTIVE_RATE) {
            parts.push(format!("disk write {}", rate(write)));
        }
        let blocks = |count: u64, verb: &str| {
            format!(
                "{count} SSD cache block{} {verb}",
                if count == 1 { "" } else { "s" }
            )
        };
        if disk.loads > 0 {
            parts.push(blocks(disk.loads, "loaded"));
        }
        if disk.saves > 0 {
            parts.push(blocks(disk.saves, "saved"));
        }
        if parts.is_empty() {
            return None;
        }
        if self.ssd_full && disk.evictions > 0 {
            parts.push("SSD cache full".into());
        }
        Some(parts.join(" · "))
    }

    /// Which requests wrote this sample, when the runtime lists them: a
    /// count of active requests says nothing about which ones.
    pub(crate) fn requests(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let listed = match self.writers.as_slice() {
            [] => false,
            [only] => !only.ends_with(" active"),
            _ => true,
        };
        listed.then(|| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.writers.hash(&mut hasher);
            hasher.finish()
        })
    }
}

fn running(observation: &CorrelationObservation) -> u64 {
    observation.prefilling + observation.generating
}

/// What a slowdown can be explained by. Each is judged by the one rule in
/// `crate::anomaly`, against its own usual value while generation ran at its
/// usual speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    Thermal,
    Pressure,
    Paging,
    /// Requests recomputed because the KV cache was full.
    KvPreemption,
    Disk,
    Prefill,
    Compression,
    Queue,
    ModelMemory,
    MetalMemory,
    Cpu,
    DraftRejection,
    GpuIdle,
}

/// Every signal, the host's limits before the workload: when several are
/// unusual at once, the first is named as the reason. An idle GPU comes
/// last: it is what a slowdown looks like, and a reason only by itself.
/// A full KV cache comes before the disk work and the prefill it causes: a
/// recomputed request reads its prompt again, from the SSD cache or anew.
pub(crate) const SIGNALS: [Signal; 13] = [
    Signal::Thermal,
    Signal::Pressure,
    Signal::Paging,
    Signal::KvPreemption,
    Signal::Disk,
    Signal::Prefill,
    Signal::Compression,
    Signal::Queue,
    Signal::ModelMemory,
    Signal::MetalMemory,
    Signal::Cpu,
    Signal::DraftRejection,
    Signal::GpuIdle,
];

/// When a signal's value matters: the level it must reach at all, and how
/// far above its usual value it must be (a share of that value, and at least
/// a fixed step).
struct Limits {
    from: f64,
    share: f64,
    least: f64,
}

fn usual_rate(usual: f64) -> String {
    if usual < 1.0 {
        "usual none".into()
    } else {
        format!("usual {}", rate(usual as u64))
    }
}

/// Requests recomputed, in words: `1 request`, `3 requests`.
fn recomputed(count: Option<f64>) -> String {
    let count = count.unwrap_or_default().max(0.0) as u64;
    format!("{count} request{}", if count == 1 { "" } else { "s" })
}

impl Signal {
    /// A reading of the host or the runtime, which is watched all the time.
    /// The rest is the workload (requests and their prompts): that changes
    /// because someone asked, and is only ever the reason for a slowdown.
    fn host(self) -> bool {
        !matches!(self, Self::Prefill | Self::Queue)
    }

    /// Causal priority tier: host hard limits (`0`) and KV preemption (`1`)
    /// come before GPU-sharing prefill (`2`), which comes before resource
    /// contention signals (`3`, ranked by onset alignment and strength), and
    /// GPU idle (`4`) is a symptom fallback only.
    fn tier(self) -> u8 {
        match self {
            Self::Thermal | Self::Pressure | Self::Paging => 0,
            Self::KvPreemption => 1,
            Self::Prefill => 2,
            Self::Disk
            | Self::Compression
            | Self::Queue
            | Self::ModelMemory
            | Self::MetalMemory
            | Self::Cpu
            | Self::DraftRejection => 3,
            Self::GpuIdle => 4,
        }
    }

    pub(crate) fn cause(self) -> CorrelationCause {
        match self {
            Self::Thermal => CorrelationCause::Thermal,
            Self::Pressure => CorrelationCause::MemoryPressure,
            Self::Paging => CorrelationCause::Paging,
            Self::KvPreemption => CorrelationCause::KvPreemption,
            Self::Disk => CorrelationCause::DiskIo,
            Self::Prefill => CorrelationCause::ConcurrentPrefill,
            Self::Compression => CorrelationCause::Compression,
            Self::Queue => CorrelationCause::Queueing,
            Self::ModelMemory => CorrelationCause::ModelMemory,
            Self::MetalMemory => CorrelationCause::MetalMemory,
            Self::Cpu => CorrelationCause::Cpu,
            Self::DraftRejection => CorrelationCause::DraftAcceptance,
            Self::GpuIdle => CorrelationCause::GpuIdle,
        }
    }

    pub(crate) fn value(self, o: &CorrelationObservation) -> Option<f64> {
        match self {
            // Judged in the pressure level's steps, so heat that rises from
            // a level held while speed was usual counts too.
            // A card held back for heat or a busy GPU whose clock is held back
            // counts as heavy pressure (even before OSThermalNotification fires).
            Self::Thermal => {
                let held = (o.clock_held.is_some() || o.gpu_throttled).then_some(2);
                o.thermal
                    .rank()
                    .max(o.gpu_heat.map(|hot| if hot { 2 } else { 0 }))
                    .max(held)
                    .map(f64::from)
            }
            Self::Pressure => Some(f64::from(o.pressure)),
            Self::Paging => Some(o.paging_rate as f64),
            Self::KvPreemption => o.preempted,
            // Cache blocks moved count as disk work whatever the byte rate.
            // Streamed lookup tables (Engram n-gram rows) are read by design
            // and excluded so they are never blamed as a disk slowdown.
            Self::Disk => {
                if !o.disk_counters_available
                    && o.disk.read.is_none()
                    && o.disk.write.is_none()
                    && o.disk.loads == 0
                    && o.disk.saves == 0
                {
                    return None;
                }
                let read = o.disk.read.unwrap_or(0).saturating_sub(o.disk.table);
                let traffic = read.max(o.disk.write.unwrap_or(0));
                Some(if o.disk.loads.saturating_add(o.disk.saves) > 0 {
                    traffic.max(DISK_ACTIVE_RATE) as f64
                } else {
                    traffic as f64
                })
            }
            // A prompt being read only slows an answer being written.
            Self::Prefill => Some(if o.generating > 0 {
                o.prefilling as f64
            } else {
                0.0
            }),
            Self::Compression => Some(o.compression_rate as f64),
            Self::Queue => o.waiting_requests.map(|waiting| waiting as f64),
            Self::ModelMemory => fraction(o.model_memory, o.model_memory_max),
            Self::MetalMemory => fraction(o.metal_in_use, o.metal_alloc),
            Self::Cpu => o.cpu,
            // Judged as the share of draft tokens rejected, so that it is
            // unusual when it rises.
            Self::DraftRejection => o.draft_acceptance.map(|share| 1.0 - share),
            // Judged as the share of the GPU left idle, so that like every
            // other signal it is unusual when it rises.
            Self::GpuIdle => o.gpu_util.map(|gpu| 100.0 - f64::from(gpu.min(100))),
        }
    }

    fn limits(self, thresholds: Thresholds) -> Limits {
        let (from, share, least) = match self {
            // One request recomputed is already a full cache.
            Self::Thermal | Self::Prefill | Self::Queue | Self::KvPreemption => (1.0, 0.0, 1.0),
            Self::Pressure => (2.0, 0.0, 1.0),
            Self::Paging => (thresholds.swap_warn_rate as f64, 0.5, 0.0),
            Self::Disk => (DISK_ACTIVE_RATE as f64, 0.5, 0.0),
            Self::Compression => (thresholds.compression_warn_rate as f64, 0.5, 0.0),
            Self::ModelMemory | Self::MetalMemory => (0.90, 0.0, 0.02),
            // Half a core, and half as much again as usual.
            Self::Cpu => (50.0, 0.5, 50.0),
            // Under 70% accepted, and fifteen points fewer than usual.
            Self::DraftRejection => (0.30, 0.0, 0.15),
            // A GPU under 70% busy, and twenty points idler than usual.
            Self::GpuIdle => (30.0, 0.0, 20.0),
        };
        Limits { from, share, least }
    }

    /// The signal now, beside its usual value.
    fn describe(self, o: &CorrelationObservation, usual: f64) -> String {
        match self {
            Self::Thermal => {
                if o.thermal.limited() || o.gpu_heat == Some(true) {
                    o.thermal.reason()
                } else if let Some((mhz, max)) = o.clock_held {
                    format!("GPU clock held at {mhz}/{max} MHz")
                } else if o.gpu_throttled {
                    "GPU throttled".into()
                } else {
                    o.thermal.reason()
                }
            }
            Self::Pressure => format!(
                "memory pressure {}",
                if o.pressure >= 4 { "critical" } else { "watch" }
            ),
            Self::Paging => format!("paging {} ({})", rate(o.paging_rate), usual_rate(usual)),
            Self::KvPreemption => format!(
                "KV cache full · {} recomputed (usual {usual:.0})",
                recomputed(o.preempted)
            ),
            Self::Disk => format!(
                "{} ({})",
                o.disk_label().unwrap_or_else(|| "disk work".into()),
                usual_rate(usual)
            ),
            Self::Prefill => match o.prefill_prompt {
                Some(prompt) => format!("{} prefill beside generation", compact_tokens(prompt)),
                None => "prefill beside generation".into(),
            },
            Self::Compression => format!(
                "compression {} ({})",
                rate(o.compression_rate),
                usual_rate(usual)
            ),
            Self::Queue => format!(
                "{} waiting (usual {usual:.0})",
                o.waiting_requests.unwrap_or_default()
            ),
            Self::ModelMemory => format!(
                "model MEM {:.0}% of ceiling (usual {:.0}%)",
                fraction(o.model_memory, o.model_memory_max).unwrap_or_default() * 100.0,
                usual * 100.0
            ),
            Self::MetalMemory => format!(
                "Metal MEM {:.0}% (usual {:.0}%)",
                fraction(o.metal_in_use, o.metal_alloc).unwrap_or_default() * 100.0,
                usual * 100.0
            ),
            Self::Cpu => format!(
                "runtime CPU {:.0}% (usual {usual:.0}%)",
                o.cpu.unwrap_or_default()
            ),
            Self::DraftRejection => format!(
                "draft acceptance {:.0}% (usual {:.0}%)",
                o.draft_acceptance.unwrap_or_default() * 100.0,
                (1.0 - usual) * 100.0
            ),
            Self::GpuIdle => format!(
                "GPU {}% (usual {:.0}%)",
                o.gpu_util.unwrap_or_default(),
                100.0 - usual
            ),
        }
    }
}

/// A signal that is unusual in this sample, scored by onset alignment and
/// excess over its threshold/spread.
struct Finding {
    signal: Signal,
    text: String,
    strength: f64,
    onset_aligned: bool,
}

/// Rank unusual signals: physical causal tier first (`Thermal`/`Pressure`/
/// `Paging` > `KvPreemption` > `Prefill` > contention > symptom-only
/// `GpuIdle`), then onset alignment, then normalized excess strength
/// descending, with `SIGNALS` order as deterministic tie-breaker.
fn rank_findings(findings: &mut [Finding]) {
    let fallback = |signal: Signal| {
        SIGNALS
            .iter()
            .position(|known| *known == signal)
            .unwrap_or(SIGNALS.len())
    };
    findings.sort_by(|a, b| {
        a.signal
            .tier()
            .cmp(&b.signal.tier())
            .then_with(|| b.onset_aligned.cmp(&a.onset_aligned))
            .then_with(|| b.strength.total_cmp(&a.strength))
            .then_with(|| fallback(a.signal).cmp(&fallback(b.signal)))
    });
}

fn seconds_between(from: Option<SystemTime>, to: Option<SystemTime>) -> f64 {
    from.zip(to)
        .and_then(|(from, to)| to.duration_since(from).ok())
        .map_or(0.0, |gap| gap.as_secs_f64())
}

pub(crate) fn threshold_with_hysteresis(
    value: u64,
    was_active: bool,
    enter: u64,
    exit: u64,
) -> bool {
    value >= if was_active { exit } else { enter }
}

pub(crate) fn classify(sample: &mut Sample, previous: Option<&Sample>, thresholds: Thresholds) {
    // Swap always counts; file paging counts while memory is tight.
    let swap_churn = sample.paging_churn();
    let llm = llm_is_observed(sample);
    let previous_impact = previous.map(|sample| sample.impact.as_str());
    // Watch paging is below "Paging active": it must not lower the entry
    // rate to the exit rate, or 2 MiB/s would read as active.
    let was_paging = matches!(
        previous_impact,
        Some("PAGING ACTIVE" | "HEAVY PAGING" | "SWAP THRASHING")
    );
    let was_compressing = matches!(previous_impact, Some("COMPRESSION ACTIVE"));
    let was_gpu_busy = matches!(previous_impact, Some("GPU BUSY"));
    let swap_critical_rate = thresholds.swap_critical_rate;
    let paging_active = threshold_with_hysteresis(
        swap_churn,
        was_paging,
        PAGING_ACTIVE_ENTER_RATE,
        thresholds.swap_warn_exit,
    );
    // Compression is memory being squeezed, once it is heavy: at the
    // warning rate for three seconds or more, or a gibibyte compressed in
    // one spike (`compression_heavy`, which the collector's spike tracker
    // sets). A second of compression is a blip and raises nothing; the
    // state then holds until the rate falls under the exit rate. Pages read
    // back are a process waking with its memory in the compressor, not a
    // shortage, so decompression neither raises the state nor holds it.
    let compression_active = sample.compression_heavy
        || (was_compressing && sample.compress >= thresholds.compression_warn_exit);
    let watch_paging = swap_churn >= thresholds.swap_warn_rate;
    let swap_thrashing =
        sample.swap_in >= swap_critical_rate && sample.swap_out >= swap_critical_rate;
    // With swap off, a full Mac drops file-backed pages (model weights too)
    // and reads them straight back: that is its heavy paging, once it lasts
    // `FILE_THRASH_SAMPLES` samples. A single second of it is a burst.
    let file_burst = sample.memory_tight() && sample.page_in >= 2 * swap_critical_rate;
    sample.file_thrash_samples = if file_burst {
        previous
            .map_or(0, |previous| previous.file_thrash_samples)
            .saturating_add(1)
    } else {
        0
    };
    let file_thrashing = sample.file_thrash_samples >= crate::config::FILE_THRASH_SAMPLES;
    let heavy_paging = sample.swap_out >= 2 * swap_critical_rate
        || sample.swap_growth >= (2 * swap_critical_rate) as i64
        || file_thrashing;
    let page_in_recovery = sample.swap_in >= 2 * swap_critical_rate && sample.swap_growth <= 0;
    let gpu_busy = threshold_with_hysteresis(
        sample.gpu_util.unwrap_or_default() as u64,
        was_gpu_busy,
        thresholds.gpu_warn_load,
        thresholds.gpu_warn_exit,
    ) && llm;
    let gpu_issue = crate::gpu_findings::detect(sample, previous_impact);
    let native_counters_available = sample.total_memory > 0
        && sample.availability.is_some()
        && sample.pressure != "UNKNOWN"
        && sample.vm_available
        && sample.swap_available;
    let (impact, tone, health, grade, limiter) = if !sample.rate_ready {
        (
            "SAMPLING",
            Tone::Cyan,
            None,
            "SAMPLING",
            "collecting baseline",
        )
    } else if !native_counters_available {
        (
            "DATA LIMITED",
            Tone::Muted,
            None,
            "UNKNOWN",
            "native counter unavailable",
        )
    } else if sample.pressure == "RED" {
        (
            "MEMORY BOTTLENECK",
            Tone::Red,
            Some(10),
            "CRITICAL",
            "memory pressure",
        )
    } else if swap_thrashing {
        ("SWAP THRASHING", Tone::Red, Some(20), "POOR", "swap thrash")
    } else if heavy_paging {
        ("HEAVY PAGING", Tone::Red, Some(30), "POOR", "disk paging")
    } else if page_in_recovery {
        (
            "PAGE-IN RECOVERY",
            Tone::Red,
            Some(45),
            "RECOVERING",
            "page-in recovery",
        )
    } else if let Some(issue) = &gpu_issue {
        (
            issue.impact(),
            Tone::Yellow,
            Some(issue.health()),
            "DEGRADED",
            issue.limiter(),
        )
    } else if sample.pressure == "YELLOW" {
        (
            "MEMORY STRESS",
            Tone::Yellow,
            Some(55),
            "DEGRADED",
            "tight memory",
        )
    } else if sample.thermal_state.limited() {
        (
            "THERMAL LIMIT",
            Tone::Yellow,
            Some(60),
            "DEGRADED",
            "thermal limit",
        )
    } else if paging_active {
        (
            "PAGING ACTIVE",
            // Same band as the paging chart: red from the critical rate.
            if swap_churn >= swap_critical_rate {
                Tone::Red
            } else {
                Tone::Yellow
            },
            Some(65),
            "CONSTRAINED",
            "active paging",
        )
    } else if compression_active {
        (
            "COMPRESSION ACTIVE",
            Tone::Yellow,
            Some(70),
            "CONSTRAINED",
            "compression churn",
        )
    } else if watch_paging {
        (
            "WATCH PAGING",
            Tone::Yellow,
            Some(85),
            "GOOD",
            "light paging",
        )
    } else if gpu_busy {
        ("GPU BUSY", Tone::Cyan, Some(100), "HEALTHY", "GPU activity")
    } else if llm {
        ("LLM READY", Tone::Green, Some(100), "HEALTHY", "none")
    } else {
        ("IDLE", Tone::Green, Some(100), "HEALTHY", "none")
    };
    sample.impact = impact.into();
    sample.impact_tone = tone;
    sample.gpu_issue = gpu_issue.filter(|issue| issue.impact() == impact);
    sample.health = health;
    sample.grade = grade.into();
    sample.limiter = limiter.into();
}

pub(crate) fn signal_summary(sample: &Sample) -> String {
    match sample.impact.as_str() {
        "SWAP THRASHING" => format!(
            "in {} / out {}",
            rate(sample.swap_in),
            rate(sample.swap_out)
        ),
        "HEAVY PAGING" if sample.memory_tight() && sample.page_in > 0 => format!(
            "page-in {} · swap {} / growth {}",
            rate(sample.page_in),
            rate(sample.swap_in + sample.swap_out),
            signed_rate(sample.swap_growth)
        ),
        "HEAVY PAGING" => format!(
            "swap {} / growth {}",
            rate(sample.swap_in + sample.swap_out),
            signed_rate(sample.swap_growth)
        ),
        "MEMORY BOTTLENECK" => format!(
            "native pressure critical · LLM {} · {}",
            bytes(sample.runtime_memory()),
            sample.memory_use_label()
        ),
        "PAGE-IN RECOVERY" => format!(
            "page-in {} · growth {}",
            rate(sample.swap_in),
            signed_rate(sample.swap_growth)
        ),
        "CPU OFFLOAD" | "VRAM FULL" | "GPU THROTTLED" if sample.gpu_issue.is_some() => {
            sample.gpu_issue.as_ref().unwrap().evidence()
        }
        "GPU BUSY" if !sample.correlation.summary.is_empty() => sample.correlation.summary.clone(),
        // The speed beside the load only while it is measured live: the
        // server's lifetime average says nothing about this load.
        "GPU BUSY" if sample.llm_generation_tps_live => format!(
            "GPU {}% busy · {}",
            sample.gpu_util.unwrap_or(0),
            llm_generation_rate_label(sample)
        ),
        "GPU BUSY" => format!("GPU {}% busy", sample.gpu_util.unwrap_or(0)),
        "LLM READY" => format!(
            "{} process{} · {} · {} · cache {}",
            sample.llm_count,
            if sample.llm_count == 1 { "" } else { "es" },
            llm_generation_rate_label(sample),
            llm_prefill_rate_label(sample),
            percent(sample.llm_cache_efficiency)
        ),
        _ => sample.limiter.clone(),
    }
}

pub(crate) fn llm_is_observed(sample: &Sample) -> bool {
    sample.llm_count > 0
        || sample.llm_source == TelemetrySource::Live
        || sample.llm_generation_tps.is_some()
        || sample.llm_model != "not detected"
}

/// The usual generation speed, and the speed below which it is slow.
fn slow_range(speed: &Usual) -> Option<(f64, f64)> {
    speed
        .range(SLOW_SHARE, SLOW_MIN_TPS)
        .map(|(usual, margin)| (usual, (usual - margin).max(0.0)))
}

/// Generation speeds kept to compare with: about fifty minutes of
/// generation, so that each kind of work has enough of its own.
const SPEED_HISTORY: usize = 3000;
/// Requests writing at once are grouped from this many up.
const MANY_REQUESTS: u64 = 4;

/// The work a speed was measured on. Speed depends on it: on one server's
/// week of requests a lone answer ran at 83 tok/s with under 1k tokens of
/// context and 54 tok/s with 64k–128k, and each answer ran at 73, 55, 43
/// and 31 tok/s with one to four requests writing at once. With a draft it
/// depends on the text as well: on another server a lone short answer ran
/// at 123 tok/s when the draft landed 7.8 tokens a verify pass and at 88
/// when it landed 5.55: 15.8 and 15.9 passes a second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Work {
    pub(crate) requests: u64,
    pub(crate) context: Option<u64>,
    /// Tokens a verify pass emitted, when the runtime counts them: speed
    /// over them is the machine's verify passes a second.
    pub(crate) tokens_per_pass: Option<f64>,
    /// Bytes a pass read at this context: the model's weights and the KV
    /// cache of the context, when the model's facts give both.
    pub(crate) pass_bytes: Option<f64>,
    /// What each token of context adds to `pass_bytes`, when it is known:
    /// speeds kept at another depth are taken to this one with it.
    pub(crate) kv: Option<f64>,
}

impl Work {
    fn of(o: &CorrelationObservation) -> Self {
        let requests = if o.generating > 0 {
            o.generating
        } else {
            o.active_requests.unwrap_or(1)
        };
        let bytes = o.pass_weights.zip(o.kv_per_token).zip(o.context);
        Self {
            requests: requests.clamp(1, MANY_REQUESTS),
            context: o.context,
            tokens_per_pass: o.tokens_per_pass,
            // A batch reads the weights once and each sequence's cache, so
            // the requests' context together is what its passes read.
            pass_bytes: bytes
                .map(|((weights, kv), context)| weights as f64 + kv as f64 * context as f64),
            kv: bytes.map(|((_, kv), _)| kv as f64),
        }
    }

    /// The kind of work its speeds are kept across runs as.
    fn kind(self) -> Kind {
        Kind {
            band: Band::of(self.context),
            requests: self.requests,
            per: if self.tokens_per_pass.is_some() {
                Per::Pass
            } else {
                Per::Token
            },
        }
    }

    /// How much longer a pass of this work takes than one `depth` tokens
    /// deep, from the bytes each reads; 1 where they are not known.
    fn deeper_than(self, depth: Option<u64>) -> f64 {
        match (self.pass_bytes, self.kv, self.context, depth) {
            (Some(here), Some(kv), Some(context), Some(depth)) => {
                let there = here + kv * (depth as f64 - context as f64);
                if here > 0.0 && there > 0.0 {
                    here / there
                } else {
                    1.0
                }
            }
            _ => 1.0,
        }
    }

    /// `speed`, measured on this work, as it is kept across runs: per
    /// verify pass where the passes are counted, at its band's depth.
    fn kept(self, speed: f64) -> f64 {
        speed / self.tokens_per_pass.unwrap_or(1.0)
            * self.deeper_than(Band::of(self.context).depth())
    }

    /// The same number of requests, with a context within a factor of two
    /// (or no context known for either).
    fn like(self, other: Self) -> bool {
        self.requests == other.requests
            && match (self.context, other.context) {
                (Some(a), Some(b)) => a.max(1) <= b.max(1) * 2 && b.max(1) <= a.max(1) * 2,
                (None, None) => true,
                _ => false,
            }
    }

    /// `speed`, measured on this work, as it would read on `to`: at `to`'s
    /// tokens per pass when both are counted, so the verify passes a second
    /// are what is compared, and at `to`'s depth when the bytes a pass reads
    /// are known for both, since a pass takes as long as its reads. `None`
    /// when `to` is judged per pass and this work's passes are not known.
    fn speed_at(self, speed: f64, to: Self) -> Option<f64> {
        let text = match (self.tokens_per_pass, to.tokens_per_pass) {
            (Some(from), Some(to)) => to / from,
            (None, Some(_)) => return None,
            _ => 1.0,
        };
        let depth = match (self.pass_bytes, to.pass_bytes) {
            (Some(from), Some(to)) => from / to,
            _ => 1.0,
        };
        Some(speed * text * depth)
    }

    /// What it is, in words: `1 request · 40k context`.
    fn label(self) -> String {
        let requests = format!(
            "{}{} request{}",
            self.requests,
            if self.requests >= MANY_REQUESTS {
                "+"
            } else {
                ""
            },
            if self.requests == 1 { "" } else { "s" }
        );
        match self.context {
            Some(context) => format!("{requests} · {} context", compact_tokens(context)),
            None => requests,
        }
    }
}

/// Whether speeds kept across runs are of `work`'s kind: as many
/// requests writing, and a context in the same band.
fn kept_for(seed: &Seed, work: Work) -> bool {
    seed.kind.requests == work.requests && seed.kind.band == Band::of(work.context)
}

/// What takes a kept speed to `work`: its tokens per pass where speeds were
/// kept per pass, and its depth. `None` when one counts passes and the
/// other does not: a pass and a token are not the same speed.
fn kept_at(seed: &Seed, work: Work) -> Option<f64> {
    let text = match (seed.kind.per, work.tokens_per_pass) {
        (Per::Pass, Some(tokens)) => tokens,
        (Per::Token, None) => 1.0,
        _ => return None,
    };
    Some(text / work.deeper_than(seed.kind.band.depth()))
}

/// Earlier generation speeds, each with the work it was measured on. A
/// speed is judged against earlier samples of similar work.
#[derive(Clone, Default)]
pub(crate) struct Speeds {
    /// Each speed with its work and the requests that wrote it.
    samples: VecDeque<(f64, Work, Option<u64>)>,
    /// Usual speeds kept from earlier runs, a window per kind of work:
    /// what the work this run has not yet done is judged against.
    earlier: Vec<Seed>,
}

impl Speeds {
    fn learn(&mut self, speed: f64, work: Work, requests: Option<u64>) {
        if !speed.is_finite() {
            return;
        }
        self.samples.push_back((speed, work, requests));
        while self.samples.len() > SPEED_HISTORY {
            self.samples.pop_front();
        }
    }

    /// The usual speed for `work`: from its latest earlier samples of
    /// similar work, each taken at `work`'s tokens per pass and depth. Work
    /// not seen before has no usual speed until it has been seen: it is
    /// learned, never judged against different work.
    pub(crate) fn usual(&self, work: Work) -> Usual {
        self.judged(work).0
    }

    /// Whether the usual speed for `work` was learned on one request
    /// alone. One answer's speed swings with its text, most of all with a
    /// draft: on one server a single answer ran at 55, then 115, then 55
    /// tok/s at the same depth on a busy GPU. Its fast stretch is not what
    /// the work usually runs at, so it judges nothing until a second
    /// request, or earlier runs, say what is usual. Speed judged per
    /// verify pass has the draft's share taken out already.
    fn one_request(&self, work: Work) -> bool {
        if work.tokens_per_pass.is_some()
            || self
                .earlier
                .iter()
                .any(|seed| kept_for(seed, work) && kept_at(seed, work).is_some())
        {
            return false;
        }
        let mut requests = self
            .samples
            .iter()
            .rev()
            .filter(|(_, earlier, _)| earlier.like(work))
            .take(WINDOW)
            .map(|(_, _, requests)| *requests);
        match requests.next() {
            Some(Some(first)) => requests.all(|other| other == Some(first)),
            _ => false,
        }
    }

    /// Samples collected toward the baseline for `work`: `(have, needed)`.
    pub(crate) fn progress(&self, work: Work) -> (usize, usize) {
        let have = self
            .samples
            .iter()
            .rev()
            .filter(|(_, earlier, _)| earlier.like(work))
            .filter_map(|(speed, earlier, _)| earlier.speed_at(*speed, work))
            .take(LEARN_SAMPLES)
            .count();
        (have, LEARN_SAMPLES)
    }

    /// The usual speed for `work`, as `usual` gives it; and the earlier
    /// runs' speeds it was taken with, if any. Until this run has a
    /// usual speed of its own for the work, earlier runs' speeds of its
    /// kind stand in for it, after the few of its own; from then on it is
    /// judged against itself alone, as a run that keeps none is.
    fn judged(&self, work: Work) -> (Usual, Option<&Seed>) {
        let mut speeds: Vec<f64> = self
            .samples
            .iter()
            .rev()
            .filter(|(_, earlier, _)| earlier.like(work))
            .filter_map(|(speed, earlier, _)| earlier.speed_at(*speed, work))
            .take(WINDOW)
            .collect();
        let here = speeds.len();
        let kept = self
            .earlier
            .iter()
            .filter(|_| here < LEARN_SAMPLES)
            .filter(|seed| kept_for(seed, work))
            .find_map(|seed| kept_at(seed, work).map(|factor| (seed, factor)));
        if let Some((seed, factor)) = kept {
            speeds.extend(
                seed.speeds
                    .iter()
                    .rev()
                    .take(WINDOW - here)
                    .map(|speed| speed * factor),
            );
        }
        let mut usual = Usual::default();
        usual.relearn(speeds.into_iter().rev());
        (usual, kept.map(|(seed, _)| seed))
    }

    /// A slower speed for this work has held with nothing else unusual: it
    /// is how this work now runs. Earlier samples of the same work go, and
    /// so do earlier runs'.
    fn settle(&mut self, quiet: &[(f64, Work, Option<u64>)]) {
        self.samples
            .retain(|(_, earlier, _)| !quiet.iter().any(|(_, work, _)| earlier.like(*work)));
        self.earlier
            .retain(|seed| !quiet.iter().any(|(_, work, _)| kept_for(seed, *work)));
        for (speed, work, requests) in quiet {
            self.learn(*speed, *work, *requests);
        }
    }

    /// Judge against this run's speeds alone from now on.
    pub(crate) fn forget_earlier(&mut self) {
        self.earlier.clear();
    }
}

#[derive(Default)]
pub(crate) struct CorrelationEngine {
    /// The provider and model the usual values belong to.
    model: Option<(String, String)>,
    /// Generation speed with the work it was measured on, and every signal
    /// in `SIGNALS`, while speed was usual.
    pub(crate) speed: Speeds,
    /// The work generation was last seen doing.
    work: Work,
    host: [Usual; SIGNALS.len()],
    /// Each signal's unusual values in a row, with when the row began: held
    /// back from its usual value until it passes or has held long enough.
    held: [(Option<SystemTime>, Vec<f64>); SIGNALS.len()],
    /// Slow samples not yet enough in a row to be a slowdown.
    pending: Vec<CorrelationObservation>,
    episode: Option<Episode>,
    /// When generation was last seen running.
    seen: Option<SystemTime>,
    /// Seconds between the last two judged samples: the poll cadence, so
    /// "idle long ago" means the same at a 1 s and a 60 s interval.
    cadence: f64,
    /// A slowdown whose request ended while it was slow, not yet told.
    finished: Option<DropEnd>,
    /// Which requests were writing at the previous sample.
    writers: Vec<String>,
    /// Prefill is judged as generation is, with usual values of its own: a
    /// prompt being read works the machine differently from an answer
    /// being written.
    prefill: Option<Box<CorrelationEngine>>,
    /// The reason last journaled, and when it was last seen.
    told: Option<(CorrelationCause, Option<SystemTime>)>,
    /// Usual speeds kept across runs, when they are: what the engine
    /// judges against before it has learned its own, and where what it
    /// learns is saved. A reset keeps it.
    pub(crate) baselines: Option<Box<Baselines>>,
    /// The runtime's count of requests recomputed for want of KV cache,
    /// as last read.
    preemptions: Option<u64>,
    /// A live provider poll can be retained across several faster host polls.
    last_reading: Option<(SystemTime, CorrelationInsight)>,
    /// Judges prompts being read: no draft or text moves their speed, so
    /// one prompt's usual speed may judge it.
    prompts: bool,
    /// The GPU was unusually idle in the previous judged sample.
    gpu_idle_before: bool,
}

/// A slowdown from its first slow sample. The speed it fell from is fixed
/// here, and nothing is learned while it lasts: a slowdown that is still
/// going on must not become the usual speed by going on.
struct Episode {
    reference: f64,
    began: Option<SystemTime>,
    samples: u32,
    low: f64,
    /// Its latest slow speeds: their middle is the speed it is reported at.
    lows: VecDeque<f64>,
    /// Samples back at the usual speed, in a row.
    back: Vec<CorrelationObservation>,
    /// Reasons already journaled for this slowdown.
    reported: Vec<CorrelationCause>,
    /// Told as part of an earlier slowdown: its end is not journaled either.
    silent: bool,
    /// Its samples since something else was last unusual.
    quiet: Vec<CorrelationObservation>,
    /// The latest reason found in it, in words: once that reason passes
    /// while speed is still down, the slowdown is still its doing.
    reason: Option<(CorrelationCause, String)>,
    /// Told as below earlier runs' usual. Once it ends, earlier
    /// runs are not judged against again until the next one: the
    /// finding is told once a run, and a run that ended slow differs
    /// from them.
    earlier: bool,
}

impl CorrelationEngine {
    pub(crate) fn observe(
        &mut self,
        sample: &Sample,
        thresholds: Thresholds,
    ) -> CorrelationInsight {
        if sample.llm_remote {
            self.reset();
            return CorrelationInsight::default();
        }
        let model = (sample.llm_provider.clone(), sample.llm_model.clone());
        if self.model.as_ref() != Some(&model) {
            self.reset();
            self.model = Some(model);
        }
        if sample.llm_status == "stale" {
            self.interrupt_run();
            if let Some(track) = self.prefill.as_deref_mut() {
                track.interrupt_run();
            }
            self.preemptions = None;
            return CorrelationInsight::default();
        }
        let observed = sample.llm_observed_at.filter(|_| sample.llm_fresh());
        if let Some((_, last)) = self
            .last_reading
            .as_ref()
            .filter(|(at, _)| Some(*at) == observed)
        {
            let mut held = last.clone();
            held.ended = None;
            held.repeat = true;
            return held;
        }
        let current = CorrelationObservation::from_sample(sample);
        self.follow_baselines(sample, current.at);
        let insight = self.observe_phases(sample, current, thresholds);
        self.last_reading = observed.map(|at| (at, insight.clone()));
        insight
    }

    fn observe_phases(
        &mut self,
        sample: &Sample,
        mut current: CorrelationObservation,
        thresholds: Thresholds,
    ) -> CorrelationInsight {
        // A count that went back is a runtime that restarted: no rise.
        let total = sample.llm_preemptions_total;
        current.preempted = self
            .preemptions
            .zip(total)
            .and_then(|(before, now)| now.checked_sub(before))
            .map(|rise| rise as f64);
        self.preemptions = total;
        // With no answer being written, a prompt being read is the work to
        // judge. Beside an answer it is a reason, not a subject.
        let writing = current.stalled_for.is_some()
            || current
                .generation_tps
                .is_some_and(|tps| tps.is_finite() && tps > 0.0);
        if !writing {
            if let Some(reading) = current.reading(sample) {
                self.interrupt_run();
                let track = self.prefill.get_or_insert_with(|| {
                    Box::new(CorrelationEngine {
                        prompts: true,
                        ..Default::default()
                    })
                });
                let mut insight = track.judge(reading, thresholds);
                if insight.ended.is_none() {
                    insight.ended = track.finished.take();
                }
                insight.phase = Phase::Prefill;
                insight.summary =
                    insight
                        .summary
                        .replacen(Phase::Generation.label(), Phase::Prefill.label(), 1);
                return insight;
            }
        }
        if let Some(track) = self.prefill.as_deref_mut() {
            track.interrupt_run();
        }
        let mut insight = self.judge(current, thresholds);
        // A slowdown dropped because its request ended is closed on the
        // sample that notices, unless that sample already ends something.
        if insight.ended.is_none() {
            insight.ended = self.finished.take();
        }
        insight
    }

    /// Confirmation and recovery require consecutive comparable intervals.
    fn interrupt_run(&mut self) {
        self.writers.clear();
        self.pending.clear();
        self.gpu_idle_before = false;
        if let Some(open) = &mut self.episode {
            open.back.clear();
            open.quiet.clear();
        }
    }

    /// Judge one observation of a speed against earlier ones of similar work.
    fn judge(
        &mut self,
        current: CorrelationObservation,
        thresholds: Thresholds,
    ) -> CorrelationInsight {
        // A request that began or ended between two polls wrote for only
        // part of the interval its speed is divided over: such a sample is
        // shown, never judged or learned. The same writers at both ends of
        // the interval make it whole.
        let whole = !current.writers.is_empty() && current.writers == self.writers;
        if !whole {
            self.interrupt_run();
        }
        self.writers = current.writers.clone();
        let stalled = current.stalled_for.filter(|idle| *idle >= STALL_SECONDS);
        // A zero speed counts only beside a listed request that is writing:
        // an aggregate active count cannot tell "writing at 0 tok/s" from
        // "reading a prompt", which is prefill, not a slow answer.
        let speed = current
            .generation_tps
            .filter(|tps| tps.is_finite() && (*tps > 0.0 || current.generating > 0))
            .filter(|_| !current.nothing_writing());
        if stalled.is_none() && speed.is_none() {
            self.interrupt_run();
            // A slowdown waits through a pause between requests, but one put
            // on a prompt read beside the answers is over once the runtime is
            // idle: nothing is read beside anything, and the next request is
            // new work (the demo's next request ran at 249 tok/s under
            // "Generation slowed").
            let shared = self
                .episode
                .as_ref()
                .and_then(|open| open.reason.as_ref())
                .is_some_and(|(cause, _)| *cause == CorrelationCause::ConcurrentPrefill);
            if current.idle() && shared {
                if let Some(open) = self.episode.take() {
                    if open.earlier {
                        self.speed.forget_earlier();
                    }
                    if !open.silent {
                        self.finished = Some(DropEnd {
                            settled: false,
                            finished: true,
                            seconds: seconds_between(open.began, self.seen),
                            low: open.low,
                            rate: open.low,
                            reference: open.reference,
                        });
                    }
                }
            }
            // Nothing is generating: there is no speed to judge. A slowdown
            // waits for its next sample.
            return CorrelationInsight {
                usual_speed: slow_range(&self.speed.usual(self.work)),
                usual_for: self.work.label(),
                ..CorrelationInsight::default()
            };
        }
        // A slowdown whose request went idle long ago is over.
        let gap = seconds_between(self.seen, current.at);
        if gap >= SETTLE_SECONDS.max(3.0 * self.cadence) {
            self.keep_pending(thresholds);
            if let Some(open) = self.episode.take() {
                // Ended below earlier runs' usual: this run differs from
                // them, and is judged against itself from now on.
                if open.earlier {
                    self.speed.forget_earlier();
                }
                if !open.silent {
                    self.finished = Some(DropEnd {
                        settled: false,
                        finished: true,
                        seconds: seconds_between(open.began, self.seen),
                        low: open.low,
                        rate: open.low,
                        reference: open.reference,
                    });
                }
            }
        }
        if gap > 0.0 {
            self.cadence = gap;
        }
        self.seen = current.at;
        // A request that stops producing tokens is observed, not inferred.
        if let Some(idle) = stalled {
            return self.stall(&current, idle, thresholds);
        }
        let speed = speed.unwrap_or_default();
        // A request that has just gone quiet may be about to stall: its
        // near-zero speed is neither slow nor usual until that is known.
        let quiet = current.stalled_for.is_some_and(|idle| idle >= 0.5) || !whole;
        // Judged against earlier samples of similar work: a longer context
        // or another request writing beside it is expected to be slower.
        let work = Work::of(&current);
        self.work = work;
        let (expected, earlier_runs) = self.speed.judged(work);
        // Work this run has no usual speed for yet is judged against
        // earlier runs': the runtime version they were measured on.
        let earlier_runs = earlier_runs.map(|seed| seed.runtime.clone());
        let usual_for = work.label();
        let usual = slow_range(&expected);
        let baseline_progress = usual.is_none().then(|| self.speed.progress(work));
        let low = expected
            .below(speed, SLOW_SHARE, SLOW_MIN_TPS)
            .filter(|_| !quiet && (self.prompts || !self.speed.one_request(work)));
        // A sample clearly below earlier runs' usual says so from the
        // first: a slowdown it becomes only as any other does.
        let against = earlier_runs
            .as_ref()
            .zip(low.filter(|level| *level > 0.0))
            .map(|(then, level)| self.below_earlier((level - speed) / level * 100.0, then));
        // Outside a slowdown a sample still says what is unusual in it: its
        // own speed, and any reading of the host.
        let steady = |usual: Option<(f64, f64)>,
                      progress: Option<(usize, usize)>,
                      watched: Vec<Finding>,
                      against: Option<BelowEarlier>| {
            let mut unusual: Vec<CorrelationCause> =
                watched.iter().map(|found| found.signal.cause()).collect();
            let mut notes: Vec<String> = watched.into_iter().map(|found| found.text).collect();
            if let Some(below) = &against {
                unusual.insert(0, CorrelationCause::EarlierRuns);
                notes.insert(0, below.sentence());
            }
            CorrelationInsight {
                direction: if usual.is_some() {
                    ThroughputDirection::Flat
                } else {
                    ThroughputDirection::Unknown
                },
                delta_percent: usual
                    .filter(|(usual, _)| *usual > 0.0)
                    .map(|(usual, _)| (speed - usual) / usual * 100.0),
                usual_speed: usual,
                baseline_progress: progress,
                usual_for: usual_for.clone(),
                slow: low.is_some(),
                unusual,
                notes,
                earlier: against,
                ..CorrelationInsight::default()
            }
        };
        let watched = self.watched(&current, thresholds);
        // One idle GPU reading in a row is not a reason: Apple's counter
        // averages the poll, and a request that finished partway through
        // it reads as idle (40% as the demo's last answer ended).
        let gpu_idle = watched.iter().any(|found| found.signal == Signal::GpuIdle);
        let gpu_idle_held = gpu_idle && self.gpu_idle_before;
        self.gpu_idle_before = gpu_idle;

        let mut opening = Vec::new();
        let mut open = match (self.episode.take(), low) {
            (Some(mut open), _) => {
                open.samples += 1;
                if let Some(level) = low {
                    // What this work should run at, as the work changes.
                    open.reference = level;
                    open.back.clear();
                    open.low = open.low.min(speed);
                    open.lows.push_back(speed);
                } else if !quiet {
                    open.back.push(current.clone());
                }
                open
            }
            (None, Some(reference)) => {
                self.pending.push(current.clone());
                if self.pending.len() < SLOW_SAMPLES {
                    return steady(usual, baseline_progress, watched, against);
                }
                let speeds: Vec<f64> = self
                    .pending
                    .iter()
                    .filter_map(|o| o.generation_tps)
                    .collect();
                let began = self.pending[0].at;
                let samples = self.pending.len() as u32;
                opening = std::mem::take(&mut self.pending);
                // `current` is the last element and is inspected below with `gpu_idle_held`.
                opening.pop();
                Episode {
                    reference,
                    began,
                    samples,
                    low: speeds.iter().copied().fold(speed, f64::min),
                    lows: speeds.into(),
                    back: Vec::new(),
                    reported: Vec::new(),
                    silent: false,
                    quiet: Vec::new(),
                    reason: None,
                    earlier: false,
                }
            }
            (None, None) => {
                // An ordinary sample; a slow one or two before it were too.
                if !quiet {
                    self.keep_pending(thresholds);
                    self.learn(&current, thresholds);
                }
                let updated_progress = usual.is_none().then(|| self.speed.progress(work));
                return steady(usual, updated_progress, watched, None);
            }
        };
        while open.lows.len() > SLOW_SAMPLES {
            open.lows.pop_front();
        }
        let seconds = seconds_between(open.began, current.at);
        let ended = |settled: bool, open: &Episode| {
            (!open.silent).then_some(DropEnd {
                settled,
                finished: false,
                seconds,
                low: open.low,
                rate: speed,
                reference: open.reference,
            })
        };

        // Back at its usual speed for three samples: it recovered.
        if open.back.len() >= SLOW_SAMPLES {
            // Told below earlier runs once: the run judges itself.
            if open.earlier {
                self.speed.forget_earlier();
            }
            for observation in &open.back {
                self.learn(observation, thresholds);
            }
            return CorrelationInsight {
                ended: ended(false, &open),
                ..steady(usual, baseline_progress, watched, None)
            };
        }

        // The number of requests and their context are not reasons: the
        // usual speed is already the one for this work.
        let mut findings = self.reasons(&current, thresholds, gpu_idle_held);
        // When an episode confirms at `SLOW_SAMPLES`, also include unusual
        // signals from its opening samples (`pending[0..SLOW_SAMPLES-1]`) so a
        // 1–2s burst (e.g. compression, paging or disk I/O) that triggered the
        // drop and already passed by sample 3 is still attributed and painted
        // across every correlated chart.
        if !opening.is_empty() {
            for earlier in opening.iter().rev() {
                for found in self.reasons(earlier, thresholds, false) {
                    if let Some(existing) =
                        findings.iter_mut().find(|seen| seen.signal == found.signal)
                    {
                        if found.strength > existing.strength {
                            existing.strength = found.strength;
                        }
                        existing.onset_aligned |= found.onset_aligned;
                    } else {
                        findings.push(found);
                    }
                }
            }
            rank_findings(&mut findings);
        }
        // With no reason at all, a slower speed that holds becomes usual.
        if !findings.is_empty() {
            open.quiet.clear();
        } else {
            open.quiet.push(current.clone());
            let extra = open.quiet.len().saturating_sub(WINDOW);
            open.quiet.drain(..extra);
        }
        if seconds_between(open.quiet.first().and_then(|o| o.at), current.at) >= SETTLE_SECONDS {
            // Nothing else is unusual and it has held: this is how fast
            // generation now runs.
            let quiet: Vec<(f64, Work, Option<u64>)> = open
                .quiet
                .iter()
                .filter_map(|o| {
                    o.generation_tps
                        .map(|speed| (speed, Work::of(o), o.requests()))
                })
                .collect();
            self.speed.settle(&quiet);
            // Settled below earlier runs' usual: this run differs from
            // them, and is judged against itself from now on.
            // Keep host baselines intact: an unexplained speed change must not
            // erase what healthy pressure, thermal, or paging looked like.
            if open.earlier {
                self.speed.forget_earlier();
            }
            let settled_usual = slow_range(&self.speed.usual(work));
            let settled_progress = settled_usual.is_none().then(|| self.speed.progress(work));
            return CorrelationInsight {
                ended: ended(true, &open),
                ..steady(settled_usual, settled_progress, Vec::new(), None)
            };
        }

        let shown = median(open.lows.iter().copied().collect());
        let percent = (shown - open.reference) / open.reference * 100.0;
        let rate_label = format!(
            "gen ↓{:.1}% ({:.1}→{shown:.1} tok/s)",
            percent.abs(),
            open.reference
        );
        let mut cause = findings
            .first()
            .map(|found| found.signal.cause())
            .unwrap_or_default();
        let texts: Vec<&str> = findings.iter().map(|found| found.text.as_str()).collect();
        if let Some(first) = findings.first() {
            open.reason = Some((cause, first.text.clone()));
        }
        // What was unusual has passed and speed is still down: the slowdown
        // keeps the reason it was found with, said as past.
        let earlier = if findings.is_empty() {
            open.reason
                .clone()
                .map(|(was, text)| (was, format!("{text} earlier")))
        } else {
            None
        };
        if let Some((was, _)) = &earlier {
            cause = *was;
        }
        // Judged against earlier runs alone, with nothing else unusual:
        // that this work now runs below them is the finding.
        let below = match &earlier_runs {
            Some(then) if cause == CorrelationCause::None => {
                cause = CorrelationCause::EarlierRuns;
                open.earlier = true;
                Some(self.below_earlier(-percent, then))
            }
            _ => None,
        };
        // One Journal row per reason in a slowdown, and none for a slowdown
        // that repeats the last one's reason within a minute.
        let same_story = self.told.is_some_and(|(told, at)| {
            told == cause && seconds_between(at, current.at) < SAME_STORY_SECONDS
        });
        if open.reported.is_empty() && same_story {
            open.reported.push(cause);
            open.silent = true;
        }
        // What was unusual has passed while speed is still down: that is
        // the tail of the same slowdown, not a new finding.
        let faded = findings.is_empty() && !open.reported.is_empty();
        let repeat = faded || open.reported.contains(&cause);
        if !repeat {
            open.reported.push(cause);
            open.silent = false;
        }
        if !faded {
            self.told = Some((cause, current.at));
        }
        let insight = CorrelationInsight {
            phase: Phase::Generation,
            direction: ThroughputDirection::Down,
            cause,
            summary: if let Some((_, text)) = &earlier {
                format!("{rate_label} · {text}")
            } else if cause == CorrelationCause::EarlierRuns {
                format!("{rate_label} · {}", cause.label())
            } else if texts.is_empty() {
                format!("{rate_label} · nothing else unusual")
            } else {
                format!(
                    "{rate_label} · unusual: {}",
                    texts
                        .iter()
                        .take(2)
                        .copied()
                        .collect::<Vec<_>>()
                        .join(" + ")
                )
            },
            details: if texts.is_empty() {
                String::new()
            } else {
                format!("{} · {}", cause.label(), texts.join(" · "))
            },
            lead: texts
                .first()
                .map(|text| (*text).to_owned())
                .or_else(|| earlier.as_ref().map(|(_, text)| text.clone()))
                .or_else(|| below.is_some().then(|| cause.label().to_owned()))
                .unwrap_or_default(),
            stall_seconds: None,
            event_key: Some(CorrelationKey {
                direction: ThroughputDirection::Down,
                cause,
            }),
            delta_percent: Some(percent),
            episode: Some(DropEpisode {
                reference: open.reference,
                low: open.low,
                seconds,
                samples: open.samples,
            }),
            ended: None,
            repeat,
            slow: low.is_some(),
            unusual: findings.iter().map(|found| found.signal.cause()).collect(),
            notes: texts.iter().map(|text| (*text).to_owned()).collect(),
            usual_speed: usual,
            baseline_progress,
            evidence_strength: findings.first().map(|found| found.strength),
            usual_for,
            earlier: below,
        };
        self.episode = Some(open);
        insight
    }

    /// The finding against earlier runs' usual, `percent` below it,
    /// with the runtime's version `then`, when they were measured, and now.
    fn below_earlier(&self, percent: f64, then: &Option<String>) -> BelowEarlier {
        BelowEarlier {
            percent,
            then: then.clone(),
            now: self
                .baselines
                .as_deref()
                .and_then(|baselines| baselines.runtime())
                .map(str::to_owned),
        }
    }

    /// The signals that are unusual in this sample, ranked by causal tier,
    /// onset alignment, and normalized excess strength.
    fn findings(&self, current: &CorrelationObservation, thresholds: Thresholds) -> Vec<Finding> {
        let mut findings: Vec<Finding> = SIGNALS
            .iter()
            .zip(&self.host)
            .zip(&self.held)
            .filter_map(|((signal, usual), (_, held))| {
                let value = signal.value(current)?;
                let limits = signal.limits(thresholds);
                let (usual, strength) = usual
                    .above_with_strength(value, limits.share, limits.least, limits.from)
                    .filter(|_| value >= limits.from)?;
                // A signal already held elevated across multiple fast samples
                // immediately before a slowdown did not start with the drop.
                let onset_aligned = held.len() < 2;
                Some(Finding {
                    signal: *signal,
                    text: signal.describe(current, usual),
                    strength,
                    onset_aligned,
                })
            })
            .collect();
        rank_findings(&mut findings);
        findings
    }

    /// The host readings that are unusual in this sample, slowdown or not.
    fn watched(&self, current: &CorrelationObservation, thresholds: Thresholds) -> Vec<Finding> {
        let mut findings = self.findings(current, thresholds);
        findings.retain(|found| found.signal.host());
        findings
    }

    /// What can explain a slowdown in this sample. Judged per verify pass,
    /// fewer draft tokens accepted cannot: they make each pass emit fewer
    /// tokens, not the machine run fewer passes. That is the text, and the
    /// usual speed already allows for it.
    fn reasons(
        &self,
        current: &CorrelationObservation,
        thresholds: Thresholds,
        gpu_idle_held: bool,
    ) -> Vec<Finding> {
        let mut findings = self.findings(current, thresholds);
        if current.tokens_per_pass.is_some() {
            findings.retain(|found| found.signal != Signal::DraftRejection);
        }
        if !gpu_idle_held {
            findings.retain(|found| found.signal != Signal::GpuIdle);
        }
        // A request in the prompt phase beside the answers shares the model
        // with them whether or not that is unusual here. With several
        // requests one is there most of the time, so its count is the usual
        // one and the anomaly check alone would miss it. Placing `Prefill` in
        // tier 2 ranks it cleanly behind hard host/KV limits and ahead of
        // secondary contention signals.
        if current.generating > 0
            && current.prefilling > 0
            && !findings.iter().any(|found| found.signal == Signal::Prefill)
        {
            findings.push(Finding {
                signal: Signal::Prefill,
                text: Signal::Prefill.describe(current, 0.0),
                strength: current.prefilling as f64,
                onset_aligned: true,
            });
        }
        rank_findings(&mut findings);
        findings
    }

    /// A sample at the usual speed teaches what is usual. A signal that is
    /// unusual in it is held back: if it passes, it was part of the usual
    /// range after all; if it holds for `SETTLE_SECONDS` with speed still
    /// usual, it is how the signal now runs.
    fn learn(&mut self, observation: &CorrelationObservation, thresholds: Thresholds) {
        if let Some(speed) = observation.generation_tps {
            let work = Work::of(observation);
            self.speed.learn(speed, work, observation.requests());
            // What is learned outside a slowdown is what later runs
            // judge against; what the settle rule adopts never is.
            if let Some(baselines) = self.baselines.as_deref_mut() {
                baselines.learned(work.kind(), work.kept(speed), observation.at);
            }
        }
        self.learn_host(observation, thresholds);
    }

    fn learn_host(&mut self, observation: &CorrelationObservation, thresholds: Thresholds) {
        for ((signal, usual), (began, held)) in
            SIGNALS.iter().zip(&mut self.host).zip(&mut self.held)
        {
            let Some(value) = signal.value(observation) else {
                continue;
            };
            let limits = signal.limits(thresholds);
            // Hard stress signals (thermal, memory pressure, paging, KV
            // preemption) must never be normalized into the healthy baseline
            // after 30s — gradual ramps would otherwise hide their slowdown.
            let never_normalize = matches!(
                signal,
                Signal::Thermal | Signal::Pressure | Signal::Paging | Signal::KvPreemption
            );
            let unusual =
                value >= limits.from && usual.above(value, limits.share, limits.least).is_some();
            if !unusual {
                if never_normalize {
                    held.clear();
                } else {
                    for value in held.drain(..) {
                        usual.learn(value);
                    }
                }
                usual.learn(value);
                continue;
            }
            if held.is_empty() {
                *began = observation.at;
            }
            if never_normalize {
                // Only two samples are needed for onset_aligned; cap `held` so
                // sustained stress never grows unboundedly or poisons `usual`.
                if held.len() < 2 {
                    held.push(value);
                }
            } else {
                held.push(value);
                if seconds_between(*began, observation.at) >= SETTLE_SECONDS {
                    usual.relearn(held.drain(..));
                }
            }
        }
    }

    /// Slow samples that did not become a slowdown were ordinary after all.
    fn keep_pending(&mut self, thresholds: Thresholds) {
        for observation in std::mem::take(&mut self.pending) {
            self.learn(&observation, thresholds);
        }
    }

    /// A request that produced no token for `idle` seconds, with what the
    /// host was doing while it waited.
    fn stall(
        &mut self,
        current: &CorrelationObservation,
        idle: f64,
        thresholds: Thresholds,
    ) -> CorrelationInsight {
        let mut evidence = match current.output_tokens {
            Some(out) => format!("no new token for {idle:.0}s at {} out", compact_tokens(out)),
            None => format!("no new token for {idle:.0}s"),
        };
        let gpu = [current.gpu_util, current.renderer_util, current.tiler_util]
            .into_iter()
            .flatten()
            .max();
        let mut with = Vec::new();
        match gpu {
            Some(gpu) if gpu < 10 => with.push("GPU idle".to_owned()),
            Some(gpu) => with.push(format!("GPU {gpu}%")),
            None => {}
        }
        // A host reading explains a stall only when the model has not been
        // running fast beside it: disk writes at the rate they ran at a
        // minute ago, at full speed, are not why it stopped now.
        let mut blamed = Vec::new();
        let mut as_usual = Vec::new();
        let mut weigh = |signal: Signal, text: String| {
            if self.seen_while_fast(signal, current) {
                as_usual.push(text);
            } else {
                with.push(text);
                blamed.push(signal.cause());
            }
        };
        if let Some(disk) = current.disk_label() {
            weigh(Signal::Disk, disk);
        }
        if current.paging_rate >= PAGING_ACTIVE_ENTER_RATE {
            weigh(
                Signal::Paging,
                format!("paging {}", rate(current.paging_rate)),
            );
        }
        if current.compression_rate >= thresholds.compression_warn_rate {
            weigh(
                Signal::Compression,
                format!("compression {}", rate(current.compression_rate)),
            );
        }
        if current.pressure >= 2 {
            weigh(Signal::Pressure, "memory pressure".into());
        }
        // A request recomputed for KV room waits for its prompt again.
        if current.preempted.is_some_and(|count| count >= 1.0) {
            weigh(
                Signal::KvPreemption,
                format!(
                    "KV cache full, {} recomputed",
                    recomputed(current.preempted)
                ),
            );
        }
        if running(current) > 1 {
            with.push(format!("{} requests running", running(current)));
        }
        if !with.is_empty() {
            evidence = format!("{evidence} · {}", with.join(" · "));
        }
        if !as_usual.is_empty() {
            evidence = format!("{evidence} · as when it ran fast: {}", as_usual.join(", "));
        }
        let seconds = self
            .episode
            .as_ref()
            .map_or(0.0, |open| seconds_between(open.began, current.at));
        let episode = self.episode.as_mut().map(|open| {
            open.samples += 1;
            DropEpisode {
                reference: open.reference,
                low: open.low,
                seconds,
                samples: open.samples,
            }
        });
        CorrelationInsight {
            phase: Phase::Generation,
            direction: ThroughputDirection::Down,
            cause: CorrelationCause::Stall,
            summary: format!("gen stalled · {evidence}"),
            details: format!("{} · {evidence}", CorrelationCause::Stall.label()),
            lead: evidence,
            stall_seconds: Some(idle),
            event_key: Some(CorrelationKey {
                direction: ThroughputDirection::Down,
                cause: CorrelationCause::Stall,
            }),
            delta_percent: None,
            episode,
            ended: None,
            repeat: false,
            slow: true,
            unusual: blamed,
            notes: Vec::new(),
            usual_speed: slow_range(&self.speed.usual(self.work)),
            baseline_progress: None,
            evidence_strength: None,
            usual_for: self.work.label(),
            earlier: None,
        }
    }

    /// Whether `signal` reached its current level at least twice in recent
    /// samples taken while the model ran at its usual speed (learned, or
    /// held while being judged). With too little history it is not known,
    /// and the reading keeps its place as a possible reason.
    fn seen_while_fast(&self, signal: Signal, current: &CorrelationObservation) -> bool {
        let Some(index) = SIGNALS.iter().position(|known| *known == signal) else {
            return false;
        };
        let Some(value) = signal.value(current).filter(|value| *value > 0.0) else {
            return false;
        };
        let fast: Vec<f64> = self.host[index]
            .values()
            .chain(self.held[index].1.iter().copied())
            .collect();
        if fast.len() < crate::anomaly::LEARN_SAMPLES {
            return false;
        }
        // Within a third of it counts as the same level: rates jitter.
        fast.iter()
            .filter(|seen| **seen >= value * 2.0 / 3.0)
            .count()
            >= 2
    }

    /// Start over: everything learned goes, saved first where usual speeds
    /// are kept across runs, which stay kept.
    pub(crate) fn reset(&mut self) {
        let mut baselines = self.baselines.take();
        if let Some(baselines) = baselines.as_deref_mut() {
            baselines.restart();
        }
        let prompts = self.prompts;
        *self = Self::default();
        self.baselines = baselines;
        self.prompts = prompts;
    }

    /// An engine that judges what this run has not yet learned against
    /// usual speeds kept across runs in `baselines`.
    pub(crate) fn with_baselines(baselines: Baselines) -> Self {
        Self {
            baselines: Some(Box::new(baselines)),
            ..Self::default()
        }
    }

    /// Follow the model being served in the kept speeds: judge against
    /// earlier runs' when it is first seen or better known, start over
    /// when the runtime or model changed under the same name, and save what
    /// was learned when it is due.
    fn follow_baselines(&mut self, sample: &Sample, at: Option<SystemTime>) {
        let Some(baselines) = self.baselines.as_deref_mut() else {
            return;
        };
        match baselines.follow(sample) {
            Follow::Same => {}
            Follow::Seed(seeds) => self.speed.earlier = seeds,
            Follow::Restart(seeds) => {
                // What was learned is of the old runtime, and was saved as
                // its own.
                let model = self.model.take();
                let baselines = self.baselines.take();
                *self = Self::default();
                self.model = model;
                self.baselines = baselines;
                self.speed.earlier = seeds;
            }
        }
        if let Some(baselines) = self.baselines.as_deref_mut() {
            baselines.save_if_due(at);
        }
    }
}

impl CorrelationObservation {
    /// This sample as prefill work: the speed prompts are read at, by the
    /// requests reading one, over the prompt tokens they hold. `None` when
    /// no prompt is being read at a measured speed.
    fn reading(&self, sample: &Sample) -> Option<Self> {
        let speed = sample
            .llm_prefill_tps
            .filter(|tps| sample.llm_prefill_tps_live && tps.is_finite() && *tps > 0.0)?;
        let readers: Vec<_> = sample
            .llm_requests
            .iter()
            .filter(|r| !r.completed && !r.queued && r.prefilled.is_some())
            .collect();
        if readers.is_empty() && !sample.llm_requests.is_empty() {
            return None;
        }
        let mut ids: Vec<String> = readers.iter().map(|r| r.id.clone()).collect();
        ids.sort();
        Some(Self {
            generation_tps: Some(speed),
            generating: readers.len() as u64,
            prefilling: 0,
            prefill_prompt: None,
            stalled_for: None,
            output_tokens: None,
            // Reading a prompt is compute work: no draft verifies it, and
            // what a decode pass reads does not time it.
            tokens_per_pass: None,
            pass_weights: None,
            kv_per_token: None,
            // How deep the prompts have been read, not how long they are:
            // each chunk attends over all before it, so a prefill slows as
            // it goes. Judged by prompt size, a long prompt's first chunks
            // became its usual speed and its later ones a slowdown.
            context: (!readers.is_empty()).then(|| {
                readers
                    .iter()
                    .map(|r| r.prefilled.unwrap_or(0).min(r.prompt))
                    .sum()
            }),
            // A prefill saves the blocks it computes to the SSD cache: that
            // writing is its work showing, not a reason it slowed. Blocks
            // loaded back are.
            disk: crate::domain::DiskActivity {
                write: None,
                saves: 0,
                ..self.disk
            },
            writers: if readers.is_empty() {
                self.writers.clone()
            } else {
                ids
            },
            ..self.clone()
        })
    }

    pub(crate) fn from_sample(sample: &Sample) -> Self {
        // Runtimes report prefill progress only while a prompt is being read.
        let roster = sample.request_roster();
        let running: Vec<_> = sample
            .llm_requests
            .iter()
            .filter(|r| !r.completed && !r.queued)
            .collect();
        let prefilling: Vec<_> = running.iter().filter(|r| r.prefilled.is_some()).collect();
        let generating: Vec<_> = running.iter().filter(|r| r.prefilled.is_none()).collect();
        // A pass emits at least the token the model adds itself.
        let tokens_per_pass = sample
            .llm_tokens_per_pass
            .filter(|tokens| tokens.is_finite() && *tokens >= 1.0);
        let facts = &sample.model;
        let drafting = facts.draft == Some(true)
            || sample.llm_draft_acceptance.is_some()
            || tokens_per_pass.is_some_and(|tokens| tokens > 1.0);
        Self {
            generation_tps: sample
                .llm_generation_tps_live
                .then_some(sample.llm_generation_tps)
                .flatten(),
            gpu_util: sample.gpu_util,
            renderer_util: sample.metal.renderer_util,
            tiler_util: sample.metal.tiler_util,
            paging_rate: sample.paging_churn(),
            // Decompression neither raises memory pressure nor holds a slowdown.
            compression_rate: sample.compress,
            pressure: pressure_rank(&sample.pressure),
            thermal: sample.thermal_state,
            // A card holding its clocks down for heat, where the cards say
            // why they are held back; unknown without such a card.
            gpu_heat: sample
                .gpus
                .iter()
                .any(|gpu| gpu.throttle_reasons.is_some())
                .then(|| crate::gpu::heat_limited(&sample.gpus)),
            clock_held: sample.soc.and_then(|soc| soc.held_clock()),
            gpu_throttled: sample.gpus.iter().any(|gpu| {
                gpu.throttle().is_some_and(crate::gpu::Throttle::is_fault)
                    || gpu.clock_held().is_some()
            }),
            model_memory: sample.llm_model_memory,
            model_memory_max: sample.llm_model_memory_max,
            metal_in_use: sample.gpu_in_use,
            metal_alloc: sample.gpu_alloc,
            active_requests: sample.llm_active_requests,
            waiting_requests: sample.llm_waiting_requests,
            prefilling: roster.prefilling as u64,
            generating: roster.generating as u64,
            prefill_prompt: prefilling.iter().map(|r| r.prompt).max(),
            at: sample.observed_at().or_else(|| Some(SystemTime::now())),
            stalled_for: generating
                .iter()
                .map(|r| r.idle_for)
                .reduce(|left, right| left.zip(right).map(|(a, b)| a.min(b)))
                .flatten()
                .map(|idle| idle.as_secs_f64()),
            output_tokens: match generating.as_slice() {
                [only] => only.output,
                _ => None,
            },
            disk: sample.disk,
            disk_counters_available: sample.ssd_cache.is_some(),
            ssd_full: sample.ssd_cache.is_some_and(|cache| cache.full()),
            cpu: (sample.llm_count > 0).then_some(sample.llm_cpu),
            draft_acceptance: sample.llm_draft_acceptance,
            tokens_per_pass,
            pass_weights: facts
                .bytes_per_pass
                .filter(|bytes| *bytes > 0 && !(drafting && facts.experts.is_some())),
            kv_per_token: facts.kv_bytes_per_token().filter(|bytes| *bytes > 0),
            context: (!generating.is_empty()).then(|| {
                generating
                    .iter()
                    .map(|r| r.prompt.saturating_add(r.output.unwrap_or(0)))
                    .sum()
            }),
            // A rise needs the reading before: the engine fills it in.
            preempted: None,
            writers: if sample.llm_requests.is_empty() {
                sample
                    .llm_active_requests
                    .filter(|active| *active > 0)
                    .map(|active| vec![format!("{active} active")])
                    .or_else(|| {
                        // Aggregate-only runtimes (Ollama, LM Studio, some
                        // OpenAI-compatible servers) may emit a live tok/s
                        // rate without an explicit active-request counter.
                        (sample.llm_generation_tps_live
                            && sample
                                .llm_generation_tps
                                .is_some_and(|tps| tps.is_finite() && tps > 0.0)
                            && sample.llm_active_requests != Some(0))
                        .then(|| vec!["1 active".to_owned()])
                    })
                    .unwrap_or_default()
            } else {
                let mut ids: Vec<String> = generating.iter().map(|r| r.id.clone()).collect();
                ids.sort();
                ids
            },
        }
    }
}

pub(crate) fn pressure_rank(pressure: &str) -> u8 {
    match pressure {
        "GREEN" => 1,
        "YELLOW" => 2,
        "RED" => 4,
        _ => 0,
    }
}

pub(crate) fn fraction(numerator: Option<u64>, denominator: Option<u64>) -> Option<f64> {
    let denominator = denominator.filter(|value| *value > 0)?;
    let numerator = numerator?;
    Some(numerator as f64 / denominator as f64)
}

pub(crate) fn llm_context_tokens(sample: &Sample) -> Option<u64> {
    match (sample.llm_prompt_tokens, sample.llm_output_tokens) {
        (Some(prompt), Some(output)) => Some(prompt.saturating_add(output)),
        (Some(prompt), None) => Some(prompt),
        // Output alone (including summed llama-server slots) is not context.
        (None, _) => None,
    }
}
