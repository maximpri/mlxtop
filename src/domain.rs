// SPDX-License-Identifier: MIT
//! Shared observation and event types. Values remain independent of terminal widgets.
use crate::config::{load_tone, Thresholds};
use crate::{gpu, process_memory};
use std::time::{Duration, SystemTime};
pub(crate) const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Tone {
    Green,
    Yellow,
    Red,
    Cyan,
    Blue,
    Muted,
    /// Unusual for the signal it is drawn on: the one colour that means so.
    Unusual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum TelemetrySource {
    #[default]
    None,
    Live,
    Log,
    Report,
}

impl TelemetrySource {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::None => "unavailable",
            Self::Live => "live API",
            Self::Log => "completion log",
            Self::Report => "reported usage",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventKind {
    System,
    Llm,
    Queue,
    Pressure,
    Paging,
    Gpu,
    Thermal,
}

impl EventKind {
    pub(crate) fn from_state(state: &str) -> Self {
        match state {
            "LLM" | "PROMPT" | "DONE" | "SLOWDOWN" | "STALL" | "RESUMED" | "RECOVERED"
            | "ENDED" | "SETTLED" | "CACHE MISS" | "MODEL LOAD" | "OVERLAP" | "KV CACHE FULL" => {
                Self::Llm
            }
            "QUEUE" | "FIRST TOKEN" => Self::Queue,
            "PRESSURE" | "MEMORY" | "MEMORY BOTTLENECK" | "MEMORY STRESS" => Self::Pressure,
            "PAGING" | "SWAP THRASHING" | "HEAVY PAGING" | "PAGE-IN RECOVERY" | "PAGING ACTIVE"
            | "WATCH PAGING" | "COMPRESSION" => Self::Paging,
            "GPU" | "GPU BUSY" | "CPU OFFLOAD" | "VRAM FULL" | "GPU THROTTLED" => Self::Gpu,
            "THERMAL" => Self::Thermal,
            _ => Self::System,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChartMetric {
    Generation,
    Prefill,
    Cache,
    Memory,
    /// Swap traffic: pages read back from swap and written out to it.
    Swap,
    /// File paging: file pages read in and written out by the OS.
    FileIo,
    Compression,
    Gpu,
    /// The runtime's own storage reads and writes: its prompt cache on disk.
    Disk,
    /// What the GPU draws, in mW: the Apple GPU's own power, or the cards'
    /// summed board power.
    GpuPower,
}

impl ChartMetric {
    /// Byte-rate series share automatic zero-based ceilings and rate labels.
    pub(crate) fn is_byte_rate(self) -> bool {
        matches!(
            self,
            Self::Swap | Self::FileIo | Self::Compression | Self::Disk
        )
    }

    pub(crate) fn tone(self, value: u64, thresholds: Thresholds) -> Tone {
        match self {
            // Match the Journal's answer and prompt phases. Slowdowns
            // override the phase colour once the collector confirms them.
            Self::Generation => Tone::Cyan,
            Self::Prefill => Tone::Blue,
            Self::Cache if value >= thresholds.cache_good_percent => Tone::Green,
            Self::Cache if value >= thresholds.cache_low_percent => Tone::Yellow,
            Self::Cache => Tone::Red,
            // Linux derives pressure from unavailable memory (MemAvailable),
            // using these bands. Resident RAM history records pressure from
            // the sample instead; occupied file cache is not a pressure signal.
            Self::Memory => load_tone(
                value,
                thresholds.memory_warn_load,
                thresholds.memory_critical_load,
            ),
            // Saturation is graded on the GPU trace using configured thresholds;
            // it never rings the alarm or becomes a finding without a slowdown.
            Self::Gpu => load_tone(
                value,
                thresholds.gpu_warn_load,
                thresholds.gpu_critical_load,
            ),
            // File paging counts against the system only while memory is
            // tight; then it is graded as swap is, in the collector.
            Self::Swap | Self::FileIo => load_tone(
                value,
                thresholds.swap_warn_rate,
                thresholds.swap_critical_rate,
            ),
            // Compression trades CPU for RAM; alone it is a warning, never critical.
            Self::Compression if value >= thresholds.compression_warn_rate => Tone::Yellow,
            Self::Compression => Tone::Green,
            // Disk work is graded by what it coincides with, in the collector.
            Self::Disk => Tone::Cyan,
            // Power has no grade: one colour, red only where the clock was
            // held back (set in the collector).
            Self::GpuPower => Tone::Blue,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ChartPoint {
    /// The finding when a speed sample turned yellow. The live verdict can
    /// change while this sample is still visible.
    pub(crate) slowdown: Option<CorrelationCause>,
    pub(crate) value: Option<u64>,
    pub(crate) tone: Tone,
    pub(crate) observed_at: SystemTime,
    /// A bar of two sources: the lower one's part of `value` and its colour,
    /// and the colour of the rest above it.
    pub(crate) split: Option<Split>,
}

/// How a bar divides between the two sources a chart plots together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Split {
    pub(crate) lower: u64,
    pub(crate) lower_tone: Tone,
    pub(crate) upper_tone: Tone,
    /// The part of `lower` that was a lookup table the runtime streams
    /// (an Engram n-gram table): drawn in a lane of its own.
    pub(crate) table: u64,
}

#[derive(Default)]
pub(crate) struct Consumer {
    pub(crate) name: String,
    pub(crate) rss: u64,
    pub(crate) processes: u32,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct LlmProcess {
    pub(crate) pid: u32,
    pub(crate) name: String,
    pub(crate) command: String,
    pub(crate) rss: u64,
    pub(crate) cpu: f64,
    pub(crate) memory_percent: Option<f64>,
    pub(crate) state: String,
    pub(crate) pageins: Option<u64>,
    pub(crate) pagein_rate: Option<f64>,
    /// What the OS charges the process for, GPU memory included; resident
    /// size leaves that out. `None` where the OS gives no such figure.
    #[serde(default)]
    pub(crate) footprint: Option<u64>,
    /// Cumulative Metal GPU time reported by macOS `AGXDeviceUserClient` in ns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_time_ns: Option<u64>,
    /// Share of wall time this process spent on the Metal GPU since the last poll (0–100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_percent: Option<f64>,
}

#[derive(Clone)]
pub(crate) struct ProcessSnapshot {
    pub(crate) llm_count: u32,
    pub(crate) llm_rss: u64,
    pub(crate) llm_cpu: f64,
    pub(crate) top_llm: Option<LlmProcess>,
    pub(crate) provider: Option<String>,
    pub(crate) largest_consumer: Option<String>,
    /// The app holding the most memory that is not the runtime, and how much.
    pub(crate) largest_other: Option<(String, u64)>,
    pub(crate) llm_processes: Vec<LlmProcess>,
    /// CPU % of a Splash engine running beside another runtime: oMLX serves
    /// models through Splash as an external engine.
    pub(crate) hosted_splash_cpu: Option<f64>,
}

#[derive(Clone)]
pub(crate) struct SignalEvent {
    pub(crate) time: String,
    pub(crate) recorded_at: SystemTime,
    pub(crate) kind: EventKind,
    pub(crate) state: String,
    pub(crate) summary: String,
    pub(crate) tone: Tone,
    /// Whether the Overview's recent Journal shows it: every change does;
    /// a finished request only when it stands out
    /// ([`crate::collector::stands_out`]). The full Journal shows all.
    pub(crate) preview: bool,
    /// The conversation a request's row is about (`A`), for the full
    /// Journal's per-conversation filters; `None` for every other row.
    pub(crate) conversation: Option<String>,
    /// A request row's numbers, for the bars a wide Journal draws in place
    /// of some of `summary`'s words; `None` for every other row.
    pub(crate) request: Option<RequestMarks>,
}

/// What a request's Journal row says, as numbers: `summary` says the same
/// in words, and is what a narrow Journal, a recording and the digest read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RequestMarks {
    /// The request as every panel names it (`#3`, `A·3`).
    pub(crate) name: String,
    pub(crate) prompt: u64,
    /// Prompt tokens the cache held, where the runtime says.
    pub(crate) cached: Option<u64>,
    /// What follows the prompt in words: `418 out`, `no answer seen`.
    pub(crate) tail: String,
    /// Where its time went, for a finished request that was timed.
    pub(crate) timing: Option<crate::request_history::Timing>,
}

#[derive(Default)]
pub(crate) struct LlmLogStats {
    pub(crate) model: Option<String>,
    pub(crate) tokens_per_second: Option<f64>,
    pub(crate) output_tokens: Option<u64>,
    pub(crate) prompt_tokens: Option<u64>,
    pub(crate) observed_at: Option<SystemTime>,
}

/// MLX allocator and device counters reported by the serving runtime.
///
/// MLX keeps allocator state inside the process that owns the arrays.  The
/// monitor therefore never invents these values from RSS or GPU utilization;
/// they are populated only from a provider endpoint that can observe the
/// serving process directly.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct MlxTelemetry {
    pub(crate) version: Option<String>,
    pub(crate) active_memory: Option<u64>,
    pub(crate) cache_memory: Option<u64>,
    pub(crate) peak_memory: Option<u64>,
    pub(crate) device_name: Option<String>,
    pub(crate) architecture: Option<String>,
    pub(crate) memory_size: Option<u64>,
    pub(crate) recommended_working_set: Option<u64>,
    pub(crate) max_buffer_size: Option<u64>,
    pub(crate) resource_limit: Option<u64>,
    pub(crate) process_footprint: Option<u64>,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct MetalTelemetry {
    pub(crate) device_name: Option<String>,
    pub(crate) architecture: Option<String>,
    pub(crate) gpu_cores: Option<u16>,
    pub(crate) renderer_util: Option<u8>,
    pub(crate) tiler_util: Option<u8>,
    pub(crate) resource_limit: Option<u64>,
    /// The machine's model identifier (`Mac16,9`, a PC's DMI product
    /// name): with the chip and RAM, what usual speeds are kept for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) machine_model: Option<String>,
}

/// macOS's thermal pressure level, as `OSThermalNotification.h` names it.
/// Nominal is the only level at which macOS holds nothing back for heat;
/// each one above it is a threshold macOS announces so that work backs off.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) enum ThermalLevel {
    Nominal = 0,
    Moderate = 1,
    Heavy = 2,
    Trapping = 3,
    Sleeping = 4,
}

impl ThermalLevel {
    /// The level a notify state stands for. macOS numbers the levels 0–4;
    /// the header numbers them 0, 10 … 50 on Apple's other systems, where
    /// Light (10) comes below Moderate: like Nominal, it names nothing.
    /// Any other number is not a level.
    pub(crate) fn from_state(state: u64) -> Option<Self> {
        Some(match state {
            0 | 10 => Self::Nominal,
            1 | 20 => Self::Moderate,
            2 | 30 => Self::Heavy,
            3 | 40 => Self::Trapping,
            4 | 50 => Self::Sleeping,
            _ => return None,
        })
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Nominal => "nominal",
            Self::Moderate => "moderate",
            Self::Heavy => "heavy",
            Self::Trapping => "trapping",
            Self::Sleeping => "sleeping",
        }
    }
}

/// What macOS says about heat, read every few seconds: its thermal pressure
/// level and, on Intel Macs, the CPU speed limit `pmset` reports. Each is
/// `None` when it could not be read: unknown is not nominal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct ThermalState {
    pub(crate) level: Option<ThermalLevel>,
    /// The share of full CPU speed macOS allows, in percent.
    pub(crate) cpu_speed_limit: Option<u8>,
}

impl ThermalState {
    /// How far macOS holds the machine back for heat, in the pressure
    /// level's steps (0 nominal … 4 sleeping); a CPU speed limit below full
    /// speed counts as one step. `None` when nothing was read.
    pub(crate) fn rank(&self) -> Option<u8> {
        let level = self.level.map(|level| level as u8);
        let limited = self.cpu_speed_limit.map(|limit| u8::from(limit < 100));
        // `None` ranks below any reading.
        level.max(limited)
    }

    /// macOS is holding the machine back for heat: a pressure level from
    /// Heavy up, where Apple says performance is reduced, or a CPU speed
    /// limit below full speed. Moderate is only "slightly elevated": it is
    /// named when generation slows while it rises, never on its own.
    pub(crate) fn limited(&self) -> bool {
        self.level.is_some_and(|level| level >= ThermalLevel::Heavy)
            || self.cpu_speed_limit.is_some_and(|limit| limit < 100)
    }

    /// In words, as recorded and shown: `nominal`, `heavy`, `limited 70%`,
    /// or `unavailable` when nothing was read.
    pub(crate) fn label(&self) -> String {
        let limit = self
            .cpu_speed_limit
            .filter(|limit| *limit < 100)
            .map(|limit| format!("limited {limit}%"));
        match (self.level, limit) {
            (Some(level), Some(limit)) if level > ThermalLevel::Nominal => {
                format!("{}, {limit}", level.label())
            }
            (_, Some(limit)) => limit,
            (Some(level), None) => level.label().into(),
            (None, None) if self.cpu_speed_limit.is_some() => "no limit".into(),
            (None, None) => "unavailable".into(),
        }
    }

    /// What macOS reported, as a slowdown's reason: `thermal pressure heavy`.
    pub(crate) fn reason(&self) -> String {
        let mut parts = Vec::new();
        if let Some(level) = self.level.filter(|level| *level > ThermalLevel::Nominal) {
            parts.push(format!("thermal pressure {}", level.label()));
        }
        if let Some(limit) = self.cpu_speed_limit.filter(|limit| *limit < 100) {
            parts.push(format!("CPU speed limit {limit}%"));
        }
        if parts.is_empty() {
            "thermal limit".into()
        } else {
            parts.join(", ")
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThroughputDirection {
    #[default]
    Unknown,
    Down,
    Flat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CorrelationCause {
    #[default]
    None,
    /// A generating request stopped producing tokens.
    Stall,
    Paging,
    Compression,
    MemoryPressure,
    Thermal,
    MetalMemory,
    Queueing,
    /// A prompt prefilling beside a request that is generating.
    ConcurrentPrefill,
    ModelMemory,
    /// The runtime reading or writing its disk (prompt cache) mid-answer.
    DiskIo,
    /// The runtime's processes unusually busy on the CPU.
    Cpu,
    /// The GPU unusually idle while an answer is written: it is waiting.
    GpuIdle,
    /// Speculative decoding accepting unusually few draft tokens.
    DraftAcceptance,
    /// The runtime recomputed requests because its KV cache was full.
    KvPreemption,
    /// High occupancy or slow compaction. Neither implies a recomputation.
    KvPressure,
    /// Power fell at high load. The temperature may be normal.
    GpuPowerDrop,
    /// Below the usual speed earlier runs kept for this work, with
    /// nothing else unusual: judged against them alone.
    EarlierRuns,
}

impl CorrelationCause {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::None => "nothing else unusual",
            Self::Stall => "generation stalled",
            Self::Paging => "paging",
            Self::Compression => "compression churn",
            Self::MemoryPressure => "memory pressure",
            Self::Thermal => "thermal limiting",
            Self::MetalMemory => "Metal memory pressure",
            Self::Queueing => "queueing",
            Self::ConcurrentPrefill => "prefill beside generation",
            Self::ModelMemory => "model memory growth",
            Self::DiskIo => "runtime disk I/O",
            Self::Cpu => "runtime CPU",
            Self::GpuIdle => "GPU underused",
            Self::DraftAcceptance => "draft acceptance",
            Self::KvPreemption => "KV cache full",
            Self::KvPressure => "KV cache pressure",
            Self::GpuPowerDrop => "GPU power drop",
            Self::EarlierRuns => "below earlier sessions",
        }
    }

    pub(crate) fn tone(self) -> Tone {
        match self {
            Self::Stall | Self::Paging | Self::MemoryPressure | Self::Thermal => Tone::Red,
            Self::Compression
            | Self::MetalMemory
            | Self::Queueing
            | Self::ConcurrentPrefill
            | Self::ModelMemory
            | Self::DiskIo
            | Self::Cpu
            | Self::GpuIdle
            | Self::DraftAcceptance
            | Self::KvPreemption
            | Self::KvPressure
            | Self::GpuPowerDrop
            | Self::EarlierRuns => Tone::Yellow,
            Self::None => Tone::Muted,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CorrelationKey {
    pub(crate) direction: ThroughputDirection,
    pub(crate) cause: CorrelationCause,
}

/// Which part of a request's work a finding is about: reading its prompt, or
/// writing its answer. Both are the model's performance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Generation,
    Prefill,
}

impl Phase {
    /// `generation` or `prefill`, as a sentence says it.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Generation => "generation",
            Self::Prefill => "prefill",
        }
    }

    /// `gen` or `prefill`, as a label says it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Generation => "gen",
            Self::Prefill => "prefill",
        }
    }
}

/// Estimated verify time at the workload of the last slow reading.
#[derive(Clone, Copy)]
pub(crate) struct PassTiming {
    pub(crate) usual_ms: f64,
    pub(crate) slow_ms: f64,
    pub(crate) tokens: f64,
}

#[derive(Clone, Default)]
pub(crate) struct CorrelationInsight {
    pub(crate) pass_timing: Option<PassTiming>,
    /// The work this finding is about.
    pub(crate) phase: Phase,
    pub(crate) direction: ThroughputDirection,
    pub(crate) cause: CorrelationCause,
    pub(crate) summary: String,
    pub(crate) details: String,
    /// The first unusual signal, in words: the reason a slowdown is given.
    pub(crate) lead: String,
    /// True when the leading cause already passed while speed stayed down
    /// (replaces string-matching `lead.ends_with(" earlier")`).
    pub(crate) stale_reason: bool,
    /// True when a stall occurred while GPU utilization was below 10%
    /// (replaces string-matching `lead.contains("GPU idle")`).
    pub(crate) gpu_idle_at_stall: bool,
    /// How long a generating request has gone without a token, once stalled.
    pub(crate) stall_seconds: Option<f64>,
    pub(crate) event_key: Option<CorrelationKey>,
    /// Change from the usual generation speed, in percent.
    pub(crate) delta_percent: Option<f64>,
    /// The slowdown this sample belongs to, from its first slow sample.
    pub(crate) episode: Option<DropEpisode>,
    /// Set on the sample where a slowdown ended.
    pub(crate) ended: Option<DropEnd>,
    /// This cause was already journaled for this slowdown.
    pub(crate) repeat: bool,
    /// This sample's own speed is unusually low (or it is a stall), whether
    /// or not it is part of a slowdown.
    pub(crate) slow: bool,
    /// Every signal that is unusual in this sample, and each in words beside
    /// its usual value. In a slowdown the reason comes first and the
    /// workload counts; outside one only the host's readings are watched.
    pub(crate) unusual: Vec<CorrelationCause>,
    pub(crate) notes: Vec<String>,
    /// The usual generation speed for the work being done, and the speed
    /// below which it is slow.
    pub(crate) usual_speed: Option<(f64, f64)>,
    /// Samples collected toward the baseline (`(have, needed)`) while the
    /// usual speed for this work is still being learned.
    pub(crate) baseline_progress: Option<(usize, usize)>,
    /// Normalized excess (`>= 1.0`) of the leading correlated cause, when one
    /// was scored against its baseline.
    pub(crate) evidence_strength: Option<f64>,
    /// The work that usual speed is for (`1 request · 40k context`), or
    /// empty when it is taken over every kind of work.
    pub(crate) usual_for: String,
    /// When speed is judged against earlier runs' usual alone and is
    /// below it: how far, and the runtime's version then and now. Its
    /// sentence reads `This model now generates 31% below its usual from
    /// earlier sessions at this depth`.
    pub(crate) earlier: Option<crate::baseline_store::BelowEarlier>,
}

/// One slowdown, from the sample where speed first fell to now. The speed
/// it fell from stays fixed, so a long slowdown is not mistaken for normal.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DropEpisode {
    /// Normal speed before the drop, in tok/s.
    pub(crate) reference: f64,
    /// The slowest speed seen so far.
    pub(crate) low: f64,
    pub(crate) seconds: f64,
    /// Samples in the slowdown, this one included.
    pub(crate) samples: u32,
}

/// How a slowdown ended: speed came back, or it held with nothing on the
/// host to explain it and became the request's normal speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DropEnd {
    pub(crate) settled: bool,
    /// The request ended while still slow: nothing came back or settled.
    pub(crate) finished: bool,
    pub(crate) seconds: f64,
    pub(crate) low: f64,
    pub(crate) rate: f64,
    pub(crate) reference: f64,
}

/// Slow samples in a row that begin a slowdown, and samples back at the
/// usual speed that end one: a single jumpy poll does neither.
pub(crate) const SLOW_SAMPLES: usize = 3;

/// A drop this far below the usual speed is critical on its own.
pub(crate) const THROUGHPUT_CRITICAL_DROP_PERCENT: f64 = 30.0;

impl CorrelationInsight {
    /// The rate change alone, such as `GEN ↓43.9% (32.0→18.0 tok/s)`.
    pub(crate) fn rate_label(&self) -> &str {
        self.summary.split(" · ").next().unwrap_or("")
    }

    pub(crate) fn is_material_drop(&self) -> bool {
        self.direction == ThroughputDirection::Down
    }

    /// A slower answer because the model is shared, which is expected: a
    /// new prompt read beside it. Said calmly, never painted as a fault;
    /// the speed returns when the prompt is read.
    pub(crate) fn is_sharing(&self) -> bool {
        self.is_material_drop()
            && self.cause == CorrelationCause::ConcurrentPrefill
            && self.stall_seconds.is_none()
    }

    /// What `cause`'s signal is doing, when it is unusual in this sample.
    pub(crate) fn note(&self, cause: CorrelationCause) -> Option<&str> {
        let index = self.unusual.iter().position(|found| *found == cause)?;
        self.notes.get(index).map(String::as_str)
    }

    /// Whether this finding is about the speed `metric` charts.
    pub(crate) fn concerns(&self, metric: ChartMetric) -> bool {
        matches!(
            (self.phase, metric),
            (Phase::Generation, ChartMetric::Generation) | (Phase::Prefill, ChartMetric::Prefill)
        )
    }

    /// What `cause`'s signal is doing while the model is slowed or stalled.
    /// Colour means impact: a reading that is unusual while the model keeps
    /// its speed is said in Diagnostics, not painted.
    pub(crate) fn impact(&self, cause: CorrelationCause) -> Option<&str> {
        self.note(cause).filter(|_| self.is_material_drop())
    }

    /// Samples this finding colours, newest last. A slowdown is known at
    /// its third slow sample, so the two before it are coloured then.
    pub(crate) fn marked_samples(&self) -> usize {
        let began = self.stall_seconds.is_none()
            && self
                .episode
                .is_some_and(|episode| episode.samples as usize == SLOW_SAMPLES);
        if began {
            SLOW_SAMPLES
        } else {
            1
        }
    }

    pub(crate) fn tone(&self) -> Tone {
        match self.direction {
            // Sharing the model is no fault: neutral, however deep the dip.
            ThroughputDirection::Down if self.is_sharing() => Tone::Cyan,
            ThroughputDirection::Down => {
                let severe = self
                    .delta_percent
                    .is_some_and(|percent| percent <= -THROUGHPUT_CRITICAL_DROP_PERCENT);
                if severe
                    || matches!(
                        self.cause,
                        CorrelationCause::Stall
                            | CorrelationCause::Paging
                            | CorrelationCause::MemoryPressure
                            | CorrelationCause::Thermal
                    )
                {
                    Tone::Red
                } else {
                    Tone::Yellow
                }
            }
            ThroughputDirection::Unknown | ThroughputDirection::Flat => self.cause.tone(),
        }
    }
}

/// A runtime's on-disk prompt cache (oMLX keeps KV blocks on an SSD): its
/// fill and its lifetime counters, which the collector turns into activity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SsdCache {
    pub(crate) used: u64,
    pub(crate) capacity: u64,
    /// KV blocks read back from disk, written to it, and evicted from it.
    pub(crate) loads: u64,
    pub(crate) saves: u64,
    pub(crate) evictions: u64,
    /// Prompt tokens served from cached KV in the runtime's own totals
    /// (oMLX's `scope=session`), and the part of
    /// them loaded back from the SSD rather than held in memory.
    pub(crate) hit_tokens: Option<u64>,
    pub(crate) disk_hit_tokens: Option<u64>,
}

impl SsdCache {
    /// Within one block-file of capacity: new saves now evict old prefixes.
    pub(crate) fn full(&self) -> bool {
        self.capacity > 0 && self.used.saturating_mul(100) >= self.capacity.saturating_mul(99)
    }
}

/// What the runtime did with its disk between two samples: storage bytes per
/// second from the OS, and SSD-cache block counts from the runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct DiskActivity {
    pub(crate) read: Option<u64>,
    pub(crate) write: Option<u64>,
    pub(crate) loads: u64,
    pub(crate) saves: u64,
    pub(crate) evictions: u64,
    /// The part of `read` that was weights: what the runtime read while it
    /// decoded, with no prompt prefilling and no prompt-cache block loaded,
    /// less the lookup table it streams. An engine that streams MoE experts
    /// from disk reads here every token.
    pub(crate) weights: u64,
    /// The part of `read` that was a lookup table the runtime streams from
    /// disk by design (an Engram n-gram table): rows looked up every token,
    /// never weights read for want of memory.
    #[serde(default)]
    pub(crate) table: u64,
    /// How long the runtime's own count of the table's reads has not moved
    /// (milliseconds, 0 when it moved): a count not polled again yet.
    #[serde(skip)]
    pub(crate) table_unmoved_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestRoster {
    pub(crate) running: usize,
    pub(crate) generating: usize,
    pub(crate) prefilling: usize,
    pub(crate) queued: usize,
    pub(crate) in_flight_context: u64,
}

impl RequestRoster {
    pub(crate) fn sole_reader(self, active: Option<u64>) -> bool {
        self.prefilling == 1 && active.is_none_or(|n| n == self.running as u64)
    }
}

/// One decoding sample: its speed, and whether weights came from disk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DecodeRead {
    pub(crate) speed: f64,
    pub(crate) from_disk: bool,
    /// The sample read the streamed lookup table (not weights).
    pub(crate) from_table: bool,
}

