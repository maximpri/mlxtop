// SPDX-License-Identifier: MIT
//! A dense system strip: runtime identity, workload and host facts share one border.
use crate::chart_render::meter_cells;
use crate::domain::{CorrelationCause, Sample, Tone};
use crate::formatting::{
    activity_frame, bytes, compact_label, compact_tokens, compressed_memory_label,
    llm_context_label, llm_is_working, llm_runtime_label, optional_tokens, process_count_label,
    signed_rate, telemetry_age, telemetry_source,
};
use crate::theme::{
    card_block, llm_status_tone, tone_badge, BLUE, CYAN, DIM, EDGE, MUTED, RED, YELLOW,
};
use crate::{gpu, request_history};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::env;

fn fitted_parts(parts: impl IntoIterator<Item = String>, width: usize) -> String {
    let mut text = String::new();
    for part in parts {
        if part.is_empty() {
            continue;
        }
        let next = if text.is_empty() {
            part.clone()
        } else {
            format!("{text} · {part}")
        };
        if Line::from(next.as_str()).width() <= width {
            text = next;
        } else if text.is_empty() {
            text = compact_label(&part, width);
        }
    }
    text
}

fn work_parts(sample: &Sample, history: &request_history::History) -> Vec<String> {
    if sample.llm_prompt_tokens.is_none() && sample.llm_active_requests == Some(0) {
        if let Some((request, observed)) = history.latest_for(sample) {
            return vec![
                format!("last prompt {}", compact_tokens(request.prompt)),
                telemetry_age(Some(observed)),
                format!("out {}", optional_tokens(request.output)),
            ];
        }
    }
    if let Some(parts) = session_parts(sample, history) {
        return parts;
    }
    vec![
        format!("prompt {}", optional_tokens(sample.llm_prompt_tokens)),
        format!("out {}", optional_tokens(sample.llm_output_tokens)),
        format!("context {}", llm_context_label(sample)),
    ]
}

/// With requests from two sessions or more in the server, one short status
/// each, in letter order: `A answering 67.2k · B reading 45.7k`. One
/// request's prompt, output and context would describe only one of them.
fn session_parts(sample: &Sample, history: &request_history::History) -> Option<Vec<String>> {
    if !sample.llm_fresh() || !history.sessions.several() {
        return None;
    }
    let mut parts: Vec<(String, &str, u64)> = Vec::new();
    for request in sample.llm_requests.iter().filter(|r| !r.completed) {
        let Some(letter) = history
            .entry_for(request)
            .and_then(|entry| history.sessions.named(entry.session))
        else {
            continue;
        };
        let doing = if request.queued {
            "waiting"
        } else if request.prefilled.is_some() {
            "reading"
        } else {
            "answering"
        };
        // A session with two requests in at once is said once, busiest first.
        match parts.iter_mut().find(|(seen, _, _)| seen == letter) {
            Some(part) if part.1 != "answering" && doing == "answering" => {
                *part = (letter.to_owned(), doing, request.prompt);
            }
            Some(_) => {}
            None => parts.push((letter.to_owned(), doing, request.prompt)),
        }
    }
    if parts.len() < 2 {
        return None;
    }
    parts.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
    Some(
        parts
            .into_iter()
            .map(|(letter, doing, prompt)| format!("{letter} {doing} {}", compact_tokens(prompt)))
            .collect(),
    )
}

/// Overview's prompt load panel already shows the latest request's prompt and
/// output. Keep runtime counters here only when they add a different reading.
fn prompt_panel_covers(sample: &Sample, history: &request_history::History) -> bool {
    history.latest_for(sample).is_some_and(|(request, _)| {
        sample
            .llm_prompt_tokens
            .is_none_or(|prompt| prompt == request.prompt)
    })
}

fn hardware_parts(sample: &Sample) -> Vec<String> {
    if sample.has_discrete_gpus() {
        return vec![if sample.gpus.len() == 1 {
            sample.gpus[0].name.clone()
        } else {
            format!("{} {} GPUs", sample.gpus.len(), gpu::vendors(&sample.gpus))
        }];
    }
    let mut parts = vec![sample
        .metal
        .device_name
        .clone()
        .unwrap_or_else(|| env::consts::OS.into())];
    if let Some(cores) = sample.metal.gpu_cores {
        parts.push(format!("{cores} GPU cores"));
    }
    parts
}

