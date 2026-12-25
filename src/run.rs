// SPDX-License-Identifier: MIT
//! What a run amounted to: how long the model worked and where its
//! requests' time went, how much speed each cause cost, what first tokens
//! lost to cache misses, model loads and overlap, what the prompt cache
//! saved, the energy per token, and the most memory each model load took.
//! A finding scrolls out of the window; this keeps the total, so the
//! change worth making is the one at the top.
//!
//! A run is one mlxtop process, from its start (or `r`) to its exit; the
//! screen calls it the session (`u`, the session summary). The client
//! sessions the screen also names are [`crate::conversations`].
use crate::domain::{CorrelationCause, Phase, Sample, TelemetrySource};
use crate::formatting::{bytes, compact_tokens, duration_label};
use crate::request_history::{History, Timing};
use std::collections::{BTreeMap, VecDeque};
use std::time::SystemTime;

/// Polls further apart than this were not watched in between.
const MAX_GAP_SECONDS: f64 = 10.0;

#[derive(Clone, Default)]
pub(crate) struct Run {
    pub(crate) started: Option<SystemTime>,
    last: Option<SystemTime>,
    /// Seconds between the previous two samples: the poll cadence.
    cadence: f64,
    /// Each model load's peak memory, kept after the model is unloaded.
    pub(crate) loads: Loads,
    /// Seconds watched while an answer was being written, or a prompt read.
    pub(crate) generating: f64,
    pub(crate) prefilling: f64,
    /// Tokens written, from the measured speed over each interval.
    pub(crate) tokens: f64,
    /// Energy drawn while the model worked, in joules: the whole machine's
    /// where the OS reports it, else the GPUs'.
    pub(crate) joules: f64,
    /// Only output measured over the same local intervals as the power.
    energy_tokens: f64,
    system_power: bool,
    /// Some of that energy is the GPUs' own power reading, where no reading
    /// of the whole machine exists.
    pub(crate) gpu_power: bool,
    /// Seconds of work a slowdown or stall cost, by its reason: the share
    /// of each interval the model ran below its usual speed.
    pub(crate) lost: BTreeMap<&'static str, f64>,
    /// What decode reached per verify pass while generation kept its usual
    /// speed, by context: the best this machine does with the model.
    pub(crate) decode: crate::efficiency::Record,
    /// What requests lost before their first tokens: prompts read in full
    /// after cached ones, model loads, overlap that bought nothing.
    pub(crate) request_findings: crate::request_findings::Findings,
    /// What limits this server, sample by sample: answering speeds with
    /// and without weights read from disk, what the machine did while
    /// requests waited, memory pressure episodes, heat.
    pub(crate) limits: crate::limits::Tally,
}

