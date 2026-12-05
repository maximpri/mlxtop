// SPDX-License-Identifier: MIT
//! Disk traffic as two labelled lanes, `read` above `write`: swap, file
//! paging and the engine's own disk work, where which way the bytes go
//! matters as much as how many there are. Generation as a lane per
//! request while several share the model.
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
    let mut cells: Vec<Vec<Cell>> = vec![vec![(' ', Tone::Muted, false); width]; height];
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
            bar(
                &mut cells,
                column,
                bottom,
                rows,
                eighths(value, top, rows),
                point.tone,
            );
        }
    }
    paint(frame, area, &cells, labels, label_width);
}

/// One bar in a lane whose lowest row is `bottom`, `filled` eighths tall.
/// A measured zero marks the lane's baseline, so it is told from a sample
/// that is missing.
fn bar(
    cells: &mut [Vec<Cell>],
    column: usize,
    bottom: usize,
    rows: usize,
    filled: usize,
    tone: Tone,
) {
    if filled == 0 {
        cells[bottom][column] = ('▁', tone, false);
        return;
    }
    for row in 0..rows {
        let part = filled.saturating_sub(row * 8).min(8);
        if part == 0 {
            break;
        }
        let glyph = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][part];
        cells[bottom - row][column] = (glyph, tone, part == 8);
    }
}

/// (glyph, tone, filled background) of one plot cell.
type Cell = (char, Tone, bool);

/// The lanes' cells, each row after its label.
fn paint(
    frame: &mut Frame,
    area: Rect,
    cells: &[Vec<Cell>],
    labels: Vec<(String, ratatui::style::Color)>,
    label_width: usize,
) {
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

/// The window's samples and its lanes, each the requests that took it in
/// turn; None while no two requests generated at once.
struct Lanes<'a> {
    samples: Vec<(Tone, &'a Vec<(String, u64)>)>,
    lanes: Vec<Vec<&'a str>>,
}

fn plan<'a>(
    history: &VecDeque<ChartPoint>,
    speeds: &'a VecDeque<Vec<(String, u64)>>,
    visible: usize,
) -> Option<Lanes<'a>> {
    // Both histories end at the newest sample.
    let shared = history.len().min(speeds.len()).min(visible);
    let samples: Vec<(Tone, &Vec<(String, u64)>)> = (0..shared)
        .map(|back| {
            (
                history[history.len() - shared + back].tone,
                &speeds[speeds.len() - shared + back],
            )
        })
        .collect();
    if !samples.iter().any(|(_, speeds)| speeds.len() > 1) {
        return None;
    }
    // Each request's first and last sample, in order of arrival.
    let mut spans: Vec<(&str, usize, usize)> = Vec::new();
    for (index, (_, speeds)) in samples.iter().enumerate() {
        for (id, _) in speeds.iter() {
            match spans.iter_mut().find(|(known, _, _)| *known == id) {
                Some(span) => span.2 = index,
                None => spans.push((id, index, index)),
            }
        }
    }
    // A lane is free once its request's last sample is behind.
    let mut lanes: Vec<Vec<&str>> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    for (id, first, last) in &spans {
        match ends.iter().position(|end| end < first) {
            Some(lane) => {
                lanes[lane].push(id);
                ends[lane] = *last;
            }
            None => {
                lanes.push(vec![id]);
                ends.push(*last);
            }
        }
    }
    Some(Lanes { samples, lanes })
}

/// Whether the generation chart draws request lanes in a plot `height`
/// rows tall.
pub(crate) fn shows_requests(
    history: &VecDeque<ChartPoint>,
    speeds: &VecDeque<Vec<(String, u64)>>,
    visible: usize,
    height: usize,
) -> bool {
    plan(history, speeds, visible).is_some_and(|plan| plan.lanes.len() <= height)
}

/// The top of the request lanes' shared scale, in the chart's tok/s × 10,
/// when the generation chart draws them: the bottom edge says it once.
pub(crate) fn requests_top(
    history: &VecDeque<ChartPoint>,
    speeds: &VecDeque<Vec<(String, u64)>>,
    visible: usize,
) -> Option<u64> {
    plan(history, speeds, visible).map(|plan| lanes_top(&plan.samples))
}

fn lanes_top(samples: &[(Tone, &Vec<(String, u64)>)]) -> u64 {
    let peak = samples
        .iter()
        .flat_map(|(_, speeds)| speeds.iter().map(|(_, speed)| *speed))
        .max()
        .unwrap_or(0);
    crate::chart_scale::ceiling(peak, 10)
}

/// Generation as a lane per request while more than one shared the model
/// in the window, every lane on one scale: the request getting less of the
/// model is the shorter lane, where the summed speed hides it. A request
/// that starts after another ended takes its lane, so there are as many
/// lanes as requests ran at once; each is named by its latest request.
///
/// With several sessions the caller keys `speeds` by session, so a lane is
/// a session's, named by its letter in its colour: `name` gives a lane's
/// label and colour from its key.
///
/// Draws nothing and returns false when one request (or none) generated at
/// a time in the window, or the lanes would not each get a row: the summed
/// chart is drawn then.
pub(crate) fn requests(
    frame: &mut Frame,
    area: Rect,
    history: &VecDeque<ChartPoint>,
    speeds: &VecDeque<Vec<(String, u64)>>,
    visible: usize,
    name: &dyn Fn(&str) -> (String, ratatui::style::Color),
) -> bool {
    let Some(Lanes { samples, lanes }) = plan(history, speeds, visible) else {
        return false;
    };
    let height = usize::from(area.height);
    let label_width = LANE_LABEL_WIDTH.min(usize::from(area.width));
    let width = usize::from(area.width).saturating_sub(label_width);
    if lanes.len() > height || width == 0 {
        return false;
    }
    let top = lanes_top(&samples);
    // Earlier lanes take the rows left over.
    let rows: Vec<usize> = (0..lanes.len())
        .map(|lane| height / lanes.len() + usize::from(lane < height % lanes.len()))
        .collect();
    let mut cells: Vec<Vec<Cell>> = vec![vec![(' ', Tone::Muted, false); width]; height];
    let mut labels = vec![(String::new(), MUTED); height];
    // The window is `visible` samples wide, its newest at the right, as on
    // every chart; a history shorter than that leaves the left empty.
    let columns = visible.max(1);
    let padding = columns.saturating_sub(samples.len());
    let gaps = width >= 2 * columns;
    let mut first = 0;
    for (lane, occupants) in lanes.iter().enumerate() {
        let lane_rows = rows[lane];
        let bottom = first + lane_rows - 1;
        let latest = occupants.last().copied().unwrap_or_default();
        // Only the request's name: the lanes share one scale, which the
        // bottom edge gives once (`0–400 tok/s per request`).
        let (label, color) = name(latest);
        labels[bottom] = (format!("{label} "), color);
        for column in 0..width {
            let index = column * columns / width;
            if gaps && (column + 1) * columns / width != index {
                continue;
            }
            let Some((tone, speeds)) = index
                .checked_sub(padding)
                .and_then(|index| samples.get(index))
            else {
                continue;
            };
            let Some((_, speed)) = speeds
                .iter()
                .find(|(id, _)| occupants.contains(&id.as_str()))
            else {
                continue;
            };
            bar(
                &mut cells,
                column,
                bottom,
                lane_rows,
                eighths(*speed, top, lane_rows),
                *tone,
            );
        }
        first += lane_rows;
    }
    paint(frame, area, &cells, labels, label_width);
    true
}

/// A request lane's name: its number, as the queue and Journal show it,
/// and a space.
const LANE_LABEL_WIDTH: usize = 7;
