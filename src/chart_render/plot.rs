// SPDX-License-Identifier: MIT
//! Shared rasterizer. A metric determines the mark. Geometry only changes
//! its resolution. No target OS, device count or simulator flag is needed.
use super::{
    chart_axis_label, chart_columns, chart_columns_for_plot, chart_display_value, chart_form,
    memory_trace, stretch_chart_columns,
    timeline::{self, sample_index},
    trace_point, ChartForm, RenderPoint, TraceCell,
};
use crate::config::{load_tone, Thresholds};
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::terminal_caps::TerminalCaps;
use crate::theme::{CYAN, DIM, PANEL};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    symbols::braille::BRAILLE,
    text::{Line, Span, Text},
    widgets::Paragraph,
    Frame,
};
use std::collections::VecDeque;

pub(crate) const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Eighths of `rows` cells that `value` fills against `top`; anything
/// measured shows as at least one eighth.
pub(crate) fn eighths(value: u64, top: u64, rows: usize) -> usize {
    if value == 0 || rows == 0 {
        return 0;
    }
    let total = rows as u128 * 8;
    let filled =
        (u128::from(value.min(top)) * total + u128::from(top.max(1)) / 2) / u128::from(top.max(1));
    filled.clamp(1, total) as usize
}

/// One bar in a lane whose lowest row is `bottom`, `filled` eighths tall.
/// A measured zero marks the lane's baseline, so it is told from a sample
/// that is missing.
pub(crate) fn bar(
    cells: &mut [Vec<TraceCell>],
    column: usize,
    bottom: usize,
    rows: usize,
    filled: usize,
    tone: Tone,
) {
    if filled == 0 {
        cells[bottom][column] = TraceCell { glyph: '▁', tone };
        return;
    }
    for (row, part) in bar_rows(filled).take(rows) {
        let glyph = BLOCKS[part];
        cells[bottom - row][column] = TraceCell { glyph, tone };
    }
}

/// The lanes' cells, each row after its label.
pub(crate) fn paint(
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
            for &TraceCell { glyph, tone } in row_cells {
                // Full cells are backgrounds: terminals leave gaps between
                // rows of block glyphs.
                let style = Style::default().fg(if glyph == '─' { DIM } else { tone.color() });
                spans.push(if glyph == '█' {
                    Span::styled("█", style.bg(tone.color()))
                } else {
                    Span::styled(glyph.to_string(), style)
                });
            }
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(Text::from(lines)), area);
}

// At 1×, one column per sample; no connections across missing readings
// or changed process/provider identity. Callers fit the scale to visible samples.
pub(crate) fn count_trace(
    frame: &mut Frame,
    area: Rect,
    values: &[Option<u64>],
    breaks: &[bool],
    ceiling: u64,
    color: Color,
    zoom: u16,
) {
    if area.is_empty() || ceiling == 0 {
        return;
    }
    let mut previous: Option<u16> = None;
    let mut previous_index = None;
    for column in 0..area.width {
        let from_right = usize::from((area.width - 1 - column) / zoom.max(1));
        let Some(i) = values.len().checked_sub(from_right + 1) else {
            continue;
        };
        let value = &values[i];
        if previous_index != Some(i) && breaks.get(i).copied().unwrap_or(false) {
            previous = None;
        }
        previous_index = Some(i);
        let Some(value) = value else {
            previous = None;
            continue;
        };
        let x = area.x + column;
        let scaled = ((u128::from((*value).min(ceiling)) * u128::from(area.height - 1)
            + u128::from(ceiling) / 2)
            / u128::from(ceiling)) as u16;
        let y = area.bottom() - 1 - scaled;
        let mut glyph = "━";
        if let Some(old_y) = previous.filter(|old_y| *old_y != y) {
            for row in old_y.min(y) + 1..old_y.max(y) {
                frame.buffer_mut()[(x, row)].set_symbol("┃").set_fg(color);
            }
            frame.buffer_mut()[(x, old_y)]
                .set_symbol(if y > old_y { "┓" } else { "┛" })
                .set_fg(color);
            glyph = if y > old_y { "┗" } else { "┏" };
        }
        frame.buffer_mut()[(x, y)]
            .set_symbol(if *value > ceiling { "↑" } else { glyph })
            .set_fg(color);
        previous = Some(y);
    }
}

