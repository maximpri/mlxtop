// SPDX-License-Identifier: MIT
//! Combine host and provider observations into bounded histories and snapshots.
use crate::analysis::threshold_with_hysteresis;
use crate::analysis::{classify, signal_summary, CorrelationEngine};
use crate::chart_navigation::Chart;
use crate::completion_log::read_llm_stats;
use crate::config::{Config, JournalConfig, OmxConfig, Thresholds};
use crate::domain::{
    ChartMetric, ChartPoint, CorrelationCause, DiskActivity, EventKind, LlmLogStats, LlmTelemetry,
    MetalTelemetry, MlxTelemetry, Sample, SignalEvent, SsdCache, TelemetrySource, Tone, VmCounters,
    MIB,
};
use crate::formatting::{
    compact_label, compact_tokens, llm_generation_rate_label, llm_model_label,
    llm_prefill_rate_label, pressure_state_label, rate,
};
use crate::history::{
    compression_tone, delta, push_history, push_history_with_tone, push_split_history, rate_bytes,
    signed_rate_bytes, swap_tone,
};
use crate::host::{now_clock, Host, Platform};
use crate::logging::{
    diagnostics_log, log_field, log_optional_f64, log_optional_u64, log_optional_u8,
};
use crate::omlx::LlmTelemetryClient;
use crate::platform::{
    linux_counters_for_rates, linux_metal_init, linux_page_size, linux_total_memory,
    parse_metal_hardware, resident_memory_percent, sample_linux_gpu_thermal, sample_linux_memory,
    sample_macos_gpu_thermal, sample_macos_memory, sample_windows_gpu_thermal,
    sample_windows_memory,
};
use crate::processes::{
    annotate_process_gpu_rates, annotate_process_pagein_rates, parse_processes,
    parse_processes_with_names, snapshot,
};
use crate::{host, operator_history, process_memory, providers, request_history};
use std::collections::VecDeque;
use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};
pub(crate) struct PreviousCounters {
    pub(crate) at: Instant,
    pub(crate) swapins: u64,
    pub(crate) swapouts: u64,
    pub(crate) pageins: u64,
    pub(crate) pageouts: u64,
    linux_io_kib: Option<(u64, u64)>,
    pub(crate) compressions: u64,
    pub(crate) decompressions: u64,
    pub(crate) reactivations: u64,
    pub(crate) swap_used: u64,
}

/// How often readings that change over seconds (thermal state, power) are
/// taken.
const SLOW_READ_INTERVAL: Duration = Duration::from_secs(5);
/// Samples within which a host state or paging change already told is not
/// told again: a state flapping in and out is one story, not a row a poll.
const JOURNAL_REPEAT_SAMPLES: u64 = 10;

/// When each host state (or paging on/off) was last told, in Journal calls.
#[derive(Clone, Debug, Default)]
pub(crate) struct Held {
    calls: u64,
    told: std::collections::HashMap<String, u64>,
}

impl Held {
    /// Count one Journal call.
    fn tick(&mut self) {
        self.calls += 1;
    }

    /// Whether `value` may be told now; if so, it is remembered as told.
    fn tell(&mut self, value: &str) -> bool {
        let fresh = self
            .told
            .get(value)
            .is_none_or(|at| self.calls.saturating_sub(*at) > JOURNAL_REPEAT_SAMPLES);
        if fresh {
            self.told.insert(value.to_owned(), self.calls);
        }
        fresh
    }
}

/// Consecutive failed process listings answered with the last good one.
const PROCESS_READ_RETRIES: u32 = 3;

/// What the interface draws: the newest sample and the histories kept from
/// it. The collector keeps one and hands a copy over after each sample, and
/// a reset starts it over, so a history added here is drawn, handed over
/// and cleared without being listed anywhere else.
#[derive(Clone, Default)]
pub(crate) struct CollectorView {
    /// Aligned readings for Inspect, shared with the UI and any open snapshot.
    pub(crate) timeline: crate::inspect::Timeline,
    pub(crate) current: Sample,
    /// Keep the charts available through a disconnect after a runtime was seen.
    pub(crate) runtime_seen: bool,
    /// The Overview's healthy title, held steady across samples.
    pub(crate) title_hold: crate::diagnosis::TitleHold,
    pub(crate) generation_history: VecDeque<ChartPoint>,
    /// Each generating request's speed (tok/s × 10) for every generation
    /// sample, aligned one to one with `generation_history`: the lanes the
    /// chart draws while more than one request shares the model.
    pub(crate) generation_requests: VecDeque<Vec<(String, u64)>>,
    pub(crate) prefill_history: VecDeque<ChartPoint>,
    pub(crate) cache_history: VecDeque<ChartPoint>,
    pub(crate) disk_history: VecDeque<ChartPoint>,
    pub(crate) decode_reads: VecDeque<crate::domain::DecodeRead>,
    pub(crate) load_history: VecDeque<ChartPoint>,
    /// RAM by kind (wired, app, compressed, cache, free) for each memory
    /// sample, aligned one to one with `load_history`.
    pub(crate) composition_history: VecDeque<Option<[u64; 5]>>,
    /// The runtime's measured process footprint for each sample: the
    /// Processes view's footprint chart.
    pub(crate) footprint_history: VecDeque<Option<u64>>,
    /// GPU memory in use for each memory sample, the cards' own or the
    /// GPU's part of RAM: aligned one to one with `load_history`.
    pub(crate) gpu_memory_history: VecDeque<Option<u64>>,
    /// The share of draft tokens accepted (0–1) in each sample's interval,
    /// `None` where none was drafted: the trend beside the generation
    /// chart's `draft 39%`.
    pub(crate) draft_history: VecDeque<Option<f64>>,
    /// Swap traffic: swap-ins at the bottom of each bar, swap-outs above.
    pub(crate) swap_history: VecDeque<ChartPoint>,
    /// File paging: page-ins at the bottom of each bar, page-outs above.
    pub(crate) file_history: VecDeque<ChartPoint>,
    pub(crate) compression_history: VecDeque<ChartPoint>,
    /// Who holds compressed memory, and the compressor spike being followed
    /// or last told with the processes it moved (macOS).
    pub(crate) compressed: crate::compressed_memory::View,
    /// Which host counters exist; Linux has no compressor counters to chart.
    pub(crate) platform: Platform,
    pub(crate) gpu_history: VecDeque<ChartPoint>,
    pub(crate) inference: VecDeque<crate::inference::Poll>,
    pub(crate) gpu_prompt: VecDeque<ChartPoint>,
    pub(crate) gpu_kv: VecDeque<ChartPoint>,
    pub(crate) gpu_series: crate::gpu_series::History,
    /// The Apple GPU's own power in mW, aligned with `gpu_history`: red
    /// where its clock was held back (`SocReading::held_clock`).
    pub(crate) gpu_power_history: VecDeque<ChartPoint>,
    /// A parked sensor keeps its place even after history rolls over.
    pub(crate) gpu_temperature_seen: bool,
    /// Hottest GPU sensor in Celsius. Missing samples keep the same time axis as power.
    pub(crate) gpu_temperature_history: VecDeque<ChartPoint>,
    pub(crate) signals: VecDeque<SignalEvent>,
    pub(crate) request_history: request_history::History,
    pub(crate) operator_history: operator_history::History,
    /// What this run amounted to: work, energy, speed lost, findings,
    /// limits and model loads ([`crate::run`]).
    pub(crate) run: crate::run::Run,
    pub(crate) stall_recovery: Option<StallRecovery>,
}

#[derive(Clone)]
pub(crate) struct StallRecovery {
    at: SystemTime,
    time: String,
    provider: String,
    model: String,
    summary: String,
}

/// Keep measured rates for the expanded chart. A missing sample leaves a
/// gap only in its own lane, never a zero or a gap in the other lanes.
fn generating_speeds(sample: &Sample) -> Vec<(String, u64)> {
    if !sample.llm_fresh() {
        return Vec::new();
    }
    sample
        .llm_requests
        .iter()
        .filter(|r| !r.completed && !r.queued && r.prefilled.is_none() && r.output.is_some())
        .filter_map(|r| {
            let rate = r.output_tps.filter(|tps| tps.is_finite() && *tps >= 0.0)?;
            Some((r.id.clone(), (rate * 10.0).round() as u64))
        })
        .collect()
}

// Splash publishes prompt progress once per chunk. Keep the elapsed
// interval separate for each reader and discard it as soon as the
// request leaves prefill, changes identity or resets its counter.
#[derive(Default)]
struct PrefillChunk {
    elapsed: Duration,
    rate: Option<u64>,
}

impl PrefillChunk {
    fn advance(&mut self, delta: u64, dt: Duration) -> Option<u64> {
        self.elapsed = self.elapsed.saturating_add(dt);
        let seconds = self.elapsed.as_secs_f64();
        if delta > 0 {
            self.rate = Some((delta as f64 * 10.0 / seconds).round() as u64);
            self.elapsed = Duration::ZERO;
        } else if seconds >= request_history::WAITING_AFTER {
            self.rate = None;
        }
        self.rate
    }
}

// A single reader owns the live prefill measurement. In particular, Splash
// times whole chunks. Dividing a chunk by one poll would alternate zeros
// and spikes. Never assign the whole engine rate to one of several readers.
fn prefilling_speeds(
    sample: &Sample,
    previous: Option<&Sample>,
    roster: crate::domain::RequestRoster,
    chunks: &mut std::collections::HashMap<String, PrefillChunk>,
) -> Vec<(String, u64)> {
    let mut prior_chunks = std::mem::take(chunks);
    if !sample.llm_fresh() || roster.prefilling == 0 {
        return vec![];
    }
    if roster.sole_reader(sample.llm_active_requests) {
        let reader = sample
            .llm_requests
            .iter()
            .find(|r| !r.completed && !r.queued && r.prefilled.is_some());
        if let Some((reader, rate)) = reader.zip(chart_rate_value(sample, ChartMetric::Prefill)) {
            return vec![(reader.id.clone(), rate)];
        }
    }
    // With several readers or no live rate, use each prompt's own progress.
    // A newly credited cache prefix is not work done during this interval.
    let Some(previous) = previous.filter(|p| {
        p.llm_fresh() && p.llm_model == sample.llm_model && p.llm_provider == sample.llm_provider
    }) else {
        return vec![];
    };
    let Some(dt) = sample
        .observed_at()
        .zip(previous.observed_at())
        .and_then(|(now, then)| now.duration_since(then).ok())
        .filter(|d| !d.is_zero() && d.as_secs_f64() <= 10.0)
    else {
        return vec![];
    };
    sample
        .llm_requests
        .iter()
        .filter(|r| !r.completed && !r.queued)
        .filter_map(|r| {
            let old = previous.llm_requests.iter().find(|old| {
                !old.completed && !old.queued && request_history::same_request(r, old)
            })?;
            let done = r.prefilled?;
            let start = old.prefilled?.max(r.cached.unwrap_or(0));
            let delta = done.checked_sub(start)?;
            if sample.llm_provider == "Splash" {
                // An engine-wide observation cannot be assigned to any
                // one reader. Count time even on polls between chunks.
                let mut chunk = prior_chunks.remove(&r.id).unwrap_or_default();
                let rate = chunk.advance(delta, dt);
                chunks.insert(r.id.clone(), chunk);
                return rate.map(|value| (r.id.clone(), value));
            }
            Some((
                r.id.clone(),
                (delta as f64 * 10.0 / dt.as_secs_f64()).round() as u64,
            ))
        })
        .collect()
}

impl CollectorView {
    pub(crate) fn recovery_line(&self) -> Option<String> {
        let recovery = self.stall_recovery.as_ref()?;
        let now = sample_time(&self.current)?;
        (self.current.llm_fresh()
            && recovery.provider == self.current.llm_provider
            && recovery.model == self.current.llm_model
            && now
                .duration_since(recovery.at)
                .is_ok_and(|age| age < Duration::from_secs(30)))
        .then(|| format!("{} · {}", recovery.time, recovery.summary))
    }
}

fn sample_time(sample: &Sample) -> Option<SystemTime> {
    sample
        .ts
        .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
        .or(sample.llm_observed_at)
}

fn stall_recovery(previous: &Sample, sample: &Sample, seconds: f64) -> Option<String> {
    if !sample.llm_fresh()
        || previous.llm_provider != sample.llm_provider
        || previous.llm_model != sample.llm_model
        || previous
            .llm_observed_at
            .zip(sample.llm_observed_at)
            .is_some_and(|(old, new)| new <= old)
    {
        return None;
    }
    let writers = sample
        .llm_requests
        .iter()
        .filter(|r| !r.completed && !r.queued && r.prefilled.is_none() && r.output.is_some());
    let mut resumed = 0;
    let mut rate = Some(0.0);
    let mut same_batch = true;
    for writer in writers {
        let before = previous.llm_requests.iter().find(|r| {
            !r.completed
                && !r.queued
                && r.prefilled.is_none()
                && request_history::same_request(r, writer)
        });
        same_batch &= before.is_some();
        if before
            .and_then(|r| r.output)
            .zip(writer.output)
            .is_some_and(|(old, new)| new > old)
        {
            resumed += 1;
            rate = rate
                .zip(
                    writer
                        .output_tps
                        .filter(|tps| tps.is_finite() && *tps > 0.0),
                )
                .map(|(sum, tps)| sum + tps);
        }
    }
    if resumed == 0 {
        return None;
    }
    let rate = rate.or_else(|| {
        (same_batch && sample.llm_generation_tps_live)
            .then_some(sample.llm_generation_tps)
            .flatten()
            .filter(|tps| tps.is_finite() && *tps > 0.0)
    });
    let paused = format!("No output for {seconds:.0}s");
    Some(match rate {
        Some(rate) => format!("{paused} · resumed at {rate:.1} tok/s"),
        None => format!("{paused} · output resumed"),
    })
}

#[derive(Clone)]
pub(crate) struct CacheCounters {
    pub(crate) provider: Option<String>,
    pub(crate) prompt_tokens: u64,
    pub(crate) cached_tokens: u64,
}

