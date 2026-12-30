// SPDX-License-Identifier: MIT
//! What each Overview panel says beside its plot: the reading in its title,
//! the line on its bottom edge, and the rows some panels draw above the
//! plot (memory headroom, the KV cache's bars, compression's ratio, swap).
//! The plot itself is drawn by `render_indicator_chart` in `ui.rs`.
use crate::app::App;
use crate::cache_impact;
use crate::chart_navigation::Chart;
use crate::chart_render::chart_inactive_rate_label;
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::formatting::*;
use crate::swap_usage;
use crate::theme::*;
use crate::ui::*;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::collections::VecDeque;

impl App {
    /// The reading in a panel's title: what its newest sample says.
    /// The latest sample's answer speed of each request writing (`#8 56 · #9 57`),
    /// while two or more requests write and the runtime gives every answer's own
    /// speed; otherwise nothing rather than a guess.
    pub(crate) fn conversation_speeds(&self) -> Option<String> {
        let speeds = self.lane_speeds(ChartMetric::Generation);
        let latest = speeds.back()?;
        if latest.len() < 2 || latest.len() < generating_requests(&self.collector.current) {
            return None;
        }
        let mut items: Vec<(String, u64)> = latest
            .iter()
            .map(|(key, speed)| (self.generation_lane_name(key).0, *speed))
            .collect();
        items.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
        Some(
            items
                .iter()
                .map(|(name, speed)| format!("{name} {:.0}", *speed as f64 / 10.0))
                .collect::<Vec<_>>()
                .join(" · "),
        )
    }

