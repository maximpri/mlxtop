// SPDX-License-Identifier: MIT
//! One Journal story for one stretch of tight memory.
//!
//! When memory runs short the OS raises its pressure level, the compressor
//! works, swap moves, and the host's state changes and changes back. Told
//! one row each, that is seven rows for one event, in an order that hides
//! what came first. Here the stretch is one episode:
//!
//! - it **begins** in the sample where the OS's pressure level leaves
//!   normal, compression turns heavy, or swap reaches its warning rate;
//! - it **ends** once none of those has held for half a minute.
//!
//! The Journal writes one `MEMORY` row when it begins, with what is
//! measured then (the level, what models have left, what grew, the prompt
//! being read), and one when it ends, with how long it lasted and what it
//! moved. The rows the same stretch would otherwise write (pressure, paging,
//! compression, the host states it passes through and returns to) stay in
//! the full Journal and out of the Overview's preview. A state told in red
//! keeps its own row.
use crate::config::Thresholds;
use crate::domain::{Sample, Tone, MIB};
use crate::formatting::{bytes, compact_tokens, duration_label, rate};
use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

/// How long memory must have been normal for an episode to be over.
pub(crate) const OVER: Duration = Duration::from_secs(30);
/// How far back growth is looked for, and the least growth worth naming.
const GROWTH_WINDOW: Duration = Duration::from_secs(300);
const GROWTH_LEAST: u64 = 512 * MIB;
/// The longest gap between two samples that is counted as traffic.
const LONGEST_GAP: f64 = 60.0;
/// How many hidden rows are remembered: more than a preview can show.
const HIDDEN_MOST: usize = 64;

/// The Journal rows a memory episode stands in for, unless told in red:
/// memory's own.
const STATES: [&str; 7] = [
    "PRESSURE",
    "PAGING",
    "COMPRESSION",
    "MEMORY STRESS",
    "PAGING ACTIVE",
    "WATCH PAGING",
    "COMPRESSION ACTIVE",
];
/// The healthy host states: a row for one belongs to the episode only as
/// the return from a memory state.
const HEALTHY: [&str; 3] = ["LLM READY", "IDLE", "GPU BUSY"];

/// Whether `impact` is a host state that memory raised.
pub(crate) fn memory_state(impact: &str) -> bool {
    matches!(
        impact,
        "MEMORY STRESS"
            | "MEMORY BOTTLENECK"
            | "PAGING ACTIVE"
            | "WATCH PAGING"
            | "COMPRESSION ACTIVE"
            | "SWAP THRASHING"
            | "HEAVY PAGING"
            | "PAGE-IN RECOVERY"
    )
}

/// Whether a row of `state` told in `tone` belongs to a memory episode's
/// story: the rows it replaces in the preview. Memory's own rows do; a
/// healthy host state does where the host came back to it from a memory
/// state (`from_memory`), not where the GPU merely went busy or idle while
/// the episode lasted. Critical states (red) are news of their own.
pub(crate) fn belongs(state: &str, tone: Tone, from_memory: bool) -> bool {
    tone != Tone::Red && (STATES.contains(&state) || (from_memory && HEALTHY.contains(&state)))
}

/// A stretch of tight memory being followed.
#[derive(Clone, Debug, PartialEq)]
struct Episode {
    began: SystemTime,
    /// The latest sample in which memory was not normal.
    last: SystemTime,
    /// Bytes compressed while it lasted, its quiet tail included.
    compressed: f64,
    /// The highest swap rate in it, in bytes per second.
    swap_peak: u64,
    /// The processes its last compression spike moved, as the spike says it.
    who: Option<String>,
}

/// Memory as it stood at one sample: what holds the model.
#[derive(Clone, Copy, Debug)]
struct Mark {
    at: SystemTime,
    gpu: Option<u64>,
    runtime: u64,
}

/// Shared five-minute trail of GPU and runtime memory, used by both Journal
/// memory episodes and session limits so both agree on memory growth before
/// an episode (including discrete Linux/Windows GPUs).
#[derive(Clone, Debug, Default)]
pub(crate) struct GpuTrail {
    marks: VecDeque<Mark>,
}

