// SPDX-License-Identifier: MIT
//! Temperature beside GPU power, with the same poll window and its own axis.
use crate::chart_render::{
    chart_columns, draw_trace, paint_trace, stretch_chart_columns, TraceCell,
};
use crate::config::Thresholds;
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::temperature::Unit;
use crate::theme::{draw_canvas_panel, heading_span, DIM};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    Frame,
};
use std::collections::VecDeque;

pub(crate) struct Plot<'a> {
    history: &'a VecDeque<ChartPoint>,
    count: usize,
    scale: (u64, u64),
    unit: Unit,
}

impl<'a> Plot<'a> {
    pub(crate) fn new(history: &'a VecDeque<ChartPoint>, count: usize, unit: Unit) -> Option<Self> {
        let mut readings = history.iter().rev().take(count).filter_map(|p| p.value);
        let first = readings.next()?;
        let (low, high) = readings.fold((first, first), |(lo, hi), c| (lo.min(c), hi.max(c)));
        // Round outward in 5°C steps with headroom on both sides so that
        // a small change in a steady reading never fills the whole panel.
        let floor = low.saturating_sub(8) / 5 * 5;
        let ceiling = high
            .saturating_add(8)
            .div_ceil(5)
            .saturating_mul(5)
            .max(floor.saturating_add(20));
        Some(Self {
            history,
            count,
            scale: (floor, ceiling),
            unit,
        })
    }

    pub(crate) fn draw(&self, frame: &mut Frame, area: Rect, thresholds: Thresholds) {
        let (text, tone) = self
            .history
            .back()
            .and_then(|p| p.value.map(|v| (self.unit.format(v), p.tone)))
            .unwrap_or_else(|| ("—".into(), Tone::Muted));
        let reading = Span::styled(
            text,
            Style::default()
                .fg(tone.color())
                .add_modifier(Modifier::BOLD),
        );
        let title = if area.width >= 28 {
            "GPU temperature"
        } else if area.width >= 21 {
            "GPU temp"
        } else {
            "temp"
        };
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span(title)),
            Some(Line::from(reading)),
            None,
        );
        if inner.is_empty() {
            return;
        }
        let (low, high) = self.scale;
        let axis = 6;
        let plot = Rect::new(
            inner.x + axis,
            inner.y,
            inner.width.saturating_sub(axis),
            inner.height,
        );
        if plot.is_empty() {
            return;
        }
        let buffer = frame.buffer_mut();
        for row in 0..plot.height {
            let tick = if row == 0 {
                high
            } else if row + 1 == plot.height {
                low
            } else if row * 2 + 1 == plot.height {
                low + (high - low) / 2
            } else {
                continue;
            };
            let y = plot.y + row;
            let label = self.unit.format(tick);
            buffer.set_string(
                inner.x,
                y,
                format!("{label:>width$}", width = usize::from(axis - 1)),
                Style::default().fg(DIM),
            );
            if row != 0 {
                buffer.set_string(
                    plot.x,
                    y,
                    if tick == low { "─" } else { "┄" }.repeat(plot.width.into()),
                    Style::default().fg(DIM),
                );
            }
        }
        let points =
            stretch_chart_columns(&chart_columns(self.history, self.count), plot.width.into());
        let mut cells = vec![vec![TraceCell::EMPTY; plot.width.into()]; plot.height.into()];
        // The linear power scale preserves each sensor sample's captured grade.
        draw_trace(
            &mut cells,
            &points,
            ChartMetric::GpuPower,
            self.scale,
            thresholds,
        );
        paint_trace(frame, plot, &cells);
    }
}
