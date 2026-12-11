// SPDX-License-Identifier: MIT
//! The runtime's memory footprint over time, on the Processes view.
//!
//! The view said the footprint, its lifetime peak and its growth as three
//! numbers on one line; the growth changed every second and the eye could
//! not follow it. Charted, a load, a leak and a steady server each have a
//! shape.
//!
//! A loaded model's footprint is tens of GiB and moves by tens of MiB, so
//! an axis from zero would draw a flat block. The axis spans what the
//! window holds, rounded outward, and both its ends are labelled; it starts
//! at zero only when the window includes a load from near nothing.
use crate::chart_render::bar_cells;
use crate::formatting::bytes;
use crate::theme::{CYAN, MUTED};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::Frame;
use std::collections::VecDeque;

/// Columns kept for the axis labels (`27.2 GiB`), and the gap after them.
const GUTTER: u16 = 10;
const MIB: u64 = 1 << 20;

/// The axis for `values`: its low and high ends. From zero when the lowest
/// is under half the highest (a model loading); else the values' own span
/// rounded outward to a step that keeps a quarter of the axis for each, at
/// least 128 MiB above 1 GiB so the two labels never read the same.
pub(crate) fn axis(values: impl Iterator<Item = u64>) -> Option<(u64, u64)> {
    let (low, high) = values.fold(None, |range: Option<(u64, u64)>, value| {
        Some(range.map_or((value, value), |(low, high)| {
            (low.min(value), high.max(value))
        }))
    })?;
    let least = if high >= 1024 * MIB {
        128 * MIB
    } else {
        16 * MIB
    };
    let mut step = least;
    while (high - low) > 4 * step {
        step *= 2;
    }
    let top = high.div_ceil(step).max(1) * step;
    if low < high / 2 {
        return Some((0, top));
    }
    let bottom = low / step * step;
    Some((bottom, if top > bottom { top } else { bottom + step }))
}

/// Whether `history` has enough to draw: two readings.
pub(crate) fn has_trend(history: &VecDeque<Option<u64>>) -> bool {
    history.iter().flatten().take(2).count() == 2
}

/// Draws `history` in `area`, the newest sample at the right edge, one
/// column a sample. `peak` is drawn as a dashed line where the axis reaches
/// it. Returns whether it drew the peak, for the caller to name it.
pub(crate) fn draw(
    frame: &mut Frame,
    area: Rect,
    history: &VecDeque<Option<u64>>,
    peak: Option<u64>,
) -> bool {
    if area.width <= GUTTER + 1 || area.height < 2 {
        return false;
    }
    let plot = Rect::new(area.x + GUTTER, area.y, area.width - GUTTER, area.height);
    let shown: Vec<Option<u64>> = history
        .iter()
        .rev()
        .take(usize::from(plot.width))
        .copied()
        .collect();
    let Some((bottom, top)) = axis(shown.iter().flatten().copied()) else {
        return false;
    };
    let height = usize::from(plot.height);
    let percent =
        |value: u64| (value.clamp(bottom, top) - bottom) as f64 * 100.0 / (top - bottom) as f64;
    let buffer = frame.buffer_mut();
    let muted = Style::default().fg(MUTED);
    // The axis: its two ends, right-aligned before the plot.
    for (y, value) in [(area.y, top), (area.bottom() - 1, bottom)] {
        let label = format!("{:>width$}", bytes(value), width = usize::from(GUTTER - 1));
        buffer.set_string(area.x, y, label, muted);
    }
    // The lifetime peak, where the axis reaches it.
    let guide = peak
        .filter(|peak| (bottom..=top).contains(peak) && *peak > bottom)
        .map(|peak| {
            let row = ((percent(peak) / 100.0) * height as f64).ceil() as usize;
            plot.bottom() - (row.clamp(1, height) as u16)
        });
    if let Some(y) = guide {
        buffer.set_string(plot.x, y, "┄".repeat(usize::from(plot.width)), muted);
    }
    for (back, value) in shown.iter().enumerate() {
        let Some(value) = value else { continue };
        let x = plot.right() - 1 - back as u16;
        // A reading at the axis's low end is still a reading: one eighth.
        let cells = bar_cells((percent(*value).round() as u64).max(1), height);
        for (up, glyph) in cells.into_iter().enumerate() {
            buffer.set_string(
                x,
                plot.bottom() - 1 - up as u16,
                glyph.to_string(),
                Style::default().fg(CYAN),
            );
        }
    }
    guide.is_some()
}

#[cfg(test)]
#[path = "tests/footprint_chart.rs"]
mod tests;
