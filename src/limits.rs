// SPDX-License-Identifier: MIT
//! What limits this server: the run's own measurements, each as one
//! finding, ranked by what it cost.
//!
//! A verdict says what is happening now and scrolls away with the moment;
//! this keeps the total. Each finding is one sentence of what was measured
//! (with its numbers and how much of the run it covers), its cost in
//! seconds, and the one step the measurement supports. Nothing is guessed:
//! a finding appears only once it has enough samples, says how it was
//! measured, and names no cause it did not see.
//!
//! The rules, one sentence each:
//! - **Weights from disk:** the runtime read the model's weights from disk
//!   in at least a tenth of the seconds it answered, and answered at least
//!   10% slower in them.
//! - **Waiting for a first token:** finished requests spent at least a
//!   tenth of their time, and thirty seconds in all, in the runtime's queue
//!   or in the prompt phase with no token read.
//! - **Memory pressure:** the OS reported pressure above normal for ten
//!   seconds or more.
//! - **Lost cache:** long prompts were read in full right after cached ones
//!   for five seconds or more, or the runtime recomputed requests because
//!   its KV cache was full.
//! - **Heat:** the OS held the machine back for heat, or the GPU's clock
//!   was held below its top speed while busy, for ten seconds or more.
//! - **Sharing:** with twenty seconds of each, what the server writes with
//!   two or more answers at once against one; it is a trade, not a fault,
//!   and is listed last.
//!
//! Findings with a measured cost come first, the most seconds first; those
//! whose cost was not measured follow in the order above.
use crate::domain::{RequestUsage, Sample};
use crate::formatting::{bytes, compact_tokens, duration_label, rate};
use crate::request_history::{same_request, History};
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, SystemTime};

/// Polls further apart than this were not watched in between.
const MAX_GAP_SECONDS: f64 = 10.0;
/// The most speeds or rates kept of one kind: an hour at one a second.
const KEPT: usize = 3_600;

/// Answering seconds watched before weights from disk are judged.
pub(crate) const ANSWERING_ENOUGH: f64 = 30.0;
/// Samples of each kind (weights read, not read) before their speeds are
/// compared.
pub(crate) const GROUP_ENOUGH: usize = 10;
/// The least share of answering seconds that read weights from disk.
pub(crate) const WEIGHTS_SHARE: f64 = 0.10;
/// How much slower those seconds must be: 10%.
pub(crate) const WEIGHTS_SLOWER: f64 = 0.10;

/// Finished requests before their waits are judged, and before a number of
/// requests in the server has a median of its own.
pub(crate) const WAITS_ENOUGH: usize = 5;
/// Seconds requests waited in all before waiting is a limit.
pub(crate) const WAITED_SECONDS: f64 = 30.0;
/// And the least share of their time it must be.
pub(crate) const WAITED_SHARE: f64 = 0.10;
/// A first token must take this many times longer in a crowd than with
/// few requests for the crowd to be named.
const CROWD_FACTOR: f64 = 2.0;
/// Below this GPU utilisation the GPU is idle.
const GPU_IDLE_PERCENT: u8 = 10;
/// Seconds of waiting with nothing read or written before what the machine
/// did meanwhile is said.
const IDLE_WAIT_ENOUGH: f64 = 10.0;

/// Seconds of pressure above normal before memory is a limit.
pub(crate) const PRESSURE_ENOUGH: f64 = 10.0;
/// Episodes remembered, the oldest dropped first.
const EPISODES_KEPT: usize = 16;
/// Seconds of work lost to throughput slowdowns or stalls (not already
/// counted under memory pressure or heat) before they rank as a limit.
pub(crate) const SLOWDOWN_ENOUGH: f64 = 10.0;

/// Seconds of each (one answer, more than one) before sharing is told.
pub(crate) const SHARING_ENOUGH: usize = 20;
/// Seconds of prompt reading lost to cache misses before they are a limit.
pub(crate) const CACHE_LOST: f64 = 5.0;
/// Seconds of heat, or of a held clock, before either is a limit.
pub(crate) const HEAT_ENOUGH: f64 = 10.0;

/// One thing that limited this server, as a person reads it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Limit {
    /// Its name for a program: `weights_from_disk`, `first_token_wait`,
    /// `memory_pressure`, `lost_cache`, `heat` or `sharing`.
    pub(crate) id: &'static str,
    /// `Requests waited for a first token`.
    pub(crate) title: String,
    /// The Overview's phrase, after "Biggest limit this session:".
    pub(crate) headline: String,
    /// What was measured, with its numbers and how much of the run.
    pub(crate) what: String,
    /// The cost in words (`16m 40s across requests`); empty when none was measured.
    pub(crate) cost: String,
    /// The seconds it cost this run, where that was measured.
    pub(crate) lost_s: Option<f64>,
    /// The share of total request time spent waiting. Overlapping requests
    /// accumulate independently and must never scale a server-work bar.
    pub(crate) wait_share: Option<f64>,
    /// The one step the measurement supports.
    pub(crate) step: String,
    /// How it was measured, in a few words.
    pub(crate) measured: String,
    /// A trade or a fact, not something to fix: never the "biggest limit".
    pub(crate) informational: bool,
}

/// Workload bucket (`requests` clamped 1..=4, context band) so disk vs.
/// in-memory decode speed comparisons compare like work with like work.
type WorkBucket = (u64, crate::baseline_store::Band);

/// Minimum samples per side inside an individual matched work bucket.
const BUCKET_ENOUGH: usize = 5;

#[derive(Clone, Debug, Default)]
struct BucketSpeeds {
    seconds: f64,
    speeds: VecDeque<f64>,
}

impl BucketSpeeds {
    fn add(&mut self, speed: f64, seconds: f64) {
        self.seconds += seconds;
        push(&mut self.speeds, speed);
    }

