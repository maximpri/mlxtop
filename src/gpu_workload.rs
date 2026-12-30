// SPDX-License-Identifier: MIT
//! Keep the engine's workload separate from per-card readings on one time axis.
use crate::{
    app::App,
    chart_navigation::Chart,
    chart_render::{chart_scale, plot::Series},
    domain::{ChartMetric, ChartPoint, Sample},
    formatting::{bytes, compact_label, rate, token_count},
    gpu_series::Metric,
    theme::{draw_canvas_panel, heading_span, CYAN, MUTED},
};
use ratatui::{layout::Rect, style::Style, text::Line, Frame};
use std::collections::VecDeque;

pub(crate) fn prompt(s: &Sample) -> Option<u64> {
    if s.llm_status == "stale" {
        return None;
    }
    s.llm_requests
        .iter()
        .filter(|r| !r.completed && !r.queued)
        .map(|r| r.prompt)
        .reduce(u64::saturating_add)
        .or(s.llm_prompt_tokens)
}
pub(crate) fn occupancy(s: &Sample) -> Option<u64> {
    s.llm_extras
        .kv_occupancy_ratio
        .filter(|x| s.llm_status != "stale" && (0.0..=1.0).contains(x))
        .map(|x| (x * 100.).round() as u64)
}

struct Panel<'a> {
    title: &'static str,
    reading: String,
    history: &'a VecDeque<ChartPoint>,
    series: Series,
}
impl App {
    pub(crate) fn gpu_workload(&self, frame: &mut Frame, area: Rect) {
        let c = &self.collector;
        let s = &c.current;
        let metal = crate::gpu_dashboard::metal_row(s);
        let Some(card) = s
            .gpus
            .get(self.gpu_selected)
            .or(s.gpus.first())
            .or(metal.as_ref())
        else {
            return;
        };
        let width = usize::from(area.width);
        let mut hardware = format!(
            " GPU {} · {} · {} · {}",
            card.index,
            card.name,
            crate::gpu_dashboard::memory_label(card),
            crate::gpu::power_label(card.limits.power_mw, card.limits.power_cap_mw)
        );
        if let Some(t) = card.temperature {
            hardware += &format!(" · {}", self.temperature_unit.format(t));
        }
        if let Some(reason) = card.throttle().filter(|_| card.busy()) {
            hardware += &format!(" · {}", reason.label());
        }
        if let Some(p) = crate::chip_facts::card(card) {
            hardware += &format!(" · {:.0} GB/s peak", p.gb_s);
        }
        let number = |n: Option<u64>| n.map(token_count).unwrap_or_else(|| "—".into());
        let mut engine = format!(
            " {} · {} · {} running · {} queued",
            s.llm_provider,
            compact_label(&s.llm_model, width.saturating_sub(50).clamp(10, 48)),
            number(s.llm_active_requests),
            number(s.llm_waiting_requests)
        );
        if s.llm_status == "stale" {
            engine.insert_str(0, " STALE ·");
        }
        if let Some(ssd) = s.ssd_cache {
            engine += &format!(" · SSD cache {} / {}", bytes(ssd.used), bytes(ssd.capacity));
        }
        if s.llm_status != "stale" {
            if let Some((p50, p95)) = s.llm_latency.and_then(|l| l.first_token) {
                engine += &format!(" · TTFT p50 {p50:.0} ms");
                if let Some(p95) = p95 {
                    engine += &format!(" · p95 {p95:.0} ms");
                }
            }
        }
        for (dy, line, color) in [
            (0, hardware, CYAN),
            (1, engine, ratatui::style::Color::White),
        ] {
            frame.buffer_mut().set_stringn(
                area.x,
                area.y + dy,
                line,
                width,
                Style::default().fg(color),
            );
        }
        let h = area.height - 2;
        let top = ((u32::from(h) * 2 / 5) as u16).max(5);
        let half = area.width / 2;
        let gutter = if half >= 56 { 30 } else { 21 };
        let count = usize::from(half.saturating_sub(gutter + 2).max(1));
        let count = if self.collector.inference.is_empty() {
            count
        } else {
            count.min(self.collector.inference.len())
        };
        self.charts.overview_samples.set(Some(count));
        let count = self.charts.visible_samples(Chart::Gpu, count);
        let cell = |x: u16, y: u16, height: u16| {
            Rect::new(
                area.x + x * half,
                area.y + 2 + y,
                if x == 0 { half } else { area.width - half },
                height,
            )
        };
        if self.offset() > 0 {
            let line = self.cursor_line();
            frame.buffer_mut().set_stringn(
                area.x,
                area.y + 1,
                format!("{line:width$}"),
                width,
                Style::default().fg(CYAN),
            );
        }
        if s.gpus.is_empty() {
            self.render_indicator_chart(
                frame,
                cell(0, 0, top),
                "GPU load",
                &c.gpu_history,
                ChartMetric::Gpu,
            );
            self.render_indicator_chart(
                frame,
                cell(1, 0, top),
                "memory",
                &c.load_history,
                ChartMetric::Memory,
            );
        } else {
            self.gpu_lanes(frame, cell(0, 0, top), Metric::Load);
            self.gpu_lanes(frame, cell(1, 0, top), Metric::Memory);
        }
        let last = |history: &VecDeque<ChartPoint>| history.back().and_then(|p| p.value);
        let speed = |history: &VecDeque<ChartPoint>, fallback: Option<f64>, live: bool| {
            if s.llm_status == "stale" {
                return "—".into();
            }
            if let Some(v) = last(history) {
                format!("{:.1} tok/s", v as f64 / 10.)
            } else if let Some(v) = fallback {
                format!("{}{v:.1} tok/s", if live { "" } else { "reported " })
            } else {
                "—".into()
            }
        };
        let kv = occupancy(s)
            .map(|v| format!("{v}% used"))
            .or_else(|| s.llm_kv_free_bytes.map(|v| format!("{} free", bytes(v))))
            .or_else(|| {
                s.llm_kv_free_tokens
                    .map(|v| format!("{} tok free", token_count(v)))
            });
        let reuse = last(&c.cache_history)
            .map(|v| format!("{v}%"))
            .or_else(|| s.llm_cache_efficiency.map(|v| format!("{v:.0}% overall")));
        let io = |v: Option<u64>| v.map(rate).unwrap_or_else(|| "—".into());
        let disk = format!("R {}  W {}", io(s.disk.read), io(s.disk.write));
        // Aggregate-only engines can report a distribution without exposing requests.
        let input = prompt(s)
            .map(|v| format!("{} tok", token_count(v)))
            .or_else(|| {
                let histogram = s
                    .llm_extras
                    .serving_histograms
                    .iter()
                    .find(|h| h.metric.ends_with(":request_prompt_tokens"))?;
                histogram.percentiles[0]
                    .map(|v| format!("p50 {} tok", token_count(v.round() as u64)))
            });
        let panels = [
            Panel {
                title: "Prompt",
                reading: input.unwrap_or_else(|| "—".into()),
                history: &c.gpu_prompt,
                series: Series::Activity,
            },
            Panel {
                title: "Prefill",
                reading: speed(
                    &c.prefill_history,
                    s.llm_prefill_tps,
                    s.llm_prefill_tps_live,
                ),
                history: &c.prefill_history,
                series: Series::Metric(ChartMetric::Prefill),
            },
            Panel {
                title: "Decode",
                reading: speed(
                    &c.generation_history,
                    s.llm_generation_tps,
                    s.llm_generation_tps_live,
                ),
                history: &c.generation_history,
                series: Series::Metric(ChartMetric::Generation),
            },
            Panel {
                title: "KV cache",
                reading: kv.unwrap_or_else(|| "—".into()),
                history: &c.gpu_kv,
                series: Series::Level,
            },
            Panel {
                title: "Cache reuse",
                reading: reuse.unwrap_or_else(|| "—".into()),
                history: &c.cache_history,
                series: Series::Share,
            },
            Panel {
                title: if s.ssd_cache.is_some() {
                    "SSD I/O"
                } else {
                    "Disk I/O"
                },
                reading: disk,
                history: &c.disk_history,
                series: Series::Metric(ChartMetric::Disk),
            },
        ];
        for (i, p) in panels.into_iter().enumerate() {
            let row = i as u16 / 2;
            let y = ((h - top) as u32 * row as u32 / 3) as u16;
            let rect = cell(
                i as u16 % 2,
                top + y,
                ((h - top) as u32 * (row + 1) as u32 / 3) as u16 - y,
            );
            let reading = if s.llm_status == "stale" && i != 5 {
                "—".into()
            } else {
                p.reading
            };
            let reading = compact_label(
                &reading,
                usize::from(rect.width).saturating_sub(p.title.len() + 6),
            );
            let inner = draw_canvas_panel(
                frame,
                rect,
                Line::from(heading_span(p.title)),
                Some(Line::styled(reading, Style::default().fg(CYAN))),
                None,
            );
            if inner.is_empty() {
                continue;
            }
            let samples = crate::chart_render::chart_columns(p.history, count);
            let peak = samples.iter().filter_map(|p| p.value).max();
            if let Some(high) = peak {
                let scale = match p.series {
                    Series::Metric(metric) => chart_scale(p.history, metric, count).1,
                    Series::Level => 100,
                    _ => high.max(1),
                };
                let plot = Rect::new(
                    inner.x + gutter,
                    inner.y,
                    inner.width.saturating_sub(gutter),
                    inner.height,
                );
                self.chart_engine()
                    .draw(frame, plot, &samples, scale, p.series);
                let label = match i {
                    0 => format!("max {}", token_count(high)),
                    1 | 2 => format!("max {:.1}", high as f64 / 10.),
                    5 => format!("max {}", rate(high)),
                    _ => "100%".into(),
                };
                frame.buffer_mut().set_stringn(
                    inner.x,
                    inner.y,
                    label,
                    (gutter - 1) as usize,
                    Style::default().fg(MUTED),
                );
            }
        }
    }
}
