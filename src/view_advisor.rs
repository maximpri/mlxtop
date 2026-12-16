// SPDX-License-Identifier: MIT
//! Advisor view (`4 Advisor`): focuses strictly on the active model on this
//! server and how combinations of weight quantization (`w`), context window
//! (`c`), KV cache precision (`k`), and concurrent slots (`n`) fit and perform
//! across all 17 supported inference engines.
use crate::advisor::{
    AdviceImpact, AdviceItem, AdvisorFocus, AdvisorReport, ComboEval, ConcurrencyRow,
    ContextMatrixRow, EngineKind, FitGrade, KvImpactRow, QuantImpactRow, TuningScenario,
    CONCURRENCY_PRESETS,
};
use crate::app::App;
use crate::formatting::{bytes, compact_tokens};
use crate::theme::{
    draw_canvas_panel, heading_span, stipple_meter, BLUE, CYAN, DIM, GREEN, MUTED, PANEL, RED,
    SELECTED_ROW, YELLOW,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

impl App {
    pub(crate) fn draw_advisor(&self, frame: &mut Frame, area: Rect) {
        if area.width < 20 || area.height < 6 {
            return;
        }
        let limits = crate::limits::of(&self.collector);
        let report = AdvisorReport::build(&self.collector.current, &limits, &self.advisor);

        let top_height = if area.height >= 26 { 5 } else { 4 };
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(top_height), Constraint::Min(4)])
            .split(area);

        draw_server_banner(frame, rows[0], &report);

        if rows[1].width >= 106 {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(rows[1]);
            draw_combinations_column(frame, cols[0], &report);
            if !report.scenarios.is_empty() && cols[1].height >= 22 {
                let scenario_h = if cols[1].height >= 30 { 13 } else { 10 };
                let right = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(scenario_h), Constraint::Min(10)])
                    .split(cols[1]);
                draw_scenarios_panel(frame, right[0], &report);
                draw_advice_column(
                    frame,
                    right[1],
                    &report,
                    self.advisor.scroll,
                    &self.advisor.max_scroll,
                );
            } else {
                draw_advice_column(
                    frame,
                    cols[1],
                    &report,
                    self.advisor.scroll,
                    &self.advisor.max_scroll,
                );
            }
        } else {
            let combo_rows = if report.active_model.is_some() {
                (report.context_matrix.len() as u16 + 4).min(rows[1].height / 2 + 2)
            } else {
                6
            };
            let stacked = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(combo_rows.max(5)), Constraint::Min(4)])
                .split(rows[1]);
            draw_combinations_column(frame, stacked[0], &report);
            draw_advice_column(
                frame,
                stacked[1],
                &report,
                self.advisor.scroll,
                &self.advisor.max_scroll,
            );
        }
    }
}

