// SPDX-License-Identifier: MIT
//! Replay real simultaneous request sizes against Advisor's memory model.
//! No prompt text, request identifiers, or engine calls are needed.
use crate::advisor::{
    evaluate_combo, ActiveModelProfile, AdvisorState, EngineKind, FitGrade, HardwareBudget,
    KvPrecision, QuantChoice, CONCURRENCY_PRESETS, CONTEXT_PRESETS,
};
use crate::domain::Sample;
use crate::formatting::{bytes, compact_label};
use crate::theme::{CYAN, GREEN, MUTED, PANEL, RED, SELECTED_ROW, YELLOW};
use crossterm::event::KeyCode;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use std::time::SystemTime;

/// Largest individual request and simultaneous running slots. Count the
/// full prompt (also during prefill) plus tokens already generated.
#[derive(Clone, Copy)]
pub(crate) struct Demand {
    pub(crate) observed: Option<SystemTime>,
    pub(crate) context: u64,
    slots: u64,
}

impl Demand {
    pub(crate) fn of(s: &Sample) -> Option<Self> {
        if !s.llm_fresh() || s.llm_remote {
            return None;
        }
        let mut slots = 0;
        let mut context = 0;
        for r in s.llm_requests.iter().filter(|r| !r.completed && !r.queued) {
            if r.prompt == 0 || (!r.model.is_empty() && r.model != s.llm_model) {
                return None;
            }
            slots += 1;
            context = context.max(r.prompt.saturating_add(r.output.unwrap_or(0)));
        }
        if slots == 0 && s.llm_active_requests == Some(1) && s.llm_requests.is_empty() {
            // An aggregate with several writers cannot give a per-slot peak.
            context = crate::analysis::llm_context_tokens(s)?;
            slots = 1;
        }
        if context == 0 || s.llm_active_requests.is_some_and(|n| n != slots) {
            return None;
        }
        Some(Self {
            observed: s.llm_observed_at,
            context,
            slots,
        })
    }
}

/// Sizing inputs at the cursor. Retain numbers and categorical facts only.
pub(crate) struct Capacity {
    model: ActiveModelProfile,
    budget: HardwareBudget,
    engine: EngineKind,
    context: u64,
    kv: KvPrecision,
    kv_known: bool,
}

