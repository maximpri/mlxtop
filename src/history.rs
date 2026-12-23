// SPDX-License-Identifier: MIT
//! Counter rates and bounded time-series history updates.
use crate::config::Thresholds;
use crate::domain::{ChartMetric, ChartPoint, Split, Tone};
use std::collections::VecDeque;
use std::time::{Duration, SystemTime};
pub(crate) fn delta(current: u64, previous: u64) -> u64 {
    current.saturating_sub(previous)
}

pub(crate) fn rate_bytes(delta_units: u64, unit_bytes: u64, elapsed: Duration) -> u64 {
    let seconds = elapsed.as_secs_f64().max(0.001);
    let value = (delta_units as f64 * unit_bytes as f64 / seconds).round();
    if value.is_finite() && value > 0.0 {
        value.min(u64::MAX as f64) as u64
    } else {
        0
    }
}

pub(crate) fn signed_rate_bytes(current: u64, previous: u64, elapsed: Duration) -> i64 {
    let seconds = elapsed.as_secs_f64().max(0.001);
    let delta = current as f64 - previous as f64;
    let value = (delta / seconds).round();
    if !value.is_finite() {
        0
    } else if value > i64::MAX as f64 {
        i64::MAX
    } else if value < i64::MIN as f64 {
        i64::MIN
    } else {
        value as i64
    }
}

/// A swap sample's tone: its own rate against the configured bands, and
/// nothing else. The host's state does not colour it: a trickle of swap
/// while file paging is heavy is still a trickle.
pub(crate) fn swap_tone(churn: u64, thresholds: Thresholds) -> Tone {
    ChartMetric::Swap.tone(churn, thresholds)
}

/// A compressor sample's tone: yellow while compression is `heavy` (at the
/// warning rate for three seconds or more, or a gibibyte in one spike),
/// blue for pages read back at the warning rate with no heavy compression (a
/// process waking, not a shortage), and the lane's own green otherwise: a
/// second of compression is a blip.
pub(crate) fn compression_tone(decompress: u64, heavy: bool, thresholds: Thresholds) -> Tone {
    if heavy {
        Tone::Yellow
    } else if decompress >= thresholds.compression_warn_rate {
        Tone::Blue
    } else {
        Tone::Green
    }
}

pub(crate) fn push_history(
    history: &mut VecDeque<ChartPoint>,
    value: Option<u64>,
    metric: ChartMetric,
    limit: usize,
    thresholds: Thresholds,
) {
    push_history_with_tone(
        history,
        value,
        value
            .map(|value| metric.tone(value, thresholds))
            .unwrap_or(Tone::Muted),
        limit,
    );
}

pub(crate) fn push_history_with_tone(
    history: &mut VecDeque<ChartPoint>,
    value: Option<u64>,
    tone: Tone,
    limit: usize,
) {
    history.push_back(ChartPoint {
        tone: if value.is_some() { tone } else { Tone::Muted },
        value,
        observed_at: SystemTime::now(),
        slowdown: None,
        split: None,
    });
    while history.len() > limit {
        history.pop_front();
    }
}

/// A bar of two sources: `lower` of `value` in `lower_tone`, the rest above
/// it in `upper_tone`. `tone` grades the sample as a whole.
pub(crate) fn push_split_history(
    history: &mut VecDeque<ChartPoint>,
    value: Option<u64>,
    tone: Tone,
    split: Split,
    limit: usize,
) {
    push_history_with_tone(history, value, tone, limit);
    if let Some(point) = history.back_mut().filter(|point| point.value.is_some()) {
        point.split = Some(Split {
            lower: split.lower.min(point.value.unwrap_or(0)),
            ..split
        });
    }
}