pub(crate) struct Collector {
    keep_timeline: bool,
    /// PID, process creation time, working set and poll time.
    windows_working_set: Option<(u32, u64, u64, Instant)>,
    pub(crate) host: Box<dyn Host>,
    pub(crate) platform: Platform,
    pub(crate) home: Option<PathBuf>,
    pub(crate) page_size: u64,
    pub(crate) total_memory: u64,
    pub(crate) metal: MetalTelemetry,
    pub(crate) llm_client: LlmTelemetryClient,
    pub(crate) seen_requests: VecDeque<(String, u64)>,
    /// Each prefilling request's progress when first seen: the tokens the
    /// prefix cache restored, or what was read before mlxtop looked.
    pub(crate) prefill_starts: Vec<(String, u64)>,
    prefill_chunks: std::collections::HashMap<String, PrefillChunk>,
    pub(crate) correlation: CorrelationEngine,
    pub(crate) previous: Option<PreviousCounters>,
    pub(crate) previous_llm_cache: Option<CacheCounters>,
    /// The prompt reading under way, as the KV cache chart grades it.
    pub(crate) reading_stretch: ReadingStretch,
    /// The runtime's cached-token total when mlxtop first saw it, with the
    /// runtime it belongs to: what was saved before then is not counted.
    pub(crate) cached_at_start: Option<(String, u64)>,
    /// When thermal state and power were last read.
    pub(crate) slow_read_at: Option<Instant>,
    /// The Apple chip's counters at the last poll, which the next is
    /// compared with.
    pub(crate) previous_soc: Option<crate::ioreport::Snapshot>,
    /// The last process listing read, and how many reads have failed since.
    pub(crate) last_processes: Option<(crate::domain::ProcessSnapshot, u32)>,
    mac_processes: crate::processes::MacProcessCache,
    /// The ports the runtime's processes listen on, read from the OS.
    pub(crate) listening: crate::listening::Listening,
    /// Each process's compressed memory from reading to reading, and the
    /// compressor spike being followed: what names the processes a spike
    /// moved.
    pub(crate) compressed: crate::compressed_memory::Tracker,
    /// The Engram table types and loop adapters found for the models served.
    pub(crate) variants: crate::model_variant::Variants,
    /// Runtime and model of the last sample that produced a rate.
    pub(crate) rate_identity: Option<(String, String)>,
    /// Host state and paging as the Journal last told them: a change is
    /// told once it has held for a few samples, so flapping is one story.
    pub(crate) journal_impact: Held,
    pub(crate) journal_paging: Held,
    /// The last change of each state the Journal follows, to tell a state
    /// that flip-flops from one that holds.
    pub(crate) journal_turns: crate::journal_turns::Turns,
    /// When a stall row was last written; a stall that comes back within the
    /// same-story window is the same stall.
    pub(crate) last_stall_row: Option<std::time::SystemTime>,
    pub(crate) stall_row_skipped: bool,
    /// The stretch of long first-token waits the Journal has told, until
    /// it has been over for [`WAITS_OVER`].
    pub(crate) first_token_wait: Option<WaitEpisode>,
    /// The stretch of tight memory the Journal is telling as one story:
    /// one row when it begins, one when it is over.
    pub(crate) memory: crate::memory_episode::Episodes,
    /// The runtime connection state last written to the log.
    pub(crate) runtime_logged: Option<String>,
    /// Why config.json was ignored at start, told once in the Journal.
    pub(crate) config_ignored: Option<String>,
    /// The newest sample and its histories, as the interface is handed
    /// them. The collector reads as this view: `collector.current` is
    /// `collector.view.current`.
    pub(crate) view: CollectorView,
    pub(crate) history_limit: usize,
    cpu_capacity: Option<std::num::NonZeroUsize>,
    temperature_unit: crate::temperature::Unit,
    pub(crate) thresholds: Thresholds,
    /// The `provider` section the monitored inference server was resolved from.
    pub(crate) provider: Option<crate::config::ProviderConfig>,
    /// The legacy `omx` section the oMLX endpoint was resolved from.
    pub(crate) omx: Option<OmxConfig>,
    /// The configured inference-engine key the client was built with.
    pub(crate) api_key: Option<crate::config::Secret>,
    pub(crate) journal: JournalConfig,
    /// GPU load band the Journal last saw; `None` until the first reading.
    pub(crate) gpu_band: Option<GpuBand>,
    /// Provider and source last reported as "telemetry online".
    pub(crate) telemetry_online: Option<(String, TelemetrySource)>,
}

impl std::ops::Deref for Collector {
    type Target = CollectorView;

    fn deref(&self) -> &CollectorView {
        &self.view
    }
}

impl std::ops::DerefMut for Collector {
    fn deref_mut(&mut self) -> &mut CollectorView {
        &mut self.view
    }
}

/// Latched GPU load bands, each with an enter and a lower exit level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuBand {
    pub(crate) busy: bool,
    pub(crate) saturated: bool,
}

/// Saturation clears this many points below the level that sets it.
const GPU_SATURATED_EXIT_GAP: u64 = 10;

impl Collector {
    pub(crate) fn new(history_limit: usize, config: Config) -> Self {
        let baselines = config.baselines != Some(false);
        let mut collector = Self::with_host(
            history_limit,
            config,
            host::system(),
            crate::simulation::PREVIEW
                .get()
                .map_or_else(Platform::current, |p| p.target),
            crate::config::home_dir(),
        );
        collector.config_ignored = crate::config::config_ignored();
        if let Some(preview) = crate::simulation::PREVIEW.get() {
            preview.prime(&mut collector);
        } else {
            collector.keep_baselines(crate::baseline_store::default_path(), baselines);
        }
        collector
    }

    /// A collector for output with no screen: `--once`, `stream`, `serve`
    /// and `doctor`. The processes a compressor spike moved are named on
    /// screen and in the Journal only, so here nothing reads them.
    pub(crate) fn headless(history_limit: usize, config: Config) -> Self {
        let mut collector = Self::new(history_limit, config);
        collector.compressed.shown = false;
        collector.keep_timeline = false;
        collector
    }

