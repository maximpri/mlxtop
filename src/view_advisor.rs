// SPDX-License-Identifier: MIT
//! Borderless flat-canvas TUI for the `4 Advisor` tab: live server memory
//! budget, Model × Quant fit matrix with bandwidth-estimated decode speeds,
//! and engine-specific parameter optimization advice for all 17 engines.
use crate::advisor::{
    AdviceImpact, AdviceItem, AdvisorReport, EngineKind, FitGrade, ModelFitRow, QuantFit, QuantTier,
};
use crate::app::App;
use crate::formatting::{bytes, compact_tokens};
use crate::theme::{
    draw_canvas_panel, heading_span, stipple_meter, BLUE, CYAN, DIM, GREEN, MUTED, PANEL, RED,
    YELLOW,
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
                .constraints([Constraint::Percentage(53), Constraint::Percentage(47)])
                .split(rows[1]);
            draw_fit_column(frame, cols[0], &report);
            draw_advice_column(
                frame,
                cols[1],
                &report,
                self.advisor.scroll,
                &self.advisor.max_scroll,
            );
        } else {
            let fit_rows_needed = (report.fit_rows.len() as u16 + 3).min(rows[1].height / 2 + 1);
            let stacked = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(fit_rows_needed.max(5)),
                    Constraint::Min(4),
                ])
                .split(rows[1]);
            draw_fit_column(frame, stacked[0], &report);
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
            Span::styled("  server capacity & tuning", Style::default().fg(MUTED)),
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

    let key_hint = Style::default().fg(DIM);
    let val_style = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);
    let sep = || Span::styled(" · ", Style::default().fg(DIM));

    // Row 0: interactive engine selector + live tuning knobs.
    let mut controls = vec![
        Span::styled("◀ ", Style::default().fg(CYAN)),
        Span::styled(engine.label(), val_style),
        Span::styled(
            format!(" ({live_tag} {engine_pos}/{total_engines})"),
            Style::default().fg(if report.engine_is_live { GREEN } else { MUTED }),
        ),
        Span::styled(" ▶", Style::default().fg(CYAN)),
        Span::styled("  ", Style::default()),
        Span::styled("ctx ", Style::default().fg(MUTED)),
        Span::styled(compact_tokens(report.context_tokens), val_style),
        Span::styled("[c]", key_hint),
        sep(),
        Span::styled("kv ", Style::default().fg(MUTED)),
        Span::styled(report.kv_precision.label(engine), val_style),
        Span::styled("[k]", key_hint),
        sep(),
        Span::styled("slots ", Style::default().fg(MUTED)),
        Span::styled(report.concurrency.to_string(), val_style),
        Span::styled("[n]", key_hint),
    ];
    if usize::from(inner.width) >= 92 {
        controls.push(sep());
        controls.push(Span::styled(
            engine.kv_allocation_label(),
            Style::default().fg(MUTED),
        ));
    }

    let mut lines = vec![Line::from(controls)];

    // Row 1: visual server budget allocation bar (weights room / KV / reserve).
    if inner.height >= 2 {
        let total = report.budget.budget_bytes.max(1);
        let kv = report.sample_kv_bytes.min(total);
        let reserve = (1_536 * 1024 * 1024_u64).min(total.saturating_sub(kv));
        let weights_room = total.saturating_sub(kv).saturating_sub(reserve);
        let bar_cells = usize::from(inner.width).clamp(16, 40) / 2;
        let kv_cells = ((kv as f64 / total as f64) * bar_cells as f64).round() as usize;
        let res_cells = ((reserve as f64 / total as f64) * bar_cells as f64)
            .round()
            .max(1.0) as usize;
        let w_cells = bar_cells.saturating_sub(kv_cells + res_cells);

        let mut bar_spans = vec![
            Span::styled("█".repeat(w_cells), Style::default().fg(CYAN)),
            Span::styled("█".repeat(kv_cells), Style::default().fg(BLUE)),
            Span::styled("░".repeat(res_cells), Style::default().fg(DIM)),
            Span::raw("  "),
            Span::styled("▪ ", Style::default().fg(CYAN)),
            Span::styled(
                format!("weights ≤ {}", bytes(weights_room)),
                Style::default().fg(Color::White),
            ),
            sep(),
            Span::styled("▪ ", Style::default().fg(BLUE)),
            Span::styled(
                format!("KV ~{}", bytes(report.sample_kv_bytes)),
                Style::default().fg(Color::White),
            ),
        ];
        if report.kv_savings_vs_fp16 > 0 && usize::from(inner.width) >= 84 {
            bar_spans.push(Span::styled(
                format!(" (-{} vs FP16)", bytes(report.kv_savings_vs_fp16)),
                Style::default().fg(GREEN),
            ));
        }
        if let Some(free_now) = report.budget.headroom_now_bytes {
            if usize::from(inner.width) >= 104 {
                bar_spans.push(sep());
                bar_spans.push(Span::styled(
                    format!("free now {}", bytes(free_now)),
                    Style::default().fg(MUTED),
                ));
            }
        }
        lines.push(Line::from(bar_spans));
    }

    // Row 2: sweet-spot headline + live runtime reading.
    if inner.height >= 3 {
        let mut summary = vec![
            Span::styled("✓ ", Style::default().fg(GREEN)),
            Span::styled(
                report.headline_recommendation.clone(),
                Style::default().fg(Color::White),
            ),
        ];
        if let Some(live) = &report.live_summary {
            if usize::from(inner.width) >= 108 {
                summary.push(Span::styled("   live: ", Style::default().fg(DIM)));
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

fn draw_fit_column(frame: &mut Frame, area: Rect, report: &AdvisorReport) {
    let family = report.engine.quant_family();
    let subtitle = format!(
        "  weights + {}×{} KV + reserve",
        compact_tokens(report.context_tokens),
        report.concurrency
    );
    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(vec![
            heading_span("model & quant fit"),
            Span::styled(subtitle, Style::default().fg(MUTED)),
        ]),
        Some(Line::from(Span::styled(
            "● fits  ◐ tight  ✕ over",
            Style::default().fg(MUTED),
        ))),
        None,
    );
    if inner.height == 0 || inner.width < 24 {
        return;
    }

    let wide = usize::from(inner.width) >= 72;
    let name_w: usize = if wide { 17 } else { 13 };
    let cell_w: usize = if wide { 11 } else { 10 };

    // Table header row
    let mut header_spans = vec![Span::styled(
        format!("{:<name_w$}", "MODEL"),
        Style::default().fg(MUTED),
    )];
    for tier in QuantTier::ALL {
        header_spans.push(Span::styled(
            format!("{:<cell_w$}", tier.short_header(family)),
            Style::default().fg(MUTED),
        ));
    }
    if wide {
        header_spans.push(Span::styled("BEST FIT", Style::default().fg(MUTED)));
    }

    let mut lines = vec![Line::from(header_spans)];

    // Hairline divider
    lines.push(Line::from(Span::styled(
        "─".repeat(usize::from(inner.width).min(96)),
        Style::default().fg(DIM),
    )));

    for row in &report.fit_rows {
        lines.push(render_fit_row(
            row,
            name_w,
            cell_w,
            wide,
            report.budget.budget_bytes,
        ));
        if row.is_live && inner.height >= 12 {
            lines.push(Line::from(Span::styled(
                format!("  {}", row.detail),
                Style::default().fg(MUTED),
            )));
        }
    }

    // Add concise quantization tradeoff guide below the table when vertical space permits.
    let used_rows = lines.len();
    let remaining = usize::from(inner.height).saturating_sub(used_rows);
    if remaining >= 6 {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            heading_span("quantization tradeoffs"),
            Span::styled("  speed vs memory on this chip", Style::default().fg(MUTED)),
        ]));
        let guides = [
            (
                QuantTier::Q4.label(family),
                GREEN,
                "~0.58 B/p · fastest decode (~2× Q8), ~97% quality",
            ),
            (
                QuantTier::Q6.label(family),
                CYAN,
                "~0.82 B/p · near-lossless coding/reasoning, +41% RAM",
            ),
            (
                QuantTier::Q8.label(family),
                BLUE,
                "~1.06 B/p · lossless reference, ~half speed of 4-bit",
            ),
            (
                QuantTier::Fp16.label(family),
                MUTED,
                "~2.00 B/p · unquantized weights (rarely worth 2× RAM)",
            ),
        ];
        for (label, color, desc) in guides {
            if lines.len() >= usize::from(inner.height) {
                break;
            }
            lines.push(Line::from(vec![
                Span::styled("▪ ", Style::default().fg(color)),
                Span::styled(
                    format!("{label:<7} "),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(desc, Style::default().fg(MUTED)),
            ]));
        }
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(PANEL)),
        inner,
    );
}