    fn median(&self) -> Option<f64> {
        median(&self.speeds)
    }
}

/// Time and sample count are distinct when the interval is not one second.
#[derive(Clone, Debug, Default)]
struct Speeds {
    seconds: f64,
    samples: usize,
    by_work: BTreeMap<WorkBucket, BucketSpeeds>,
}

impl Speeds {
    fn add(&mut self, speed: f64, seconds: f64, work: WorkBucket) {
        self.seconds += seconds;
        self.samples += 1;
        self.by_work.entry(work).or_default().add(speed, seconds);
    }
}

fn answering_work(sample: &Sample) -> WorkBucket {
    let generating: Vec<_> = sample
        .llm_requests
        .iter()
        .filter(|r| !r.completed && !r.queued && r.prefilled.is_none())
        .collect();
    let requests = if !generating.is_empty() {
        (generating.len() as u64).clamp(1, 4)
    } else {
        sample.llm_active_requests.unwrap_or(1).clamp(1, 4)
    };
    let context = (!generating.is_empty())
        .then(|| {
            generating
                .iter()
                .map(|r| r.prompt.saturating_add(r.output.unwrap_or(0)))
                .sum::<u64>()
        })
        .filter(|tokens| *tokens > 0)
        .or_else(|| crate::analysis::llm_context_tokens(sample).filter(|tokens| *tokens > 0));
    (requests, crate::baseline_store::Band::of(context))
}

struct DiskComparison {
    matched_s: f64,
    lost_s: f64,
    /// A single pair of medians is meaningful only for one workload.
    medians: Option<(f64, f64)>,
}

/// Estimate the time the same tokens would take at each workload's own
/// in-memory speed. Unmatched disk time contributes neither cost nor speed.
fn matched_speeds(disk: &Speeds, memory: &Speeds) -> Option<DiskComparison> {
    if disk.samples < GROUP_ENOUGH || memory.samples < GROUP_ENOUGH {
        return None;
    }
    let mut matched_disk = 0;
    let mut matched_mem = 0;
    let mut result = DiskComparison {
        matched_s: 0.0,
        lost_s: 0.0,
        medians: None,
    };
    for (bucket, d) in &disk.by_work {
        let Some(m) = memory.by_work.get(bucket) else {
            continue;
        };
        if d.speeds.len() < BUCKET_ENOUGH || m.speeds.len() < BUCKET_ENOUGH {
            continue;
        }
        let (Some(with), Some(without)) = (d.median(), m.median()) else {
            continue;
        };
        result.medians = (matched_disk == 0).then_some((with, without));
        matched_disk += d.speeds.len();
        matched_mem += m.speeds.len();
        result.matched_s += d.seconds;
        result.lost_s += d.seconds * ((without - with) / without);
    }
    (matched_disk >= GROUP_ENOUGH && matched_mem >= GROUP_ENOUGH && result.matched_s > 0.0)
        .then_some(result)
}

fn push(kept: &mut VecDeque<f64>, value: f64) {
    if kept.len() >= KEPT {
        kept.pop_front();
    }
    kept.push_back(value);
}

fn median(values: &VecDeque<f64>) -> Option<f64> {
    let values: Vec<f64> = values.iter().copied().collect();
    crate::conversations::median(&values)
}

/// One stretch of memory pressure above normal.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Episode {
    /// Seconds the pressure was above normal.
    pub(crate) seconds: f64,
    /// Bytes compressed and bytes swapped (in and out) while it lasted.
    pub(crate) compressed: f64,
    pub(crate) swapped: f64,
    /// The pressure reached critical.
    pub(crate) critical: bool,
    /// OS memory pressure itself rose above normal (YELLOW/RED), vs. an episode
    /// driven solely by heavy compression or swapping under GREEN pressure.
    pub(crate) pressure_above: bool,
    /// The largest prompt in the server while it lasted.
    pub(crate) prompt: u64,
    /// GPU memory at its lowest in the five minutes before, and at its
    /// highest while it lasted.
    pub(crate) gpu_before: Option<u64>,
    pub(crate) gpu_peak: Option<u64>,
    /// Seconds of normal pressure since it was last above normal.
    calm: f64,
}

/// What the run measured sample by sample, for the findings that the
/// request history alone cannot give.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tally {
    last: Option<SystemTime>,
    cadence: f64,
    /// Answering seconds in which the runtime read weights from disk, and
    /// those in which it did not.
    from_disk: Speeds,
    in_memory: Speeds,
    /// Seconds with a request waiting for its first token; of those, the
    /// seconds with nothing read and nothing written; of those, the ones
    /// with the GPU idle; and what the runtime read from disk in them.
    waiting: f64,
    waiting_idle: f64,
    waiting_idle_samples: usize,
    waiting_gpu_idle: f64,
    waiting_reads: VecDeque<f64>,
    /// Memory pressure above normal: every finished episode, and the one
    /// still open.
    pub(crate) episodes: VecDeque<Episode>,
    open: Option<Episode>,
    gpu_trail: crate::memory_episode::GpuTrail,
    /// Seconds the OS held the machine back for heat, seconds a busy discrete
    /// GPU throttled for heat, and seconds a GPU's clock was held below its top
    /// while busy, with the lowest clock seen.
    hot: f64,
    gpu_hot: f64,
    held: f64,
    held_clock: Option<(u32, u32)>,
}

impl Tally {
    /// Count one sample, with the request history as of it.
    pub(crate) fn observe(&mut self, sample: &Sample, requests: &History) {
        let (now, dt) = sample.advance_tick(&mut self.last, &mut self.cadence, MAX_GAP_SECONDS);
        self.gpu_trail.record(sample, now);
        let Some(seconds) = dt else {
            return;
        };
        self.observe_answering(sample, seconds);
        self.observe_waiting(sample, requests, seconds);
        self.observe_memory(sample, seconds);
        self.observe_heat(sample, seconds);
    }

