// SPDX-License-Identifier: MIT
//! Aligned GPU histories. Each sample has its own cell with four dot levels
//! per terminal row. Use the right dot for the value and the left for the step.
use crate::chart_render::{chart_columns, stretch_chart_columns, RenderPoint};
use crate::config::load_tone;
use crate::domain::{ChartPoint, Tone};
use crate::theme::DIM;
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    symbols::braille::BRAILLE,
    Frame,
};
use std::collections::VecDeque;

pub(crate) fn history(
    frame: &mut Frame,
    inner: Rect,
    samples: &VecDeque<ChartPoint>,
    count: usize,
    high: u64,
    label: impl Fn(u64) -> String,
    bands: Option<(u64, u64)>,
) {
    if inner.width <= 6 || inner.height < 2 || high == 0 {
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
    let last = u64::from(plot.height) * 4 - 1;
    let level = |v: u64| ((v.min(high) as f64 / high as f64) * last as f64).round() as u64;
    // Rounding alone can map 74% and 75% onto the same dot. Give each
    // nonempty band at least one position even for adjacent custom limits.
    let limits = bands.map(|(warn, hot)| {
        let w = level(warn).clamp(u64::from(warn > 0), last - u64::from(hot > warn));
        let h = level(hot).max(w + u64::from(hot > warn));
        (warn, hot, w, h)
    });
    let mut previous = None;
    let b = frame.buffer_mut();
    for (x, p) in stretch_chart_columns(samples, plot.width.into())
        .into_iter()
        .enumerate()
    {
        let Some(value) = p.value else {
            previous = None;
            continue;
        };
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
                mask |= (if d == dot { 3 } else { 1 }) << (2 * (base + 3 - d));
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
            if p.tone == Tone::Unusual {
                cell.set_style(Style::default().add_modifier(Modifier::BOLD));
            }
        }
    }
}