    pub(crate) fn with_host(
        history_limit: usize,
        config: Config,
        host: Box<dyn Host>,
        platform: Platform,
        home: Option<PathBuf>,
    ) -> Self {
        let (total_memory, page_size, metal) = match (platform, crate::simulation::PREVIEW.get()) {
            (_, Some(preview)) => preview.host(),
            (Platform::MacOs, None) => {
                let total_memory = host
                    .command_u64("/usr/sbin/sysctl", &["-n", "hw.memsize"])
                    .unwrap_or(0);
                let mut metal = parse_metal_hardware(
                    &host
                        .command(
                            "/usr/sbin/ioreg",
                            &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"],
                        )
                        .unwrap_or_default(),
                );
                metal.architecture = host
                    .command("/usr/sbin/sysctl", &["-n", "hw.machine"])
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty());
                metal.resource_limit = host
                    .command_u64("/usr/sbin/sysctl", &["-n", "iogpu.wired_limit_mb"])
                    .filter(|value| *value > 0)
                    .map(|value| value.saturating_mul(MIB));
                let page_size = host
                    .command_u64("/usr/sbin/sysctl", &["-n", "hw.pagesize"])
                    .unwrap_or(16_384);
                (total_memory, page_size, metal)
            }
            // Linux (and other non-macOS targets): read from /proc and /sys.
            (Platform::Linux, None) => (
                linux_total_memory(host.as_ref()),
                linux_page_size(host.as_ref()),
                linux_metal_init(host.as_ref()),
            ),
            (Platform::Windows, None) => (
                host.windows().map(|reading| reading.total).unwrap_or(0),
                4096,
                MetalTelemetry {
                    architecture: Some(env::consts::ARCH.into()),
                    ..MetalTelemetry::default()
                },
            ),
        };
        Self {
            keep_timeline: true,
            windows_working_set: None,
            llm_client: LlmTelemetryClient::from_config(&config, home.clone()),
            host,
            platform,
            home,
            page_size,
            total_memory,
            metal,
            seen_requests: VecDeque::new(),
            prefill_starts: Vec::new(),
            prefill_chunks: Default::default(),
            correlation: CorrelationEngine::default(),
            previous: None,
            previous_llm_cache: None,
            reading_stretch: ReadingStretch::default(),
            cached_at_start: None,
            last_processes: None,
            mac_processes: Default::default(),
            listening: Default::default(),
            compressed: crate::compressed_memory::Tracker::from_config(&config),
            variants: crate::model_variant::Variants::default(),
            rate_identity: None,
            journal_impact: Held::default(),
            journal_paging: Held::default(),
            journal_turns: crate::journal_turns::Turns::default(),
            last_stall_row: None,
            stall_row_skipped: false,
            first_token_wait: None,
            memory: crate::memory_episode::Episodes::default(),
            runtime_logged: None,
            config_ignored: None,
            slow_read_at: None,
            previous_soc: None,
            view: CollectorView {
                platform,
                ..CollectorView::default()
            },
            history_limit,
            thresholds: Thresholds::from_config(&config),
            cpu_capacity: std::thread::available_parallelism().ok(),
            temperature_unit: crate::temperature::Unit::from_config(&config),
            provider: config.provider.clone(),
            omx: config.omx.clone(),
            api_key: config.api_key.clone(),
            journal: config.journal.clone().unwrap_or_default(),
            gpu_band: None,
            telemetry_online: None,
        }
    }

    /// Take a config saved from Settings: new thresholds now, and a new oMLX
    /// endpoint only when `omx` changed, so other edits keep runtime state.
    pub(crate) fn apply_config(&mut self, config: &Config) {
        self.thresholds = Thresholds::from_config(config);
        self.temperature_unit = crate::temperature::Unit::from_config(config);
        self.journal = config.journal.clone().unwrap_or_default();
        self.compressed.apply(config);
        // A new provider, endpoint or key starts the client over: the old login
        // session and a remembered refusal belong to what was configured before.
        if config.provider != self.provider
            || config.omx != self.omx
            || config.api_key != self.api_key
        {
            self.provider = config.provider.clone();
            self.omx = config.omx.clone();
            self.api_key = config.api_key.clone();
            self.llm_client = LlmTelemetryClient::from_config(config, self.home.clone());
        }
    }

    pub(crate) fn sample(&mut self) -> Sample {
        let sample_started = Instant::now();
        if let Some(preview) = crate::simulation::PREVIEW.get() {
            if preview.finished(self.current.sequence) {
                self.reset();
            }
            let sample = preview.next(&self.current, self.thresholds);
            return self.conclude(sample, sample_started);
        }
        let now = sample_started;
        // The GPU's wired limit is a setting anyone can change while mlxtop
        // runs (and runtimes do as they load and unload models): read it
        // again every ten samples, so the memory panel's room and scale
        // follow it.
        if self.platform == Platform::MacOs && self.current.sequence % 10 == 9 {
            self.metal.resource_limit = self
                .host
                .command_u64("/usr/sbin/sysctl", &["-n", "iogpu.wired_limit_mb"])
                .filter(|value| *value > 0)
                .map(|value| value.saturating_mul(MIB));
        }
        let mut sample = Sample {
            sequence: self.current.sequence + 1,
            cpu_capacity: self.cpu_capacity,
            temperature_unit: self.temperature_unit,
            total_memory: self.total_memory,
            metal: self.metal.clone(),
            ..Sample::default()
        };

        let host = self.host.as_ref();
        let mut windows = (self.platform == Platform::Windows)
            .then(|| host.windows())
            .flatten();
        match self.platform {
            Platform::Windows => {
                sample_windows_memory(windows.as_ref(), &mut sample, self.thresholds)
            }
            Platform::MacOs => sample_macos_memory(host, &mut sample, self.page_size),
            Platform::Linux => sample_linux_memory(
                host,
                &mut sample,
                self.page_size,
                self.total_memory,
                self.thresholds,
            ),
        }
        // On macOS total memory and page size are read once; if that first
        // read failed, try again rather than go on without them.
        if self.platform == Platform::MacOs && self.total_memory == 0 {
            if let Some(total) = host.command_u64("/usr/sbin/sysctl", &["-n", "hw.memsize"]) {
                self.total_memory = total;
                sample.total_memory = total;
                if let Some(page) = host.command_u64("/usr/sbin/sysctl", &["-n", "hw.pagesize"]) {
                    self.page_size = page;
                }
            }
        }
        let counters = match self.platform {
            // The memory reading already ran vm_stat: one call serves both.
            Platform::MacOs => sample.vm_counters.take().filter(|_| sample.vm_available),
            Platform::Linux => linux_counters_for_rates(host),
            Platform::Windows => Some(VmCounters::default()),
        };
        let process_elapsed = self
            .previous
            .as_ref()
            .map(|previous| now.duration_since(previous.at));

        // Counters that could not be read are unknown, not zero: no rate
        // this sample, and the next good reading starts a new baseline.
        let previous_counters = if counters.is_some() {
            self.previous.as_ref()
        } else {
            None
        };
        if let (Some(previous), Some(counters)) = (previous_counters, counters.as_ref()) {
            let elapsed = now.duration_since(previous.at);
            sample.swap_in = rate_bytes(
                delta(counters.swapins, previous.swapins),
                self.page_size,
                elapsed,
            );
            sample.swap_out = rate_bytes(
                delta(counters.swapouts, previous.swapouts),
                self.page_size,
                elapsed,
            );
            sample.page_in = rate_bytes(
                delta(counters.pageins, previous.pageins),
                self.page_size,
                elapsed,
            );
            sample.page_out = rate_bytes(
                delta(counters.pageouts, previous.pageouts),
                self.page_size,
                elapsed,
            );
            // Linux counts I/O in KiB and swap in pages. Subtract rates
            // only after both sets of counters have a complete interval.
            if let Some(((read, written), (old_read, old_written))) =
                counters.linux_io_kib.zip(previous.linux_io_kib)
            {
                if read >= old_read
                    && written >= old_written
                    && counters.swapins >= previous.swapins
                    && counters.swapouts >= previous.swapouts
                {
                    sample.linux_file_paging = true;
                    sample.page_in =
                        rate_bytes(read - old_read, 1024, elapsed).saturating_sub(sample.swap_in);
                    sample.page_out = rate_bytes(written - old_written, 1024, elapsed)
                        .saturating_sub(sample.swap_out);
                }
            }
            sample.compress = rate_bytes(
                delta(counters.compressions, previous.compressions),
                self.page_size,
                elapsed,
            );
            sample.decompress = rate_bytes(
                delta(counters.decompressions, previous.decompressions),
                self.page_size,
                elapsed,
            );
            sample.reactivated = rate_bytes(
                delta(counters.reactivations, previous.reactivations),
                self.page_size,
                elapsed,
            );
            sample.swap_growth = signed_rate_bytes(sample.swap_used, previous.swap_used, elapsed);
            sample.rate_ready = true;
        }
        // Reuse a quiet reading only when both compressor counters and the
        // total are known. Pressure or paging restores the usual cadence.
        let compressor_stamp = counters
            .as_ref()
            .filter(|vm| {
                vm.compressor_complete
                    && sample.pressure == "GREEN"
                    && !sample.memory_tight()
                    && sample.swap_available
                    && sample.swap_in == 0
                    && sample.swap_out == 0
            })
            .map(|vm| crate::compressed_memory::CompressorStamp {
                compressions: vm.compressions,
                decompressions: vm.decompressions,
                logical_bytes: vm.compressed_logical,
            });
        self.previous = counters.map(|counters| PreviousCounters {
            at: now,
            swapins: counters.swapins,
            swapouts: counters.swapouts,
            pageins: counters.pageins,
            pageouts: counters.pageouts,
            linux_io_kib: counters.linux_io_kib,
            compressions: counters.compressions,
            decompressions: counters.decompressions,
            reactivations: counters.reactivations,
            swap_used: sample.swap_used,
        });

        match self.platform {
            Platform::MacOs => {
                // Thermal state and power change over seconds: read them
                // every few polls and keep the last reading between.
                let slow = self
                    .slow_read_at
                    .is_none_or(|at| now.duration_since(at) >= SLOW_READ_INTERVAL);
                self.view.gpu_temperature_seen |= sample_macos_gpu_thermal(host, &mut sample, slow);
                // GPU power and clocks: one IOKit call a poll, compared with
                // the counters of the poll before.
                let soc = host.apple_soc();
                sample.soc = soc
                    .as_ref()
                    .zip(self.previous_soc.as_ref())
                    .and_then(|(current, previous)| crate::ioreport::reading(previous, current));
                self.previous_soc = soc;
                // The GPU's busy share over the whole poll, where IOReport
                // gives it. ioreg's `Device Utilization %` is a moment's
                // reading: read ten times a second on the owner's M4 Max
                // while it decoded, it swung 0 → 100% several times a second
                // (median 100%, mean 72%), so one read a poll showed 25–56%
                // for a GPU IOReport found busy 99–100% of the time.
                if let Some(gpu) = sample.soc.and_then(|soc| soc.gpu) {
                    sample.gpu_util = Some(gpu.busy);
                }
                if slow {
                    self.slow_read_at = Some(now);
                } else {
                    sample.thermal = self.current.thermal.clone();
                    sample.thermal_state = self.current.thermal_state;
                    sample.cpu_celsius = self.current.cpu_celsius;
                    sample.gpu_celsius = self.current.gpu_celsius;
                    sample.system_power_mw = self.current.system_power_mw;
                    sample.ane_active = self.current.ane_active;
                }
            }
            Platform::Linux => sample_linux_gpu_thermal(host, &mut sample, &self.current.gpus),
            Platform::Windows => sample_windows_gpu_thermal(host, &mut sample, &self.current.gpus),
        }

        let full_listing = |program: &str, fields: &str| {
            host.command(program, &["-axo", fields])
                .filter(|text| !text.trim().is_empty())
                .map(|text| parse_processes_with_names(&text, self.platform))
        };
        let listing = match self.platform {
            Platform::MacOs => self
                .mac_processes
                .read(host, now)
                .or_else(|| full_listing("/bin/ps", "pid=,rss=,%cpu=,%mem=,state=,pagein=,args=")),
            // Linux uses major faults in place of Darwin's pagein column.
            Platform::Linux => {
                full_listing("ps", "pid=,rss=,%cpu=,%mem=,stat=,maj_flt=,comm=,args=")
            }
            Platform::Windows => None,
        };
        let (process_snapshot, pid_names) = match (self.platform, listing) {
            (Platform::Windows, _) => (
                snapshot(
                    windows
                        .as_mut()
                        .map(|reading| std::mem::take(&mut reading.processes))
                        .unwrap_or_default(),
                ),
                None,
            ),
            (_, Some((fresh, names))) => {
                self.last_processes = Some((fresh.clone(), 0));
                (fresh, Some(names))
            }
            // A failed listing is not an empty machine: keep the last one for
            // a few samples so the runtime and its charts do not "vanish".
            (_, None) => (
                match self.last_processes.as_mut() {
                    Some((last, failures)) if *failures < PROCESS_READ_RETRIES => {
                        *failures += 1;
                        last.clone()
                    }
                    _ => parse_processes(""),
                },
                None,
            ),
        };
        // Who holds compressed memory: read every few seconds, and at once
        // while the compressor moves, so a spike can be put on the processes
        // whose memory it moved. The listing names them in full.
        if self.platform == Platform::MacOs {
            let trigger = crate::compressed_memory::trigger(self.thresholds);
            let moving =
                sample.rate_ready && (sample.compress >= trigger || sample.decompress >= trigger);
            self.compressed.read_with_names(
                host,
                now,
                moving,
                compressor_stamp,
                pid_names.as_ref(),
            );
        }
        sample.llm_count = process_snapshot.llm_count;
        sample.llm_rss = process_snapshot.llm_rss;
        sample.llm_cpu = process_snapshot.llm_cpu;
        let detected_provider = process_snapshot.provider.clone();
        sample.llm_pid = process_snapshot
            .top_llm
            .as_ref()
            .map(|process| process.pid)
            .unwrap_or_default();
        if self.platform == Platform::Windows {
            // A working set has no measured lifetime peak here. Track the
            // slope without inventing a peak or treating all I/O as disk.
            let current = process_snapshot.top_llm.as_ref().and_then(|p| {
                let start = *windows.as_ref()?.starts.get(&p.pid)?;
                (p.rss > 0).then_some((p.pid, start, p.rss, now))
            });
            sample.process_memory_growth = self.windows_working_set.zip(current).and_then(
                |((pid, start, rss, then), (next, created, bytes, at))| {
                    let duration = at.checked_duration_since(then)?;
                    (pid == next && start == created && !duration.is_zero())
                        .then(|| crate::history::signed_rate_bytes(bytes, rss, duration))
                },
            );
            self.windows_working_set = current;
        } else {
            sample.process_memory = process_memory::read_for(self.platform, host, sample.llm_pid);
            sample.process_memory_growth = sample.process_memory.as_ref().and_then(|reading| {
                process_memory::growth(reading, self.current.process_memory.as_ref())
            });
        }
        sample.llm_top = process_snapshot
            .top_llm
            .as_ref()
            .map(|process| process.name.clone())
            .unwrap_or_else(|| "none".into());
        sample.largest_consumer = process_snapshot.largest_consumer;
        sample.largest_other = process_snapshot.largest_other;
        let mut llm_processes = process_snapshot.llm_processes;
        if let Some(elapsed) = process_elapsed {
            annotate_process_pagein_rates(&mut llm_processes, &self.current.llm_processes, elapsed);
        }
        if self.platform == Platform::MacOs && !llm_processes.is_empty() {
            if let Some(times) = host.apple_gpu_times().or_else(|| {
                host.command("/usr/sbin/ioreg", &["-r", "-c", "AGXDeviceUserClient"])
                    .map(|text| crate::platform::parse_agx_gpu_times(&text))
            }) {
                annotate_process_gpu_rates(
                    &mut llm_processes,
                    &self.current.llm_processes,
                    &times,
                    process_elapsed,
                );
            }
        }
        // Each process's footprint, read from the OS per process, reusing the
        // top process reading we already fetched above. Tests name process ids
        // that are not theirs to read.
        if !cfg!(test) {
            for process in &mut llm_processes {
                process.footprint = sample
                    .process_memory
                    .as_ref()
                    .filter(|reading| reading.pid == process.pid)
                    .map(|reading| reading.footprint)
                    .or_else(|| self.host.footprint(process.pid));
            }
        }
        sample.llm_processes = llm_processes;
        // Where the runtime listens, from the OS: asked there, not at a
        // default port that may hold something else.
        let pids: Vec<u32> = sample
            .llm_processes
            .iter()
            .map(|process| process.pid)
            .collect();
        let ports = self
            .listening
            .update(self.host.as_ref(), self.platform, &pids, Instant::now())
            .to_vec();
        self.llm_client.set_listening(&ports);
        let live_stats = {
            let _step = crate::progress::step(|| {
                format!(
                    "asking {}",
                    detected_provider.as_deref().unwrap_or("the runtime")
                )
            });
            self.llm_client.poll(detected_provider.as_deref())
        };
        sample.runtime = self.llm_client.report();
        self.log_runtime_change(&sample.runtime);
        let should_read_log = !self
            .llm_client
            .provider_adapter
            .selected(detected_provider.as_deref())
            && live_stats.is_none()
            && detected_provider
                .as_deref()
                .map(|provider| provider == "oMLX")
                .unwrap_or(true);
        let log_stats = if should_read_log {
            read_llm_stats(self.home.as_deref())
        } else {
            LlmLogStats::default()
        };
        let llm_stats = live_stats.as_ref();
        sample.llm_remote = sample.runtime.remote || llm_stats.is_some_and(|stats| stats.remote);
        sample.llm_details = llm_stats.and_then(|stats| stats.details.clone());
        sample.llm_latency = llm_stats.and_then(|stats| stats.latency);
        sample.mlx = llm_stats.map(|stats| stats.mlx.clone()).unwrap_or_default();
        sample.metal.resource_limit = sample.metal.resource_limit.or(sample.mlx.resource_limit);
        sample.llm_requests = llm_stats
            .map(|stats| stats.requests.clone())
            .unwrap_or_default();
        let live_is_stale = llm_stats
            .filter(|stats| stats.source == TelemetrySource::Live)
            .and_then(|stats| stats.observed_at)
            .and_then(|observed_at| SystemTime::now().duration_since(observed_at).ok())
            .is_some_and(|age| age > Duration::from_secs(5));
        let use_omlx_log = log_stats.model.is_some()
            && detected_provider
                .as_deref()
                .map(|provider| provider == "oMLX")
                .unwrap_or(true);
        sample.llm_provider = llm_stats
            .and_then(|stats| stats.provider.clone())
            .unwrap_or_else(|| {
                if let Some(provider) = self.llm_client.provider_adapter.provider() {
                    provider.to_owned()
                } else if use_omlx_log {
                    "oMLX".into()
                } else {
                    "none".into()
                }
            });
        sample.llm_status = if live_is_stale {
            "stale".into()
        } else {
            llm_stats
                .and_then(|stats| stats.status.clone())
                .unwrap_or_else(|| {
                    if use_omlx_log {
                        "last result".into()
                    } else if sample.llm_count > 0 {
                        "running".into()
                    } else {
                        "offline".into()
                    }
                })
        };
        sample.llm_model = llm_stats
            .and_then(|stats| stats.model.clone())
            .or_else(|| use_omlx_log.then(|| log_stats.model.clone()).flatten())
            .unwrap_or_else(|| {
                if sample.llm_count > 0 {
                    sample.llm_top.clone()
                } else {
                    "not detected".into()
                }
            });
        sample.llm_source = live_stats
            .as_ref()
            .map(|stats| stats.source)
            .unwrap_or_else(|| {
                if use_omlx_log {
                    TelemetrySource::Log
                } else {
                    TelemetrySource::None
                }
            });
        sample.llm_observed_at = live_stats
            .as_ref()
            .and_then(|stats| stats.observed_at)
            .or_else(|| use_omlx_log.then_some(log_stats.observed_at).flatten());
        sample.llm_generation_tps =
            llm_stats
                .and_then(|stats| stats.generation_tps)
                .or_else(|| {
                    if live_stats.is_none() && use_omlx_log {
                        log_stats.tokens_per_second
                    } else {
                        None
                    }
                });
        sample.llm_generation_tps_live = !live_is_stale
            && llm_stats
                .map(|stats| stats.generation_tps_live)
                .unwrap_or(false);
        sample.llm_prefill_tps = llm_stats.and_then(|stats| stats.prefill_tps);
        sample.llm_prefill_tps_live = !live_is_stale
            && llm_stats
                .map(|stats| stats.prefill_tps_live)
                .unwrap_or(false);
        let prefill_progress = llm_stats.filter(|_| !live_is_stale);
        sample.llm_prefill_tokens_done =
            prefill_progress.and_then(|stats| stats.prefill_tokens_done);
        sample.llm_prefill_tokens_expected =
            prefill_progress.and_then(|stats| stats.prefill_tokens_expected);
        sample.llm_output_tokens = llm_stats.and_then(|stats| stats.output_tokens).or_else(|| {
            if live_stats.is_none() && use_omlx_log {
                log_stats.output_tokens
            } else {
                None
            }
        });
        sample.llm_prompt_tokens = llm_stats.and_then(|stats| stats.prompt_tokens).or_else(|| {
            if live_stats.is_none() && use_omlx_log {
                log_stats.prompt_tokens
            } else {
                None
            }
        });
        sample.llm_cache_efficiency = llm_stats.and_then(|stats| stats.cache_efficiency);
        sample.llm_total_prompt_tokens = llm_stats.and_then(|stats| stats.total_prompt_tokens);
        sample.llm_total_cached_tokens = llm_stats
            .and_then(|stats| stats.total_cached_tokens)
            .filter(|cached| {
                sample
                    .llm_total_prompt_tokens
                    .is_some_and(|prompt| *cached <= prompt)
            });
        sample.llm_watched_cached_tokens = sample
            .llm_total_cached_tokens
            .map(|cached| watched(&mut self.cached_at_start, &sample.llm_provider, cached));
        let cache_tokens =
            cache_interval_tokens(&mut self.previous_llm_cache, llm_stats, live_is_stale);
        // What the KV cache chart grades: the reading as a whole, not each
        // poll of it.
        self.reading_stretch.observe(
            cache_tokens,
            sample
                .llm_requests
                .iter()
                .filter(|request| !request.queued && !request.completed)
                .map(|request| request.id.clone())
                .collect(),
        );
        sample.llm_cache_interval_efficiency = cache_tokens
            .map(|(prompt, cached)| cached as f64 / prompt as f64 * 100.0)
            .or_else(|| {
                (!live_is_stale)
                    .then(|| llm_stats.and_then(|s| s.cache_interval_efficiency))
                    .flatten()
            });
        sample.llm_prefix_hit_rate = llm_stats.and_then(|stats| stats.prefix_hit_rate);
        sample.llm_draft_acceptance = llm_stats
            .and_then(|stats| stats.draft_acceptance)
            .filter(|share| (0.0..=1.0).contains(share));
        sample.llm_tokens_per_pass = llm_stats
            .and_then(|stats| stats.tokens_per_pass)
            .filter(|tokens| tokens.is_finite() && *tokens >= 1.0);
        sample.llm_kv_free_tokens = llm_stats.and_then(|stats| stats.kv_free_tokens);
        sample.llm_kv_free_bytes = llm_stats.and_then(|stats| stats.kv_free_bytes);
        sample.llm_preemptions_total = llm_stats.and_then(|stats| stats.preemptions_total);
        sample.llm_max_concurrent = llm_stats.and_then(|stats| stats.max_concurrent);
        sample.ssd_cache = llm_stats.and_then(|stats| stats.ssd_cache);
        sample.disk = disk_activity(
            sample.process_memory.as_ref(),
            self.current.process_memory.as_ref(),
            sample.ssd_cache,
            self.current.ssd_cache,
        );
        sample.llm_active_requests = llm_stats.and_then(|stats| stats.active_requests);
        sample.llm_waiting_requests = llm_stats.and_then(|stats| stats.waiting_requests);
        sample.llm_model_memory = llm_stats.and_then(|stats| stats.model_memory);
        sample.llm_model_memory_max = llm_stats.and_then(|stats| stats.model_memory_max);
        sample.llm_model_offloaded = llm_stats.and_then(|stats| stats.model_offloaded);
        sample.llm_model_size = llm_stats.and_then(|stats| stats.model_size);
        sample.model = llm_stats.map_or_else(Default::default, |stats| stats.model_facts.clone());
        // What its files say of a model a local Splash or llama.cpp serves:
        // what a pass reads, its Engram table's type, and the loop adapter
        // its engine was started with.
        let reads_files = matches!(sample.llm_provider.as_str(), "Splash" | "llama.cpp");
        if reads_files && !sample.llm_remote {
            let commands: Vec<&str> = sample
                .llm_processes
                .iter()
                .map(|process| process.command.as_str())
                .collect();
            if sample.llm_provider == "llama.cpp" {
                sample.model.weights_file =
                    llama_weights_file(sample.model.weights_file.take(), &commands);
            }
            self.variants
                .complete(&mut sample.model, &commands, self.host.as_ref());
        }
        sample.llama = prefill_progress.map_or_else(Default::default, |stats| stats.llama.clone());
        sample.llm_request_timings =
            llm_stats.map_or_else(Vec::new, |stats| stats.request_timings.clone());
        sample.llm_extras = llm_stats.map_or_else(Default::default, |stats| stats.extras.clone());
        if process_snapshot.hosted_splash_cpu.is_some() {
            apply_hosted_splash(&mut sample, self.thresholds);
        }
        if !sample.llm_remote && sample.llm_status != "stale" {
            if let Some(engine) = crate::advisor::EngineKind::from_provider(
                &sample.llm_provider,
                sample.llm_engine.as_deref(),
            ) {
                let key = crate::compare::identity(engine, &sample.llm_model);
                let size = sample
                    .llm_extras
                    .agent_turn
                    .as_ref()
                    .and_then(|t| t.input)
                    .or(sample.llm_prompt_tokens);
                sample.trials = crate::compare::evaluate(&crate::compare::read(), key, size);
            }
        }
        (sample.updated, sample.utc_offset) = now_clock(self.host.as_ref(), self.platform);
        sample.recorded_runtime_vram = sample.runtime_vram();
        sample.ts = epoch_millis(SystemTime::now());
        self.conclude(sample, sample_started)
    }

    /// What becomes of a sample once it is read: it is judged against
    /// earlier ones, drawn, told in the Journal, counted in the run,
    /// recorded and logged, and becomes the current sample. Nothing here
    /// reads the machine, so a sample taken elsewhere goes the same way.
    pub(crate) fn conclude(&mut self, sample: Sample, sample_started: Instant) -> Sample {
        let finding = self.observe(sample);
        let sample = &self.view.current;
        crate::recording::write(sample);
        diagnostics_log(
            "INFO",
            "sample",
            sample_log_details(sample, sample_started.elapsed().as_millis()),
        );
        if self.keep_timeline {
            let point = crate::inspect::Moment::capture(&self.view, finding);
            self.view.timeline.push_back(point);
            while self.view.timeline.len() > self.history_limit {
                self.view.timeline.pop_front();
            }
        }
        sample.clone()
    }

    /// Shared by live collection and interactive replay. No recording or
    /// sample logging here, and no access to the host being monitored.
    pub(crate) fn observe(&mut self, mut sample: Sample) -> crate::diagnosis::Finding {
        crate::simulation::use_poll_time(&sample);
        sample.chart_thresholds = self.thresholds;
        let previous = if self.current.updated == "waiting" {
            None
        } else {
            Some(self.current.clone())
        };
        steady_gpu_reading(&mut sample, previous.as_ref());
        // What the model is decides what its disk reads were: a lookup table
        // it streams by design is not weights read for want of memory. Worked
        // out here, so a recording replays under today's rule.
        (sample.disk.table, sample.disk.table_unmoved_ms) = table_read(&sample, previous.as_ref());
        sample.disk.weights = weight_reads(&sample);
        sample.correlation = self.correlation.observe(&sample, self.thresholds);
        // The compressor spike this sample belongs to, and what the
        // readings say it moved. Followed before the sample is judged:
        // whether compression is heavy (three seconds at the warning rate,
        // or a gibibyte in one spike) is the spike's to say, and the host's
        // state, the lane's colour and the Journal all go by it. Only macOS
        // counts compressor traffic, so elsewhere nothing ever moves.
        if sample.vm_available && sample.rate_ready {
            self.compressed.follow(
                sample
                    .ts
                    .or_else(|| epoch_millis(SystemTime::now()))
                    .unwrap_or_default(),
                sample.compress,
                sample.decompress,
                self.thresholds,
            );
        }
        sample.compression_heavy = self.compressed.heavy_now();
        classify(&mut sample, previous.as_ref(), self.thresholds);

        // A rate chart restarts when a different runtime or model produces a
        // rate. A sample without one (idle, or a runtime briefly not found)
        // cannot clear it.
        let roster = sample.request_roster();
        let rates = prefilling_speeds(&sample, previous.as_ref(), roster, &mut self.prefill_chunks);
        let identity = rate_identity(&sample).or_else(|| {
            (!rates.is_empty()).then(|| (sample.llm_provider.clone(), sample.llm_model.clone()))
        });
        if let Some(identity) = identity {
            if self
                .rate_identity
                .as_ref()
                .is_some_and(|last| *last != identity)
            {
                self.view.inference.clear();
                self.view.gpu_prompt.clear();
                self.view.gpu_kv.clear();
                self.view.generation_history.clear();
                self.view.generation_requests.clear();
                self.view.prefill_history.clear();
                self.view.request_history.prefill_requests.clear();
            }
            self.rate_identity = Some(identity);
        }

        push_history(
            &mut self.view.generation_history,
            chart_rate_value(&sample, ChartMetric::Generation),
            ChartMetric::Generation,
            self.history_limit,
            self.thresholds,
        );
        self.view
            .generation_requests
            .push_back(generating_speeds(&sample));
        while self.view.generation_requests.len() > self.history_limit {
            self.view.generation_requests.pop_front();
        }
        // Splash measures the engine over its own timed prefill work.
        // Concurrent lanes use different wall-clock intervals and cannot
        // replace that measurement with a sum of their estimates.
        let measured = chart_rate_value(&sample, ChartMetric::Prefill);
        let total = if sample.llm_provider == "Splash" {
            measured
        } else if !rates.is_empty() && roster.prefilling == rates.len() {
            Some(
                rates
                    .iter()
                    .fold(0u64, |sum, (_, rate)| sum.saturating_add(*rate)),
            )
        } else {
            measured
        };
        let lanes = &mut self.view.request_history.prefill_requests;
        lanes.push_back(rates);
        while lanes.len() > self.history_limit {
            lanes.pop_front();
        }
        push_history(
            &mut self.view.prefill_history,
            total,
            ChartMetric::Prefill,
            self.history_limit,
            self.thresholds,
        );
        // An interval whose prompts all open their conversations reads them
        // for the first time: its low reuse is expected, so it is not graded.
        let reuse = self
            .reading_stretch
            .share()
            .or(sample.llm_cache_interval_efficiency)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(|value| value.round() as u64);
        let opening = self.reading_opens(&sample);
        let (tone, split) = cache_interval(reuse, opening, self.thresholds);
        push_split_history(
            &mut self.view.cache_history,
            reuse,
            tone,
            split,
            self.history_limit,
        );
        // The engine's reads and writes (cache saves), each in its own lane;
        // a sample that read weights is blue, cache traffic cyan.
        let tone = if sample.disk.weights > 0 {
            Tone::Blue
        } else {
            Tone::Cyan
        };
        push_split_history(
            &mut self.view.disk_history,
            sample.disk.rate(),
            tone,
            crate::domain::Split {
                lower: sample.disk.read.unwrap_or(0),
                lower_tone: tone,
                upper_tone: tone,
                table: sample.disk.table,
            },
            self.history_limit,
        );
        if let Some(read) = sample.decode_read() {
            while self.view.decode_reads.len() >= self.history_limit.max(1) {
                self.view.decode_reads.pop_front();
            }
            self.view.decode_reads.push_back(read);
        }
        push_history_with_tone(
            &mut self.view.load_history,
            resident_memory_percent(&sample),
            sample.pressure_tone,
            self.history_limit,
        );
        self.view
            .composition_history
            .push_back(crate::memory_composition::segments(&sample));
        while self.view.composition_history.len() > self.history_limit {
            self.view.composition_history.pop_front();
        }
        self.view.footprint_history.push_back(
            sample
                .process_memory
                .as_ref()
                .map(|reading| reading.footprint),
        );
        while self.view.footprint_history.len() > self.history_limit {
            self.view.footprint_history.pop_front();
        }
        // What the GPU holds: its own memory in use where the cards have
        // any, else its part of RAM where the OS counts that.
        self.view
            .gpu_memory_history
            .push_back(match sample.gpu_memory() {
                crate::gpu::Memory::Dedicated { used, .. } => Some(used),
                crate::gpu::Memory::Shared => sample.gpu_in_use,
                crate::gpu::Memory::Unknown => None,
            });
        while self.view.gpu_memory_history.len() > self.history_limit {
            self.view.gpu_memory_history.pop_front();
        }
        // Captured tones follow the assessment's states, so a chart never
        // shows a severity the headline does not report.
        // The chart plots all disk paging; its grade is what counted against
        // the system (swap, and file paging while memory is tight).
        // Swap and file paging are charted apart, each with what was read
        // and what was written in lanes of their own. Swap is graded
        // always, by its own rate and nothing else; file paging only while
        // memory is tight, when it counts against the system, and is blue
        // otherwise: the file cache at work.
        let measured = sample.paging_measured();
        let swap = measured.then_some(sample.swap_in.saturating_add(sample.swap_out));
        let swap_tone = swap
            .map(|churn| swap_tone(churn, self.thresholds))
            .unwrap_or(Tone::Muted);
        self.view
            .draft_history
            .push_back(sample.llm_draft_acceptance);
        while self.view.draft_history.len() > self.history_limit {
            self.view.draft_history.pop_front();
        }
        push_split_history(
            &mut self.view.swap_history,
            swap,
            swap_tone,
            crate::domain::Split {
                lower: sample.swap_in,
                lower_tone: swap_tone,
                upper_tone: swap_tone,
                table: 0,
            },
            self.history_limit,
        );
        let files = measured.then_some(sample.page_in.saturating_add(sample.page_out));
        let file_tone = match files {
            None => Tone::Muted,
            Some(churn) if sample.memory_tight() => {
                ChartMetric::FileIo.tone(churn, self.thresholds)
            }
            Some(_) => Tone::Blue,
        };
        push_split_history(
            &mut self.view.file_history,
            files,
            file_tone,
            crate::domain::Split {
                lower: sample.page_in,
                lower_tone: file_tone,
                upper_tone: file_tone,
                table: 0,
            },
            self.history_limit,
        );
        // The lane plots all compressor traffic; its grade is heavy
        // compression: pages compressed at the warning rate for three
        // seconds or more, or a gibibyte in one spike. A second of
        // compression is a blip and keeps the lane's own colour. Pages read
        // back at that rate with none compressed are a process waking, not
        // memory running short: blue, as file reads are while memory is not
        // tight. Each bar carries how much of it was compression.
        let compression = (sample.vm_available && sample.rate_ready)
            .then_some(sample.compress.saturating_add(sample.decompress));
        let compression_tone = match compression {
            None => Tone::Muted,
            Some(_) => {
                compression_tone(sample.decompress, sample.compression_heavy, self.thresholds)
            }
        };
        // The samples of a spike drawn before it counted as heavy were part
        // of it: they take its colour once it does.
        if let Some(samples) = self.compressed.turned_heavy() {
            let exit = self.thresholds.compression_warn_exit;
            for point in self
                .view
                .compression_history
                .iter_mut()
                .rev()
                .take(samples.saturating_sub(1))
                .filter(|point| matches!(point.tone, Tone::Green | Tone::Blue))
                .filter(|point| point.split.is_some_and(|split| split.lower >= exit))
            {
                point.tone = Tone::Yellow;
                if let Some(split) = &mut point.split {
                    split.lower_tone = Tone::Yellow;
                    split.upper_tone = Tone::Yellow;
                }
            }
        }
        push_split_history(
            &mut self.view.compression_history,
            compression,
            compression_tone,
            crate::domain::Split {
                lower: sample.compress,
                lower_tone: compression_tone,
                upper_tone: compression_tone,
                table: 0,
            },
            self.history_limit,
        );
        // The paging panel's title is about the last ten seconds, by the
        // samples' own clock: a sample taken elsewhere (a recording, a test)
        // is as old as it says, not as old as when it was drawn.
        if let Some(at) = sample_time(&sample) {
            let view = &mut self.view;
            for history in [
                &mut view.swap_history,
                &mut view.file_history,
                &mut view.compression_history,
            ] {
                if let Some(point) = history.back_mut() {
                    point.observed_at = at;
                }
            }
        }
        self.view.compressed = self.compressed.view();
        push_history(
            &mut self.view.gpu_history,
            sample.gpu_util.map(u64::from),
            ChartMetric::Gpu,
            self.history_limit,
            self.thresholds,
        );
        // What the GPU draws: the Apple GPU's own power, or the cards'
        // board power summed; red where the Apple GPU's clock was held back.
        let soc = sample.soc;
        push_history_with_tone(
            &mut self.view.gpu_power_history,
            sample.gpu_power_mw(),
            if soc.and_then(|soc| soc.held_clock()).is_some() {
                Tone::Red
            } else {
                Tone::Blue
            },
            self.history_limit,
        );

        self.view
            .gpu_series
            .observe(&sample.gpus, self.history_limit);
        if sample.has_gpu_details()
            || !self.view.gpu_prompt.is_empty()
            || sample.llm_extras.kv_occupancy_ratio.is_some()
        {
            push_history_with_tone(
                &mut self.view.gpu_prompt,
                crate::gpu_workload::prompt(&sample),
                Tone::Cyan,
                self.history_limit,
            );
            push_history_with_tone(
                &mut self.view.gpu_kv,
                crate::gpu_workload::occupancy(&sample),
                Tone::Blue,
                self.history_limit,
            );
        }
        let temperature = sample.hottest_gpu_celsius();
        self.view.gpu_temperature_seen |= temperature.is_some();
        push_history_with_tone(
            &mut self.view.gpu_temperature_history,
            temperature,
            temperature
                .map(|c| self.thresholds.gpu_temp_tone(c))
                .unwrap_or(Tone::Muted),
            self.history_limit,
        );
        self.mark_unusual(&sample);
        self.record_journal_events(previous.as_ref(), &sample);
        // The request history met this poll's new requests just above. A
        // prompt counted in the poll its request appears in (a short one)
        // could not be known to open its conversation before: its bar is
        // graded again now that it can.
        if !opening && self.reading_opens(&sample) {
            let thresholds = self.thresholds;
            if let Some(point) = self
                .view
                .cache_history
                .back_mut()
                .filter(|point| point.value.is_some() && point.tone != Tone::Unusual)
            {
                let (tone, split) = cache_interval(point.value, true, thresholds);
                point.tone = tone;
                point.split = Some(split);
            }
        }
        sample.request_findings = self.view.run.request_findings.evidence();
        self.view.run.observe(&sample);
        self.view
            .run
            .limits
            .observe(&sample, &self.view.request_history);
        self.view.runtime_seen |= !sample.no_runtime();
        // Keep a common clock for rate labels and latency comparisons.
        let mut poll = crate::inference::Poll::new(&sample);
        let previous = &self.view.current;
        poll.new_runtime = previous.llm_model != sample.llm_model
            || previous.llm_provider != sample.llm_provider
            || previous.llm_pid != sample.llm_pid
            || !previous.llm_fresh();
        self.view.inference.push_back(poll);
        while self.view.inference.len() > self.history_limit {
            self.view.inference.pop_front();
        }
        self.view.current = sample;
        let sample = &self.view.current;
        // The verdict's title over time: a healthy title holds a few
        // seconds before another healthy title takes its place.
        let unheld = crate::diagnosis::assess_overview_unheld(&self.view);
        let at = sample_time(sample).unwrap_or_else(SystemTime::now);
        self.view.title_hold.observe(&unheld, sample, at);
        unheld
    }

    /// Draws a slowdown or stall where it happened: its samples take the
    /// anomaly colour on the generation chart, and what was unusual beside
    /// it on that signal's own chart. A slowdown is known at its third slow
    /// sample, so the two samples before that are marked then.
    /// Whether the prompts this poll's KV cache bar is of all open their
    /// conversations, as far as the request history knows them.
    fn reading_opens(&self, sample: &Sample) -> bool {
        let reading = self.reading_stretch.readers(&sample.llm_requests);
        !reading.is_empty()
            && reading
                .iter()
                .all(|request| self.view.request_history.opens_conversation(request))
    }

    pub(crate) fn mark_unusual(&mut self, sample: &Sample) {
        let insight = &sample.correlation;
        // Colour means impact: nothing is painted while the model keeps
        // its speed, however unusual a reading is; nor while it is shared,
        // which is expected.
        if !insight.is_material_drop() || insight.is_sharing() {
            return;
        }
        let span = insight.marked_samples();
        let mut charts: Vec<Chart> = insight
            .unusual
            .iter()
            .filter_map(|cause| crate::drop_marks::chart_of(*cause))
            .chain(crate::drop_marks::linked(insight))
            .collect();
        // Paging counts file paging while memory is tight: then both of
        // its panels show the traffic behind the slowdown.
        if charts.contains(&Chart::Paging) && sample.memory_tight() {
            charts.push(Chart::FileIo);
        }
        // A slowdown put on the GPU marks its power too, so a drop in watts
        // lines up with the slow samples.
        if charts.contains(&Chart::Gpu) && !charts.contains(&Chart::GpuPower) {
            charts.push(Chart::GpuPower);
        }
        if insight.slow {
            charts.push(match insight.phase {
                crate::domain::Phase::Generation => Chart::Generation,
                crate::domain::Phase::Prefill => Chart::Prefill,
            });
        }
        for chart in charts {
            let history = match chart {
                Chart::Generation => &mut self.view.generation_history,
                Chart::Prefill => &mut self.view.prefill_history,
                Chart::Cache => &mut self.view.cache_history,
                Chart::RuntimeDisk => &mut self.view.disk_history,
                Chart::GpuPower => &mut self.view.gpu_power_history,
                Chart::Memory => &mut self.view.load_history,
                Chart::Paging => &mut self.view.swap_history,
                Chart::FileIo => &mut self.view.file_history,
                Chart::Compression => &mut self.view.compression_history,
                Chart::Gpu => &mut self.view.gpu_history,
                // Drawn per request, not per sample: the panel is tagged.
                Chart::Prompt
                | Chart::Queue
                | Chart::Latency
                | Chart::GpuMemory
                | Chart::Service => continue,
            };
            for point in history
                .iter_mut()
                .rev()
                .take(span)
                .filter(|point| point.value.is_some())
                // A power sample whose clock was held keeps its red.
                .filter(|point| chart != Chart::GpuPower || point.tone != Tone::Red)
            {
                if matches!(chart, Chart::Generation | Chart::Prefill) {
                    point.slowdown.get_or_insert(insight.cause);
                }
                point.tone = Tone::Unusual;
                if let Some(split) = &mut point.split {
                    split.lower_tone = Tone::Unusual;
                    split.upper_tone = Tone::Unusual;
                }
            }
        }
    }

    pub(crate) fn view(&self) -> CollectorView {
        self.view.clone()
    }

    /// One log line when a runtime's connection or its failing probes
    /// change, for every runtime: the log then says why readings are missing.
    fn log_runtime_change(&mut self, report: &crate::runtime_diagnostics::RuntimeReport) {
        let failures: Vec<String> = report
            .probes
            .iter()
            .filter_map(|probe| {
                probe
                    .issue
                    .as_ref()
                    .map(|issue| format!("{}={issue}", probe.path))
            })
            .collect();
        let state = format!(
            "provider={} endpoint={} connected={} {}",
            log_field(report.provider.as_deref().unwrap_or("none")),
            log_field(&report.endpoint),
            report.connected,
            log_field(&failures.join(";"))
        );
        if self.runtime_logged.as_deref() != Some(state.as_str()) {
            if report.attempted_at.is_some() {
                diagnostics_log("INFO", "runtime_poll", &state);
            }
            self.runtime_logged = Some(state);
        }
    }

    /// A prefill that ended since the last sample, charted at its own
    /// speed: the tokens it computed over the time the polls saw it read.
    /// A runtime that restores most of a prompt from its cache finishes the
    /// rest within a poll or two, too soon to publish a live rate (oMLX's
    /// stays at its zero sentinel until two chunks are done), so without
    /// this the prefill chart of a well-cached run stays empty.
    pub(crate) fn chart_finished_prefills(&mut self, previous: Option<&Sample>, sample: &Sample) {
        for request in &sample.llm_requests {
            if let Some(done) = request.prefilled {
                if !self.prefill_starts.iter().any(|(id, _)| *id == request.id) {
                    self.prefill_starts.push((request.id.clone(), done));
                }
            }
        }
        let Some(previous) = previous else {
            return;
        };
        let (mut tokens, mut seconds) = (0_u64, 0.0_f64);
        for request in previous
            .llm_requests
            .iter()
            .filter(|r| r.prefilled.is_some())
        {
            let now = sample
                .llm_requests
                .iter()
                .find(|now| crate::request_history::same_request(now, request));
            if now.is_some_and(|now| now.prefilled.is_some()) {
                continue;
            }
            let Some(at) = self
                .prefill_starts
                .iter()
                .position(|(id, _)| *id == request.id)
            else {
                continue;
            };
            let (_, start) = self.prefill_starts.remove(at);
            let Some(timing) = self.view.request_history.timing(now.unwrap_or(request)) else {
                continue;
            };
            let computed = request.prompt.saturating_sub(start);
            // The whole prompt phase, as before the phase told waiting from
            // reading: a prompt whose count sat at zero and then jumped
            // would otherwise chart at tens of thousands of tokens a second.
            let phase = timing.prefill + timing.stalled;
            if computed > 0 && phase > 0.0 {
                // Overlapping prefills share the machine: their tokens over
                // the longest of their times.
                tokens = tokens.saturating_add(computed);
                seconds = seconds.max(phase);
            }
        }
        // Requests that vanished unseen leave no start behind.
        self.prefill_starts
            .retain(|(id, _)| sample.llm_requests.iter().any(|request| request.id == *id));
        // A live rate this sample is charted already.
        if tokens == 0 || sample.llm_prefill_tps_live {
            return;
        }
        if let Some(point) = self
            .view
            .prefill_history
            .back_mut()
            .filter(|point| point.value.is_none())
        {
            point.value = Some((tokens as f64 / seconds * 10.0).round() as u64);
            point.tone = Tone::Blue;
        }
    }

    pub(crate) fn record_journal_events(&mut self, previous: Option<&Sample>, sample: &Sample) {
        let mut events = Vec::new();
        // Finished requests that do not stand out: the full Journal keeps
        // their rows, the Overview's recent Journal leaves them out.
        let mut ordinary: Vec<String> = Vec::new();
        // The conversation each finished request's row is about, by its summary.
        let mut done_conversations: Vec<(String, String)> = Vec::new();
        // A request row's numbers, by its summary, for the bars a wide
        // Journal draws.
        let mut marks: Vec<(String, crate::domain::RequestMarks)> = Vec::new();
        let mut add = |state: &str, summary: String, tone: Tone| {
            events.push((state.to_string(), summary, tone));
        };

        self.view.request_history.observe_sample(previous, sample);
        self.chart_finished_prefills(previous, sample);
        self.view
            .operator_history
            .observe(sample, self.history_limit);
        let names = &self.view.request_history;
        self.view
            .operator_history
            .name_requests(|id| names.name_of_id(id));
        // The conversations' timelines run to this sample's moment.
        let now = sample.llm_observed_at.unwrap_or_else(SystemTime::now);
        let in_server = |usage: &crate::domain::RequestUsage| {
            sample.llm_fresh()
                && sample.llm_requests.iter().any(|request| {
                    !request.completed && request_history::same_request(request, usage)
                })
        };
        let stretches = names.stretches(now, in_server);
        self.view.operator_history.mark_conversations(
            |id| names.conversation_of_id(id),
            &names.conversations,
            stretches,
            now,
        );
        // What requests lost before their first tokens: cache misses, model
        // loads, overlap that bought nothing, a full KV cache. Told after
        // the requests' own rows; none of it colours anything.
        let view = &mut self.view;
        let found = view
            .run
            .request_findings
            .observe(previous, sample, &view.request_history);
        // What the runtime's totals settled for a request whose prefill no
        // poll saw: prompt load's bar for it is cached and computed again.
        for entry in view.request_history.entries.iter_mut().rev().take(8) {
            if entry.usage.cached.is_none() {
                entry.usage.cached = view.run.request_findings.cached(&entry.usage);
            }
        }
        // A request the runtime lists gets one row, when it finishes (DONE,
        // below): prompt load shows it while it runs. One known only from
        // the usage recorder arrives finished, and its row is this one.
        //
        // A runtime that reports a request once more as it finishes (Splash
        // does) had it listed while it ran: the DONE row is that request's,
        // and a PROMPT row as well would tell it twice, under the runtime's
        // id. The row names the request as every panel does (`#N`, `A·N`).
        let listed_running = |request: &crate::domain::RequestUsage| {
            previous.is_some_and(|previous| {
                previous.llm_requests.iter().any(|earlier| {
                    !earlier.completed
                        && !earlier.queued
                        && request_history::same_request(earlier, request)
                })
            })
        };
        for request in sample.llm_requests.iter().filter(|r| r.completed) {
            if let Some(summary) = providers::new_request_summary(&mut self.seen_requests, request)
            {
                // Remember the completion even when DONE below owns its row.
                // The proxy retains this record for many more polls.
                if listed_running(request) {
                    continue;
                }
                let history = &self.view.request_history;
                let summary = match history.entry_for(request) {
                    Some(entry) => {
                        let name = history.entry_name(entry);
                        let summary = summary.replacen(&request.id, &name, 1);
                        if request.prompt > 0 {
                            marks.push((
                                summary.clone(),
                                crate::domain::RequestMarks {
                                    name,
                                    prompt: request.prompt,
                                    cached: request.cached.map(|cached| cached.min(request.prompt)),
                                    tail: request.journal_tail().join(" · "),
                                    timing: None,
                                },
                            ));
                        }
                        summary
                    }
                    None => summary,
                };
                add("PROMPT", summary, Tone::Cyan);
            }
        }

        // A stretch of tight memory is one story: a `MEMORY` row when it
        // begins and one when it is over. The rows it would otherwise write
        // one by one stay out of the preview while it lasts.
        let heavy_spike = self.compressed.heavy_spike().and_then(|(started, bytes)| {
            Some((
                SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(started))?,
                bytes,
            ))
        });
        let memory_row = self.memory.observe(
            sample,
            sample_time(sample).unwrap_or_else(SystemTime::now),
            self.thresholds,
            heavy_spike,
        );
        let in_memory_episode = self.memory.active() || memory_row.is_some();
        let mut memory_row = memory_row;

        let previous_gpu_band = self.gpu_band;
        // Saturation that begins with GPU BUSY goes on that row, not its own.
        let mut saturated_with_busy = false;
        let gpu_transition =
            gpu_journal_transition(&mut self.gpu_band, sample.gpu_util, self.thresholds);
        // The states the Journal follows are watched for flip-flops, whether
        // or not a change gets a row: the tracks that turned in this sample,
        // and those whose own row stays out of the preview.
        let turn_at = sample_time(sample).unwrap_or_else(SystemTime::now);
        let mut turned: Vec<&'static str> = Vec::new();
        let mut flip_flops: Vec<&'static str> = Vec::new();
        let mut follow = |turns: &mut crate::journal_turns::Turns,
                          signals: &mut VecDeque<SignalEvent>,
                          track: &'static str,
                          from: &str,
                          to: &str| {
            turned.push(track);
            if follow_turn(turns, signals, track, from, to, turn_at) {
                flip_flops.push(track);
            }
        };
        if gpu_transition.is_some() {
            follow(
                &mut self.journal_turns,
                &mut self.view.signals,
                crate::journal_turns::GPU,
                gpu_band_name(previous_gpu_band),
                gpu_band_name(self.gpu_band),
            );
        }
        // A server that went away and came back is online again.
        if sample.llm_provider == "none" || sample.llm_source == TelemetrySource::None {
            self.telemetry_online = None;
        }
        if let Some(previous) = previous {
            // A runtime that lists its requests journals each one (PROMPT,
            // DONE); the GPU going busy and idle around them is their own
            // load, not news. Conditions worth inspecting still get a row.
            let serving = !sample.llm_requests.is_empty() || !previous.llm_requests.is_empty();
            let routine = |impact: &str| matches!(impact, "GPU BUSY" | "LLM READY" | "IDLE");
            // A state told within the last few samples is not told again.
            self.journal_impact.tick();
            self.journal_paging.tick();
            // A compressor spike is one row, written when it ends, with what
            // it moved (below): not a row when it starts and another, for
            // the state it returns to, when it stops.
            let compression = |impact: &str| impact == "COMPRESSION ACTIVE";
            let spike_edge = compression(&sample.impact)
                || (compression(&previous.impact) && routine(&sample.impact));
            let impact_changed = previous.impact != sample.impact
                && sample.impact != "SAMPLING"
                && !(serving && routine(&previous.impact) && routine(&sample.impact))
                && !spike_edge
                && self.journal_impact.tell(&sample.impact);
            if previous.impact != sample.impact && sample.impact != "SAMPLING" {
                follow(
                    &mut self.journal_turns,
                    &mut self.view.signals,
                    crate::journal_turns::HOST,
                    &previous.impact,
                    &sample.impact,
                );
            }
            if impact_changed {
                add(&sample.impact, signal_summary(sample), sample.impact_tone);
            }

            if (previous.llm_provider != sample.llm_provider
                || previous.llm_model != sample.llm_model)
                && sample.llm_provider != "none"
                && sample.llm_model != "not detected"
            {
                add(
                    "LLM",
                    format!(
                        "detected {} · {}",
                        sample.llm_provider,
                        llm_model_label(sample, 42)
                    ),
                    Tone::Cyan,
                );
            }

            // Idle, prefilling, generating: a listed request's own rows say it.
            let working = |status: &str| {
                matches!(
                    status,
                    "idle"
                        | "active"
                        | "generating"
                        | "prefilling"
                        | "processing"
                        | "waiting"
                        | "untracked"
                )
            };
            if previous.llm_status != sample.llm_status
                && !(serving && working(&previous.llm_status) && working(&sample.llm_status))
            {
                follow(
                    &mut self.journal_turns,
                    &mut self.view.signals,
                    crate::journal_turns::STATUS,
                    &previous.llm_status,
                    &sample.llm_status,
                );
                add(
                    "LLM",
                    format!(
                        "status {} → {} · {}",
                        previous.llm_status, sample.llm_status, sample.llm_provider
                    ),
                    Tone::Cyan,
                );
            }

            if previous.llm_source != sample.llm_source {
                add(
                    "LLM",
                    format!(
                        "telemetry source · {} → {}",
                        previous.llm_source.label(),
                        sample.llm_source.label()
                    ),
                    if sample.llm_source == TelemetrySource::Live {
                        Tone::Green
                    } else {
                        Tone::Yellow
                    },
                );
            }

            let previous_active = previous.llm_active_requests.unwrap_or(0);
            let active = sample.llm_active_requests.unwrap_or(0);
            // A runtime that lists its requests gets a PROMPT row for each,
            // with its size, so a bare "request started" would repeat it.
            let lists_requests = !sample.llm_requests.is_empty();
            // A final usage record settles a live request immediately.
            // If the runtime only drops it from the list, use the last sighting.
            for done in previous.llm_requests.iter().filter_map(|request| {
                if request.queued || request.completed {
                    return None;
                }
                match sample
                    .llm_requests
                    .iter()
                    .find(|now| request_history::same_request(now, request))
                {
                    Some(now) => now.completed.then_some(now),
                    None => Some(request),
                }
            }) {
                let history = &self.view.request_history;
                let timing = history.timing(done);
                let summary = done_summary(done, &history.name(done), timing);
                if done.prompt > 0 {
                    marks.push((
                        summary.clone(),
                        crate::domain::RequestMarks {
                            name: history.name(done),
                            prompt: done.prompt,
                            cached: done.cached.filter(|cached| *cached <= done.prompt),
                            tail: done_tail(done),
                            timing,
                        },
                    ));
                }
                if !stands_out(
                    done,
                    timing,
                    &history.conversation_totals(&sample.llm_requests, done),
                    &history.conversation_waits(&sample.llm_requests, done),
                    sample.correlation.is_material_drop(),
                ) {
                    ordinary.push(summary.clone());
                }
                if let Some(letter) = history.conversation_letter(done) {
                    done_conversations.push((summary.clone(), letter));
                }
                add("DONE", summary, Tone::Cyan);
            }
            for (state, summary) in found {
                add(state, summary, Tone::Cyan);
            }
            let lists_requests = lists_requests || !previous.llm_requests.is_empty();
            if (previous_active == 0) != (active == 0) && !lists_requests {
                add(
                    "LLM",
                    if active == 0 {
                        "request completed · serving is idle".into()
                    } else {
                        format!("request started · {active} active")
                    },
                    Tone::Cyan,
                );
            }

            // Requests waiting ten seconds or more for a first token: one
            // row when it starts, one when it has been over for half a
            // minute. Conversations sharing a model wait request after request;
            // that is one story, not a row each.
            let waits = crate::diagnosis::first_token_waits(sample, &self.view.request_history);
            let at = sample.llm_observed_at.unwrap_or_else(SystemTime::now);
            let longest = waits.first().map_or(0.0, |wait| wait.seconds);
            match &mut self.first_token_wait {
                None if !waits.is_empty() => {
                    add(
                        "FIRST TOKEN",
                        format!(
                            "{} waiting · longest {}",
                            if waits.len() == 1 {
                                "1 request".to_owned()
                            } else {
                                format!("{} requests", waits.len())
                            },
                            waits.first().map_or_else(
                                || crate::formatting::duration_label(longest),
                                crate::diagnosis::Waiting::label
                            )
                        ),
                        Tone::Yellow,
                    );
                    self.first_token_wait = Some(WaitEpisode {
                        began: at,
                        last: at,
                        worst: longest,
                    });
                }
                Some(episode) if !waits.is_empty() => {
                    episode.last = at;
                    episode.worst = episode.worst.max(longest);
                }
                Some(episode)
                    if at
                        .duration_since(episode.last)
                        .is_ok_and(|quiet| quiet >= WAITS_OVER) =>
                {
                    let lasted = episode
                        .last
                        .duration_since(episode.began)
                        .map_or(0.0, |lasted| lasted.as_secs_f64());
                    add(
                        "FIRST TOKEN",
                        format!(
                            "waits over after {} · worst {}",
                            crate::formatting::duration_label(lasted),
                            crate::formatting::duration_label(episode.worst)
                        ),
                        Tone::Green,
                    );
                    self.first_token_wait = None;
                }
                _ => {}
            }

            let previous_waiting = previous.llm_waiting_requests.unwrap_or(0);
            let waiting = sample.llm_waiting_requests.unwrap_or(0);
            if (previous_waiting == 0) != (waiting == 0) {
                add(
                    "QUEUE",
                    if waiting == 0 {
                        "queue cleared".into()
                    } else {
                        format!("{waiting} request(s) waiting")
                    },
                    if waiting == 0 {
                        Tone::Green
                    } else {
                        Tone::Yellow
                    },
                );
            }

            // An idle server can report its rate only on some polls, so
            // "online" is news once per provider and source.
            let telemetry_key = (sample.llm_provider.clone(), sample.llm_source);
            if previous.llm_generation_tps.is_none()
                && sample.llm_generation_tps.is_some()
                && self.telemetry_online.as_ref() != Some(&telemetry_key)
            {
                self.telemetry_online = Some(telemetry_key);
                add(
                    "LLM",
                    format!(
                        "{} telemetry online · {} · {}",
                        sample.llm_source.label(),
                        llm_generation_rate_label(sample),
                        llm_prefill_rate_label(sample)
                    ),
                    Tone::Green,
                );
            }

            // One row when a slowdown or stall begins, saying what changed
            // and what to check; one when a stall ends, with how long it was.
            if sample.correlation.is_material_drop()
                && previous.correlation.event_key != sample.correlation.event_key
                && !sample.correlation.repeat
            {
                let insight = &sample.correlation;
                let (state, what) = if insight.cause == CorrelationCause::Stall {
                    ("STALL", insight.lead.clone())
                } else if insight.lead.is_empty() {
                    (
                        "SLOWDOWN",
                        format!("{} · usual → slow median", insight.rate_label()),
                    )
                } else {
                    (
                        "SLOWDOWN",
                        format!("{} · {}", insight.rate_label(), insight.lead),
                    )
                };
                let next = crate::diagnosis::slowdown_next_step(sample);
                // A stall that comes back within the same-story window is the
                // same stall: one STALL row, and no RESUMED rows in between.
                let at = sample
                    .llm_observed_at
                    .unwrap_or_else(std::time::SystemTime::now);
                let same_stall = state == "STALL"
                    && self.last_stall_row.is_some_and(|last| {
                        at.duration_since(last).is_ok_and(|gap| {
                            gap.as_secs_f64() < crate::analysis::SAME_STORY_SECONDS
                        })
                    });
                if state == "STALL" {
                    self.last_stall_row = Some(at);
                    self.stall_row_skipped = same_stall;
                }
                if !same_stall {
                    add(
                        state,
                        if next.is_empty() {
                            what
                        } else {
                            format!("{what} → {next}")
                        },
                        insight.tone(),
                    );
                }
            }
            // The end of a stall that was folded into the last one is not news.
            let quiet_stall = self.stall_row_skipped;
            if let Some(stalled) = previous
                .correlation
                .stall_seconds
                .filter(|_| sample.correlation.stall_seconds.is_none() && !quiet_stall)
            {
                if let Some(summary) = stall_recovery(previous, sample, stalled) {
                    self.view.stall_recovery = sample_time(sample).map(|at| StallRecovery {
                        at,
                        time: sample.updated.clone(),
                        provider: sample.llm_provider.clone(),
                        model: sample.llm_model.clone(),
                        summary: summary.clone(),
                    });
                    add("RESUMED", summary, Tone::Green);
                } else {
                    add(
                        "ENDED",
                        format!("Stall ended after {stalled:.0}s · recovery unconfirmed"),
                        Tone::Muted,
                    );
                }
            }

            // One row when a slowdown ends: how long it lasted and how deep
            // it went, or that the slower speed is now the request's own.
            if let Some(end) = sample.correlation.ended {
                if end.finished {
                    add(
                        "ENDED",
                        format!(
                            "{} finished while slow after {:.0}s · low {:.1} tok/s, usual {:.1}",
                            sample.correlation.phase.word(),
                            end.seconds,
                            end.low,
                            end.reference
                        ),
                        Tone::Muted,
                    );
                } else if end.settled {
                    add(
                        "SETTLED",
                        format!(
                            "holding {:.1} tok/s for {:.0}s, down from {:.1} · nothing else unusual; now the usual speed",
                            end.rate, end.seconds, end.reference
                        ),
                        Tone::Muted,
                    );
                } else {
                    add(
                        "RECOVERED",
                        format!(
                            "{} back to {:.1} tok/s after {:.0}s · low {:.1} tok/s",
                            sample.correlation.phase.word(),
                            end.rate,
                            end.seconds,
                            end.low
                        ),
                        Tone::Green,
                    );
                }
            }

            // The episode's own row first: the rows after it, in the full
            // Journal, are its details.
            if let Some(row) = memory_row.take() {
                add("MEMORY", row.summary, row.tone);
            }
            if previous.pressure != sample.pressure && !sample.pressure.is_empty() {
                add(
                    "PRESSURE",
                    format!("memory state {}", pressure_state_label(sample)),
                    sample.pressure_tone,
                );
            }

            let previous_paging = previous.paging_churn() > 0;
            let paging = sample.paging_churn() > 0;
            if previous_paging != paging {
                let state = |on| {
                    if on {
                        crate::journal_turns::PAGING_ON
                    } else {
                        crate::journal_turns::PAGING_OFF
                    }
                };
                follow(
                    &mut self.journal_turns,
                    &mut self.view.signals,
                    crate::journal_turns::PAGING,
                    state(previous_paging),
                    state(paging),
                );
            }
            if previous_paging != paging
                && self
                    .journal_paging
                    .tell(if paging { "paging" } else { "none" })
            {
                // Same band as the paging chart: traffic below the warning
                // rate is light paging, not a condition worth inspecting.
                let churn = sample.paging_churn();
                let tone = ChartMetric::Swap.tone(churn, self.thresholds);
                add(
                    "PAGING",
                    if paging {
                        format!(
                            "{} · in {} · out {}",
                            if tone == Tone::Green {
                                "light"
                            } else {
                                "active"
                            },
                            rate(sample.paging_in()),
                            rate(sample.paging_out())
                        )
                    } else {
                        "cleared · no current paging traffic".into()
                    },
                    if paging { tone } else { Tone::Green },
                );
            }

            // A GPU BUSY row in this sample already gives the load; a band
            // change in a later sample, such as saturation, still gets a row.
            let gpu_busy_reported =
                impact_changed && (previous.impact == "GPU BUSY" || sample.impact == "GPU BUSY");
            saturated_with_busy = gpu_busy_reported
                && previous_gpu_band
                    .zip(self.gpu_band)
                    .is_some_and(|(before, now)| now.saturated && !before.saturated);
            if let Some((summary, tone)) = gpu_transition.filter(|_| !gpu_busy_reported && !serving)
            {
                add("GPU", summary, tone);
            }

            // Heat that begins, changes or ends; not a reading that merely
            // went missing and came back.
            if previous.thermal != sample.thermal
                && sample.thermal != "unavailable"
                && !sample.thermal.ends_with("°C measured")
                && (sample.thermal_news() || previous.thermal_news())
            {
                add(
                    "THERMAL",
                    sample.thermal.clone(),
                    if sample.thermal_news() {
                        Tone::Yellow
                    } else {
                        Tone::Green
                    },
                );
            }
        } else {
            add(
                "SYSTEM",
                format!(
                    "journal started · {} · pressure {}",
                    sample.memory_use_label(),
                    pressure_state_label(sample)
                ),
                Tone::Cyan,
            );
            // A config that did not parse is ignored; say so once, where
            // the run starts.
            if let Some(reason) = self.config_ignored.clone() {
                add(
                    "SYSTEM",
                    format!(
                        "config.json ignored: {} · open Settings (5)",
                        compact_label(&reason, 60)
                    ),
                    Tone::Yellow,
                );
            }
            if sample.llm_provider != "none" && sample.llm_model != "not detected" {
                add(
                    "LLM",
                    format!(
                        "detected {} · {}",
                        sample.llm_provider,
                        llm_model_label(sample, 42)
                    ),
                    Tone::Cyan,
                );
            }
            // A run that starts while memory is already short says so
            // after it has said it started.
            if let Some(row) = memory_row.take() {
                add("MEMORY", row.summary, row.tone);
            }
        }

        // A compressor spike that ended with this sample: how much it moved,
        // for how long, and the processes whose memory it was.
        if let Some(spike) = self.compressed.ended.take() {
            if spike.kind == crate::compressed_memory::Kind::Compression {
                self.memory.spike(spike.who());
            }
            add("COMPRESSION", spike.journal(), spike.tone());
        }

        for (state, mut summary, tone) in events {
            if saturated_with_busy && state == "GPU BUSY" {
                summary.push_str(" · saturated");
            }
            if !journal_records(&self.journal, &state, sample.pressure == "RED") {
                continue;
            }
            let kind = EventKind::from_state(&state);
            let mut preview = !(state == "DONE" && ordinary.contains(&summary));
            let conversation = (state == "DONE")
                .then(|| {
                    done_conversations
                        .iter()
                        .find(|(row, _)| *row == summary)
                        .map(|(_, letter)| letter.clone())
                })
                .flatten();
            let request = matches!(state.as_str(), "DONE" | "PROMPT")
                .then(|| {
                    marks
                        .iter()
                        .find(|(row, _)| *row == summary)
                        .map(|(_, marks)| marks.clone())
                })
                .flatten();
            let recorded_at = crate::simulation::now();
            // A state that went back to the one it left within half a
            // minute was flip-flopping: its rows are not news for the
            // preview. A row in red is, however brief.
            if let Some(track) =
                flip_flop_key(&state, &summary).filter(|track| turned.contains(track))
            {
                if flip_flops.contains(&track) && tone != Tone::Red {
                    preview = false;
                }
                self.journal_turns.told(track, recorded_at);
            }
            // Inside a memory episode its own row tells the story: the
            // pressure, paging and compression rows, and the host states it
            // passes through, are kept for the full Journal only.
            if in_memory_episode
                && crate::memory_episode::belongs(
                    &state,
                    tone,
                    previous.is_some_and(|previous| {
                        crate::memory_episode::memory_state(&previous.impact)
                    }),
                )
            {
                preview = false;
                self.memory.hide(recorded_at);
            }
            self.view.signals.push_back(SignalEvent {
                time: sample.updated.clone(),
                recorded_at,
                kind,
                state,
                summary,
                tone,
                preview,
                conversation,
                request,
            });
        }
        // A state that flip-flopping ended in and that has held since is
        // told after all, unless the newest row showing already says so.
        for stuck in self.journal_turns.held(turn_at) {
            let on_track = |event: &SignalEvent| {
                flip_flop_key(&event.state, &event.summary) == Some(stuck.track)
            };
            let tells = |event: &SignalEvent| {
                crate::journal_turns::tells(stuck.track, &event.state, &event.summary, &stuck.state)
            };
            let signals = &mut self.view.signals;
            if signals
                .iter()
                .rev()
                .find(|event| event.preview && on_track(event))
                .is_some_and(tells)
            {
                continue;
            }
            let told = signals
                .iter()
                .rposition(|event| on_track(event) && Some(event.recorded_at) == stuck.row)
                .or_else(|| {
                    signals
                        .iter()
                        .rposition(|event| on_track(event) && tells(event))
                });
            if let Some(event) = told
                .and_then(|index| signals.get_mut(index))
                // A memory episode's rows stay out: its own row told it.
                .filter(|event| !self.memory.hidden(event.recorded_at))
            {
                event.preview = true;
            }
        }
        let journal_limit = self.history_limit.clamp(40, 240);
        while self.view.signals.len() > journal_limit {
            self.view.signals.pop_front();
        }
    }

    /// Start the run over: everything drawn and learned goes; the
    /// machine, the runtime client and the settings stay.
    pub(crate) fn reset(&mut self) {
        self.windows_working_set = None;
        self.view = CollectorView {
            gpu_temperature_seen: self.view.gpu_temperature_seen,
            platform: self.platform,
            ..CollectorView::default()
        };
        self.previous = None;
        self.cached_at_start = None;
        self.rate_identity = None;
        self.journal_impact = Held::default();
        self.journal_paging = Held::default();
        self.journal_turns = crate::journal_turns::Turns::default();
        self.last_stall_row = None;
        self.stall_row_skipped = false;
        self.first_token_wait = None;
        self.memory = crate::memory_episode::Episodes::default();
        self.previous_llm_cache = None;
        self.reading_stretch = ReadingStretch::default();
        self.gpu_band = None;
        self.telemetry_online = None;
        self.compressed.reset();
        self.seen_requests.clear();
        self.correlation.reset();
    }
}

