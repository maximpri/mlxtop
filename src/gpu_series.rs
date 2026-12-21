// SPDX-License-Identifier: MIT
//! Per-device charts. A missing sensor or a removed device leaves a gap.
//! Device indices are display labels only. UUIDs survive driver reordering.
use crate::app::App;
use crate::chart_navigation::Chart;
use crate::chart_render::RenderPoint;
use crate::domain::{ChartMetric, Tone};
use crate::gpu::{self, Device};
use crate::theme::{draw_canvas_panel, heading_span, CYAN, MUTED};
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    Frame,
};
use std::{collections::VecDeque, sync::Arc};

#[derive(Clone, Default)]
pub(crate) struct History(VecDeque<Arc<[Reading]>>);

struct Reading {
    uuid: String,
    load: Option<u8>,
    memory: Option<u16>,
    power: Option<u64>,
    temperature: Option<u64>,
}

impl From<&Device> for Reading {
    fn from(g: &Device) -> Self {
        Self {
            uuid: g.uuid.clone(),
            load: g.utilization,
            memory: if g.unified {
                g.ram_percent()
            } else {
                g.memory_percent()
            },
            power: g.limits.power_mw,
            temperature: g.temperature,
        }
    }
}

impl History {
    pub(crate) fn observe(&mut self, cards: &[Device], limit: usize) {
        if cards.is_empty() && self.0.is_empty() {
            return;
        }
        self.0.push_back(cards.iter().map(Reading::from).collect());
        while self.0.len() > limit {
            self.0.pop_front();
        }
    }

    pub(crate) fn has_power(&self) -> bool {
        self.0
            .iter()
            .rev()
            .any(|poll| poll.iter().any(|r| r.power.is_some()))
    }

