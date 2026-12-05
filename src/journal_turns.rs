// SPDX-License-Identifier: MIT
//! Flip-flops among the states the Journal follows.
//!
//! The Journal tells each change of the host's state, of paging, of the
//! runtime's status and of the GPU's load: four tracks. A track that goes
//! back to the state it left within [`FLIP_FLOP`] was flip-flopping: the
//! rows of that excursion stay in the full Journal and leave the Overview's
//! preview, which is for what changed and held. A state the flip-flopping
//! ends in, other than the one it began from, is told after all once it has
//! held that long. A row in red is news however brief, so an excursion told
//! in red is never hidden.
//!
//! Changes are followed whether or not a row was written for them (the
//! Journal does not repeat a state it told a few samples ago), so a return
//! without a row of its own still takes the excursion's row out.
use std::collections::HashMap;
use std::time::SystemTime;

/// How soon a track must return to the state it left to count as
/// flip-flopping: half a minute, for every track.
pub(crate) use crate::collector::FLIP_FLOP;

/// The host's state (`COMPRESSION ACTIVE`, `LLM READY`, `HEAVY PAGING` …).
pub(crate) const HOST: &str = "host";
/// Paging traffic on or off.
pub(crate) const PAGING: &str = "paging";
/// The runtime's status (`status idle → untracked`).
pub(crate) const STATUS: &str = "status";
/// The GPU's load band (`GPU load saturated`, `eased`).
pub(crate) const GPU: &str = "gpu";

/// Paging traffic, as a state of the paging track.
pub(crate) const PAGING_ON: &str = "on";
pub(crate) const PAGING_OFF: &str = "off";

/// The host states in which nothing limits the model: coming back to any
/// of them from one that does is a return to a healthy host.
fn healthy(state: &str) -> bool {
    matches!(state, "LLM READY" | "GPU BUSY" | "IDLE" | "SAMPLING")
}

/// Whether two states of `track` are the same place to be in: the same
/// state, or two healthy states of the host.
fn same(track: &str, a: &str, b: &str) -> bool {
    a == b || (track == HOST && healthy(a) && healthy(b))
}

/// Whether `track`, having left `left` for `through`, is back when it goes
/// on to `now`: back in the state it left, or, from a host state that
/// limits the model, back in any healthy one. A move among healthy states
/// is a return only to the very state it left, so `GPU BUSY`, `LLM READY`,
/// `IDLE` in a row is the model going away, not a flip-flop.
fn back(track: &str, left: &str, through: &str, now: &str) -> bool {
    left == now || (!healthy(through) && same(track, left, now))
}

/// The track a Journal row belongs to, for the rows that can flip-flop;
/// `None` for every other row (requests, findings, slowdowns …).
pub(crate) fn track_of(state: &str, summary: &str) -> Option<&'static str> {
    match state {
        "LLM" if summary.starts_with("status ") => Some(STATUS),
        "GPU" => Some(GPU),
        "PAGING" => Some(PAGING),
        "LLM READY" | "GPU BUSY" | "IDLE" | "DATA LIMITED" | "MEMORY BOTTLENECK"
        | "SWAP THRASHING" | "HEAVY PAGING" | "PAGE-IN RECOVERY" | "CPU OFFLOAD" | "VRAM FULL"
        | "GPU THROTTLED" | "MEMORY STRESS" | "THERMAL LIMIT" | "PAGING ACTIVE"
        | "COMPRESSION ACTIVE" | "WATCH PAGING" => Some(HOST),
        _ => None,
    }
}

/// Whether a row of `track` tells that the track is in `state`.
pub(crate) fn tells(track: &str, row_state: &str, row_summary: &str, state: &str) -> bool {
    match track {
        HOST => same(HOST, row_state, state),
        PAGING => (state == PAGING_OFF) == row_summary.starts_with("cleared"),
        STATUS => row_summary
            .strip_prefix("status ")
            .and_then(|rest| rest.split(" · ").next())
            .and_then(|change| change.split(" → ").nth(1))
            .is_some_and(|now| now == state),
        GPU => match row_summary.split(" · ").next().unwrap_or_default() {
            "GPU load saturated" => state == "saturated",
            "busy burst started" => state == "busy",
            "GPU idle" => state == "calm",
            // Eased from saturated to busy, or from busy to calm.
            "GPU load eased" => state != "saturated",
            _ => false,
        },
        _ => false,
    }
}

/// One change of a track.
#[derive(Clone, Debug)]
struct Turn {
    at: SystemTime,
    from: String,
    to: String,
    /// The state held before this run of quick changes began.
    base: String,
    /// It undid the turn before it within [`FLIP_FLOP`].
    reversal: bool,
    /// The Journal row that told it, by when the row was recorded.
    row: Option<SystemTime>,
    /// Whether it has been judged for holding.
    settled: bool,
}

/// What a turn means for the preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Turned {
    /// It took the track back to the state it left within [`FLIP_FLOP`].
    pub(crate) reversal: bool,
    /// The row of the turn it undid, by when that row was recorded.
    pub(crate) undone: Option<SystemTime>,
}

/// A state a run of flip-flops ended in and then held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stuck {
    pub(crate) track: &'static str,
    pub(crate) state: String,
    /// The row that told it, if one was written.
    pub(crate) row: Option<SystemTime>,
}

/// The last change of each track.
#[derive(Clone, Debug, Default)]
pub(crate) struct Turns {
    last: HashMap<&'static str, Turn>,
}

fn within(later: SystemTime, earlier: SystemTime) -> bool {
    later
        .duration_since(earlier)
        .is_ok_and(|gap| gap <= FLIP_FLOP)
}

impl Turns {
    /// `track` went from `from` to `to` at `at`: whether that undid the
    /// turn before it, and which row that turn was told with.
    pub(crate) fn turn(
        &mut self,
        track: &'static str,
        from: &str,
        to: &str,
        at: SystemTime,
    ) -> Turned {
        let before = self.last.get(track).filter(|last| within(at, last.at));
        let reversal = before
            .is_some_and(|last| same(track, &last.to, from) && back(track, &last.from, from, to));
        let turned = Turned {
            reversal,
            undone: before.filter(|_| reversal).and_then(|last| last.row),
        };
        let base = before.map_or_else(|| from.to_owned(), |last| last.base.clone());
        self.last.insert(
            track,
            Turn {
                at,
                from: from.to_owned(),
                to: to.to_owned(),
                base,
                reversal,
                row: None,
                settled: false,
            },
        );
        turned
    }

    /// The row `track`'s latest turn was told with.
    pub(crate) fn told(&mut self, track: &str, row: SystemTime) {
        if let Some(last) = self.last.get_mut(track) {
            last.row = Some(row);
        }
    }

    /// The states that flip-flopping ended in, away from where it began,
    /// and that have now held longer than [`FLIP_FLOP`]: each is reported
    /// once, to be told after all.
    pub(crate) fn held(&mut self, now: SystemTime) -> Vec<Stuck> {
        let mut stuck = Vec::new();
        for (track, last) in &mut self.last {
            if last.settled || within(now, last.at) || now < last.at {
                continue;
            }
            last.settled = true;
            if last.reversal && !same(track, &last.to, &last.base) {
                stuck.push(Stuck {
                    track,
                    state: last.to.clone(),
                    row: last.row,
                });
            }
        }
        stuck
    }
}

#[cfg(test)]
#[path = "tests/journal_turns.rs"]
mod tests;