/// oMLX serving through Splash: oMLX's own MLX runtime does not hold the model,
/// so only the device facts MLX reports are kept. Requests oMLX's benchmark
/// sends straight to Splash never reach oMLX's request counts, so a busy GPU
/// with nothing tracked is "untracked", not idle.
pub(crate) fn apply_hosted_splash(sample: &mut Sample, thresholds: Thresholds) {
    if sample.llm_provider != "oMLX" {
        return;
    }
    sample.llm_engine = Some("Splash".into());
    sample.mlx = MlxTelemetry {
        device_name: sample.mlx.device_name.take(),
        architecture: sample.mlx.architecture.take(),
        memory_size: sample.mlx.memory_size,
        recommended_working_set: sample.mlx.recommended_working_set,
        max_buffer_size: sample.mlx.max_buffer_size,
        resource_limit: sample.mlx.resource_limit,
        ..MlxTelemetry::default()
    };
    if matches!(sample.llm_status.as_str(), "idle" | "healthy" | "ready")
        && sample.llm_active_requests.unwrap_or(0) == 0
        && sample.llm_waiting_requests.unwrap_or(0) == 0
        && sample
            .gpu_util
            .is_some_and(|load| u64::from(load) >= thresholds.gpu_warn_load)
    {
        sample.llm_status = "untracked".into();
    }
}

