// SPDX-License-Identifier: MIT
//! Disk traffic as two labelled lanes, `read` above `write`: swap, file
//! paging and the engine's own disk work, where which way the bytes go
//! matters as much as how many there are. Generation as a lane per
//! request while several share the model.
//!
//! Each disk lane is a bar chart on its own baseline, named at its left
//! with its own scale, so neither has to be read upside down or against
//! the other's axis. A lane with nothing in the window keeps one line.
use crate::chart_render::{
    chart_axis_label, chart_columns, draw_trace, stretch_chart_columns, RenderPoint, TraceCell,
};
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

/// A sample's lanes: the streamed lookup table's reads, the other reads,
/// and the writes.
fn lane_parts(value: Option<u64>, split: Option<Split>) -> Option<[u64; 3]> {
    let (read, write) = parts(value, split)?;
    let table = split.map_or(0, |split| split.table.min(read));
    Some([table, read - table, write])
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
    let peak = |lane: usize| {
        columns
            .iter()
            .filter_map(|point| lane_parts(point.value, point.split))
            .map(|parts| parts[lane])
            .max()
            .unwrap_or(0)
    };
    let (table_peak, read_peak, write_peak) = (peak(0), peak(1), peak(2));
    // A lookup table the runtime streams by design (an n-gram table) gets
    // a lane of its own above the other reads, while the window holds any
    // and there is room for three. Lane 3 is every read, the table's too.
    let lanes: Vec<(&str, u64, usize, usize, usize)> = if table_peak > 0 && height >= 3 {
        // Busy lanes share the rows; a quiet one keeps a single line.
        let busy = [table_peak, read_peak, write_peak].map(|peak| peak > 0);
        let quiet = busy.iter().filter(|busy| !**busy).count();
        let spare = height - quiet;
        let shares = busy.iter().filter(|busy| **busy).count().max(1);
        let mut rows = busy.map(|busy| if busy { spare / shares } else { 1 });
        // What doesn't divide goes to the first busy lane.
        if let Some(first) = busy.iter().position(|busy| *busy) {
            rows[first] += spare - (spare / shares) * shares;
        }
        vec![
            ("n-gram table", table_peak, 0, rows[0], 0),
            ("read", read_peak, rows[0], rows[1], 1),
            ("write", write_peak, rows[0] + rows[1], rows[2], 2),
        ]
    } else {
        let read_peak = read_peak + table_peak;
        // Busy lanes share the rows; a quiet one keeps a single line.
        let read_rows = match (read_peak > 0, write_peak > 0) {
            (true, false) => height - 1,
            (false, true) => 1,
            _ => height.div_ceil(2),
        };
        vec![
            ("read", read_peak, 0, read_rows, 3),
            ("write", write_peak, read_rows, height - read_rows, 2),
        ]
    };
    // (glyph, tone, filled background) per cell, and each row's label.
    let mut cells = vec![vec![TraceCell::EMPTY; width]; height];
    let mut labels = vec![(String::new(), MUTED); height];
    for (name, peak, first, rows, lane) in lanes {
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
            let Some(parts) = lane_parts(point.value, point.split) else {
                continue;
            };
            let value = if lane == 3 {
                parts[0] + parts[1]
            } else {
                parts[lane]
            };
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
    cells: &mut [Vec<TraceCell>],
    column: usize,
    bottom: usize,
    rows: usize,
    filled: usize,
    tone: Tone,
) {
    if filled == 0 {
        cells[bottom][column] = TraceCell {
            glyph: '▁',
            tone,
            fill: false,
        };
        return;
    }
    for row in 0..rows {
        let part = filled.saturating_sub(row * 8).min(8);
        if part == 0 {
            break;
        }
        let glyph = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][part];
        cells[bottom - row][column] = TraceCell {
            glyph,
            tone,
            fill: false,
        };
    }
}

