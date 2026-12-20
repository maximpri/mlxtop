// SPDX-License-Identifier: MIT
//! Separate measured problems from high resource use during normal work.
use crate::domain::{CorrelationCause, Sample, ThroughputDirection, Tone};
use crate::formatting::{
    bytes, count, llm_generation_rate_label, percent_u8, pressure_state_label, rate,
};

/// Shared remediation advice referenced across `diagnosis`, `limits`, and
/// `gpu_findings` so every view gives consistent actionable guidance.
pub(crate) const REMEDIATION_KV_FULL: &str = "The KV cache was full, so requests were recomputed: give the runtime more KV memory, or run fewer requests at once.";
pub(crate) const REMEDIATION_FREE_MEMORY: &str = "Free memory; stop unused models or apps.";
pub(crate) const REMEDIATION_REDUCE_MODELS: &str = "Reduce active models; recheck swap-out.";
pub(crate) const REMEDIATION_REDUCE_CONCURRENCY: &str = "If paging persists, reduce concurrency.";

/// Typed classification of the host's current `sample.impact` state, replacing
/// scattered string comparisons across `diagnosis.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostState {
    MemoryBottleneck,
    MemoryStress,
    SwapThrashing,
    HeavyPaging,
    PageInRecovery,
    PagingActive,
    WatchPaging,
    CompressionActive,
    ThermalLimit,
    Sampling,
    DataLimited,
    Healthy,
}

impl HostState {
    pub(crate) fn from_sample(sample: &Sample) -> Self {
        if sample.pressure == "RED" {
            return Self::MemoryBottleneck;
        }
        match sample.impact.as_str() {
            "MEMORY BOTTLENECK" => Self::MemoryBottleneck,
            "MEMORY STRESS" => Self::MemoryStress,
            "SWAP THRASHING" => Self::SwapThrashing,
            "HEAVY PAGING" => Self::HeavyPaging,
            "PAGE-IN RECOVERY" => Self::PageInRecovery,
            "PAGING ACTIVE" => Self::PagingActive,
            "WATCH PAGING" => Self::WatchPaging,
            "COMPRESSION ACTIVE" => Self::CompressionActive,
            "THERMAL LIMIT" => Self::ThermalLimit,
            "SAMPLING" => Self::Sampling,
            "DATA LIMITED" => Self::DataLimited,
            _ => Self::Healthy,
        }
    }

    pub(crate) fn is_critical(self) -> bool {
        matches!(
            self,
            Self::MemoryBottleneck | Self::SwapThrashing | Self::HeavyPaging | Self::PageInRecovery
        )
    }

    pub(crate) fn verdict_and_action(self) -> Option<(Verdict, &'static str, &'static str)> {
        match self {
            Self::MemoryBottleneck => Some((
                Verdict::MemoryBottleneck,
                "MEMORY BOTTLENECK",
                REMEDIATION_FREE_MEMORY,
            )),
            Self::MemoryStress => Some((
                Verdict::MemoryStress,
                "MEMORY STRESS",
                REMEDIATION_FREE_MEMORY,
            )),
            Self::SwapThrashing => Some((
                Verdict::SwapThrashing,
                "SWAP THRASHING",
                REMEDIATION_REDUCE_MODELS,
            )),
            Self::HeavyPaging => Some((
                Verdict::HeavyPaging,
                "HEAVY PAGING",
                REMEDIATION_REDUCE_MODELS,
            )),
            Self::PageInRecovery => Some((
                Verdict::PageInRecovery,
                "PAGE-IN RECOVERY",
                "Let page-ins settle before adding work.",
            )),
            Self::PagingActive => Some((
                Verdict::PagingActive,
                "PAGING ACTIVE",
                REMEDIATION_REDUCE_CONCURRENCY,
            )),
            Self::WatchPaging => Some((
                Verdict::WatchPaging,
                "WATCH PAGING",
                REMEDIATION_REDUCE_CONCURRENCY,
            )),
            Self::CompressionActive => Some((
                Verdict::CompressionActive,
                "COMPRESSION ACTIVE",
                "Check whether paging also rises.",
            )),
            Self::ThermalLimit => Some((
                Verdict::ThermalLimit,
                "THERMAL LIMIT",
                "Reduce concurrency; recheck thermals.",
            )),
            Self::Sampling | Self::DataLimited | Self::Healthy => None,
        }
    }
}

/// The line under a verdict while no usual speed is known yet.
const NO_BASELINE_YET: &str = "Waiting for a live throughput baseline.";

pub(crate) struct Finding {
    /// What the verdict is, by name; `title` says it in words.
    pub verdict: Verdict,
    pub title: String,
    pub evidence: String,
    pub context: String,
    pub next: String,
    pub actionable: bool,
    pub tone: Tone,
}

/// The verdict by name, for a program to match where a person reads the
/// title. One name per kind of headline; the title can carry more (which
/// GPU, how many requests, whether the runtime is remote).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verdict {
    /// Nothing limits the work and memory pressure is normal.
    Healthy,
    /// Nothing measured limits the work, but pressure is not reported normal.
    NoBottleneck,
    /// The first sample: rates need a second one.
    CollectingBaseline,
    /// Some of the host's counters could not be read.
    CountersIncomplete,
    GenerationSlowed,
    PrefillSlowed,
    GenerationStalled,
    RequestsWaiting,
    /// A request has waited ten seconds or more for its first token: in
    /// the runtime's queue, or in the prompt phase with no token read.
    FirstTokenWait,
    /// The runtime reads the model's weights from disk in half or more of
    /// its answering seconds and answers at least 15% slower in them.
    WeightsFromDisk,
    MemoryBottleneck,
    MemoryStress,
    SwapThrashing,
    HeavyPaging,
    PageInRecovery,
    PagingActive,
    WatchPaging,
    CompressionActive,
    ThermalLimit,
    /// Part or all of the model runs on the CPU although a GPU is present.
    CpuOffload,
    VramFull,
    GpuThrottled,
}