fn gpu_memory(sample: &Sample) -> Option<String> {
    if sample.has_discrete_gpus() {
        return gpu::memory_totals(&sample.gpus)
            .map(|(used, total)| format!("VRAM sum {} / {}", bytes(used), bytes(total)));
    }
    // Against a limit, or no denominator at all: the driver's current
    // allocation grows with use and is not a limit.
    match (
        sample.gpu_in_use,
        crate::memory_composition::gpu_limit(sample),
    ) {
        (Some(used), Some(total)) => Some(format!("GPU mem {} / {}", bytes(used), bytes(total))),
        (Some(used), None) => Some(format!("GPU mem {}", bytes(used))),
        (None, Some(total)) => Some(format!("GPU mem — / {}", bytes(total))),
        (None, None) => None,
    }
}

fn ram(sample: &Sample) -> String {
    format!(
        "RAM {}",
        if sample.total_memory > 0 {
            bytes(sample.total_memory)
        } else {
            "—".into()
        }
    )
}

fn cpu(sample: &Sample) -> String {
    if sample.llm_count > 0 {
        format!("CPU {:.1}%", sample.llm_cpu)
    } else {
        "CPU —".into()
    }
}

fn rss(sample: &Sample) -> String {
    format!(
        "LLM {}",
        if sample.llm_count > 0 {
            bytes(sample.runtime_memory())
        } else {
            "—".into()
        }
    )
}

/// Thermal state only when it is news: normal is the default.
fn thermal_note(sample: &Sample) -> Option<String> {
    sample
        .thermal_news()
        .then(|| format!("thermal {}", sample.thermal))
}

/// Thermal state, always, with the power the machine draws beside it.
fn thermal_reading(sample: &Sample) -> Option<String> {
    let power = sample
        .system_power_mw
        .map(|milliwatts| format!(" · {:.0} W", milliwatts as f64 / 1000.0))
        .unwrap_or_default();
    if let Some(thermal) = thermal_note(sample) {
        return Some(format!("{thermal}{power}"));
    }
    (sample.thermal != "unavailable" || !power.is_empty()).then(|| {
        let state = if sample.thermal == "unavailable" {
            "thermal —"
        } else {
            "thermal ok"
        };
        format!("{state}{power}")
    })
}

fn thermal_parts(sample: &Sample) -> Vec<String> {
    let mut parts: Vec<String> = thermal_reading(sample).into_iter().collect();
    if let Some(renderer) = sample.metal.renderer_util {
        parts.push(format!("R {renderer}%"));
    }
    if let Some(tiler) = sample.metal.tiler_util {
        parts.push(format!("T {tiler}%"));
    }
    parts
}

fn plain(value: String, color: Color) -> Line<'static> {
    Line::from(Span::styled(value, Style::default().fg(color)))
}

fn identity(sample: &Sample, width: usize) -> Line<'static> {
    // With no runtime found, one statement, not "not detected" twice.
    let text = if matches!(sample.llm_provider.as_str(), "not detected" | "none") {
        "No LLM runtime detected".to_owned()
    } else {
        format!("{} · {}", llm_runtime_label(sample), sample.llm_model)
    };
    Line::from(Span::styled(
        compact_label(&text, width),
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ))
}

