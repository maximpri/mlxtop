// SPDX-License-Identifier: MIT
//! Shared time-series scaling, filled plots and captured-severity rendering.
use crate::domain::{ChartMetric, ChartPoint, Sample, Tone};
use crate::formatting::{compact_tokens, rate};
use std::collections::VecDeque;
use std::time::Duration;
pub(crate) mod meter;
pub(crate) mod plot;
pub(crate) mod timeline;
pub(crate) const CHART_VISUAL_DEADBAND_FRACTION: f64 = 0.25;

#[derive(Clone, Copy)]
pub(crate) struct TraceCell {
    pub(crate) glyph: char,
    pub(crate) tone: Tone,
}

impl TraceCell {
    pub(crate) const EMPTY: Self = Self {
        glyph: ' ',
        tone: Tone::Muted,
    };
}

/// Plot bytes against the panel's actual range. In particular, a process
/// footprint may use a cropped axis. Keep the original pressure colours.
pub(crate) fn memory_trace(
    frame: &mut ratatui::Frame,
    plot: ratatui::layout::Rect,
    samples: impl Iterator<Item = Option<(u64, Tone)>>,
    (low, high): (u64, u64),
) {
    let points: Vec<_> = samples
        .map(|sample| RenderPoint {
            value: sample.map(|(value, _)| value.saturating_sub(low)),
            tone: sample.map_or(Tone::Muted, |(_, tone)| tone),
            break_before: sample.is_none(),
            split: None,
        })
        .collect();
    plot::levels(
        frame,
        plot,
        &points,
        high.saturating_sub(low).max(1),
        ChartForm::Area,
        None,
    );
}

pub(crate) fn axis_percent(value: u64, (low, high): (u64, u64)) -> u64 {
    let range = u128::from(high.saturating_sub(low).max(1));
    ((u128::from(value.saturating_sub(low)) * 100 + range / 2) / range).min(100) as u64
}

/// How a chart draws its samples, by what the data is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChartForm {
    /// A level over time with a bright edge and subdued fill.
    Area,
    /// Raw measurements from zero, one column per poll. Missing polls
    /// leave gaps and measured zeroes can carry a baseline tick.
    Bars,
}

pub(crate) fn chart_form(metric: ChartMetric) -> ChartForm {
    match metric {
        ChartMetric::Memory => ChartForm::Area,
        ChartMetric::Gpu
        | ChartMetric::GpuPower
        | ChartMetric::Generation
        | ChartMetric::Prefill
        | ChartMetric::Compression
        | ChartMetric::Swap
        | ChartMetric::FileIo
        | ChartMetric::Disk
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
        .map(|column| points[timeline::sample_index(column, points.len(), width)])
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
    use plot::BLOCKS;
    let eighths = plot::eighths(value, 100, height);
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

/// Row for a horizontal guide on a percentage scale.
pub(crate) fn guide_row(value: u64, height: usize) -> Option<usize> {
    let last = height.checked_sub(1)?;
    Some(last - ((value.min(100) as u128 * last as u128 + 50) / 100) as usize)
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
