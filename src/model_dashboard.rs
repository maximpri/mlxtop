// SPDX-License-Identifier: MIT
//! A dense system strip: runtime identity, workload and host facts share one border.
use crate::domain::{CorrelationCause, Sample, Tone};
use crate::formatting::{
    activity_frame, bytes, compact_label, compact_tokens, compressed_memory_label,
    llm_context_label, llm_is_working, llm_runtime_label, optional_tokens, process_count_label,
    signed_rate, telemetry_age, telemetry_source,
};
use crate::theme::{
    card_block, llm_status_tone, stipple_meter, tone_badge, BLUE, CYAN, DIM, MUTED, RED, YELLOW,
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
    vec![
        format!("prompt {}", optional_tokens(sample.llm_prompt_tokens)),
        format!("out {}", optional_tokens(sample.llm_output_tokens)),
        format!("context {}", llm_context_label(sample)),
    ]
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

/// Whether the runtime lists more than one request in the server now. One
/// request's prompt, output and context would then describe only one of
/// them, so the strip says none: the sessions panel names who does what.
fn several_requests(sample: &Sample) -> bool {
    sample
        .llm_requests
        .iter()
        .filter(|request| !request.completed)
        .count()
        > 1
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

/// Display bands only. Throttling is established independently by the OS.
fn temperature_grade(c: u64) -> (usize, Color) {
    match c {
        0..=44 => (1, BLUE),
        45..=59 => (2, BLUE),
        60..=74 => (3, crate::theme::GREEN),
        75..=84 => (4, YELLOW),
        _ => (5, RED),
    }
}

fn compact_grade(c: u64) -> String {
    let filled = temperature_grade(c).0;
    format!("{}{}", "▰".repeat(filled), "▱".repeat(5 - filled))
}

fn thermal_note(sample: &Sample) -> Option<String> {
    if let Some((text, c)) = sample.temperatures() {
        let grade = compact_grade(c);
        return Some(if sample.thermal_state.limited() {
            format!("thermal {} · {text} {grade}", sample.thermal)
        } else {
            format!("{text} {grade}")
        });
    }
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
    if sample.ane_active == Some(true) {
        parts.push("ANE active".into());
    }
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
        // What sets this serving apart: `engram Q8_0 · loop ×3`.
        std::iter::once(llm_runtime_label(sample))
            .chain(std::iter::once(sample.llm_model.clone()))
            .chain(crate::model_variant::labels(&sample.model))
            .collect::<Vec<_>>()
            .join(" · ")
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
    let unusual = sample
        .correlation
        .impact(CorrelationCause::Thermal)
        .is_some();
    let news = sample.thermal_news();
    let color = if unusual {
        Tone::Unusual.color()
    } else if news {
        YELLOW
    } else {
        MUTED
    };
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
    if let Some((_, hottest)) = sample.sensors().max_by_key(|(_, c)| *c) {
        let mut meters = Line::default();
        let limited = sample.thermal_state.limited();

        // Keep CPU at the right edge directly over the CPU usage meter.
        for (name, c) in sample.sensors().rev() {
            if !meters.spans.is_empty() {
                meters
                    .spans
                    .push(Span::styled(" · ", Style::default().fg(DIM)));
            }
            let (grade, band) = temperature_grade(c);
            let tint = if unusual {
                Tone::Unusual.color()
            } else if name == "GPU" && gpu::heat_limited(&sample.gpus) {
                RED
            } else {
                band
            };
            meters
                .spans
                .push(Span::styled(format!("{name} "), Style::default().fg(MUTED)));
            meters.spans.push(Span::styled(
                sample.temperature_unit.format(c),
                Style::default().fg(tint),
            ));
            meters.spans.push(Span::raw(" "));
            meters
                .spans
                .extend(stipple_meter(grade as f64 * 20.0, 5, tint));
        }
        let power = sample.system_power_mw.map(|mw| {
            Span::styled(
                format!("{:.0} W", mw as f64 / 1000.0),
                Style::default().fg(MUTED),
            )
        });
        let warning = limited.then(|| {
            Span::styled(
                format!("thermal {}", sample.thermal),
                Style::default().fg(color),
            )
        });
        for mut prefix in [
            join(&[&chip, &bandwidth, &power, &warning]),
            join(&[&chip, &power, &warning]),
            join(&[&power, &warning]),
            join(&[&warning]),
        ] {
            if !prefix.spans.is_empty() {
                prefix
                    .spans
                    .push(Span::styled(" · ", Style::default().fg(DIM)));
            }
            if prefix.width() + meters.width() <= width {
                prefix.spans.extend(meters.spans);
                return prefix;
            }
        }
        let compact = warning.unwrap_or_else(|| {
            Span::styled(
                format!(
                    "{} {}",
                    sample.temperature_unit.format(hottest),
                    compact_grade(hottest)
                ),
                Style::default().fg(temperature_grade(hottest).1),
            )
        });
        return if compact.width() <= width {
            Line::from(compact)
        } else {
            Line::default()
        };
    }
    let thermal =
        thermal_reading(sample).map(|text| Span::styled(text, Style::default().fg(color)));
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

/// The number counts one core as 100%. Only the meter uses total capacity.
fn cpu_field(sample: &Sample, width: usize) -> Vec<Span<'static>> {
    let impact = sample.correlation.impact(CorrelationCause::Cpu);
    let mut field = match impact {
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
    };
    let Some(capacity) = sample.cpu_capacity.filter(|_| sample.llm_cpu.is_finite()) else {
        return field;
    };
    let label = field.iter().map(Span::width).sum::<usize>();
    if width < label + 6 {
        return field;
    }
    let share = sample.llm_cpu / capacity.get() as f64;
    let color = if impact.is_some() {
        Tone::Unusual.color()
    } else if share >= 90.0 {
        RED
    } else if share >= 75.0 {
        YELLOW
    } else {
        CYAN
    };
    if impact.is_none() {
        let value_width = sample
            .cpu_celsius
            .map(|c| sample.temperature_unit.format(c).chars().count())
            .unwrap_or(4);
        let padding = value_width
            .saturating_sub(field[1].width())
            .min(width - label - 6);
        field[0].content.to_mut().push_str(&" ".repeat(padding));
        field[1].style = Style::default().fg(color);
    }
    field.push(Span::raw(" "));
    field.extend(stipple_meter(share, 5, color));
    field
}

/// What the runtime uses of the machine, for the verdict row's right edge:
/// GPU memory against its limit, the runtime's memory and its CPU.
pub(crate) fn usage(sample: &Sample, width: usize) -> Line<'static> {
    let mut fields: Vec<Vec<Span<'static>>> = gpu_memory_meter(sample).into_iter().collect();
    if sample.llm_count > 0 {
        let memory = vec![
            Span::styled("LLM ", Style::default().fg(MUTED)),
            Span::styled(
                bytes(sample.runtime_memory()),
                Style::default().fg(Color::White),
            ),
        ];
        let gpu_width = fields.iter().flatten().map(Span::width).sum::<usize>();
        let memory_width = memory.iter().map(Span::width).sum::<usize>();
        let separator = if fields.is_empty() { 0 } else { 3 };
        let room = width.saturating_sub(gpu_width + separator);
        let full_cpu = cpu_field(sample, room);
        let cpu_width = full_cpu.iter().map(Span::width).sum::<usize>();
        // Keep both meters in a compact strip if the memory total won't fit between them.
        if sample.cpu_capacity.is_some() && room >= cpu_width && room < memory_width + 3 + cpu_width
        {
            fields.push(full_cpu);
        } else {
            fields.push(memory);
            fields.push(cpu_field(sample, room.saturating_sub(memory_width + 3)));
        }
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
    // Keep room for a compact reading alongside long model names.
    let reserve = if width >= 100 && sample.temperatures().is_some() {
        15
    } else {
        0
    };
    let mut left_width = width.saturating_sub(status.width() + 3 + reserve);
    let name = identity(sample, left_width.saturating_sub(1));
    let mut left = Line::from(Span::raw(" "));
    left.spans.extend(name.spans);
    left.spans.push(Span::raw("  "));
    left.spans.extend(status.spans);
    // Counters the prompt panel lacks, whole fields only: they are about the
    // one request in the server, so they outrank the machine's name for the
    // room. With several requests the strip names none of them: who does
    // what is the sessions panel's, and the machine keeps its place.
    if !several_requests(sample) && !prompt_panel_covers(sample, history) {
        for part in work_parts(sample, history)
            .into_iter()
            .filter(|part| !part.ends_with('—'))
        {
            let field = format!(" · {part}");
            if left.width() + Line::from(field.as_str()).width() + 2 + reserve > width {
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
    let fill = if color == CYAN && !sample.has_discrete_gpus() {
        crate::memory_headroom::gpu_fill()
    } else {
        color
    };
    let mut spans = vec![Span::styled(
        if sample.has_discrete_gpus() {
            "VRAM "
        } else {
            "GPU mem "
        },
        Style::default().fg(MUTED),
    )];
    // The memory panel's GPU bar, in small: stippled empty track.
    spans.push(Span::styled(
        format!("{} / {} ", bytes(used), bytes(total)),
        Style::default().fg(color),
    ));
    spans.extend(stipple_meter(percent, 5, fill));
    Some(spans)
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