/// Apple Silicon's GPU counter reads 0% in about a third of the samples of a
/// model decoding at full speed: on one Mac Studio, 509 of 1,498, at the
/// same speed as the samples reading 92–100%. A GPU that generates is not
/// idle, so while generation runs on unified memory a 0% reading is not
/// taken: the last real one stands, or none. Charted, it would flicker;
/// judged, it named an idle GPU as the reason for slowdowns it had no part in.
pub(crate) fn steady_gpu_reading(sample: &mut Sample, previous: Option<&Sample>) {
    let generating = sample.llm_generation_tps_live
        && sample
            .llm_generation_tps
            .is_some_and(|speed| speed.is_finite() && speed > 0.0);
    if generating && !sample.has_discrete_gpus() && sample.gpu_util == Some(0) {
        sample.gpu_util = previous
            .and_then(|previous| previous.gpu_util)
            .filter(|load| *load > 0);
    }
}

/// Return a live request rate for a chart. Rates from the runtime's totals and
/// completion-log values are deliberately excluded because they are not
/// measurements of the current sample.
/// The runtime and model a sample's rate belongs to, when it has a rate. From
/// a live API only a live rate counts: an idle runtime keeps its last rate,
/// which says nothing about the model now named.
pub(crate) fn rate_identity(sample: &Sample) -> Option<(String, String)> {
    let live_api = sample.llm_source == TelemetrySource::Live;
    let generation =
        sample.llm_generation_tps.is_some() && (!live_api || sample.llm_generation_tps_live);
    let prefill = sample.llm_prefill_tps.is_some() && (!live_api || sample.llm_prefill_tps_live);
    (generation || prefill).then(|| (sample.llm_provider.clone(), sample.llm_model.clone()))
}

