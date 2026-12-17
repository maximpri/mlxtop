// SPDX-License-Identifier: MIT
//! Advisor view (`4 Advisor`): answers "what quant, context window, and KV
//! cache will fit on this server?" at a glance, with a simple 5-knob tuner
//! (`↑↓` pick parameter, `←→` adjust value) and engine-specific settings across
//! all 17 supported inference engines.
use crate::advisor::{
    AdviceImpact, AdviceItem, AdvisorFocus, AdvisorReport, EngineKind, FitGrade, KvPrecision,
    QuantImpactRow, CONCURRENCY_PRESETS,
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

        draw_summary_banner(frame, rows[0], &report);

        if rows[1].width >= 104 {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
                .split(rows[1]);
            draw_left_workspace(frame, cols[0], &report);
            draw_advice_column(
                frame,
                cols[1],
                &report,
                self.advisor.scroll,
                &self.advisor.max_scroll,
            );
        } else {
            let left_h = if report.active_model.is_some() {
                (rows[1].height / 2 + 3).min(rows[1].height.saturating_sub(5))
            } else {
                7
            };
            let stacked = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(left_h.max(5)), Constraint::Min(4)])
                .split(rows[1]);
            draw_left_workspace(frame, stacked[0], &report);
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

fn draw_summary_banner(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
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
    let mut lines = Vec::new();

    // Row 0: clear fit verdict + live telemetry summary.
    let (icon, icon_color) = match report.selected_eval.as_ref().map(|e| e.grade) {
        Some(FitGrade::Comfortable) | None => ("✓ ", GREEN),
        Some(FitGrade::Tight) => ("◐ ", YELLOW),
        Some(FitGrade::Overflow) => ("✕ ", RED),
    };
    let mut verdict_row = vec![
        Span::styled(
            icon,
            Style::default().fg(icon_color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            report.headline.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(live) = &report.live_summary {
        if usize::from(inner.width) >= 104 {
            verdict_row.push(Span::raw("   "));
            verdict_row.push(Span::styled(live.clone(), Style::default().fg(MUTED)));
        }
    }
    lines.push(Line::from(verdict_row));

    // Row 1: exact stacked memory bar for the selected configuration.
    if inner.height >= 2 {
        let total_budget = report.budget.budget_bytes.max(1);
        let bar_cells = usize::from(inner.width).clamp(16, 42) / 2;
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
            if report.kv_savings_vs_fp16 > 0 && usize::from(inner.width) >= 98 {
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

    // Row 2: concise readout of the active tuning selection.
    if inner.height >= 3 {
        let live_quant = report
            .active_model
            .as_ref()
            .and_then(|m| m.quantization.as_deref());
        let quant_label = report
            .quant_choice
            .short_label(engine.quant_family(), live_quant);
        let users_word = if report.concurrency == 1 {
            "1 user".to_owned()
        } else {
            format!("{} users", report.concurrency)
        };
        let mut sel = vec![
            Span::styled("Selection  ", Style::default().fg(MUTED)),
            Span::styled(
                quant_label,
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            sep(),
            Span::styled(
                format!("{} ctx", compact_tokens(report.context_tokens)),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            sep(),
            Span::styled(
                format!("{} KV", report.kv_precision.label(engine)),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            sep(),
            Span::styled(
                users_word,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            sep(),
            Span::styled(
                format!(
                    "{} ({live_tag} {engine_pos}/{total_engines})",
                    engine.label()
                ),
                Style::default().fg(if report.engine_is_live { GREEN } else { MUTED }),
            ),
        ];
        if usize::from(inner.width) >= 112 {
            sel.push(sep());
            sel.push(Span::styled(
                engine.kv_allocation_label(),
                Style::default().fg(MUTED),
            ));
        }
        lines.push(Line::from(sel));
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

fn draw_left_workspace(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    if report.active_model.is_none() {
        draw_no_model_panel(frame, area, report);
        return;
    }

    if area.height >= 19 {
        let fit_h = 9u16.min(area.height.saturating_sub(10));
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(fit_h), Constraint::Min(10)])
            .split(area);
        draw_what_fits_panel(frame, split[0], report);
        draw_tune_panel(frame, split[1], report);
    } else {
        draw_what_fits_panel(frame, area, report);
    }
}

/// The direct answer panel: for each quant, shows weights and the exact max
/// context that fits under FP16, int8, and Q4 KV cache at the active user count.
fn draw_what_fits_panel(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    let users_label = if report.concurrency == 1 {
        "1 user".to_owned()
    } else {
        format!("{} users", report.concurrency)
    };
    let subtitle = format!("  {users_label} · {}", bytes(report.budget.budget_bytes));
    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            heading_span("what fits"),
            Span::styled(subtitle, Style::default().fg(MUTED)),
        ]),
        Some(Line::from(Span::styled(
            "● fits  ◐ tight  ✕ no fit",
            Style::default().fg(MUTED),
        ))),
        None,
    );
    if inner.height == 0 || inner.width < 24 {
        return;
    }

    let width = usize::from(inner.width);
    let show_verdict = width >= 68;
    let show_speed = width >= 58;
    let roomy = width >= 76;
    let name_w: usize = 13;
    let weight_w: usize = if roomy { 10 } else { 9 };
    let kv_w: usize = if roomy { 10 } else { 9 };
    let speed_w: usize = if roomy { 9 } else { 8 };

    let fp16_hdr = format!("{} KV", KvPrecision::Fp16.label(report.engine));
    let int8_hdr = format!("{} KV", KvPrecision::Int8.label(report.engine));
    let int4_hdr = format!("{} KV", KvPrecision::Int4.label(report.engine));

    let kv_hdr_style = |prec: KvPrecision| {
        if prec == report.kv_precision {
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        }
    };

    let mut header = vec![
        Span::styled(format!("{:<name_w$}", "QUANT"), Style::default().fg(MUTED)),
        Span::styled(
            format!("{:<weight_w$}", "WEIGHTS"),
            Style::default().fg(MUTED),
        ),
        Span::styled(
            format!("{fp16_hdr:<kv_w$}"),
            kv_hdr_style(KvPrecision::Fp16),
        ),
        Span::styled(
            format!("{int8_hdr:<kv_w$}"),
            kv_hdr_style(KvPrecision::Int8),
        ),
        Span::styled(
            format!("{int4_hdr:<kv_w$}"),
            kv_hdr_style(KvPrecision::Int4),
        ),
    ];
    if show_speed {
        header.push(Span::styled(
            format!("{:<speed_w$}", "SPEED"),
            Style::default().fg(MUTED),
        ));
    }
    if show_verdict {
        header.push(Span::styled("VERDICT", Style::default().fg(MUTED)));
    }

    let mut lines = vec![
        Line::from(header),
        Line::from(Span::styled(
            "─".repeat(width.min(104)),
            Style::default().fg(DIM),
        )),
    ];

    let used_before_verdict = name_w + weight_w + kv_w * 3 + if show_speed { speed_w } else { 0 };
    let verdict_w = width.saturating_sub(used_before_verdict);

    for row in &report.quant_impact {
        if lines.len() >= usize::from(inner.height) {
            break;
        }
        lines.push(render_what_fits_row(
            row,
            report.kv_precision,
            name_w,
            weight_w,
            kv_w,
            speed_w,
            show_speed,
            show_verdict,
            verdict_w,
        ));
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_what_fits_row(
    row: &QuantImpactRow,
    active_kv: KvPrecision,
    name_w: usize,
    weight_w: usize,
    kv_w: usize,
    speed_w: usize,
    show_speed: bool,
    show_verdict: bool,
    verdict_w: usize,
) -> Line<'static> {
    let bg = if row.selected { SELECTED_ROW } else { PANEL };
    let prefix = if row.selected {
        "★ "
    } else if row.is_live {
        "• "
    } else {
        "  "
    };
    let label = truncate_cell(&format!("{prefix}{}", row.label), name_w.saturating_sub(1));
    let name_style = if row.selected {
        Style::default()
            .fg(CYAN)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    } else if row.max_ctx_by_kv[2] == 0 {
        Style::default().fg(MUTED).bg(bg)
    } else {
        Style::default().fg(Color::White).bg(bg)
    };

    let mut spans = vec![
        Span::styled(format!("{label:<name_w$}"), name_style),
        Span::styled(
            format!("{:<weight_w$}", compact_gib(row.eval.weights_bytes)),
            Style::default()
                .fg(if row.max_ctx_by_kv[2] == 0 {
                    RED
                } else {
                    MUTED
                })
                .bg(bg),
        ),
    ];

    for (i, prec) in KvPrecision::ALL.iter().enumerate() {
        let max_ctx = row.max_ctx_by_kv[i];
        let grade = row.grade_by_kv[i];
        let is_active_cell = row.selected && *prec == active_kv;
        let (glyph, color, text) = if max_ctx == 0 {
            ("✕", RED, "no fit".to_owned())
        } else {
            let (g, c) = match grade {
                FitGrade::Comfortable => ("●", GREEN),
                FitGrade::Tight => ("◐", YELLOW),
                FitGrade::Overflow => ("✕", RED),
            };
            (g, c, compact_tokens(max_ctx))
        };
        let combined = truncate_cell(&format!("{glyph} {text}"), kv_w.saturating_sub(1));
        let padded = format!("{combined:<kv_w$}");
        let rest = padded.strip_prefix(glyph).unwrap_or(&padded).to_owned();
        spans.push(Span::styled(
            glyph.to_owned(),
            Style::default().fg(color).bg(bg),
        ));
        let text_style = if is_active_cell {
            Style::default()
                .fg(Color::White)
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        } else if max_ctx == 0 {
            Style::default().fg(DIM).bg(bg)
        } else {
            Style::default().fg(Color::White).bg(bg)
        };
        spans.push(Span::styled(rest, text_style));
    }

    if show_speed {
        let speed_text = if row.eval.grade == FitGrade::Overflow {
            "—".into()
        } else {
            row.eval
                .est_tps
                .map_or_else(|| "—".into(), |tps| format!("~{tps:.0} t/s"))
        };
        spans.push(Span::styled(
            format!("{speed_text:<speed_w$}"),
            Style::default()
                .fg(if row.eval.grade == FitGrade::Overflow {
                    DIM
                } else {
                    Color::White
                })
                .bg(bg),
        ));
    }

    if show_verdict && verdict_w > 0 {
        let verdict_color = if row.max_ctx_by_kv[2] == 0 {
            RED
        } else if row.eval.grade == FitGrade::Tight || row.grade_by_kv[0] != FitGrade::Comfortable {
            YELLOW
        } else {
            GREEN
        };
        let text = truncate_cell(&row.verdict, verdict_w);
        spans.push(Span::styled(
            text,
            Style::default().fg(verdict_color).bg(bg),
        ));
    }

    Line::from(spans)
}

/// Interactive 5-knob tuning console: `↑↓` picks a parameter, `←→` adjusts it.
fn draw_tune_panel(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            heading_span("tune parameters"),
            Span::styled(
                "  ↑↓ pick · ←→ change · 0 reset",
                Style::default().fg(MUTED),
            ),
        ]),
        None,
        None,
    );
    if inner.height == 0 || inner.width < 24 {
        return;
    }

    let width = usize::from(inner.width);
    let label_w: usize = 16;
    let spaced = usize::from(inner.height) >= 14;
    let mut lines: Vec<Line> = Vec::new();

    // 1. Quantization selector.
    push_knob(
        &mut lines,
        report.focus == AdvisorFocus::Quant,
        "Quant",
        label_w,
        render_quant_chips(report),
        quant_detail_line(report),
        width,
        spaced,
        false,
    );

    // 2. Context window selector.
    push_knob(
        &mut lines,
        report.focus == AdvisorFocus::Context,
        "Context Window",
        label_w,
        render_context_chips(report),
        context_detail_line(report),
        width,
        spaced,
        true,
    );

    // 3. KV cache precision selector.
    push_knob(
        &mut lines,
        report.focus == AdvisorFocus::Kv,
        "KV Cache",
        label_w,
        render_kv_chips(report),
        kv_detail_line(report),
        width,
        spaced,
        true,
    );

    // 4. Parallel users selector.
    push_knob(
        &mut lines,
        report.focus == AdvisorFocus::Users,
        "Parallel Users",
        label_w,
        render_user_chips(report),
        users_detail_line(report),
        width,
        spaced,
        true,
    );

    // 5. Inference engine selector.
    push_knob(
        &mut lines,
        report.focus == AdvisorFocus::Engine,
        "Engine",
        label_w,
        render_engine_chip(report),
        format!(
            "{} · ←→ previews any of {} supported engines",
            report.engine.kv_allocation_label(),
            EngineKind::ALL.len()
        ),
        width,
        spaced,
        true,
    );

    lines.truncate(usize::from(inner.height));
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_knob(
    out: &mut Vec<Line<'static>>,
    focused: bool,
    title: &str,
    label_w: usize,
    chips: Vec<Span<'static>>,
    detail: String,
    width: usize,
    spaced: bool,
    leading_gap: bool,
) {
    if leading_gap && spaced {
        out.push(Line::from(""));
    }
    let bg = if focused { SELECTED_ROW } else { PANEL };
    let mut row = vec![
        Span::styled(
            if focused { "▸ " } else { "  " },
            Style::default()
                .fg(CYAN)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{title:<label_w$}"),
            Style::default()
                .fg(if focused { Color::White } else { MUTED })
                .bg(bg)
                .add_modifier(if focused {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
    ];
    row.extend(chips);
    out.push(Line::from(row));

    let indent = " ".repeat(label_w + 2);
    let detail_text = truncate_cell(&detail, width.saturating_sub(label_w + 2));
    out.push(Line::from(vec![
        Span::raw(indent),
        Span::styled(detail_text, Style::default().fg(MUTED)),
    ]));
}

fn chip_span(text: String, selected: bool, focused: bool, grade: FitGrade) -> Span<'static> {
    if selected {
        let bg = if focused { CYAN } else { SELECTED_ROW };
        let fg = if focused { Color::Black } else { CYAN };
        Span::styled(
            format!(" {text} "),
            Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD),
        )
    } else {
        let fg = match grade {
            FitGrade::Comfortable => Color::White,
            FitGrade::Tight => YELLOW,
            FitGrade::Overflow => RED,
        };
        Span::styled(format!(" {text} "), Style::default().fg(fg))
    }
}

fn render_quant_chips(report: &AdvisorReport) -> Vec<Span<'static>> {
    let focused = report.focus == AdvisorFocus::Quant;
    let mut spans = Vec::new();
    for (idx, row) in report.quant_impact.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(" "));
        }
        let tag = if row.max_ctx_by_kv[2] == 0 {
            format!("{}✕", row.label)
        } else {
            row.label.clone()
        };
        spans.push(chip_span(tag, row.selected, focused, row.eval.grade));
    }
    spans
}

fn render_context_chips(report: &AdvisorReport) -> Vec<Span<'static>> {
    let focused = report.focus == AdvisorFocus::Context;
    let slot_idx = CONCURRENCY_PRESETS
        .iter()
        .position(|s| *s == report.concurrency)
        .unwrap_or(0);
    let mut spans = Vec::new();
    for (idx, row) in report.context_matrix.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(" "));
        }
        let grade = row.cells[slot_idx].grade;
        let label = if grade == FitGrade::Overflow {
            format!("{}✕", compact_tokens(row.context_tokens))
        } else {
            compact_tokens(row.context_tokens)
        };
        spans.push(chip_span(label, row.selected, focused, grade));
    }
    spans
}