impl Run {
    /// Count one sample.
    pub(crate) fn observe(&mut self, sample: &Sample) {
        self.decode.observe(sample);
        self.loads.observe(sample);
        let (now, dt) = sample.advance_tick(&mut self.last, &mut self.cadence, MAX_GAP_SECONDS);
        self.started.get_or_insert(now);
        let Some(seconds) = dt else {
            return;
        };
        let insight = &sample.correlation;
        let writing = sample.llm_generation_tps_live
            && sample.llm_generation_tps.is_some_and(|tps| tps > 0.0);
        let stalled = insight.is_material_drop() && insight.cause == CorrelationCause::Stall;
        let reading = !writing
            && sample.llm_prefill_tps_live
            && sample.llm_prefill_tps.is_some_and(|tps| tps > 0.0);
        if writing || stalled {
            self.generating += seconds;
            self.tokens += sample.llm_generation_tps.unwrap_or(0.0) * seconds;
        } else if reading {
            self.prefilling += seconds;
        }
        if !sample.llm_remote && (writing || stalled || reading) {
            // Prefer whole-system power. Otherwise use the same GPU
            // reading as the chart, including on Macs without system watts.
            let power = sample
                .system_power_mw
                .map(|milliwatts| (milliwatts, false))
                .or_else(|| sample.gpu_power_mw().map(|milliwatts| (milliwatts, true)));
            if let Some((milliwatts, gpu)) = power {
                self.joules += milliwatts as f64 / 1000.0 * seconds;
                self.gpu_power |= gpu;
                self.system_power |= !gpu;
                if writing {
                    self.energy_tokens += sample.llm_generation_tps.unwrap_or_default() * seconds;
                }
            }
        }
        if !insight.is_material_drop() {
            return;
        }
        let speed = match insight.phase {
            Phase::Generation => sample.llm_generation_tps,
            Phase::Prefill => sample.llm_prefill_tps,
        };
        let share = match (insight.cause, insight.episode, speed) {
            (CorrelationCause::Stall, _, _) => 1.0,
            (_, Some(episode), Some(speed)) if episode.reference > 0.0 => {
                (1.0 - speed / episode.reference).clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        if share > 0.0 {
            *self.lost.entry(insight.cause.label()).or_default() += share * seconds;
        }
    }

    /// Joules per token written, when power was read.
    pub(crate) fn joules_per_token(&self) -> Option<f64> {
        (self.joules > 0.0 && self.energy_tokens >= 1.0).then_some(self.joules / self.energy_tokens)
    }

    pub(crate) fn energy_scope(&self) -> &'static str {
        match (self.system_power, self.gpu_power) {
            (true, true) => "mixed",
            (_, true) => "gpu",
            _ => "system",
        }
    }

    /// Use the same session denominator in every panel. Only the details
    /// views also show the provider's own prose beside these readings.
    pub(crate) fn engine_readings(&self, sample: &Sample, with_details: bool) -> Vec<String> {
        let mut parts = if with_details {
            let details = sample.llm_details.as_deref().unwrap_or_default();
            // Splash counts cancelled requests in both the outcome sentence
            // and aborts_total. Preserve the sentence with its denominator.
            let aborted = sample
                .llm_extras
                .aborts_total
                .filter(|_| sample.llm_provider == "Splash")
                .and_then(|n| {
                    let label = format!("{n} cancelled");
                    details
                        .split(" · ")
                        .any(|s| s.split_once(" of ").map_or(s, |(count, _)| count) == label)
                        .then(|| format!("{n} aborted"))
                });
            let mut extras = sample.llm_extras.summary_parts();
            extras.retain(|part| {
                Some(part) != aborted.as_ref()
                    && !details.split(" · ").any(|shown| {
                        shown == part
                            || (part.starts_with("KV occupancy ")
                                && shown.starts_with("KV occupancy max "))
                    })
            });
            extras
        } else {
            sample.llm_extras.activity_parts()
        };
        if let Some(energy) = self.joules_per_token() {
            let scope = self.energy_scope();
            let scope = if scope == "gpu" { "GPU" } else { scope };
            parts.insert(0, format!("run {energy:.2} J/tok ({scope})"));
        }
        parts
    }
}

/// A summary line that is parts of a whole, for the bar the screen draws
/// in place of its words: where the watched time or the requests' time
/// went.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bar {
    /// What the bar is of: `watched 25s`, `requests 3`.
    pub(crate) label: String,
    /// Seconds waiting, reading prompts and writing answers.
    pub(crate) parts: [f64; 3],
    /// What the parts are of; the rest is neither (idle).
    pub(crate) whole: f64,
    /// The parts above zero, in words.
    pub(crate) words: String,
}

/// One line of the summary: its words, as the exit summary prints them,
/// and its bar where it has one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) text: String,
    pub(crate) bar: Option<Bar>,
}

impl From<String> for Row {
    fn from(text: String) -> Self {
        Self { text, bar: None }
    }
}

