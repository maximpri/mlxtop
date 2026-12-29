// SPDX-License-Identifier: MIT
//! Server distributions belong beside the live queue when an engine exposes
//! aggregates only. Never turn a histogram into an individual request.
use crate::app::App;
use crate::domain::{Sample, ServingHistogram};
use crate::formatting::{compact_label, compact_tokens, count};
use crate::theme::{draw_canvas_panel, heading_span, CYAN, MUTED, YELLOW};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

fn reading(value: f64, tokens: bool) -> String {
    if tokens {
        compact_tokens(value.round() as u64)
    } else if value >= 1.0 {
        format!("{value:.2}s")
    } else if value > 0.0 && value < 0.001 {
        "<1ms".into()
    } else {
        format!("{:.0}ms", value * 1000.0)
    }
}

fn distribution(h: &ServingHistogram, width: usize) -> Option<Line<'static>> {
    let label = match h.metric.as_str() {
        "ollama_time_to_first_token_seconds"
        | "vllm:time_to_first_token_seconds"
        | "sglang:time_to_first_token_seconds"
        | "tensorfold:time_to_first_token_seconds"
        | "basalt_time_to_first_token_seconds" => "First token",
        "vllm:request_queue_time_seconds"
        | "sglang:queue_time_seconds"
        | "tensorfold:request_queue_seconds"
        | "basalt_request_queue_time_seconds" => "Queue wait",
        "ollama_time_per_output_token_seconds"
        | "sglang:request_time_per_output_token_seconds"
        | "tensorfold:request_time_per_output_token_seconds"
        | "basalt_time_per_output_token_seconds" => "Time/output",
        "vllm:inter_token_latency_seconds" | "sglang:inter_token_latency_seconds" => "Token gap",
        "ollama_request_duration_seconds"
        | "vllm:e2e_request_latency_seconds"
        | "sglang:e2e_request_latency_seconds"
        | "tensorfold:request_latency_seconds"
        | "basalt_request_duration_seconds" => "End to end",
        "vllm:request_prefill_time_seconds" | "tensorfold:request_prefill_seconds" => "Prefill",
        "vllm:request_decode_time_seconds" | "tensorfold:request_decode_seconds" => "Decode",
        "vllm:request_prompt_tokens" | "tensorfold:request_prompt_tokens" => "Input tok",
        "vllm:request_generation_tokens" => "Output tok",
        _ => return None,
    };
    let tokens = h.metric.ends_with("_tokens");
    let show = |n| reading(n, tokens);
    let pct = h.percentiles.map(|v| {
        v.map_or_else(
            || {
                h.upper_bound
                    .map_or_else(|| "—".into(), |bound| format!(">{}", show(bound)))
            },
            show,
        )
    });
    let mean = h.interval_mean.map_or_else(|| "—".into(), show);
    Some(columns(
        [
            label,
            &mean,
            &pct[0],
            &pct[1],
            &pct[2],
            &h.observations.to_string(),
        ],
        width,
        false,
    ))
}

fn columns(fields: [&str; 6], width: usize, heading: bool) -> Line<'static> {
    let mut spans = Vec::new();
    let mut left = width;
    for (i, field) in fields.iter().enumerate() {
        let len = if i == 0 { 12 } else { 9.max(field.len() + 1) };
        if left < len {
            break;
        }
        left -= len;
        let color = match (heading, i) {
            (true, _) | (_, 5) => MUTED,
            (_, 1) => CYAN,
            _ => Color::White,
        };
        let text = if i == 0 {
            format!(" {field:<11}")
        } else {
            format!("{field:>len$}")
        };
        spans.push(Span::styled(text, Style::default().fg(color)));
    }
    Line::from(spans)
}

/// The plain report and Overview must agree about buckets and units.
pub(crate) fn table(s: &Sample, width: usize) -> Vec<Line<'static>> {
    let mut rows = vec![columns(
        ["Stage", "Poll avg", "p50", "p95", "p99", "N"],
        width,
        true,
    )];
    rows.extend(
        s.llm_extras
            .serving_histograms
            .iter()
            .filter_map(|h| distribution(h, width)),
    );
    rows
}

fn signal(s: &Sample) -> (String, Color) {
    if let Some(n) = s.llm_extras.preemptions_delta.filter(|v| *v > 0) {
        (
            format!(
                "+{n} {} this poll · check KV and slots",
                if s.llm_provider == "SGLang" {
                    "retracted"
                } else {
                    "preempted"
                }
            ),
            YELLOW,
        )
    } else if let Some(n) = s.llm_waiting_requests.filter(|v| *v > 0) {
        let reason = s
            .llm_extras
            .notes
            .iter()
            .find(|note| note.starts_with("waiting ("))
            .map(|note| note.chars().filter(|c| !c.is_control()).collect::<String>())
            .unwrap_or_else(|| "waiting".into());
        (format!("{n} {reason} · compare wait and TTFT"), YELLOW)
    } else {
        ("Server totals · percentiles are estimates".into(), MUTED)
    }
}