impl DiskActivity {
    pub(crate) fn rate(&self) -> Option<u64> {
        match (self.read, self.write) {
            (None, None) => None,
            (read, write) => Some(read.unwrap_or(0).saturating_add(write.unwrap_or(0))),
        }
    }
}

/// A latency's median and, where the runtime gives one, its 95th
/// percentile, in milliseconds.
pub(crate) type Percentiles = (f64, Option<f64>);

/// A latency as the Processes view names it, its percentiles, and its
/// reading in the details line's words.
pub(crate) type LatencyReading = (&'static str, Percentiles, String);

/// A runtime's own latency percentiles, in milliseconds: the median and,
/// where it gives one, the 95th percentile.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Latency {
    /// Time to a request's first token.
    pub(crate) first_token: Option<Percentiles>,
    /// Time between two tokens of an answer.
    pub(crate) inter_token: Option<Percentiles>,
}

impl Latency {
    /// Each percentile pair with its name on screen and its reading as the
    /// details line says it, in that line's order. The Processes view
    /// draws the pair as a range and takes exactly these words out of the
    /// line beside it, so the two cannot drift apart.
    pub(crate) fn readings(&self) -> Vec<LatencyReading> {
        [
            ("first token", "server TTFT", self.first_token),
            ("inter-token", "inter-token", self.inter_token),
        ]
        .into_iter()
        .filter_map(|(name, said, pair)| {
            let (p50, p95) = pair?;
            let words = match p95 {
                Some(p95) => format!("{said} p50 {p50:.0} ms · p95 {p95:.0} ms"),
                None => format!("{said} p50 {p50:.0} ms"),
            };
            Some((name, (p50, p95), words))
        })
        .collect()
    }
}

