// SPDX-License-Identifier: MIT
//! Temperature beside GPU power, with the same poll window and its own axis.
use crate::chart_render::{axis_percent, chart_columns, stretch_chart_columns};
use crate::config::Thresholds;
use crate::domain::{ChartPoint, Tone};
use crate::temperature::Unit;
use crate::theme::{draw_canvas_panel, heading_span, BLUE, DIM, MUTED, RED, YELLOW};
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
        let wide =
            warm_label.chars().count() + hot_label.chars().count() + 16 <= usize::from(area.width);
        let key = Line::from(vec![
            Span::styled(if wide { "warm " } else { "" }, Style::default().fg(MUTED)),
            Span::styled(warm_label, Style::default().fg(YELLOW)),
            Span::styled(
                if wide { " · hot " } else { " · " },
                Style::default().fg(MUTED),
            ),
            Span::styled(hot_label, Style::default().fg(RED)),
        ]);
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span(title)),
            Some(Line::from(reading)),
            (key.width() + 4 <= usize::from(area.width)).then_some(key),
        );
        if inner.is_empty() {
            return;
        }
        let current = self.history.back().and_then(|p| p.value);
        if let Some(c) = current {
            self.gauge(frame, inner, c, high, tone);
        } else {
            let label = if inner.width >= 10 {
                "No reading"
            } else {
                "—"
            };
            let x = inner.x + inner.width.saturating_sub(label.chars().count() as u16) / 2;
            let y = inner.y + if range.is_none() { inner.height / 2 } else { 0 };
            frame
                .buffer_mut()
                .set_string(x, y, label, Style::default().fg(MUTED));
        }
        if range.is_none() || inner.height < 2 || inner.width < 7 {
            return;
        }

        // Use the same poll window as watts. Gaps stay blank. The strip
        // encodes temperature by height only, even across a grade change.
        let mut strip = Rect::new(inner.x + 6, inner.y + 1, inner.width - 6, inner.height - 1);
        if inner.height >= 3 && max != min {
            let label = format!(
                "low {} · peak {}",
                self.unit.format(min),
                self.unit.format(max)
            );
            if label.chars().count() <= usize::from(inner.width) {
                frame.buffer_mut().set_string(
                    inner.x,
                    inner.bottom() - 1,
                    label,
                    Style::default().fg(MUTED),
                );
                strip.height -= 1;
            }
        }
        let history =
            stretch_chart_columns(&chart_columns(self.history, self.count), strip.width.into());
        let b = frame.buffer_mut();
        if strip.height < 5 {
            let y = strip.y + strip.height / 2;
            b.set_string(inner.x, y, "trend", Style::default().fg(MUTED));
            for (col, point) in history.iter().enumerate() {
                if let Some(v) = point.value {
                    let index = (axis_percent(v, (0, high)) * 7 + 50) / 100;
                    b[(strip.x + col as u16, y)]
                        .set_symbol(["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][index as usize])
                        .set_fg(BLUE);
                }
            }
        } else {
            // In expanded view individual dots have enough room for a
            // labelled axis. Only draw guides that occupy distinct rows.
            let y = |c| {
                strip.bottom()
                    - 1
                    - ((axis_percent(c, (0, high)) * u64::from(strip.height - 1) + 50) / 100) as u16
            };
            for (c, color) in [(high, DIM), (0, DIM), (hot, RED), (warm, YELLOW)] {
                let label = self.unit.format(c);
                if label.chars().count() > 5
                    || (c != high
                        && c != 0
                        && (y(c) == y(high) || y(c) == y(0) || (c == warm && y(c) == y(hot))))
                {
                    continue;
                }
                b.set_string(
                    inner.x,
                    y(c),
                    format!("{label:>5}"),
                    Style::default().fg(color),
                );
                b.set_string(
                    strip.x,
                    y(c),
                    "┄".repeat(strip.width.into()),
                    Style::default().fg(DIM),
                );
            }
            for (col, point) in history.iter().enumerate() {
                if let Some(v) = point.value {
                    b[(strip.x + col as u16, y(v))].set_symbol("•").set_fg(BLUE);
                }
            }
        }
    }

    fn gauge(&self, frame: &mut Frame, inner: Rect, c: u64, high: u64, tone: Tone) {
        let left = self.unit.format(0);
        let right = self.unit.format(high);
        let b = frame.buffer_mut();
        let mut start = inner.x;
        let mut end = inner.right() - 1;
        if inner.width >= 22 {
            b.set_string(start, inner.y, &left, Style::default().fg(MUTED));
            start += left.chars().count() as u16 + 1;
            end -= right.chars().count() as u16 + 1;
            b.set_string(end + 2, inner.y, &right, Style::default().fg(MUTED));
        }
        let position =
            |v| start + ((axis_percent(v, (0, high)) * u64::from(end - start) + 50) / 100) as u16;
        let marker = position(c);
        for x in start..=end {
            let (glyph, color) = if x == marker {
                ("◆", tone.color())
            } else if x == position(self.thresholds.gpu_temp_hot_c.ceil() as u64) {
                ("│", RED)
            } else if x == position(self.thresholds.gpu_temp_warm_c.ceil() as u64) {
                ("│", YELLOW)
            } else {
                ("─", DIM)
            };
            b[(x, inner.y)].set_symbol(glyph).set_fg(color);
        }
    }
}
