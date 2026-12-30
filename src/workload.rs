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
#[derive(Clone, Copy, Debug)]
pub(crate) struct Demand {
    pub(crate) observed: Option<SystemTime>,
    pub(crate) context: u64,
    slots: u64,
}

impl Demand {
    /// A finished request establishes length, never simultaneous demand.
    pub(crate) fn finished(context: u64) -> Self {
        Self {
            observed: None,
            context,
            slots: 0,
        }
    }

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
    trials: crate::compare::Advice,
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
            trials: s.trials.clone(),
            model,
            budget: HardwareBudget::from_sample(s),
            engine: defaults.resolved_engine(s).0,
            context: defaults.effective_context(s),
            kv: defaults.effective_kv(s),
            kv_known: defaults.live_kv(s).is_some(),
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pick {
    ctx: u64,
    slots: u8,
    kv: KvPrecision,
}

#[derive(Clone, Debug)]
struct Row {
    name: &'static str,
    pick: Pick,
    grade: FitGrade,
    free: i64,
    hits: usize,
    done: usize,
    first_miss: Option<(usize, Demand)>,
    too_long: usize,
    too_many: usize,
}

impl Row {
    fn margin(&self) -> String {
        let free = bytes(self.free.unsigned_abs());
        match self.grade {
            FitGrade::Overflow if self.free >= 0 => "model cap".into(),
            FitGrade::Overflow => format!("−{free}"),
            FitGrade::Tight => format!("{free} tight"),
            FitGrade::Comfortable => format!("+{free}"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Review {
    rows: Vec<Row>,
    selected: usize,
    size: usize,
    finished: usize,
    peak: Option<usize>,
    best: Option<usize>,
    summary: String,
    assumptions: String,
    engine: EngineKind,
    evidence: Vec<String>,
    pub(crate) from_advisor: bool,
}

impl Review {
    pub(crate) fn new(
        cap: Option<&Capacity>,
        demand: &[(usize, Demand)],
        plan: Option<&crate::advisor::AdvisorReport>,
    ) -> Self {
        let mut review = Self {
            evidence: Vec::new(),
            rows: Vec::new(),
            selected: 0,
            size: demand.len(),
            finished: 0,
            peak: None,
            best: None,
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
        review.finished = demand.iter().filter(|(_, d)| d.slots == 0).count();
        review.size -= review.finished;
        let largest = demand.iter().max_by_key(|(_, d)| (d.context, d.slots > 0));
        review.peak = largest.map(|(i, _)| *i);
        let engine = plan.map_or(cap.engine, |p| p.engine);
        review.engine = engine;
        let weights = plan.map_or(QuantChoice::Current, |p| p.quant_choice);
        let selected = Pick {
            ctx: plan.map_or(cap.context, |p| p.context_tokens),
            slots: plan.map_or(1, |p| p.concurrency),
            kv: plan.map_or(cap.kv, |p| p.kv_precision),
        };
        let max_slots = demand.iter().map(|(_, d)| d.slots).max().unwrap_or(0);
        review.summary = match largest {
            Some((_, d)) => {
                let slots = if max_slots == 0 {
                    "slots unknown".into()
                } else {
                    format!("{max_slots} running at once")
                };
                format!(
                    "{} busy samples · peak {} tokens/request · {slots} · {} finished",
                    review.size, d.context, review.finished
                )
            }
            None => {
                "Target only · no sized work yet. Comparing the selected context and slots.".into()
            }
        };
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
        if budget.budget_source.starts_with("equal split") {
            caveats.push("equal shards limited by smallest GPU".into());
        } else if budget.budget_source.contains(" GPU VRAM") {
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
                done: 0,
                first_miss: None,
                too_long: 0,
                too_many: 0,
            };
            for &(i, d) in demand {
                let long = d.context > pick.ctx;
                let busy = d.slots > u64::from(pick.slots);
                row.too_long += usize::from(long && d.slots > 0);
                row.too_many += usize::from(busy);
                if long || busy {
                    row.first_miss.get_or_insert((i, d));
                } else if d.slots == 0 {
                    row.done += 1;
                } else {
                    row.hits += 1;
                }
            }
            row
        };
        review.rows.push(evaluate("Selected", selected));
        // Count each finished request once. Only active rosters can
        // establish overlap. With neither, aim for the requested settings.
        // Maximize the weaker of the two coverage fractions first.
        // Integer cross-products keep 100 polls of a single long request
        // from drowning out a handful of independent completions.
        let coverage = |r: &Row| {
            let done = r.done * review.size;
            let busy = r.hits * review.finished;
            (
                done.min(busy),
                done.max(busy),
                r.done,
                r.hits,
                if max_slots == 0 {
                    r.pick.slots.min(selected.slots)
                } else {
                    0
                },
                if demand.is_empty() {
                    r.pick.ctx.min(selected.ctx)
                } else {
                    0
                },
            )
        };
        let trials =
            (engine == cap.engine && weights == QuantChoice::Current).then_some(&cap.trials);
        if let Some(trials) = trials {
            review.evidence.clone_from(&trials.evidence);
        }
        let preferred = trials.and_then(|a| a.winner.as_deref());
        let rank = |r: &Row| {
            (
                coverage(r),
                r.grade == FitGrade::Comfortable,
                preferred.is_some_and(|p| {
                    format!(
                        "{}x{}/{}",
                        r.pick.ctx,
                        r.pick.slots,
                        r.pick.kv.label(engine)
                    )
                    .eq_ignore_ascii_case(p)
                }),
                r.pick.kv == selected.kv,
                (r.pick.kv.factor() * 100.0).round() as u32,
                r.free,
            )
        };
        let mut fits = Vec::new();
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
                    fits.push(row);
                }
            }
        }
        let Some(best) = fits.iter().max_by_key(|r| rank(r)) else {
            return review;
        };
        let useful = demand.is_empty() || best.done + best.hits > 0;
        if useful {
            review.best = Some(usize::from(best.pick != selected));
            if best.pick == selected {
                review.rows[0].name = "Best (sel)";
            }
        }
        let mut add = |name, row: Option<&Row>| {
            if let Some(row) = row {
                if !review.rows.iter().any(|r| r.pick == row.pick) {
                    review.rows.push(Row {
                        name,
                        ..row.clone()
                    });
                }
            }
        };
        add(if useful { "Best fit" } else { "Nearest" }, Some(best));
        add(
            "Keep KV",
            fits.iter()
                .filter(|r| r.pick.kv == selected.kv)
                .max_by_key(|r| rank(r)),
        );
        add(
            "12% spare",
            fits.iter()
                .filter(|r| r.grade == FitGrade::Comfortable)
                .max_by_key(|r| rank(r)),
        );
        add(
            "More room",
            fits.iter()
                .filter(|r| coverage(r) == coverage(best) && r.free > best.free)
                .max_by_key(|r| (r.free, rank(r))),
        );
        // Keep one dimension constant so the cost of scaling is visible.
        add(
            "Longer",
            fits.iter()
                .filter(|r| r.pick.slots == best.pick.slots && r.pick.ctx > best.pick.ctx)
                .max_by_key(|r| (r.pick.ctx, rank(r))),
        );
        add(
            "More slots",
            fits.iter()
                .filter(|r| r.pick.ctx == best.pick.ctx && r.pick.slots > best.pick.slots)
                .max_by_key(|r| (r.pick.slots, rank(r))),
        );
        review
    }

    const COLUMNS: &'static str =
        "  PLAN       CONTEXT SLOTS KV             DONE      BUSY  MARGIN";

    fn row_text(&self, mark: &str, r: &Row) -> String {
        let count = |hits, total| {
            if total == 0 {
                "—".to_owned()
            } else {
                format!("{hits}/{total}")
            }
        };
        format!(
            "{mark} {:10} {:>7} {:>5} {:8} {:>9} {:>9}  {}",
            r.name,
            r.pick.ctx,
            r.pick.slots,
            r.pick.kv.label(self.engine),
            count(r.done, self.finished),
            count(r.hits, self.size),
            r.margin()
        )
    }

    /// A compact, always visible comparison in Advisor. The full list and
    /// individual misses are available with f.
    pub(crate) fn overview(&self, width: usize, height: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let mut push = |s: &str, color| {
            lines.push(Line::styled(
                compact_label(s, width),
                Style::default().fg(color),
            ))
        };
        let basis = if self.peak.is_none() {
            "Target only"
        } else if self.size == 0 {
            "Finished sizes · slots unknown"
        } else {
            "Recent work"
        };
        let status = if self.rows.is_empty() {
            self.summary.as_str()
        } else if self.rows.iter().all(|r| r.grade == FitGrade::Overflow) {
            "No fit · try smaller weights"
        } else if self.best.is_none() {
            "No sized work fits"
        } else {
            basis
        };
        push(
            &format!(" Best options · {status} · estimated · f details"),
            CYAN,
        );
        if self.rows.is_empty() {
            return lines;
        }
        push(Self::COLUMNS, MUTED);
        for (i, r) in self.rows.iter().take(height.saturating_sub(2)).enumerate() {
            let color = if r.grade == FitGrade::Overflow {
                RED
            } else if r.grade == FitGrade::Tight || r.done < self.finished || r.hits < self.size {
                YELLOW
            } else if self.best == Some(i) {
                GREEN
            } else {
                Color::White
            };
            push(&self.row_text(" ", r), color);
        }
        for line in &self.evidence {
            push(&format!(" {line}"), CYAN);
        }
        lines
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
                    .and_then(|r| r.first_miss.map(|(i, _)| i).or(self.peak))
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
            lines.push(section(Self::COLUMNS));
            for (i, r) in self.rows.iter().enumerate() {
                let mark = if i == self.selected { "▸" } else { " " };
                let color = match r.grade {
                    FitGrade::Overflow => RED,
                    FitGrade::Tight => YELLOW,
                    FitGrade::Comfortable if r.done < self.finished || r.hits < self.size => YELLOW,
                    FitGrade::Comfortable => GREEN,
                };
                let mut display = line(&self.row_text(mark, r), color);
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
            for measured in &self.evidence {
                lines.push(line(measured, CYAN));
            }
            let detail = if self.peak.is_none() {
                "No measured coverage yet. Compare context and slots with Selected.".into()
            } else if let Some((i, d)) = chosen.first_miss {
                let mut reason = vec![format!("First miss {}", time(i))];
                if d.context > chosen.pick.ctx {
                    reason.push(format!("{} tokens over", d.context - chosen.pick.ctx));
                }
                if d.slots > u64::from(chosen.pick.slots) {
                    let slots = chosen.pick.slots;
                    let unit = if slots == 1 { "slot" } else { "slots" };
                    reason.push(format!("{} running for {slots} {unit}", d.slots));
                }
                lines.push(line(&reason.join(" · "), Color::White));
                if self.size == 0 {
                    format!(
                        "{} finished requests exceed this context. Slot demand is unknown.",
                        self.finished - chosen.done
                    )
                } else if self.finished > 0 {
                    format!(
                        "Finished over context {} · busy over context {} · over slots {}",
                        self.finished - chosen.done,
                        chosen.too_long,
                        chosen.too_many
                    )
                } else {
                    format!(
                        "Busy samples over context {} · over slots {} · either {}",
                        chosen.too_long,
                        chosen.too_many,
                        self.size - chosen.hits
                    )
                }
            } else if self.size == 0 {
                format!(
                    "All finished lengths fit · longest at {} · slot demand unknown",
                    time(self.peak.unwrap_or_default())
                )
            } else {
                format!(
                    "Covers every observed request size and slot count · longest at {}",
                    time(self.peak.unwrap_or_default())
                )
            };
            lines.push(line(&detail, Color::White));
            let outcome = if self.rows.iter().all(|r| r.grade == FitGrade::Overflow) {
                "No tested plan fits. Try a smaller weight quant in Advisor."
            } else if chosen.grade == FitGrade::Overflow {
                "This plan exceeds the budget or trained context. Select a fitting row."
            } else if chosen.hits < self.size || chosen.done < self.finished {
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
                "DONE checks final prompt + output. BUSY also checks simultaneous slots.",
                "Margin reserves full context per slot. A negative value exceeds memory.",
                "Only sized work counts. A dash means no evidence for that column.",
                "Estimated capacity only. Check KV support and device placement before use.",
                "No settings are sent to the server.",
            ] {
                lines.push(line(note, MUTED));
            }
        }
        lines.resize_with(height.saturating_sub(1), Line::default);
        let keys = if self.rows.is_empty() {
            "Esc back"
        } else if self.peak.is_none() && preview {
            "↑↓ plan · t try in Advisor · Esc back"
        } else if self.peak.is_none() {
            "↑↓ plan · Esc back"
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