pub(crate) fn history(
    frame: &mut Frame,
    inner: Rect,
    samples: &VecDeque<ChartPoint>,
    count: usize,
    high: u64,
    label: impl Fn(u64) -> String,
    bands: Option<(u64, u64)>,
) {
    if inner.width <= 6 || inner.height < 3 {
        trace(frame, inner, &chart_columns(samples, count), high, bands);
        return;
    }
    let plot = Rect::new(inner.x + 6, inner.y, inner.width - 6, inner.height);
    let b = frame.buffer_mut();
    for (row, value) in [(plot.y, high), (plot.bottom() - 1, 0)] {
        let text = label(value);
        if text.chars().count() <= 5 {
            b.set_string(inner.x, row, format!("{text:>5}"), Style::default().fg(DIM));
        }
    }
    if plot.height >= 3 && high.is_multiple_of(2) {
        let y = plot.y + (plot.height - 1) / 2;
        let middle = label(high / 2);
        if middle.chars().count() <= 5 {
            b.set_string(inner.x, y, format!("{middle:>5}"), Style::default().fg(DIM));
            b.set_string(
                plot.x,
                y,
                "┄".repeat(plot.width.into()),
                Style::default().fg(DIM),
            );
        }
    }
    trace(frame, plot, &chart_columns(samples, count), high, bands);
}

fn level(value: u64, high: u64, last: u64) -> u64 {
    ((value.min(high) as f64 / high.max(1) as f64) * last as f64).round() as u64
}

// Both dots mark the reading, only the left dot connects the steps.
fn dot_mask(dot: u64, level: u64) -> usize {
    (if level == dot { 3 } else { 1 }) << (2 * (3 - level % 4))
}

/// A single-row line has four physical heights. Keep the last height
/// within 1/8 of a dot of a rounding boundary, so a small fluctuation
/// (e.g. 48–52%) does not flip the line back and forth each poll.
#[derive(Default)]
pub(crate) struct InlineTrace {
    previous: Option<u64>,
}

impl InlineTrace {
    fn point(&mut self, value: u64, high: u64) -> char {
        let position = value.min(high) as f64 * 3.0 / high.max(1) as f64;
        let right = match self.previous {
            Some(row) if (position - row as f64).abs() <= 0.625 => row,
            _ => position.round() as u64,
        };
        // Only the first cell of a new step slopes toward the reading.
        let left = self
            .previous
            .replace(right)
            .unwrap_or(right)
            .clamp(right.saturating_sub(1), right + 1);
        BRAILLE[(1 << (2 * (3 - left))) | (2 << (2 * (3 - right)))]
    }
}

pub(crate) fn trace(
    frame: &mut Frame,
    plot: Rect,
    samples: &[RenderPoint],
    high: u64,
    bands: Option<(u64, u64)>,
) {
    if plot.is_empty() || high == 0 {
        return;
    }
    let columns = stretch_chart_columns(samples, plot.width.into());
    let b = frame.buffer_mut();
    if plot.height == 1 {
        let mut line = InlineTrace::default();
        for (x, p) in columns.into_iter().enumerate() {
            if p.break_before || p.value.is_none() {
                line = InlineTrace::default();
            }
            if let Some(value) = p.value {
                let tone = bands.map_or(p.tone, |(warn, hot)| load_tone(value, warn, hot));
                b[(plot.x + x as u16, plot.y)]
                    .set_char(line.point(value, high))
                    .set_style(
                        Style::default()
                            .fg(tone.color())
                            .add_modifier(Modifier::BOLD),
                    );
            }
        }
        return;
    }
    let last = u64::from(plot.height) * 4 - 1;
    let level = |v| level(v, high, last);
    // Rounding alone can map 74% and 75% onto the same dot. Give each
    // nonempty band at least one position even for adjacent custom limits.
    let limits = bands.map(|(warn, hot)| {
        let w = level(warn).clamp(u64::from(warn > 0), last - u64::from(hot > warn));
        let h = level(hot).max(w + u64::from(hot > warn));
        (warn, hot, w, h)
    });
    let mut previous = None;
    for (x, p) in columns.into_iter().enumerate() {
        let Some(value) = p.value else {
            previous = None;
            continue;
        };
        if p.break_before {
            previous = None;
        }
        let mut dot = level(value);
        if let Some((warn, hot, w, h)) = limits {
            dot = if value >= hot {
                dot.max(h)
            } else if value >= warn {
                dot.clamp(w, h - 1)
            } else {
                dot.min(w - 1)
            };
        }
        // Exclude the previous endpoint. Its colour belongs to the last
        // cell, including when a change crosses a limit by just one dot.
        let start = match previous {
            Some(prev) if prev > dot => prev - 1,
            Some(prev) if prev < dot => prev + 1,
            _ => dot,
        };
        previous = Some(dot);
        let lo = start.min(dot);
        let hi = start.max(dot);
        for row in lo / 4..=hi / 4 {
            let mut mask = 0;
            let base = 4 * row;
            let from = lo.max(base);
            let to = hi.min(base + 3);
            for d in from..=to {
                mask |= dot_mask(dot, d);
            }
            // A terminal cell has only one foreground. The measured point
            // takes priority. For a crossing use the middle of the inked
            // span so rising and falling through the same band agree.
            let ink_level = if dot / 4 == row { dot } else { (from + to) / 2 };
            let tone = match limits {
                Some((_, _, w, h)) => load_tone(ink_level, w, h),
                _ => p.tone,
            };
            let cell = &mut b[(plot.x + x as u16, plot.bottom() - 1 - row as u16)];
            cell.set_char(BRAILLE[mask]).set_fg(tone.color());
            if plot.height <= 2 || p.tone == Tone::Unusual {
                cell.set_style(Style::default().add_modifier(Modifier::BOLD));
            }
        }
    }
}

