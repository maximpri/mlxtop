// SPDX-License-Identifier: MIT
//! Multi-GPU Overview. All time plots read from one bounded window.
//! Request bars in the centre retain their ordinal, per-request axis.
use crate::{
    app::App,
    chart_navigation::Chart,
    chart_render::{chart_axis_label, chart_columns, chart_scale, RenderPoint},
    domain::{ChartMetric, ChartPoint, Tone},
    formatting::{bytes, rate},
    gpu_series::Metric,
    inference::{stats, Poll},
    theme::{draw_canvas_panel, heading_span, BLUE, CYAN, DIM, GREEN, MUTED, UNUSUAL, YELLOW},
};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::Line,
    Frame,
};
use std::collections::VecDeque;

fn row(area: Rect, y: u16, h: u16) -> Rect {
    Rect::new(area.x, area.y + y, area.width, h)
}

fn panel(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    reading: String,
    tone: Color,
    footer: String,
) -> Rect {
    let fits = |name: &str, s: &str| {
        name.chars().count() + s.chars().count() + 7 <= usize::from(area.width)
    };
    let label = if fits(title, &reading) {
        reading
    } else {
        crate::ui::whole_fields(
            &reading,
            usize::from(area.width).saturating_sub(title.len() + 7),
        )
    };
    draw_canvas_panel(
        frame,
        area,
        Line::from(heading_span(title)),
        fits(title, &label).then(|| Line::styled(label, Style::default().fg(tone))),
        (area.height >= 5 && !footer.is_empty()).then(|| {
            let room = usize::from(area.width.saturating_sub(5));
            let label = crate::ui::whole_fields(&footer, room);
            Line::styled(
                crate::formatting::compact_label(&label, room),
                Style::default().fg(MUTED),
            )
        }),
    )
}

fn write(frame: &mut Frame, r: Rect, text: &str, color: Color) {
    if !r.is_empty() {
        frame.buffer_mut().set_stringn(
            r.x,
            r.y,
            text,
            r.width as usize,
            Style::default().fg(color),
        );
    }
}

fn pair(frame: &mut Frame, r: Rect, title: &str, value: &str, color: Color) {
    let w = Line::from(value).width() as u16;
    if w + 1 < r.width {
        write(frame, Rect::new(r.x, r.y, r.width - w - 1, 1), title, MUTED);
        write(frame, Rect::new(r.right() - w, r.y, w, 1), value, color);
    } else {
        write(frame, r, title, MUTED);
    }
}

impl App {
    pub(crate) fn sensor_priority(&self) -> bool {
        self.collector.current.gpus.iter().any(|g| {
            g.temperature
                .is_some_and(|v| v as f64 >= self.thresholds.gpu_temp_hot_c)
                || g.busy() && (g.throttle().is_some() || g.clock_held().is_some())
        })
    }

    fn poll_trace(
        &self,
        frame: &mut Frame,
        area: Rect,
        read: impl Fn(&Poll) -> Option<u64>,
        tone: Tone,
        scale: Option<u64>,
    ) {
        if area.is_empty() {
            return;
        }
        let history = &self.collector.inference;
        let n = self.inference_count().min(usize::from(area.width));
        let points: Vec<_> = history
            .iter()
            .skip(history.len().saturating_sub(n))
            .map(|p| {
                let value = read(p);
                RenderPoint {
                    value,
                    tone,
                    break_before: value.is_none(),
                    split: None,
                }
            })
            .collect();
        let top = scale.unwrap_or_else(|| points.iter().filter_map(|p| p.value).max().unwrap_or(1));
        self.linked_trace(frame, area, &points, top, true);
    }