/// Server-wide cumulative histogram, in seconds or tokens as exposed.
/// A missing percentile lies above the largest finite bucket.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ServingHistogram {
    pub(crate) metric: String,
    pub(crate) observations: u64,
    pub(crate) percentiles: [Option<f64>; 3],
    pub(crate) upper_bound: Option<f64>,
    pub(crate) interval_mean: Option<f64>,
}

/// Structured engine telemetry carried alongside `Sample` and `LlmTelemetry`
/// so analytics, diagnostics, UI views, JSON, and Prometheus never have to
/// reverse-parse `llm_details`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct EngineExtras {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) agent_turn: Option<crate::agent_turn::Turn>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) serving_histograms: Vec<ServingHistogram>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) preemptions_delta: Option<u64>,
    /// KV-cache occupancy share, 0.0..=1.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kv_occupancy_ratio: Option<f64>,
    /// KV tokens evicted since the previous poll (or cumulative delta).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kv_evicted_tokens_delta: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kv_compactions: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kv_compact_max_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kv_reclaimable_bytes: Option<u64>,
    /// Current or running average decode/prefill batch width.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) decode_batch_width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) prefill_batch_width: Option<f64>,
    /// GPU execution time as a share of wall time (0.0..=1.0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_time_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) scheduler_idle_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) scheduler_cpu_ratio: Option<f64>,
    /// Structured outcome counters (cumulative where reported by engine/proxy).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) errors_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) http_4xx_total: Option<u64>,
    /// Includes connection failures and dropped upstream responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) http_5xx_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rejections_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) aborts_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) truncated_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) restarts_total: Option<u64>,
    /// Mean queue wait / TTFT / ITL in milliseconds where histograms or sums exist.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) queue_wait_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mean_ttft_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mean_itl_ms: Option<f64>,
    /// Countdown until idle model unload (seconds).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) engine_ttl_remaining_s: Option<u64>,
    /// Estimated remaining model-load time (seconds).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) loading_remaining_s: Option<f64>,
    /// Share of FFN work executed on the Apple Neural Engine (0.0..=1.0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ane_ffn_share: Option<f64>,
    /// Experts spilled outside GPU memory (Basalt).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) experts_spilled: Option<u64>,
    /// Human-readable engine notes that are not structured numeric metrics.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) notes: Vec<String>,
}