/// What to change for a measured slowdown, by its cause, with the readings
/// that make it worth changing: advice a person can act on, not a category.
pub(crate) fn slowdown_next_step(sample: &Sample) -> String {
    let lead = &sample.correlation.lead;
    // What RAM can still take before swapping, when the OS reports it:
    // ` (4.3 GiB before swapping)`.
    let headroom = crate::memory_composition::segments(sample)
        .map(|sizes| {
            format!(
                " ({} before swapping)",
                bytes(crate::memory_headroom::left(sizes))
            )
        })
        .unwrap_or_default();
    let blamed = |cause| sample.correlation.unusual.contains(&cause);
    match sample.correlation.cause {
        CorrelationCause::Paging => format!(
            "The model no longer fits in RAM{headroom}: close other apps or models, or use a smaller quant."
        ),
        CorrelationCause::Compression => {
            "macOS is compressing memory to make room: free memory before paging starts.".into()
        }
        CorrelationCause::MemoryPressure => format!(
            "Memory is under pressure{headroom}: close other apps or models, or shorten the context."
        ),
        CorrelationCause::ModelMemory | CorrelationCause::MetalMemory => wired_limit_step(sample)
            .unwrap_or_else(|| {
                "The model's memory is near its ceiling: shorten the context or lower concurrency."
                    .into()
            }),
        // A card holding its clocks down for heat: its cooling, not the Mac's.
        CorrelationCause::Thermal if crate::gpu::heat_limited(&sample.gpus) => {
            crate::gpu_findings::heat_step(sample)
        }
        CorrelationCause::Thermal => match sample.system_power_mw {
            Some(milliwatts) => format!(
                "macOS is limiting speed for heat at {:.0} W: improve airflow, or run fewer requests at once.",
                milliwatts as f64 / 1000.0
            ),
            None => "macOS is limiting speed for heat: improve airflow, or run fewer requests at once.".into(),
        },
        // The engine stopped with nothing on the host running differently
        // from when it was fast: the reason is inside the runtime.
        CorrelationCause::Stall
            if sample.correlation.unusual.is_empty()
                && (sample.correlation.gpu_idle_at_stall || lead.contains("GPU idle")) =>
        {
            "Token output paused while the GPU was idle. Check the runtime log at this time.".into()
        }
        CorrelationCause::KvPreemption => REMEDIATION_KV_FULL.into(),
        CorrelationCause::Stall if blamed(CorrelationCause::KvPreemption) => {
            REMEDIATION_KV_FULL.into()
        }
        CorrelationCause::Stall if blamed(CorrelationCause::DiskIo) => {
            "Disk activity coincided with the pause. Check the runtime and disk readings if it repeats.".into()
        }
        CorrelationCause::DiskIo if lead.contains("disk ") || lead.contains("SSD cache") => {
            format!("Disk activity coincided with the slowdown ({lead}). Check disk latency during the next occurrence.")
        }
        CorrelationCause::DiskIo => format!(
            "The runtime used its disk mid-answer ({lead}): check what it reads, and that disk's speed."
        ),
        CorrelationCause::Stall => "Check the runtime log if the pause repeats.".into(),
        CorrelationCause::ConcurrentPrefill
            if sample.correlation.stale_reason || lead.ends_with(" earlier") =>
        {
            "A prompt was read beside this answer: expected; its speed comes back on its own.".into()
        }
        CorrelationCause::ConcurrentPrefill => {
            "A prompt is being read beside this answer: expected; it recovers when the prompt is read.".into()
        }
        CorrelationCause::Queueing => format!(
            "{} waiting: each answer slows as more run at once; lower the client's concurrency if latency matters more than throughput.",
            match sample.llm_waiting_requests.filter(|waiting| *waiting > 0) {
                Some(1) => "A request is".to_owned(),
                Some(waiting) => format!("{waiting} requests are"),
                None => "Requests are".to_owned(),
            }
        ),
        CorrelationCause::Cpu => {
            "The runtime is busy on the CPU: check that the model runs on the GPU, and for tokenizer or sampling work.".into()
        }
        CorrelationCause::GpuIdle => {
            "The GPU is waiting on the runtime: check its CPU and disk work beside it.".into()
        }
        CorrelationCause::DraftAcceptance => {
            "The draft model is guessing worse on this text: the machine is not the limit; a better-matched draft, or none, may be faster.".into()
        }
        // The finding is the sentence itself: below earlier runs, and
        // the update between them where there was one.
        CorrelationCause::EarlierRuns => match &sample.correlation.earlier {
            Some(below) => format!("{}.", below.sentence()),
            None => {
                "This model now generates below its usual from earlier sessions at this depth."
                    .into()
            }
        },
        CorrelationCause::None if sample.correlation.phase == crate::domain::Phase::Prefill => {
            "Compare prompt depth and cache reuse with earlier requests.".into()
        }
        // Judged per verify pass, how well the draft guesses is already
        // allowed for: the passes themselves ran slower.
        CorrelationCause::None if judged_per_pass(sample) => {
            "Nothing on the machine explains it, and it is slower per verify pass, so not the text: the runtime or its draft model; check the runtime's log at this time.".into()
        }
        CorrelationCause::None => {
            "Nothing on the machine explains it: the text, the draft model or the runtime itself; check the runtime's log at this time.".into()
        }
    }
}

/// Whether generation speed was judged per verify pass: the runtime counts
/// the tokens each pass emits, so the draft's guessing is allowed for.
fn judged_per_pass(sample: &Sample) -> bool {
    sample.correlation.phase == crate::domain::Phase::Generation
        && sample
            .llm_tokens_per_pass
            .is_some_and(|tokens| tokens.is_finite() && tokens >= 1.0)
}

/// The wired-limit advice for Diagnostics, unless the assessment's next
/// step, `next`, already gives it.
pub(crate) fn wired_limit_note(sample: &Sample, next: &str) -> Option<String> {
    wired_limit_step(sample).filter(|step| step != next)
}