    pub(crate) fn chart_reading(
        &self,
        area: Rect,
        history: &VecDeque<ChartPoint>,
        metric: ChartMetric,
    ) -> String {
        let sample = &self.collector.current;
        let current = history.back().and_then(|point| point.value);
        match metric {
            // Keep older bars in view without attributing the previous
            // prompt's speed to a new reader awaiting its first sample.
            ChartMetric::Prefill
                if current.is_none()
                    && sample.llm_fresh()
                    && sample.request_roster().prefilling > 0 =>
            {
                "measuring".into()
            }
            ChartMetric::Generation
                if current == Some(0)
                    && sample.llm_fresh()
                    && sample.request_roster().generating == 0 =>
            {
                match sample.llm_status.as_str() {
                    "prefilling" => "prefill active".into(),
                    "idle" | "last result" => "idle".into(),
                    "waiting" => "waiting".into(),
                    _ => "0.0 tok/s".into(),
                }
            }
            ChartMetric::Prefill if current == Some(0) && sample.llm_prefill_tps_live => {
                match sample.llm_status.as_str() {
                    "generating" => "decoding".into(),
                    "idle" | "last result" => "idle".into(),
                    "waiting" => "waiting".into(),
                    _ if sample.llm_fresh() && sample.request_roster().prefilling == 0 => {
                        "idle".into()
                    }
                    _ => "0.0 tok/s".into(),
                }
            }
            // Drop qualifiers before units: a bare number is never the reading.
            ChartMetric::Generation | ChartMetric::Prefill => current
                .map(|value| {
                    let rate = format!("{:.1} tok/s", value as f64 / 10.0);
                    if metric == ChartMetric::Prefill && sample.llm_fresh() {
                        let roster = sample.request_roster();
                        let readers = roster.prefilling;
                        let measured = readers > 0
                            && self
                                .lane_speeds(metric)
                                .back()
                                .is_some_and(|lanes| lanes.len() == readers);
                        if readers > 0
                            && !roster.sole_reader(sample.llm_active_requests)
                            && sample.llm_provider == "Splash"
                            && sample.llm_prefill_tps_live
                        {
                            return format!("engine {rate}");
                        }
                        if readers > 1 && (sample.llm_prefill_tps_live || measured) {
                            return format!("total {rate}");
                        }
                        if measured {
                            return if area.width < 38 {
                                rate
                            } else {
                                format!("live {rate}")
                            };
                        }
                    }
                    if area.width < 38 {
                        rate
                    } else {
                        let live = match metric {
                            ChartMetric::Generation => sample.llm_generation_tps_live,
                            ChartMetric::Prefill => sample.llm_prefill_tps_live,
                            _ => false,
                        };
                        if live {
                            // The request list and expanded chart carry the breakdown.
                            if area.height >= 6
                                && self
                                    .lane_speeds(metric)
                                    .back()
                                    .is_some_and(|speeds| speeds.len() > 1)
                            {
                                return format!("total {rate}");
                            }
                            let total = format!("live {rate}");
                            // Each conversation's own speed beside the total, when
                            // the runtime gives every answer's speed.
                            let conversations = (metric == ChartMetric::Generation)
                                .then(|| self.conversation_speeds())
                                .flatten()
                                .map(|each| format!("{total} · {each}"))
                                .filter(|text| {
                                    text.chars().count() + 16 <= usize::from(area.width)
                                });
                            conversations.unwrap_or(total)
                        } else {
                            format!("last {rate}")
                        }
                    }
                })
                .unwrap_or_else(|| {
                    // The title reads what the chart's last point shows. A
                    // server average beside a different plotted sample
                    // contradicts it; the average goes to the bottom border.
                    if let Some(point) = history
                        .iter()
                        .filter(|_| area.width >= 38)
                        .rev()
                        .take(self.charts.visible_samples(
                            Chart::from(metric),
                            usize::from(area.width.saturating_sub(8)),
                        ))
                        .find(|point| point.value.is_some())
                    {
                        let rate =
                            format!("{:.1} tok/s", point.value.unwrap_or_default() as f64 / 10.0);
                        let with_age =
                            format!("last {rate} · {}", telemetry_age(Some(point.observed_at)));
                        // Narrow panels keep the state word (decoding), which
                        // says why there is no current rate.
                        if metric == ChartMetric::Prefill
                            && area.height <= 4
                            && sample.llm_status == "generating"
                            && area.width >= 44
                        {
                            return format!("decoding · last {rate}");
                        }
                        if area.width >= 44 {
                            return with_age;
                        } else if area.width >= 38 {
                            return format!("last {rate}");
                        }
                    }
                    // A runtime's last prefill still says something; its
                    // lifetime average above an empty chart read as a
                    // reading of this one.
                    if metric == ChartMetric::Prefill
                        && sample.llm_prefill_tps.is_some()
                        && area.width >= 38
                    {
                        let label = llm_prefill_rate_label(sample);
                        if !label.starts_with("server avg ") {
                            return label;
                        }
                    }
                    let label = chart_inactive_rate_label(metric, &self.collector.current);
                    if area.width < 38 {
                        match label.as_str() {
                            "decode active" => "decoding".into(),
                            "prefill active" => "prefilling".into(),
                            _ => label,
                        }
                    } else {
                        label
                    }
                }),
            ChartMetric::Cache => {
                // Hit rate is measured only over intervals that read new
                // prompt tokens; between prompts, keep the last one, marked.
                let last = history
                    .iter()
                    .rev()
                    .take(self.charts.visible_samples(
                        Chart::from(metric),
                        usize::from(area.width.saturating_sub(8)),
                    ))
                    .find_map(|point| point.value.map(|value| (value, point.observed_at)));
                let value = match (current, last) {
                    (Some(value), _) => format!("{value}%"),
                    (None, Some((value, at))) if area.width >= 44 => {
                        format!("last {value}% · {}", telemetry_age(Some(at)))
                    }
                    (None, Some((value, _))) if area.width >= 28 => format!("last {value}%"),
                    _ => "—".into(),
                };
                if value.starts_with("last") || area.width < 28 {
                    value
                } else {
                    format!("hit {value}")
                }
            }
            ChartMetric::Gpu => current
                .map(|value| format!("{value}%"))
                .unwrap_or_else(|| "—".into()),
            // OS pressure is the memory verdict; resident occupancy (which
            // includes file cache) is the supporting reading beneath it.
            ChartMetric::Memory => {
                let state = pressure_state_label(&self.collector.current);
                if area.width >= 34 {
                    format!("pressure {state}")
                } else {
                    state.into()
                }
            }
            ChartMetric::Swap | ChartMetric::FileIo | ChartMetric::Compression => {
                current.map(rate).unwrap_or_else(|| "—".into())
            }
            // Never label a write-only interval as a zero read rate. Only
            // call the disk idle when both counters are actually available.
            ChartMetric::Disk => match (sample.disk.read, sample.disk.write) {
                (Some(0), Some(0))
                    if matches!(cache_impact::activity(sample), Some(("disk idle", _))) =>
                {
                    "Idle".into()
                }
                (Some(0), Some(0)) => rate(0),
                (Some(0) | None, Some(write)) if area.width < 30 => format!("W {}", rate(write)),
                (Some(0) | None, Some(write)) => format!("write {}", rate(write)),
                (Some(read), _) if area.width >= 30 => format!("read {}", rate(read)),
                (Some(read), _) => rate(read),
                _ => "—".into(),
            },
            ChartMetric::GpuPower => current
                .map(crate::ioreport::watts_label)
                .unwrap_or_else(|| "—".into()),
        }
    }

