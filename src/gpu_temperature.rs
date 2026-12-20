// SPDX-License-Identifier: MIT
//! Temperature beside GPU power, with the same poll window and its own axis.
use crate::chart_render::{chart_columns, stretch_chart_columns};
use crate::domain::{ChartPoint, Tone};
use crate::temperature::Unit;
use crate::theme::{draw_canvas_panel, has_panel_border, heading_span, DIM, MUTED};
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
        let range = (min != max && has_panel_border(area))
            .then(|| {
                Line::styled(
                    format!("range {}–{}", self.unit.format(min), self.unit.format(max)),
                    Style::default().fg(MUTED),
                )
            })
            .filter(|line| line.width() + 4 <= usize::from(area.width));
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span(title)),
            Some(Line::from(reading)),
            range,
        );
        if inner.is_empty() {
            return;
        }
        // Use the same physical scale in both units. Allow real readings
        // above 100°C without clipping the bars.
        let high = max.max(100).div_ceil(10).saturating_mul(10);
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
                0
            } else if row * 2 + 1 == plot.height {
                high / 2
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
                    if tick == 0 { "─" } else { "┄" }.repeat(plot.width.into()),
                    Style::default().fg(DIM),
                );
            }
        }
        let points =
            stretch_chart_columns(&chart_columns(self.history, self.count), plot.width.into());
        crate::ui::draw_bars(frame, plot, &points, high, |c| c);
    }
}