/// The wired-limit advice, once GPU memory reaches 90% of the kernel's GPU
/// wired limit (`iogpu.wired_limit_mb`, or the runtime's report of it) or
/// of Metal's recommended working set: where mlx-lm warns that generation
/// "can be slow". Metal's own count of GPU memory is held against the
/// nearer limit, else wired RAM, which bounds it.
pub(crate) fn wired_limit_step(sample: &Sample) -> Option<String> {
    let used = sample.gpu_in_use.unwrap_or(sample.wired);
    let (limit, working_set) = [
        (sample.metal.resource_limit, false),
        (sample.mlx.recommended_working_set, true),
    ]
    .into_iter()
    .filter_map(|(limit, working_set)| Some((limit.filter(|limit| *limit > 0)?, working_set)))
    .filter(|(limit, _)| used.saturating_mul(10) >= limit.saturating_mul(9))
    .min_by_key(|(limit, _)| *limit)?;
    let reading = if sample.gpu_in_use.is_some() {
        "GPU memory"
    } else {
        "Wired memory"
    };
    let (used, limit) = (bytes(used), bytes(limit));
    Some(if working_set {
        format!("{reading} is {used} of Metal's {limit} recommended working set, where MLX warns that generation can be slow: raise iogpu.wired_limit_mb (sudo sysctl iogpu.wired_limit_mb=…) or shorten the context.")
    } else {
        format!("{reading} is {used} of the {limit} GPU limit, where MLX warns that generation can be slow: raise it (sudo sysctl iogpu.wired_limit_mb=…) or shorten the context.")
    })
}

/// The verdict the screen shows for `sample`: its headline, evidence and
/// next step, as the Overview strip, Diagnostics, `--once` and the JSON
/// snapshot all say it.
pub(crate) fn assess(sample: &Sample) -> Finding {
    let mut finding = assess_observation(sample);
    if sample.llm_remote {
        if finding.verdict == Verdict::RequestsWaiting {
            finding.title = format!("Remote runtime: {}", finding.title);
            finding.evidence = "Remote request queue".into();
        } else {
            finding.title = format!("Local host: {}", finding.title);
            if !finding.actionable {
                finding.next = "Remote inference is not correlated with local hardware.".into();
            }
        }
    }
    finding
}

/// The verdict as the dashboard shows it, having watched the run:
/// `assess`, and what the run's decode record adds to a healthy one.
pub(crate) fn assess_run(sample: &Sample, decode: &crate::efficiency::Record) -> Finding {
    let mut finding = assess(sample);
    if let Some(note) = decode_note(sample, decode, &finding) {
        finding.next = note;
    }
    if finding.verdict == Verdict::Healthy && live_rate(sample) && !sample.llm_remote {
        let insight = &sample.correlation;
        let (phase, speed) = match insight.phase {
            crate::domain::Phase::Generation => ("Generation", sample.llm_generation_tps),
            crate::domain::Phase::Prefill => ("Prefill", sample.llm_prefill_tps),
        };
        if insight.slow && !insight.is_material_drop() {
            finding.title = format!("{phase} below usual · checking");
            finding.evidence.clear();
            finding.tone = Tone::Muted;
        } else if insight.usual_speed.is_none() && insight.direction == ThroughputDirection::Unknown
        {
            finding.title = LEARNING_TITLE.into();
            if let Some((have, need)) = insight.baseline_progress {
                let ceiling = crate::efficiency::of_sample(sample)
                    .filter(|est| !est.draft)
                    .map(|est| format!(" · est. ceiling ~{:.0} tok/s", est.ceiling()))
                    .unwrap_or_default();
                finding.next = format!("Learning baseline ({have}/{need} samples){ceiling}");
            } else if finding.next == NO_BASELINE_YET {
                // The title says it: no second line repeating it.
                finding.next.clear();
            }
        }
        if let (Some(speed), Some((usual, _))) = (speed, insight.usual_speed) {
            if finding.next.is_empty() && usual > 0.0 {
                let pct = (speed / usual * 100.0).round();
                finding.next = format!("{phase} {speed:.1} tok/s · {pct:.0}% of {usual:.1} usual");
            }
        }
    }
    finding
}

/// Lead with the request phase when the host has no actionable finding.
/// Whose answer and whose prompt share the model now, by request number:
/// `#4's answer beside #5's prompt`. `None` unless both are known requests.
fn sharing_requests(sample: &Sample, history: &crate::request_history::History) -> Option<String> {
    let label = |request: &crate::domain::RequestUsage| {
        history
            .entry_for(request)
            .map(|entry| history.entry_name(entry))
    };
    let running = || {
        sample
            .llm_requests
            .iter()
            .filter(|request| !request.completed && !request.queued)
    };
    let answering = running()
        .filter(|request| request.prefilled.is_none() && request.output.is_some())
        .find_map(label)?;
    let reading = running()
        .filter(|request| request.prefilled.is_some())
        .find_map(label)?;
    Some(format!("{answering}'s answer beside {reading}'s prompt"))
}

/// One request before its first token that has waited long for it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Waiting {
    /// Its conversation's letter where conversations are named, else its number.
    pub(crate) name: String,
    /// Seconds since polls first saw it, all of them before a first token.
    pub(crate) seconds: f64,
    /// Seconds reading its prompt alone would take, where its prompt is being
    /// read beside others; `None` for a request waiting its turn.
    pub(crate) alone: Option<f64>,
}

impl Waiting {
    /// `A 44s (≈12s alone)`, `queued 22s`.
    pub(crate) fn label(&self) -> String {
        let seconds = crate::formatting::duration_label(self.seconds);
        match self.alone {
            Some(alone) => format!(
                "{} {seconds} (≈{} alone)",
                self.name,
                crate::formatting::duration_label(alone.max(1.0))
            ),
            None => format!("{} {seconds}", self.name),
        }
    }
}