fn render_kv_chips(report: &AdvisorReport) -> Vec<Span<'static>> {
    let focused = report.focus == AdvisorFocus::Kv;
    let mut spans = Vec::new();
    for (idx, row) in report.kv_impact.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(" "));
        }
        let grade = if row.max_context == 0 {
            FitGrade::Overflow
        } else if row.max_context < report.context_tokens {
            FitGrade::Tight
        } else {
            FitGrade::Comfortable
        };
        let label = format!("{} ({})", row.label, bytes(row.kv_bytes));
        spans.push(chip_span(label, row.selected, focused, grade));
    }
    spans
}

fn render_user_chips(report: &AdvisorReport) -> Vec<Span<'static>> {
    let focused = report.focus == AdvisorFocus::Users;
    let mut spans = Vec::new();
    for (idx, row) in report.concurrency_tradeoff.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(" "));
        }
        let label = if row.eval.grade == FitGrade::Overflow {
            format!("{}✕", row.slots)
        } else if row.slots == 1 {
            "1 user".to_owned()
        } else {
            format!("{} users", row.slots)
        };
        spans.push(chip_span(label, row.selected, focused, row.eval.grade));
    }
    spans
}

fn render_engine_chip(report: &AdvisorReport) -> Vec<Span<'static>> {
    let focused = report.focus == AdvisorFocus::Engine;
    let pos = report.engine.index() + 1;
    let total = EngineKind::ALL.len();
    let tag = if report.engine_is_live {
        "live"
    } else {
        "preview"
    };
    let label = format!("◀ {} ({tag} {pos}/{total}) ▶", report.engine.label());
    vec![chip_span(label, true, focused, FitGrade::Comfortable)]
}