    /// An answering second: its speed, by whether weights came from disk.
    fn observe_answering(&mut self, sample: &Sample, seconds: f64) {
        let Some(read) = sample.decode_read() else {
            return;
        };
        let work = answering_work(sample);
        if read.from_disk {
            self.from_disk.add(read.speed, seconds, work);
        } else {
            self.in_memory.add(read.speed, seconds, work);
        }
    }

    /// A second in which a request waited for its first token, and what
    /// the machine did meanwhile.
    fn observe_waiting(&mut self, sample: &Sample, requests: &History, seconds: f64) {
        let running = || sample.llm_requests.iter().filter(|r| !r.completed);
        let entry = |request: &RequestUsage| requests.entry_for(request);
        if !running().any(|r| entry(r).is_some_and(|e| e.waiting())) {
            return;
        }
        self.waiting += seconds;
        let writing = sample.generation_moving()
            || running().any(|r| !r.queued && r.prefilled.is_none() && r.output.is_some());
        let reading = sample.prefill_moving()
            || running().any(|r| {
                !r.queued && r.prefilled.is_some() && entry(r).is_some_and(|e| !e.stalled())
            });
        if writing || reading {
            return;
        }
        self.waiting_idle += seconds;
        self.waiting_idle_samples += 1;
        if sample.gpu_util.is_some_and(|busy| busy < GPU_IDLE_PERCENT) {
            self.waiting_gpu_idle += seconds;
        }
        if let Some(read) = sample
            .disk
            .read
            .filter(|read| *read >= crate::analysis::DISK_ACTIVE_RATE)
        {
            push(&mut self.waiting_reads, read as f64);
        }
    }

    /// Pressure above normal, heavy compression, or active swapping opens an
    /// episode (aligned with `memory_episode.rs`); half a minute calm closes it.
    fn observe_memory(&mut self, sample: &Sample, seconds: f64) {
        let pressure_above = matches!(sample.pressure.as_str(), "YELLOW" | "RED");
        let measured = sample.rate_ready;
        let swap = if measured {
            sample.swap_in.saturating_add(sample.swap_out)
        } else {
            0
        };
        let swapping = swap >= sample.chart_thresholds.swap_warn_rate && swap > 0;
        let heavy_compression = measured && sample.compression_heavy;
        let above = pressure_above || heavy_compression || swapping;
        if !above {
            if let Some(open) = &mut self.open {
                open.calm += seconds;
                if open.calm >= crate::memory_episode::OVER.as_secs_f64() {
                    let done = self.open.take().unwrap_or_default();
                    if self.episodes.len() >= EPISODES_KEPT {
                        self.episodes.pop_front();
                    }
                    self.episodes.push_back(done);
                }
            }
            return;
        }
        let before = self.gpu_trail.min_gpu();
        let episode = self.open.get_or_insert_with(|| Episode {
            gpu_before: before,
            ..Episode::default()
        });
        episode.calm = 0.0;
        episode.seconds += seconds;
        episode.compressed += sample.compress as f64 * seconds;
        episode.swapped += sample.swap_in.saturating_add(sample.swap_out) as f64 * seconds;
        episode.critical |= sample.pressure == "RED";
        episode.pressure_above |= pressure_above;
        let prompt = sample
            .llm_requests
            .iter()
            .filter(|request| !request.completed)
            .map(|request| request.prompt)
            .max()
            .unwrap_or(0);
        episode.prompt = episode.prompt.max(prompt);
        episode.gpu_peak = episode
            .gpu_peak
            .max(crate::memory_episode::gpu_memory(sample).filter(|gpu| *gpu > 0));
    }

    fn observe_heat(&mut self, sample: &Sample, seconds: f64) {
        if sample.thermal_state.limited() {
            self.hot += seconds;
        }
        if sample
            .gpus
            .iter()
            .any(|gpu| gpu.busy() && gpu.throttle() == Some(crate::gpu::Throttle::Thermal))
        {
            self.gpu_hot += seconds;
        }
        let held_clock = sample.soc.and_then(|soc| soc.held_clock()).or_else(|| {
            sample.gpus.iter().find_map(|gpu| {
                gpu.clock_held()?;
                gpu.limits.clock_mhz.zip(gpu.limits.clock_max_mhz)
            })
        });
        if let Some((mhz, max)) = held_clock {
            self.held += seconds;
            let lowest = self.held_clock.map_or(mhz, |(low, _)| low.min(mhz));
            self.held_clock = Some((lowest, max));
        }
    }

    /// Every episode of pressure above normal, the open one last.
    fn all_episodes(&self) -> Vec<Episode> {
        self.episodes.iter().copied().chain(self.open).collect()
    }
}

/// What the findings are made from.
pub(crate) struct Inputs<'a> {
    pub(crate) sample: &'a Sample,
    pub(crate) run: &'a crate::run::Run,
    pub(crate) requests: &'a History,
    /// Server speeds with one answer being written, and with more.
    pub(crate) alone: &'a VecDeque<f64>,
    pub(crate) together: &'a VecDeque<f64>,
    /// What models can still use before the OS swaps, in bytes.
    pub(crate) room: Option<u64>,
}

/// The findings for the run `view` has watched, ranked.
pub(crate) fn of(view: &crate::collector::CollectorView) -> Vec<Limit> {
    let sample = &view.current;
    let memory = match view.platform {
        crate::host::Platform::MacOs => crate::gpu::Memory::Shared,
        _ => crate::gpu::memory(&sample.gpus),
    };
    list(&Inputs {
        sample,
        run: &view.run,
        requests: &view.request_history,
        alone: &view.operator_history.alone,
        together: &view.operator_history.together,
        room: crate::memory_headroom::left_for(sample, memory)
            .map(crate::memory_headroom::Left::bytes),
    })
}