/// The requests in `sample` whose first token has been held up long and
/// that still have none, the longest first: waiting ten seconds or more in
/// the runtime's queue or in the prompt phase with no token read
/// ([`crate::request_history::WAITING_AFTER`]), or reading a prompt beside
/// others for ten seconds or more and twice what reading it alone takes. A
/// prompt read at the model's own speed is not waiting, however long it is.
/// Requests the runtime counts as waiting but does not list are one item,
/// `queued`, by the longest of their waits.
pub(crate) fn first_token_waits(
    sample: &Sample,
    history: &crate::request_history::History,
) -> Vec<Waiting> {
    if !sample.llm_fresh() {
        return Vec::new();
    }
    let mut waits: Vec<Waiting> = Vec::new();
    for request in sample
        .llm_requests
        .iter()
        .filter(|request| !request.completed && (request.queued || request.prefilled.is_some()))
    {
        let Some(entry) = history.entry_for(request) else {
            continue;
        };
        if !entry.long_first_token_wait() {
            continue;
        }
        let name = history.entry_name(entry);
        let seconds = entry.timing.first_token();
        // Waiting its turn says so by itself; a prompt read slowly says what
        // reading it alone takes.
        let alone = entry
            .alone
            .filter(|_| entry.timing.waited() < crate::request_history::LONG_WAIT);
        match waits.iter_mut().find(|wait| wait.name == name) {
            Some(wait) if seconds > wait.seconds => {
                wait.seconds = seconds;
                wait.alone = alone;
            }
            Some(_) => {}
            None => waits.push(Waiting {
                name,
                seconds,
                alone,
            }),
        }
    }
    let unlisted: Vec<f64> = sample
        .llm_observed_at
        .map(|now| history.unlisted_waits(now))
        .unwrap_or_default()
        .into_iter()
        .filter(|waited| *waited >= crate::request_history::LONG_WAIT)
        .collect();
    if let Some(longest) = unlisted.iter().copied().reduce(f64::max) {
        waits.push(Waiting {
            name: if unlisted.len() == 1 {
                "queued".to_owned()
            } else {
                format!("{} queued", unlisted.len())
            },
            seconds: longest,
            alone: None,
        });
    }
    waits.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    waits
}

/// `n thing(s)`.
fn counted(n: usize, thing: &str) -> String {
    format!("{n} {thing}{}", if n == 1 { "" } else { "s" })
}

/// Replaces a calm verdict with the first-token wait, when a request has
/// waited ten seconds or more for its first token: who waits and how long,
/// what the server is doing meanwhile as the sample shows it (no cause is
/// claimed), and the one step the measurements support. A warning or a
/// fault keeps the line: it is the more urgent thing to read. Returns
/// whether it took the line.
pub(crate) fn first_token_wait(
    finding: &mut Finding,
    sample: &Sample,
    history: &crate::request_history::History,
) -> bool {
    if matches!(finding.tone, Tone::Yellow | Tone::Red) {
        return false;
    }
    let waits = first_token_waits(sample, history);
    if waits.is_empty() {
        return false;
    }
    let shown: Vec<String> = waits.iter().take(3).map(Waiting::label).collect();
    let more = waits.len().saturating_sub(shown.len());
    finding.verdict = Verdict::FirstTokenWait;
    finding.tone = Tone::Yellow;
    finding.actionable = true;
    finding.title = format!(
        "Waiting for first token · {}{}",
        shown.join(" · "),
        if more > 0 {
            format!(" · +{more}")
        } else {
            String::new()
        }
    );
    // What the server is doing while they wait, as this sample lists it.
    let running = || {
        sample
            .llm_requests
            .iter()
            .filter(|request| !request.completed)
    };
    let waiting = running()
        .filter(|request| {
            history
                .entry_for(request)
                .is_some_and(|entry| entry.waiting())
        })
        .count();
    let reading = running()
        .filter(|request| !request.queued && request.prefilled.is_some())
        .filter(|request| {
            !history
                .entry_for(request)
                .is_some_and(|entry| entry.waiting())
        })
        .count();
    let answering = running()
        .filter(|request| !request.queued && request.prefilled.is_none())
        .count();
    // Requests the runtime counts as queued without listing them.
    let waiting = waiting + history.unlisted.len();
    // Prompts read slowly beside each other: they wait for each other.
    let shared = waits.iter().any(|wait| wait.alone.is_some());
    let before_first = reading + waiting;
    finding.evidence = if shared && waiting == 0 {
        format!(
            "{} read at once{}",
            counted(reading, "prompt"),
            if answering > 0 {
                format!(" beside {}", counted(answering, "answer"))
            } else {
                String::new()
            }
        )
    } else if answering > 0 {
        let waiting = waiting.max(1);
        format!(
            "{} waiting while {} {} written",
            counted(waiting, "prompt"),
            counted(answering, "answer"),
            if answering == 1 { "is" } else { "are" }
        )
    } else if reading > 0 {
        let waiting = waiting.max(1);
        format!(
            "{} waiting while {} {} read",
            counted(waiting, "prompt"),
            counted(reading, "prompt"),
            if reading == 1 { "is" } else { "are" }
        )
    } else {
        let waiting = waiting.max(1);
        format!("{} waiting · none being read", counted(waiting, "prompt"))
    };
    // With nothing read and nothing written, what the machine shows: an
    // idle GPU, and the runtime's own disk reads.
    let idle_gpu = sample.gpu_util.is_some_and(|gpu| gpu < 10);
    let reads = sample
        .disk
        .read
        .filter(|rate| *rate >= crate::analysis::DISK_ACTIVE_RATE);
    let seen = match (answering == 0 && reading == 0, idle_gpu, reads) {
        (true, true, Some(read)) => format!(
            "The GPU is idle while the runtime reads {} from disk. ",
            rate(read)
        ),
        (true, true, None) => "The GPU is idle while they wait. ".to_owned(),
        _ => String::new(),
    };
    // Fewer at once is the step the measurements support: first tokens came
    // sooner with fewer conversations sharing the model.
    let several = running().count() > 1 || history.conversations.several();
    finding.next = format!(
        "{seen}{}",
        if shared && before_first > 1 {
            format!(
                "{before_first} requests are sending prompts at once; each waits for the others. Fewer at once, or a smaller first prompt, gets first tokens sooner."
            )
        } else if shared {
            "Its prompt is read beside the answers being written. Fewer at once, or a smaller first prompt, gets the first token sooner.".to_owned()
        } else if several {
            "Fewer requests at once shortens the wait.".to_owned()
        } else {
            "Check the runtime's log if it repeats.".to_owned()
        }
    );
    true
}

