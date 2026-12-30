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
    used: Option<u64>,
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
            used: g.used.filter(|_| !g.unified),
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

    /// Topology changes cannot manufacture an allocation on a new GPU.
    pub(crate) fn allocation_change(&self, card: &Device) -> Option<i128> {
        self.allocation_delta(card).filter(|&v| v != 0)
    }

    fn allocation_delta(&self, card: &Device) -> Option<i128> {
        let mut samples = self.0.iter().rev();
        let mut used = || samples.next()?.iter().find(|r| r.uuid == card.uuid)?.used;
        Some(i128::from(used()?) - i128::from(used()?))
    }

    fn fleet_note(&self, cards: &[Device], metric: Metric) -> Option<String> {
        // Only label the whole fleet when all its readings are present.
        let mut range = None;
        for card in cards {
            let p = match metric {
                Metric::Load => u16::from(card.utilization?),
                Metric::Memory => card.memory_percent()?,
                _ => return None,
            };
            let (lo, hi) = range.unwrap_or((p, p));
            range = Some((p.min(lo), p.max(hi)));
        }
        let (lo, hi) = range?;
        if metric == Metric::Load {
            return Some(format!("min {lo}% · {} pp spread", hi - lo));
        }
        let mut label = if lo == hi {
            format!("{lo}% used")
        } else {
            format!("{lo}–{hi}% used")
        };
        if let Some(delta) = cards
            .iter()
            .map(|card| self.allocation_delta(card))
            .sum::<Option<i128>>()
            .filter(|v| *v != 0)
        {
            let sign = if delta > 0 { "+" } else { "−" };
            let amount = crate::formatting::bytes(u64::try_from(delta.unsigned_abs()).ok()?);
            label += &format!(" · {sign}{amount} total");
        }
        Some(label)
    }

    fn values(&self, device: &Device, metric: Metric, count: usize) -> Vec<Option<u64>> {
        self.series(device, count, |r| metric.value(r))
    }

    fn series(
        &self,
        device: &Device,
        count: usize,
        read: impl Fn(&Reading) -> Option<u64>,
    ) -> Vec<Option<u64>> {
        let mut values = vec![None; count.saturating_sub(self.0.len())];
        for poll in self.0.iter().skip(self.0.len().saturating_sub(count)) {
            values.push(poll.iter().find(|r| r.uuid == device.uuid).and_then(&read));
        }
        values
    }

    // A small allocation on a large card disappears even at whole-percent
    // resolution. Keep the same byte axis across all GPUs and pages, and
    // round outwards to quarter GiB boundaries to keep the scale stable.
    fn vram_bounds(&self, cards: &[Device], count: usize) -> Option<(u64, u64)> {
        let values = self
            .0
            .iter()
            .rev()
            .take(count)
            .flat_map(|poll| poll.iter())
            .filter(|r| cards.iter().any(|g| g.uuid == r.uuid))
            .filter_map(|r| r.used);
        let (min, max) = values.fold((u64::MAX, 0), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let step = 256 << 20;
        (min < max).then(|| (min / step * step, max.div_ceil(step).saturating_mul(step)))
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

    pub(crate) fn draw_load_trend(&self, frame: &mut Frame, plot: Rect, card: &Device) {
        use crate::chart_render::plot::Series;
        let count = self.charts.visible_samples(Chart::Gpu, plot.width.into());
        let mut points = if card.vendor == gpu::Vendor::Apple {
            crate::chart_render::chart_columns(&self.collector.gpu_history, count)
        } else {
            self.collector
                .gpu_series
                .values(card, Metric::Load, count)
                .into_iter()
                .map(|value| RenderPoint {
                    value,
                    tone: Tone::Muted,
                    split: None,
                    break_before: false,
                })
                .collect()
        };
        // Keep the history visually continuous when the load repeatedly
        // crosses a threshold. The newest sample matches the utilization meter.
        if let Some((latest, history)) = points.split_last_mut() {
            for point in history {
                point.tone = Tone::Cyan;
            }
            if let Some(value) = latest.value {
                latest.tone = Metric::Load.tone(self, value);
            }
        }
        self.chart_engine()
            .draw(frame, plot, &points, 100, Series::Level);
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
                gpu::memory_totals(cards)
                    .filter(|_| self.charts.expanded && cards.iter().all(|g| !g.unified))
                    .map(|(_, v)| {
                        format!(
                            "{} · {:.0} GiB",
                            if cards.len() == 1 {
                                "1 GPU".into()
                            } else {
                                format!("{} GPUs", cards.len())
                            },
                            v as f64 / (1u64 << 30) as f64
                        )
                    }),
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
        const GIB: f64 = (1u64 << 30) as f64;
        let history = &self.collector.gpu_series;
        let axis = if metric == Metric::Memory
            && self.inference_active()
            && !self.charts.expanded
            && area.width >= 30
            && cards.iter().all(|g| !g.unified)
        {
            // Two panel margins and the compact 12-cell gutter.
            let count = self
                .charts
                .visible_samples(Chart::Gpu, usize::from(area.width - 14));
            history.vram_bounds(cards, count).and_then(|(lo, hi)| {
                let label = format!("{:.2}–{:.2} GiB", lo as f64 / GIB, hi as f64 / GIB);
                (label.chars().count() + title.len() + 7 <= usize::from(area.width))
                    .then_some((lo, hi, label))
            })
        } else {
            None
        };
        let summary = axis
            .as_ref()
            .map(|a| a.2.clone())
            .or(summary)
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
        } else if area.height >= 5 && self.inference_active() && self.offset() == 0 {
            history
                .fleet_note(cards, metric)
                .filter(|s| s.chars().count() + 4 <= usize::from(area.width))
                .map(|s| Line::styled(s, Style::default().fg(MUTED)))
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
        // Load and VRAM should page together, even after dragging a divider.
        let mut capacity = inner.height;
        if !self.charts.expanded && self.inference_active() && !self.charts.gpu_power_split.get() {
            if let Some([a, b]) = self.charts.geometry.get().gpu {
                capacity = capacity.min(a.height.min(b.height).saturating_sub(2).max(1));
            }
        }
        let range = crate::gpu_dashboard::visible(cards.len(), capacity.into(), self.gpu_selected);
        let named = self.charts.expanded
            && inner.width >= 32
            && matches!(metric, Metric::Load | Metric::Memory);
        let gutter = if named {
            if inner.width >= 54 {
                30
            } else {
                21
            }
        } else if inner.width < 20 {
            10
        } else {
            12
        }
        .min(inner.width);
        let width = inner.width - gutter;
        let focus = if matches!(metric, Metric::Power | Metric::Temperature) {
            Chart::GpuPower
        } else {
            Chart::Gpu
        };
        let count = self.charts.visible_samples(focus, width.into());
        let series: Vec<_> = cards[range.clone()]
            .iter()
            .map(|g| {
                if axis.is_some() {
                    history.series(g, count, |r| r.used)
                } else {
                    history.values(g, metric, count)
                }
            })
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
        let (low, high) = axis
            .as_ref()
            .map_or((0, high), |(lo, hi, _)| (*lo, hi - lo));
        let rows = range.len() as u16;
        for (row, (index, values)) in range.zip(series).enumerate() {
            let g = &cards[index];
            let y = inner.y + row as u16 * inner.height / rows;
            let end = inner.y + (row as u16 + 1) * inner.height / rows;
            let selected = index == self.gpu_selected;
            let mut id = format!("{}{}", if selected { "▸" } else { " " }, g.index);
            if named {
                let name = if metric == Metric::Memory {
                    let v = crate::gpu_dashboard::memory_label(g);
                    if gutter == 21 {
                        v.replace(".0 GiB", "G").replace(" GiB", "G")
                    } else {
                        v
                    }
                } else {
                    g.name
                        .trim_start_matches("SIM ")
                        .trim_start_matches("NVIDIA ")
                        .trim_start_matches("GeForce ")
                        .split(" SXM ")
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                };
                id.push(' ');
                id.push_str(&crate::formatting::compact_label(
                    &name,
                    gutter as usize - 10,
                ));
            }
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
            let text = if axis.is_some() {
                g.used.map(|bytes| format!("{:.2}G", bytes as f64 / GIB))
            } else {
                value.map(|v| metric.label(self, v))
            }
            .unwrap_or_else(|| "—".into());
            let b = frame.buffer_mut();
            b.set_stringn(
                inner.x,
                y,
                &id,
                gutter.into(),
                Style::default().fg(if selected { CYAN } else { MUTED }),
            );
            if metric == Metric::Memory
                && !named
                && id.chars().count() + text.chars().count() + 3 < usize::from(gutter)
            {
                if let Some(delta) = history.allocation_change(g) {
                    let (glyph, color) = if delta > 0 {
                        ("↑", crate::theme::BLUE)
                    } else {
                        ("↓", crate::theme::GREEN)
                    };
                    b.set_string(
                        inner.x + id.chars().count() as u16 + 1,
                        y,
                        glyph,
                        Style::default().fg(color),
                    );
                }
            }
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
                    value: value.map(|v| v.saturating_sub(low)),
                    tone: value.map_or(Tone::Muted, |v| {
                        if axis.is_some() {
                            g.total.filter(|&n| n > 0).map_or(Tone::Blue, |n| {
                                metric.tone(self, (v as f64 * 100. / n as f64) as u64)
                            })
                        } else {
                            metric.tone(self, v)
                        }
                    }),
                    break_before: false,
                    split: None,
                })
                .collect();
            let rect = Rect::new(inner.x + gutter, y, width, end - y);
            use crate::chart_render::plot::Series;
            let series = match metric {
                Metric::Load => Series::Metric(ChartMetric::Gpu),
                Metric::Power => Series::Metric(ChartMetric::GpuPower),
                Metric::Memory => Series::Level,
                Metric::Temperature => Series::Temperature,
            };
            self.chart_engine()
                .draw(frame, rect, &samples, high, series);
        }
    }

    /// Put card limits and compute allocations next to the same time
    /// window, including on single-card systems. PID names come from the
    /// existing runtime list. A driver can also report unrelated processes.
    fn gpu_details(&self, frame: &mut Frame, area: Rect) -> Rect {
        let s = &self.collector.current;
        if area.width < 48 || area.height < 15 || s.gpus.is_empty() {
            return area;
        }
        let card = &s.gpus[self.gpu_selected.min(s.gpus.len() - 1)];
        let limits = &card.limits;
        let mut fields = Vec::new();
        if let Some(p) = crate::chip_facts::card(card) {
            fields.push(format!("{:.0} GB/s peak", p.gb_s));
        }
        if let Some(n) = limits.clock_mhz {
            fields.push(format!("SM {n} MHz"));
        }
        if let Some(n) = limits.memory_clock_mhz {
            fields.push(format!("memory {n} MHz"));
        }
        if let Some(n) = limits.fan_target_percent {
            fields.push(format!("fan target {n}%"));
        }
        if !card.unified && (limits.link_gen.is_some() || limits.link_width.is_some()) {
            fields.push(format!(
                "PCIe {}",
                gpu::link_label(limits.link_gen, limits.link_width)
            ));
        }
        if let Some(n) = limits.memory_busy {
            fields.push(format!("memory busy {n}%"));
        }
        let mut readings = vec![format!(
            " GPU {} · {} · {} · {}",
            card.index,
            card.name,
            crate::gpu_dashboard::memory_label(card),
            gpu::power_label(limits.power_mw, limits.power_cap_mw)
        )];
        if !fields.is_empty() {
            readings.push(format!(" {}", fields.join(" · ")));
        }
        if let Some(reason) = card.throttle().filter(|_| card.busy()) {
            readings.push(format!(" Clock limit · {}", reason.label()));
        }
        let mut lines: Vec<_> = readings
            .iter()
            .enumerate()
            .map(|(i, t)| {
                Line::styled(
                    crate::formatting::compact_label(t, usize::from(area.width)),
                    Style::default().fg(if i == 0 {
                        CYAN
                    } else {
                        ratatui::style::Color::White
                    }),
                )
            })
            .collect();
        let show = (area.height as usize)
            .saturating_sub(lines.len() + 11)
            .min(limits.processes.len())
            .min(8);
        if show > 0 {
            lines.push(Line::styled(format!(" COMPUTE PID   GPU MEMORY    HOST RSS     CPU   RUNTIME     · largest {show} of {}",limits.processes.len()),Style::default().fg(MUTED)));
            for &(pid, held) in limits.processes.iter().take(show) {
                let process = s.llm_processes.iter().find(|p| p.pid == pid);
                let rss = process
                    .map(|p| crate::formatting::bytes(p.rss))
                    .unwrap_or_else(|| "—".into());
                let cpu = process
                    .map(|p| format!("{:.1}%", p.cpu))
                    .unwrap_or_else(|| "—".into());
                let name = process.map(|p| p.name.as_str()).unwrap_or("—");
                lines.push(Line::from(format!(
                    " {pid:>11}   {:>10}  {rss:>10}  {cpu:>6}   {name}",
                    crate::formatting::bytes(held)
                )));
            }
        }
        let top = lines.len() as u16;
        frame.render_widget(
            ratatui::widgets::Paragraph::new(lines),
            Rect::new(area.x, area.y, area.width, top),
        );
        Rect::new(area.x, area.y + top, area.width, area.height - top)
    }

    pub(crate) fn compare_gpus(&self, frame: &mut Frame, area: Rect) {
        if !self.gpu_sensors
            && self.charts.focused == Chart::Gpu
            && area.width >= 68
            && area.height >= 14
            && (!self.collector.current.no_runtime() || self.shows_runtime_disk())
        {
            return self.gpu_workload(frame, area);
        }
        if self.collector.current.gpus.is_empty() {
            if self.shows_gpu_sensors() && area.height >= 12 {
                self.draw_gpu_stack(frame, area);
            } else {
                self.draw_gpu_chart(frame, area);
            }
            self.charts.register(Chart::Gpu, area);
            return;
        }
        let area = self.gpu_details(frame, area);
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
