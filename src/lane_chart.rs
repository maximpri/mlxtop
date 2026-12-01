// SPDX-License-Identifier: MIT
//! Disk traffic as two labelled lanes, `read` above `write`: swap, file
//! paging and the engine's own disk work, where which way the bytes go
//! matters as much as how many there are.
//!
//! Each lane is a plain bar chart on its own baseline, named at its left
//! with its own scale, so neither has to be read upside down or against
//! the other's axis. A lane with nothing in the window keeps one line.
use crate::chart_render::{chart_axis_label, chart_columns, stretch_chart_columns};
use crate::domain::{ChartMetric, ChartPoint, Split, Tone};
use crate::theme::{DIM, MUTED};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::collections::VecDeque;

/// Whether `metric` is drawn as read and write lanes.
pub(crate) fn lanes(metric: ChartMetric) -> bool {
    matches!(
        metric,
        ChartMetric::Swap | ChartMetric::FileIo | ChartMetric::Disk
    )
}

/// The read and written parts of a sample: the split's lower part is what
/// was read, the rest what was written.
fn parts(value: Option<u64>, split: Option<Split>) -> Option<(u64, u64)> {
    let value = value?;
    let read = split.map_or(value, |split| split.lower.min(value));
    Some((read, value - read))
}

/// Eighths of `rows` cells that `value` fills against `top`; anything
/// measured shows as at least one eighth.
fn eighths(value: u64, top: u64, rows: usize) -> usize {
    if value == 0 || rows == 0 {
        return 0;
    }
    let total = rows as u128 * 8;
    let filled =
        (u128::from(value.min(top)) * total + u128::from(top.max(1)) / 2) / u128::from(top.max(1));
    filled.clamp(1, total) as usize
}

/// Draws the lanes into `area`: names and scales in the first
/// `label_width` columns, bars in the rest, newest at the right. Each
/// lane's axis is no lower than `floor`, so a trickle stays a short bar.
pub(crate) fn draw(
    frame: &mut Frame,
    area: Rect,
    history: &VecDeque<ChartPoint>,
    visible: usize,
    label_width: usize,
    floor: u64,
) {
    let height = usize::from(area.height);
    let width = usize::from(area.width).saturating_sub(label_width);
    if height < 2 || width == 0 {
        return;
    }
    let points = chart_columns(history, visible);
    let samples = points.len().max(1);
    let columns = stretch_chart_columns(&points, width);
    let gaps = width >= 2 * samples;
    let peak = |pick: fn((u64, u64)) -> u64| {
        columns
            .iter()
            .filter_map(|point| parts(point.value, point.split))
            .map(pick)
            .max()
            .unwrap_or(0)
    };
    let (read_peak, write_peak) = (peak(|(read, _)| read), peak(|(_, write)| write));
    // Busy lanes share the rows; a quiet one keeps a single line.
    let read_rows = match (read_peak > 0, write_peak > 0) {
        (true, false) => height - 1,
        (false, true) => 1,
        _ => height.div_ceil(2),
    };
    let lanes = [
        ("read", read_peak, 0, read_rows),
        ("write", write_peak, read_rows, height - read_rows),
    ];
    // (glyph, tone, filled background) per cell, and each row's label.
    let mut cells = vec![vec![(' ', Tone::Muted, false); width]; height];
    let mut labels = vec![(String::new(), MUTED); height];
    for (lane, (name, peak, first, rows)) in lanes.into_iter().enumerate() {
        let bottom = first + rows - 1;
        let top = crate::chart_scale::ceiling_bytes(peak, floor.max(1));
        if peak == 0 {
            labels[bottom] = (format!("{name} · none "), MUTED);
        } else {
            labels[bottom] = (format!("{name} "), MUTED);
            if rows > 1 {
                labels[first] = (
                    format!("{} ", chart_axis_label(ChartMetric::Swap, top)),
                    DIM,
                );
            }
        }
        for (column, point) in columns.iter().enumerate() {
            if gaps && (column + 1) * samples / width != column * samples / width {
                continue;
            }
            let Some(pair) = parts(point.value, point.split) else {
                continue;
            };
            let value = if lane == 0 { pair.0 } else { pair.1 };
            let filled = eighths(value, top, rows);
            // A measured zero marks the lane's baseline, so it is told
            // from a sample that is missing.
            if filled == 0 {
                cells[bottom][column] = ('▁', point.tone, false);
                continue;
            }
            for row in 0..rows {
                let part = filled.saturating_sub(row * 8).min(8);
                if part == 0 {
                    break;
                }
                let glyph = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][part];
                cells[bottom - row][column] = (glyph, point.tone, part == 8);
            }
        }
    }
    let lines: Vec<Line> = cells
        .iter()
        .zip(labels)
        .map(|(row_cells, (label, color))| {
            let mut spans = vec![Span::styled(
                format!("{label:>label_width$}"),
                Style::default().fg(color),
            )];
            for (glyph, tone, filled) in row_cells.iter().copied() {
                // Full cells are backgrounds: terminals leave gaps between
                // rows of block glyphs.
                let style = Style::default().fg(tone.color());
                spans.push(if filled {
                    Span::styled(" ", style.bg(tone.color()))
                } else {
                    Span::styled(glyph.to_string(), style)
                });
            }
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(Text::from(lines)), area);
}