/// The least share of answering seconds that read weights from disk for
/// the disk to be what limits the answers.
pub(crate) const WEIGHTS_FROM_DISK_SHARE: f64 = 0.5;
/// How much slower those seconds must be than the others: 15%.
pub(crate) const WEIGHTS_FROM_DISK_SPEED: f64 = 0.85;

/// A model that does not fit in memory: while it answers, the runtime reads
/// its weights from disk in at least half of the answering seconds, and
/// answers at least 15% slower in those seconds than in the others. mlxtop
/// measures both speeds, so the line gives them. It takes a calm line only:
/// a warning, a fault, a wait for a first token or conversations sharing the
/// model are the more urgent things to read. Returns whether it took the
/// line.
pub(crate) fn weights_from_disk(
    finding: &mut Finding,
    sample: &Sample,
    reads: &std::collections::VecDeque<crate::domain::DecodeRead>,
) -> bool {
    if matches!(finding.tone, Tone::Yellow | Tone::Red)
        || sample.correlation.is_sharing()
        || !sample.llm_fresh()
        || !sample.llm_generation_tps_live
        || sample.llm_remote
    {
        return false;
    }
    let Some((share, Some(disk), Some(memory))) = crate::cache_impact::weights(reads) else {
        return false;
    };
    if share < WEIGHTS_FROM_DISK_SHARE || memory <= 0.0 || disk > memory * WEIGHTS_FROM_DISK_SPEED {
        return false;
    }
    finding.verdict = Verdict::WeightsFromDisk;
    finding.tone = Tone::Yellow;
    finding.actionable = true;
    finding.title =
        format!("Weights read from disk while answering · {disk:.0} vs {memory:.0} tok/s");
    finding.evidence = format!("{:.0}% of answering time", share * 100.0);
    finding.next = "The model does not all fit in memory, so the runtime reads part of it from disk as it answers. A smaller model or quantisation keeps it in memory.".into();
    true
}

/// The Overview's verdict: what is happening now, and under a calm one
/// what limited the run most, with the key that lists the rest. A
/// warning, a fault, a wait or a prompt being read keeps its own line: the
/// run's findings wait for a calm moment.
/// The step under a memory verdict, from what is measured: what models
/// have left, and the prompt being read when one is (the usual cause of a
/// sudden shortage on a machine that serves one model), instead of a
/// generic "free memory".
fn memory_step(finding: &mut Finding, sample: &Sample) {
    if !matches!(
        finding.verdict,
        Verdict::MemoryStress | Verdict::MemoryBottleneck | Verdict::CompressionActive
    ) {
        return;
    }
    let room = sample.memory_use_label();
    let reading = sample
        .llm_requests
        .iter()
        .filter(|request| !request.completed && !request.queued && request.prefilled.is_some())
        .map(|request| request.prompt)
        .max()
        .filter(|prompt| *prompt > 0);
    finding.next = match reading {
        Some(prompt) => format!(
            "{room} · a {} prompt is being read: a smaller context or a smaller model keeps the OS from compressing and swapping.",
            crate::formatting::compact_tokens(prompt)
        ),
        None => format!(
            "{room}: a smaller context or a smaller model keeps the OS from compressing and swapping; so does quitting other apps."
        ),
    };
}

pub(crate) fn assess_overview(view: &crate::collector::CollectorView) -> Finding {
    let mut finding = assess_overview_unheld(view);
    view.title_hold.apply(&mut finding);
    finding
}

const HEALTHY_TITLE: &str = "Healthy · no bottleneck";
const LEARNING_TITLE: &str = "Host healthy · learning usual speed";

/// How long a different healthy title must be the sample's own before it
/// takes the place of the one shown: the healthy titles follow each
/// sample's reading, and a reading that wobbles would switch them every
/// second or two while nothing is wrong.
pub(crate) const HEALTHY_TITLE_HOLD_SECONDS: u64 = 5;

/// The healthy titles a reading moves between while nothing is wrong:
/// healthy, learning the usual speed, and a speed below usual being checked.
fn healthy_variant(verdict: Verdict, title: &str) -> bool {
    verdict == Verdict::Healthy
        && (title == HEALTHY_TITLE
            || title == LEARNING_TITLE
            || title.ends_with(" below usual · checking"))
}

/// The healthy title the Overview shows, kept steady: another healthy
/// title takes its place only once the samples have given it for
/// `HEALTHY_TITLE_HOLD_SECONDS`, and once a usual speed is known the title
/// no longer says it is being learned. Any other verdict shows at once.
#[derive(Clone, Debug, Default)]
pub(crate) struct TitleHold {
    /// The healthy title shown, with its tone.
    shown: Option<(String, Tone)>,
    /// A different healthy title the samples give, and when they began to.
    pending: Option<(String, Tone, std::time::SystemTime)>,
    /// A usual speed has been known in this run.
    usual_known: bool,
}

