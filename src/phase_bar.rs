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
use crate::theme::{BLUE, CYAN, DIM, GREEN, YELLOW};
use ratatui::style::{Color, Style};
use ratatui::text::Span;

/// The mark and colour of each part of a request's time, in order:
/// waiting, reading the prompt, writing the answer.
pub(crate) const PHASES: [(&str, Color); 3] = [
    (WAITING_MARK, YELLOW),
    (PROMPT_MARK, BLUE),
    (ANSWER_MARK, CYAN),
];

/// How many of `cells` columns each part takes when all of them together
/// take `filled`: in proportion, by largest remainder, and never none for a
/// part that took any time, so a short wait before a long answer still
/// shows.
pub(crate) fn split(parts: &[f64], filled: usize) -> Vec<usize> {
    let total: f64 = parts.iter().filter(|part| **part > 0.0).sum();
    let present = parts.iter().filter(|part| **part > 0.0).count();
    if total <= 0.0 || filled == 0 {
        return vec![0; parts.len()];
    }
    let filled = filled.max(present);
    let exact: Vec<f64> = parts
        .iter()
        .map(|part| part.max(0.0) / total * filled as f64)
        .collect();
    let mut cells: Vec<usize> = exact.iter().map(|exact| exact.floor() as usize).collect();
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|a, b| {
        (exact[*b] - exact[*b].floor()).total_cmp(&(exact[*a] - exact[*a].floor()))
    });
    let left = filled - cells.iter().sum::<usize>();
    for at in order.into_iter().take(left) {
        cells[at] += 1;
    }
    // A part that took time and rounded to nothing takes a cell from the
    // longest.
    for at in 0..parts.len() {
        if parts[at] > 0.0 && cells[at] == 0 {
            if let Some(longest) = (0..parts.len()).max_by_key(|at| cells[*at]) {
                if cells[longest] > 1 {
                    cells[longest] -= 1;
                }
            }
            cells[at] = 1;
        }
    }
    cells
}

/// A request's time as a bar `cells` wide: `parts` are its seconds waiting,
/// reading the prompt and writing the answer, and the bar's length is their
/// sum against `top` (the slowest request shown), so rows compare. The
/// rest is blank.
pub(crate) fn phase_spans(parts: [f64; 3], top: f64, cells: usize) -> Vec<Span<'static>> {
    let total: f64 = parts.iter().filter(|part| **part > 0.0).sum();
    let filled = if total > 0.0 && top > 0.0 {
        ((total / top).min(1.0) * cells as f64).round() as usize
    } else {
        0
    };
    let present = parts.iter().filter(|part| **part > 0.0).count();
    let filled = filled.max(present).min(cells);
    let widths = split(&parts, filled);
    let mut spans: Vec<Span<'static>> = widths
        .iter()
        .zip(PHASES)
        .filter(|(width, _)| **width > 0)
        .map(|(width, (mark, color))| Span::styled(mark.repeat(*width), Style::default().fg(color)))
        .collect();
    let drawn: usize = widths.iter().sum();
    if drawn < cells {
        spans.push(Span::raw(" ".repeat(cells - drawn)));
    }
    spans
}

/// Parts of a whole as a bar that fills `cells`: each part its share, and
/// what is left of `whole` beyond them an empty track.
pub(crate) fn share_spans(parts: [f64; 3], whole: f64, cells: usize) -> Vec<Span<'static>> {
    let total: f64 = parts.iter().filter(|part| **part > 0.0).sum();
    let whole = whole.max(total);
    let filled = if whole > 0.0 {
        ((total / whole) * cells as f64).round() as usize
    } else {
        0
    };
    let present = parts.iter().filter(|part| **part > 0.0).count();
    let filled = filled.max(present).min(cells);
    let widths = split(&parts, filled);
    let mut spans: Vec<Span<'static>> = widths
        .iter()
        .zip(PHASES)
        .filter(|(width, _)| **width > 0)
        .map(|(width, (mark, color))| Span::styled(mark.repeat(*width), Style::default().fg(color)))
        .collect();
    let drawn: usize = widths.iter().sum();
    if drawn < cells {
        spans.push(Span::styled(
            "░".repeat(cells - drawn),
            Style::default().fg(DIM),
        ));
    }
    spans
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
    let computed = cells - filled;
    let mut spans = Vec::new();
    if filled > 0 {
        spans.push(Span::styled("▄".repeat(filled), Style::default().fg(GREEN)));
    }
    if computed > 0 {
        spans.push(Span::styled(
            "▄".repeat(computed),
            Style::default().fg(BLUE),
        ));
    }
    spans
}

#[cfg(test)]
#[path = "tests/phase_bar.rs"]
mod tests;