fn render_fit_row(
    row: &ModelFitRow,
    name_w: usize,
    cell_w: usize,
    wide: bool,
    budget_bytes: u64,
) -> Line<'static> {
    let label = truncate_cell(&row.name, name_w.saturating_sub(1));
    let name_style = if row.is_live {
        Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    let mut spans = vec![Span::styled(format!("{label:<name_w$}"), name_style)];

    for fit in &row.fits {
        let (glyph, color, text) = format_quant_cell(fit, budget_bytes);
        let cell = truncate_cell(&format!("{glyph} {text}"), cell_w.saturating_sub(1));
        let padded = format!("{cell:<cell_w$}");
        let rest = padded.strip_prefix(glyph).unwrap_or(&padded).to_owned();
        spans.push(Span::styled(glyph.to_owned(), Style::default().fg(color)));
        spans.push(Span::styled(
            rest,
            Style::default().fg(if fit.grade == FitGrade::Overflow {
                DIM
            } else {
                Color::White
            }),
        ));
    }

    if wide {
        if let Some(best_idx) = row.best_fit {
            let best = &row.fits[best_idx];
            let color = match best.grade {
                FitGrade::Comfortable => GREEN,
                FitGrade::Tight => YELLOW,
                FitGrade::Overflow => RED,
            };
            spans.extend(stipple_meter(best.budget_pct, 8, color));
            spans.push(Span::styled(
                format!(" {:>3.0}%", best.budget_pct.min(999.0)),
                Style::default().fg(MUTED),
            ));
        } else {
            spans.extend(stipple_meter(0.0, 8, DIM));
            spans.push(Span::styled(" over", Style::default().fg(RED)));
        }
    }

    Line::from(spans)
}