/// Show request latency separately, then rank work estimates by seconds.
/// Findings without a cost retain their original order.
pub(crate) fn list(inputs: &Inputs) -> Vec<Limit> {
    let mem = memory_pressure(inputs);
    let thermal = heat(inputs);
    let slowdowns = measured_slowdowns(inputs, mem.is_some(), thermal.is_some());
    let mut limits: Vec<Limit> = [
        weights_from_disk(inputs),
        mem,
        lost_cache(inputs),
        thermal,
        slowdowns,
        sharing(inputs),
    ]
    .into_iter()
    .flatten()
    .collect();
    // A stable sort: findings without a measured cost keep their order.
    limits.sort_by(|a, b| {
        let cost = |limit: &Limit| limit.lost_s.filter(|lost| *lost > 0.0);
        match (cost(a), cost(b)) {
            (Some(a), Some(b)) => b.total_cmp(&a),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });
    if let Some(wait) = first_token_wait(inputs) {
        limits.insert(0, wait);
    }
    limits
}

/// The first finding that is something to change: what the Overview names
/// under a calm verdict.
pub(crate) fn biggest(limits: &[Limit]) -> Option<&Limit> {
    limits.iter().find(|limit| !limit.informational)
}

const LINE_LEAD: &str = "Biggest limit this session: ";
const WAIT_LEAD: &str = "This session: ";
const LINE_KEY: &str = " · b for all";

/// With no finding ranked yet, what the run's slowdowns have cost so far,
/// so `b` agrees with the Journal that holds them: a slowdown is news before
/// any finding has enough samples to be ranked.
pub(crate) fn unranked_line(run: &crate::run::Run) -> Option<String> {
    let (cause, _) = run
        .lost
        .iter()
        .filter(|(_, seconds)| **seconds >= 0.5)
        .max_by(|a, b| a.1.total_cmp(b.1))?;
    let total: f64 = run.lost.values().sum();
    Some(format!(
        "Slowdowns cost {} of work so far, most of it to {cause}; none has been measured long enough to rank yet.",
        duration_label(total)
    ))
}

/// The Overview's line under a calm verdict.
pub(crate) fn overview_line(limits: &[Limit]) -> Option<String> {
    let limit = biggest(limits)?;
    let lead = if limit.wait_share.is_some() {
        WAIT_LEAD
    } else {
        LINE_LEAD
    };
    Some(format!("{lead}{}{LINE_KEY}", limit.headline))
}

/// `line`, an [`overview_line`], as it fits in `room` cells: whole; else
/// without its numbers (the headline up to its comma); else under a
/// shorter lead. The key stays: it is where the numbers are. `None` for
/// any other text, or when nothing fits.
pub(crate) fn fit_line(line: &str, room: usize) -> Option<String> {
    let (lead, brief) = if line.starts_with(WAIT_LEAD) {
        (WAIT_LEAD, "Session: ")
    } else {
        (LINE_LEAD, "Biggest limit: ")
    };
    let headline = line.strip_prefix(lead)?.strip_suffix(LINE_KEY)?;
    let short = headline.split(", ").next().unwrap_or(headline);
    [
        format!("{lead}{headline}{LINE_KEY}"),
        format!("{lead}{short}{LINE_KEY}"),
        format!("{brief}{short}{LINE_KEY}"),
    ]
    .into_iter()
    .find(|candidate| candidate.chars().count() <= room)
}

/// Seconds the model ran below its usual speed for any of `causes`, as the
/// run counted them.
fn lost_to(run: &crate::run::Run, causes: &[crate::domain::CorrelationCause]) -> f64 {
    causes
        .iter()
        .filter_map(|cause| run.lost.get(cause.label()))
        .sum()
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

/// The model's weights read from disk while it answers.
fn weights_from_disk(inputs: &Inputs) -> Option<Limit> {
    let tally = &inputs.run.limits;
    let sample = inputs.sample;
    let (disk, memory) = (&tally.from_disk, &tally.in_memory);
    let answering = disk.seconds + memory.seconds;
    let size = sample.llm_model_size.filter(|size| *size > 0);
    let ram = Some(sample.total_memory).filter(|ram| *ram > 0);
    // A lookup table the runtime streams from disk by design (an n-gram
    // table) is no part of the model that has to fit.
    let table = sample
        .model
        .engram
        .as_ref()
        .and_then(|engram| engram.bytes)
        .filter(|table| size.is_some_and(|size| *table < size));
    // All the weights the runtime holds, where it says so and streams none
    // (Splash's target weights), is what has to fit; else the files less
    // the table. Memory after loading (oMLX's `actual_size`), a whole file
    // (llama.cpp) or one GPU's share (SGLang) is no such measure.
    let resident = sample.model.resident_weights_bytes.filter(|held| *held > 0);
    let needed = resident.or(size.map(|size| size - table.unwrap_or(0)));
    // The model's files against this machine's memory, where both are known.
    let files = match (size, needed, ram) {
        (Some(_), Some(needed), Some(ram)) if needed > ram && resident.is_some() => Some(format!(
            "The runtime holds {} of weights on {} of memory.",
            bytes(needed),
            bytes(ram)
        )),
        (Some(size), Some(needed), Some(ram)) if needed > ram => Some(match table {
            Some(table) => format!(
                "The model's files are {}, {} without the {} n-gram table it reads from disk by design, on {} of memory.",
                bytes(size),
                bytes(needed),
                bytes(table),
                bytes(ram)
            ),
            None => format!(
                "The model's files are {} on {} of memory.",
                bytes(size),
                bytes(ram)
            ),
        }),
        _ => None,
    };
    // What would fit: what the model holds in memory now and what is left.
    let held = sample
        .llm_model_memory
        .filter(|held| *held > 0)
        .or(Some(sample.runtime_memory()).filter(|held| *held > 0));
    let step = match (held, inputs.room) {
        (Some(held), Some(room)) => format!(
            "Try a model or quantisation of about {} or less ({} held now + {} left for models).",
            bytes(held.saturating_add(room)),
            bytes(held),
            bytes(room)
        ),
        _ => "Try a smaller model or quantisation and compare generation speed.".to_owned(),
    };
    let share = if answering > 0.0 {
        disk.seconds / answering
    } else {
        0.0
    };
    let watched =
        answering >= ANSWERING_ENOUGH && disk.samples >= GROUP_ENOUGH && share >= WEIGHTS_SHARE;
    if !watched {
        // Not measured yet: the fact alone, where the files say it.
        let (headline, measured) = match resident {
            Some(_) => (
                "the model's weights are larger than this machine's memory",
                "from the weights the runtime holds and this machine's memory",
            ),
            None => (
                "the model's files are larger than this machine's memory",
                "from the model's files and this machine's memory",
            ),
        };
        return files.map(|files| Limit {
            id: "weights_from_disk",
            title: "The model does not fit in memory".into(),
            headline: headline.into(),
            what: format!("{files} Watch for disk reads while it answers."),
            cost: String::new(),
            lost_s: None,
            wait_share: None,
            step,
            measured: measured.into(),
            informational: false,
        });
    }
    let measured = format!(
        "from {} answering seconds, by whether the runtime read weights from disk in each",
        answering.round() as u64
    );
    let speeds = matched_speeds(disk, memory);
    let mut limit = Limit {
        id: "weights_from_disk",
        title: "Weights are read from disk while it answers".into(),
        headline: String::new(),
        what: String::new(),
        cost: String::new(),
        lost_s: None,
        wait_share: None,
        step,
        measured,
        informational: false,
    };
    match speeds {
        Some(comparison) if comparison.lost_s >= comparison.matched_s * WEIGHTS_SLOWER => {
            let lost = comparison.lost_s;
            let slower = percent(lost / comparison.matched_s);
            let partial = disk.seconds - comparison.matched_s > 0.001;
            limit.headline = if partial {
                format!("weights read from disk while answering, {slower} slower in matched work")
            } else {
                format!(
                    "weights read from disk while answering, {slower} slower in {} of the time",
                    percent(share)
                )
            };
            let reading = format!("While it answers, the runtime reads the model's weights from disk in {} of the seconds", percent(share));
            limit.what = match (partial, comparison.medians) {
                (false, Some((with, without))) => format!("{reading}, at a median {with:.0} tok/s against {without:.0} without ({slower} slower)."),
                _ => format!("{reading}. Matched {} of {} with disk reads to similar work in memory. Answers were {slower} slower in those samples.", duration_label(comparison.matched_s), duration_label(disk.seconds)),
            };
            limit.cost = format!(
                "≈{} of answering lost in {}",
                duration_label(lost),
                duration_label(answering)
            );
            limit.lost_s = Some(lost);
        }
        // Reads that cost no speed are not a limit.
        Some(_) => return None,
        None => {
            limit.headline = format!(
                "weights read from disk in {} of the answering time",
                percent(share)
            );
            let reason = if memory.samples < GROUP_ENOUGH {
                "too few seconds went without it to compare speeds."
            } else {
                "too few comparable seconds went without it to compare speeds."
            };
            limit.what = format!(
                "While it answers, the runtime reads the model's weights from disk in {} of the seconds; {reason}",
                percent(share)
            );
        }
    }
    if let Some(files) = files {
        limit.what = format!("{} {files}", limit.what);
    }
    Some(limit)
}

/// One finished request's wait: its time to a first token, the part of it
/// lost waiting for the model (its wait, or where its prompt was read beside
/// others, its time to a first token beyond what reading it alone takes),
/// its whole time, and how many requests were in the server while it waited
/// for that first token (itself included).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Wait {
    pub(crate) first_token: f64,
    pub(crate) waited: f64,
    /// Seconds lost beyond its own wait, reading its prompt beside others.
    pub(crate) shared: f64,
    pub(crate) total: f64,
    pub(crate) beside: usize,
}

/// The waits of every request the history holds that reached an answer and
/// is no longer in the server.
pub(crate) fn waits(requests: &History, listed: &[RequestUsage]) -> Vec<Wait> {
    // When each request was in the server: it ended when polls last saw it,
    // and began its whole time before that.
    let spans: Vec<(SystemTime, SystemTime)> = requests
        .entries
        .iter()
        .map(|entry| {
            let end = entry.finished_at.unwrap_or(entry.last_seen);
            let start = end
                .checked_sub(Duration::from_secs_f64(entry.timing.total().max(0.0)))
                .unwrap_or(end);
            (start, end)
        })
        .collect();
    requests
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            let answered =
                entry.timing.decode > 0.0 || entry.usage.output.is_some_and(|out| out > 0);
            answered
                && entry.timing.total() > 0.0
                && !entry.usage.queued
                && !listed.iter().any(|now| same_request(now, &entry.usage))
        })
        .map(|(index, entry)| {
            let (start, _) = spans[index];
            let first_token = entry.timing.first_token();
            let until = start + Duration::from_secs_f64(first_token.max(0.0));
            let beside = 1 + spans
                .iter()
                .enumerate()
                .filter(|(other, (from, to))| *other != index && *from < until && *to > start)
                .count();
            let lost = entry.lost_before_first_token();
            Wait {
                first_token,
                waited: lost,
                shared: (lost - entry.timing.waited()).max(0.0),
                total: entry.timing.total(),
                beside,
            }
        })
        .collect()
}