/// Named metrics use the same policy in headings, tiny plots, device
/// lanes and full charts. Anonymous series carry either a level or work
/// measured over an interval.
#[derive(Clone, Copy)]
pub(crate) enum Series {
    Metric(ChartMetric),
    Temperature,
    Level,
    Share,
    Activity,
}

impl Series {
    fn form(self) -> ChartForm {
        match self {
            Self::Metric(m) => chart_form(m),
            Self::Temperature | Self::Level => ChartForm::Line,
            Self::Activity | Self::Share => ChartForm::Bars,
        }
    }

    /// A single reading in the Inspector or a text row.
    pub(crate) fn inline(self, value: u64, high: u64, line: &mut InlineTrace) -> char {
        match self.form() {
            ChartForm::Line => line.point(value, high),
            ChartForm::Bars => BLOCKS[self.bar_height(value, high, 1)],
        }
    }

    pub(crate) fn bar_height(self, value: u64, high: u64, rows: usize) -> usize {
        if value == 0 && matches!(self, Series::Metric(ChartMetric::Prefill)) {
            return 0;
        }
        eighths(value, high, rows).max(if value == 0 { 1 } else { 2 })
    }

    fn bands(self, limits: Thresholds) -> Option<(u64, u64)> {
        match self {
            Self::Metric(ChartMetric::Gpu) => {
                Some((limits.gpu_warn_load, limits.gpu_critical_load))
            }
            Self::Temperature => Some((
                limits.gpu_temp_warm_c.ceil() as u64,
                limits.gpu_temp_hot_c.ceil() as u64,
            )),
            _ => None,
        }
    }
}

pub(crate) struct Engine<'a> {
    pub thresholds: Thresholds,
    pub caps: &'a TerminalCaps,
    /// Number of polls back from the newest sample. Zero follows live data.
    pub offset: usize,
}

pub(crate) struct Indicator {
    pub metric: ChartMetric,
    pub count: usize,
    pub gutter: usize,
    pub scale: (u64, u64),
    pub warning: Option<u64>,
    pub guide_tone: Tone,
    pub slowdown: bool,
    pub idle: bool,
    pub overview: bool,
}

