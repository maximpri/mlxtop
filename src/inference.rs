// SPDX-License-Identifier: MIT
//! Extra readings for the shared multi-GPU time axis. Never combine server
//! percentiles into a new percentile or infer request speed from queue depth.
use crate::{
    app::App,
    chart_navigation::Chart,
    chart_render::RenderPoint,
    domain::{Percentiles, Sample, Tone},
    gpu::Device,
    theme::{CYAN, MUTED, PANEL_RAISED, SELECTED_ROW},
};
use ratatui::{layout::Rect, style::Style, Frame};

#[derive(Clone, Copy, Default)]
pub(crate) struct Poll {
    pub stamp: Option<u64>,
    pub ttft: Option<Percentiles>,
    pub itl: Option<Percentiles>,
    pub waiting: Option<u64>,
    pub read: Option<u64>,
    pub write: Option<u64>,
    pub ram: Option<u64>,
    pub swap_used: Option<u64>,
    pub swap_in: Option<u64>,
    pub swap_out: Option<u64>,
    pub per_request: Option<f64>,
}

impl Poll {
    pub fn new(s: &Sample) -> Self {
        let fresh = s.llm_fresh();
        let valid = |x: f64| x.is_finite() && x >= 0.;
        let pair = |value: Option<Percentiles>| {
            value
                .filter(|(p, _)| fresh && valid(*p))
                .map(|(p, hi)| (p, hi.filter(|v| valid(*v) && *v >= p)))
        };
        let latency = s.llm_latency.unwrap_or_default();
        let mut n = 0;
        let mut sum = 0.;
        let complete = s
            .llm_active_requests
            .is_none_or(|active| active == s.request_roster().running as u64)
            && s.llm_requests
                .iter()
                .filter(|r| !r.completed && !r.queued && r.prefilled.is_none())
                .all(|r| {
                    if let Some(v) = r.output_tps.filter(|v| valid(*v)) {
                        n += 1;
                        sum += v;
                        true
                    } else {
                        false
                    }
                });
        Self {
            stamp: s.ts,
            ttft: pair(latency.first_token),
            itl: pair(latency.inter_token),
            waiting: s.llm_waiting_requests.filter(|_| fresh),
            read: s.disk.read,
            write: s.disk.write,
            swap_used: s.swap_available.then_some(s.swap_used),
            swap_in: s.paging_measured().then_some(s.swap_in),
            swap_out: s.paging_measured().then_some(s.swap_out),
            ram: crate::memory_composition::segments(s)
                .map(|[wired, app, compressed, ..]| wired + app + compressed)
                .or(s.resident_memory),
            per_request: (fresh && complete && n > 0 && sum.is_finite())
                .then(|| sum / f64::from(n)),
        }
    }
}

pub(crate) fn balance(cards: &[Device]) -> Option<String> {
    let low = cards
        .iter()
        .filter(|g| g.utilization.is_some())
        .min_by_key(|g| g.utilization)?;
    let high = cards.iter().max_by_key(|g| g.utilization)?;
    let spread = high.utilization?.saturating_sub(low.utilization?);
    if spread < 20 || high.utilization? < 60 {
        return None;
    }
    let mut text = format!(
        "GPU {} {}% vs GPU {} {}% · {spread} pp spread",
        high.index, high.utilization?, low.index, low.utilization?
    );
    if let Some(reason) = low.throttle().filter(|_| low.busy()) {
        text += &format!(" · GPU {} reports {}", low.index, reason.label());
    } else if crate::simulation::limits(cards).is_some() {
        let min = cards
            .iter()
            .filter_map(crate::simulation::simulated)
            .map(|p| p.bandwidth)
            .min()?;
        if crate::simulation::simulated(low)?.bandwidth > min {
            text += &format!(" · equal shards wait for the {min} GB/s cards");
        } else {
            text += " · simulated work phases differ";
        }
    } else {
        text += " · check shard placement and synchronization";
    }
    Some(text)
}

// Nearest rank over individual polls, including reported zeroes but never gaps.
pub(crate) fn stats(points: &[RenderPoint]) -> Option<[f64; 4]> {
    let mut rates: Vec<_> = points.iter().filter_map(|p| p.value).collect();
    rates.sort_unstable();
    let n = rates.len();
    let min = *rates.first()?;
    let sum = rates.iter().map(|v| *v as f64).sum::<f64>();
    Some([
        min as f64,
        sum / n as f64,
        rates[(95 * n).div_ceil(100) - 1] as f64,
        rates[n - 1] as f64,
    ])
}