impl GpuTrail {
    /// Record one sample at `at` and drop readings older than `GROWTH_WINDOW`.
    pub(crate) fn record(&mut self, sample: &Sample, at: SystemTime) {
        self.marks.push_back(Mark {
            at,
            gpu: gpu_memory(sample),
            runtime: sample.runtime_memory(),
        });
        while self.marks.front().is_some_and(|mark| {
            at.duration_since(mark.at)
                .is_ok_and(|age| age > GROWTH_WINDOW)
        }) {
            self.marks.pop_front();
        }
    }

    /// Lowest non-zero GPU memory seen in the trail window.
    pub(crate) fn min_gpu(&self) -> Option<u64> {
        self.marks
            .iter()
            .filter_map(|mark| mark.gpu.filter(|gpu| *gpu > 0))
            .min()
    }

    /// What grew since the trail began, where it is worth naming: GPU
    /// memory first (the model and its KV cache), else the runtime's own.
    pub(crate) fn growth(&self, at: SystemTime) -> Option<String> {
        let now = self.marks.back()?;
        let since = |mark: &Mark| {
            at.duration_since(mark.at)
                .map_or(0.0, |gap| gap.as_secs_f64())
        };
        let grew = |value: fn(&Mark) -> Option<u64>| {
            let current = value(now)?;
            let (low, mark) = self
                .marks
                .iter()
                .filter_map(|mark| Some((value(mark)?, mark)))
                .min_by_key(|(value, _)| *value)?;
            (current.saturating_sub(low) >= GROWTH_LEAST)
                .then(|| (current, current - low, since(mark)))
        };
        if let Some((current, growth, seconds)) = grew(|mark| mark.gpu) {
            return Some(format!(
                "GPU memory {}, +{} in {}",
                bytes(current),
                bytes(growth),
                ago(seconds)
            ));
        }
        let (current, growth, seconds) = grew(|mark| Some(mark.runtime))?;
        Some(format!(
            "runtime memory {}, +{} in {}",
            bytes(current),
            bytes(growth),
            ago(seconds)
        ))
    }
}

/// A `MEMORY` row for the Journal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) summary: String,
    pub(crate) tone: Tone,
}

/// Follows memory from sample to sample and tells each episode twice.
#[derive(Clone, Debug, Default)]
pub(crate) struct Episodes {
    episode: Option<Episode>,
    /// The last five minutes of what holds the model, oldest first.
    trail: GpuTrail,
    last_at: Option<SystemTime>,
    /// When the rows kept out of the preview were recorded.
    hidden: VecDeque<SystemTime>,
}

/// GPU memory in use where the machine reports it: a card's own (including
/// discrete-GPU recordings replayed on macOS), or the GPU's part of RAM.
pub(crate) fn gpu_memory(sample: &Sample) -> Option<u64> {
    if let crate::gpu::Memory::Dedicated { used, .. } = crate::gpu::memory(&sample.gpus) {
        return Some(used);
    }
    match sample.gpu_memory() {
        crate::gpu::Memory::Dedicated { used, .. } => Some(used),
        crate::gpu::Memory::Shared => sample.gpu_in_use,
        crate::gpu::Memory::Unknown => None,
    }
}

/// `4m`, `45s`: how long ago, to the minute once it is minutes.
fn ago(seconds: f64) -> String {
    if seconds >= 90.0 {
        format!("{}m", (seconds / 60.0).round() as u64)
    } else {
        format!("{}s", seconds.round().max(1.0) as u64)
    }
}

impl Episodes {
    /// Whether an episode is being followed, its quiet half minute included.
    pub(crate) fn active(&self) -> bool {
        self.episode.is_some()
    }

    /// A compression spike ended inside the episode: its processes go on
    /// the row the episode ends with.
    pub(crate) fn spike(&mut self, who: Option<String>) {
        if let Some(episode) = self.episode.as_mut() {
            if let Some(who) = who.filter(|who| who != "no single process") {
                episode.who = Some(who);
            }
        }
    }

    /// Remember that the row recorded at `recorded_at` stays out of the
    /// preview as part of an episode, so nothing puts it back.
    pub(crate) fn hide(&mut self, recorded_at: SystemTime) {
        self.hidden.push_back(recorded_at);
        while self.hidden.len() > HIDDEN_MOST {
            self.hidden.pop_front();
        }
    }

    pub(crate) fn hidden(&self, recorded_at: SystemTime) -> bool {
        self.hidden.contains(&recorded_at)
    }

