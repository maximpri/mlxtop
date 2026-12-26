// SPDX-License-Identifier: MIT
//! Workload model (`Work`) and per-work speed baseline history (`Speeds`)
//! extracted from `analysis.rs`.
use super::{CorrelationObservation, MANY_REQUESTS, SPEED_HISTORY};
use crate::anomaly::{Usual, LEARN_SAMPLES, WINDOW};
use crate::baseline_store::{Band, Kind, Per, Seed};
use crate::formatting::compact_tokens;
use std::collections::VecDeque;

/// Live samples at which cross-run seed blending finishes tapering to zero.
const BLEND_END: usize = 16;

/// The work being done when a generation speed was measured: how many
/// requests were writing and how long their context was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Work {
    pub(crate) requests: u64,
    pub(crate) context: Option<u64>,
    /// Tokens a verify pass emitted, when the runtime counts them: speed
    /// over them is the machine's verify passes a second.
    pub(crate) tokens_per_pass: Option<f64>,
    /// Bytes a pass read at this context: the model's weights, fixed linear
    /// state, and the KV cache of the context, when the model's facts give them.
    pub(crate) pass_bytes: Option<f64>,
    /// What each token of context adds to `pass_bytes`, when it is known:
    /// speeds kept at another depth are taken to this one with it.
    pub(crate) kv: Option<f64>,
}

impl Work {
    pub(super) fn of(o: &CorrelationObservation) -> Self {
        let raw_requests = if o.generating > 0 {
            o.generating
        } else {
            o.active_requests.unwrap_or(1)
        }
        .max(1);
        let bytes = o.pass_weights.zip(o.kv_per_token).zip(o.context);
        let fixed = o.fixed_state_bytes.unwrap_or(0) as f64;
        Self {
            requests: raw_requests.min(MANY_REQUESTS),
            context: o.context,
            tokens_per_pass: o.tokens_per_pass,
            // A batch reads the weights once, each active sequence's fixed
            // recurrent state, and the summed KV cache of all active sequences.
            pass_bytes: bytes.map(|((weights, kv), context)| {
                weights as f64 + fixed * raw_requests as f64 + kv as f64 * context as f64
            }),
            kv: bytes.map(|((_, kv), _)| kv as f64),
        }
    }

    /// The kind of work its speeds are kept across runs as.
    pub(super) fn kind(self) -> Kind {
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
    pub(super) fn deeper_than(self, depth: Option<u64>) -> f64 {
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
    pub(super) fn kept(self, speed: f64) -> f64 {
        speed / self.tokens_per_pass.unwrap_or(1.0)
            * self.deeper_than(Band::of(self.context).depth())
    }

    /// The same speed unit and request bucket, with context within a
    /// factor of two (or no context known for either). Different yields
    /// are comparable when both polls count tokens per verify pass.
    pub(super) fn like(self, other: Self) -> bool {
        self.requests == other.requests
            && self.tokens_per_pass.is_some() == other.tokens_per_pass.is_some()
            && match (self.context, other.context) {
                (Some(a), Some(b)) => {
                    a.max(1) <= b.max(1).saturating_mul(2) && b.max(1) <= a.max(1).saturating_mul(2)
                }
                (None, None) => true,
                _ => false,
            }
    }

    /// `speed`, measured on this work, as it would read on `to`.
    pub(super) fn speed_at(self, speed: f64, to: Self) -> Option<f64> {
        let text = match (self.tokens_per_pass, to.tokens_per_pass) {
            (Some(from), Some(to)) => to / from,
            (None, None) => 1.0,
            _ => return None,
        };
        let depth = match (self.pass_bytes, to.pass_bytes) {
            (Some(from), Some(to)) => from / to,
            _ => 1.0,
        };
        Some(speed * text * depth)
    }

    /// What it is, in words: `1 request · 40k context`.
    pub(super) fn label(self) -> String {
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
/// requests writing, the same speed unit and a context in the same band.
pub(super) fn kept_for(seed: &Seed, work: Work) -> bool {
    seed.kind == work.kind()
}

/// What takes a kept speed to `work`: its tokens per pass where speeds were
/// kept per pass, and its depth. `None` when one counts passes and the
/// other does not: a pass and a token are not the same speed.
pub(super) fn kept_at(seed: &Seed, work: Work) -> Option<f64> {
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
    pub(super) samples: VecDeque<(f64, Work, Option<u64>)>,
    /// Usual speeds kept from earlier runs, a window per kind of work:
    /// what the work this run has not yet done is judged against.
    pub(super) earlier: Vec<Seed>,
}

impl Speeds {
    pub(super) fn learn(&mut self, speed: f64, work: Work, requests: Option<u64>) {
        if !speed.is_finite() {
            return;
        }
        self.samples.push_back((speed, work, requests));
        while self.samples.len() > SPEED_HISTORY {
            self.samples.pop_front();
        }
    }

    pub(crate) fn usual(&self, work: Work) -> Usual {
        self.judged(work).0
    }

    pub(super) fn one_request(&self, work: Work) -> bool {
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

    /// The usual speed for `work`, smoothly blending cross-run seeds into live
    /// samples across `4..BLEND_END` so the usual speed never snaps at a cliff
    /// while reporting `earlier` attribution while `here < LEARN_SAMPLES`.
    pub(super) fn judged(&self, work: Work) -> (Usual, Option<&Seed>) {
        let mut speeds: Vec<f64> = self
            .samples
            .iter()
            .rev()
            .filter(|(_, earlier, _)| earlier.like(work))
            .filter_map(|(speed, earlier, _)| earlier.speed_at(*speed, work))
            .take(WINDOW)
            .collect();
        let here = speeds.len();
        let matched = self
            .earlier
            .iter()
            .filter(|_| here < BLEND_END)
            .filter(|seed| kept_for(seed, work))
            .find_map(|seed| kept_at(seed, work).map(|factor| (seed, factor)));
        if let Some((seed, factor)) = matched {
            let room = WINDOW.saturating_sub(here);
            let take = if here < 4 {
                room
            } else if here < LEARN_SAMPLES {
                // Smoothly taper seed influence from 4..LEARN_SAMPLES while
                // keeping enough samples for a valid usual range.
                let min_need = LEARN_SAMPLES.saturating_sub(here);
                let tapered = room * (BLEND_END - here) / (BLEND_END - 4);
                tapered.max(min_need).min(room)
            } else {
                // Gentle tail blend between LEARN_SAMPLES..BLEND_END: fewer
                // seed samples than live samples so live work leads cleanly.
                let tail = (BLEND_END - here).min(here / 2);
                tail.min(room)
            };
            speeds.extend(
                seed.speeds
                    .iter()
                    .rev()
                    .take(take)
                    .map(|speed| speed * factor),
            );
        }
        let mut usual = Usual::default();
        usual.relearn(speeds.into_iter().rev());
        let reported_earlier = (here < LEARN_SAMPLES)
            .then(|| matched.map(|(seed, _)| seed))
            .flatten();
        (usual, reported_earlier)
    }

    /// A slower speed for this work has held with nothing else unusual: it
    /// is how this work now runs. Earlier samples of the same work go, and
    /// so do earlier runs'.
    pub(super) fn settle(&mut self, quiet: &[(f64, Work, Option<u64>)]) {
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