fn state(sample: &Sample) -> Line<'static> {
    // Prompt load shows prefill progress with its time left; the badge
    // names the state only.
    // A runtime that stopped answering is unreachable; its last readings are
    // not live, however recent they once were.
    if sample.llm_status == "stale" {
        return Line::from(vec![
            tone_badge(llm_status_tone(&sample.llm_status), "UNREACHABLE"),
            Span::styled(
                format!("  {}", telemetry_age(sample.llm_observed_at)),
                Style::default().fg(MUTED),
            ),
        ]);
    }
    // A quiet state: a dot, or the spinner while work is under way, and the
    // word in the state's colour. Filled badges are kept for trouble.
    let tone = llm_status_tone(&sample.llm_status);
    let glyph = if llm_is_working(&sample.llm_status) {
        activity_frame(sample)
    } else {
        '●'
    };
    let mut line = Line::from(vec![
        Span::styled(format!("{glyph} "), Style::default().fg(tone.color())),
        Span::styled(
            if sample.llm_status == "prefilling"
                && sample.llm_requests.iter().any(|r| {
                    !r.queued
                        && !r.completed
                        && r.prefilled.is_none()
                        && r.output.is_some_and(|n| n > 0)
                })
            {
                "prefilling + generating".into()
            } else {
                sample.llm_status.to_ascii_lowercase()
            },
            Style::default()
                .fg(tone.color())
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    let source = telemetry_source(sample).to_ascii_lowercase();
    if !source.is_empty() {
        line.spans.push(Span::styled(
            format!(" · {source}"),
            Style::default().fg(MUTED),
        ));
    }
    line
}

/// The machine, for the strip's right edge: chip and GPU, its bandwidth,
/// then thermal state and power. Whole fields fit or drop, bandwidth first.
fn machine(sample: &Sample, width: usize) -> Line<'static> {
    let chip = Some(Span::styled(
        hardware_parts(sample).join(" · "),
        Style::default().fg(MUTED),
    ));
    let bandwidth = crate::chip_facts::of_sample(sample)
        .map(|bandwidth| Span::styled(bandwidth.label(), Style::default().fg(MUTED)));
    let news = thermal_note(sample).is_some();
    let thermal = thermal_reading(sample).map(|thermal| {
        let color = if sample
            .correlation
            .impact(CorrelationCause::Thermal)
            .is_some()
        {
            Tone::Unusual.color()
        } else if news {
            YELLOW
        } else {
            MUTED
        };
        Span::styled(thermal, Style::default().fg(color))
    });
    let join = |fields: &[&Option<Span<'static>>]| {
        let mut line = Line::default();
        for field in fields.iter().filter_map(|field| field.as_ref()) {
            if !line.spans.is_empty() {
                line.spans
                    .push(Span::styled(" · ", Style::default().fg(DIM)));
            }
            line.spans.push(field.clone());
        }
        line
    };
    // The fullest set that fits. Thermal news outranks everything; a normal
    // reading goes before the chip's bandwidth, which goes before the chip.
    // The bandwidth never shows without the chip it belongs to.
    let none = None;
    let candidates: Vec<Vec<&Option<Span<'static>>>> = if news {
        vec![
            vec![&chip, &bandwidth, &thermal],
            vec![&chip, &thermal],
            vec![&thermal],
        ]
    } else {
        vec![
            vec![&chip, &bandwidth, &thermal],
            vec![&chip, &bandwidth],
            vec![&chip],
            // A normal reading alone says nothing worth the room.
            vec![&none],
        ]
    };
    candidates
        .iter()
        .map(|fields| join(fields))
        .find(|line| line.width() <= width)
        .unwrap_or_default()
}

/// What the runtime uses of the machine, for the verdict row's right edge:
/// GPU memory against its limit, the runtime's memory and its CPU.
pub(crate) fn usage(sample: &Sample, width: usize) -> Line<'static> {
    let insight = &sample.correlation;
    let mut fields: Vec<Vec<Span<'static>>> = gpu_memory_meter(sample).into_iter().collect();
    if sample.llm_count > 0 {
        fields.push(vec![
            Span::styled("LLM ", Style::default().fg(MUTED)),
            Span::styled(
                bytes(sample.runtime_memory()),
                Style::default().fg(Color::White),
            ),
        ]);
        fields.push(match insight.impact(CorrelationCause::Cpu) {
            Some(note) => vec![Span::styled(
                note.trim_start_matches("runtime ").to_owned(),
                Style::default().fg(Tone::Unusual.color()),
            )],
            None => vec![
                Span::styled("CPU ", Style::default().fg(MUTED)),
                Span::styled(
                    format!("{:.0}%", sample.llm_cpu),
                    Style::default().fg(Color::White),
                ),
            ],
        });
    }
    // The least telling field goes first: CPU, then the runtime's memory.
    let mut line = Line::default();
    for field in fields {
        let separator = usize::from(!line.spans.is_empty()) * 3;
        let field_width: usize = field.iter().map(Span::width).sum();
        if line.width() + separator + field_width > width {
            break;
        }
        if separator > 0 {
            line.spans
                .push(Span::styled(" · ", Style::default().fg(DIM)));
        }
        line.spans.extend(field);
    }
    line
}