/// A time to a first token: tenths under ten seconds (`1.6s`), where a
/// whole second would hide the difference between waiting and not.
fn seconds_label(seconds: f64) -> String {
    crate::formatting::phase_seconds(seconds)
}

fn median_of(values: &[f64]) -> f64 {
    crate::conversations::median(values).unwrap_or(0.0)
}

/// `5 requests`, `1 request`.
fn requests_label(count: usize) -> String {
    if count == 1 {
        "1 request".into()
    } else {
        format!("{count} requests")
    }
}

/// Requests waiting for the model before their first token.
fn first_token_wait(inputs: &Inputs) -> Option<Limit> {
    let waits = waits(inputs.requests, &inputs.sample.llm_requests);
    if waits.len() < WAITS_ENOUGH {
        return None;
    }
    let waited: f64 = waits.iter().map(|wait| wait.waited).sum();
    let total: f64 = waits.iter().map(|wait| wait.total).sum();
    if waited < WAITED_SECONDS || total <= 0.0 || waited / total < WAITED_SHARE {
        return None;
    }
    let first: Vec<f64> = waits.iter().map(|wait| wait.first_token).collect();
    let typical = median_of(&first);
    let worst = first.iter().copied().fold(0.0, f64::max);
    let mut what = format!(
        "Requests waited for the model for {} of their time: a first token took a median {} (worst {}) over {}.",
        percent(waited / total),
        seconds_label(typical),
        seconds_label(worst),
        requests_label(waits.len())
    );
    // By how many requests were in the server: the fewest and the most that
    // five requests or more met.
    let mut crowds: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    for wait in &waits {
        crowds
            .entry(wait.beside)
            .or_default()
            .push(wait.first_token);
    }
    let known: Vec<(usize, f64)> = crowds
        .iter()
        .filter(|(_, waits)| waits.len() >= WAITS_ENOUGH)
        .map(|(beside, waits)| (*beside, median_of(waits)))
        .collect();
    let crowd = known
        .first()
        .zip(known.last())
        .filter(|((few, quick), (many, slow))| many > few && *slow >= *quick * CROWD_FACTOR);
    if let Some(((few, quick), (many, slow))) = crowd {
        what.push_str(&format!(
            " With {} in the server it took a median {}; with {}, {}.",
            requests_label(*many),
            seconds_label(*slow),
            few,
            seconds_label(*quick)
        ));
    }
    // What the machine did while they waited and nothing was read or
    // written: what was seen, not a cause.
    let tally = &inputs.run.limits;
    let mut reads_disk = false;
    if tally.waiting_idle >= IDLE_WAIT_ENOUGH && tally.waiting > 0.0 {
        let gpu_idle = tally.waiting_gpu_idle >= 0.8 * tally.waiting_idle;
        let read = median(&tally.waiting_reads)
            .filter(|_| 2 * tally.waiting_reads.len() >= tally.waiting_idle_samples);
        reads_disk = read.is_some();
        let seen = match (gpu_idle, read) {
            (true, Some(read)) => Some(format!(
                "the GPU was idle and the runtime read a median {} from disk",
                rate(read as u64)
            )),
            (true, None) => Some("the GPU was idle".to_owned()),
            (false, Some(read)) => Some(format!(
                "the runtime read a median {} from disk",
                rate(read as u64)
            )),
            (false, None) => None,
        };
        if let Some(seen) = seen {
            what.push_str(&format!(
                " In {} of the waiting nothing was read or written: {seen}.",
                percent(tally.waiting_idle / tally.waiting)
            ));
        }
    }
    // The part lost to prompts read beside each other, against reading each
    // alone at this server's own speed.
    let shared: f64 = waits.iter().map(|wait| wait.shared).sum();
    if shared >= 1.0 {
        what.push_str(&format!(
            " Of that, {} is prompts read beside each other, beyond what reading each alone takes.",
            duration_label(shared)
        ));
    }
    let mut step = if crowd.is_some() || shared >= 1.0 {
        "Try fewer simultaneous requests and compare first-token times.".to_owned()
    } else {
        "Check prompt length, cache reuse and model loads before the first token.".to_owned()
    };
    if reads_disk {
        step.push_str(" Check disk latency during the wait.");
    }
    Some(Limit {
        id: "first_token_wait",
        title: "Requests waited for a first token".into(),
        headline: format!(
            "requests waited for a first token, a median {}",
            seconds_label(typical)
        ),
        what,
        cost: format!(
            "{}{} across requests",
            if shared > 0.0 { "≈" } else { "" },
            duration_label(waited)
        ),
        lost_s: Some(waited),
        wait_share: Some(waited / total),
        step,
        measured: format!(
            "across {} finished requests. Overlapping waits count separately. Includes queue time, stalled prompts and estimated extra time reading prompts together.",
            waits.len()
        ),
        informational: false,
    })
}