fn quant_detail_line(report: &AdvisorReport) -> String {
    let Some(row) = report.quant_impact.iter().find(|r| r.selected) else {
        return String::new();
    };
    let eval = &row.eval;
    let speed = eval
        .est_tps
        .map_or_else(|| "spill".into(), |t| format!("~{t:.0} t/s"));
    let live_tag = if row.is_live { " (loaded)" } else { "" };
    if eval.grade == FitGrade::Overflow {
        format!(
            "{} weights{live_tag} · total {} (+{} over {})",
            bytes(eval.weights_bytes),
            bytes(eval.total_bytes),
            bytes(eval.headroom_bytes.unsigned_abs()),
            bytes(report.budget.budget_bytes)
        )
    } else {
        format!(
            "{} weights{live_tag} · total {} ({:.0}%) · max {} · {speed}",
            bytes(eval.weights_bytes),
            bytes(eval.total_bytes),
            eval.budget_pct.min(999.0),
            compact_tokens(row.max_context),
        )
    }
}

fn context_detail_line(report: &AdvisorReport) -> String {
    let kv_size = report
        .selected_eval
        .as_ref()
        .map_or_else(|| "—".into(), |e| bytes(e.kv_bytes));
    let max_ctx = report
        .max_context_at_users
        .filter(|c| *c > 0)
        .map_or_else(|| "over budget".into(), compact_tokens);
    let users = if report.concurrency == 1 {
        "1 user".to_owned()
    } else {
        format!("{} users", report.concurrency)
    };
    format!(
        "KV cache {kv_size} at {} · max context for {users}: {max_ctx}",
        compact_tokens(report.context_tokens)
    )
}