pub(crate) fn chart_rate_value(sample: &Sample, metric: ChartMetric) -> Option<u64> {
    let (value, live) = match metric {
        ChartMetric::Generation => (sample.llm_generation_tps, sample.llm_generation_tps_live),
        ChartMetric::Prefill => (sample.llm_prefill_tps, sample.llm_prefill_tps_live),
        _ => return None,
    };
    if !live {
        return None;
    }
    value
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| (value * 10.0).round() as u64)
}

/// The runtime's storage traffic since the previous sample, from the OS, and
/// its SSD-cache block counts, from the runtime. Counters that went backwards
/// (a restart) read as no activity.
pub(crate) fn disk_activity(
    reading: Option<&process_memory::Reading>,
    previous_reading: Option<&process_memory::Reading>,
    ssd: Option<SsdCache>,
    previous_ssd: Option<SsdCache>,
) -> DiskActivity {
    let rates = reading.and_then(|reading| process_memory::disk_rates(reading, previous_reading));
    let (loads, saves, evictions) = match ssd.zip(previous_ssd) {
        Some((now, then)) => (
            now.loads.saturating_sub(then.loads),
            now.saves.saturating_sub(then.saves),
            now.evictions.saturating_sub(then.evictions),
        ),
        None => (0, 0, 0),
    };
    DiskActivity {
        read: rates.map(|(read, _)| read),
        write: rates.map(|(_, write)| write),
        loads,
        saves,
        evictions,
        weights: 0,
        table: 0,
        table_unmoved_ms: 0,
    }
}