impl EngineExtras {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Occupancy and work now, followed by the runtime's outcome counters.
    pub(crate) fn activity_parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if let Some(occ) = self.kv_occupancy_ratio {
            parts.push(format!("KV occupancy {:.1}%", occ * 100.0));
        }
        if let Some(width) = self.decode_batch_width.filter(|n| *n > 0.0) {
            parts.push(format!("batch {width:.1}").trim_end_matches(".0").into());
        }
        if let Some(err) = self.errors_total.filter(|n| *n > 0) {
            let noun = if err == 1 { "error" } else { "errors" };
            parts.push(format!("{err} {noun}"));
        }
        if let Some(rej) = self.rejections_total.filter(|n| *n > 0) {
            parts.push(format!("{rej} refused"));
        }
        if let Some(abt) = self.aborts_total.filter(|n| *n > 0) {
            parts.push(format!("{abt} aborted"));
        }
        if let Some(trunc) = self.truncated_total.filter(|n| *n > 0) {
            parts.push(format!("{trunc} truncated"));
        }
        parts
    }

    pub(crate) fn summary_parts(&self) -> Vec<String> {
        let mut parts = self.activity_parts();
        if let Some(ratio) = self.gpu_time_ratio {
            parts.push(format!("GPU time {:.0}%", ratio * 100.0));
        }
        if let Some(ttl) = self.engine_ttl_remaining_s {
            parts.push(format!(
                "unload in {}",
                crate::formatting::duration_label(ttl as f64)
            ));
        }
        if let Some(load) = self.loading_remaining_s.filter(|s| *s > 0.0) {
            parts.push(format!(
                "loading ~{}",
                crate::formatting::duration_label(load)
            ));
        }
        if let Some(ane) = self.ane_ffn_share.filter(|s| *s > 0.0) {
            parts.push(format!("ANE {:.0}%", ane * 100.0));
        }
        if let Some(spilled) = self.experts_spilled.filter(|n| *n > 0) {
            parts.push(format!("{spilled} experts spilled"));
        }
        parts.extend(self.notes.iter().cloned());
        parts
    }
}