impl App {
    pub(crate) fn inference_active(&self) -> bool {
        self.multi_gpu()
            && !self.collector.current.no_runtime()
            && self.collector.current.gpus.iter().all(|g| !g.unified)
    }
    pub(crate) fn inference_cursor_enabled(&self) -> bool {
        self.inference_active()
            && !self.compact.get()
            && (!self.charts.expanded || (self.charts.focused == Chart::Gpu && !self.gpu_sensors))
    }
    pub(crate) fn inference_count(&self) -> usize {
        self.charts
            .visible_samples(Chart::Gpu, usize::MAX)
            .min(self.collector.inference.len())
            .max(1)
    }
    pub(crate) fn step_inference(&mut self, back: bool) {
        let max = self.inference_count() - 1;
        let old = self.charts.cursor.get().min(max);
        let next = if back {
            (old + 1).min(max)
        } else {
            old.saturating_sub(1)
        };
        if next > 0 && !self.paused {
            self.paused = true;
            self.sampler
                .send(crate::sampler::SamplerCommand::SetPaused(true));
        }
        self.charts.cursor.set(next);
    }
    pub(crate) fn offset(&self) -> usize {
        if self.paused && self.inference_cursor_enabled() {
            self.charts.cursor.get().min(self.inference_count() - 1)
        } else {
            0
        }
    }
    pub(crate) fn age_label(&self, back: usize) -> String {
        let polls = &self.collector.inference;
        let ms = polls
            .back()
            .and_then(|p| p.stamp)
            .and_then(|now| now.checked_sub(polls.iter().rev().nth(back)?.stamp?));
        let secs = ms.map_or_else(
            || (back as u64).saturating_mul(self.interval.as_secs()),
            |v| v.saturating_add(500) / 1000,
        );
        if back == 0 {
            "now".into()
        } else if secs >= 60 {
            format!("−{}m{:02}s", secs / 60, secs % 60)
        } else {
            format!("−{secs}s")
        }
    }
    pub(crate) fn cursor_line(&self) -> String {
        let i = self.offset();
        let c = &self.collector;
        let point = |history: &std::collections::VecDeque<crate::domain::ChartPoint>| {
            history.iter().rev().nth(i).and_then(|p| p.value)
        };
        let speed =
            |v: Option<u64>| v.map_or_else(|| "—".into(), |v| format!("{:.1}", v as f64 / 10.));
        let pct = |v: Option<u64>| v.map_or_else(|| "—".into(), |v| format!("{v}%"));
        let poll = c.inference.iter().rev().nth(i).copied().unwrap_or_default();
        let ms =
            |x: Option<Percentiles>| x.map_or_else(|| "—".into(), |(v, _)| format!("{v:.1} ms"));
        let queue = poll.waiting.map_or_else(|| "—".into(), |v| v.to_string());
        let disk = point(&c.disk_history).map_or_else(|| "—".into(), crate::formatting::rate);
        let swap = match (poll.swap_in, poll.swap_out, poll.swap_used) {
            (Some(n), _, _) if n > 0 => format!(" · swap in {}", crate::formatting::rate(n)),
            (_, Some(n), _) if n > 0 => format!(" · swap out {}", crate::formatting::rate(n)),
            (_, _, Some(n)) if n > 0 => format!(" · swap {}", crate::formatting::bytes(n)),
            _ => String::new(),
        };
        format!(" {} · gen {} · prefill {} tok/s{swap} · GPU {} · KV {} · reuse {} · queue {queue} · TTFT {} · ITL {} · I/O {disk}",
            self.age_label(i),speed(point(&c.generation_history)),speed(point(&c.prefill_history)),pct(point(&c.gpu_history)),pct(point(&c.gpu_kv)),pct(point(&c.cache_history)),ms(poll.ttft),ms(poll.itl))
    }

    // Every plot uses the same sample buckets, even when widths differ.
    pub(crate) fn linked_trace(
        &self,
        frame: &mut Frame,
        plot: Rect,
        points: &[RenderPoint],
        high: u64,
        fill: bool,
    ) {
        if plot.is_empty() || points.is_empty() {
            return;
        }
        let high = high.max(1);
        let count = points.len();
        let width = usize::from(plot.width);
        let offset = self.offset();
        let selected =
            (offset > 0 && offset < count).then(|| ((count - 1 - offset) * width).div_ceil(count));
        // Very short lanes use eight levels per cell. Full panels keep
        // the connected Braille trace with a shaded area underneath.
        if plot.height > 2 {
            crate::gpu_plot::trace(frame, plot, points, high, None);
        }
        let b = frame.buffer_mut();
        for x in 0..width {
            let point = points[x * count / width];
            let height = point.value.map_or(0, |v| {
                (u128::from(v.min(high)) * u128::from(plot.height) / u128::from(high)) as u16
            });
            if plot.height <= 2 {
                if let Some(v) = point.value {
                    let eighths = (u128::from(v.min(high)) * u128::from(plot.height) * 8)
                        .div_ceil(u128::from(high)) as u16;
                    if eighths == 0 {
                        b[(plot.x + x as u16, plot.bottom() - 1)]
                            .set_symbol("─")
                            .set_fg(crate::theme::DIM);
                    }
                    for y in 0..eighths.div_ceil(8) {
                        let level = usize::from((eighths - y * 8).min(8));
                        b[(plot.x + x as u16, plot.bottom() - 1 - y)]
                            .set_char([' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][level])
                            .set_fg(point.tone.color());
                    }
                }
            }
            for y in 0..plot.height {
                let cell = &mut b[(plot.x + x as u16, plot.bottom() - 1 - y)];
                if Some(x) == selected {
                    cell.set_bg(CYAN).set_fg(crate::theme::PANEL);
                } else if point.value.is_some() && point.tone == Tone::Unusual {
                    cell.set_bg(SELECTED_ROW);
                } else if fill && y < height {
                    cell.set_bg(PANEL_RAISED);
                }
            }
        }
    }
    pub(crate) fn time_axis(&self, frame: &mut Frame, row: Rect, count: usize) {
        if row.width < 13 || row.height == 0 || count < 2 {
            return;
        }
        let b = frame.buffer_mut();
        let style = Style::default().fg(MUTED);
        let label = self.age_label(count - 1);
        b.set_stringn(row.x, row.y, label, 10, style);
        if row.width >= 29 {
            let mid = (count - 1) / 2;
            let t = self.age_label(mid);
            b.set_stringn(
                row.x + (row.width - t.chars().count() as u16) / 2,
                row.y,
                t,
                10,
                style,
            );
        }
        b.set_string(row.right() - 3, row.y, "now", style);
    }
}

#[cfg(test)]
#[path = "tests/inference.rs"]
mod tests;