    pub(crate) fn service_panel(&self, frame: &mut Frame, area: Rect) {
        self.charts.register(Chart::Service, area);
        let s = &self.collector.current;
        let latest = Poll::new(s);
        let busy = latest.waiting.is_some_and(|q| q > 0);
        let queued = latest.waiting.map_or_else(|| "—".into(), |v| v.to_string());
        let slots = s
            .llm_active_requests
            .zip(s.llm_max_concurrent)
            .filter(|_| s.llm_fresh())
            .map(|(n, total)| format!("{n}/{total} active"))
            .unwrap_or_default();
        let inner = panel(
            frame,
            area,
            "latency",
            slots,
            if busy { YELLOW } else { CYAN },
            String::new(),
        );
        if inner.height < 3 {
            return;
        }
        let millis = |v: Option<crate::domain::Percentiles>, mean: Option<f64>| {
            let fmt = |v: f64| {
                if v < 10. {
                    format!("{v:.1}")
                } else {
                    format!("{v:.0}")
                }
            };
            match v {
                Some((p, Some(hi))) => format!("p50 {} · p95 {} ms", fmt(p), fmt(hi)),
                Some((p, None)) => format!("p50 {} ms", fmt(p)),
                None => mean
                    .filter(|v| s.llm_fresh() && v.is_finite() && *v >= 0.)
                    .map_or_else(|| "—".into(), |v| format!("mean {} ms", fmt(v))),
            }
        };
        let a = inner.height.div_ceil(3);
        let b = (inner.height - a).div_ceil(2);
        let labels = [
            (
                "TTFT",
                millis(latest.ttft, s.llm_extras.mean_ttft_ms),
                Tone::Cyan,
            ),
            (
                "ITL",
                millis(latest.itl, s.llm_extras.mean_itl_ms),
                Tone::Blue,
            ),
            (
                "queue",
                format!("{queued} waiting"),
                if busy { Tone::Yellow } else { Tone::Muted },
            ),
        ];
        for (i, (name, reading, tone)) in labels.into_iter().enumerate() {
            let (y, h) = [(0, a), (a, b), (a + b, inner.height - a - b)][i];
            pair(frame, row(inner, y, 1), name, &reading, tone.color());
            if h > 1 {
                self.poll_trace(
                    frame,
                    row(inner, y + 1, h - 1),
                    |p| match i {
                        0 => p.ttft.map(|v| (v.0 * 10.).round() as u64),
                        1 => p.itl.map(|v| (v.0 * 10.).round() as u64),
                        _ => p.waiting,
                    },
                    tone,
                    None,
                );
            }
        }
    }

    pub(crate) fn inference_rail(&self, frame: &mut Frame, area: Rect) {
        let s = &self.collector.current;
        let show_service = self
            .visible_panels()
            .shown(crate::panels::Dashboard::Sessions);
        let waiting = s.llm_fresh() && s.llm_waiting_requests.is_some_and(|n| n > 0);
        let latency = if show_service {
            let reserve = 2 * (s.gpus.len() as u16 + 2).max(5);
            (if waiting { 11 } else { 8 }).min(area.height.saturating_sub(reserve).max(7))
        } else {
            0
        };
        let charts = area.height - latency;
        let share = self.charts.arrangement.get().gpu_split.unwrap_or(0.5);
        let [a, b] = crate::overview_layout::apportion(charts, [share, 1. - share], [5, 5]);
        let load = row(area, 0, a);
        let memory = row(area, a, b);
        let mut geometry = self.charts.geometry.get();
        geometry.gpu = Some([load, memory]);
        geometry.gpu_column = true;
        self.charts.geometry.set(geometry);
        self.charts.gpu_power_split.set(false);
        self.charts.register(Chart::Gpu, load);
        self.gpu_lanes(frame, load, Metric::Load);
        self.mark_if_linked(frame, load, Chart::Gpu);
        self.charts.register(Chart::GpuMemory, memory);
        self.gpu_lanes(frame, memory, Metric::Memory);
        if latency > 0 {
            self.service_panel(frame, row(area, charts, latency));
        }
    }

    pub(crate) fn inference_memory(&self, frame: &mut Frame, area: Rect, swap: &str) {
        self.charts.register(Chart::Memory, area);
        let s = &self.collector.current;
        let ram = Poll::new(s).ram;
        let vram = crate::gpu::memory_totals(&s.gpus);
        let free = s
            .gpus
            .iter()
            .filter_map(|g| Some((g.index, g.total?.saturating_sub(g.used?))))
            .min_by_key(|p| p.1);
        let footer = free.map_or_else(String::new, |(id, n)| {
            format!("least free · GPU {id} · {}", bytes(n))
        });
        let inner = panel(frame, area, "memory", swap.into(), MUTED, footer);
        if inner.height < 2 {
            return;
        }
        let label = |pair: Option<(u64, u64)>| {
            pair.map_or_else(
                || "—".into(),
                |(used, total)| crate::memory_headroom::of_total(used, total),
            )
        };
        let split = inner.height / 2;
        pair(frame, row(inner, 0, 1), "VRAM", &label(vram), BLUE);
        pair(
            frame,
            row(inner, split, 1),
            "RAM",
            &label(ram.map(|v| (v, s.total_memory))),
            s.pressure_tone.color(),
        );
        if let Some((_, total)) = vram {
            let n = self.inference_count();
            let h = &self.collector.gpu_memory_history;
            let points: Vec<_> = h
                .iter()
                .skip(h.len().saturating_sub(n))
                .map(|v| RenderPoint {
                    value: *v,
                    tone: Tone::Blue,
                    break_before: v.is_none(),
                    split: None,
                })
                .collect();
            self.linked_trace(frame, row(inner, 1, split - 1), &points, total, true);
        }
        self.poll_trace(
            frame,
            row(inner, split + 1, inner.height - split - 1),
            |p| p.ram,
            s.pressure_tone,
            Some(s.total_memory),
        );
        self.mark_if_linked(frame, area, Chart::Memory);
    }