#[derive(Clone, Default)]
pub(crate) struct LlmTelemetry {
    /// The runtime's own latency percentiles, where it reports them.
    pub(crate) latency: Option<Latency>,
    pub(crate) ssd_cache: Option<SsdCache>,
    /// The share of draft tokens accepted since the last poll (speculative
    /// decoding), 0–1.
    pub(crate) draft_acceptance: Option<f64>,
    /// Tokens one verify pass emits with speculative decoding (the draft
    /// tokens accepted plus the one the model adds), averaged since the last
    /// poll; `None` without a draft or when the runtime does not say.
    pub(crate) tokens_per_pass: Option<f64>,
    /// KV-cache room the runtime reports left, in tokens.
    pub(crate) kv_free_tokens: Option<u64>,
    /// Memory the runtime's own plan has left for KV cache, in bytes.
    pub(crate) kv_free_bytes: Option<u64>,
    /// Requests the runtime preempted or recomputed for want of KV cache,
    /// counted since it started.
    pub(crate) preemptions_total: Option<u64>,
    /// Requests the runtime is set to run at once, where its settings say:
    /// oMLX's `max_concurrent_requests`.
    pub(crate) max_concurrent: Option<u64>,
    pub(crate) source: TelemetrySource,
    pub(crate) observed_at: Option<SystemTime>,
    pub(crate) provider: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) generation_tps: Option<f64>,
    pub(crate) generation_tps_live: bool,
    pub(crate) prefill_tps: Option<f64>,
    pub(crate) prefill_tps_live: bool,
    /// Prompt tokens the prefill in flight has forwarded, and the total it will forward.
    pub(crate) prefill_tokens_done: Option<u64>,
    pub(crate) prefill_tokens_expected: Option<u64>,
    pub(crate) output_tokens: Option<u64>,
    pub(crate) prompt_tokens: Option<u64>,
    pub(crate) requests: Vec<RequestUsage>,
    pub(crate) cache_efficiency: Option<f64>,
    pub(crate) prefix_hit_rate: Option<f64>,
    pub(crate) total_prompt_tokens: Option<u64>,
    pub(crate) total_cached_tokens: Option<u64>,
    pub(crate) active_requests: Option<u64>,
    pub(crate) waiting_requests: Option<u64>,
    pub(crate) model_memory: Option<u64>,
    pub(crate) model_memory_max: Option<u64>,
    /// Model weights and buffers the runtime placed outside GPU memory.
    /// Only runtimes that report placement (Ollama) set it.
    pub(crate) model_offloaded: Option<u64>,
    pub(crate) model_size: Option<u64>,
    pub(crate) details: Option<String>,
    pub(crate) remote: bool,
    pub(crate) cache_interval_efficiency: Option<f64>,
    pub(crate) mlx: MlxTelemetry,
    /// What the model reads per pass and holds per token and sequence.
    pub(crate) model_facts: crate::model_facts::ModelFacts,
    /// What llama-server says of its slots, sleep and speculative decoding.
    pub(crate) llama: crate::providers::llama::LlamaReadings,
    /// Timings finished requests reported beside their counts.
    pub(crate) request_timings: Vec<RequestTiming>,
    /// Structured engine telemetry beyond the shared top-level fields.
    pub(crate) extras: EngineExtras,
}

/// The recording format samples are written in. 1: each sample carries `ts`
/// and this number; recordings made before carry neither and read as 0.
pub(crate) const SAMPLE_SCHEMA: u32 = 1;

