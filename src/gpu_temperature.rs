// SPDX-License-Identifier: MIT
//! Temperature beside GPU power, with the same poll window and its own axis.
use crate::chart_render::{
    axis_percent, chart_columns, draw_trace, paint_trace, stretch_chart_columns, trace_point,
    TraceCell,
};
use crate::config::Thresholds;
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::temperature::Unit;
use crate::theme::{draw_canvas_panel, heading_span, DIM, MUTED, RED, YELLOW};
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
    thresholds: Thresholds,
    unit: Unit,
}

impl<'a> Plot<'a> {
    pub(crate) fn new(
        history: &'a VecDeque<ChartPoint>,
        count: usize,
        unit: Unit,
        thresholds: Thresholds,
    ) -> Self {
        Self {
            history,
            count,
            unit,
            thresholds,
        }
    }

    pub(crate) fn draw(&self, frame: &mut Frame, area: Rect) {
        let range = self
            .history
            .iter()
            .rev()
            .take(self.count)
            .filter_map(|p| p.value)
            .map(|v| (v, v))
            .reduce(|(lo, hi), (v, _)| (lo.min(v), hi.max(v)));
        let (text, tone) = self
            .history
            .back()
            .and_then(|p| {
                p.value
                    .map(|v| (self.unit.format(v), self.thresholds.gpu_temp_tone(v)))
            })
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
        let (min, max) = range.unwrap_or_default();
        let warm = self.thresholds.gpu_temp_warm_c;
        let hot = self.thresholds.gpu_temp_hot_c;
        let warm_label = self.unit.threshold(warm);
        let hot_label = self.unit.threshold(hot);
        let warm = warm.ceil() as u64;
        let hot = hot.ceil() as u64;
        // Keep the axis in physical units even when labels use Fahrenheit.
        let high = max.max(100).max(hot).div_ceil(10).saturating_mul(10);
        // In the short Overview plot both guides can round onto the same
        // row as a healthy reading. Put the key in the border instead.
        let rows = usize::from(area.height.saturating_sub(2));
        let row = |value| trace_point(axis_percent(value, (0, high)), rows).map(|p| p.0);
        let guides = area.height >= 11
            && row(hot) != row(high)
            && row(hot) != row(warm)
            && row(warm) != row(0)
            && warm_label.chars().count() <= 5
            && hot_label.chars().count() <= 5;
        let edge = if !guides {
            let wide = warm_label.chars().count() + hot_label.chars().count() + 16
                <= usize::from(area.width);
            Some(Line::from(vec![
                Span::styled(if wide { "warm " } else { "" }, Style::default().fg(MUTED)),
                Span::styled(warm_label.clone(), Style::default().fg(YELLOW)),
                Span::styled(
                    if wide { " · hot " } else { " · " },
                    Style::default().fg(MUTED),
                ),
                Span::styled(hot_label.clone(), Style::default().fg(RED)),
            ]))
        } else {
            (min != max).then(|| {
                Line::styled(
                    format!("range {}–{}", self.unit.format(min), self.unit.format(max)),
                    Style::default().fg(MUTED),
                )
            })
        }
        .filter(|line| line.width() + 4 <= usize::from(area.width));
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span(title)),
            Some(Line::from(reading)),
            edge,
        );
        if inner.is_empty() {
            return;
        }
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
        let mut mark = |value, label: String, color, stroke: &str| {
            let Some((row, _)) = trace_point(axis_percent(value, (0, high)), plot.height.into())
            else {
                return;
            };
            let y = plot.y + row as u16;

            let buffer = frame.buffer_mut();
            buffer.set_string(
                inner.x,
                y,
                format!("{label:>width$}", width = usize::from(axis - 1)),
                Style::default().fg(color),
            );
            if !stroke.is_empty() {
                buffer.set_string(
                    plot.x,
                    y,
                    stroke.repeat(plot.width.into()),
                    Style::default().fg(DIM),
                );
            }
        };
        mark(high, self.unit.format(high), DIM, "");
        mark(0, self.unit.format(0), DIM, "─");
        if guides {
            mark(warm, warm_label, YELLOW, "┄");
            mark(hot, hot_label, RED, "┄");
        } else if plot.height % 2 == 1 {
            mark(high / 2, self.unit.format(high / 2), DIM, "┄");
        }

        if range.is_none() {
            let label = if plot.width >= 10 {
                "No reading"
            } else {
                "—"
            };
            let x = plot.x + plot.width.saturating_sub(label.len() as u16) / 2;
            frame.buffer_mut().set_string(
                x,
                plot.y + plot.height / 2,
                label,
                Style::default().fg(MUTED),
            );
            return;
        }

        // Use GPU load's stepped line and grade connectors at the same
        // physical temperatures as the samples, even on an extended axis.
        let mut points =
            stretch_chart_columns(&chart_columns(self.history, self.count), plot.width.into());
        for point in &mut points {
            if let Some(c) = point.value {
                point.tone = self.thresholds.gpu_temp_tone(c);
                point.value = Some(axis_percent(c, (0, high)));
            }
        }
        let thresholds = Thresholds {
            gpu_warn_load: (warm * 100).div_ceil(high),
            gpu_critical_load: (hot * 100).div_ceil(high),
            ..Thresholds::default()
        };
        let mut cells = vec![vec![TraceCell::EMPTY; plot.width.into()]; plot.height.into()];
        draw_trace(&mut cells, &points, ChartMetric::Gpu, (0, 100), thresholds);
        paint_trace(frame, plot, &cells);
    }
}