fn draw_server_banner(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    let engine = report.engine;
    let total_engines = EngineKind::ALL.len();
    let engine_pos = engine.index() + 1;
    let live_tag = if report.engine_is_live {
        "live"
    } else {
        "preview"
    };

    let subtitle = match &report.active_model {
        Some(model) => match &model.quantization {
            Some(quant) => format!("  {} ({quant})", model.name),
            None => format!("  {}", model.name),
        },
        None => "  no model loaded".into(),
    };

    let hw_reading = match report.budget.peak_gb_s {
        Some(peak) => format!(
            "{} · {:.0} GB/s · budget {} ({})",
            report.budget.chip_label,
            peak,
            bytes(report.budget.budget_bytes),
            report.budget.budget_source
        ),
        None => format!(
            "{} · budget {} ({})",
            report.budget.chip_label,
            bytes(report.budget.budget_bytes),
            report.budget.budget_source
        ),
    };

    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            heading_span("advisor"),
            Span::styled(subtitle, Style::default().fg(MUTED)),
        ]),
        Some(Line::from(Span::styled(
            hw_reading,
            Style::default().fg(MUTED),
        ))),
        None,
    );
    if inner.height == 0 || inner.width < 12 {
        return;
    }

    let sep = || Span::styled(" · ", Style::default().fg(DIM));
    let pill =
        |focused: bool, label: &str, value: String, value_color: Color| -> Vec<Span<'static>> {
            if focused {
                vec![Span::styled(
                    format!(" ↕ {label} {value} "),
                    Style::default()
                        .fg(Color::Black)
                        .bg(CYAN)
                        .add_modifier(Modifier::BOLD),
                )]
            } else {
                vec![
                    Span::styled(format!("{label} "), Style::default().fg(MUTED)),
                    Span::styled(
                        value,
                        Style::default()
                            .fg(value_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]
            }
        };
    let live_quant = report
        .active_model
        .as_ref()
        .and_then(|m| m.quantization.as_deref());
    let quant_label = report
        .quant_choice
        .short_label(engine.quant_family(), live_quant);
    let checked_count = report.selected_scenarios.iter().filter(|on| **on).count();
    let scenario_label = match checked_count {
        0 => "custom".into(),
        1 => report
            .selected_scenarios
            .iter()
            .position(|on| *on)
            .and_then(|i| report.scenarios.get(i))
            .map_or_else(|| "1 goal".into(), |sc| sc.if_label.clone()),
        n => format!("{n} goals"),
    };

    // Row 0: interactive what-if control bar (`←→` moves focus, `↑↓` changes value).
    let mut controls = Vec::new();
    let engine_value = format!(
        "{} ({live_tag} {engine_pos}/{total_engines})",
        engine.label()
    );
    if report.focus == AdvisorFocus::Engine {
        controls.push(Span::styled(
            format!(" ↕ {engine_value} "),
            Style::default()
                .fg(Color::Black)
                .bg(CYAN)
                .add_modifier(Modifier::BOLD),
        ));
    } else {
        controls.push(Span::styled(
            engine.label(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
        controls.push(Span::styled(
            format!(" ({live_tag} {engine_pos}/{total_engines})"),
            Style::default().fg(if report.engine_is_live { GREEN } else { MUTED }),
        ));
    }
    controls.push(sep());
    controls.extend(pill(
        report.focus == AdvisorFocus::Quant,
        "quant",
        quant_label,
        Color::White,
    ));
    controls.push(sep());
    controls.extend(pill(
        report.focus == AdvisorFocus::Context,
        "ctx",
        compact_tokens(report.context_tokens),
        Color::White,
    ));
    controls.push(sep());
    controls.extend(pill(
        report.focus == AdvisorFocus::Kv,
        "kv",
        report.kv_precision.label(engine).to_owned(),
        Color::White,
    ));
    controls.push(sep());
    controls.extend(pill(
        report.focus == AdvisorFocus::Slots,
        "slots",
        report.concurrency.to_string(),
        Color::White,
    ));
    controls.push(sep());
    controls.extend(pill(
        report.focus == AdvisorFocus::Scenario,
        "what-if",
        scenario_label,
        if checked_count > 0 {
            GREEN
        } else {
            Color::White
        },
    ));
    if usize::from(inner.width) >= 122 {
        controls.push(sep());
        controls.push(Span::styled(
            engine.kv_allocation_label(),
            Style::default().fg(MUTED),
        ));
    }
    let mut lines = vec![Line::from(controls)];

    // Row 1: exact stacked memory allocation bar for this model & parameter combo.
    if inner.height >= 2 {
        let total_budget = report.budget.budget_bytes.max(1);
        let bar_cells = usize::from(inner.width).clamp(16, 40) / 2;
        if let Some(eval) = &report.selected_eval {
            let weights_color = match eval.grade {
                FitGrade::Comfortable => CYAN,
                FitGrade::Tight => YELLOW,
                FitGrade::Overflow => RED,
            };
            let w_cells = ((eval.weights_bytes as f64 / total_budget as f64) * bar_cells as f64)
                .round() as usize;
            let s_cells = ((eval.state_bytes as f64 / total_budget as f64) * bar_cells as f64)
                .round() as usize;
            let kv_cells = ((eval.kv_bytes as f64 / total_budget as f64) * bar_cells as f64)
                .round()
                .max(if eval.kv_bytes > 0 { 1.0 } else { 0.0 }) as usize;
            let w_clamped = w_cells.min(bar_cells);
            let s_clamped = s_cells.min(bar_cells.saturating_sub(w_clamped));
            let kv_clamped = kv_cells.min(bar_cells.saturating_sub(w_clamped + s_clamped));
            let free_cells = bar_cells.saturating_sub(w_clamped + s_clamped + kv_clamped);

            let mut spans = vec![
                Span::styled("█".repeat(w_clamped), Style::default().fg(weights_color)),
                Span::styled("█".repeat(s_clamped), Style::default().fg(YELLOW)),
                Span::styled("█".repeat(kv_clamped), Style::default().fg(BLUE)),
                Span::styled("░".repeat(free_cells), Style::default().fg(DIM)),
                Span::raw("  "),
                Span::styled("▪ ", Style::default().fg(weights_color)),
                Span::styled(
                    format!("weights {}", bytes(eval.weights_bytes)),
                    Style::default().fg(Color::White),
                ),
            ];
            if eval.state_bytes > 0 {
                spans.push(sep());
                spans.push(Span::styled("▪ ", Style::default().fg(YELLOW)));
                spans.push(Span::styled(
                    format!("state {}", bytes(eval.state_bytes)),
                    Style::default().fg(Color::White),
                ));
            }
            let kv_tag = if report.active_model.as_ref().is_some_and(|m| m.kv_measured) {
                "KV"
            } else {
                "KV est"
            };
            spans.push(sep());
            spans.push(Span::styled("▪ ", Style::default().fg(BLUE)));
            spans.push(Span::styled(
                format!("{kv_tag} {}", bytes(eval.kv_bytes)),
                Style::default().fg(Color::White),
            ));
            if report.kv_savings_vs_fp16 > 0 && usize::from(inner.width) >= 96 {
                spans.push(Span::styled(
                    format!(" (-{} vs FP16)", bytes(report.kv_savings_vs_fp16)),
                    Style::default().fg(GREEN),
                ));
            }
            if eval.overhead_bytes > 0 && usize::from(inner.width) >= 134 {
                spans.push(sep());
                spans.push(Span::styled(
                    format!("buf {}", bytes(eval.overhead_bytes)),
                    Style::default().fg(MUTED),
                ));
            }
            if usize::from(inner.width) >= 88 {
                spans.push(sep());
                if eval.headroom_bytes >= 0 {
                    spans.push(Span::styled(
                        format!("{} free", bytes(eval.headroom_bytes as u64)),
                        Style::default().fg(if eval.grade == FitGrade::Comfortable {
                            GREEN
                        } else {
                            YELLOW
                        }),
                    ));
                } else {
                    spans.push(Span::styled(
                        format!("+{} over", bytes(eval.headroom_bytes.unsigned_abs())),
                        Style::default().fg(RED),
                    ));
                }
            }
            lines.push(Line::from(spans));
        } else {
            let mut spans = stipple_meter(0.0, bar_cells, DIM);
            spans.push(Span::raw("  "));
            spans.push(Span::styled(
                format!(
                    "usable budget {} of {} ({})",
                    bytes(report.budget.usable_bytes()),
                    bytes(report.budget.budget_bytes),
                    report.budget.budget_source
                ),
                Style::default().fg(Color::White),
            ));
            if let Some(free_now) = report.budget.headroom_now_bytes {
                spans.push(sep());
                spans.push(Span::styled(
                    format!("free now {}", bytes(free_now)),
                    Style::default().fg(MUTED),
                ));
            }
            lines.push(Line::from(spans));
        }
    }

    // Row 2: verdict headline + live telemetry summary.
    if inner.height >= 3 {
        let (icon, color) = match report.selected_eval.as_ref().map(|e| e.grade) {
            Some(FitGrade::Comfortable) | None => ("✓ ", GREEN),
            Some(FitGrade::Tight) => ("◐ ", YELLOW),
            Some(FitGrade::Overflow) => ("✕ ", RED),
        };
        let mut summary = vec![
            Span::styled(icon, Style::default().fg(color)),
            Span::styled(report.headline.clone(), Style::default().fg(Color::White)),
        ];
        if let Some(live) = &report.live_summary {
            if usize::from(inner.width) >= 104 {
                summary.push(Span::styled("   ", Style::default()));
                summary.push(Span::styled(live.clone(), Style::default().fg(MUTED)));
            }
        }
        lines.push(Line::from(summary));
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

fn draw_combinations_column(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    let subtitle = match &report.active_model {
        Some(model) => format!(
            "  {} · kv {}",
            report
                .quant_choice
                .short_label(report.engine.quant_family(), model.quantization.as_deref()),
            report.kv_precision.label(report.engine)
        ),
        None => "  start a model to explore combinations".into(),
    };
    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            heading_span("parameter combinations"),
            Span::styled(subtitle, Style::default().fg(MUTED)),
        ]),
        Some(Line::from(Span::styled(
            "● fits ≤88%  ◐ tight  ✕ over",
            Style::default().fg(MUTED),
        ))),
        None,
    );
    if inner.height == 0 || inner.width < 24 {
        return;
    }

    let Some(model) = &report.active_model else {
        draw_no_model_state(frame, inner, report);
        return;
    };

    let wide = usize::from(inner.width) >= 72;
    let show_speed = usize::from(inner.width) >= 73;
    let ctx_w: usize = if wide { 12 } else { 11 };
    let cell_w: usize = 11;

    // Section 1: CONTEXT × SLOTS combination grid for this exact model.
    let mut header = vec![Span::styled(
        format!(
            "{:<ctx_w$}",
            if wide { "CTX \\ SLOTS" } else { "CTX \\ SLOT" }
        ),
        Style::default().fg(MUTED),
    )];
    for slots in CONCURRENCY_PRESETS {
        let active = slots == report.concurrency;
        let label = if slots == 1 {
            "1 slot".to_owned()
        } else {
            format!("{slots} slots")
        };
        let label = if active {
            format!("★ {label}")
        } else {
            label
        };
        header.push(Span::styled(
            format!("{label:<cell_w$}"),
            if active {
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(MUTED)
            },
        ));
    }
    if show_speed {
        header.push(Span::styled(
            format!("AT {}x · RAM/SPEED", report.concurrency),
            Style::default().fg(MUTED),
        ));
    } else if wide {
        header.push(Span::styled(
            format!("AT {}x", report.concurrency),
            Style::default().fg(MUTED),
        ));
    }

    let mut lines = vec![
        Line::from(header),
        Line::from(Span::styled(
            "─".repeat(usize::from(inner.width).min(98)),
            Style::default().fg(DIM),
        )),
    ];

    let active_slot_idx = CONCURRENCY_PRESETS
        .iter()
        .position(|s| *s == report.concurrency)
        .unwrap_or(0);

    for row in &report.context_matrix {
        lines.push(render_context_row(
            row,
            ctx_w,
            cell_w,
            wide,
            show_speed,
            active_slot_idx,
            report.budget.budget_bytes,
        ));
    }

    // Section 2: Quantization impact on THIS exact model at active (ctx, slots, kv).
    let remaining = usize::from(inner.height).saturating_sub(lines.len());
    if remaining >= 8 {
        lines.push(Line::from(""));
        let q_focused = report.focus == AdvisorFocus::Quant;
        lines.push(Line::from(vec![
            if q_focused {
                Span::styled(
                    "▸ weight quant impact",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                )
            } else {
                heading_span("weight quant impact")
            },
            Span::styled(
                format!(
                    "  {} this model at {} × {} ({})",
                    if q_focused { "[↑↓]" } else { "[w]" },
                    compact_tokens(report.context_tokens),
                    report.concurrency,
                    report.kv_precision.label(report.engine)
                ),
                Style::default().fg(MUTED),
            ),
        ]));
        let max_ctx_hdr = format!("MAX CTX@{}x", report.concurrency);
        let q_header = if wide {
            format!(
                "{:<14}{:<10}{:<10}{:<11}{:<10}{}",
                "QUANT", "WEIGHTS", "TOTAL", max_ctx_hdr, "EST TOK/S", "BUDGET"
            )
        } else {
            format!(
                "{:<12}{:<10}{:<10}{}",
                "QUANT", "WEIGHTS", "TOTAL", max_ctx_hdr
            )
        };
        lines.push(Line::from(Span::styled(
            q_header,
            Style::default().fg(MUTED),
        )));
        for q_row in &report.quant_impact {
            if lines.len() >= usize::from(inner.height) {
                break;
            }
            lines.push(render_quant_row(q_row, wide));
        }
    }

    // Section 3: KV cache precision impact on THIS model at active (quant, ctx, slots).
    let remaining = usize::from(inner.height).saturating_sub(lines.len());
    if remaining >= 5 {
        lines.push(Line::from(""));
        let kv_focused = report.focus == AdvisorFocus::Kv;
        let kv_hint = if kv_focused { "[↑↓]" } else { "[k]" };
        let kv_note = if model.kv_measured {
            format!(
                "  {kv_hint} measured {:.1} KiB/tok (FP16 eq) · {} × {}",
                model.kv_fp16_bytes_per_tok / 1024.0,
                compact_tokens(report.context_tokens),
                report.concurrency
            )
        } else {
            format!(
                "  {kv_hint} estimated KV · {} × {}",
                compact_tokens(report.context_tokens),
                report.concurrency
            )
        };
        lines.push(Line::from(vec![
            if kv_focused {
                Span::styled(
                    "▸ kv cache precision impact",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                )
            } else {
                heading_span("kv cache precision impact")
            },
            Span::styled(kv_note, Style::default().fg(MUTED)),
        ]));
        for kv_row in &report.kv_impact {
            if lines.len() >= usize::from(inner.height) {
                break;
            }
            lines.push(render_kv_row(kv_row, report.concurrency));
        }
    }

    // Section 4: Concurrency throughput vs memory tradeoff (when vertical space allows).
    let remaining = usize::from(inner.height).saturating_sub(lines.len());
    if remaining >= 7 && !report.concurrency_tradeoff.is_empty() {
        lines.push(Line::from(""));
        let s_focused = report.focus == AdvisorFocus::Slots;
        lines.push(Line::from(vec![
            if s_focused {
                Span::styled(
                    "▸ concurrency tradeoff",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                )
            } else {
                heading_span("concurrency tradeoff")
            },
            Span::styled(
                format!(
                    "  {} per-user vs aggregate speed at {} ctx",
                    if s_focused { "[↑↓]" } else { "[n]" },
                    compact_tokens(report.context_tokens)
                ),
                Style::default().fg(MUTED),
            ),
        ]));
        let c_header = if wide {
            format!(
                "{:<10}{:<10}{:<11}{:<12}{}",
                "SLOTS", "TOTAL", "PER USER", "AGGREGATE", "BUDGET"
            )
        } else {
            format!(
                "{:<9}{:<10}{:<11}{}",
                "SLOTS", "TOTAL", "PER USER", "AGGREGATE"
            )
        };
        lines.push(Line::from(Span::styled(
            c_header,
            Style::default().fg(MUTED),
        )));
        for c_row in &report.concurrency_tradeoff {
            if lines.len() >= usize::from(inner.height) {
                break;
            }
            lines.push(render_concurrency_row(c_row, wide));
        }
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

fn draw_no_model_state(frame: &mut Frame, inner: Rect, report: &AdvisorReport) {
    let usable = report.budget.usable_bytes();
    let max_b_4 = usable as f64 / (0.58 * 1e9);
    let max_b_6 = usable as f64 / (0.82 * 1e9);
    let max_b_8 = usable as f64 / (1.06 * 1e9);
    let mut lines = vec![
        Line::from(Span::styled(
            "No live model is currently loaded on this server.",
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "Start a model in any supported engine to see exact Context × Slots, weight",
            Style::default().fg(MUTED),
        )),
        Line::from(Span::styled(
            "quantization, and KV cache precision combinations measured for that model.",
            Style::default().fg(MUTED),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("▪ ", Style::default().fg(CYAN)),
            Span::styled(
                format!("Server budget: {} ", bytes(report.budget.budget_bytes)),
                Style::default().fg(Color::White),
            ),
            Span::styled(
                format!(
                    "({} · {} usable after buffer)",
                    report.budget.budget_source,
                    bytes(usable)
                ),
                Style::default().fg(MUTED),
            ),
        ]),
    ];
    if usable > 0 {
        lines.push(Line::from(vec![
            Span::styled("▪ ", Style::default().fg(GREEN)),
            Span::styled(
                "Weight capacity ceiling: ",
                Style::default().fg(Color::White),
            ),
            Span::styled(
                format!("≤{max_b_4:.0}B @ 4-bit · ≤{max_b_6:.0}B @ 6-bit · ≤{max_b_8:.0}B @ 8-bit"),
                Style::default().fg(MUTED),
            ),
        ]));
    }
    if let Some(peak) = report.budget.peak_gb_s {
        lines.push(Line::from(vec![
            Span::styled("▪ ", Style::default().fg(BLUE)),
            Span::styled(
                format!("Peak bandwidth: {peak:.0} GB/s "),
                Style::default().fg(Color::White),
            ),
            Span::styled(
                format!("(~{:.0} GB/s practical decode)", peak * 0.72),
                Style::default().fg(MUTED),
            ),
        ]));
    }
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

fn render_context_row(
    row: &ContextMatrixRow,
    ctx_w: usize,
    cell_w: usize,
    wide: bool,
    show_speed: bool,
    active_slot_idx: usize,
    budget_bytes: u64,
) -> Line<'static> {
    let prefix = if row.selected { "★ " } else { "  " };
    let ctx_label = format!("{prefix}{}", compact_tokens(row.context_tokens));
    let label_style = if row.selected {
        Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    let mut spans = vec![Span::styled(format!("{ctx_label:<ctx_w$}"), label_style)];

    for (idx, cell) in row.cells.iter().enumerate() {
        let is_active = row.selected && idx == active_slot_idx;
        let (glyph, color, text) = format_combo_cell(cell, budget_bytes);
        let combined = truncate_cell(&format!("{glyph} {text}"), cell_w.saturating_sub(1));
        let padded = format!("{combined:<cell_w$}");
        let rest = padded.strip_prefix(glyph).unwrap_or(&padded).to_owned();
        let glyph_style = if is_active {
            Style::default()
                .fg(color)
                .bg(SELECTED_ROW)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(color)
        };
        let text_style = if is_active {
            Style::default()
                .fg(Color::White)
                .bg(SELECTED_ROW)
                .add_modifier(Modifier::BOLD)
        } else if cell.grade == FitGrade::Overflow {
            Style::default().fg(DIM)
        } else {
            Style::default().fg(Color::White)
        };
        spans.push(Span::styled(glyph.to_owned(), glyph_style));
        spans.push(Span::styled(rest, text_style));
    }

    if wide {
        let active = &row.cells[active_slot_idx];
        let color = match active.grade {
            FitGrade::Comfortable => GREEN,
            FitGrade::Tight => YELLOW,
            FitGrade::Overflow => RED,
        };
        let bar_w = if show_speed { 6 } else { 8 };
        if active.grade == FitGrade::Overflow {
            spans.extend(stipple_meter(100.0, bar_w, RED));
            spans.push(Span::styled(
                if show_speed { " over spill" } else { " over" },
                Style::default().fg(RED),
            ));
        } else {
            spans.extend(stipple_meter(active.budget_pct, bar_w, color));
            spans.push(Span::styled(
                format!(" {:>3.0}%", active.budget_pct.min(999.0)),
                Style::default().fg(if row.selected { Color::White } else { MUTED }),
            ));
            if show_speed {
                if let Some(tps) = active.est_tps {
                    spans.push(Span::styled(
                        format!(" ~{tps:.0}t/s"),
                        Style::default().fg(if row.selected { CYAN } else { MUTED }),
                    ));
                }
            }
        }
    }

    Line::from(spans)
}

fn format_combo_cell(eval: &ComboEval, budget_bytes: u64) -> (&'static str, Color, String) {
    match eval.grade {
        FitGrade::Comfortable => (
            "●",
            GREEN,
            format!("{:.1}G", eval.total_bytes as f64 / (1u64 << 30) as f64),
        ),
        FitGrade::Tight => (
            "◐",
            YELLOW,
            format!("{:.1}G", eval.total_bytes as f64 / (1u64 << 30) as f64),
        ),
        FitGrade::Overflow => {
            let over = eval.total_bytes.saturating_sub(budget_bytes);
            let over_gib = over as f64 / (1u64 << 30) as f64;
            let text = if over_gib >= 0.5 {
                format!("+{over_gib:.1}G")
            } else {
                "over".into()
            };
            ("✕", RED, text)
        }
    }
}

fn render_quant_row(row: &QuantImpactRow, wide: bool) -> Line<'static> {
    let prefix = if row.selected { "★ " } else { "  " };
    let name_w: usize = if wide { 14 } else { 12 };
    let label = truncate_cell(&format!("{prefix}{}", row.label), name_w.saturating_sub(1));
    let name_style = if row.selected {
        Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    let grade_color = match row.eval.grade {
        FitGrade::Comfortable => GREEN,
        FitGrade::Tight => YELLOW,
        FitGrade::Overflow => RED,
    };
    let max_ctx_text = if row.max_context > 0 {
        compact_tokens(row.max_context)
    } else {
        "over".into()
    };
    let max_ctx_color = if row.max_context == 0 {
        RED
    } else if row.eval.grade == FitGrade::Overflow {
        YELLOW
    } else {
        grade_color
    };
    let mut spans = vec![
        Span::styled(format!("{label:<name_w$}"), name_style),
        Span::styled(
            format!("{:<10}", bytes(row.eval.weights_bytes)),
            Style::default().fg(MUTED),
        ),
        Span::styled(
            format!("{:<10}", bytes(row.eval.total_bytes)),
            Style::default().fg(if row.eval.grade == FitGrade::Overflow {
                RED
            } else {
                Color::White
            }),
        ),
        Span::styled(
            format!("{max_ctx_text:<11}"),
            Style::default().fg(max_ctx_color),
        ),
    ];
    if wide {
        let speed_text = if row.eval.grade == FitGrade::Overflow {
            "spill".into()
        } else {
            row.eval
                .est_tps
                .map_or_else(|| "—".into(), |tps| format!("~{tps:.0} t/s"))
        };
        spans.push(Span::styled(
            format!("{speed_text:<10}"),
            Style::default().fg(if row.eval.grade == FitGrade::Overflow {
                DIM
            } else {
                Color::White
            }),
        ));
        if row.eval.grade == FitGrade::Overflow {
            spans.extend(stipple_meter(100.0, 8, RED));
            spans.push(Span::styled(" over", Style::default().fg(RED)));
        } else {
            spans.extend(stipple_meter(row.eval.budget_pct, 8, grade_color));
            spans.push(Span::styled(
                format!(" {:>3.0}%", row.eval.budget_pct.min(999.0)),
                Style::default().fg(MUTED),
            ));
        }
    }
    Line::from(spans)
}

fn render_kv_row(row: &KvImpactRow, concurrency: u8) -> Line<'static> {
    let (mark, mark_color) = if row.selected {
        ("★ ", CYAN)
    } else {
        ("▪ ", BLUE)
    };
    let delta = if row.saved_vs_fp16 > 0 {
        format!("-{} vs FP16", bytes(row.saved_vs_fp16))
    } else {
        "baseline".into()
    };
    let cap = if row.max_context > 0 {
        format!(
            "max ctx {} @{concurrency}x",
            compact_tokens(row.max_context)
        )
    } else {
        "over budget".into()
    };
    Line::from(vec![
        Span::styled(mark, Style::default().fg(mark_color)),
        Span::styled(
            format!("{:<9}", row.label),
            if row.selected {
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            },
        ),
        Span::styled(
            format!("{:<11}", bytes(row.kv_bytes)),
            Style::default().fg(Color::White),
        ),
        Span::styled(
            format!("{delta:<19} "),
            Style::default().fg(if row.saved_vs_fp16 > 0 { GREEN } else { MUTED }),
        ),
        Span::styled(cap, Style::default().fg(MUTED)),
    ])
}

fn render_concurrency_row(row: &ConcurrencyRow, wide: bool) -> Line<'static> {
    let prefix = if row.selected { "★ " } else { "  " };
    let slots_label = format!("{prefix}{}x", row.slots);
    let slots_w: usize = if wide { 10 } else { 9 };
    let grade_color = match row.eval.grade {
        FitGrade::Comfortable => GREEN,
        FitGrade::Tight => YELLOW,
        FitGrade::Overflow => RED,
    };
    let per_user = if row.eval.grade == FitGrade::Overflow {
        "spill".into()
    } else {
        row.eval
            .est_tps
            .map_or_else(|| "—".into(), |tps| format!("~{tps:.0} t/s"))
    };
    let aggregate = if row.eval.grade == FitGrade::Overflow {
        "—".into()
    } else {
        row.aggregate_tps
            .map_or_else(|| "—".into(), |tps| format!("~{tps:.0} t/s"))
    };
    let mut spans = vec![
        Span::styled(
            format!("{slots_label:<slots_w$}"),
            if row.selected {
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            },
        ),
        Span::styled(
            format!("{:<10}", bytes(row.eval.total_bytes)),
            Style::default().fg(if row.eval.grade == FitGrade::Overflow {
                RED
            } else {
                Color::White
            }),
        ),
        Span::styled(
            format!("{per_user:<11}"),
            Style::default().fg(if row.eval.grade == FitGrade::Overflow {
                DIM
            } else {
                Color::White
            }),
        ),
        Span::styled(
            format!("{aggregate:<12}"),
            Style::default().fg(if row.eval.grade == FitGrade::Overflow {
                DIM
            } else {
                CYAN
            }),
        ),
    ];
    if wide {
        if row.eval.grade == FitGrade::Overflow {
            spans.extend(stipple_meter(100.0, 8, RED));
            spans.push(Span::styled(" over", Style::default().fg(RED)));
        } else {
            spans.extend(stipple_meter(row.eval.budget_pct, 8, grade_color));
            spans.push(Span::styled(
                format!(" {:>3.0}%", row.eval.budget_pct.min(999.0)),
                Style::default().fg(MUTED),
            ));
        }
    }
    Line::from(spans)
}

fn draw_scenarios_panel(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    let focused = report.focus == AdvisorFocus::Scenario;
    let checked_count = report.selected_scenarios.iter().filter(|on| **on).count();
    let subtitle = format!("  this model on {}", bytes(report.budget.budget_bytes));
    let right_hint = if focused {
        if checked_count > 0 {
            format!("★ {checked_count} on · ↑↓ · Space/Enter")
        } else {
            "↑↓ move · Space/Enter toggle".into()
        }
    } else if checked_count > 0 {
        format!("★ {checked_count} active · [s] or ←→")
    } else {
        "multi-select · [s] or ←→".into()
    };
    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            if focused {
                Span::styled(
                    "▸ what-if scenarios",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                )
            } else {
                heading_span("what-if scenarios")
            },
            Span::styled(subtitle, Style::default().fg(MUTED)),
        ]),
        Some(Line::from(Span::styled(
            right_hint,
            Style::default().fg(if focused || checked_count > 0 {
                CYAN
            } else {
                MUTED
            }),
        ))),
        None,
    );
    if inner.height == 0 || inner.width < 24 {
        return;
    }

    let width = usize::from(inner.width);
    let label_w: usize = 13;
    let recipe_w = width.saturating_sub(6 + label_w + 2);
    let has_footer = usize::from(inner.height) >= report.scenarios.len() * 2 + 2;
    let list_budget = if has_footer {
        usize::from(inner.height).saturating_sub(2)
    } else {
        usize::from(inner.height)
    };
    let mut lines: Vec<Line> = Vec::new();
    for (idx, sc) in report.scenarios.iter().enumerate() {
        let checked = report.selected_scenarios.get(idx).copied().unwrap_or(false);
        let is_cursor = focused && report.scenario_cursor == idx;
        if lines.len() >= list_budget {
            break;
        }
        lines.push(render_scenario_if(
            sc, label_w, recipe_w, checked, is_cursor,
        ));
        if lines.len() >= list_budget {
            break;
        }
        lines.push(render_scenario_else(sc, label_w, recipe_w, is_cursor));
    }

    if has_footer {
        lines.push(Line::from(Span::styled(
            "─".repeat(width.min(98)),
            Style::default().fg(DIM),
        )));
        if let Some(combined) = &report.combined_scenario {
            let grade_color = match combined.grade {
                FitGrade::Comfortable => GREEN,
                FitGrade::Tight => YELLOW,
                FitGrade::Overflow => RED,
            };
            let prefix = if combined.count == 1 {
                "★ ACTIVE: ".to_owned()
            } else {
                format!("★ COMBINED ({}): ", combined.count)
            };
            let summary = truncate_cell(
                &combined.summary,
                width.saturating_sub(prefix.chars().count()),
            );
            lines.push(Line::from(vec![
                Span::styled(
                    prefix,
                    Style::default()
                        .fg(grade_color)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    summary,
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
        } else {
            let hint = truncate_cell(
                "  Toggle 1+ goals with Space / Enter to combine parameters",
                width,
            );
            lines.push(Line::from(Span::styled(hint, Style::default().fg(MUTED))));
        }
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

fn render_scenario_if(
    sc: &TuningScenario,
    label_w: usize,
    recipe_w: usize,
    checked: bool,
    is_cursor: bool,
) -> Line<'static> {
    let arrow_color = match sc.grade {
        FitGrade::Comfortable => GREEN,
        FitGrade::Tight => YELLOW,
        FitGrade::Overflow => RED,
    };
    let label = truncate_cell(&sc.if_label, label_w.saturating_sub(1));
    let recipe = truncate_cell(&sc.then_recipe, recipe_w);
    let bg = if is_cursor { SELECTED_ROW } else { PANEL };
    let (box_glyph, box_color) = if checked {
        ("[✓] ", GREEN)
    } else {
        ("[ ] ", DIM)
    };
    Line::from(vec![
        Span::styled(
            if is_cursor { "▸ " } else { "  " },
            Style::default()
                .fg(CYAN)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            box_glyph,
            Style::default()
                .fg(box_color)
                .bg(bg)
                .add_modifier(if checked {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
        Span::styled(
            format!("{label:<label_w$}"),
            Style::default()
                .fg(if checked || is_cursor {
                    Color::White
                } else {
                    MUTED
                })
                .bg(bg)
                .add_modifier(if checked || is_cursor {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
        Span::styled("→ ", Style::default().fg(arrow_color).bg(bg)),
        Span::styled(recipe, Style::default().fg(Color::White).bg(bg)),
    ])
}

fn render_scenario_else(
    sc: &TuningScenario,
    label_w: usize,
    recipe_w: usize,
    is_cursor: bool,
) -> Line<'static> {
    let else_w = label_w.saturating_sub(1);
    let label = truncate_cell(&sc.else_label, else_w.saturating_sub(1));
    let recipe = truncate_cell(&sc.else_recipe, recipe_w);
    let (arrow_color, recipe_color) = if sc.else_overflow {
        (RED, RED)
    } else {
        (DIM, MUTED)
    };
    let bg = if is_cursor { SELECTED_ROW } else { PANEL };
    Line::from(vec![
        Span::styled("  ", Style::default().bg(bg)),
        Span::styled("ELSE ", Style::default().fg(BLUE).bg(bg)),
        Span::styled(
            format!("{label:<else_w$}"),
            Style::default().fg(MUTED).bg(bg),
        ),
        Span::styled("→ ", Style::default().fg(arrow_color).bg(bg)),
        Span::styled(recipe, Style::default().fg(recipe_color).bg(bg)),
    ])
}

fn draw_advice_column(
    frame: &mut Frame,
    area: Rect,
    report: &AdvisorReport,
    scroll: usize,
    max_scroll: &std::cell::Cell<usize>,
) {
    let title = format!("{} parameters", report.engine.label());
    let live_count = report
        .advice
        .iter()
        .filter(|item| item.impact == AdviceImpact::LiveAction)
        .count();
    let reading = if live_count > 0 {
        Line::from(Span::styled(
            format!("{live_count} live alert(s) · {} tips", report.advice.len()),
            Style::default().fg(YELLOW),
        ))
    } else {
        Line::from(Span::styled(
            format!("{} tips · PgUp/Dn", report.advice.len()),
            Style::default().fg(MUTED),
        ))
    };

    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            heading_span(title),
            Span::styled("  tuned for this server", Style::default().fg(MUTED)),
        ]),
        Some(reading),
        None,
    );
    if inner.height == 0 || inner.width < 20 {
        return;
    }

    let width = usize::from(inner.width);
    let mut lines: Vec<Line> = Vec::new();
    for (idx, item) in report.advice.iter().enumerate() {
        if idx > 0 {
            lines.push(Line::from(""));
        }
        render_advice_item(&mut lines, item, width);
    }

    let visible = usize::from(inner.height);
    let max = lines.len().saturating_sub(visible);
    max_scroll.set(max);
    let offset = scroll.min(max);
    let slice: Vec<Line> = lines.into_iter().skip(offset).take(visible).collect();

    frame.render_widget(
        Paragraph::new(slice).style(Style::default().bg(PANEL)),
        inner,
    );
}

fn render_advice_item(out: &mut Vec<Line<'static>>, item: &AdviceItem, width: usize) {
    let (badge, badge_color) = match item.impact {
        AdviceImpact::LiveAction => ("▲ LIVE ", YELLOW),
        AdviceImpact::High => ("▲ HIGH ", GREEN),
        AdviceImpact::Medium => ("● MED  ", BLUE),
        AdviceImpact::Active => ("✓ OK   ", GREEN),
    };

    let mut head = vec![
        Span::styled(
            badge,
            Style::default()
                .fg(badge_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            item.parameter.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    let head_len = badge.chars().count() + item.parameter.chars().count();
    if head_len + 3 + item.value.chars().count() <= width {
        head.push(Span::styled("  ", Style::default()));
        head.push(Span::styled(item.value.clone(), Style::default().fg(CYAN)));
        out.push(Line::from(head));
    } else {
        out.push(Line::from(head));
        out.push(Line::from(vec![
            Span::raw("       "),
            Span::styled(item.value.clone(), Style::default().fg(CYAN)),
        ]));
    }

    out.push(Line::from(vec![
        Span::styled("       → ", Style::default().fg(badge_color)),
        Span::styled(item.effect.clone(), Style::default().fg(Color::White)),
    ]));

    for wrapped in crate::view_chrome::hanging("         ", &item.reason, width) {
        out.push(Line::from(Span::styled(
            wrapped,
            Style::default().fg(MUTED),
        )));
    }
}

fn truncate_cell(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 1 {
        return text.chars().take(max_chars).collect();
    }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
#[path = "tests/view_advisor.rs"]
mod tests;
