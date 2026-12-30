// SPDX-License-Identifier: MIT
//! Small bars drawn inside a row of text: where a request's time went, and
//! the share of a prompt the cache held.
//!
//! A finished request's row and the session summary both said these in
//! words (`waited 1s → prompt 8s → answer 2s`, `88% cached`). In a list the
//! words read alike; a bar shows the slow request and the missed cache by
//! shape. The marks and colours are the ones the sessions panel and the
//! prompt load chart already teach: waiting `·`, prompt `▂`, answer `▄`;
//! cached green on a computed blue.
use crate::operator_charts::{ANSWER_MARK, PROMPT_MARK, WAITING_MARK};
use crate::theme::{BLUE, CYAN, GREEN, YELLOW};
use ratatui::style::Color;
use ratatui::text::Span;

/// The mark and colour of each part of a request's time, in order:
/// waiting, reading the prompt, writing the answer.
pub(crate) const PHASES: [(&str, Color); 3] = [
    (WAITING_MARK, YELLOW),
    (PROMPT_MARK, BLUE),
    (ANSWER_MARK, CYAN),
];

use crate::chart_render::meter;
/// A request's time as a bar `cells` wide: `parts` are its seconds waiting,
/// reading the prompt and writing the answer, and the bar's length is their
/// sum against `top` (the slowest request shown), so rows compare. The
/// rest is blank.
pub(crate) fn phase_spans(parts: [f64; 3], top: f64, cells: usize) -> Vec<Span<'static>> {
    meter::parts(&parts, top, cells, &PHASES, false)
}

/// Parts of a whole as a bar that fills `cells`: each part its share, and
/// what is left of `whole` beyond them an empty track.
pub(crate) fn share_spans(parts: [f64; 3], whole: f64, cells: usize) -> Vec<Span<'static>> {
    meter::parts(&parts, whole, cells, &PHASES, true)
}

/// The share of a prompt the cache held, as half-height lower bars (`▄`) so
/// consecutive Journal rows never fuse into a solid vertical wall: cached green
/// on the left, computed blue on the right.
pub(crate) fn cached_spans(cached: u64, prompt: u64, cells: usize) -> Vec<Span<'static>> {
    if cells == 0 {
        return Vec::new();
    }
    let filled = if prompt == 0 {
        0
    } else {
        ((cached.min(prompt) as f64 / prompt as f64) * cells as f64).round() as usize
    }
    .min(cells);
    meter::marked(&[filled, cells - filled], &[("▄", GREEN), ("▄", BLUE)])
}

#[cfg(test)]
#[path = "tests/phase_bar.rs"]
mod tests;