/// The lanes' cells, each row after its label.
fn paint(
    frame: &mut Frame,
    area: Rect,
    cells: &[Vec<TraceCell>],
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
            for &TraceCell { glyph, tone, .. } in row_cells {
                // Full cells are backgrounds: terminals leave gaps between
                // rows of block glyphs.
                let style = Style::default().fg(if glyph == '─' { DIM } else { tone.color() });
                spans.push(if glyph == '█' {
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

/// What a generation lane's key begins with when the lane is a
/// conversation's: `conversation:A`. Any other key is a request's id.
pub(crate) const CONVERSATION_KEY: &str = "conversation:";

/// One lane: the keys that took it in turn, and the last sample any of
/// them wrote in.
struct Lane<'a> {
    occupants: Vec<&'a str>,
    last: usize,
}

/// The window's samples and its lanes; None while no two requests
/// generated at once.
///
/// A conversation keeps a lane of its own, and the conversations' lanes come first,
/// in the order of their letters: the same conversation is in the same place
/// for as long as the same conversations are in the window. Requests outside any
/// conversation share lanes under them, a request that starts after another
/// ended taking its lane, so there are as many as ran at once.
struct Lanes<'a> {
    samples: Vec<(Tone, &'a Vec<(String, u64)>)>,
    lanes: Vec<Lane<'a>>,
}

impl<'a> Lanes<'a> {
    /// The lanes a plot `height` rows tall draws, in their order, and how
    /// many it leaves out: each lane needs a row, and short of rows the
    /// lanes that wrote most recently keep theirs.
    fn fitting(&self, height: usize) -> (Vec<&Lane<'a>>, usize) {
        if self.lanes.len() <= height {
            return (self.lanes.iter().collect(), 0);
        }
        let mut recent: Vec<usize> = (0..self.lanes.len()).collect();
        recent.sort_by_key(|lane| std::cmp::Reverse(self.lanes[*lane].last));
        recent.truncate(height);
        recent.sort_unstable();
        (
            recent.iter().map(|lane| &self.lanes[*lane]).collect(),
            self.lanes.len() - height,
        )
    }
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
    // A conversation's lane is its own, by its letter (A … Z, then AA …).
    let letter = |id: &str| id.strip_prefix(CONVERSATION_KEY).map(str::to_owned);
    let mut conversations: Vec<(String, &str, usize)> = spans
        .iter()
        .filter_map(|(id, _, last)| Some((letter(id)?, *id, *last)))
        .collect();
    conversations.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
    let mut lanes: Vec<Lane> = conversations
        .into_iter()
        .map(|(_, id, last)| Lane {
            occupants: vec![id],
            last,
        })
        .collect();
    // Under them, a request's lane is free once its last sample is behind.
    let shared = lanes.len();
    for (id, first, last) in spans.iter().filter(|(id, _, _)| letter(id).is_none()) {
        match lanes[shared..].iter_mut().find(|lane| lane.last < *first) {
            Some(lane) => {
                lane.occupants.push(id);
                lane.last = *last;
            }
            None => lanes.push(Lane {
                occupants: vec![id],
                last: *last,
            }),
        }
    }
    Some(Lanes { samples, lanes })
}

/// Whether the generation chart draws request lanes in a plot `height`
/// rows tall: while requests ran at once in the window and it has a row.
pub(crate) fn shows_requests(
    history: &VecDeque<ChartPoint>,
    speeds: &VecDeque<Vec<(String, u64)>>,
    visible: usize,
    height: usize,
) -> bool {
    height > 0 && plan(history, speeds, visible).is_some()
}

/// How many lanes a plot `height` rows tall leaves out, for the bottom
/// edge to say (`+2 more`); 0 while every lane has a row.
pub(crate) fn requests_hidden(
    history: &VecDeque<ChartPoint>,
    speeds: &VecDeque<Vec<(String, u64)>>,
    visible: usize,
    height: usize,
) -> usize {
    plan(history, speeds, visible).map_or(0, |plan| plan.fitting(height).1)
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
/// With several conversations the caller keys `speeds` by conversation
/// ([`CONVERSATION_KEY`]), so a lane is a conversation's, named by its letter in its
/// colour (`name` gives a lane's label and colour from its key), and the
/// conversations' lanes are in the order of their letters.
///
/// Every lane drawn is the same height, so two lines the same height are the
/// same speed whichever lanes they are in; rows left over stay empty above
/// them. Short of a row each, the lanes that wrote most recently are drawn
/// and [`requests_hidden`] counts the rest.
///
/// Draws nothing and returns false when one request (or none) generated at
/// a time in the window, or there is no row to draw in: the summed chart is
/// drawn then.
pub(crate) fn requests(
    frame: &mut Frame,
    area: Rect,
    history: &VecDeque<ChartPoint>,
    speeds: &VecDeque<Vec<(String, u64)>>,
    visible: usize,
    thresholds: crate::config::Thresholds,
    name: &dyn Fn(&str) -> (String, ratatui::style::Color),
) -> bool {
    let Some(plan) = plan(history, speeds, visible) else {
        return false;
    };
    let height = usize::from(area.height);
    let label_width = LANE_LABEL_WIDTH.min(usize::from(area.width));
    let width = usize::from(area.width).saturating_sub(label_width);
    if height == 0 || width == 0 {
        return false;
    }
    let (lanes, _) = plan.fitting(height);
    let samples = &plan.samples;
    let top = lanes_top(samples);
    let lane_rows = height / lanes.len();
    let mut cells = vec![vec![TraceCell::EMPTY; width]; height];
    let mut labels = vec![(String::new(), MUTED); height];
    // The window is `visible` samples wide, its newest at the right, as on
    // every chart; a history shorter than that leaves the left empty.
    let columns = visible.max(1);
    let padding = columns.saturating_sub(samples.len());
    let mut first = height - lane_rows * lanes.len();
    for Lane { occupants, .. } in lanes {
        let bottom = first + lane_rows - 1;
        let latest = occupants.last().copied().unwrap_or_default();
        let (label, color) = name(latest);
        let label_row = first + (lane_rows - 1) / 2;
        let padded = if label.len() < label_width {
            format!("{label} ")
        } else {
            label
        };
        labels[label_row] = (padded, color);
        let mut previous = None;
        let mut points = Vec::with_capacity(width);
        for column in 0..width {
            let reading = (column * columns / width)
                .checked_sub(padding)
                .and_then(|index| samples.get(index))
                .and_then(|(tone, speeds)| {
                    speeds
                        .iter()
                        .find(|(id, _)| occupants.contains(&id.as_str()))
                        .map(|(id, speed)| (id.as_str(), *speed, *tone))
                });
            let id = reading.map(|(id, _, _)| id);
            let point = RenderPoint {
                value: reading.map(|(_, speed, _)| speed),
                tone: reading.map_or(Tone::Muted, |(_, _, tone)| tone),
                break_before: id != previous,
                split: None,
            };
            points.push(point);
            previous = id;
        }
        // Never put the last speed of a finished request beside a live one.
        let current = points[width - 1];
        if let Some(speed) = current.value.filter(|_| lane_rows >= 2) {
            let rate = format!("{:.1} ", speed as f64 / 10.0);
            if rate.len() <= label_width {
                labels[label_row + 1] = (rate, current.tone.color());
            }
        }
        if lane_rows < 3 {
            // One row of eighth blocks keeps eight speed levels even when
            // a stepped trace would have only one or two.
            for (column, point) in points.iter().enumerate() {
                if let Some(speed) = point.value {
                    bar(
                        &mut cells,
                        column,
                        bottom,
                        1,
                        eighths(speed, top, 1),
                        point.tone,
                    );
                }
            }
        } else {
            // Separate each request's zero line from the next trace.
            cells[bottom].fill(TraceCell {
                glyph: '─',
                ..TraceCell::EMPTY
            });
            draw_trace(
                &mut cells[first..=bottom],
                &points,
                ChartMetric::Generation,
                (0, top),
                thresholds,
            );
        }
        first += lane_rows;
    }
    paint(frame, area, &cells, labels, label_width);
    true
}

/// Match the rate axis so the lane shows the newest sample even when
/// the chart has exactly one column per poll.
const LANE_LABEL_WIDTH: usize = 6;
