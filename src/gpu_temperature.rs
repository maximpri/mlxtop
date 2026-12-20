// SPDX-License-Identifier: MIT
//! Temperature beside GPU power, with the same poll window and its own axis.
use crate::chart_render::{
    axis_percent, chart_columns, draw_trace, paint_trace, stretch_chart_columns, trace_point,
    TraceCell,
};
use crate::config::Thresholds;
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::temperature::{Unit, HOT_C, WARM_C};
use crate::theme::{draw_canvas_panel, heading_span, DIM, MUTED, RED, YELLOW};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    Frame,
};
use std::collections::VecDeque;

/// The CPU meter uses cool shades to show fill. A chart changes colour
/// only when it reaches the warm or hot band, so crossing 60°C stays quiet.
pub(crate) fn tone(c: u64) -> Tone {
    match crate::temperature::grade(c).1 {
        Tone::Blue => Tone::Green,
        grade => grade,
    }
}

pub(crate) struct Plot<'a> {
    history: &'a VecDeque<ChartPoint>,
    count: usize,
    range: (u64, u64),
    unit: Unit,
}

impl<'a> Plot<'a> {
    pub(crate) fn new(history: &'a VecDeque<ChartPoint>, count: usize, unit: Unit) -> Option<Self> {
        let mut readings = history.iter().rev().take(count).filter_map(|p| p.value);
        let first = readings.next()?;
        let (low, high) = readings.fold((first, first), |(lo, hi), c| (lo.min(c), hi.max(c)));
        Some(Self {
            history,
            count,
            range: (low, high),
            unit,
        })
    }

    pub(crate) fn draw(&self, frame: &mut Frame, area: Rect) {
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
        let (min, max) = self.range;
        // Keep the axis in physical units even when labels use Fahrenheit.
        let high = max.max(100).div_ceil(10).saturating_mul(10);
        // In the short Overview plot both guides can round onto the same
        // row as a healthy reading. Put the key in the border instead.
        let guides = area.height >= 11;
        let edge = if !guides {
            let wide = area.width >= 27;
            Some(Line::from(vec![
                Span::styled(if wide { "warm " } else { "" }, Style::default().fg(MUTED)),
                Span::styled(self.unit.format(WARM_C), Style::default().fg(YELLOW)),
                Span::styled(
                    if wide { " · hot " } else { " · " },
                    Style::default().fg(MUTED),
                ),
                Span::styled(self.unit.format(HOT_C), Style::default().fg(RED)),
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
        let mut mark = |value, color, stroke: &str| {
            let Some((row, _)) = trace_point(axis_percent(value, (0, high)), plot.height.into())
            else {
                return;
            };
            let y = plot.y + row as u16;
            let label = self.unit.format(value);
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
        mark(high, DIM, "");
        mark(0, DIM, "─");
        if guides {
            mark(WARM_C, YELLOW, "┄");
            mark(HOT_C, RED, "┄");
        } else if plot.height % 2 == 1 {
            mark(high / 2, DIM, "┄");
        }

        // Use GPU load's stepped line and grade connectors at the same
        // physical temperatures as the samples, even on an extended axis.
        let mut points =
            stretch_chart_columns(&chart_columns(self.history, self.count), plot.width.into());
        for point in &mut points {
            point.value = point.value.map(|c| axis_percent(c, (0, high)));
        }
        let thresholds = Thresholds {
            gpu_warn_load: (WARM_C * 100).div_ceil(high),
            gpu_critical_load: (HOT_C * 100).div_ceil(high),
            ..Thresholds::default()
        };
        let mut cells = vec![vec![TraceCell::EMPTY; plot.width.into()]; plot.height.into()];
        draw_trace(&mut cells, &points, ChartMetric::Gpu, (0, 100), thresholds);
        paint_trace(frame, plot, &cells);
    }
}