impl TitleHold {
    /// Follows the verdict `unheld` the sample at `at` gives.
    pub(crate) fn observe(&mut self, unheld: &Finding, sample: &Sample, at: std::time::SystemTime) {
        self.usual_known |= sample.correlation.usual_speed.is_some();
        // Learning ends with the first usual speed, not five seconds on.
        if let Some((shown, _)) = &mut self.shown {
            if self.usual_known && shown == LEARNING_TITLE {
                *shown = HEALTHY_TITLE.into();
            }
        }
        let title = self.unlearned(&unheld.title);
        if !healthy_variant(unheld.verdict, title) {
            self.shown = None;
            self.pending = None;
            return;
        }
        let title = (title.to_owned(), unheld.tone);
        match &self.shown {
            None => self.shown = Some(title),
            Some(shown) if *shown == title => self.pending = None,
            // Learning begins with the runtime's first live rate, which the
            // first samples come before: news, not a wobble.
            Some((shown, _)) if shown == HEALTHY_TITLE && title.0 == LEARNING_TITLE => {
                self.shown = Some(title);
                self.pending = None;
            }
            Some(_) => match &self.pending {
                Some((pending, tone, since)) if (pending, tone) == (&title.0, &title.1) => {
                    let held = at.duration_since(*since).unwrap_or_default();
                    if held.as_secs() >= HEALTHY_TITLE_HOLD_SECONDS {
                        self.shown = Some(title);
                        self.pending = None;
                    }
                }
                _ => self.pending = Some((title.0, title.1, at)),
            },
        }
    }

    /// Once a usual speed is known, a healthy host is said to be healthy,
    /// not to be learning.
    fn unlearned<'a>(&self, title: &'a str) -> &'a str {
        if self.usual_known && title == LEARNING_TITLE {
            HEALTHY_TITLE
        } else {
            title
        }
    }

    /// Puts the title held on `finding`, when it is a healthy one.
    pub(crate) fn apply(&self, finding: &mut Finding) {
        finding.title = self.unlearned(&finding.title).to_owned();
        if !healthy_variant(finding.verdict, &finding.title) {
            return;
        }
        if let Some((title, tone)) = &self.shown {
            finding.title.clone_from(title);
            finding.tone = *tone;
        }
    }
}

/// The Overview's verdict for the sample `view` holds, before the healthy
/// title is held steady.
pub(crate) fn assess_overview_unheld(view: &crate::collector::CollectorView) -> Finding {
    let mut finding = assess_now(view);
    memory_step(&mut finding, &view.current);
    // A calm verdict leaves the line for what limits the server.
    let calm = (finding.verdict == Verdict::Healthy && finding.tone == Tone::Green)
        || (finding.verdict == Verdict::RequestsWaiting && finding.tone == Tone::Muted);
    if calm {
        if let Some(line) = crate::limits::overview_line(&crate::limits::of(view)) {
            finding.next = line;
        }
    }
    finding
}

/// The verdict for the sample `view` holds, as the run has watched it.
fn assess_now(view: &crate::collector::CollectorView) -> Finding {
    let sample = &view.current;
    let mut finding = assess_run(sample, &view.run.decode);
    // Sharing the model, with the request numbers named where they are known:
    // `#4's answer beside #5's prompt`.
    if sample.correlation.is_sharing() {
        if let Some(who) = sharing_requests(sample, &view.request_history) {
            finding.evidence = finding.evidence.replacen(SHARING, &who, 1);
        }
    }
    // A request that has waited long for its first token leads a calm line.
    if first_token_wait(&mut finding, sample, &view.request_history) {
        return finding;
    }
    // A model partly on disk: answers are slower whenever its weights are
    // read back, which the cache panel's weights row measures.
    if weights_from_disk(&mut finding, sample, &view.decode_reads) {
        return finding;
    }
    if !matches!(
        finding.verdict,
        Verdict::Healthy | Verdict::NoBottleneck | Verdict::CollectingBaseline
    ) || !sample.llm_fresh()
    {
        return finding;
    }
    let running = sample
        .llm_requests
        .iter()
        .filter(|r| !r.completed && !r.queued);
    // A live rate of zero is an idle engine's reading, not work under way:
    // Splash reports both rates live at 0 once its requests are done.
    let moving = |rate: Option<f64>, live: bool| live && rate.is_some_and(|rate| rate > 0.0);
    let generating = running
        .clone()
        .any(|r| r.prefilled.is_none() && r.output.is_some())
        || moving(sample.llm_generation_tps, sample.llm_generation_tps_live);
    let prefill = running.filter(|r| r.prefilled.is_some()).max_by(|a, b| {
        let elapsed = |r| {
            view.request_history
                .entry_for(r)
                .map_or(0.0, |e| e.timing.first_token())
        };
        elapsed(a).total_cmp(&elapsed(b))
    });
    if prefill.is_none()
        && sample.llm_status != "prefilling"
        && !moving(sample.llm_prefill_tps, sample.llm_prefill_tps_live)
    {
        return finding;
    }

    let label = if generating {
        "Reading prompt + generating"
    } else {
        "Reading prompt"
    };
    finding.title = match prefill.and_then(|r| view.request_history.entry_for(r)) {
        Some(entry) if entry.timing.first_token() >= 1.0 => {
            let elapsed = entry.timing.first_token().floor();
            let elapsed = crate::formatting::duration_label(elapsed);
            if entry.from_arrival {
                format!("{label} · {elapsed} before first token")
            } else {
                format!("{label} · ≥{elapsed} observed")
            }
        }
        _ => format!("{label} · before first token"),
    };
    finding.evidence.clear();
    finding.tone = Tone::Cyan;
    let left = prefill.and_then(|r| {
        r.prefilled
            .and_then(|n| (r.prompt > 0).then(|| r.prompt.saturating_sub(n)))
    });
    let mut details = vec![match left {
        Some(left) => format!(
            "{} prompt tokens left",
            crate::formatting::token_count(left)
        ),
        None => "Awaiting prompt size".into(),
    }];
    let dipped = sample.correlation.phase == crate::domain::Phase::Prefill
        && sample.correlation.slow
        && !sample.correlation.is_material_drop();
    if let Some(rate) = sample
        .llm_prefill_tps
        .filter(|rate| sample.llm_prefill_tps_live && rate.is_finite() && *rate > 0.0)
    {
        details.push(format!("Prefill {rate:.1} tok/s"));
        if let Some((usual, _)) = sample
            .correlation
            .usual_speed
            .filter(|_| sample.correlation.phase == crate::domain::Phase::Prefill)
        {
            details.push(format!("usual {usual:.1}"));
        }
        if dipped {
            details.push("checking speed dip".into());
        }
    }
    // The runtime's count of queued requests misses one that sits in its
    // prompt phase with nothing read: that one is waiting too.
    let stalled = sample
        .llm_requests
        .iter()
        .filter(|request| !request.completed)
        .any(|request| {
            view.request_history
                .entry_for(request)
                .is_some_and(|entry| entry.waiting())
        });
    if sample.llm_waiting_requests == Some(0) && !stalled {
        details.push("no requests waiting".into());
    }
    // The prefill speed, named: beside a live generation speed "current
    // speed" read as that one.
    if !sample.llm_prefill_tps_live {
        // Match the selected request's own counter estimate. The runtime
        // may have supplied progress without providing a timed rate.
        let estimated = prefill.and_then(|r| {
            view.request_history
                .prefill_requests
                .back()?
                .iter()
                .find(|(id, _)| id == &r.id)
                .map(|(_, rate)| *rate)
        });
        details.push(match estimated {
            Some(rate) if rate > 0 => format!("estimated {:.1} tok/s", rate as f64 / 10.0),
            Some(_) => "no new prompt tokens this poll".into(),
            None => "prefill speed not reported".into(),
        });
    }
    finding.next = details.join(" · ");
    finding
}