    pub(crate) fn inference_cache(&self, frame: &mut Frame, area: Rect) {
        self.charts.register(Chart::Cache, area);
        let c = &self.collector;
        let s = &c.current;
        let used = crate::gpu_workload::occupancy(s)
            .map(|v| format!("{v}% full"))
            .or_else(|| {
                s.llm_kv_free_bytes
                    .filter(|_| s.llm_fresh())
                    .map(|n| format!("{} free", bytes(n)))
            })
            .or_else(|| {
                s.llm_kv_free_tokens
                    .filter(|_| s.llm_fresh())
                    .map(|n| format!("{n} free tok"))
            })
            .unwrap_or_else(|| "fill —".into());
        let pct = |v: Option<f64>| {
            v.filter(|v| s.llm_fresh() && (0.0..=100.0).contains(v))
                .map_or_else(|| "—".into(), |v| format!("{v:.1}%"))
        };
        let reuse = c
            .cache_history
            .back()
            .and_then(|p| p.value)
            .filter(|_| s.llm_fresh());
        let total = s.llm_prefix_hit_rate.or(s.llm_cache_efficiency);
        let mut footer = if area.width < 31 {
            format!("overall {}", pct(total))
        } else if s.llm_prefix_hit_rate.is_some() {
            format!("prefix hits {} overall", pct(total))
        } else {
            format!("reuse {} overall", pct(total))
        };
        if let Some(cache) = s.ssd_cache.filter(|_| s.llm_fresh()) {
            footer += &format!(" · {} on SSD", bytes(cache.used));
        }
        let inner = panel(frame, area, "KV cache", used, BLUE, footer);
        if inner.height < 2 {
            return;
        }
        let split = inner.height / 2;
        let n = self.inference_count();
        self.linked_trace(
            frame,
            row(inner, 0, split),
            &chart_columns(&c.gpu_kv, n),
            100,
            true,
        );
        let previous = c
            .cache_history
            .iter()
            .rev()
            .take(n)
            .find_map(|point| point.value)
            .filter(|_| s.llm_fresh());
        let label = reuse
            .or(previous)
            .map_or_else(|| "—".into(), |v| format!("{v}%"));
        let title = if reuse.is_none() && previous.is_some() {
            "last prompt reuse"
        } else {
            "prompt reuse"
        };
        pair(frame, row(inner, split, 1), title, &label, GREEN);
        let mut hits = chart_columns(&c.cache_history, n);
        for p in &mut hits {
            if p.tone != Tone::Unusual {
                p.tone = Tone::Green;
            }
        }
        self.linked_trace(
            frame,
            row(inner, split + 1, inner.height - split - 1),
            &hits,
            100,
            true,
        );
        self.mark_if_linked(frame, area, Chart::Cache);
    }