/// The GGUF the polled llama.cpp server serves: the absolute path its
/// `/props` gives; a relative one when a single local server's `-m` file
/// has its name; with no path, the file of the only local server that
/// names one. Another server's (an embedding model's beside it) never.
pub(crate) fn llama_weights_file(said: Option<PathBuf>, commands: &[&str]) -> Option<PathBuf> {
    if said.as_ref().is_some_and(|path| path.is_absolute()) {
        return said;
    }
    let mut files: Vec<PathBuf> = commands
        .iter()
        .filter_map(|command| crate::model_variant::model_file(command))
        .filter(|file| {
            said.as_ref()
                .is_none_or(|said| said.file_name() == file.file_name())
        })
        .collect();
    files.sort();
    files.dedup();
    match files.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

/// Whether the runtime decoded with no prompt being prefilled and no
/// prompt-cache block loaded: then what it read from disk was for decoding.
fn decoding_reads(sample: &Sample) -> Option<u64> {
    let disk = sample.disk;
    let decoding = sample.llm_generation_tps.is_some_and(|speed| speed > 0.0);
    let prefilling = sample.llm_prefill_tokens_expected.is_some()
        || sample
            .llm_requests
            .iter()
            .any(|request| request.prefilled.is_some() && !request.completed);
    disk.read
        .filter(|_| decoding && !prefilling && disk.loads == 0)
}

/// What the runtime read of a lookup table it streams from disk by design
/// (an Engram n-gram table, looked up a few rows a token), in bytes a
/// second. The runtime's own count of the table's reads where it keeps one;
/// otherwise, for a model known to carry such a table, all it read while
/// decoding, since its weights and the table can't be told apart and the
/// table is the one meant to be on disk. Also how long the runtime's count
/// has not moved.
pub(crate) fn table_read(sample: &Sample, previous: Option<&Sample>) -> (u64, u64) {
    let Some(engram) = sample.model.engram.as_ref() else {
        return (0, 0);
    };
    let before = previous.and_then(|previous| previous.model.engram.as_ref());
    // What the table cost the disk: the bytes the runtime asked for, or a
    // page for each row it read, whichever is more. A row is 136 bytes; the
    // SSD reads the whole page it sits on (Splash: 161k rows read as 1.8 GB).
    let counted = engram
        .read_bytes
        .zip(before.and_then(|engram| engram.read_bytes))
        .filter(|(now, then)| now >= then)
        .map(|(now, then)| {
            let rows = engram
                .reads
                .zip(before.and_then(|engram| engram.reads))
                .filter(|(now, then)| now >= then)
                .map_or(0, |(now, then)| (now - then).saturating_mul(TABLE_PAGE));
            (now - then).max(rows)
        });
    // The same window the OS's disk rates cover; a recording keeps only
    // the samples' times.
    let elapsed = previous
        .and_then(|previous| {
            let (now, then) = (
                sample.process_memory.as_ref()?,
                previous.process_memory.as_ref()?,
            );
            now.at.checked_duration_since(then.at)
        })
        .map(|elapsed| elapsed.as_secs_f64())
        .or_else(|| {
            let (now, then) = sample.ts.zip(previous?.ts)?;
            Some(now.saturating_sub(then) as f64 / 1000.0)
        })
        .filter(|seconds| *seconds > 0.0);
    let unmoved_before = previous.map_or(0, |previous| previous.disk.table_unmoved_ms);
    let elapsed_ms = elapsed.map_or(0, |seconds| (seconds * 1000.0).round() as u64);
    let (rate, unmoved_ms) = match (counted, elapsed) {
        // A count that did not move is one not polled again yet (Splash's
        // status comes every other sample): the table reads at the rate it
        // last did, or, decoding from rest, all decode read. A second in a
        // row is a count that truly stayed: what decode read was weights.
        (Some(0), _) => {
            let rate = match previous {
                _ if unmoved_before > 0 => 0,
                Some(previous) if decoding_reads(previous).is_some() => previous.disk.table,
                _ => decoding_reads(sample).unwrap_or(0),
            };
            (rate, unmoved_before.saturating_add(elapsed_ms).max(1))
        }
        // The count moved: its rows since it last did, over that time.
        (Some(bytes), Some(seconds)) => {
            let seconds = seconds + unmoved_before as f64 / 1000.0;
            ((bytes as f64 / seconds).round() as u64, 0)
        }
        // No count of its own, or one that restarted: the table is what is
        // meant to be read from disk while decoding.
        _ => (decoding_reads(sample).unwrap_or(0), 0),
    };
    // Never more than the runtime read.
    (
        sample.disk.read.map_or(rate, |read| rate.min(read)),
        unmoved_ms,
    )
}

/// The page an SSD read of one table row costs on Apple silicon.
const TABLE_PAGE: u64 = 16 * 1024;

/// Reads the runtime made while decoding, with no prompt being prefilled and
/// no prompt-cache block loaded, are its weights: an engine streaming MoE
/// experts from disk. Prompt work reads its cache; that is not counted, nor
/// is a lookup table the runtime streams by design ([`table_read`]).
pub(crate) fn weight_reads(sample: &Sample) -> u64 {
    match decoding_reads(sample) {
        Some(read) => {
            let weights = read.saturating_sub(sample.disk.table);
            if weights >= crate::analysis::DISK_ACTIVE_RATE {
                weights
            } else {
                0
            }
        }
        None => 0,
    }
}

/// A stretch in which requests waited ten seconds or more for a first
/// token, as the Journal tells it: one row when it begins, one when it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WaitEpisode {
    pub(crate) began: SystemTime,
    /// The latest sample in which a request had waited that long.
    pub(crate) last: SystemTime,
    /// The longest any request in it has waited for its first token.
    pub(crate) worst: f64,
}

/// How long no request must have waited long for the waits to be over:
/// with conversations taking turns the next one is seconds away.
pub(crate) const WAITS_OVER: std::time::Duration = std::time::Duration::from_secs(30);

/// How soon a status or GPU load must change again to count as flip-flopping.
pub(crate) const FLIP_FLOP: std::time::Duration = std::time::Duration::from_secs(30);

/// The track a row reports a change of, for rows that can flip-flop: the
/// host's state (`COMPRESSION ACTIVE`, `LLM READY`, `GPU BUSY` …), paging on
/// or off, the runtime's status (`status idle → untracked`) and the GPU's
/// load band (`GPU load saturated`, `eased`). A track that goes back to the
/// state it left within [`FLIP_FLOP`] keeps that excursion's rows out of the
/// Overview's preview; a change that holds still shows (see
/// `journal_turns`). `None` for every other row.
pub(crate) fn flip_flop_key(state: &str, summary: &str) -> Option<&'static str> {
    crate::journal_turns::track_of(state, summary)
}

/// Follows one change of a track; true when it undid the change before it
/// within [`FLIP_FLOP`], so its own row stays out of the preview. The row
/// that told the change it undid leaves the preview with it, unless that
/// row was red: an excursion told in red is news however brief, and then
/// both rows show.
fn follow_turn(
    turns: &mut crate::journal_turns::Turns,
    signals: &mut VecDeque<SignalEvent>,
    track: &'static str,
    from: &str,
    to: &str,
    at: SystemTime,
) -> bool {
    let turned = turns.turn(track, from, to, at);
    if !turned.reversal {
        return false;
    }
    let undone = turned.undone.and_then(|row| {
        signals.iter_mut().rev().find(|event| {
            event.recorded_at == row && flip_flop_key(&event.state, &event.summary) == Some(track)
        })
    });
    match undone {
        Some(event) if event.tone == Tone::Red => false,
        Some(event) => {
            event.preview = false;
            true
        }
        None => true,
    }
}