/// Under `✓ Healthy · no bottleneck`, while generation keeps its usual
/// speed and decode runs near the best this machine has reached with the
/// model: only the model's side can make it faster. An estimate, said as
/// one, and a note rather than a check: nothing is wrong.
fn decode_note(
    sample: &Sample,
    decode: &crate::efficiency::Record,
    finding: &Finding,
) -> Option<String> {
    let usual =
        sample.correlation.direction == ThroughputDirection::Flat && !sample.correlation.slow;
    if finding.verdict != Verdict::Healthy || !finding.next.is_empty() || !usual {
        return None;
    }
    let estimate = crate::efficiency::of_sample(sample)?;
    decode.near_best(sample, &estimate).then(|| {
        if estimate.draft {
            "Decode is near its estimated limit: fewer bytes/token or a better draft."
        } else {
            "Decode is near its estimated limit: fewer bytes/token or a draft model."
        }
        .into()
    })
}

/// Whether the sample's rate for the phase being judged is live and current.
fn live_rate(sample: &Sample) -> bool {
    let prefill = sample.correlation.phase == crate::domain::Phase::Prefill;
    sample.llm_fresh()
        && if prefill {
            sample.llm_prefill_tps_live
        } else {
            sample.llm_generation_tps_live
        }
}

/// What sharing the model is, before the Overview can name the conversations.
const SHARING: &str = "an answer beside a new prompt";

/// A measured slowdown or stall, written into `finding`. It leads the
/// headline over any host state that is not critical: the host reading it
/// coincides with is already its reason.
fn measured_slowdown(sample: &Sample, finding: &mut Finding) -> bool {
    let prefill = sample.correlation.phase == crate::domain::Phase::Prefill;
    if live_rate(sample) && !sample.llm_remote && sample.correlation.is_material_drop() {
        (finding.verdict, finding.title) = if sample.correlation.cause == CorrelationCause::Stall {
            (Verdict::GenerationStalled, "Generation stalled".into())
        } else if prefill {
            (Verdict::PrefillSlowed, "Prefill slowed".into())
        } else {
            (Verdict::GenerationSlowed, "Generation slowed".into())
        };
        finding.evidence = sample
            .correlation
            .summary
            .split(" · ")
            .next()
            .unwrap_or("")
            .to_owned();
        if let Some(seconds) = sample.correlation.stall_seconds {
            finding.evidence = format!("No output for {seconds:.0}s");
        }
        // A slowdown that has lasted says for how long.
        if let Some(episode) = sample
            .correlation
            .episode
            .filter(|episode| episode.seconds >= 5.0 && sample.correlation.stall_seconds.is_none())
        {
            finding.evidence = format!("{} for {:.0}s", finding.evidence, episode.seconds);
        }
        // The reason is whatever else is unusual at the same time; against
        // earlier runs, it is what the speed is compared with.
        finding.context = if sample.correlation.stall_seconds.is_some() {
            sample
                .correlation
                .lead
                .split_once(" · ")
                .map_or_else(String::new, |(_, context)| context.into())
        } else if sample.correlation.cause == CorrelationCause::EarlierRuns {
            "Usual from earlier sessions".into()
        } else if sample.correlation.lead.is_empty() {
            "Nothing else unusual".into()
        } else {
            format!("WITH {}", sample.correlation.lead)
        };
        finding.next = slowdown_next_step(sample);
        finding.actionable = true;
        finding.tone = sample.correlation.tone();
        // A prompt read beside an answer shares the model: expected, so it
        // is said as what is happening, in a neutral colour, not as a fault.
        // The Overview names the conversations when it knows them.
        if sample.correlation.is_sharing() {
            finding.title = "Sharing the model".into();
            finding.evidence = format!("{SHARING} · {}", finding.evidence);
            finding.actionable = false;
        }
        return true;
    }
    false
}