impl Capacity {
    pub(crate) fn of(s: &Sample) -> Option<Box<Self>> {
        if s.llm_remote || s.llm_status == "stale" {
            return None;
        }
        let defaults = AdvisorState::default();
        let mut model = ActiveModelProfile::from_sample(s)?;
        model.name.retain(|ch| !ch.is_control());
        if let Some(name) = model.quantization.as_mut() {
            name.retain(|ch| !ch.is_control());
        }
        Some(Box::new(Self {
            model,
            budget: HardwareBudget::from_sample(s),
            engine: defaults.resolved_engine(s).0,
            context: defaults.effective_context(s),
            kv: defaults.effective_kv(s),
            kv_known: defaults.live_kv(s).is_some(),
        }))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Pick {
    ctx: u64,
    slots: u8,
    kv: KvPrecision,
}

#[derive(Clone)]
struct Row {
    name: &'static str,
    pick: Pick,
    grade: FitGrade,
    free: i64,
    hits: usize,
    first_miss: Option<(usize, Demand)>,
    too_long: usize,
    too_many: usize,
}

impl Row {
    /// Maximize coverage, then prefer the 12% margin, retained KV precision,
    /// higher KV precision and the smaller reservation, in that order.
    fn rank(&self, current: KvPrecision) -> (usize, bool, bool, u32, i64) {
        (
            self.hits,
            self.grade == FitGrade::Comfortable,
            self.pick.kv == current,
            (self.pick.kv.factor() * 100.0).round() as u32,
            self.free,
        )
    }
}

pub(crate) struct Review {
    rows: Vec<Row>,
    selected: usize,
    size: usize,
    peak: usize,
    summary: String,
    assumptions: String,
    engine: EngineKind,
    pub(crate) from_advisor: bool,
}

impl Review {
    pub(crate) fn new(
        cap: Option<&Capacity>,
        demand: &[(usize, Demand)],
        plan: Option<&crate::advisor::AdvisorReport>,
    ) -> Self {
        let mut review = Self {
            rows: Vec::new(),
            selected: 0,
            size: demand.len(),
            peak: 0,
            summary: String::new(),
            assumptions: String::new(),
            engine: EngineKind::Omlx,
            from_advisor: plan.is_some(),
        };
        let Some(cap) = cap else {
            review.summary = "Select a local model with a known weight size.".into();
            review.assumptions = "Remote engines cannot be sized from this host's RAM.".into();
            return review;
        };
        let budget = &cap.budget;
        if budget.budget_bytes == 0 {
            review.summary = "Memory budget unavailable for this host.".into();
            return review;
        }
        let Some(&(peak, largest)) = demand.iter().max_by_key(|(_, d)| d.context) else {
            review.summary =
                "No complete active requests with known prompt sizes in this window.".into();
            review.assumptions =
                "Try a run with request telemetry or record through mlxtop proxy.".into();
            return review;
        };
        review.peak = peak;
        let engine = plan.map_or(cap.engine, |p| p.engine);
        review.engine = engine;
        let weights = plan.map_or(QuantChoice::Current, |p| p.quant_choice);
        let selected = Pick {
            ctx: plan.map_or(cap.context, |p| p.context_tokens),
            slots: plan.map_or(1, |p| p.concurrency),
            kv: plan.map_or(cap.kv, |p| p.kv_precision),
        };
        let max_slots = demand.iter().map(|(_, d)| d.slots).max().unwrap_or(1);
        review.summary = format!(
            "{} busy samples · peak {} tokens/request · {} running at once",
            demand.len(),
            largest.context,
            max_slots
        );
        let label = weights.short_label(engine.quant_family(), cap.model.quantization.as_deref());
        let mut caveats = vec![format!(
            "{} · {label} weights · {} budget",
            engine.label(),
            bytes(budget.budget_bytes)
        )];
        if !cap.model.kv_measured {
            caveats.push("KV size estimated".into());
        }
        if !cap.kv_known && plan.is_none_or(|p| !p.kv_is_live) {
            caveats.push("KV format assumed".into());
        }
        if cap.model.weights_include_overhead {
            caveats.push("footprint includes buffers".into());
        }
        if budget.budget_source.contains(" GPU VRAM") {
            caveats.push("pooled VRAM assumes sharding".into());
        }
        review.assumptions = caveats.join(" · ");

        let evaluate = |name, pick: Pick| {
            let e = evaluate_combo(&cap.model, budget, weights, pick.ctx, pick.kv, pick.slots);
            let mut row = Row {
                name,
                pick,
                grade: e.grade,
                free: e.headroom_bytes,
                hits: 0,
                first_miss: None,
                too_long: 0,
                too_many: 0,
            };
            for &(i, d) in demand {
                let long = d.context > pick.ctx;
                let busy = d.slots > u64::from(pick.slots);
                row.too_long += usize::from(long);
                row.too_many += usize::from(busy);
                if long || busy {
                    row.first_miss.get_or_insert((i, d));
                } else {
                    row.hits += 1;
                }
            }
            row
        };
        review.rows.push(evaluate("Selected", selected));
        let mut best: Option<Row> = None;
        let mut same: Option<Row> = None;
        let mut spare: Option<Row> = None;
        // Include an exact live or trained context between presets.
        let mut contexts = CONTEXT_PRESETS.to_vec();
        contexts.extend([selected.ctx, cap.model.context_cap()]);
        contexts.sort_unstable();
        contexts.dedup();
        for kv in KvPrecision::for_engine(engine, selected.kv) {
            for &ctx in &contexts {
                for slots in CONCURRENCY_PRESETS {
                    let pick = Pick { ctx, slots, kv };
                    let row = evaluate("", pick);
                    if row.grade == FitGrade::Overflow {
                        continue;
                    }
                    let consider = |place: &mut Option<Row>, name| {
                        if place
                            .as_ref()
                            .is_none_or(|other| row.rank(selected.kv) > other.rank(selected.kv))
                        {
                            *place = Some(Row {
                                name,
                                ..row.clone()
                            });
                        }
                    };
                    consider(&mut best, "Best fit");
                    if kv == selected.kv {
                        consider(&mut same, "Keep KV");
                    }
                    if row.grade == FitGrade::Comfortable {
                        consider(&mut spare, "12% spare");
                    }
                }
            }
        }
        for row in [best, same, spare].into_iter().flatten() {
            if !review.rows.iter().any(|r| r.pick == row.pick) {
                review.rows.push(row);
            }
        }
        review
    }

    pub(crate) fn navigate(&mut self, key: KeyCode) -> Option<usize> {
        match key {
            KeyCode::Down => {
                self.selected = (self.selected + 1).min(self.rows.len().saturating_sub(1))
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Enter => {
                return self
                    .rows
                    .get(self.selected)
                    .map(|r| r.first_miss.map_or(self.peak, |(i, _)| i))
            }
            _ => {}
        }
        None
    }

    /// Only copy changes representable by the Advisor's controls.
    pub(crate) fn preview(&self) -> Option<(usize, usize, KvPrecision)> {
        let row = self.rows.get(self.selected)?;
        if !self.from_advisor || self.selected == 0 || row.grade == FitGrade::Overflow {
            return None;
        }
        Some((
            CONTEXT_PRESETS.iter().position(|&v| v == row.pick.ctx)?,
            CONCURRENCY_PRESETS
                .iter()
                .position(|&v| v == row.pick.slots)?,
            row.pick.kv,
        ))
    }

    pub(crate) fn draw(
        &self,
        frame: &mut Frame,
        model: &str,
        time: impl Fn(usize) -> String,
        status: &str,
        preview: bool,
    ) {
        let area = frame.area();
        if area.is_empty() {
            return;
        }
        frame.render_widget(Block::default().style(Style::default().bg(PANEL)), area);
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let line = |s: &str, color| {
            Line::styled(
                compact_label(&format!(" {s}"), width),
                Style::default().fg(color),
            )
        };
        let section = |s: &str| {
            line(s, CYAN).style(
                Style::default()
                    .bg(SELECTED_ROW)
                    .add_modifier(Modifier::BOLD),
            )
        };
        let mut lines = vec![
            section(&format!("ADVISOR   Workload fit   {status}")),
            line(model, Color::White),
            line(&self.summary, Color::White),
            line(&self.assumptions, MUTED),
        ];
        if let Some(chosen) = self.rows.get(self.selected) {
            lines.push(Line::default());
            lines.push(section(
                "PLAN          CONTEXT  SLOTS  KV           COVERED    MARGIN",
            ));
            for (i, r) in self.rows.iter().enumerate() {
                let (color, margin) = match r.grade {
                    FitGrade::Overflow if r.free >= 0 => (RED, "model cap".into()),
                    FitGrade::Overflow => (RED, format!("−{}", bytes(r.free.unsigned_abs()))),
                    FitGrade::Tight => (YELLOW, format!("+{} tight", bytes(r.free as u64))),
                    FitGrade::Comfortable => (GREEN, format!("+{}", bytes(r.free as u64))),
                };
                let mark = if i == self.selected { "▸" } else { " " };
                let covered = format!("{}/{}", r.hits, self.size);
                let row = format!(
                    "{mark} {:<10} {:>8} {:>5}  {:<10} {:>9}    {margin}",
                    r.name,
                    r.pick.ctx,
                    r.pick.slots,
                    r.pick.kv.label(self.engine),
                    covered
                );
                let mut display = line(&row, color);
                if self.selected == i {
                    display = display.style(
                        Style::default()
                            .bg(SELECTED_ROW)
                            .add_modifier(Modifier::BOLD),
                    );
                }
                lines.push(display);
            }
            lines.push(Line::default());
            let detail = if let Some((i, d)) = chosen.first_miss {
                let mut reason = vec![format!("First miss {}", time(i))];
                if d.context > chosen.pick.ctx {
                    reason.push(format!("{} tokens over", d.context - chosen.pick.ctx));
                }
                if d.slots > u64::from(chosen.pick.slots) {
                    reason.push(format!(
                        "{} running for {} slots",
                        d.slots, chosen.pick.slots
                    ));
                }
                lines.push(line(&reason.join(" · "), Color::White));
                format!(
                    "Samples over context {} · over slots {} · either {}",
                    chosen.too_long,
                    chosen.too_many,
                    self.size - chosen.hits
                )
            } else {
                format!(
                    "Covers every observed request size and slot count · longest at {}",
                    time(self.peak)
                )
            };
            lines.push(line(&detail, Color::White));
            let outcome = if self.rows.iter().all(|r| r.grade == FitGrade::Overflow) {
                "No tested plan fits. Try a smaller weight quant in Advisor."
            } else if chosen.grade == FitGrade::Overflow {
                "This plan exceeds the budget or trained context. Select a fitting row."
            } else if chosen.hits < self.size {
                "Uncovered work may queue or need a longer context."
            } else if chosen.grade == FitGrade::Tight {
                "Little room for other allocations. Watch memory pressure."
            } else {
                "At least 12% of the estimated memory budget remains free."
            };
            lines.push(line(
                outcome,
                if chosen.grade == FitGrade::Overflow {
                    RED
                } else {
                    MUTED
                },
            ));
            lines.push(Line::default());
            lines.push(section("HOW TO READ THIS"));
            for note in [
                "Coverage checks individual prompt + output lengths and simultaneous slots.",
                "Margin reserves full context per slot. A negative value exceeds memory.",
                "Only fresh, sized work counts. Idle, queued and incomplete work is excluded.",
                "Estimated capacity only. Check KV support and device placement before use.",
                "No settings are sent to the server.",
            ] {
                lines.push(line(note, MUTED));
            }
        }
        lines.resize_with(height.saturating_sub(1), Line::default);
        let keys = if self.rows.is_empty() {
            "Esc back"
        } else if preview {
            "↑↓ plan · t try in Advisor · Enter inspect · Esc back"
        } else {
            "↑↓ plan · Enter inspect first miss or peak · Esc back"
        };
        lines.push(section(keys));
        frame.render_widget(Paragraph::new(lines), area);
    }
}

#[cfg(test)]
#[path = "tests/workload.rs"]
mod tests;