    pub(crate) fn inference_io(&self, frame: &mut Frame, area: Rect, paging: bool) {
        let chart = if paging {
            Chart::Paging
        } else {
            Chart::RuntimeDisk
        };
        self.charts.register(chart, area);
        let c = &self.collector;
        let s = &c.current;
        if paging && s.paging_unavailable {
            // The Windows collector exposes commit above RAM, not page-file
            // I/O. A changing commitment must never be drawn as a rate.
            let inner = panel(
                frame,
                area,
                "page file",
                bytes(s.swap_used),
                MUTED,
                "paging rates unavailable".into(),
            );
            if !inner.is_empty() {
                pair(
                    frame,
                    row(inner, 0, 1),
                    "commit over RAM",
                    &bytes(s.swap_used),
                    CYAN,
                );
                self.poll_trace(
                    frame,
                    row(inner, 1, inner.height - 1),
                    |p| p.swap_used,
                    Tone::Cyan,
                    Some(s.swap_total),
                );
            }
            self.mark_if_linked(frame, area, chart);
            return;
        }
        let (title, footer, names) = if paging {
            let used = if s.swap_available {
                format!("{} / {} used", bytes(s.swap_used), bytes(s.swap_total))
            } else {
                "swap unavailable".into()
            };
            ("swap activity", used, ["in", "out"])
        } else {
            let cache = s.ssd_cache.filter(|_| s.llm_fresh());
            let used = cache.map_or_else(String::new, |ssd| {
                format!("{} / {} on SSD", bytes(ssd.used), bytes(ssd.capacity))
            });
            (
                if cache.is_some() {
                    "SSD I/O"
                } else {
                    "runtime disk"
                },
                used,
                ["read", "write"],
            )
        };
        let values = |p: &Poll| {
            if paging {
                [p.swap_in, p.swap_out]
            } else {
                [p.read, p.write]
            }
        };
        let high = c
            .inference
            .iter()
            .rev()
            .take(self.inference_count())
            .flat_map(values)
            .flatten()
            .max();
        let peak = high.map_or_else(|| "—".into(), |v| format!("peak {}", rate(v)));
        let inner = panel(frame, area, title, peak, MUTED, footer);
        if inner.height < 2 {
            return;
        }
        let split = inner.height / 2;
        let latest = values(&Poll::new(s));
        for (i, y, h, tone) in [
            (0, 0, split, Tone::Cyan),
            (1, split, inner.height - split, Tone::Blue),
        ] {
            pair(
                frame,
                row(inner, y, 1),
                names[i],
                &latest[i].map_or_else(|| "—".into(), rate),
                tone.color(),
            );
            self.poll_trace(
                frame,
                row(inner, y + 1, h - 1),
                |p| values(p)[i],
                tone,
                high,
            );
        }
        self.mark_if_linked(frame, area, chart);
    }

