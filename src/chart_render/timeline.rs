// SPDX-License-Identifier: MIT
//! One time base for every plot, independent of terminal size or device.
use super::{chart_axis_label, RenderPoint};
use crate::{domain::ChartMetric, theme::MUTED};
use ratatui::{layout::Rect, style::Style, Frame};
use std::collections::VecDeque;

/// Sample buckets have left-inclusive boundaries. The right edge of a
/// plot (column == width) maps to the end of the window.
pub(crate) fn sample_index(column: usize, count: usize, width: usize) -> usize {
    column * count / width.max(1)
}

pub(super) fn cursor_column(offset: usize, count: usize, width: usize) -> Option<usize> {
    (offset > 0 && offset < count)
        .then(|| ((count - 1 - offset) * width).div_ceil(count))
        .filter(|&x| x < width)
}

/// The last `visible` samples of a per-sample history spread over `width`
/// plot columns, right-aligned, as every Overview chart's window is.
pub(crate) fn window_columns<T: Copy>(
    history: &VecDeque<Option<T>>,
    visible: usize,
    width: usize,
) -> Vec<Option<T>> {
    if visible == 0 || width == 0 {
        return Vec::new();
    }
    let start = history.len().saturating_sub(visible);
    let padding = visible - (history.len() - start);
    (0..width)
        .map(|column| {
            sample_index(column, visible, width)
                .checked_sub(padding)
                .and_then(|offset| history.get(start + offset).copied().flatten())
        })
        .collect()
}

/// `text` with trailing ` · ` fields dropped until it fits `room`: a field
/// goes whole, never cut mid-word. A single field longer than the room is
/// left for the frame to clip.
pub(crate) fn whole_fields(text: &str, room: usize) -> String {
    let mut kept = text;
    while kept.chars().count() > room {
        match kept.rsplit_once(" · ") {
            Some((rest, _)) => kept = rest,
            None => break,
        }
    }
    kept.to_owned()
}

// Nearest rank over individual polls, including reported zeroes but never gaps.
pub(crate) fn stats(points: &[RenderPoint]) -> Option<[f64; 4]> {
    let mut rates: Vec<_> = points.iter().filter_map(|p| p.value).collect();
    rates.sort_unstable();
    let n = rates.len();
    let min = *rates.first()?;
    let sum = rates.iter().map(|v| *v as f64).sum::<f64>();
    Some([
        min as f64,
        sum / n as f64,
        rates[(95 * n).div_ceil(100) - 1] as f64,
        rates[n - 1] as f64,
    ])
}

fn time_axis(frame: &mut Frame, row: Rect, count: usize, age_label: impl Fn(usize) -> String) {
    if row.width < 13 || row.height == 0 || count < 2 {
        return;
    }
    let b = frame.buffer_mut();
    let style = Style::default().fg(MUTED);
    let label = age_label(count - 1);
    b.set_stringn(row.x, row.y, label, 10, style);
    if row.width >= 29 {
        let mid = (count - 1) / 2;
        let t = age_label(mid);
        b.set_stringn(
            row.x + (row.width - t.chars().count() as u16) / 2,
            row.y,
            t,
            10,
            style,
        );
    }
    b.set_string(row.right() - 3, row.y, "now", style);
}

/// Keep room for at least three rows of data and reserve the same rows
/// even when the current sample is missing.
pub(super) fn rate_axes(
    frame: &mut Frame,
    inner: &mut Rect,
    metric: ChartMetric,
    points: &[RenderPoint],
    gutter: usize,
    age_label: impl Fn(usize) -> String,
) {
    let width = usize::from(inner.width).saturating_sub(gutter);
    if inner.height < 5 || width < 24 {
        return;
    }
    if let Some([min, avg, p95, max]) = stats(points) {
        let f = |n: f64| chart_axis_label(metric, n.round() as u64);
        let text = format!(
            "min {} · avg {} · p95 {} · max {}",
            f(min),
            f(avg),
            f(p95),
            f(max)
        );
        frame.buffer_mut().set_string(
            inner.x,
            inner.y,
            whole_fields(&text, usize::from(inner.width)),
            Style::default().fg(MUTED),
        );
    }
    inner.y += 1;
    inner.height -= 2;
    time_axis(
        frame,
        Rect::new(inner.x + gutter as u16, inner.bottom(), width as u16, 1),
        points.len(),
        age_label,
    );
}
