// SPDX-License-Identifier: MIT
//! Horizontal capacity and share meters. Each partial cell belongs to
//! both segments when the track represents a second measured quantity.
use crate::theme::{DIM, PANEL};
use ratatui::{layout::Rect, Frame};
use ratatui::{
    style::{Color, Style},
    text::Span,
};

const LEFT: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

pub(crate) fn stipple_meter(percent: f64, width: usize, color: Color) -> Vec<Span<'static>> {
    share(percent, width, color, None)
}

pub(crate) fn share(
    percent: f64,
    width: usize,
    color: Color,
    rest: Option<Color>,
) -> Vec<Span<'static>> {
    let units = ((percent.clamp(0., 100.) / 100.) * (width * 8) as f64).round() as usize;
    let (full, part) = (units / 8, units % 8);
    let mut spans = Vec::with_capacity(3);
    let mut filled = "█".repeat(full);
    if part > 0 && rest.is_none() {
        filled.push(LEFT[part]);
    }
    if !filled.is_empty() {
        let style = Style::default().fg(color);
        spans.push(Span::styled(
            filled,
            if rest.is_some() {
                style.bg(color)
            } else {
                style
            },
        ));
    }
    if let Some(track) = rest.filter(|_| part > 0) {
        spans.push(Span::styled(
            LEFT[part].to_string(),
            Style::default().fg(color).bg(track),
        ));
    }
    let empty = width - units.div_ceil(8);
    if empty > 0 {
        spans.push(match rest {
            Some(track) => Span::styled("█".repeat(empty), Style::default().fg(track).bg(track)),
            None => Span::styled("░".repeat(empty), Style::default().fg(DIM)),
        });
    }
    spans
}

/// Allocate segments in display order. Overflow clips at the budget.
pub(crate) fn stacked(width: usize, segments: &[(usize, Color)]) -> Vec<Span<'static>> {
    let mut room = width;
    let mut spans = Vec::with_capacity(segments.len() + 1);
    for &(cells, color) in segments {
        let len = cells.min(room);
        if len > 0 {
            spans.push(Span::styled("█".repeat(len), Style::default().fg(color)));
        }
        room -= len;
    }
    if room > 0 {
        spans.push(Span::styled("░".repeat(room), Style::default().fg(DIM)));
    }
    spans
}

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

pub(crate) fn marked(widths: &[usize], marks: &[(&str, Color)]) -> Vec<Span<'static>> {
    widths
        .iter()
        .zip(marks)
        .filter(|(width, _)| **width > 0)
        .map(|(width, (mark, color))| {
            Span::styled(mark.repeat(*width), Style::default().fg(*color))
        })
        .collect()
}

/// A row of observations relative to a common total. Preserve brief
/// phases by assigning at least one cell to every positive component.
pub(crate) fn parts(
    values: &[f64],
    total: f64,
    cells: usize,
    marks: &[(&str, Color)],
    track: bool,
) -> Vec<Span<'static>> {
    let sum: f64 = values.iter().filter(|p| **p > 0.).sum();
    let filled = if total > 0. || track && sum > 0. {
        ((sum / total.max(sum)) * cells as f64).round() as usize
    } else {
        0
    };
    let widths = split(
        values,
        filled
            .max(values.iter().filter(|p| **p > 0.).count())
            .min(cells),
    );
    let mut spans = marked(&widths, marks);
    let drawn: usize = widths.iter().sum();
    if drawn < cells {
        spans.push(if track {
            Span::styled("░".repeat(cells - drawn), Style::default().fg(DIM))
        } else {
            Span::raw(" ".repeat(cells - drawn))
        });
    }
    spans
}

/// A capacity meter with a stippled free region. Clip in priority order.
pub(crate) fn capacity(
    frame: &mut Frame,
    area: Rect,
    used: impl IntoIterator<Item = (u16, Color)>,
) {
    if area.is_empty() {
        return;
    }
    let mut x = area.x;
    let b = frame.buffer_mut();
    for (count, color) in used {
        for _ in 0..count.min(area.right() - x) {
            b[(x, area.y)].set_symbol("█").set_fg(color).set_bg(color);
            x += 1;
        }
    }
    for x in x..area.right() {
        b[(x, area.y)].set_symbol("░").set_fg(DIM).set_bg(PANEL);
    }
}

/// Integer measurements partitioning a capacity, including free space.
/// Preserve the total width even when none of the shares round exactly.
pub(crate) fn partition<const N: usize>(sizes: [u64; N], width: u64, total: u64) -> [u16; N] {
    debug_assert!(total > 0 && sizes.iter().sum::<u64>() == total);
    // Largest-remainder rounding keeps every column assigned exactly once.
    let mut columns = sizes.map(|size| u128::from(size) * u128::from(width) / u128::from(total));
    let assigned: u128 = columns.iter().sum();
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| {
        std::cmp::Reverse(u128::from(sizes[i]) * u128::from(width) % u128::from(total))
    });
    for &i in order.iter().take((u128::from(width) - assigned) as usize) {
        columns[i] += 1;
    }
    columns.map(|v| v as u16)
}

/// Median and upper percentile on a shared logarithmic axis.
pub(crate) fn log_range(
    pair: (f64, Option<f64>),
    cells: usize,
    decades: f64,
    color: Color,
) -> Vec<Span<'static>> {
    if cells == 0 {
        return Vec::new();
    }
    let cell = |ms: f64| {
        let position = ms.clamp(1.0, 10f64.powf(decades)).log10();
        (position / decades * (cells - 1) as f64).round() as usize
    };
    let from = cell(pair.0);
    let to = pair.1.map_or(from, |p95| cell(p95).max(from));
    let mut range = String::from("●");
    if to > from {
        range.push_str(&"━".repeat(to - from - 1));
        range.push('┥');
    }
    let track = Style::default().fg(crate::theme::DIM);
    vec![
        Span::styled("·".repeat(from), track),
        Span::styled(range, Style::default().fg(color)),
        Span::styled("·".repeat(cells - 1 - to), track),
    ]
}
