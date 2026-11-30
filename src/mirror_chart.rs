// SPDX-License-Identifier: MIT
//! Reads above a zero line, writes below it: swap and file paging, where
//! which way the traffic goes matters as much as how much there is.
//!
//! Direction, not colour, tells the two apart, so a bar under one row tall
//! still shows both, and colour stays free to grade the sample.
use crate::chart_render::{chart_axis_label, chart_columns, stretch_chart_columns};
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::theme::{DIM, MUTED};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::collections::VecDeque;

/// What a mirrored chart's two directions are called, in its legend.
pub(crate) fn directions(metric: ChartMetric) -> Option<(&'static str, &'static str)> {
    match metric {
        ChartMetric::Swap => Some(("in", "out")),
        ChartMetric::FileIo => Some(("read", "write")),
        _ => None,
    }
}

/// The legend for the panel's edge: ▲ for what is read, ▼ for what is
/// written, each arrow in the latest sample's grade.
pub(crate) fn legend(metric: ChartMetric, tone: Tone) -> Vec<Span<'static>> {
    let Some((up, down)) = directions(metric) else {
        return Vec::new();
    };
    let tone = if tone == Tone::Muted {
        Tone::Blue
    } else {
        tone
    };
    let arrow = |glyph: &str| Span::styled(glyph.to_owned(), Style::default().fg(tone.color()));
    let word = |text: String| Span::styled(text, Style::default().fg(MUTED));
    vec![
        arrow("▲"),
        word(format!(" {up} ")),
        arrow("▼"),
        word(format!(" {down} ")),
    ]
}

/// The read and written parts of a sample: the split's lower part is what
/// was read, the rest what was written.
fn parts(value: Option<u64>, split: Option<crate::domain::Split>) -> Option<(u64, u64)> {
    let value = value?;
    let read = split.map_or(value, |split| split.lower.min(value));
    Some((read, value - read))
}

/// One half's axis top: the busier direction in the window, never below
/// `floor`, so a trickle stays a small bar.
pub(crate) fn half_scale(history: &VecDeque<ChartPoint>, visible: usize, floor: u64) -> u64 {
    let peak = history
        .iter()
        .rev()
        .take(visible)
        .filter_map(|point| parts(point.value, point.split))
        .map(|(read, write)| read.max(write))
        .max()
        .unwrap_or(0);
    crate::chart_scale::ceiling_bytes(peak, floor.max(1))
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

/// Draws the plot into `area`: axis labels in the first `label_width`
/// columns, reads rising from the zero line, writes hanging below it.
pub(crate) fn draw(
    frame: &mut Frame,
    area: Rect,
    history: &VecDeque<ChartPoint>,
    visible: usize,
    label_width: usize,
    top: u64,
) {
    let height = usize::from(area.height);
    let width = usize::from(area.width).saturating_sub(label_width);
    if height < 3 || width == 0 {
        return;
    }
    // The zero line sits in the middle; an even height gives reads the
    // extra row.
    let up_rows = height / 2;
    let axis = up_rows;
    let down_rows = height - up_rows - 1;
    let points = chart_columns(history, visible);
    let samples = points.len().max(1);
    let columns = stretch_chart_columns(&points, width);
    let gaps = width >= 2 * samples;
    // (glyph, tone, filled background) per cell.
    let mut cells = vec![vec![(' ', Tone::Muted, false); width]; height];
    for cell in &mut cells[axis] {
        *cell = ('─', Tone::Muted, false);
    }
    for (column, point) in columns.iter().enumerate() {
        if gaps && (column + 1) * samples / width != column * samples / width {
            continue;
        }
        let Some((read, write)) = parts(point.value, point.split) else {
            continue;
        };
        let tone = point.tone;
        // A measured sample marks the zero line in its grade, so a measured
        // zero is told from a missing one.
        cells[axis][column] = ('─', tone, false);
        // Reads stand on the zero line.
        let up = eighths(read, top, up_rows);
        for row in 0..up_rows {
            let filled = up.saturating_sub(row * 8).min(8);
            if filled == 0 {
                break;
            }
            let glyph = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][filled];
            cells[axis - 1 - row][column] = (glyph, tone, filled == 8);
        }
        // Writes hang from it: whole cells, then a half or an eighth.
        let down = eighths(write, top, down_rows);
        for row in 0..down_rows {
            let filled = down.saturating_sub(row * 8).min(8);
            if filled == 0 {
                break;
            }
            let glyph = match filled {
                8 => '█',
                4..=7 => '▀',
                _ => '▔',
            };
            cells[axis + 1 + row][column] = (glyph, tone, filled == 8);
        }
    }
    // An idle window keeps its zero line, without a ceiling nothing reached.
    let idle = columns
        .iter()
        .all(|point| point.value.is_none_or(|value| value == 0));
    let label = |row: usize| -> String {
        if (row == 0 || row + 1 == height) && !idle {
            format!("{} ", chart_axis_label(ChartMetric::Swap, top))
        } else if row == axis {
            format!("{} ", chart_axis_label(ChartMetric::Swap, 0))
        } else {
            String::new()
        }
    };
    let lines: Vec<Line> = cells
        .iter()
        .enumerate()
        .map(|(row, row_cells)| {
            let mut spans = vec![Span::styled(
                format!("{:>label_width$}", label(row)),
                Style::default().fg(DIM),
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