fn resources(s: &Sample) -> String {
    let mut parts = Vec::new();
    if let Some(n) = s.llm_extras.kv_occupancy_ratio {
        parts.push(format!("KV max {:.0}%", n * 100.0));
    }
    if let Some(n) = s.llm_kv_free_tokens {
        parts.push(format!("{n} tokens free"));
    }
    if let Some(n) = s.llm_cache_interval_efficiency {
        parts.push(format!("reuse {n:.0}% this poll"));
    } else if let Some(n) = s.llm_prefix_hit_rate {
        parts.push(format!("reuse {n:.0}% total"));
    }
    if let Some(n) = s.llm_preemptions_total {
        parts.push(format!(
            "{n} {} total",
            if s.llm_provider == "SGLang" {
                "retractions"
            } else {
                "preemptions"
            }
        ));
    }
    parts.join(" · ")
}

impl App {
    pub(crate) fn has_serving_metrics(&self) -> bool {
        let s = &self.collector.current;
        (s.llm_provider == "Ollama"
            && (s.llm_waiting_requests.is_some() || !s.llm_extras.serving_histograms.is_empty()))
            || matches!(
                self.collector.current.llm_provider.as_str(),
                "vLLM" | "SGLang" | "TensorFold" | "Strata" | "Basalt" | "mlx-serve" | "sushi"
            )
    }

    pub(crate) fn serving_stats(&self) -> bool {
        let s = &self.collector.current;
        self.has_serving_metrics()
            && s.llm_requests.is_empty()
            && self.collector.request_history.latest_for(s).is_none()
    }

    pub(crate) fn draw_serving(&self, frame: &mut Frame, area: Rect) {
        let s = &self.collector.current;
        let expanded = self.charts.expanded;
        let (signal, color) = signal(s);
        let title = format!(
            "{} · {}",
            s.llm_provider,
            if expanded { "serving" } else { "v details" }
        );
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span(title)),
            (area.width >= 47)
                .then(|| Line::styled("cumulative p50–p99", Style::default().fg(MUTED))),
            (s.llm_fresh() && !expanded).then(|| {
                Line::styled(
                    crate::ui::whole_fields(&signal, usize::from(area.width.saturating_sub(5))),
                    Style::default().fg(color),
                )
            }),
        );
        let width = usize::from(inner.width);
        let height = usize::from(inner.height);
        let line = |value: &str, color| {
            Line::styled(
                compact_label(&format!(" {value}"), width),
                Style::default().fg(color),
            )
        };
        if !s.llm_fresh() {
            frame.render_widget(
                Paragraph::new(line("Waiting for fresh server metrics", MUTED)),
                inner,
            );
            return;
        }
        let mut lines = Vec::new();
        if expanded {
            let active = count(s.llm_active_requests);
            let waiting = count(s.llm_waiting_requests);
            let rate = crate::formatting::tokens_per_second(s.llm_generation_tps);
            let kind = if s.llm_generation_tps_live {
                "generation"
            } else {
                "reported avg"
            };
            let source = if s.llm_remote {
                "Remote server"
            } else {
                "Server"
            };
            lines.push(line(
                &format!("{source} · {active} running · {waiting} queued · {kind} {rate}"),
                CYAN,
            ));
            lines.push(line(&signal, color));
        }
        let capacity = resources(s);
        if !capacity.is_empty() && (expanded || s.llm_extras.serving_histograms.is_empty()) {
            lines.push(line(&capacity, Color::White));
        }
        if !s.llm_extras.serving_histograms.is_empty() {
            if expanded {
                lines.push(line(
                    "Poll mean since last scrape · cumulative percentiles and observations",
                    MUTED,
                ));
            }
            lines.extend(table(s, width));
        } else {
            lines.push(line(
                "No histogram observations · aggregate counters only",
                MUTED,
            ));
        }
        if expanded {
            let mut draft = Vec::new();
            if let Some(n) = s.llm_draft_acceptance {
                draft.push(format!("{:.0}% draft acceptance", n * 100.0));
            }
            if let Some(n) = s.llm_tokens_per_pass {
                draft.push(format!("{n:.2} tokens/pass"));
            }
            if !draft.is_empty() {
                lines.push(line(&format!("Draft · {}", draft.join(" · ")), CYAN));
            }
            if height >= lines.len() + 3 {
                lines.extend(crate::inspect::serving_history(
                    &self.collector.timeline,
                    width,
                    self.temperature_unit,
                ));
            }
        } else if height > lines.len()
            && !capacity.is_empty()
            && !s.llm_extras.serving_histograms.is_empty()
        {
            lines.push(line(
                &crate::ui::whole_fields(&capacity, width.saturating_sub(1)),
                MUTED,
            ));
        }
        frame.render_widget(Paragraph::new(lines), inner);
    }
}