fn kv_detail_line(report: &AdvisorReport) -> String {
    let measured = match &report.active_model {
        Some(m) if m.kv_measured => {
            format!(
                "measured {:.1} KiB/tok (FP16 eq)",
                m.kv_fp16_bytes_per_tok / 1024.0
            )
        }
        _ => "estimated KV per token".into(),
    };
    if report.kv_savings_vs_fp16 > 0 {
        format!(
            "saves {} vs FP16 at {} · {measured}",
            bytes(report.kv_savings_vs_fp16),
            compact_tokens(report.context_tokens)
        )
    } else {
        format!("FP16 baseline (uncompressed) · {measured}")
    }
}

fn users_detail_line(report: &AdvisorReport) -> String {
    let Some(active) = report.concurrency_tradeoff.iter().find(|r| r.selected) else {
        return String::new();
    };
    let speed = if active.eval.grade == FitGrade::Overflow {
        format!(
            "+{} over budget",
            bytes(active.eval.headroom_bytes.unsigned_abs())
        )
    } else {
        match (active.eval.est_tps, active.aggregate_tps) {
            (Some(each), Some(agg)) if active.slots > 1 => {
                format!("~{each:.0} t/s each (~{agg:.0} t/s total)")
            }
            (Some(each), _) => format!("~{each:.0} t/s per user"),
            _ => bytes(active.eval.total_bytes),
        }
    };
    let max_u = report
        .max_users_at_context
        .map_or_else(|| "—".into(), |u| u.to_string());
    format!(
        "{speed} · max parallel users at {}: {max_u}",
        compact_tokens(report.context_tokens)
    )
}

fn draw_no_model_panel(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            heading_span("what fits"),
            Span::styled(
                "  start a model to measure exact fit",
                Style::default().fg(MUTED),
            ),
        ]),
        None,
        None,
    );
    if inner.height == 0 || inner.width < 20 {
        return;
    }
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
            "Start a model in any supported engine to see exactly which quant, context",
            Style::default().fg(MUTED),
        )),
        Line::from(Span::styled(
            "window, and KV cache compression fit on this machine.",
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
            Span::styled("  for this server", Style::default().fg(MUTED)),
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

fn compact_gib(bytes_val: u64) -> String {
    format!("{:.1} GiB", bytes_val as f64 / (1u64 << 30) as f64)
}

fn truncate_cell(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 1 {
        return text.chars().take(max_chars).collect();
    }
    let mut s: String = text.chars().take(max_chars - 1).collect();
    s.push('…');
    s
}

#[cfg(test)]
#[path = "tests/view_advisor.rs"]
mod tests;