    /// The line on a panel's bottom edge, when it has one.
    pub(crate) fn chart_summary(
        &self,
        area: Rect,
        history: &VecDeque<ChartPoint>,
        metric: ChartMetric,
    ) -> Option<String> {
        let sample = &self.collector.current;
        let insight = &sample.correlation;
        // Whether the panel has anything plotted in its window: the count
        // the chart itself draws (its axis labels take six columns).
        let plot_width = usize::from(area.width.saturating_sub(2)).saturating_sub(6);
        let visible = self.charts.visible_samples(Chart::from(metric), plot_width);
        let sampled = history
            .iter()
            .rev()
            .take(visible)
            .any(|point| point.value.is_some());
        let lanes = self.charts.expanded
            && matches!(metric, ChartMetric::Generation | ChartMetric::Prefill)
            && area.height >= 5
            && crate::lane_chart::shows_requests(
                history,
                self.lane_speeds(metric),
                visible,
                usize::from(area.height.saturating_sub(2)),
            );
        match metric {
            ChartMetric::Generation
                if !lanes
                    && self.charts.expanded
                    && sample.llm_generation_tps.is_some()
                    && !sample.llm_generation_tps_live =>
            {
                Some(llm_generation_rate_label(sample))
            }
            ChartMetric::Prefill
                if !lanes
                    && self.charts.expanded
                    && sample.llm_prefill_tps.is_some()
                    && !sample.llm_prefill_tps_live =>
            {
                Some(llm_prefill_rate_label(sample))
            }
            // While a prefill runs, its position replaces the unit: the rate is already in the title,
            // and 40.9k / 61.5k tells you how long the wait is.
            // With nothing plotted there is no axis for a unit to label.
            ChartMetric::Prefill if !lanes => llm_prefill_progress_label(sample)
                .or_else(|| {
                    if history.back()?.value != Some(0) || !sample.llm_prefill_tps_live {
                        return None;
                    }
                    let (ago, last) = history
                        .iter()
                        .rev()
                        .take(visible)
                        .enumerate()
                        .find_map(|(i, p)| p.value.filter(|v| *v > 0).map(|v| (i, v)))?;
                    let age = self.age_label(ago);
                    Some(format!(
                        "last {:.1} tok/s · {} ago",
                        last as f64 / 10.,
                        age.trim_start_matches('−')
                    ))
                })
                .or_else(|| sampled.then(|| "tok/s".into())),
            // oMLX and Splash report generation summed over running requests;
            // say so when there are several, since each gets only its share.
            ChartMetric::Generation | ChartMetric::Prefill => {
                // Request lanes share one scale: their names are in the
                // gutter, and the scale is said here, once.
                // Below three plot rows the chart uses the aggregate
                // sparkline. A per-request ceiling would understate it.
                let lanes_top = lanes
                    .then(|| {
                        crate::lane_chart::requests_top(history, self.lane_speeds(metric), visible)
                    })
                    .flatten()
                    .map(|top| crate::chart_render::chart_axis_label(metric, top));
                let writers = match generating_requests(sample) {
                    0 if sample.llm_requests.is_empty() && sample.llm_generation_tps_live => {
                        sample.llm_active_requests.unwrap_or(0) as usize
                    }
                    n => n,
                };
                let mut unit = match (lanes_top, writers) {
                    (Some(top), _)
                        if metric == ChartMetric::Prefill
                            && sample.llm_provider == "Splash"
                            && (!sample.llm_prefill_tps_live
                                || !sample
                                    .request_roster()
                                    .sole_reader(sample.llm_active_requests))
                            && area.width >= 38 =>
                    {
                        format!("0–{top} tok/s · request estimates")
                    }
                    (Some(top), _) if area.width >= 38 => format!("0–{top} tok/s per request"),
                    (Some(top), _) => format!("0–{top} tok/s"),
                    (None, n) if n > 1 && area.width >= 38 => {
                        format!("tok/s · total of {n} requests")
                    }
                    (None, n) if n > 1 => format!("tok/s · {n} req"),
                    (None, _) => "tok/s".into(),
                };
                // Lanes without a row of their own are counted here: the
                // ones drawn are those that wrote most recently.
                let hidden = if lanes {
                    crate::lane_chart::requests_hidden(
                        history,
                        self.lane_speeds(metric),
                        visible,
                        usize::from(area.height.saturating_sub(2)),
                    )
                } else {
                    0
                };
                if hidden > 0 {
                    unit.push_str(&format!(" · +{hidden} more"));
                }
                if metric == ChartMetric::Prefill {
                    return Some(unit);
                }
                // What speculative decoding earns: often the largest reason
                // one answer runs faster than another on a healthy machine.
                if let Some(share) = sample.llm_draft_acceptance {
                    unit.push_str(&format!(" · draft {:.0}%", share * 100.0));
                    // Its trend, where the panel has the room: the share
                    // moves with the text being written, and speed with it.
                    let trend =
                        crate::chart_render::share_trend(self.collector.draft_history.iter());
                    if area.width >= 52 && !trend.is_empty() {
                        unit.push(' ');
                        unit.push_str(&trend);
                    }
                }
                // The speed slowdowns are judged against, and the work it is
                // for: the dashed line on the chart, solid while slow.
                // It gives way before the unit does.
                let slow = insight.episode.filter(|_| {
                    insight.concerns(metric) && insight.is_material_drop() && !insight.is_sharing()
                });
                // Request lanes draw no usual-speed line: the speed is for
                // all requests together, so it is said in words alone.
                let (dashed, solid) = if lanes { ("", "") } else { ("┄ ", "━ ") };
                let usual = insight
                    .usual_speed
                    .filter(|_| insight.concerns(metric))
                    .and_then(|(usual, _)| {
                        let mut texts = Vec::new();
                        if let Some(episode) = slow {
                            let reference = episode.reference;
                            texts.push(format!(
                                "{unit} · {solid}usual {reference:.1} · slow {:.0}s, low {:.1}",
                                episode.seconds, episode.low
                            ));
                            texts.push(format!("{unit} · {solid}usual {reference:.1}"));
                        } else {
                            // The dashed line on the chart is this speed.
                            if !insight.usual_for.is_empty() {
                                texts.push(format!(
                                    "{unit} · {dashed}usual {usual:.1} for {}",
                                    insight.usual_for
                                ));
                            }
                            texts.push(format!("{unit} · {dashed}usual {usual:.1}"));
                        }
                        texts.into_iter().find(|text| {
                            Line::from(text.as_str()).width() + 4 <= usize::from(area.width)
                        })
                    });
                (sampled || usual.is_some() || unit != "tok/s").then(|| usual.unwrap_or(unit))
            }
            ChartMetric::Memory => None,
            // No load word: the line's colour grades the load, and a word
            // that changes with it only distracts. What the cards draw
            // against their caps, and a lone card's memory activity, while
            // the edge has room (fields drop whole).
            ChartMetric::Gpu => {
                let mut fields = Vec::new();
                // What the cards draw has its own chart under this one
                // while there is room for it.
                if let Some(power) = crate::gpu::board_power_mw(&sample.gpus)
                    .filter(|_| !self.charts.gpu_power_split.get())
                {
                    fields.push(crate::gpu::power_label(
                        Some(power),
                        crate::gpu::power_cap_mw(&sample.gpus),
                    ));
                }
                if let [gpu] = sample.gpus.as_slice() {
                    fields.extend(
                        gpu.limits
                            .memory_busy
                            .map(|busy| format!("mem busy {busy}%")),
                    );
                }
                (!fields.is_empty()).then(|| fields.join(" · "))
            }
            // The cards' power cap, the line their draw is judged against.
            ChartMetric::GpuPower => crate::gpu::power_cap_mw(&sample.gpus)
                .map(|cap| format!("cap {}", crate::ioreport::watts_label(cap))),
            // A short panel's title already has the rate; the split would
            // only repeat it.
            ChartMetric::Compression if area.height < 7 => None,
            ChartMetric::Compression => {
                let (compress, decompress) = if sample.rate_ready && sample.vm_available {
                    (rate(sample.compress), rate(sample.decompress))
                } else {
                    ("—".into(), "—".into())
                };
                // Narrow panels share one unit instead of abbreviating names.
                let shared_unit = compress
                    .rsplit_once(' ')
                    .zip(decompress.rsplit_once(' '))
                    .filter(|((_, a), (_, b))| a == b)
                    .map(|((c, unit), (d, _))| {
                        format!("compressing {c} · decompressing {d} {unit}")
                    });
                let fits = |text: &String| {
                    Line::from(text.as_str()).width() + 2
                        <= usize::from(area.width.saturating_sub(2))
                };
                [
                    Some(format!(
                        "compressing {compress} · decompressing {decompress}"
                    )),
                    shared_unit,
                    compress
                        .rsplit_once(' ')
                        .zip(decompress.rsplit_once(' '))
                        .filter(|((_, a), (_, b))| a == b)
                        .map(|((c, unit), (d, _))| format!("comp {c} · decomp {d} {unit}")),
                    Some(format!("comp {compress} · decomp {decompress}")),
                ]
                .into_iter()
                .flatten()
                .find(fits)
                .or_else(|| Some(format!("comp {compress}")))
            }
            // What the swapping means for the model, in words; the title has
            // the rate and the chart how it moved.
            ChartMetric::Swap => {
                if !sample.rate_ready || sample.paging_unavailable {
                    return Some("swap traffic unavailable".into());
                }
                let swap = sample.swap_in.saturating_add(sample.swap_out);
                // "Memory is short" only from the rate the verdict treats as
                // paging; lighter swap traffic is said to be light.
                let wordings: &[&str] = if swap >= self.thresholds.swap_warn_rate {
                    &["swapping: memory is short", "memory is short"]
                } else if swap > 0 {
                    &["light swapping"]
                } else {
                    &["no swapping"]
                };
                let room = usize::from(area.width.saturating_sub(4));
                wordings
                    .iter()
                    .find(|text| text.chars().count() <= room)
                    .or(wordings.last())
                    .map(|text| (*text).to_owned())
            }
            // File pages read in and written out: the OS's file cache at
            // work, which costs the model only while memory is tight.
            ChartMetric::FileIo => {
                if !sample.rate_ready || sample.paging_unavailable {
                    return Some("file paging unavailable".into());
                }
                let files = sample.page_in.saturating_add(sample.page_out) > 0;
                let writing = sample.page_out > sample.page_in;
                let wordings: &[&str] = match (files, sample.memory_tight(), writing) {
                    (true, true, false) => {
                        &["reading files back: memory is tight", "memory is tight"]
                    }
                    (true, true, true) => {
                        &["writing files out: memory is tight", "memory is tight"]
                    }
                    (true, false, false) => {
                        &["reading files · memory not tight", "memory not tight"]
                    }
                    (true, false, true) => {
                        &["writing files · memory not tight", "memory not tight"]
                    }
                    (false, _, _) => &["no file paging"],
                };
                let room = usize::from(area.width.saturating_sub(4));
                wordings
                    .iter()
                    .find(|text| text.chars().count() <= room)
                    .or(wordings.last())
                    .map(|text| (*text).to_owned())
            }
            // What the SSD tier is doing, in words; the chart shows how much.
            ChartMetric::Disk => cache_impact::activity(sample)
                .filter(|(state, _)| *state != "disk idle")
                .map(|(state, _)| state.to_owned()),
            // The title has the latest interval's hit rate; these are the
            // runtime's own totals it is measured against.
            // With an SSD tier: where the hits came from and what the SSD
            // is doing, its lanes appearing in the panel while it is busy.
            ChartMetric::Cache if sample.ssd_cache.is_some() => {
                let ssd = sample.ssd_cache?;
                let room = usize::from(area.width.saturating_sub(4));
                let tiers = cache_impact::tiers(sample).map(cache_impact::tiers_label);
                let state = cache_impact::activity(sample)
                    .map(|(state, _)| state.replace("disk idle", "SSD idle"));
                let size = format!("{} on SSD", crate::formatting::bytes(ssd.used));
                let saved = cache_impact::saved_label(
                    sample,
                    cache_impact::prefill_speed(&self.collector.prefill_history, sample),
                );
                [
                    [tiers.clone(), saved.clone(), state.clone(), Some(size)],
                    [tiers.clone(), saved.clone(), state.clone(), None],
                    [tiers.clone(), saved, None, None],
                    [tiers.clone(), state, None, None],
                    [tiers, None, None, None],
                ]
                .into_iter()
                .map(|fields| fields.into_iter().flatten().collect::<Vec<_>>().join(" · "))
                .find(|text| text.chars().count() <= room)
            }
            ChartMetric::Cache => Some(if area.width < 38 {
                format!("since start {}", percent(sample.llm_cache_efficiency))
            } else {
                format!(
                    "since start {} · prefix {}",
                    percent(sample.llm_cache_efficiency),
                    percent(sample.llm_prefix_hit_rate)
                )
            }),
        }
    }