fn format_quant_cell(fit: &QuantFit, budget_bytes: u64) -> (&'static str, Color, String) {
    match fit.grade {
        FitGrade::Comfortable => (
            "●",
            GREEN,
            match fit.est_tps {
                Some(tps) => format!("{tps:.0} t/s"),
                None => format!("{:.0}%", fit.budget_pct),
            },
        ),
        FitGrade::Tight => (
            "◐",
            YELLOW,
            match fit.est_tps {
                Some(tps) => format!("{tps:.0} t/s"),
                None => format!("{:.0}%", fit.budget_pct),
            },
        ),
        FitGrade::Overflow => {
            let over = fit.total_bytes.saturating_sub(budget_bytes);
            let over_gib = over as f64 / (1u64 << 30) as f64;
            let text = if over_gib >= 1.0 {
                format!("+{over_gib:.0}G")
            } else {
                "over".into()
            };
            ("✕", RED, text)
        }
    }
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
            format!("{} recommendations · ↑↓ scroll", report.advice.len()),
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
    };

    // Line 1: badge + parameter name + concrete recommended value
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

    // Line 2: direct impact arrow
    out.push(Line::from(vec![
        Span::styled("       → ", Style::default().fg(badge_color)),
        Span::styled(item.effect.clone(), Style::default().fg(Color::White)),
    ]));

    // Line 3+: concise wrapped reason (muted)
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