/// One poll of the machine and the runtime. It is written to a recording
/// as it is and read back for replay; what is derived from it (the
/// finding, the runtime report, process readings) is not recorded.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Sample {
    #[serde(skip)]
    pub(crate) runtime: crate::runtime_diagnostics::RuntimeReport,
    pub(crate) updated: String,
    /// Which sample of the run this is; turns the heartbeat.
    #[serde(skip)]
    pub(crate) sequence: u64,
    /// Local offset from UTC in seconds, read alongside `updated`. Request
    /// times use it so every clock on screen shares the Journal's zone.
    pub(crate) utc_offset: Option<i32>,
    pub(crate) pressure: String,
    pub(crate) pressure_meaning: String,
    pub(crate) pressure_tone: Tone,
    pub(crate) availability: Option<u8>,
    // Physical RAM occupied, including file cache. Separate from macOS's
    // memorystatus level, which includes pageable application memory.
    pub(crate) resident_memory: Option<u64>,
    pub(crate) total_memory: u64,
    pub(crate) wired: u64,
    pub(crate) compressor: u64,
    pub(crate) compressed_logical: u64,
    pub(crate) anonymous: u64,
    pub(crate) file_backed: u64,
    pub(crate) swap_total: u64,
    pub(crate) swap_used: u64,
    pub(crate) swap_available: bool,
    /// The platform has no page-in/page-out counters (Windows), so paging
    /// rates are unknown rather than zero.
    pub(crate) paging_unavailable: bool,
    /// Both Linux vmstat snapshots supplied file I/O counters.
    pub(crate) linux_file_paging: bool,
    pub(crate) swap_in: u64,
    pub(crate) swap_out: u64,
    /// Pages read from and written to disk outside swap, in bytes per second
    /// (macOS `Pageins`/`Pageouts`). Model loads read through here too; with
    /// swap off it is how a full machine pages.
    pub(crate) page_in: u64,
    pub(crate) page_out: u64,
    pub(crate) swap_growth: i64,
    pub(crate) compress: u64,
    pub(crate) decompress: u64,
    /// Compression in this sample counts as heavy: it has stayed at or
    /// above the warning rate for three seconds or more, or its spike has
    /// compressed a gibibyte, and pages are still being compressed. A
    /// second of compression is a blip and is not heavy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) compression_heavy: bool,
    /// Samples in a row, this one included, with file pages read back at
    /// the heavy rate while memory is tight. One second of it is a burst
    /// (a process opening a large file), not a shortage; see
    /// [`crate::config::FILE_THRASH_SAMPLES`]. Recomputed from the previous
    /// sample, never recorded.
    #[serde(skip)]
    pub(crate) file_thrash_samples: u8,
    pub(crate) reactivated: u64,
    pub(crate) vm_available: bool,
    pub(crate) gpu_util: Option<u8>,
    pub(crate) gpu_alloc: Option<u64>,
    pub(crate) gpu_in_use: Option<u64>,
    pub(crate) gpus: Vec<gpu::Device>,
    pub(crate) metal: MetalTelemetry,
    pub(crate) mlx: MlxTelemetry,
    /// The serving model's facts: bytes per pass, KV per token, state.
    #[serde(default)]
    pub(crate) model: crate::model_facts::ModelFacts,
    /// The thermal state in words, as recorded and shown: macOS's pressure
    /// level or CPU speed limit, or a temperature measured elsewhere.
    pub(crate) thermal: String,
    #[serde(skip)]
    pub(crate) temperature_unit: crate::temperature::Unit,
    #[serde(skip)]
    pub(crate) chart_thresholds: Thresholds,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cpu_celsius: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_celsius: Option<u64>,
    /// What macOS says about heat. Recordings made before it was read have
    /// none: unknown, not nominal.
    #[serde(default)]
    pub(crate) thermal_state: ThermalState,
    /// Power the whole machine draws, in milliwatts, where macOS reports it.
    pub(crate) system_power_mw: Option<u64>,
    /// Whether Apple's Neural Engine (`H11ANEIn`) reports an active power state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ane_active: Option<bool>,
    /// The Apple GPU's power and clock and the CPU clusters' clocks since
    /// the last poll, from IOReport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) soc: Option<crate::ioreport::SocReading>,
    /// The vm_stat counters the memory reading parsed, handed on to the
    /// rate calculation so one call serves both. Never recorded.
    #[serde(skip)]
    pub(crate) vm_counters: Option<VmCounters>,
    pub(crate) llm_count: u32,
    pub(crate) llm_rss: u64,
    /// Numeric attribution survives recording without retaining command lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) recorded_runtime_vram: Option<u64>,
    #[serde(skip)]
    pub(crate) process_memory: Option<process_memory::Reading>,
    pub(crate) process_memory_growth: Option<i64>,
    /// The runtime's storage traffic and SSD-cache use since the last sample.
    pub(crate) disk: DiskActivity,
    pub(crate) ssd_cache: Option<SsdCache>,
    pub(crate) llm_cpu: f64,
    /// Available logical processors at collection time, for the local usage meter.
    #[serde(skip)]
    pub(crate) cpu_capacity: Option<std::num::NonZeroUsize>,
    /// Process rows carry full command lines, which can hold paths and
    /// keys; they are shown on screen but never written to a recording.
    #[serde(skip)]
    pub(crate) llm_processes: Vec<LlmProcess>,
    pub(crate) largest_consumer: Option<String>,
    pub(crate) largest_other: Option<(String, u64)>,
    pub(crate) llm_model: String,
    pub(crate) llm_provider: String,
    pub(crate) llm_status: String,
    pub(crate) llm_source: TelemetrySource,
    pub(crate) llm_observed_at: Option<SystemTime>,
    pub(crate) llm_generation_tps: Option<f64>,
    pub(crate) llm_generation_tps_live: bool,
    pub(crate) llm_prefill_tps: Option<f64>,
    pub(crate) llm_prefill_tps_live: bool,
    /// The prefill in flight: tokens forwarded so far and the total it will forward.
    pub(crate) llm_prefill_tokens_done: Option<u64>,
    pub(crate) llm_prefill_tokens_expected: Option<u64>,
    pub(crate) llm_output_tokens: Option<u64>,
    pub(crate) llm_prompt_tokens: Option<u64>,
    pub(crate) llm_requests: Vec<RequestUsage>,
    pub(crate) llm_cache_efficiency: Option<f64>,
    /// The runtime's own session totals: every prompt token it was sent and
    /// how many of them came from its cache instead of being computed.
    pub(crate) llm_total_prompt_tokens: Option<u64>,
    pub(crate) llm_total_cached_tokens: Option<u64>,
    /// Of those, the prompt tokens served from cache since mlxtop started
    /// watching: what the prefill time it saved is measured over.
    pub(crate) llm_watched_cached_tokens: Option<u64>,
    pub(crate) llm_cache_interval_efficiency: Option<f64>,
    pub(crate) llm_prefix_hit_rate: Option<f64>,
    /// The share of draft tokens accepted since the last poll, 0–1: what
    /// speculative decoding earned. Low acceptance is slow decoding on a
    /// healthy machine.
    pub(crate) llm_draft_acceptance: Option<f64>,
    /// Tokens one verify pass emitted with speculative decoding, since the
    /// last poll: the text's share of the speed. `None` without a draft.
    #[serde(default)]
    pub(crate) llm_tokens_per_pass: Option<f64>,
    /// KV-cache room the runtime reports left, in tokens: a pool its
    /// requests share (vLLM, SGLang), or for llama.cpp the room of the
    /// running slot nearest its limit.
    #[serde(default)]
    pub(crate) llm_kv_free_tokens: Option<u64>,
    /// Memory the runtime's own plan has left for KV cache, in bytes.
    #[serde(default)]
    pub(crate) llm_kv_free_bytes: Option<u64>,
    /// Requests the runtime preempted or recomputed for want of KV cache,
    /// counted since it started.
    #[serde(default)]
    pub(crate) llm_preemptions_total: Option<u64>,
    /// Requests the runtime is set to run at once, where its settings say:
    /// oMLX's `max_concurrent_requests`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) llm_max_concurrent: Option<u64>,
    /// What llama-server says of its slots, sleep and speculative decoding.
    #[serde(default)]
    pub(crate) llama: crate::providers::llama::LlamaReadings,
    /// Timings finished requests reported beside their counts: prompt
    /// speed and model load, matched to `llm_requests` by request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) llm_request_timings: Vec<RequestTiming>,
    #[serde(skip)]
    pub(crate) trials: crate::compare::Advice,
    /// Structured engine telemetry beyond the shared top-level fields.
    #[serde(default, skip_serializing_if = "EngineExtras::is_empty")]
    pub(crate) llm_extras: EngineExtras,
    pub(crate) llm_active_requests: Option<u64>,
    pub(crate) llm_waiting_requests: Option<u64>,
    pub(crate) llm_model_memory: Option<u64>,
    pub(crate) llm_model_memory_max: Option<u64>,
    pub(crate) llm_model_offloaded: Option<u64>,
    pub(crate) llm_model_size: Option<u64>,
    /// Most severe discrete GPU or placement problem, set by `classify`.
    pub(crate) gpu_issue: Option<crate::gpu_findings::GpuIssue>,
    pub(crate) llm_details: Option<String>,
    /// The runtime's own latency percentiles, where it reports them.
    pub(crate) llm_latency: Option<Latency>,
    /// The engine a runtime serves through, when not its own: oMLX's Splash.
    pub(crate) llm_engine: Option<String>,
    pub(crate) llm_remote: bool,
    #[serde(skip)]
    pub(crate) correlation: CorrelationInsight,
    /// What the run's requests lost before their first tokens (cache
    /// misses, model loads, overlap) and the evidence: derived, like the
    /// correlation, never recorded.
    #[serde(skip)]
    pub(crate) request_findings: crate::request_findings::Evidence,
    pub(crate) llm_top: String,
    pub(crate) llm_pid: u32,
    pub(crate) impact: String,
    pub(crate) impact_tone: Tone,
    pub(crate) health: Option<u16>,
    pub(crate) grade: String,
    pub(crate) limiter: String,
    pub(crate) rate_ready: bool,
    /// When the sample was taken, in milliseconds since the Unix epoch.
    /// `updated` is the time of day only, so a recording that runs past
    /// midnight needs this to be read in order. Unknown in recordings made
    /// before it was added.
    #[serde(default)]
    pub(crate) ts: Option<u64>,
    /// The recording format it is written in: `SAMPLE_SCHEMA`, or 0 when
    /// read from a recording that carries no number.
    #[serde(default)]
    pub(crate) schema: u32,
}

impl Sample {
    /// The Apple GPU's own draw or the board power of all discrete cards.
    pub(crate) fn gpu_power_mw(&self) -> Option<u64> {
        self.soc
            .and_then(|soc| soc.gpu_mw)
            .or_else(|| crate::gpu::board_power_mw(&self.gpus))
    }

    /// Advance a per-sample wall clock (`last`, `cadence`), returning the
    /// sample's timestamp and the elapsed seconds when within `max_gap` (or
    /// `2 * cadence`), avoiding duplicate gap/cadence logic across `Run` and
    /// `limits::Tally`.
    pub(crate) fn advance_tick(
        &self,
        last: &mut Option<SystemTime>,
        cadence: &mut f64,
        max_gap: f64,
    ) -> (SystemTime, Option<f64>) {
        let now = self.observed_at().unwrap_or_else(SystemTime::now);
        let seconds = last
            .replace(now)
            .and_then(|prev| now.duration_since(prev).ok())
            .map_or(0.0, |gap| gap.as_secs_f64());
        let limit = max_gap.max(2.0 * *cadence);
        if seconds > 0.0 {
            *cadence = seconds;
        }
        let dt = (seconds > 0.0 && seconds <= limit).then_some(seconds);
        (now, dt)
    }

