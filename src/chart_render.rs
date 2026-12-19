// SPDX-License-Identifier: MIT
//! Shared time-series scaling, stepped traces and captured-severity rendering.
use crate::config::Thresholds;
use crate::domain::{ChartMetric, ChartPoint, Sample, Tone};
use crate::formatting::{compact_tokens, rate};
use std::collections::VecDeque;
use std::time::Duration;
pub(crate) const CHART_VISUAL_DEADBAND_FRACTION: f64 = 0.25;

#[derive(Clone, Copy)]
pub(crate) struct TraceCell {
    pub(crate) glyph: char,
    pub(crate) tone: Tone,
    /// An area's body beneath its line, drawn as a quiet background.
    pub(crate) fill: bool,
}

impl TraceCell {
    pub(crate) const EMPTY: Self = Self {
        glyph: ' ',
        tone: Tone::Muted,
        fill: false,
    };
}

/// Draw connected observations only within one continuous series. A missing
/// poll or a change of request starts a fresh segment, even at the same rate.
pub(crate) fn draw_trace(
    cells: &mut [Vec<TraceCell>],
    points: &[RenderPoint],
    metric: ChartMetric,
    scale: (u64, u64),
    thresholds: Thresholds,
) {
    let mut previous = None;
    for (column, point) in points.iter().enumerate() {
        let Some(value) = point.value else {
            previous = None;
            continue;
        };
        if point.break_before {
            previous = None;
        }
        let Some((row, glyph)) =
            trace_point(chart_display_value(metric, value, scale), cells.len())
        else {
            return;
        };
        let isolated = previous.is_none()
            && points
                .get(column + 1)
                .is_none_or(|next| next.value.is_none() || next.break_before);
        cells[row][column] = TraceCell {
            glyph: if isolated { '●' } else { glyph },
            tone: point.tone,
            fill: false,
        };
        if let Some((previous_row, previous_tone)) = previous {
            trace_connector(
                cells,
                column,
                previous_row,
                row,
                TraceStyle {
                    metric,
                    previous_tone,
                    tone: point.tone,
                    thresholds,
                    scale,
                },
            );
        }
        if chart_form(metric) == ChartForm::Area {
            for below in cells.iter_mut().skip(row) {
                below[column].fill = true;
            }
        }
        previous = Some((row, point.tone));
    }
}

/// A memory series with a byte axis. Headroom starts at zero and can
/// carry a quiet fill. A footprint can have a cropped axis, so only its
/// outline represents the reading. A missing reading leaves a gap.
pub(crate) fn memory_trace(
    frame: &mut ratatui::Frame,
    plot: ratatui::layout::Rect,
    samples: impl Iterator<Item = Option<(u64, Tone)>>,
    axis: (u64, u64),
    form: ChartForm,
) {
    let points: Vec<_> = samples
        .map(|sample| RenderPoint {
            value: sample.map(|(value, _)| axis_percent(value, axis)),
            tone: sample.map_or(Tone::Muted, |(_, tone)| tone),
            break_before: false,
            split: None,
        })
        .collect();
    let mut cells = vec![vec![TraceCell::EMPTY; points.len()]; usize::from(plot.height)];
    // Memory uses the captured pressure tone, independent of thresholds.
    draw_trace(
        &mut cells,
        &points,
        ChartMetric::Memory,
        (0, 100),
        Thresholds::default(),
    );
    paint_trace(frame, plot, &cells, form);
}

/// Leave pre-drawn guides visible outside the trace.
pub(crate) fn paint_trace(
    frame: &mut ratatui::Frame,
    plot: ratatui::layout::Rect,
    cells: &[Vec<TraceCell>],
    form: ChartForm,
) {
    let buffer = frame.buffer_mut();
    for (row, line) in cells.iter().enumerate() {
        for (column, point) in line.iter().enumerate() {
            let cell = &mut buffer[(plot.x + column as u16, plot.y + row as u16)];
            if point.glyph != ' ' {
                cell.set_symbol(point.glyph.encode_utf8(&mut [0; 4]))
                    .set_fg(point.tone.color());
            }
            if form == ChartForm::Area && point.fill {
                cell.set_bg(crate::theme::AREA_FILL);
            }
        }
    }
}

pub(crate) fn axis_percent(value: u64, (low, high): (u64, u64)) -> u64 {
    let range = u128::from(high.saturating_sub(low).max(1));
    ((u128::from(value.saturating_sub(low)) * 100 + range / 2) / range).min(100) as u64
}