/// Memory pressure above normal.
fn memory_pressure(inputs: &Inputs) -> Option<Limit> {
    use crate::domain::CorrelationCause as Cause;
    let episodes = inputs.run.limits.all_episodes();
    let seconds: f64 = episodes.iter().map(|episode| episode.seconds).sum();
    if seconds < PRESSURE_ENOUGH {
        return None;
    }
    let longest = episodes
        .iter()
        .copied()
        .max_by(|a, b| a.seconds.total_cmp(&b.seconds))?;
    let compressed: f64 = episodes.iter().map(|episode| episode.compressed).sum();
    let swapped: f64 = episodes.iter().map(|episode| episode.swapped).sum();
    let critical = episodes.iter().any(|episode| episode.critical);
    let had_pressure = episodes.iter().any(|episode| episode.pressure_above);
    let lead = if had_pressure {
        "Memory pressure was above normal"
    } else {
        "Memory swapped or compressed heavily"
    };
    let mut what = format!(
        "{lead} for {}{}{}",
        duration_label(seconds),
        match episodes.len() {
            1 => String::new(),
            count => format!(
                " in {count} episodes (the longest {})",
                duration_label(longest.seconds)
            ),
        },
        if critical { ", reaching critical" } else { "" }
    );
    let moved: Vec<String> = [(compressed, "compressed"), (swapped, "swapped")]
        .into_iter()
        .filter(|(moved, _)| *moved >= 1024.0 * 1024.0)
        .map(|(moved, how)| format!("{} was {how}", bytes(moved as u64)))
        .collect();
    if !moved.is_empty() {
        what.push_str(&format!(": {}", moved.join(" and ")));
    }
    what.push('.');
    if longest.prompt > 0 {
        what.push_str(&format!(
            " A {}-token prompt was in the server.",
            compact_tokens(longest.prompt)
        ));
    }
    if let Some((before, peak)) = longest
        .gpu_before
        .zip(longest.gpu_peak)
        .filter(|(before, peak)| peak > before && peak - before >= 64 * 1024 * 1024)
    {
        what.push_str(&format!(
            " GPU memory grew {} to {} before it.",
            bytes(peak - before),
            bytes(peak)
        ));
    }
    let lost = lost_to(
        inputs.run,
        &[
            Cause::Paging,
            Cause::Compression,
            Cause::MemoryPressure,
            Cause::MetalMemory,
            Cause::ModelMemory,
        ],
    );
    let step = match inputs.room {
        Some(room) => format!(
            "{} is left for models now: a smaller context or a smaller model keeps the OS from compressing and swapping.",
            bytes(room)
        ),
        None => "A smaller context or a smaller model keeps the OS from compressing and swapping."
            .to_owned(),
    };
    Some(Limit {
        id: "memory_pressure",
        title: "Memory ran short".into(),
        headline: format!(
            "{} for {}",
            if had_pressure {
                "memory pressure"
            } else {
                "memory compression/swapping"
            },
            duration_label(seconds)
        ),
        what,
        cost: if lost >= 1.0 {
            format!("≈{} of work lost", duration_label(lost))
        } else {
            String::new()
        },
        lost_s: (lost >= 1.0).then_some(lost),
        wait_share: None,
        step,
        measured: "from the OS's memory pressure level and its compression and swap counters"
            .into(),
        informational: false,
    })
}

