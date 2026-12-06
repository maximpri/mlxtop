// SPDX-License-Identifier: MIT
//! Bounded OS/queue samples and explicitly reported request latency.
use crate::domain::{CorrelationCause, Sample};
use std::collections::VecDeque;
use std::time::SystemTime;

#[derive(Clone, Default)]
pub(crate) struct Point {
    pub(crate) active: Option<u64>,
    pub(crate) waiting: Option<u64>,
    pub(crate) provider: String,
    /// The requests running or waiting were unusual beside a slowdown.
    pub(crate) unusual: bool,
    /// Each request in the server at this sample and where it was, for the
    /// queue's timeline. Empty where the runtime lists none.
    pub(crate) requests: Vec<InFlight>,
}

/// One request at one sample: who it is to a person and what it was doing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InFlight {
    pub(crate) id: String,
    /// Its number, as every panel names it; set once the request history
    /// has seen the sample.
    pub(crate) name: String,
    pub(crate) prompt: u64,
    pub(crate) phase: Phase,
    /// The conversation it belongs to, once the request history has
    /// inferred it.
    pub(crate) conversation: Option<u64>,
}

/// Where a request is in the server: reading its prompt, writing its answer,
/// or waiting for a slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Phase {
    /// Prompt tokens processed so far.
    Prefill(u64),
    Generate,
    Queued,
}

/// One request in the server as the latest sample reported it.
#[derive(Clone)]
pub(crate) struct Running {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) prompt: u64,
    /// Prompt tokens the prefix cache held, which a prefill does not read.
    pub(crate) cached: u64,
    pub(crate) phase: Phase,
    pub(crate) output: Option<u64>,
    pub(crate) tps: Option<f64>,
}

#[derive(Clone, Default)]
pub(super) struct History {
    pub(crate) points: VecDeque<Point>,
    pub(crate) timings: VecDeque<(String, Option<u64>, SystemTime)>,
    /// The requests in the server now: prefilling first, then generating, then
    /// queued, each in the order the runtime lists them. Empty unless the
    /// runtime reports a speed per request.
    pub(crate) running: Vec<Running>,
    /// The runtime that has reported a request's own speed. Once it has, its
    /// requests stay listed while one has none, as Splash does with two
    /// running, so the queue doesn't switch views between samples.
    speeds_from: Option<String>,
    /// The request history's conversations as of the latest sample: their lanes,
    /// letters and context sizes.
    pub(crate) conversations: crate::conversations::Tracker,
    /// The requests of the last `conversations::WINDOW`, for the conversations'
    /// timelines, and the moment they were taken at.
    pub(crate) stretches: Vec<crate::conversations::Stretch>,
    pub(crate) now: Option<SystemTime>,
    /// When the first sample came: before it the timelines know nothing.
    pub(crate) started: Option<SystemTime>,
    /// The server's live generation speed over this run, with exactly one
    /// request writing (`alone`) and with two or more (`together`).
    pub(crate) alone: VecDeque<f64>,
    pub(crate) together: VecDeque<f64>,
}

/// The most speeds kept for each of `alone` and `together`.
const SPEEDS_KEPT: usize = 3_600;

impl History {
    /// Names the latest sample's requests as the request history numbers
    /// them, once it has seen the sample.
    pub fn name_requests(&mut self, name: impl Fn(&str) -> String) {
        if let Some(point) = self.points.back_mut() {
            for request in &mut point.requests {
                request.name = name(&request.id);
            }
        }
        for request in &mut self.running {
            request.name = name(&request.id);
        }
    }

    /// Ties the latest sample's requests to their conversations, and takes the
    /// conversations as the request history has them now. Earlier samples keep
    /// what they were given: a request's conversation never changes.
    pub fn mark_conversations(
        &mut self,
        conversation: impl Fn(&str) -> Option<u64>,
        conversations: &crate::conversations::Tracker,
        stretches: Vec<crate::conversations::Stretch>,
        now: SystemTime,
    ) {
        if let Some(point) = self.points.back_mut() {
            for request in &mut point.requests {
                request.conversation = conversation(&request.id);
            }
        }
        self.conversations = conversations.clone();
        self.stretches = stretches;
        self.now = Some(now);
        self.started.get_or_insert(now);
    }