    /// Canonical live-decode weights-read classification shared by
    /// `CollectorView::decode_reads` and `limits::Tally::observe_answering`.
    pub(crate) fn decode_read(&self) -> Option<DecodeRead> {
        let speed = self
            .llm_generation_tps
            .filter(|speed| speed.is_finite() && *speed > 0.0)
            .filter(|_| self.llm_generation_tps_live && self.disk.read.is_some())?;
        Some(DecodeRead {
            speed,
            from_disk: self.disk.weights > 0,
            from_table: self.disk.table > 0,
        })
    }

    /// Single-pass partition of in-flight requests for analytics, limits, and
    /// collector ledgers.
    pub(crate) fn request_roster(&self) -> RequestRoster {
        let mut roster = RequestRoster::default();
        for request in &self.llm_requests {
            if request.completed {
                continue;
            }
            if request.queued {
                roster.queued += 1;
                continue;
            }
            roster.running += 1;
            roster.in_flight_context = roster.in_flight_context.saturating_add(request.prompt);
            if request.prefilled.is_some() {
                roster.prefilling += 1;
            } else {
                roster.generating += 1;
            }
        }
        roster
    }

    /// What the runtime holds: the footprint of its largest process where
    /// the OS reports it (on Apple Silicon resident size leaves out memory
    /// the GPU holds for it), else the resident size of its processes.
    pub(crate) fn runtime_memory(&self) -> u64 {
        self.process_memory
            .as_ref()
            .map_or(0, |reading| reading.footprint)
            .max(self.llm_rss)
    }

    /// Sum the reported allocations of known runtime PIDs only. The same PID
    /// may own memory on several cards. Reject missing, duplicated or inconsistent
    /// rows instead of falling back to device-wide memory or the weight size.
    pub(crate) fn runtime_vram(&self) -> Option<u64> {
        if self.llm_remote || self.gpus.is_empty() || self.gpus.iter().any(|g| g.unified) {
            return None;
        }
        if self.llm_processes.is_empty() {
            let (used, _) = gpu::memory_totals(&self.gpus)?;
            return self.recorded_runtime_vram.filter(|&n| n <= used);
        }
        let mut seen = std::collections::HashSet::new();
        let mut total = 0u64;
        for card in &self.gpus {
            let mut subtotal = 0u64;
            let mut matched = false;
            for &(pid, used) in &card.limits.processes {
                if self.llm_processes.iter().any(|p| p.pid == pid) {
                    if !seen.insert((&card.uuid, pid)) {
                        return None;
                    }
                    matched = true;
                    subtotal = subtotal.checked_add(used)?;
                }
            }
            if !matched || subtotal > card.used? {
                return None;
            }
            total = total.checked_add(subtotal)?;
        }
        Some(total)
    }

    /// RAM in use against all of RAM, and what models can still use before
    /// swapping, as the memory panel's headline says it; the resident figure
    /// only where the OS gives no breakdown.
    pub(crate) fn memory_use_label(&self) -> String {
        use crate::formatting::bytes;
        match crate::memory_composition::segments(self) {
            Some(sizes) => format!(
                "RAM {} · {}",
                crate::memory_headroom::of_total(sizes[0] + sizes[1] + sizes[2], self.total_memory),
                if self.swap_available && self.swap_used > 0 && self.has_discrete_gpus() {
                    format!(
                        "{} {}",
                        if self.paging_unavailable {
                            "commit over RAM"
                        } else {
                            "swap used"
                        },
                        bytes(self.swap_used)
                    )
                } else {
                    crate::memory_headroom::left_for(self, self.gpu_memory())
                        .map(crate::memory_headroom::Left::short_label)
                        .unwrap_or_else(|| {
                            format!(
                                "{} before swapping",
                                bytes(crate::memory_headroom::left(sizes))
                            )
                        })
                }
            ),
            None => format!(
                "RAM resident {}",
                self.resident_memory
                    .map(bytes)
                    .unwrap_or_else(|| "—".into())
            ),
        }
    }

    /// When the runtime was observed, falling back to the sample's wall clock.
    pub(crate) fn observed_at(&self) -> Option<SystemTime> {
        self.llm_observed_at.or_else(|| self.wall_at())
    }

    /// When the sample was taken by this machine's clock (`ts`), falling back
    /// to `llm_observed_at`.
    pub(crate) fn wall_at(&self) -> Option<SystemTime> {
        self.ts
            .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
            .or(self.llm_observed_at)
    }

    /// Splash keeps reporting live rates of zero between requests.
    pub(crate) fn generation_moving(&self) -> bool {
        self.llm_generation_tps_live && self.llm_generation_tps.is_some_and(|rate| rate > 0.0)
    }

    pub(crate) fn prefill_moving(&self) -> bool {
        self.llm_prefill_tps_live && self.llm_prefill_tps.is_some_and(|rate| rate > 0.0)
    }

    /// No engine to assess. A connected, idle engine still has a provider.
    pub(crate) fn no_runtime(&self) -> bool {
        self.llm_source == TelemetrySource::None
            && matches!(self.llm_provider.as_str(), "none" | "not detected")
    }

    /// Whether the runtime's readings in this sample are current. Decided
    /// once, when the sample is taken (telemetry older than a few seconds is
    /// marked `stale` then), so a verdict holds until the next sample at any
    /// interval and while paused.
    pub(crate) fn llm_fresh(&self) -> bool {
        self.llm_source == TelemetrySource::Live && self.llm_status != "stale"
    }

    /// Whether the thermal state is worth saying: macOS is holding the
    /// machine back for heat. Without a macOS reading (a temperature
    /// measured elsewhere, an older recording) the words decide.
    pub(crate) fn thermal_news(&self) -> bool {
        if self.thermal_state.rank().is_some() {
            self.thermal_state.limited()
        } else {
            !matches!(
                self.thermal.as_str(),
                "no warning" | "nominal" | "unavailable"
            )
        }
    }

    /// Paging rates are measured and the rate baseline is ready.
    pub(crate) fn paging_measured(&self) -> bool {
        self.swap_available && self.rate_ready && !self.paging_unavailable
    }

    /// RAM is short: the OS's pressure level says so; or, while it says
    /// normal, almost nothing is free (5% or less), or little is free (10%)
    /// and file pages are being evicted and read straight back, heavily (a
    /// critical paging rate); or, where the OS
    /// reports no level, little memory is free. Only then is file paging the
    /// system paging under load rather than a model or an app reading its
    /// files. A low free share with light paging is not tight: a Mac serving
    /// a model that fills most of its RAM runs at 10% free with pressure
    /// normal, and the memory panel's room is what it has left.
    pub(crate) fn memory_tight(&self) -> bool {
        let little_free = self
            .availability
            .is_some_and(|free| u64::from(free) <= self.chart_thresholds.tight_free_percent);
        match self.pressure.as_str() {
            "YELLOW" | "RED" => true,
            "GREEN" => {
                self.availability.is_some_and(|free| {
                    u64::from(free) <= self.chart_thresholds.tight_free_percent / 2
                }) || little_free
                    && self.page_in.saturating_add(self.page_out)
                        >= self.chart_thresholds.swap_critical_rate
            }
            _ => little_free,
        }
    }

    /// Disk paging that counts against the system: swap always, file paging
    /// while memory is tight.
    pub(crate) fn paging_in(&self) -> u64 {
        let file = if self.memory_tight() { self.page_in } else { 0 };
        self.swap_in.saturating_add(file)
    }

    pub(crate) fn paging_out(&self) -> u64 {
        let file = if self.memory_tight() {
            self.page_out
        } else {
            0
        };
        self.swap_out.saturating_add(file)
    }

    pub(crate) fn paging_churn(&self) -> u64 {
        self.paging_in().saturating_add(self.paging_out())
    }

    pub(crate) fn has_gpu_details(&self) -> bool {
        self.apple_gpu() || !self.gpus.is_empty()
    }