    /// A panel's rows above its plot. Returns true when the panel has
    /// nothing more to draw.
    pub(crate) fn draw_panel_rows(
        &self,
        frame: &mut Frame,
        area: Rect,
        inner: &mut Rect,
        history: &VecDeque<ChartPoint>,
        metric: ChartMetric,
        current_tone: Tone,
    ) -> bool {
        let sample = &self.collector.current;
        let current = history.back().and_then(|point| point.value);
        if metric == ChartMetric::Memory {
            // Headroom first: wired against the GPU limit, RAM against what
            // is left, and what was left over time. Without the OS's
            // composition counters, the plain occupancy reading below.
            let visible = |width: usize| self.charts.visible_samples(Chart::Memory, width);
            // RAM by kind per column, with the tone its sample was marked in:
            // a slowdown's samples are marked here as on every chart.
            let columns = |width: usize| {
                let tones = &self.collector.load_history;
                let shown = visible(width);
                let start = tones.len().saturating_sub(shown);
                let padding = shown - (tones.len() - start);
                self.composition_columns(shown, width)
                    .into_iter()
                    .zip(self.gpu_memory_columns(shown, width))
                    .enumerate()
                    .map(|(column, (sizes, gpu))| {
                        let tone =
                            crate::chart_render::timeline::sample_index(column, shown, width)
                                .checked_sub(padding)
                                .and_then(|offset| tones.get(start + offset))
                                .map_or(Tone::Green, |point| point.tone);
                        sizes.map(|sizes| crate::memory_headroom::Column { sizes, gpu, tone })
                    })
                    .collect()
            };
            if crate::memory_headroom::draw(frame, *inner, sample, columns) {
                return true;
            }
            let usage = match (sample.resident_memory, current) {
                (Some(used), _) => format!("{} / {}", bytes(used), bytes(sample.total_memory)),
                (None, Some(_)) if sample.total_memory > 0 => {
                    format!("RAM {}", bytes(sample.total_memory))
                }
                (None, Some(_)) => "RAM —".into(),
                (None, None) => "RAM reading unavailable".into(),
            };
            // Keep the occupancy percentage on narrow panels by sharing the unit.
            let compact_usage = sample.resident_memory.and_then(|used| {
                let (used, unit) = bytes(used)
                    .rsplit_once(' ')
                    .map(|(n, u)| (n.to_owned(), u.to_owned()))?;
                let (total, total_unit) = bytes(sample.total_memory)
                    .rsplit_once(' ')
                    .map(|(n, u)| (n.to_owned(), u.to_owned()))?;
                (unit == total_unit).then(|| format!("{used}/{total} {unit}"))
            });
            let mut line = Line::from(Span::styled(usage.clone(), Style::default().fg(MUTED)));
            if current.is_some() {
                // Used and total only: a "% resident" figure sits near 99% on a
                // healthy Mac and was removed from the other layouts as noise.
                let candidates = [
                    (usage, String::new()),
                    (compact_usage.unwrap_or_default(), String::new()),
                ];
                if let Some((text, resident)) = candidates.into_iter().find(|(text, resident)| {
                    !text.is_empty()
                        && Line::from(format!("{text}{resident}").as_str()).width()
                            <= usize::from(inner.width)
                }) {
                    line = Line::from(vec![
                        Span::styled(text, Style::default().fg(MUTED)),
                        Span::styled(resident, Style::default().fg(CYAN)),
                    ]);
                }
            }
            frame.render_widget(
                Paragraph::new(line),
                Rect::new(inner.x, inner.y, inner.width, 1),
            );
            if inner.height < 2 {
                return true;
            }
            inner.y += 1;
            inner.height -= 1;
            // Short panels cannot hold a meaningful trace: the exact reading
            // replaces a flat line against a 0–100% axis.
            if inner.height < 3 {
                return true;
            }
        }
        if metric == ChartMetric::Compression {
            if inner.height >= 5 && sample.compressor > 0 && sample.compressed_logical > 0 {
                let (stored, held) = (bytes(sample.compressed_logical), bytes(sample.compressor));
                let ratio = sample.compressed_logical as f64 / sample.compressor as f64;
                let text = [
                    format!("{stored} stored in {held} · {ratio:.1}× ratio"),
                    format!("{stored} in {held} · {ratio:.1}×"),
                    format!("{ratio:.1}× ratio"),
                ]
                .into_iter()
                .find(|text| Line::from(text.as_str()).width() <= usize::from(inner.width))
                .unwrap_or_default();
                frame.render_widget(
                    Paragraph::new(text).style(Style::default().fg(MUTED)),
                    Rect::new(inner.x, inner.y, inner.width, 1),
                );
                inner.y += 1;
                inner.height -= 1;
            }
            if inner.is_empty() {
                return true;
            }
            if inner.height < 3 {
                // Too short for an axis: the traffic as a sparkline; its rate
                // and colour are in the title, never a sentence.
                self.draw_sparkline(frame, *inner, history, metric);
                return true;
            }
        }
        if metric == ChartMetric::Disk {
            // Weights read while decoding come first: they cost every token.
            // What the cache served and saved is the KV cache panel's edge.
            if let Some(weights) = cache_impact::weights(&self.collector.decode_reads) {
                if inner.height > 1 {
                    cache_impact::draw_weights(
                        frame,
                        Rect::new(inner.x, inner.y, inner.width, 1),
                        weights,
                    );
                    inner.y += 1;
                    inner.height -= 1;
                }
            }
            if inner.is_empty() {
                return true;
            }
            if inner.height < 3 {
                // Too short for an axis: the traffic as a sparkline, never a sentence.
                self.draw_sparkline(frame, *inner, history, metric);
                return true;
            }
        }
        if metric == ChartMetric::Swap {
            swap_usage::draw(
                frame,
                Rect::new(inner.x, inner.bottom() - 1, inner.width, 1),
                sample,
            );
            inner.height = inner.height.saturating_sub(1);
            if inner.is_empty() {
                return true;
            }
            if inner.height < 3 {
                frame.render_widget(
                    // Match the assessment: "active" starts at the warning rate.
                    Paragraph::new(match current {
                        Some(0) => "No swapping",
                        Some(rate) if rate >= self.thresholds.paging_active_rate => "Swapping",
                        Some(rate) if rate >= self.thresholds.swap_warn_rate => "Watch swapping",
                        Some(_) => "Light swapping · below warning",
                        None => "Swap traffic unavailable",
                    })
                    .style(Style::default().fg(current_tone.color())),
                    *inner,
                );
                return true;
            }
        }
        if metric == ChartMetric::FileIo && inner.height < 3 {
            let tight = sample.memory_tight();
            frame.render_widget(
                Paragraph::new(match current {
                    Some(0) => "No file paging",
                    Some(_) if tight => "Reading files back · memory tight",
                    Some(_) => "File cache · memory not tight",
                    None => "File paging unavailable",
                })
                .style(Style::default().fg(current_tone.color())),
                *inner,
            );
            return true;
        }
        // Weights read while decoding come first: they cost every token.
        // With the runtime disk panel under it, they are said there.
        let split = self.charts.disk_split.get();
        if metric == ChartMetric::Cache && !split && inner.height >= 4 {
            if let Some(weights) = cache_impact::weights(&self.collector.decode_reads) {
                cache_impact::draw_weights(
                    frame,
                    Rect::new(inner.x, inner.y, inner.width, 1),
                    weights,
                );
                inner.y += 1;
                inner.height -= 1;
            }
        }
        // The engine's disk traffic, read and written, in lanes under the
        // hit rate while there is any in the window.
        if metric == ChartMetric::Cache && !split && inner.height >= 7 {
            let disk = &self.collector.disk_history;
            let visible = self
                .charts
                .visible_samples(Chart::Cache, usize::from(inner.width.saturating_sub(14)));
            if disk
                .iter()
                .rev()
                .take(visible)
                .any(|point| point.value.is_some_and(|value| value > 0))
            {
                let rows = (inner.height / 3).max(2);
                crate::lane_chart::draw(
                    frame,
                    Rect::new(inner.x, inner.bottom() - rows, inner.width, rows),
                    disk,
                    visible,
                    14,
                    crate::domain::MIB,
                );
                inner.height -= rows;
            }
        }
        if metric == ChartMetric::Cache && area.width < 38 && inner.height >= 4 {
            frame.render_widget(
                Paragraph::new(format!(
                    "prefix hit {}",
                    percent(sample.llm_prefix_hit_rate)
                ))
                .style(Style::default().fg(MUTED)),
                Rect::new(inner.x, inner.y, inner.width, 1),
            );
            inner.y += 1;
            inner.height -= 1;
        }
        false
    }
}