/// How a chart draws its samples, by what the data is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChartForm {
    /// A level that persists between samples (RAM occupied): a line with the
    /// area beneath it filled, so it reads as how full.
    Area,
    /// A reading followed over time (GPU busy or token rates). A fill
    /// obscures changes near the top of the plot during sustained work.
    Line,
    /// A per-interval rate or ratio that comes and goes in bursts: one bar per
    /// sample standing on zero, with idle samples left empty.
    Bars,
}

pub(crate) fn chart_form(metric: ChartMetric) -> ChartForm {
    match metric {
        ChartMetric::Memory => ChartForm::Area,
        ChartMetric::Gpu | ChartMetric::Generation | ChartMetric::Prefill => ChartForm::Line,
        ChartMetric::Compression
        | ChartMetric::Swap
        | ChartMetric::FileIo
        | ChartMetric::Disk
        | ChartMetric::GpuPower
        | ChartMetric::Cache => ChartForm::Bars,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct RenderPoint {
    pub(crate) value: Option<u64>,
    pub(crate) tone: Tone,
    pub(crate) break_before: bool,
    pub(crate) split: Option<crate::domain::Split>,
}

pub(crate) fn normalize_chart_value(metric: ChartMetric, value: u64) -> u64 {
    match metric {
        ChartMetric::Generation
        | ChartMetric::Prefill
        | ChartMetric::Swap
        | ChartMetric::FileIo
        | ChartMetric::Disk
        | ChartMetric::GpuPower
        | ChartMetric::Compression => value,
        ChartMetric::Cache | ChartMetric::Memory | ChartMetric::Gpu => value.min(100),
    }
}

pub(crate) fn chart_stats<'a, I>(points: I, metric: ChartMetric) -> (Option<u64>, Option<u64>)
where
    I: IntoIterator<Item = &'a ChartPoint>,
{
    let mut count = 0_u64;
    let mut total = 0_u64;
    let mut peak = 0_u64;
    for value in points.into_iter().filter_map(|point| point.value) {
        // Paging stats stay in bytes/s: a percent of the log scale would be
        // meaningless next to the byte-rate label shown for the live value.
        let value = if metric.is_byte_rate()
            || matches!(
                metric,
                ChartMetric::Generation | ChartMetric::Prefill | ChartMetric::GpuPower
            ) {
            value
        } else {
            normalize_chart_value(metric, value)
        };
        count += 1;
        total = total.saturating_add(value);
        peak = peak.max(value);
    }
    if count == 0 {
        (None, None)
    } else {
        (
            Some(total.checked_div(count).unwrap_or_default()),
            Some(peak),
        )
    }
}

pub(crate) fn chart_stats_for_width(
    history: &VecDeque<ChartPoint>,
    metric: ChartMetric,
    width: usize,
) -> (Option<u64>, Option<u64>) {
    let visible_start = history.len().saturating_sub(width);
    chart_stats(history.iter().skip(visible_start), metric)
}

pub(crate) fn chart_stat_label(metric: ChartMetric, value: Option<u64>) -> String {
    match metric {
        ChartMetric::Generation | ChartMetric::Prefill => value
            .map(|value| format!("{:.1}", value as f64 / 10.0))
            .unwrap_or_else(|| "—".into()),
        ChartMetric::Swap | ChartMetric::FileIo | ChartMetric::Compression | ChartMetric::Disk => {
            value.map(rate).unwrap_or_else(|| "—".into())
        }
        ChartMetric::Cache | ChartMetric::Memory | ChartMetric::Gpu => value
            .map(|value| format!("{value}%"))
            .unwrap_or_else(|| "—".into()),
        ChartMetric::GpuPower => value
            .map(crate::ioreport::watts_label)
            .unwrap_or_else(|| "—".into()),
    }
}

pub(crate) fn chart_scale(
    history: &VecDeque<ChartPoint>,
    metric: ChartMetric,
    width: usize,
) -> (u64, u64) {
    if matches!(metric, ChartMetric::Generation | ChartMetric::Prefill) {
        // Both token rates start at zero and scale to their own visible peaks.
        (
            0,
            crate::chart_scale::ceiling(
                history
                    .iter()
                    .skip(history.len().saturating_sub(width))
                    .filter_map(|point| point.value)
                    .max()
                    .unwrap_or(0),
                10,
            ),
        )
    } else if metric == ChartMetric::GpuPower {
        // A round number of watts at or above the window's peak, never
        // below 5 W, so an idle GPU stays near the bottom.
        (
            0,
            crate::chart_scale::power_ceiling_mw(
                history
                    .iter()
                    .skip(history.len().saturating_sub(width))
                    .filter_map(|point| point.value)
                    .max()
                    .unwrap_or(0),
            ),
        )
    } else if metric.is_byte_rate() {
        (
            0,
            crate::chart_scale::ceiling_bytes(
                history
                    .iter()
                    .skip(history.len().saturating_sub(width))
                    .filter_map(|point| point.value)
                    .max()
                    .unwrap_or(0),
                1,
            ),
        )
    } else {
        (0, 100)
    }
}

pub(crate) fn chart_axis_label(metric: ChartMetric, value: u64) -> String {
    if matches!(metric, ChartMetric::Generation | ChartMetric::Prefill) {
        if value >= 100_000 {
            compact_tokens(value / 10)
        } else if value.is_multiple_of(10) {
            (value / 10).to_string()
        } else {
            format!("{:.1}", value as f64 / 10.0)
        }
    } else if metric.is_byte_rate() {
        rate(value)
    } else if metric == ChartMetric::GpuPower {
        format!("{} W", value / 1_000)
    } else {
        format!("{value}%")
    }
}

pub(crate) fn chart_display_value(metric: ChartMetric, value: u64, scale: (u64, u64)) -> u64 {
    if metric.is_byte_rate()
        || matches!(
            metric,
            ChartMetric::Generation | ChartMetric::Prefill | ChartMetric::GpuPower
        )
    {
        (u128::from(value.saturating_sub(scale.0)) * 100
            / u128::from(scale.1.saturating_sub(scale.0).max(1)))
        .min(100) as u64
    } else {
        normalize_chart_value(metric, value)
    }
}

pub(crate) fn chart_window_label(samples: usize, interval: Duration) -> String {
    let seconds = (samples as u64).saturating_mul(interval.as_secs().max(1));
    if seconds >= 60 && !seconds.is_multiple_of(60) {
        format!("window {}m {}s", seconds / 60, seconds % 60)
    } else if seconds >= 60 {
        format!("window {}m", seconds / 60)
    } else {
        format!("window {seconds}s")
    }
}

pub(crate) fn chart_columns(history: &VecDeque<ChartPoint>, width: usize) -> Vec<RenderPoint> {
    if width == 0 {
        return Vec::new();
    }

    let visible_start = history.len().saturating_sub(width);
    let left_padding = width.saturating_sub(history.len() - visible_start);
    let mut columns = vec![
        RenderPoint {
            value: None,
            tone: Tone::Muted,
            break_before: true,
            split: None,
        };
        width
    ];

    for (offset, point) in history.iter().skip(visible_start).enumerate() {
        columns[left_padding + offset] = RenderPoint {
            value: point.value,
            tone: point.tone,
            break_before: point.value.is_none(),
            split: point.split,
        };
    }
    columns
}

// Spread an identical sample window over any plot width without averaging,
// skipping spikes, or connecting across absent observations.
pub(crate) fn stretch_chart_columns(points: &[RenderPoint], width: usize) -> Vec<RenderPoint> {
    if points.is_empty() {
        return Vec::new();
    }
    (0..width)
        .map(|column| points[column * points.len() / width])
        .collect()
}

pub(crate) fn chart_columns_for_plot(
    history: &VecDeque<ChartPoint>,
    width: usize,
    metric: ChartMetric,
    plot_height: usize,
    scale: (u64, u64),
) -> Vec<RenderPoint> {
    let mut columns = chart_columns(history, width);
    let visible_start = history.len().saturating_sub(width);
    let left_padding = width.saturating_sub(history.len() - visible_start);
    let plot_values = chart_plot_values_scaled(history, metric, plot_height, scale);
    for (offset, value) in plot_values.iter().skip(visible_start).enumerate() {
        columns[left_padding + offset].value = *value;
    }
    columns
}

pub(crate) fn chart_plot_values_scaled(
    history: &VecDeque<ChartPoint>,
    metric: ChartMetric,
    plot_height: usize,
    scale: (u64, u64),
) -> Vec<Option<u64>> {
    let deadband = chart_visual_deadband(plot_height);
    let mut anchor = None;
    let mut values = Vec::with_capacity(history.len());
    for point in history {
        let Some(value) = point.value else {
            anchor = None;
            values.push(None);
            continue;
        };
        let plotted = match anchor {
            Some(previous) if chart_display_delta(metric, previous, value, scale) <= deadband => {
                previous
            }
            _ => value,
        };
        anchor = Some(plotted);
        values.push(Some(plotted));
    }
    values
}

pub(crate) fn chart_visual_deadband(plot_height: usize) -> f64 {
    let drawable_rows = plot_height.saturating_sub(1);
    if drawable_rows == 0 {
        100.0
    } else {
        100.0 / drawable_rows as f64 * CHART_VISUAL_DEADBAND_FRACTION
    }
}

pub(crate) fn chart_display_delta(
    metric: ChartMetric,
    left: u64,
    right: u64,
    scale: (u64, u64),
) -> f64 {
    let left = chart_display_value(metric, left, scale) as f64;
    let right = chart_display_value(metric, right, scale) as f64;
    (left - right).abs()
}

/// Three-row geometric block digits for hero KPI readouts (`196.6`, `1.1`).
/// Only digits and `.` are drawn; other characters become a single space.
pub(crate) fn big_digits(text: &str) -> [String; 3] {
    let mut rows = [String::new(), String::new(), String::new()];
    for (index, ch) in text.chars().enumerate() {
        let glyph: [&str; 3] = match ch {
            '0' => ["█▀█", "█ █", "█▄█"],
            '1' => ["▄█ ", " █ ", "▄█▄"],
            '2' => ["▀▀█", "▄▀ ", "█▄▄"],
            '3' => ["▀▀█", " ▀█", "▄▄█"],
            '4' => ["█ █", "▀▀█", "  █"],
            '5' => ["█▀▀", "▀▀█", "▄▄█"],
            '6' => ["█▀▀", "█▀█", "█▄█"],
            '7' => ["▀▀█", "  █", "  █"],
            '8' => ["█▀█", "█▀█", "█▄█"],
            '9' => ["█▀█", "▀▀█", "▄▄█"],
            '.' => [" ", " ", "▄"],
            _ => [" ", " ", " "],
        };
        for row in 0..3 {
            if index > 0 {
                rows[row].push(' ');
            }
            rows[row].push_str(glyph[row]);
        }
    }
    rows
}

/// A bar's cells from the bottom up for a 0–100 display value: full cells,
/// then the eighth-block that tops it. A measured rate above zero always shows.
pub(crate) fn bar_cells(value: u64, height: usize) -> Vec<char> {
    const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let eighths = (value.min(100) as usize * height * 8 + 50) / 100;
    let eighths = if value > 0 { eighths.max(1) } else { 0 };
    (0..height)
        .map(|row| BLOCKS[eighths.saturating_sub(row * 8).min(8)])
        .take_while(|glyph| *glyph != ' ')
        .collect()
}

/// How many measured shares a trend shows.
pub(crate) const TREND_CELLS: usize = 10;

/// The last `TREND_CELLS` measured shares (0–1) as one row of bars on a
/// fixed 0–100% scale, oldest first: `▃▃▄▅▅▄▃▃▂▃`. Samples that measured
/// nothing take no cell, so the trend is of the work done, not of the
/// clock. Empty until two are measured: one bar is no trend.
pub(crate) fn share_trend<'a>(history: impl DoubleEndedIterator<Item = &'a Option<f64>>) -> String {
    let mut recent: Vec<f64> = history.rev().flatten().take(TREND_CELLS).copied().collect();
    if recent.len() < 2 {
        return String::new();
    }
    recent.reverse();
    recent
        .into_iter()
        .map(|share| {
            let percent = (share.clamp(0.0, 1.0) * 100.0).round() as u64;
            // A share of nothing is still a reading: the lowest bar.
            bar_cells(percent, 1).first().copied().unwrap_or('▁')
        })
        .collect()
}

pub(crate) fn trace_point(value: u64, height: usize) -> Option<(usize, char)> {
    if height == 0 {
        return None;
    }
    let value = value.min(100);
    let row_count = height.saturating_sub(1) as u64;
    let row_from_bottom = value.saturating_mul(row_count).saturating_add(50) / 100;
    let row = height - 1 - row_from_bottom.min(row_count) as usize;
    Some((row, '━'))
}

/**
 * How one chart segment should be coloured: which metric it belongs to, the
 * tones at each end of the segment, and the thresholds that band them.
 */
#[derive(Clone, Copy)]
pub(crate) struct TraceStyle {
    pub(crate) metric: ChartMetric,
    pub(crate) previous_tone: Tone,
    pub(crate) tone: Tone,
    pub(crate) thresholds: Thresholds,
    pub(crate) scale: (u64, u64),
}

pub(crate) fn trace_connector(
    cells: &mut [Vec<TraceCell>],
    column: usize,
    previous_row: usize,
    row: usize,
    style: TraceStyle,
) {
    let TraceStyle {
        metric,
        previous_tone,
        tone,
        thresholds,
        scale,
    } = style;
    if column >= cells.first().map(Vec::len).unwrap_or(0)
        || previous_row == row
        || previous_row >= cells.len()
        || row >= cells.len()
    {
        return;
    }
    let upper = previous_row.min(row);
    let lower = previous_row.max(row);
    let height = cells.len();
    for (offset, row_cells) in cells.iter_mut().enumerate().take(lower).skip(upper + 1) {
        let fraction = chart_row_value(offset, height);
        let display_value = if metric.is_byte_rate() {
            scale.0.saturating_add(
                (u128::from(scale.1.saturating_sub(scale.0)) * u128::from(fraction) / 100) as u64,
            )
        } else {
            fraction
        };
        row_cells[column] = TraceCell {
            glyph: '┃',
            tone: chart_transition_tone(metric, display_value, previous_tone, tone, thresholds),
            fill: false,
        };
    }
    cells[upper][column] = TraceCell {
        glyph: if row > previous_row { '┓' } else { '┏' },
        tone: if upper == previous_row {
            previous_tone
        } else {
            tone
        },
        fill: false,
    };
    cells[lower][column] = TraceCell {
        glyph: if row > previous_row { '┗' } else { '┛' },
        tone: if lower == previous_row {
            previous_tone
        } else {
            tone
        },
        fill: false,
    };
}

pub(crate) fn chart_row_value(row: usize, height: usize) -> u64 {
    let row_count = height.saturating_sub(1) as u64;
    if row_count == 0 {
        return 0;
    }
    (height.saturating_sub(1).saturating_sub(row) as u64)
        .saturating_mul(100)
        .checked_div(row_count)
        .unwrap_or(0)
}

pub(crate) fn chart_transition_tone(
    metric: ChartMetric,
    display_value: u64,
    previous_tone: Tone,
    tone: Tone,
    thresholds: Thresholds,
) -> Tone {
    match metric {
        ChartMetric::Generation | ChartMetric::Prefill => {
            if previous_tone == tone {
                tone
            } else {
                Tone::Muted
            }
        }
        // Pressure has no numeric relationship to the connector's RAM height.
        // Use the newly captured state; never synthesize a warning while
        // crossing an occupancy percentage between two normal observations.
        ChartMetric::Cache | ChartMetric::Memory | ChartMetric::Disk | ChartMetric::GpuPower => {
            tone
        }
        // A GPU step is graded by the height each cell stands at, so a rise
        // from idle passes green, orange then red, and a drop from saturated
        // the reverse. A step into a slowdown's mark keeps the mark whole.
        ChartMetric::Gpu if tone == Tone::Unusual => Tone::Unusual,
        ChartMetric::Gpu => metric.tone(display_value, thresholds),
        ChartMetric::Compression => metric.tone(display_value, thresholds),
        // The chart plots all disk paging but grades what counted against the
        // system, so a connector never outranks both of its captured points.
        ChartMetric::Swap | ChartMetric::FileIo => {
            let rank = |tone: Tone| match tone {
                Tone::Red => 2,
                Tone::Yellow => 1,
                _ => 0,
            };
            let ceiling = if rank(previous_tone) >= rank(tone) {
                previous_tone
            } else {
                tone
            };
            let by_value = metric.tone(display_value, thresholds);
            if rank(by_value) > rank(ceiling) {
                ceiling
            } else {
                by_value
            }
        }
    }
}

pub(crate) fn chart_inactive_rate_label(metric: ChartMetric, sample: &Sample) -> String {
    match (metric, sample.llm_status.as_str()) {
        (ChartMetric::Generation, "prefilling") => "prefill active".into(),
        (ChartMetric::Generation, "generating") => "active".into(),
        (ChartMetric::Prefill, "prefilling") => "active".into(),
        (ChartMetric::Prefill, "generating") => "decode active".into(),
        (_, "idle" | "last result") => "idle".into(),
        (_, "waiting") => "waiting".into(),
        (_, "offline") => "offline".into(),
        _ => "—".into(),
    }
}