/// The summary as lines, most useful first, each with its bar if it has
/// one.
pub(crate) fn rows(run: &Run, requests: &History, sample: &Sample, saved: Option<f64>) -> Vec<Row> {
    let mut lines = Vec::new();
    // The bar of a line, by the line's place.
    let mut bars: Vec<(usize, Bar)> = Vec::new();
    let watched = run
        .started
        .zip(run.last)
        .and_then(|(start, end)| end.duration_since(start).ok())
        .map_or(0.0, |gap| gap.as_secs_f64());
    if watched > 0.0 {
        let words: Vec<String> = [
            ("reading prompts", run.prefilling),
            ("writing", run.generating),
        ]
        .into_iter()
        .filter(|(_, seconds)| *seconds > 0.0)
        .map(|(name, seconds)| format!("{name} {}", duration_label(seconds)))
        .collect();
        bars.push((
            lines.len(),
            Bar {
                label: format!("watched {}", duration_label(watched)),
                parts: [0.0, run.prefilling, run.generating],
                whole: watched,
                words: if words.is_empty() {
                    "idle".into()
                } else {
                    words.join(" · ")
                },
            },
        ));
    }
    lines.push(format!(
        "Watched {} · writing {} · reading prompts {}",
        duration_label(watched),
        duration_label(run.generating),
        duration_label(run.prefilling)
    ));
    let mut lost: Vec<(&str, f64)> = run.lost.iter().map(|(k, v)| (*k, *v)).collect();
    lost.sort_by(|a, b| b.1.total_cmp(&a.1));
    if lost.is_empty() {
        lines.push("Speed lost: none · no slowdown or stall".into());
    } else {
        let total: f64 = lost.iter().map(|(_, seconds)| seconds).sum();
        lines.push(format!("Speed lost: {} of work", duration_label(total)));
        for (cause, seconds) in lost {
            lines.push(format!("  {:<26} {}", cause, duration_label(seconds)));
        }
    }
    let activity = sample.llm_extras.activity_parts();
    if !activity.is_empty() {
        lines.push(format!("Engine · {}", activity.join(" · ")));
    }
    lines.extend(crate::request_findings::summary(&run.request_findings));
    lines.extend(run.decode.summary());
    let done: Vec<(&crate::domain::RequestUsage, Timing)> = requests
        .entries
        .iter()
        .filter(|entry| entry.timing.total() > 0.0)
        .map(|entry| (&entry.usage, entry.timing))
        .collect();
    if !done.is_empty() {
        let sum = done.iter().fold(Timing::default(), |sum, (_, t)| Timing {
            queued: sum.queued + t.queued,
            stalled: sum.stalled + t.stalled,
            prefill: sum.prefill + t.prefill,
            decode: sum.decode + t.decode,
        });
        let total = sum.total().max(f64::EPSILON);
        let share = |part: f64| part / total * 100.0;
        // Waiting is the runtime's queue and the prompt phase while no
        // token was read.
        let parts = [sum.waited(), sum.prefill, sum.decode];
        bars.push((
            lines.len(),
            Bar {
                label: format!("requests {}", done.len()),
                parts,
                whole: sum.total(),
                words: ["waiting", "prompt", "answer"]
                    .into_iter()
                    .zip(parts)
                    .filter(|(_, seconds)| *seconds > 0.0)
                    .map(|(name, seconds)| format!("{name} {:.0}%", share(seconds)))
                    .collect::<Vec<_>>()
                    .join(" · "),
            },
        ));
        lines.push(format!(
            "Requests: {} · time went to waiting {:.0}% · prompt {:.0}% · answer {:.0}%",
            done.len(),
            share(sum.waited()),
            share(sum.prefill),
            share(sum.decode)
        ));
        let waits: Vec<f64> = done.iter().map(|(_, t)| t.first_token()).collect();
        let med = crate::stats::median(waits.iter().copied()).unwrap_or(0.0);
        let worst = waits
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .reduce(f64::max)
            .unwrap_or(0.0);
        lines.push(format!(
            "  first token: median {} · slowest {}",
            duration_label(med),
            duration_label(worst)
        ));
        let mut slowest: Vec<(&crate::domain::RequestUsage, Timing)> = done
            .iter()
            .filter(|(usage, t)| t.decode > 0.0 && usage.output.unwrap_or(0) > 0)
            .cloned()
            .collect();
        slowest.sort_by(|a, b| {
            let speed = |(usage, t): &(&crate::domain::RequestUsage, Timing)| {
                usage.output.unwrap_or(0) as f64 / t.decode
            };
            speed(a).total_cmp(&speed(b))
        });
        for (usage, timing) in slowest.iter().take(3) {
            lines.push(format!(
                "  slowest: {} · {:.0} tok/s · {} prompt · {}",
                // As every panel names it (`#3`), not the runtime's id.
                requests.name(usage),
                usage.output.unwrap_or(0) as f64 / timing.decode,
                compact_tokens(usage.prompt),
                crate::collector::timing_label(timing)
            ));
        }
    }
    if let Some(hit) = sample.llm_cache_efficiency {
        lines.push(match saved {
            Some(seconds) if seconds >= 1.0 => format!(
                "KV cache: {hit:.0}% of prompt tokens served from cache since the runtime started · ≈{} of prefill saved while watched",
                duration_label(seconds)
            ),
            _ => format!(
                "KV cache: {hit:.0}% of prompt tokens served from cache since the runtime started"
            ),
        });
    }
    if let Some(joules) = run.joules_per_token() {
        // A GPU's reading leaves out the rest of the machine; an APU's
        // covers its CPU cores as well.
        let apu = sample
            .gpus
            .iter()
            .any(|gpu| gpu.unified && gpu.vendor == crate::gpu::Vendor::Amd);
        let scope = if run.energy_scope() == "mixed" {
            " · system and GPU readings"
        } else if !run.gpu_power {
            ""
        } else if apu {
            " · APU power only"
        } else {
            " · GPU power only"
        };
        lines.push(format!(
            "Energy: {:.2} J per token written · {:.1} Wh while working{scope}",
            joules,
            run.joules / 3600.0
        ));
    }
    lines.extend(load_lines(&run.loads));
    lines
        .into_iter()
        .enumerate()
        .map(|(at, text)| Row {
            text,
            bar: bars
                .iter()
                .find(|(line, _)| *line == at)
                .map(|(_, bar)| bar.clone()),
        })
        .collect()
}