    /// Follow one sample taken at `at`. Returns the `MEMORY` row to write,
    /// if this sample begins an episode or ends one. `heavy_spike` is the
    /// compressor spike being followed where it counts as heavy: when it
    /// began and what it has compressed. Compression is known to be heavy
    /// three seconds in, so an episode that begins with it is dated, and
    /// counted, from the spike's start.
    pub(crate) fn observe(
        &mut self,
        sample: &Sample,
        at: SystemTime,
        thresholds: Thresholds,
        heavy_spike: Option<(SystemTime, u64)>,
    ) -> Option<Row> {
        let elapsed = self
            .last_at
            .and_then(|last| at.duration_since(last).ok())
            .map_or(1.0, |gap| gap.as_secs_f64())
            .clamp(0.0, LONGEST_GAP);
        self.last_at = Some(at);
        self.trail.record(sample, at);

        let measured = sample.rate_ready;
        let swap = if measured {
            sample.swap_in.saturating_add(sample.swap_out)
        } else {
            0
        };
        let compress = if measured { sample.compress } else { 0 };
        let level = match sample.pressure.as_str() {
            "YELLOW" => Some(("pressure watch", Tone::Yellow)),
            "RED" => Some(("pressure critical", Tone::Red)),
            _ => None,
        };
        let heavy = measured && sample.compression_heavy;
        let swapping = swap >= thresholds.swap_warn_rate && swap > 0;
        let abnormal = level.is_some() || heavy || swapping;

        match self.episode.as_mut() {
            None if abnormal => {
                let (began, compressed) = match heavy_spike.filter(|_| heavy) {
                    Some((started, bytes)) => (started.min(at), bytes as f64),
                    None => (at, compress as f64 * elapsed),
                };
                self.episode = Some(Episode {
                    began,
                    last: at,
                    compressed,
                    swap_peak: swap,
                    who: None,
                });
                // What is measured as it begins: the level (or what moves),
                // what models have left, what grew, the prompt being read.
                let (lead, tone) = match level {
                    Some((words, tone)) => (words.to_owned(), tone),
                    None if heavy => (
                        format!("heavy compression {}", rate(compress)),
                        Tone::Yellow,
                    ),
                    None => (format!("swapping {}", rate(swap)), Tone::Yellow),
                };
                let mut parts = vec![lead];
                match crate::memory_headroom::left_for(sample, sample.gpu_memory()) {
                    Some(crate::memory_headroom::Left::OverLimit(over)) => {
                        parts.push(format!("over GPU limit by {}", bytes(over)));
                    }
                    Some(left) => parts.push(format!("{} left for models", bytes(left.bytes()))),
                    None => {}
                }
                parts.extend(self.trail.growth(at));
                let reading = sample
                    .llm_requests
                    .iter()
                    .filter(|request| {
                        !request.completed && !request.queued && request.prefilled.is_some()
                    })
                    .map(|request| request.prompt)
                    .max()
                    .filter(|prompt| *prompt > 0);
                if let Some(prompt) = reading {
                    parts.push(format!("while a {} prompt is read", compact_tokens(prompt)));
                }
                Some(Row {
                    summary: parts.join(" · "),
                    tone,
                })
            }
            None => None,
            Some(episode) => {
                episode.compressed += compress as f64 * elapsed;
                episode.swap_peak = episode.swap_peak.max(swap);
                if abnormal {
                    episode.last = at;
                    return None;
                }
                if !at
                    .duration_since(episode.last)
                    .is_ok_and(|quiet| quiet >= OVER)
                {
                    return None;
                }
                let lasted = episode
                    .last
                    .duration_since(episode.began)
                    .map_or(0.0, |lasted| lasted.as_secs_f64());
                let mut parts = vec![format!(
                    "normal again after {}",
                    duration_label(lasted.max(1.0))
                )];
                let compressed = episode.compressed.round() as u64;
                if compressed >= MIB {
                    parts.push(format!("compressed {}", bytes(compressed)));
                }
                if episode.swap_peak > 0 {
                    parts.push(format!("swap peak {}", rate(episode.swap_peak)));
                }
                parts.extend(episode.who.take());
                self.episode = None;
                Some(Row {
                    summary: parts.join(" · "),
                    tone: Tone::Green,
                })
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/memory_episode.rs"]
mod tests;
