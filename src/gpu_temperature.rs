// SPDX-License-Identifier: MIT
//! A second scale for GPU power. Both series use the same poll columns.
use crate::chart_render::{chart_columns, draw_trace, stretch_chart_columns, TraceCell};
use crate::config::Thresholds;
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::temperature::Unit;
use crate::theme::{DIM, MUTED, PANEL};
use ratatui::{layout::Rect, style::Style, text::Span, Frame};
use std::collections::VecDeque;

pub(crate) const AXIS: usize = 7;

pub(crate) struct Plot<'a> {
    history: &'a VecDeque<ChartPoint>,
    count: usize,
    ceiling: u64,
    unit: Unit,
}

impl<'a> Plot<'a> {
    pub(crate) fn new(history: &'a VecDeque<ChartPoint>, count: usize, unit: Unit) -> Option<Self> {
        let peak = history
            .iter()
            .rev()
            .take(count)
            .filter_map(|p| p.value)
            .max()?;
        Some(Self {
            history,
            count,
            unit,
            ceiling: peak.max(100).div_ceil(10).saturating_mul(10),
        })
    }

    pub(crate) fn reading(&self) -> Span<'static> {
        let (text, tone) = self
            .history
            .back()
            .and_then(|p| p.value.map(|v| (self.unit.format(v), p.tone)))
            .unwrap_or_else(|| ("—".into(), Tone::Muted));
        Span::styled(text, Style::default().fg(tone.color()))
    }

    /// Reserve a second lane when expanded. Otherwise draw over the bars.
    /// Both areas start after the same watts labels and end before the degree axis.
    pub(crate) fn layout(power: &mut Rect, expanded: bool, label: usize) -> Rect {
        let mut lane = *power;
        if expanded && power.height >= 9 {
            power.height = (power.height - 1) / 2;
            lane.y = power.bottom();
            lane.height -= power.height;
        }
        lane.x += label as u16;
        lane.width -= label as u16 + AXIS as u16;
        lane
    }

    pub(crate) fn draw(
        &self,
        frame: &mut Frame,
        mut lane: Rect,
        power: Rect,
        thresholds: Thresholds,
    ) {
        let split = lane.y == power.bottom();
        if split {
            let buffer = frame.buffer_mut();
            buffer.set_string(
                lane.x,
                lane.y,
                "GPU temperature",
                Style::default().fg(MUTED),
            );
            let reading = self.reading();
            buffer.set_string(
                lane.right() - reading.width() as u16,
                lane.y,
                reading.content,
                reading.style,
            );
            lane.y += 1;
            lane.height -= 1;
        }
        if lane.is_empty() {
            return;
        }
        let points =
            stretch_chart_columns(&chart_columns(self.history, self.count), lane.width.into());
        let mut cells = vec![vec![TraceCell::EMPTY; lane.width.into()]; lane.height.into()];
        // The power renderer also maps a linear scale and preserves captured tones.
        draw_trace(
            &mut cells,
            &points,
            ChartMetric::GpuPower,
            (0, self.ceiling),
            thresholds,
        );
        let buffer = frame.buffer_mut();
        for (row, line) in cells.iter().enumerate() {
            let y = lane.y + row as u16;
            let tick = if row == 0 {
                Some(self.ceiling)
            } else if row + 1 == cells.len() {
                Some(0)
            } else if row == (cells.len() - 1) / 2 && cells.len() >= 3 {
                Some(self.ceiling / 2)
            } else {
                None
            };
            if let Some(c) = tick {
                buffer.set_string(
                    lane.right() + 1,
                    y,
                    self.unit.format(c),
                    Style::default().fg(DIM),
                );
            }
            for (x, point) in line.iter().enumerate() {
                let cell = &mut buffer[(lane.x + x as u16, y)];
                if point.glyph != ' ' {
                    // A cool blue trace still needs contrast crossing a blue bar.
                    cell.set_symbol(point.glyph.encode_utf8(&mut [0; 4]))
                        .set_fg(point.tone.color())
                        .set_bg(PANEL);
                } else if split && tick.is_some() {
                    cell.set_symbol("┄").set_fg(DIM);
                }
            }
        }
    }
}