/// Model loads remembered, the oldest dropped first.
const LOADS_KEPT: usize = 8;

/// One model load: the model, the most memory its runtime held while it
/// was loaded, and the context in flight when it did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Load {
    pub(crate) provider: String,
    pub(crate) model: String,
    /// The runtime's footprint at its highest (0 until one is read).
    pub(crate) peak: u64,
    /// The requests in flight then, and the context they held together.
    pub(crate) requests: u64,
    pub(crate) context: Option<u64>,
}

/// The run's model loads: one for each model the runtime served with
/// no other in between, oldest first, kept after the model is unloaded.
#[derive(Clone, Debug, Default)]
pub(crate) struct Loads {
    pub(crate) loads: VecDeque<Load>,
    /// Whether the last load is still loaded.
    pub(crate) loaded: bool,
}

impl Loads {
    /// Count one sample. Only the runtime's live telemetry names the model
    /// it has loaded; a sample without it neither starts nor ends a load,
    /// nor counts toward its peak. A load ends when the runtime names
    /// another model or goes away.
    pub(crate) fn observe(&mut self, sample: &Sample) {
        if sample.llm_count == 0 && sample.llm_source == TelemetrySource::None {
            self.loaded = false;
            return;
        }
        let named = sample.llm_source == TelemetrySource::Live
            && !sample.llm_remote
            && !matches!(sample.llm_model.as_str(), "" | "not detected")
            && !matches!(sample.llm_provider.as_str(), "none" | "not detected");
        if !named {
            return;
        }
        let same = self.loaded
            && self.loads.back().is_some_and(|load| {
                load.model == sample.llm_model && load.provider == sample.llm_provider
            });
        if !same {
            if self.loads.len() >= LOADS_KEPT {
                self.loads.pop_front();
            }
            self.loads.push_back(Load {
                provider: sample.llm_provider.clone(),
                model: sample.llm_model.clone(),
                ..Load::default()
            });
            self.loaded = true;
        }
        let footprint = sample.runtime_memory();
        if let Some(load) = self.loads.back_mut().filter(|load| footprint > load.peak) {
            load.peak = footprint;
            let flight = crate::context_left::in_flight(sample);
            load.requests = flight.map_or(0, |flight| flight.requests);
            load.context = flight
                .filter(|flight| flight.requests > 0)
                .map(|flight| flight.total);
        }
    }
}

/// Each model load's peak memory, the oldest first: what it took with the
/// context it then held, so a quant that only fit before its context grew
/// shows. Loads whose runtime memory was never read are left out.
fn load_lines(loads: &Loads) -> Vec<String> {
    let measured: Vec<(usize, &Load)> = loads
        .loads
        .iter()
        .enumerate()
        .filter(|(_, load)| load.peak > 0)
        .collect();
    if measured.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["Peak memory per model load:".to_owned()];
    let last = loads.loads.len() - 1;
    for (index, load) in measured {
        let held = match (load.context, load.requests) {
            (Some(context), 1) => format!(" with {} tokens of context", compact_tokens(context)),
            (Some(context), requests) => format!(
                " with {} tokens of context in {requests} requests",
                compact_tokens(context)
            ),
            (None, _) => String::new(),
        };
        // The load still in place; an earlier one may since be unloaded.
        let now = if index == last && loads.loaded {
            " · now"
        } else {
            ""
        };
        lines.push(format!("  {}: {}{held}{now}", load.model, bytes(load.peak)));
    }
    lines
}

#[cfg(test)]
#[path = "tests/run.rs"]
mod tests;