/// The runtime strip: one row with what runs and its state at the left and
/// the machine it runs on at the right. No box: the panels below have theirs.
fn strip(frame: &mut Frame, area: Rect, sample: &Sample, history: &request_history::History) {
    let width = usize::from(area.width);
    // State and provenance are reserved before even a long model name.
    let status = state(sample);
    let mut left_width = width.saturating_sub(status.width() + 3);
    let name = identity(sample, left_width.saturating_sub(1));
    let mut left = Line::from(Span::raw(" "));
    left.spans.extend(name.spans);
    left.spans.push(Span::raw("  "));
    left.spans.extend(status.spans);
    // Counters the prompt panel lacks, whole fields only: they are about the
    // request, so they outrank the machine's name for the room. With two
    // sessions in the server, what each is doing, its letter in its colour.
    if let Some(parts) = session_parts(sample, history) {
        for part in parts {
            let (letter, rest) = part.split_once(' ').unwrap_or((part.as_str(), ""));
            let field = Line::from(vec![
                Span::styled(" · ", Style::default().fg(MUTED)),
                Span::styled(
                    letter.to_owned(),
                    Style::default()
                        .fg(crate::sessions::color(letter))
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" {rest}"), Style::default().fg(MUTED)),
            ]);
            if left.width() + field.width() + 2 > width {
                break;
            }
            left.spans.extend(field.spans);
        }
    } else if !prompt_panel_covers(sample, history) {
        for part in work_parts(sample, history)
            .into_iter()
            .filter(|part| !part.ends_with('—'))
        {
            let field = format!(" · {part}");
            if left.width() + Line::from(field.as_str()).width() + 2 > width {
                break;
            }
            left.spans
                .push(Span::styled(field, Style::default().fg(MUTED)));
        }
    }
    left_width = left.width();
    let right = machine(sample, width.saturating_sub(left_width + 3));
    frame.render_widget(
        Paragraph::new(left),
        Rect::new(area.x, area.y, area.width, 1),
    );
    let right_width = right.width() as u16 + 1;
    if right_width > 1 {
        frame.render_widget(
            Paragraph::new(right),
            Rect::new(area.right() - right_width, area.y, right_width - 1, 1),
        );
    }
}