    pub fn observe(&mut self, sample: &Sample, limit: usize) {
        let fresh = sample.llm_fresh();
        let phase = |request: &crate::domain::RequestUsage| match request.prefilled {
            _ if request.queued => Phase::Queued,
            Some(done) => Phase::Prefill(done.min(request.prompt)),
            None => Phase::Generate,
        };
        self.points.push_back(Point {
            active: fresh.then_some(sample.llm_active_requests).flatten(),
            waiting: fresh.then_some(sample.llm_waiting_requests).flatten(),
            provider: sample.llm_provider.clone(),
            unusual: false,
            requests: sample
                .llm_requests
                .iter()
                .filter(|request| fresh && !request.completed)
                .map(|request| InFlight {
                    id: request.id.clone(),
                    name: "#?".into(),
                    prompt: request.prompt,
                    phase: phase(request),
                    conversation: None,
                })
                .collect(),
        });
        // A slowdown with unusually many requests running or waiting marks
        // its samples here too, back to its first slow one.
        let insight = &sample.correlation;
        if insight.impact(CorrelationCause::Queueing).is_some() {
            for point in self.points.iter_mut().rev().take(insight.marked_samples()) {
                point.unusual = true;
            }
        }
        while self.points.len() > limit {
            self.points.pop_front();
        }
        // The server's speed by how many requests were writing.
        if fresh && sample.llm_generation_tps_live {
            let writing = sample
                .llm_requests
                .iter()
                .filter(|r| {
                    !r.completed && !r.queued && r.prefilled.is_none() && r.output.is_some()
                })
                .count();
            let speeds = match writing {
                0 => None,
                1 => Some(&mut self.alone),
                _ => Some(&mut self.together),
            };
            if let (Some(speeds), Some(tps)) = (speeds, sample.llm_generation_tps) {
                if tps.is_finite() && tps > 0.0 {
                    speeds.push_back(tps);
                    if speeds.len() > SPEEDS_KEPT {
                        speeds.pop_front();
                    }
                }
            }
        }
        let mut running: Vec<Running> = sample
            .llm_requests
            .iter()
            .filter(|request| fresh && !request.completed)
            .map(|request| Running {
                id: request.id.clone(),
                name: "#?".into(),
                prompt: request.prompt,
                cached: request.cached.unwrap_or(0),
                // Runtimes report prefill progress only while the prompt is read.
                phase: phase(request),
                output: request.output,
                tps: request.output_tps,
            })
            .collect();
        // The work under way leads, so a short panel never hides the prefill
        // that is holding up every other request.
        running.sort_by_key(|request| match request.phase {
            Phase::Prefill(_) => 0,
            Phase::Generate => 1,
            Phase::Queued => 2,
        });
        if self.speeds_from.as_ref() != Some(&sample.llm_provider) {
            self.speeds_from = running
                .iter()
                .any(|request| request.tps.is_some())
                .then(|| sample.llm_provider.clone());
        }
        self.running = if self.speeds_from.is_some() {
            running
        } else {
            Vec::new()
        };
        for request in &sample.llm_requests {
            let key = format!("{}\0{}\0{}", request.provider, request.model, request.id);
            if let Some(old) = self.timings.iter_mut().find(|old| old.0 == key) {
                if let Some(ttft) = request.ttft_ms {
                    old.1 = Some(ttft);
                    old.2 = request.observed_at.unwrap_or(old.2);
                }
            } else {
                self.timings.push_back((
                    key,
                    request.ttft_ms,
                    request.observed_at.unwrap_or_else(SystemTime::now),
                ));
            }
        }
        while self.timings.len() > 240 {
            self.timings.pop_front();
        }
    }

    pub fn has_latency(&self) -> bool {
        self.timings.iter().any(|p| p.1.is_some())
    }
}