    pub(crate) fn inference_rate(
        &self,
        frame: &mut Frame,
        area: Rect,
        name: &str,
        history: &VecDeque<ChartPoint>,
        metric: ChartMetric,
    ) {
        let s = &self.collector.current;
        let n = self.inference_count();
        let mut points = chart_columns(history, n);
        let generation = metric == ChartMetric::Generation;
        let mut current = self.chart_reading(area, history, metric);
        if !generation && history.back().and_then(|p| p.value) == Some(0) {
            if let Some(ago) = points
                .iter()
                .rev()
                .position(|p| p.value.is_some_and(|v| v > 0))
            {
                let v = points[n - 1 - ago].value.unwrap_or_default();
                current = format!(
                    "idle · last {} tok/s ({})",
                    chart_axis_label(metric, v),
                    self.age_label(ago)
                );
            }
        }
        if generation {
            if let Some(v) = Poll::new(s)
                .per_request
                .filter(|_| crate::ui::generating_requests(s) > 1)
            {
                let text = format!("{current} · {v:.1}/req");
                if text.len() + name.len() + 7 <= area.width as usize {
                    current = text;
                }
            }
        }
        let insight = &s.correlation;
        let guide = insight
            .usual_speed
            .filter(|_| insight.concerns(metric))
            .map(|p| p.0)
            .or_else(|| {
                insight
                    .episode
                    .filter(|_| insight.concerns(metric))
                    .map(|e| e.reference)
            })
            .filter(|v| v.is_finite() && *v > 0.);
        let high = chart_scale(history, metric, n).1.max(guide.map_or(0, |v| {
            crate::chart_scale::ceiling((v * 10.).round() as u64, 10)
        }));
        let series = if generation { Tone::Cyan } else { Tone::Blue };
        let footer = stats(&points).map_or_else(String::new, |[min, avg, p95, max]| {
            let f = |n: f64| chart_axis_label(metric, n.round() as u64);
            format!(
                "min {} · avg {} · p95 {} · max {}",
                f(min),
                f(avg),
                f(p95),
                f(max)
            )
        });
        let slow = points.iter().any(|p| p.tone == Tone::Unusual);
        let inner = panel(
            frame,
            area,
            name,
            current,
            if slow && points.last().is_some_and(|p| p.tone == Tone::Unusual) {
                UNUSUAL
            } else {
                series.color()
            },
            footer,
        );
        if inner.width < 12 || inner.height < 2 {
            return;
        }
        let legend = match (guide, slow) {
            (Some(v), true) => Some(format!("┄ usual {v:.1} tok/s · slowdown")),
            (Some(v), false) => Some(format!("┄ usual {v:.1} tok/s")),
            (None, true) => Some("slowdown".to_string()),
            _ => None,
        };
        let mut inner = inner;
        if let Some(text) = legend.filter(|_| inner.height >= 5) {
            write(
                frame,
                row(inner, 0, 1),
                &text,
                if slow { UNUSUAL } else { MUTED },
            );
            inner = row(inner, 1, inner.height - 1);
        }
        let axis = u16::from(inner.height >= 4);
        let plot = Rect::new(inner.x + 6, inner.y, inner.width - 6, inner.height - axis);
        if axis > 0 {
            self.time_axis(
                frame,
                row(
                    Rect::new(plot.x, plot.y, plot.width, inner.height),
                    plot.height,
                    1,
                ),
                n,
            );
        }
        write(
            frame,
            Rect::new(inner.x, inner.y, 6, 1),
            &chart_axis_label(metric, high),
            MUTED,
        );
        write(frame, Rect::new(inner.x, plot.bottom() - 1, 6, 1), "0", DIM);
        for p in &mut points {
            if p.tone != Tone::Unusual {
                p.tone = series;
            }
        }
        if let Some(v) = guide {
            let y = plot.bottom()
                - 1
                - ((v * 10. / high.max(1) as f64).min(1.) * f64::from(plot.height - 1)).round()
                    as u16;
            write(
                frame,
                Rect::new(plot.x, y, plot.width, 1),
                &"┄".repeat(plot.width.into()),
                MUTED,
            );
            if y > inner.y && y < plot.bottom() - 1 {
                write(
                    frame,
                    Rect::new(inner.x, y, 6, 1),
                    &chart_axis_label(metric, (v * 10.) as u64),
                    MUTED,
                );
            }
        }
        self.linked_trace(frame, plot, &points, high, true);
        if points.iter().all(|p| p.value.is_none()) {
            write(
                frame,
                row(plot, plot.height / 2, 1),
                "No live samples",
                MUTED,
            );
        }
    }
}

impl App {
    pub(crate) fn inference_resources(&self, frame: &mut Frame, area: Rect, service_visible: bool) {
        let s = &self.collector.current;
        let recent = self.inference_count();
        let selected = self.collector.inference.iter().rev().nth(self.offset());
        let paging = s.memory_tight()
            || (s.paging_unavailable && s.swap_available && s.swap_used > 0)
            || (s.swap_in > 0 || s.swap_out > 0) && s.paging_measured()
            || self.offset() > 0
                && selected.is_some_and(|p| {
                    [p.swap_in, p.swap_out, p.swap_used]
                        .into_iter()
                        .flatten()
                        .any(|n| n > 0)
                })
            || self
                .collector
                .swap_history
                .iter()
                .rev()
                .take(recent.min(6))
                .any(|p| p.value.is_some_and(|n| n > 0));
        let io = self
            .collector
            .inference
            .iter()
            .rev()
            .take(recent)
            .any(|p| p.read.is_some_and(|n| n > 0) || p.write.is_some_and(|n| n > 0));
        let [a, b, c] = self.grid(area);
        let swap = if s.paging_unavailable && s.swap_available && s.swap_used > 0 {
            format!("commit +{}", bytes(s.swap_used))
        } else if s.swap_available && s.swap_used > 0 {
            format!("swap {}", bytes(s.swap_used))
        } else if !s.paging_measured() {
            "swap —".into()
        } else if s.swap_in > 0 || s.swap_out > 0 {
            "swap active".into()
        } else {
            "swap idle".into()
        };
        self.inference_memory(frame, a, &swap);
        self.charts.disk_split.set(false);
        if paging || io {
            self.inference_cache(frame, b);
            self.inference_io(frame, c, paging);
        } else if !service_visible
            && self
                .visible_panels()
                .shown(crate::panels::Dashboard::Sessions)
        {
            self.inference_cache(frame, b);
            self.service_panel(frame, c);
        } else {
            self.inference_cache(frame, b.union(c));
        }
    }
}