/// GPU memory against its limit as a small meter, graded as it nears full:
/// the Metal working set filling up is what slows generation.
fn gpu_memory_meter(sample: &Sample) -> Option<Vec<Span<'static>>> {
    // Against the limit the memory legend marks, not the driver's current
    // allocation, which grows with use and would read near full.
    let (used, total) = if sample.has_discrete_gpus() {
        gpu::memory_totals(&sample.gpus)?
    } else {
        (
            sample.gpu_in_use?,
            crate::memory_composition::gpu_limit(sample)?,
        )
    };
    if total == 0 {
        return None;
    }
    let percent = used as f64 * 100.0 / total as f64;
    let color = if percent >= 97.0 {
        RED
    } else if percent >= 90.0 {
        YELLOW
    } else {
        CYAN
    };
    Some(vec![
        Span::styled(
            if sample.has_discrete_gpus() {
                "VRAM "
            } else {
                "GPU mem "
            },
            Style::default().fg(MUTED),
        ),
        // The memory panel's GPU bar, in small: the same fill colour.
        Span::styled(
            meter_cells(percent, 5),
            Style::default()
                .fg(if color == CYAN && !sample.has_discrete_gpus() {
                    crate::memory_headroom::gpu_fill()
                } else {
                    color
                })
                .bg(EDGE),
        ),
        Span::styled(
            format!(" {} / {}", bytes(used), bytes(total)),
            Style::default().fg(color),
        ),
    ])
}

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    sample: &Sample,
    history: &request_history::History,
) {
    if area.height < 5 {
        strip(frame, area, sample, history);
        return;
    }
    let width = usize::from(area.width.saturating_sub(2));
    let wide = width >= 130;
    let tone = llm_status_tone(&sample.llm_status);
    let footer = if wide {
        let mut parts = Vec::new();
        if let Some(memory) = &sample.process_memory {
            parts.push(format!("OS peak {}", bytes(memory.peak)));
            if let Some(growth) = sample.process_memory_growth {
                parts.push(format!("growth {}", signed_rate(growth)));
            }
        }
        if let Some(version) = &sample.mlx.version {
            parts.push(format!("MLX {version}"));
        }
        fitted_parts(parts, width.saturating_sub(2))
    } else {
        fitted_parts(
            gpu_memory(sample)
                .into_iter()
                .chain([format!("comp {}", compressed_memory_label(sample))])
                .chain(
                    (sample.llm_count > 0)
                        .then(|| format!("local {}", process_count_label(sample))),
                ),
            width.saturating_sub(2),
        )
    };
    let mut block = card_block(Line::default(), tone);
    if !footer.is_empty() {
        block = block.title_bottom(plain(format!(" {footer} "), MUTED));
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }

    let gap = 2;
    let widths = if wide {
        let available = inner.width.saturating_sub(gap * 2);
        let first = available / 3;
        vec![first, first, available - first * 2]
    } else {
        let available = inner.width.saturating_sub(gap);
        let first = available * 55 / 100;
        vec![first, available - first]
    };
    let mut columns = Vec::new();
    let mut x = inner.x;
    for width in widths {
        columns.push(Rect::new(x, inner.y, width, inner.height));
        x += width + gap;
    }
    let runtime_width = usize::from(columns[0].width);
    frame.render_widget(
        Paragraph::new(vec![
            identity(sample, runtime_width),
            state(sample),
            plain(
                fitted_parts(work_parts(sample, history), runtime_width),
                Color::White,
            ),
        ]),
        columns[0],
    );
    let hardware_width = usize::from(columns[1].width);
    let hardware_lines = if wide {
        vec![
            plain(fitted_parts(hardware_parts(sample), hardware_width), BLUE),
            plain(
                fitted_parts(
                    [
                        ram(sample),
                        format!("comp {}", compressed_memory_label(sample)),
                    ],
                    hardware_width,
                ),
                Color::White,
            ),
            plain(
                gpu_memory(sample).unwrap_or_else(|| "GPU mem —".into()),
                MUTED,
            ),
        ]
    } else {
        vec![
            plain(fitted_parts(hardware_parts(sample), hardware_width), BLUE),
            plain(
                fitted_parts([ram(sample), rss(sample)], hardware_width),
                Color::White,
            ),
            plain(
                fitted_parts(
                    thermal_note(sample).into_iter().chain([cpu(sample)]),
                    hardware_width,
                ),
                MUTED,
            ),
        ]
    };
    frame.render_widget(Paragraph::new(hardware_lines), columns[1]);
    if wide {
        let process_width = usize::from(columns[2].width);
        let footprint = sample
            .process_memory
            .as_ref()
            .map(|memory| {
                format!(
                    "PID {} · OS footprint {}",
                    memory.pid,
                    bytes(memory.footprint)
                )
            })
            .unwrap_or_else(|| "OS footprint —".into());
        frame.render_widget(
            Paragraph::new(vec![
                plain(
                    fitted_parts(
                        [
                            format!("local {}", process_count_label(sample)),
                            cpu(sample),
                            rss(sample),
                        ],
                        process_width,
                    ),
                    Color::White,
                ),
                plain(compact_label(&footprint, process_width), MUTED),
                plain(fitted_parts(thermal_parts(sample), process_width), MUTED),
            ]),
            columns[2],
        );
    }
}

#[cfg(test)]
#[path = "tests/model_dashboard.rs"]
mod tests;