/// Follow-up prompts that lost their cache.
fn lost_cache(inputs: &Inputs) -> Option<Limit> {
    let evidence = inputs.run.request_findings.evidence();
    let seconds = evidence.full_read_seconds;
    if seconds < CACHE_LOST && evidence.recomputed == 0 {
        return None;
    }
    let mut parts = Vec::new();
    if seconds >= CACHE_LOST {
        parts.push(format!(
            "{} read in full right after cached ones",
            match evidence.full_reads {
                1 => "1 long prompt was".to_owned(),
                count => format!("{count} long prompts were"),
            }
        ));
    }
    if evidence.recomputed > 0 {
        parts.push(format!(
            "the runtime recomputed {} because its KV cache was full",
            requests_label(evidence.recomputed as usize)
        ));
    }
    let mut what = parts.join(", and ");
    if let Some(first) = what.get(..1) {
        what = format!("{}{}.", first.to_uppercase(), &what[1..]);
    }
    let costed = seconds >= CACHE_LOST;
    // A model with recurrent layers keeps a state that only runs forward: a
    // follow-up whose earlier text changed (a template, an edited history)
    // can't reuse it, however much memory the cache has.
    let recurrent = inputs.sample.model.recurrent == Some(true);
    let step = if recurrent && evidence.recomputed == 0 {
        "The model's recurrent state can't roll back to a changed prefix, so the engine read the prompt again: keep the client's template and earlier turns unchanged between requests.".into()
    } else {
        "Their cached context was pushed out: more memory for the KV cache, or fewer sessions sharing it.".into()
    };
    Some(Limit {
        id: "lost_cache",
        title: "Prompts lost their cache".into(),
        headline: if costed {
            format!(
                "prompts read in full after losing their cache, {}",
                duration_label(seconds)
            )
        } else {
            "requests recomputed because the KV cache was full".into()
        },
        what,
        cost: if costed {
            format!("≈{} of prompt reading", duration_label(seconds))
        } else {
            String::new()
        },
        lost_s: costed.then_some(seconds),
        wait_share: None,
        step,
        measured: "from each request's cached share and this machine's usual prompt-reading speed"
            .into(),
        informational: false,
    })
}

/// Heat, or a GPU clock held below its top.
fn heat(inputs: &Inputs) -> Option<Limit> {
    let tally = &inputs.run.limits;
    let (hot, gpu_hot, held) = (
        tally.hot >= HEAT_ENOUGH,
        tally.gpu_hot >= HEAT_ENOUGH,
        tally.held >= HEAT_ENOUGH,
    );
    if !hot && !gpu_hot && !held {
        return None;
    }
    let mut parts = Vec::new();
    if hot {
        parts.push(format!(
            "The OS held the machine back for heat for {}.",
            duration_label(tally.hot)
        ));
    }
    if gpu_hot {
        parts.push(format!(
            "A GPU slowed its clocks for heat for {}.",
            duration_label(tally.gpu_hot)
        ));
    }
    if held {
        parts.push(match tally.held_clock {
            Some((low, max)) => format!(
                "The GPU's clock was held below its top speed for {} while busy (as low as {low} of {max} MHz).",
                duration_label(tally.held)
            ),
            None => format!(
                "The GPU's clock was held below its top speed for {} while busy.",
                duration_label(tally.held)
            ),
        });
    }
    let lost = lost_to(inputs.run, &[crate::domain::CorrelationCause::Thermal]);
    Some(Limit {
        id: "heat",
        title: "Heat held the machine back".into(),
        headline: if hot {
            format!(
                "heat held the machine back for {}",
                duration_label(tally.hot)
            )
        } else if gpu_hot {
            format!(
                "a GPU slowed its clocks for heat for {}",
                duration_label(tally.gpu_hot)
            )
        } else {
            format!(
                "the GPU's clock was held back for {}",
                duration_label(tally.held)
            )
        },
        what: parts.join(" "),
        cost: if lost >= 1.0 {
            format!("≈{} of work lost", duration_label(lost))
        } else {
            String::new()
        },
        lost_s: (lost >= 1.0).then_some(lost),
        wait_share: None,
        step: if gpu_hot && !hot {
            "Improve GPU cooling and airflow.".into()
        } else {
            "Improve the airflow around the machine.".into()
        },
        measured: "from the OS's thermal level and the GPU's clock".into(),
        informational: false,
    })
}

