// SPDX-License-Identifier: MIT
//! Extra readings for the shared inference time axis. Never combine server
//! percentiles into a new percentile or infer request speed from queue depth.
use crate::{
    app::App,
    chart_navigation::Chart,
    domain::{Percentiles, Sample},
    gpu::Device,
};

#[derive(Clone, Copy, Default)]
pub(crate) struct Poll {
    pub stamp: Option<u64>,
    pub new_runtime: bool,
    pub tight: bool,
    pub ttft: Option<Percentiles>,
    pub itl: Option<Percentiles>,
    // Means are a different statistic. Never use one in a p50 comparison.
    pub mean_ttft: Option<f64>,
    pub mean_itl: Option<f64>,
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
            new_runtime: false,
            tight: s.memory_tight(),
            ttft: pair(latency.first_token),
            itl: pair(latency.inter_token),
            mean_ttft: s.llm_extras.mean_ttft_ms.filter(|v| fresh && valid(*v)),
            mean_itl: s.llm_extras.mean_itl_ms.filter(|v| fresh && valid(*v)),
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

impl App {
    /// Relative change of the latest reported p50 against the preceding
    /// polls. Never merge percentile buckets across servers or models.
    pub(crate) fn latency_delta(&self, read: impl Fn(&Poll) -> Option<Percentiles>) -> Option<f64> {
        let mut polls = self.collector.inference.iter().rev();
        let last = polls.next()?;
        let current = read(last)?.0;
        if last.new_runtime || !self.collector.current.llm_fresh() {
            return None;
        }
        let mut values = Vec::new();
        for poll in polls.take(30) {
            let Some((v, _)) = read(poll) else {
                break;
            };
            values.push(v);
            if poll.new_runtime {
                break;
            }
        }
        let n = values.len();
        if n < 5 {
            return None;
        }
        values.sort_by(f64::total_cmp);
        let mid = values[(n - 1) / 2] / 2. + values[n / 2] / 2.;
        let delta = (current / mid - 1.) * 100.;
        (mid > 0. && delta.is_finite()).then_some(delta)
    }

    pub(crate) fn inference_active(&self) -> bool {
        let sample = &self.collector.current;
        !sample.no_runtime()
            && (sample.apple_gpu()
                || (!sample.gpus.is_empty() && sample.gpus.iter().all(|g| !g.unified)))
    }
    pub(crate) fn inference_cursor_enabled(&self) -> bool {
        self.inference_active()
            && !self.collector.inference.is_empty()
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
    pub(crate) fn history_span(&self, back: usize) -> String {
        let polls = &self.collector.inference;
        let ms = polls
            .back()
            .and_then(|p| p.stamp)
            .and_then(|now| now.checked_sub(polls.iter().rev().nth(back)?.stamp?));
        let ms =
            ms.unwrap_or_else(|| (back as u64).saturating_mul(self.interval.as_millis() as u64));
        let secs = ms.saturating_add(500) / 1000;
        if secs == 0 {
            format!("{ms}ms")
        } else if secs >= 60 {
            format!("{}m{:02}s", secs / 60, secs % 60)
        } else {
            format!("{secs}s")
        }
    }
    pub(crate) fn age_label(&self, back: usize) -> String {
        if back == 0 {
            "now".into()
        } else {
            format!("−{}", self.history_span(back))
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
        let ms = |x: Option<Percentiles>, mean: Option<f64>| match (x, mean) {
            (Some((v, _)), _) => format!("{v:.1} ms"),
            (None, Some(v)) => format!("mean {v:.1} ms"),
            _ => "—".into(),
        };
        let queue = poll.waiting.map_or_else(|| "—".into(), |v| v.to_string());
        let disk = point(&c.disk_history).map_or_else(|| "—".into(), crate::formatting::rate);
        let swap = match (poll.swap_in, poll.swap_out, poll.swap_used) {
            (Some(n), _, _) if n > 0 => format!(" · swap in {}", crate::formatting::rate(n)),
            (_, Some(n), _) if n > 0 => format!(" · swap out {}", crate::formatting::rate(n)),
            (_, _, Some(n)) if n > 0 => format!(" · swap {}", crate::formatting::bytes(n)),
            _ => String::new(),
        };
        format!(" {} · gen {} · prefill {} tok/s{swap} · GPU {} · KV {} · reuse {} · queue {queue} · TTFT {} · ITL {} · I/O {disk}",
            self.age_label(i),speed(point(&c.generation_history)),speed(point(&c.prefill_history)),pct(point(&c.gpu_history)),pct(point(&c.gpu_kv)),pct(point(&c.cache_history)),ms(poll.ttft, poll.mean_ttft),ms(poll.itl, poll.mean_itl))
    }
}

#[cfg(test)]
#[path = "tests/inference.rs"]
mod tests;