impl Engine<'_> {
    pub(crate) fn draw(
        &self,
        frame: &mut Frame,
        plot: Rect,
        points: &[RenderPoint],
        high: u64,
        series: Series,
    ) {
        if plot.is_empty() || points.is_empty() {
            return;
        }
        let high = if matches!(series, Series::Share) {
            100
        } else {
            high
        };
        match series.form() {
            ChartForm::Line if matches!(series, Series::Metric(ChartMetric::Memory)) => {
                let stretched = stretch_chart_columns(points, plot.width.into());
                memory_trace(
                    frame,
                    plot,
                    stretched.iter().map(|p| p.value.map(|v| (v, p.tone))),
                    (0, high),
                );
            }
            ChartForm::Line => trace(
                frame,
                plot,
                points,
                high.max(1),
                series.bands(self.thresholds),
            ),
            ChartForm::Bars => self.bars(frame, plot, points, high.max(1), series),
        }
        self.cursor(frame, plot, points.len());
    }

    fn cursor(&self, frame: &mut Frame, plot: Rect, count: usize) {
        if let Some(x) = timeline::cursor_column(self.offset, count, plot.width.into()) {
            let b = frame.buffer_mut();
            for y in plot.y..plot.bottom() {
                b[(plot.x + x as u16, y)].set_bg(CYAN).set_fg(PANEL);
            }
        }
    }

    fn bars(
        &self,
        frame: &mut Frame,
        plot: Rect,
        points: &[RenderPoint],
        high: u64,
        series: Series,
    ) {
        let height = usize::from(plot.height);
        let width = usize::from(plot.width);
        let n = points.len();
        let gaps = matches!(
            series,
            Series::Metric(
                ChartMetric::Cache
                    | ChartMetric::Compression
                    | ChartMetric::Swap
                    | ChartMetric::FileIo
                    | ChartMetric::Disk
            )
        ) && width >= 2 * n;
        let cache = matches!(series, Series::Metric(ChartMetric::Cache));
        let b = frame.buffer_mut();
        for x in 0..width {
            let point = points[sample_index(x, n, width)];
            let Some(value) = point.value else {
                continue;
            };
            if gaps && sample_index(x + 1, n, width) != sample_index(x, n, width) {
                continue;
            }
            let split = point.split.filter(|_| {
                matches!(
                    series,
                    Series::Metric(
                        ChartMetric::Cache
                            | ChartMetric::Disk
                            | ChartMetric::FileIo
                            | ChartMetric::Swap
                    )
                )
            });
            let total = if cache && split.is_some() { 100 } else { value };
            // A measured pause has a one-eighth tick. Even a trickle of
            // work must rise above that tick. Missing observations stay blank.
            let filled = series.bar_height(total, high, height);
            let lower = split.map_or(0, |s| eighths(s.lower, high, height));
            for (row, part) in bar_rows(filled) {
                let below = lower.saturating_sub(row * 8).min(8);
                let tone = match split {
                    Some(s) if below > 0 => s.lower_tone,
                    Some(s) => s.upper_tone,
                    _ => point.tone,
                };
                let color = if self.caps.enhanced() {
                    self.caps
                        .gradient_bar_color(tone.color(), height - 1 - row, height)
                } else {
                    tone.color()
                };
                let cell = &mut b[(plot.x + x as u16, plot.bottom() - 1 - row as u16)];
                let part = if cache && below > 0 { below } else { part };
                cell.set_char(BLOCKS[part]).set_fg(color);
                if part == 8 {
                    // Fill the row gap too. Keep the block in text-only captures.
                    cell.set_bg(color);
                } else if let Some(s) = split.filter(|_| cache) {
                    cell.set_bg(s.upper_tone.color());
                }
            }
        }
    }

    /// Numeric axis, guide, visible window and data share a coordinate
    /// system. Panels own their titles and surrounding layout only.
    pub(crate) fn indicator(
        &self,
        frame: &mut Frame,
        inner: Rect,
        samples: &VecDeque<ChartPoint>,
        spec: Indicator,
        age_label: impl Fn(usize) -> String,
    ) {
        let Indicator {
            metric,
            count,
            gutter,
            scale,
            warning,
            guide_tone,
            slowdown,
            idle,
            overview,
        } = spec;
        let mut inner = inner;
        let series = Series::Metric(metric);
        if matches!(metric, ChartMetric::Gpu | ChartMetric::GpuPower) {
            history(
                frame,
                inner,
                samples,
                count,
                scale.1,
                |v| chart_axis_label(metric, v),
                series.bands(self.thresholds),
            );
            return;
        }
        if inner.is_empty() || usize::from(inner.width) <= gutter {
            return;
        }
        let points = if metric == ChartMetric::Memory {
            chart_columns_for_plot(samples, count, metric, usize::from(inner.height), scale)
        } else {
            chart_columns(samples, count)
        };
        if overview && matches!(metric, ChartMetric::Generation | ChartMetric::Prefill) {
            timeline::rate_axes(frame, &mut inner, metric, &points, gutter, age_label);
        }
        let plot = Rect::new(
            inner.x + gutter as u16,
            inner.y,
            inner.width - gutter as u16,
            inner.height,
        );
        let height = usize::from(inner.height);
        let guide_row = match warning {
            Some(rate) => trace_point(chart_display_value(metric, rate, scale), height)
                .map(|(row, _)| row)
                .filter(|row| row + 1 < height),
            None => (!idle).then_some((height - 1) / 2),
        };
        let b = frame.buffer_mut();
        for row in 0..height {
            let y = plot.y + row as u16;
            let label = if row == 0 && !idle {
                Some(scale.1)
            } else if row + 1 == height {
                Some(scale.0)
            } else if Some(row) == guide_row && scale.1.saturating_sub(scale.0) > 1 {
                Some(warning.unwrap_or(scale.0 + (scale.1 - scale.0) / 2))
            } else {
                None
            };
            if let Some(v) = label {
                let title = format!("{} ", chart_axis_label(metric, v));
                b.set_stringn(
                    inner.x,
                    y,
                    format!("{title:>gutter$}"),
                    gutter,
                    Style::default().fg(DIM),
                );
            }
            let (line, color) = if row + 1 == height {
                ("─", DIM)
            } else if Some(row) == guide_row {
                (
                    if slowdown { "━" } else { "┄" },
                    if warning.is_some() && guide_tone != Tone::Muted {
                        guide_tone.color()
                    } else {
                        DIM
                    },
                )
            } else {
                continue;
            };
            b.set_string(
                plot.x,
                y,
                line.repeat(usize::from(plot.width)),
                Style::default().fg(color),
            );
        }
        self.draw(frame, plot, &points, scale.1, series);
    }
}

pub(crate) fn bar_rows(filled: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..filled.div_ceil(8)).map(move |row| (row, (filled - row * 8).min(8)))
}