/// Throughput slowdowns and stalls counted in `run.lost` that were not
/// already claimed by `memory_pressure` or `heat`: keeps `b` Limits,
/// `u` Summary, Journal, and Overview on one unified cost ledger.
fn measured_slowdowns(inputs: &Inputs, memory_claimed: bool, heat_claimed: bool) -> Option<Limit> {
    use crate::domain::CorrelationCause as Cause;
    let is_claimed = |label: &str| -> bool {
        if label == Cause::ConcurrentPrefill.label() || label == Cause::Queueing.label() {
            return true;
        }
        if memory_claimed
            && [
                Cause::Paging,
                Cause::Compression,
                Cause::MemoryPressure,
                Cause::MetalMemory,
                Cause::ModelMemory,
            ]
            .iter()
            .any(|cause| cause.label() == label)
        {
            return true;
        }
        if heat_claimed && label == Cause::Thermal.label() {
            return true;
        }
        false
    };
    let mut entries: Vec<(&str, f64)> = inputs
        .run
        .lost
        .iter()
        .filter(|(label, seconds)| **seconds >= 0.5 && !is_claimed(label))
        .map(|(label, seconds)| (*label, *seconds))
        .collect();
    let total: f64 = entries.iter().map(|(_, seconds)| *seconds).sum();
    if total < SLOWDOWN_ENOUGH {
        return None;
    }
    entries.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let (top_cause, top_seconds) = entries[0];
    let breakdown = entries
        .iter()
        .take(3)
        .map(|(cause, seconds)| format!("{cause} {}", duration_label(*seconds)))
        .collect::<Vec<_>>()
        .join(", ");
    let step = if top_cause == Cause::Stall.label() {
        "Check the runtime log around the stalls for pauses, KV eviction, or backend errors."
    } else if top_cause == Cause::GpuPowerDrop.label() {
        crate::diagnosis::CHECK_GPU_POWER
    } else if top_cause == Cause::KvPressure.label() {
        crate::diagnosis::CHECK_KV_PRESSURE
    } else if top_cause == Cause::KvPreemption.label() {
        "Give the runtime more KV cache memory or reduce concurrent requests to avoid recomputation."
    } else if top_cause == Cause::Paging.label()
        || top_cause == Cause::Compression.label()
        || top_cause == Cause::MemoryPressure.label()
        || top_cause == Cause::MetalMemory.label()
        || top_cause == Cause::ModelMemory.label()
    {
        "Free memory, lower context length, or use a smaller quantisation to prevent memory contention."
    } else if top_cause == Cause::DiskIo.label() {
        "Check runtime disk reads and SSD cache latency during generation."
    } else if top_cause == Cause::Cpu.label() {
        "Check that all layers stay on GPU and inspect runtime CPU load."
    } else {
        "Inspect the Journal and Diagnostics around the slowdowns to isolate the bottleneck."
    };
    Some(Limit {
        id: "slowdowns",
        title: format!("Throughput slowed ({top_cause})"),
        headline: format!(
            "slowdowns cost {} ({top_cause} {})",
            duration_label(total),
            duration_label(top_seconds)
        ),
        what: format!(
            "Measured throughput drops and stalls cost {} of work this session: {breakdown}.",
            duration_label(total)
        ),
        cost: format!("≈{} of work lost", duration_label(total)),
        lost_s: Some(total),
        wait_share: None,
        step: step.to_owned(),
        measured: "from measured generation and prefill drops against the live baseline".into(),
        informational: false,
    })
}

/// What answers side by side cost each other and buy the server.
fn sharing(inputs: &Inputs) -> Option<Limit> {
    if inputs.alone.len() < SHARING_ENOUGH || inputs.together.len() < SHARING_ENOUGH {
        return None;
    }
    let (alone, together) = (median(inputs.alone)?, median(inputs.together)?);
    Some(Limit {
        id: "sharing",
        title: "Answers share the model".into(),
        headline: format!(
            "answers at once write {together:.0} tok/s together, {alone:.0} alone"
        ),
        what: format!(
            "With two or more answers at once the server writes a median {together:.0} tok/s, against {alone:.0} with one: {}.",
            if together > alone {
                "more in all, less for each"
            } else {
                "no more in all, and less for each"
            }
        ),
        cost: String::new(),
        lost_s: None,
        wait_share: None,
        step: if together > alone {
            "Nothing to fix: it is the trade of running sessions together.".into()
        } else {
            "Running answers one at a time loses nothing here.".into()
        },
        measured: format!(
            "from {} seconds with one answer and {} with more",
            inputs.alone.len(),
            inputs.together.len()
        ),
        informational: true,
    })
}

/// The list as text, for the session summary and the static report: each
/// finding's title and cost, what was measured, and the step.
pub(crate) fn text_lines(limits: &[Limit]) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, limit) in limits.iter().enumerate() {
        lines.push(match limit.cost.as_str() {
            "" => format!("  {}. {}", index + 1, limit.title),
            cost => format!("  {}. {} · {cost}", index + 1, limit.title),
        });
        lines.push(format!("     {}", limit.what));
        lines.push(format!("     → {}", limit.step));
    }
    lines
}

#[cfg(test)]
#[path = "tests/limits.rs"]
mod tests;