    pub(crate) fn has_discrete_gpus(&self) -> bool {
        (cfg!(any(target_os = "linux", target_os = "windows"))
            || crate::simulation::PREVIEW.get().is_some()
            || self
                .gpus
                .first()
                .is_some_and(|g| g.uuid.starts_with("SIM-NVIDIA-")))
            && !self.gpus.is_empty()
    }

    /// Where this machine's GPU memory comes from: a pool of its own, or
    /// the same RAM everything else uses.
    pub(crate) fn gpu_memory(&self) -> gpu::Memory {
        if self.has_discrete_gpus() {
            gpu::memory(&self.gpus)
        } else if self.apple_gpu() || cfg!(target_os = "macos") {
            gpu::Memory::Shared
        } else {
            gpu::Memory::Unknown
        }
    }

    /// An Apple GPU was read (`ioreg` named it or counted its cores; Linux
    /// and Windows fill only the CPU architecture). Its memory is the
    /// machine's RAM wherever the sample is shown, so a Mac's recording
    /// keeps its one pool on Linux.
    pub(crate) fn apple_gpu(&self) -> bool {
        self.metal.device_name.is_some() || self.metal.gpu_cores.is_some()
    }
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            runtime: Default::default(),
            updated: "waiting".into(),
            sequence: 0,
            utc_offset: None,
            pressure: "UNKNOWN".into(),
            pressure_meaning: "unavailable".into(),
            pressure_tone: Tone::Muted,
            availability: None,
            resident_memory: None,
            total_memory: 0,
            wired: 0,
            compressor: 0,
            compressed_logical: 0,
            anonymous: 0,
            file_backed: 0,
            swap_total: 0,
            swap_used: 0,
            swap_available: false,
            paging_unavailable: false,
            linux_file_paging: false,
            swap_in: 0,
            swap_out: 0,
            page_in: 0,
            page_out: 0,
            swap_growth: 0,
            compress: 0,
            decompress: 0,
            compression_heavy: false,
            file_thrash_samples: 0,
            reactivated: 0,
            vm_available: false,
            gpu_util: None,
            gpu_alloc: None,
            gpu_in_use: None,
            gpus: Vec::new(),
            metal: MetalTelemetry::default(),
            mlx: MlxTelemetry::default(),
            model: Default::default(),
            thermal: "unavailable".into(),
            temperature_unit: Default::default(),
            chart_thresholds: Thresholds::default(),
            cpu_celsius: None,
            gpu_celsius: None,
            thermal_state: ThermalState::default(),
            system_power_mw: None,
            ane_active: None,
            soc: None,
            vm_counters: None,
            llm_count: 0,
            llm_rss: 0,
            recorded_runtime_vram: None,
            process_memory: None,
            process_memory_growth: None,
            disk: DiskActivity::default(),
            ssd_cache: None,
            llm_cpu: 0.0,
            cpu_capacity: None,
            llm_processes: Vec::new(),
            largest_consumer: None,
            largest_other: None,
            llm_model: "not detected".into(),
            llm_provider: "not detected".into(),
            llm_status: "offline".into(),
            llm_source: TelemetrySource::None,
            llm_observed_at: None,
            llm_generation_tps: None,
            llm_generation_tps_live: false,
            llm_prefill_tps: None,
            llm_prefill_tps_live: false,
            llm_prefill_tokens_done: None,
            llm_prefill_tokens_expected: None,
            llm_output_tokens: None,
            llm_prompt_tokens: None,
            llm_requests: Vec::new(),
            llm_cache_efficiency: None,
            llm_total_prompt_tokens: None,
            llm_total_cached_tokens: None,
            llm_watched_cached_tokens: None,
            llm_cache_interval_efficiency: None,
            llm_prefix_hit_rate: None,
            llm_draft_acceptance: None,
            llm_tokens_per_pass: None,
            llm_kv_free_tokens: None,
            llm_kv_free_bytes: None,
            llm_preemptions_total: None,
            llm_max_concurrent: None,
            llama: Default::default(),
            llm_request_timings: Vec::new(),
            trials: Default::default(),
            llm_extras: EngineExtras::default(),
            llm_active_requests: None,
            llm_waiting_requests: None,
            llm_model_memory: None,
            llm_model_memory_max: None,
            llm_model_offloaded: None,
            llm_model_size: None,
            gpu_issue: None,
            llm_details: None,
            llm_latency: None,
            llm_engine: None,
            llm_remote: false,
            correlation: CorrelationInsight::default(),
            request_findings: Default::default(),
            llm_top: "none".into(),
            llm_pid: 0,
            impact: "SAMPLING".into(),
            impact_tone: Tone::Cyan,
            health: None,
            grade: "SAMPLING".into(),
            limiter: "collecting baseline".into(),
            rate_ready: false,
            ts: None,
            schema: SAMPLE_SCHEMA,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct VmCounters {
    pub(crate) free: Option<u64>,
    pub(crate) speculative: Option<u64>,
    pub(crate) wired: u64,
    pub(crate) compressor: u64,
    pub(crate) compressed_logical: u64,
    pub(crate) anonymous: u64,
    pub(crate) file_backed: u64,
    pub(crate) swapins: u64,
    pub(crate) swapouts: u64,
    /// File-backed and anonymous pages read from / written to disk outside swap.
    pub(crate) pageins: u64,
    pub(crate) pageouts: u64,
    pub(crate) linux_io_kib: Option<(u64, u64)>,
    /// A partial vm_stat reading cannot establish that the compressor is idle.
    pub(crate) compressor_complete: bool,
    pub(crate) compressions: u64,
    pub(crate) decompressions: u64,
    pub(crate) reactivations: u64,
}

/// OpenAI and Anthropic use different reasons for the same output limit.
pub(crate) fn token_limit(reason: Option<&str>) -> bool {
    matches!(reason, Some("length" | "max_tokens"))
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct RequestUsage {
    pub provider: String,
    pub model: String,
    pub id: String,
    pub prompt: u64,
    pub cached: Option<u64>,
    pub output: Option<u64>,
    /// Request-scoped output throughput. Never populated from server averages
    /// or the prefill phase; a completed record supplies its final average.
    pub output_tps: Option<f64>,
    pub completed: bool,
    /// Waiting in the server's queue, not yet running.
    pub queued: bool,
    /// Prompt tokens prefilled so far while the prompt is being processed.
    pub prefilled: Option<u64>,
    pub ttft_ms: Option<u64>,
    /// How long the request has gone without producing a token, when the
    /// runtime reports it. A generating request that stops is stalled.
    pub idle_for: Option<Duration>,
    pub observed_at: Option<SystemTime>,
    /// The client's tool set, where the runtime's log names it: how many
    /// tools and a fingerprint of them, `34·9569e382` (Splash's `Done` line).
    /// An agent and its subagents send different sets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<String>,
    /// Reasoning / thinking tokens within `output`, when reported by the
    /// engine or proxy (`completion_tokens_details.reasoning_tokens`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// Milliseconds from request start to the first visible (non-reasoning)
    /// output token, when observed through `mlxtop proxy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_visible_token_ms: Option<u64>,
    /// Completion stop reason (`stop`, `length`, `tool_calls`, etc.) when
    /// reported by the engine or proxy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
}

/// What a finished request's runtime reported of its timing beyond its
/// counts: how fast it read the prompt, and how long the request waited for
/// the model to load. It names its request as `RequestUsage` does.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct RequestTiming {
    pub provider: String,
    pub model: String,
    pub id: String,
    /// Prompt tokens per second over the part of the prompt the runtime
    /// computed (cached tokens are not read again).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefill_tps: Option<f64>,
    /// Milliseconds the request waited for the runtime to load the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_ms: Option<u64>,
}

impl RequestTiming {
    /// Whether this is the timing of `request`.
    pub(crate) fn belongs_to(&self, request: &RequestUsage) -> bool {
        self.id == request.id && self.provider == request.provider && self.model == request.model
    }
}