fn assess_observation(sample: &Sample) -> Finding {
    let paging = if sample.paging_measured() && sample.vm_available {
        rate(sample.paging_churn())
    } else {
        "—".into()
    };
    let gpu = if sample.has_discrete_gpus() {
        "GPU max"
    } else {
        "GPU"
    };
    let mut finding = Finding {
        verdict: Verdict::NoBottleneck,
        title: "No bottleneck established".into(),
        evidence: format!("{gpu} {} · paging {paging}", percent_u8(sample.gpu_util)),
        context: format!(
            "Pressure {} · thermal {}",
            pressure_state_label(sample),
            sample.thermal_display()
        ),
        next: NO_BASELINE_YET.into(),
        actionable: false,
        tone: Tone::Muted,
    };

    // Host faults remain visible even without live serving telemetry.
    let host_state = HostState::from_sample(sample);
    let action = host_state.verdict_and_action();
    let critical = host_state.is_critical();
    if !critical && measured_slowdown(sample, &mut finding) {
        return finding;
    }
    if let Some((verdict, impact, action)) = action {
        finding.verdict = verdict;
        finding.title = sentence_case(impact);
        finding.next = action.into();
        finding.actionable = true;
        finding.tone = if sample.pressure == "RED" {
            Tone::Red
        } else {
            sample.impact_tone
        };
        if host_state == HostState::CompressionActive {
            finding.evidence = format!(
                "Compression {} · paging {paging}",
                rate(sample.compress.saturating_add(sample.decompress))
            );
        }
        return finding;
    }
    if let Some(issue) = &sample.gpu_issue {
        finding.verdict = match issue {
            crate::gpu_findings::GpuIssue::Offload { .. } => Verdict::CpuOffload,
            crate::gpu_findings::GpuIssue::VramFull { .. } => Verdict::VramFull,
            crate::gpu_findings::GpuIssue::Throttled { .. } => Verdict::GpuThrottled,
        };
        finding.title = issue.title();
        finding.evidence = issue.evidence(sample.temperature_unit);
        finding.next = issue.next().into();
        finding.actionable = true;
        finding.tone = Tone::Yellow;
        return finding;
    }
    if host_state == HostState::Sampling || !sample.rate_ready {
        finding.verdict = Verdict::CollectingBaseline;
        finding.title = "Collecting system baseline".into();
        finding.next = "Wait for the next sample.".into();
        return finding;
    }
    if host_state == HostState::DataLimited {
        finding.verdict = Verdict::CountersIncomplete;
        finding.title = "System counters incomplete".into();
        finding.next = "Restore missing counters before tuning.".into();
        finding.actionable = true;
        return finding;
    }

    // Historical/reported rates must not become a current slowdown diagnosis.
    let fresh = sample.llm_fresh();
    let live = live_rate(sample);
    if live
        && sample
            .llm_waiting_requests
            .is_some_and(|waiting| waiting > 0)
    {
        // A queue is the runtime sharing its slots, not a fault: on the
        // owner's server total speed rose with more requests at once (114
        // tok/s with one answering, 183 with four) while first tokens took
        // a median 1.9 s. What a queue costs is the wait for a first token,
        // which `first_token_wait` names once a request has waited ten
        // seconds; until then the line stays calm and asks nothing.
        let waiting = sample.llm_waiting_requests.unwrap_or_default();
        finding.verdict = Verdict::RequestsWaiting;
        finding.title = format!(
            "{} request{} queued",
            count(sample.llm_waiting_requests),
            if waiting == 1 { "" } else { "s" }
        );
        finding.context = format!(
            "{} active · {}",
            count(sample.llm_active_requests),
            llm_generation_rate_label(sample)
        );
        finding.next = String::new();
        finding.actionable = false;
        finding.tone = Tone::Muted;
        return finding;
    }
    // Lead with the verdict. High GPU use stays evidence, never the headline.
    if pressure_state_label(sample) == "normal" {
        finding.verdict = Verdict::Healthy;
        finding.title = HEALTHY_TITLE.into();
        finding.tone = Tone::Green;
    }
    if live && matches!(sample.correlation.direction, ThroughputDirection::Flat) {
        // Nothing to say: an empty note keeps the strip quiet.
        finding.next = "".into();
    } else if sample.llm_status == "untracked" {
        finding.next =
            "GPU busy outside oMLX's request tracking (oMLX benchmark on Splash?) · no live rates."
                .into();
    } else if !live
        && (matches!(sample.llm_status.as_str(), "idle" | "ready")
            // oMLX reports `healthy` once no model has requests left.
            || (fresh
                && sample.llm_status == "healthy"
                && sample.llm_active_requests == Some(0)
                && sample.llm_waiting_requests.unwrap_or(0) == 0))
    {
        // The status badge already says idle.
        finding.next = "".into();
    } else if matches!(
        sample.llm_status.as_str(),
        "prefilling" | "loading" | "waiting" | "restarting" | "paused"
    ) {
        // No generation rate is expected before the first token.
        finding.next = "".into();
    } else if !live
        && sample.llm_source == crate::domain::TelemetrySource::None
        && matches!(sample.llm_provider.as_str(), "none" | "not detected")
    {
        finding.next = "No runtime found · d for setup".into();
    } else if !live && omlx_key_missing(sample) {
        // Connected, but the admin statistics need a key nobody gave.
        finding.next = "No live rates: oMLX admin key not set · 5 for Settings".into();
    } else if let Some(need) = sample.runtime.key_need().filter(|_| !live) {
        // The runtime wants a key, or refused the one it was sent.
        let engine = sample.runtime.provider.as_deref().unwrap_or("the runtime");
        finding.next = match need {
            crate::runtime_diagnostics::KeyNeed::Missing => {
                format!("No live rates: {engine} asks for an API key · 5 for Settings")
            }
            crate::runtime_diagnostics::KeyNeed::Rejected => {
                format!("No live rates: {engine} refused the API key · 5 for Settings")
            }
        };
    } else if !live {
        finding.next = "Live generation rate unavailable.".into();
    }
    finding
}

/// oMLX answered its health check, but its statistics were not read because
/// no admin key was found.
fn omlx_key_missing(sample: &Sample) -> bool {
    sample.runtime.provider.as_deref() == Some("oMLX")
        && sample.runtime.probes.iter().any(|probe| {
            probe.path == "/admin/api/login"
                && probe.issue == Some(crate::runtime_diagnostics::ProbeIssue::CredentialsMissing)
        })
}

/// Findings share one headline slot, so native state names use sentence case.
fn sentence_case(state: &str) -> String {
    let lower = state.to_ascii_lowercase();
    let mut chars = lower.chars();
    chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "tests/diagnosis.rs"]
mod tests;
