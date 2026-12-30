// SPDX-License-Identifier: MIT
//! Inference Overview. All time plots read from one bounded window.
//! Request bars in the centre retain their ordinal, per-request axis.
use crate::{
    app::App,
    chart_navigation::Chart,
    chart_render::{chart_columns, plot::Series, RenderPoint},
    domain::Tone,
    formatting::{bytes, rate},
    inference::Poll,
    theme::{draw_canvas_panel, heading_span, BLUE, CYAN, GREEN, MUTED, YELLOW},
};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::Line,
    Frame,
};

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
    let room = usize::from(
        area.width
            .saturating_sub(if crate::theme::has_panel_border(area) {
                7
            } else {
                3
            }),
    );
    let mut heading = heading_span(title);
    let label = crate::ui::whole_fields(&reading, room.saturating_sub(title.len()));
    // Lose a decorative glyph before losing the unit of a measurement.
    let width = Line::from(label.as_str()).width();
    if heading.width() + width > room {
        heading.content = title.into();
    }
    let show_label = heading.width() + width <= room;
    draw_canvas_panel(
        frame,
        area,
        Line::from(heading),
        show_label.then(|| Line::styled(label, Style::default().fg(tone))),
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
        series: Series,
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
        self.chart_engine().draw(frame, area, &points, top, series);
    }

    pub(crate) fn show_latency_above_sensors(&self, area: Rect) -> bool {
        area.height >= 20
            && !self.sensor_priority()
            && self
                .visible_panels()
                .shown(crate::panels::Dashboard::Sessions)
            && self.has_latency_readings()
    }

    pub(crate) fn has_latency_readings(&self) -> bool {
        let s = &self.collector.current;
        !s.no_runtime()
            && (s.llm_latency.is_some()
                || s.llm_extras.mean_ttft_ms.is_some()
                || s.llm_extras.mean_itl_ms.is_some()
                || self
                    .collector
                    .inference
                    .iter()
                    .rev()
                    .take(self.inference_count())
                    .any(|p| {
                        p.ttft.is_some()
                            || p.itl.is_some()
                            || p.mean_ttft.is_some()
                            || p.mean_itl.is_some()
                    }))
    }

    // Servers may repeat the same summary for many polls between requests.
    // Keep the time axis, but distinguish a held median from new activity.
    fn latency_trace(
        &self,
        frame: &mut Frame,
        area: Rect,
        tone: Tone,
        first_token: bool,
        mean: bool,
    ) {
        let n = self.inference_count().min(usize::from(area.width));
        let mut same_runtime = true;
        let mut points: Vec<_> = self
            .collector
            .inference
            .iter()
            .rev()
            .take(n)
            .map(|p| {
                let (percentiles, average) = if first_token {
                    (p.ttft, p.mean_ttft)
                } else {
                    (p.itl, p.mean_itl)
                };
                let ms = if mean {
                    average
                } else {
                    percentiles.map(|(v, _)| v)
                };
                let value = ms
                    .filter(|_| same_runtime)
                    .map(|v| (v * 10.).round() as u64);
                same_runtime &= !p.new_runtime;
                RenderPoint {
                    value,
                    tone,
                    break_before: value.is_none(),
                    split: None,
                }
            })
            .collect();
        let steady = points.len() > 1
            && points[0].value.is_some()
            && points.iter().all(|p| p.value == points[0].value);
        points.reverse();
        self.chart_engine().draw_trend(frame, area, &mut points);
        if steady && self.offset() == 0 {
            let kind = if mean { "mean" } else { "p50" };
            let label = format!(" {kind} steady · {} ", self.history_span(points.len() - 1));
            if label.chars().count() + 4 <= usize::from(area.width) {
                write(
                    frame,
                    Rect::new(area.x + 2, area.bottom() - 1, area.width - 2, 1),
                    &label,
                    MUTED,
                );
            }
        }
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
        let deltas = [
            self.latency_delta(|p| p.ttft),
            self.latency_delta(|p| p.itl),
        ];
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
                None => mean.map_or_else(|| "—".into(), |v| format!("mean {} ms", fmt(v))),
            }
        };
        let mut labels = [
            ("TTFT", millis(latest.ttft, latest.mean_ttft), Tone::Cyan),
            ("ITL", millis(latest.itl, latest.mean_itl), Tone::Blue),
            (
                "queue",
                format!("{queued} waiting"),
                if busy { Tone::Yellow } else { Tone::Muted },
            ),
        ];
        // Keep the units and both percentile names on narrow rails.
        let room = usize::from(area.width.saturating_sub(2));
        let mut changes = [None, None];
        for (i, (name, reading, _)) in labels.iter_mut().take(2).enumerate() {
            let Some(delta) = deltas[i] else { continue };
            if delta.abs() < 0.5 {
                continue;
            }
            let change = format!("{delta:+.0}%");
            let fixed = name.len() + change.len() + 2;
            if fixed + reading.chars().count() > room {
                *reading = reading.replace(" · ", " ").replace(" ms", "ms");
            }
            if fixed + reading.chars().count() <= room {
                changes[i] = Some((delta, change));
            }
        }
        let has_baseline = changes.iter().any(Option::is_some);
        let simulated = crate::simulation::PREVIEW
            .get()
            .is_some_and(|p| !p.recorded());
        let footer = if has_baseline {
            "p50 vs recent median"
        } else {
            ""
        };
        let footer = if simulated && (footer.is_empty() || room >= 36) {
            if has_baseline {
                "p50 vs recent median · simulated"
            } else {
                "simulated"
            }
        } else {
            footer
        };
        let inner = panel(
            frame,
            area,
            "latency",
            slots,
            if busy { YELLOW } else { CYAN },
            footer.into(),
        );
        if inner.height < 3 {
            return;
        }
        let a = inner.height.div_ceil(3);
        let b = (inner.height - a).div_ceil(2);
        for (i, (name, reading, tone)) in labels.into_iter().enumerate() {
            let (y, h) = [(0, a), (a, b), (a + b, inner.height - a - b)][i];
            let mut label = row(inner, y, 1);
            if let Some((delta, change)) = changes.get(i).and_then(Option::as_ref) {
                let w = change.len() as u16;
                write(
                    frame,
                    Rect::new(label.right() - w, label.y, w, 1),
                    change,
                    if *delta >= 20. {
                        YELLOW
                    } else if *delta <= -20. {
                        GREEN
                    } else {
                        MUTED
                    },
                );
                label.width -= w + 1;
            }
            let expanded = match i {
                0 => "TTFT · first token",
                1 => "ITL · token gap",
                _ => name,
            };
            let caption =
                if expanded.chars().count() + reading.chars().count() < usize::from(label.width) {
                    expanded
                } else {
                    name
                };
            pair(frame, label, caption, &reading, tone.color());
            if h > 1 {
                let plot = row(inner, y + 1, h - 1);
                match i {
                    0 => self.latency_trace(
                        frame,
                        plot,
                        tone,
                        true,
                        latest.ttft.is_none() && latest.mean_ttft.is_some(),
                    ),
                    1 => self.latency_trace(
                        frame,
                        plot,
                        tone,
                        false,
                        latest.itl.is_none() && latest.mean_itl.is_some(),
                    ),
                    _ => self.poll_trace(frame, plot, |p| p.waiting, tone, None, Series::Activity),
                }
            }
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
        // Capacity is easier to compare as a meter. Scrubbing restores
        // the historical curves and the time-aligned cursor.
        if self.offset() == 0 && inner.height >= 4 {
            use crate::chart_render::meter::{capacity, partition};
            if let Some((used, total)) = vram.filter(|(u, t)| *t > 0 && u <= t) {
                let attributed = s.runtime_vram().filter(|v| *v <= used);
                let model = attributed.unwrap_or(used);
                let [llm, other, _] = partition(
                    [model, used - model, total - used],
                    inner.width.into(),
                    total,
                );
                capacity(
                    frame,
                    row(inner, 1, 1),
                    [(llm, BLUE), (other, crate::theme::OTHER_WIRED)],
                );
                if split >= 3 {
                    let detail = attributed.map_or_else(
                        || "per-process VRAM unavailable".into(),
                        |n| format!("LLM {} · other {}", bytes(n), bytes(used - n)),
                    );
                    write(frame, row(inner, 2, 1), &detail, MUTED);
                }
            }
            let track = row(inner, split + 1, 1);
            if let Some([wired, app, comp, _, _]) = crate::memory_composition::segments(s) {
                let cells = partition(
                    [wired, app, comp, s.total_memory - wired - app - comp],
                    inner.width.into(),
                    s.total_memory,
                );
                capacity(
                    frame,
                    track,
                    cells.into_iter().zip([
                        crate::theme::OTHER_WIRED,
                        CYAN,
                        crate::theme::COMPRESSED,
                    ]),
                );
            } else if let Some(n) = ram.filter(|n| s.total_memory > 0 && *n <= s.total_memory) {
                let [used, _] =
                    partition([n, s.total_memory - n], inner.width.into(), s.total_memory);
                capacity(frame, track, [(used, s.pressure_tone.color())]);
            }
            if inner.height - split >= 3 {
                if let Some(n) = ram.filter(|n| *n <= s.total_memory) {
                    let info = format!("{} headroom", bytes(s.total_memory - n));
                    pair(frame, row(inner, split + 2, 1), "Host RAM", &info, MUTED);
                }
            }
            self.mark_if_linked(frame, area, Chart::Memory);
            return;
        }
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
            self.chart_engine().draw(
                frame,
                row(inner, 1, split - 1),
                &points,
                total,
                Series::Level,
            );
        }
        self.poll_trace(
            frame,
            row(inner, split + 1, inner.height - split - 1),
            |p| p.ram,
            s.pressure_tone,
            Some(s.total_memory),
            Series::Metric(crate::domain::ChartMetric::Memory),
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
        let evictions = if !s.llm_fresh() {
            None
        } else if let Some(tokens) = s.llm_extras.kv_evicted_tokens_delta {
            Some(format!(
                "evicted {} tok",
                crate::formatting::count(Some(tokens))
            ))
        } else {
            s.ssd_cache.map(|cache| {
                format!(
                    "SSD evictions {} total",
                    crate::formatting::count(Some(cache.evictions))
                )
            })
        };
        let eviction_row = area.height >= 7 && self.offset() == 0;
        if let Some(value) = evictions.as_ref().filter(|_| !eviction_row) {
            footer = format!("{value} · {footer}");
        }
        let inner = panel(frame, area, "KV cache", used, BLUE, footer);
        if inner.height < 2 {
            return;
        }
        let mut inner = inner;
        if eviction_row {
            inner.height -= 1;
            let changed =
                s.llm_extras.kv_evicted_tokens_delta.unwrap_or(0) > 0 || s.disk.evictions > 0;
            write(
                frame,
                row(inner, inner.height, 1),
                evictions.as_deref().unwrap_or("evictions —"),
                if changed { YELLOW } else { MUTED },
            );
        }
        let split = inner.height / 2;
        let n = self.inference_count();
        self.chart_engine().draw(
            frame,
            row(inner, 0, split),
            &chart_columns(&c.gpu_kv, n),
            100,
            Series::Level,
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
        self.chart_engine().draw(
            frame,
            row(inner, split + 1, inner.height - split - 1),
            &hits,
            100,
            Series::Share,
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
                    Series::Level,
                );
            }
            self.mark_if_linked(frame, area, chart);
            return;
        }
        let (title, footer, names) = if paging {
            let used = if s.swap_available && area.width < 32 {
                format!("{} used", bytes(s.swap_used))
            } else if s.swap_available {
                format!("{} / {} used", bytes(s.swap_used), bytes(s.swap_total))
            } else {
                "swap unavailable".into()
            };
            let used = if self.shows_compression() && area.width >= 44 {
                format!("{} · compression {}", bytes(s.swap_used), rate(s.compress))
            } else {
                used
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
                Series::Activity,
            );
        }
        self.mark_if_linked(frame, area, chart);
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
        if s.apple_gpu() {
            self.render_indicator_chart(
                frame,
                a,
                "memory",
                &self.collector.load_history,
                crate::domain::ChartMetric::Memory,
            );
        } else {
            self.inference_memory(frame, a, &swap);
        }
        self.charts.disk_split.set(false);
        self.charts.compression_split.set(false);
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