/// The GPU's load band as a state of its track.
fn gpu_band_name(band: Option<GpuBand>) -> &'static str {
    match band {
        Some(band) if band.saturated => "saturated",
        Some(band) if band.busy => "busy",
        _ => "calm",
    }
}

/// Whether a finished request belongs on the Overview's recent Journal,
/// which is for what changed: a request stands out when it ended without
/// an answer seen (or was last seen reading its prompt), waited ten seconds or
/// more for the model and at least twice what the requests before it
/// waited, took at least twice the median of the requests before it (once
/// five are known), or ended during a slowdown. Ordinary requests stay in
/// the full Journal only, so a steady stream of them cannot push the
/// changes out.
pub(crate) fn stands_out(
    done: &crate::domain::RequestUsage,
    timing: Option<crate::request_history::Timing>,
    earlier_totals: &[f64],
    earlier_waits: &[f64],
    slowdown: bool,
) -> bool {
    let no_answer = done.output.filter(|out| *out > 0).is_none();
    // Waited: ten seconds or more for the model, and at least twice what
    // the requests before it waited. Where conversations share a model most
    // requests wait; one row each would fill the preview again.
    let waited = timing.is_some_and(|timing| {
        let usual = crate::conversations::median(earlier_waits).unwrap_or(0.0);
        timing.waited() >= crate::request_history::LONG_WAIT && timing.waited() >= 2.0 * usual
    });
    let long = timing.is_some_and(|timing| {
        if earlier_totals.len() < 5 {
            return false;
        }
        crate::conversations::median(earlier_totals)
            .is_some_and(|median| median > 0.0 && timing.total() >= 2.0 * median)
    });
    done.at_token_limit() || no_answer || waited || long || slowdown
}

/// A finished request's row: what it was (its number, as every panel names
/// it, its prompt, the share the cache held and what it wrote) and, in a
/// column of its own, where its time went, so a long prompt or answer
/// stands out by place.
pub(crate) fn done_summary(
    done: &crate::domain::RequestUsage,
    name: &str,
    timing: Option<crate::request_history::Timing>,
) -> String {
    let mut what = Vec::new();
    if done.prompt > 0 {
        what.push(format!("{} prompt", compact_tokens(done.prompt)));
        if let Some(cached) = done.cached.filter(|cached| *cached <= done.prompt) {
            what.push(format!("{}% cached", cached * 100 / done.prompt));
        }
    }
    what.push(done_tail(done));
    let left = format!("{name:<5} {}", what.join(" · "));
    match timing {
        Some(timing) => format!("{left:<46}  {}", timing_label(&timing)),
        None => left,
    }
}

/// What a finished request wrote, as its row says it after the prompt.
pub(crate) fn done_tail(done: &crate::domain::RequestUsage) -> String {
    let output = match done.output.filter(|out| *out > 0) {
        Some(out) => format!("{} out", compact_tokens(out)),
        // Last seen reading its prompt: the answer may have come and gone
        // between two polls, so this says what was seen, not that it was cut off.
        None if done.prefilled.is_some() => "no answer seen".into(),
        None => "no output".into(),
    };
    let mut parts = vec![output];
    parts.extend(done.output_notes());
    parts.join(" · ")
}

/// A request's time in order: `waited 34s → prompt 2s → answer 12s`. Parts
/// it spent no time in are left out. Waited is the runtime's queue and the
/// prompt phase while no token was read.
pub(crate) fn timing_label(timing: &crate::request_history::Timing) -> String {
    let seconds = crate::formatting::phase_seconds;
    [
        ("waited", timing.waited()),
        ("prompt", timing.prefill),
        ("answer", timing.decode),
    ]
    .into_iter()
    .filter(|(_, value)| *value > 0.0)
    .map(|(name, value)| format!("{name} {}", seconds(value)))
    .collect::<Vec<_>>()
    .join(" → ")
}

/// Cached tokens since mlxtop first saw `runtime`'s total. A new runtime,
/// or one restarted with its counters back at zero, starts the count again.
pub(crate) fn watched(start: &mut Option<(String, u64)>, runtime: &str, cached: u64) -> u64 {
    match start {
        Some((seen, first)) if seen == runtime && *first <= cached => cached - *first,
        _ => {
            *start = Some((runtime.to_owned(), cached));
            0
        }
    }
}

/// Milliseconds since the Unix epoch; unknown for a clock set before it.
pub(crate) fn epoch_millis(at: SystemTime) -> Option<u64> {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
}

/// The `event=sample` log line: what the sample read and what generation
/// was doing, so a log can be replayed against it. Fields are only ever
/// added at the end, so scripts that read the earlier ones keep working;
/// a reading that was not taken is `na`.
pub(crate) fn sample_log_details(sample: &Sample, duration_ms: u128) -> String {
    let generating = crate::analysis::CorrelationObservation::from_sample(sample);
    // A reading the sample holds in words, unless it holds the word for
    // nothing read.
    let read = |value: &str, unread: &str| {
        if value.is_empty() || value == unread {
            "na".to_owned()
        } else {
            log_field(value)
        }
    };
    format!(
        "duration_ms={} status={} provider={} model={} source={} gen_live={} gen_tps={} prefill_live={} prefill_tps={} cache={} active={} waiting={} gpu={} renderer={} tiler={} ram_resident_percent={} vm_availability={} paging_in={} paging_out={} compress={} decompress={} generating={} context={} writers={} disk_read={} disk_write={} disk_weights={} ssd_loads={} ssd_saves={} pressure={} thermal={} power_mw={} draft={} ts={} gpu_mw={} gpu_mhz={} gpu_active={}",
        duration_ms,
        log_field(&sample.llm_status),
        log_field(&sample.llm_provider),
        log_field(&sample.llm_model),
        log_field(sample.llm_source.label()),
        sample.llm_generation_tps_live,
        log_optional_f64(sample.llm_generation_tps),
        sample.llm_prefill_tps_live,
        log_optional_f64(sample.llm_prefill_tps),
        log_optional_f64(sample.llm_cache_efficiency),
        log_optional_u64(sample.llm_active_requests),
        log_optional_u64(sample.llm_waiting_requests),
        log_optional_u8(sample.gpu_util),
        log_optional_u8(sample.metal.renderer_util),
        log_optional_u8(sample.metal.tiler_util),
        log_optional_u64(resident_memory_percent(sample)),
        log_optional_u8(sample.availability),
        sample.swap_in,
        sample.swap_out,
        sample.compress,
        sample.decompress,
        generating.generating,
        log_optional_u64(generating.context),
        if generating.writers.is_empty() {
            "-".to_owned()
        } else {
            log_field(&generating.writers.join(","))
        },
        log_optional_u64(sample.disk.read),
        log_optional_u64(sample.disk.write),
        sample.disk.weights,
        sample.disk.loads,
        sample.disk.saves,
        read(&sample.pressure, "UNKNOWN"),
        read(&sample.thermal, "unavailable"),
        log_optional_u64(sample.system_power_mw),
        // The share of draft tokens accepted since the last poll: what the
        // runtime reports about speculative decoding.
        log_optional_f64(sample.llm_draft_acceptance),
        log_optional_u64(sample.ts),
        // The Apple GPU's own power, its clock while it works, and the
        // share of the poll it worked.
        log_optional_u64(sample.soc.and_then(|soc| soc.gpu_mw)),
        log_optional_u64(
            sample
                .soc
                .and_then(|soc| soc.gpu_clock())
                .map(|(mhz, _)| u64::from(mhz))
        ),
        log_optional_u8(sample.soc.and_then(|soc| soc.gpu).map(|gpu| gpu.busy)),
    )
}

/// One stretch of prompt reading, for the KV cache chart: the prompt
/// tokens read since it began and those of them the cache held.
///
/// A runtime's totals are graded poll by poll, but a request is not read
/// in one poll. Splash counts what it restores from the cache once, when a
/// request starts, and what it computes as it computes it, over the
/// seconds that follow: a request that was 98% cached is one interval at
/// 99% and then a run of intervals at 0%, which the chart drew as misses.
/// A stretch grades the reading as a whole instead: its share is of all it
/// has read so far.
///
/// A stretch lasts while the same requests run, through the polls between
/// two chunks in which nothing is counted (Splash counts computed tokens
/// about two thousand at a time). A request that starts begins a new one,
/// so a prompt that misses right after one that hit is graded on its own.
/// Where the runtime lists no requests there is nothing to tell two
/// prompts apart, and each interval is its own stretch, as before.
#[derive(Debug, Default)]
pub(crate) struct ReadingStretch {
    prompt: u64,
    cached: u64,
    running: Vec<String>,
    /// The requests whose start began the stretch.
    began: Vec<String>,
    /// The share after the last interval, for the chart's history.
    share: Option<f64>,
}

impl ReadingStretch {
    /// The cached share (%) of the stretch after an interval that read
    /// `tokens` (prompt tokens, and those of them from the cache) while
    /// the requests `running` ran; `None` when the interval read nothing.
    pub(crate) fn observe(
        &mut self,
        tokens: Option<(u64, u64)>,
        running: Vec<String>,
    ) -> Option<f64> {
        let started: Vec<String> = running
            .iter()
            .filter(|id| !self.running.contains(id))
            .cloned()
            .collect();
        if running.is_empty() || !started.is_empty() {
            self.prompt = 0;
            self.cached = 0;
            self.began = started;
        }
        self.running = running;
        self.share = tokens
            .filter(|(prompt, _)| *prompt > 0)
            .map(|(prompt, cached)| {
                self.prompt = self.prompt.saturating_add(prompt);
                self.cached = self.cached.saturating_add(cached);
                self.cached as f64 / self.prompt as f64 * 100.0
            });
        self.share
    }

    /// The share after the last interval; `None` when it read nothing.
    pub(crate) fn share(&self) -> Option<f64> {
        self.share
    }

    /// The requests of `requests` whose prompts the stretch's tokens are:
    /// those in their prompt phase, and where none is, those whose start
    /// began the stretch. A runtime counts a short prompt, and a long
    /// one's last tokens, in the poll in which the request already
    /// answers; they are still that request's prompt.
    pub(crate) fn readers<'a>(
        &self,
        requests: &'a [crate::domain::RequestUsage],
    ) -> Vec<&'a crate::domain::RequestUsage> {
        let reading: Vec<_> = requests
            .iter()
            .filter(|request| request.prefilled.is_some() && !request.queued)
            .collect();
        if !reading.is_empty() {
            return reading;
        }
        requests
            .iter()
            .filter(|request| !request.queued && self.began.contains(&request.id))
            .collect()
    }
}

/// The prompt tokens read in the interval since the last poll, and those
/// of them the cache held, from the runtime's running totals; `None` when
/// none were read or the totals do not follow from the last ones.
pub(crate) fn cache_interval_tokens(
    previous: &mut Option<CacheCounters>,
    telemetry: Option<&LlmTelemetry>,
    stale: bool,
) -> Option<(u64, u64)> {
    if stale {
        *previous = None;
        return None;
    }
    let Some(telemetry) = telemetry else {
        *previous = None;
        return None;
    };
    let Some(counters) = telemetry
        .total_prompt_tokens
        .zip(telemetry.total_cached_tokens)
        .map(|(prompt_tokens, cached_tokens)| CacheCounters {
            provider: telemetry.provider.clone(),
            prompt_tokens,
            cached_tokens,
        })
    else {
        *previous = None;
        return None;
    };
    let previous = previous.replace(counters.clone())?;
    if previous.provider != telemetry.provider {
        return None;
    }
    let prompt_delta = counters.prompt_tokens.checked_sub(previous.prompt_tokens)?;
    if prompt_delta == 0 {
        return None;
    }
    let cached_delta = counters.cached_tokens.checked_sub(previous.cached_tokens)?;
    if cached_delta > prompt_delta {
        return None;
    }
    Some((prompt_delta, cached_delta))
}

/// Whether the Journal settings keep this event. A toggle mutes only its
/// routine rows; assessment changes such as GPU THROTTLED or HEAVY PAGING,
/// and a move to critical memory pressure, are always kept.
pub(crate) fn journal_records(
    journal: &JournalConfig,
    state: &str,
    critical_pressure: bool,
) -> bool {
    let toggle = match state {
        "PROMPT" | "DONE" => journal.prompts,
        "LLM" => journal.llm,
        "QUEUE" | "FIRST TOKEN" => journal.queue,
        "PRESSURE" | "MEMORY" if !critical_pressure => journal.memory,
        "PAGING" => journal.paging,
        "GPU" | "GPU BUSY" => journal.gpu,
        "THERMAL" => journal.thermal,
        _ => None,
    };
    toggle.unwrap_or(true)
}

/// Report measured GPU load transitions without declaring a critical fault.
/// Each band latches: busy sets at `gpu_warn_load` and clears below
/// `gpu_warn_exit`, saturation clears ten points below where it sets, so
/// load wobbling around either line during processing stays quiet. The first
/// reading sets the baseline, and a missing reading cannot end a busy period.
pub(crate) fn gpu_journal_transition(
    band: &mut Option<GpuBand>,
    current: Option<u8>,
    thresholds: Thresholds,
) -> Option<(String, Tone)> {
    let current = u64::from(current?);
    let was = band.unwrap_or_default();
    let next = GpuBand {
        busy: threshold_with_hysteresis(
            current,
            was.busy,
            thresholds.gpu_warn_load,
            thresholds.gpu_warn_exit,
        ),
        saturated: threshold_with_hysteresis(
            current,
            was.saturated,
            thresholds.gpu_critical_load,
            thresholds
                .gpu_critical_load
                .saturating_sub(GPU_SATURATED_EXIT_GAP),
        ),
    };
    let previous = band.replace(next)?;
    if previous == next {
        return None;
    }
    let label = if current == 0 {
        "GPU idle"
    } else if next.saturated && !previous.saturated {
        "GPU load saturated"
    } else if next.busy && !previous.busy {
        "busy burst started"
    } else {
        "GPU load eased"
    };
    Some((
        format!("{label} · {current}% busy"),
        ChartMetric::Gpu.tone(current, thresholds),
    ))
}

/// A KV cache interval's grade and its bar: each interval that read prompts
/// is a full bar, the share the cache held (`reuse`, %) in green and the
/// share computed above it. What was computed is the ordinary colour of
/// computed prompt (prompt load's), orange or red only where follow-ups
/// missed a cache they should have hit; prompts that `open` their
/// conversations have nothing to hit, so their interval is not graded.
pub(crate) fn cache_interval(
    reuse: Option<u64>,
    opening: bool,
    thresholds: Thresholds,
) -> (Tone, crate::domain::Split) {
    let tone = match reuse {
        Some(_) if opening => Tone::Cyan,
        Some(value) => ChartMetric::Cache.tone(value, thresholds),
        None => Tone::Muted,
    };
    let split = crate::domain::Split {
        lower: reuse.unwrap_or(0),
        lower_tone: Tone::Green,
        upper_tone: match tone {
            Tone::Yellow | Tone::Red => tone,
            _ => Tone::Blue,
        },
        table: 0,
    };
    (tone, split)
}