    fn values(&self, device: &Device, metric: Metric, count: usize) -> Vec<Option<u64>> {
        let mut values = vec![None; count.saturating_sub(self.0.len())];
        for poll in self.0.iter().skip(self.0.len().saturating_sub(count)) {
            values.push(
                poll.iter()
                    .find(|r| r.uuid == device.uuid)
                    .and_then(|r| metric.value(r)),
            );
        }
        values
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Metric {
    Load,
    Memory,
    Power,
    Temperature,
}

impl Metric {
    fn value(self, r: &Reading) -> Option<u64> {
        match self {
            Self::Load => r.load.map(u64::from),
            Self::Memory => r.memory.map(u64::from),
            Self::Power => r.power,
            Self::Temperature => r.temperature,
        }
    }

    fn tone(self, app: &App, v: u64) -> Tone {
        match self {
            Self::Load => ChartMetric::Gpu.tone(v, app.thresholds),
            Self::Memory => app
                .thresholds
                .gpu_memory_tone(v as f64)
                .unwrap_or(Tone::Blue),
            Self::Power => Tone::Blue,
            Self::Temperature => app.thresholds.gpu_temp_tone(v),
        }
    }

    fn label(self, app: &App, v: u64) -> String {
        match self {
            Self::Load | Self::Memory => format!("{v}%"),
            Self::Power => crate::ioreport::watts_label(v),
            Self::Temperature => app.temperature_unit.format(v),
        }
    }
}

impl App {
    pub(crate) fn multi_gpu(&self) -> bool {
        self.collector.current.gpus.len() > 1
    }

    /// Every visible card gets the same time window and vertical scale.
    pub(crate) fn gpu_lanes(&self, frame: &mut Frame, area: Rect, metric: Metric) {
        if area.width < 5 || area.height < 2 {
            return;
        }
        let cards = &self.collector.current.gpus;
        let (title, summary) = match metric {
            Metric::Load => (
                "GPU load",
                gpu::peak_utilization(cards).map(|v| format!("max {v}%")),
            ),
            Metric::Memory => (
                if cards.iter().all(|g| g.unified) {
                    "GPU RAM"
                } else if cards.iter().any(|g| g.unified) {
                    "GPU memory"
                } else {
                    "VRAM"
                },
                None,
            ),
            Metric::Power => (
                "GPU power",
                gpu::board_power_mw(cards)
                    .map(|v| gpu::power_label(Some(v), gpu::power_cap_mw(cards))),
            ),
            Metric::Temperature => (
                "GPU temp",
                cards
                    .iter()
                    .filter_map(|g| g.temperature)
                    .max()
                    .map(|v| format!("max {}", self.temperature_unit.format(v))),
            ),
        };
        let summary = summary
            .filter(|s| s.chars().count() + title.len() + 7 <= area.width as usize)
            .map(|s| Line::from(Span::styled(s, Style::default().fg(MUTED))));
        let selected = &cards[self.gpu_selected.min(cards.len() - 1)];
        let footer = if self.charts.expanded && area.height >= 5 {
            let label = match metric {
                Metric::Load => selected.name.clone(),
                Metric::Memory => crate::gpu_dashboard::memory_label(selected),
                Metric::Power => {
                    gpu::power_label(selected.limits.power_mw, selected.limits.power_cap_mw)
                }
                Metric::Temperature => format!(
                    "warm {} · hot {}",
                    self.temperature_unit
                        .threshold(self.thresholds.gpu_temp_warm_c),
                    self.temperature_unit
                        .threshold(self.thresholds.gpu_temp_hot_c)
                ),
            };
            let line = if metric == Metric::Temperature {
                label
            } else {
                format!("GPU {} · {label}", selected.index)
            };
            (Line::from(line.as_str()).width() + 4 <= usize::from(area.width))
                .then(|| Line::from(Span::styled(line, Style::default().fg(MUTED))))
        } else {
            None
        };
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span(title)),
            summary,
            footer,
        );
        if inner.is_empty() {
            return;
        }
        // In a short borderless panel the slowdown tag uses the last row.
        let mut inner = inner;
        if metric == Metric::Load
            && !crate::theme::has_panel_border(area)
            && inner.height > 1
            && crate::drop_marks::linked(&self.collector.current.correlation) == Some(Chart::Gpu)
        {
            inner.height -= 1;
        }
        let range =
            crate::gpu_dashboard::visible(cards.len(), inner.height.into(), self.gpu_selected);
        let gutter = if inner.width < 20 { 10 } else { 12 }.min(inner.width);
        let width = inner.width - gutter;
        let focus = if matches!(metric, Metric::Power | Metric::Temperature) {
            Chart::GpuPower
        } else {
            Chart::Gpu
        };
        let count = self.charts.visible_samples(focus, width.into());
        let history = &self.collector.gpu_series;
        let series: Vec<_> = cards[range.clone()]
            .iter()
            .map(|g| history.values(g, metric, count))
            .collect();
        let high = match metric {
            Metric::Load | Metric::Memory => 100,
            Metric::Temperature => 100.max(self.thresholds.gpu_temp_hot_c.ceil() as u64),
            Metric::Power => cards
                .iter()
                .filter_map(|g| g.limits.power_cap_mw)
                .max()
                .unwrap_or(1),
        }
        .max(
            series
                .iter()
                .flatten()
                .flatten()
                .copied()
                .max()
                .unwrap_or(1),
        );
        let rows = range.len() as u16;
        for (row, (index, values)) in range.zip(series).enumerate() {
            let g = &cards[index];
            let y = inner.y + row as u16 * inner.height / rows;
            let end = inner.y + (row as u16 + 1) * inner.height / rows;
            let selected = index == self.gpu_selected;
            let id = format!("{}{}", if selected { "▸" } else { " " }, g.index);
            let value = match metric {
                Metric::Load => g.utilization.map(u64::from),
                Metric::Memory => if g.unified {
                    g.ram_percent()
                } else {
                    g.memory_percent()
                }
                .map(u64::from),
                Metric::Power => g.limits.power_mw,
                Metric::Temperature => g.temperature,
            };
            let text = value
                .map(|v| metric.label(self, v))
                .unwrap_or_else(|| "—".into());
            let b = frame.buffer_mut();
            b.set_stringn(
                inner.x,
                y,
                &id,
                gutter.into(),
                Style::default().fg(if selected { CYAN } else { MUTED }),
            );
            let len = text.chars().count() as u16;
            if len + id.chars().count() as u16 + 1 < gutter {
                b.set_string(
                    inner.x + gutter - len - 1,
                    y,
                    text,
                    Style::default().fg(value.map_or(MUTED, |v| metric.tone(self, v).color())),
                );
            }
            let samples: Vec<_> = values
                .into_iter()
                .map(|value| RenderPoint {
                    value,
                    tone: value.map_or(Tone::Muted, |v| metric.tone(self, v)),
                    break_before: false,
                    split: None,
                })
                .collect();
            crate::gpu_plot::trace(
                frame,
                Rect::new(inner.x + gutter, y, width, end - y),
                &samples,
                high,
                None,
            );
        }
    }

    pub(crate) fn compare_gpus(&self, frame: &mut Frame, area: Rect) {
        let mut metrics = vec![Metric::Load, Metric::Memory];
        if self.shows_gpu_power() {
            metrics.push(Metric::Power);
        }
        if self.has_gpu_temperature() {
            metrics.push(Metric::Temperature);
        }
        let columns = if area.width >= 54 { 2 } else { 1 };
        let panel_count = metrics.len() as u16;
        let rows = panel_count.div_ceil(columns);
        let width = area.width / columns;
        self.charts
            .overview_samples
            .set(Some(usize::from(width.saturating_sub(14).max(1))));
        for (i, m) in metrics.into_iter().enumerate() {
            let (x, y) = (i as u16 % columns, i as u16 / columns);
            let row_columns = columns.min(panel_count - y * columns);
            let left = area.width * x / row_columns;
            let top = area.height * y / rows;
            let cell = Rect::new(
                area.x + left,
                area.y + top,
                area.width * (x + 1) / row_columns - left,
                area.height * (y + 1) / rows - top,
            );
            self.gpu_lanes(frame, cell, m);
        }
    }
}

#[cfg(test)]
#[path = "tests/gpu_series.rs"]
mod tests;
