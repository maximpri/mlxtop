// SPDX-License-Identifier: MIT
//! Current capacity and cache benefit on Overview. Enter opens the corresponding history.
use crate::app::App;
use crate::cache_impact;
use crate::chart_navigation::Chart;
use crate::chart_render::meter_cells;
use crate::domain::{Sample, Tone};
use crate::formatting::{bytes, compact_tokens, pressure_state_label};
use crate::gpu::Memory;
use crate::memory_composition::{gpu_limit, segments};
use crate::memory_headroom::{gpu_tone, left_for, of_total, Left};
use crate::theme::panel;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

impl App {
    pub(crate) fn draw_resource_summaries(&self, frame: &mut Frame, area: Rect) {
        let [memory, cache] = Layout::horizontal([Constraint::Ratio(1, 2); 2]).areas(area);
        let sample = &self.collector.current;
        let status = format!("PRESSURE {}", pressure_state_label(sample));
        let mut block = panel("memory", Tone::Cyan);
        block = block.title(
            Line::from(Span::styled(
                format!(" {status} "),
                Style::default()
                    .fg(sample.pressure_tone.color())
                    .add_modifier(Modifier::BOLD),
            ))
            .right_aligned(),
        );
        let inner = block.inner(memory);
        frame.render_widget(block, memory);
        let rows = memory_readings(sample, inner.width);
        frame.render_widget(Paragraph::new(rows), inner);
        self.charts.register(Chart::Memory, memory);
        self.mark_if_linked(frame, memory, Chart::Memory);

        let block = panel("prompt cache", Tone::Cyan);
        let inner = block.inner(cache);
        frame.render_widget(block, cache);
        frame.render_widget(Paragraph::new(self.cache_readings(inner.width)), inner);
        self.charts.register(Chart::Cache, cache);
        self.mark_if_linked(frame, cache, Chart::Cache);
    }

    fn cache_readings(&self, width: u16) -> Vec<Line<'static>> {
        let sample = &self.collector.current;
        let mut rows = Vec::new();
        let benefit = match cache_impact::session(sample) {
            Some((_, 0)) => "No reuse since runtime start".into(),
            Some((total, cached)) => {
                let share = cached as f64 * 100.0 / total as f64;
                format!("{share:.0}% reused since runtime start")
            }
            None => match sample.llm_cache_efficiency {
                Some(hit) => format!("{hit:.0}% reuse reported by runtime"),
                None => match self
                    .collector
                    .cache_history
                    .back()
                    .and_then(|point| point.value)
                {
                    Some(hit) => format!("{hit}% reused this interval"),
                    None => "Cache reuse unavailable".into(),
                },
            },
        };
        let reuse = cache_impact::session(sample)
            .map(|(total, cached)| cached as f64 * 100.0 / total as f64)
            .or(sample.llm_cache_efficiency);
        rows.push(capacity_line(benefit, reuse, width, Tone::Green));
        if let Some(cached) = sample
            .llm_watched_cached_tokens
            .filter(|cached| *cached > 0)
        {
            rows.push(reading(
                format!("{} tokens reused while watching", compact_tokens(cached)),
                Tone::Green,
            ));
        }
        if crate::drop_marks::linked(&sample.correlation) == Some(Chart::Cache) {
            rows.insert(
                0,
                reading(
                    "Disk activity coincides with slowdown".into(),
                    Tone::Unusual,
                ),
            );
        } else if let Some((activity, _)) = cache_impact::activity(sample) {
            let activity = if activity == "disk busy" {
                let correlation = &sample.correlation;
                if sample.llm_fresh()
                    && correlation.usual_speed.is_some()
                    && !correlation.slow
                    && correlation.direction == crate::domain::ThroughputDirection::Flat
                    && match correlation.phase {
                        crate::domain::Phase::Generation => sample.llm_generation_tps_live,
                        crate::domain::Phase::Prefill => sample.llm_prefill_tps_live,
                    }
                    && !sample.llm_remote
                {
                    "Disk active · speed holding"
                } else {
                    "Disk active"
                }
            } else {
                activity
            };
            rows.push(reading(activity.into(), Tone::Muted));
        }
        rows.into_iter()
            .filter(|row| row.width() <= usize::from(width))
            .collect()
    }
}

fn reading(value: String, tone: Tone) -> Line<'static> {
    Line::from(Span::styled(value, Style::default().fg(tone.color())))
}

/// Short, single-colour meters leave the reading intact on narrow terminals.
fn capacity_line(label: String, percent: Option<f64>, width: u16, tone: Tone) -> Line<'static> {
    let mut line = reading(label, Tone::Muted);
    let room = usize::from(width).saturating_sub(line.width() + 2);
    if let Some(percent) = percent.filter(|_| width >= 44 && room >= 8) {
        let cells = room.min(16);
        line.spans.push(Span::raw("  "));
        line.spans.push(Span::styled(
            meter_cells(percent, cells),
            Style::default().fg(tone.color()).bg(crate::theme::EDGE),
        ));
    }
    line
}

fn memory_readings(sample: &Sample, width: u16) -> Vec<Line<'static>> {
    let memory = sample.gpu_memory();
    let mut rows = Vec::new();
    if let Some(left) = left_for(sample, memory) {
        let (value, tone) = match left {
            Left::Ram(room) => (
                format!("{} RAM available", bytes(room)),
                sample.pressure_tone,
            ),
            Left::ToLimit(room) => (
                format!("{} to GPU limit", bytes(room)),
                gpu_limit(sample)
                    .and_then(|limit| gpu_tone(sample.gpu_in_use.unwrap_or(sample.wired), limit))
                    .unwrap_or(sample.pressure_tone),
            ),
            Left::OverLimit => ("Over the GPU limit".into(), Tone::Red),
        };
        rows.push(reading(value, tone));
    }
    let used_by_kind = segments(sample).map(|s| s[0] + s[1] + s[2]);
    if let Some(used) = used_by_kind
        .or(sample.resident_memory)
        .filter(|_| sample.total_memory > 0)
    {
        let label = if used_by_kind.is_some() {
            "RAM used"
        } else {
            "Resident"
        };
        rows.push(capacity_line(
            format!("{label}  {}", of_total(used, sample.total_memory)),
            Some(used as f64 * 100.0 / sample.total_memory as f64),
            width,
            Tone::Blue,
        ));
    } else {
        rows.push(reading("RAM reading unavailable".into(), Tone::Muted));
    }
    if let Memory::Dedicated { used, total } = memory {
        rows.push(reading(
            format!("VRAM used  {}", of_total(used, total)),
            gpu_tone(used, total).unwrap_or(Tone::Muted),
        ));
    } else if let Some(forecast) = crate::context_left::forecast_for(sample, memory) {
        rows.push(reading(forecast.label(), Tone::Muted));
    } else {
        let runtime = sample.runtime_memory();
        let holder = if runtime > 0 && sample.llm_provider != "none" {
            Some(("Runtime", sample.llm_provider.as_str(), runtime))
        } else {
            sample
                .largest_other
                .as_ref()
                .map(|(name, size)| ("Top app", name.as_str(), *size))
        };
        if let Some((label, name, size)) = holder {
            let size = bytes(size);
            let room = usize::from(width).saturating_sub(label.len() + 4 + size.len());
            let name = crate::formatting::compact_label(name, room);
            rows.push(reading(format!("{label}  {name}  {size}"), Tone::Muted));
        }
    }
    rows
}
