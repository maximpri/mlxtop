// SPDX-License-Identifier: MIT
//! A fixed window onto the run. Keep one small, immutable row per poll,
//! not a copy of the dashboard, the process list or every request.
use crate::app::App;
use crate::chart_render::plot::InlineTrace;
use crate::collector::CollectorView;
use crate::diagnosis::{Finding, Verdict};
use crate::domain::Tone;
use crate::formatting::{bytes, compact_label, llm_runtime_label, pressure_state_label, rate};
use crate::temperature::Unit;
use crate::theme::{BLUE, CYAN, DIM, GREEN, MUTED, PANEL, SELECTED_ROW, YELLOW};
use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::Arc;

pub(crate) type Timeline = VecDeque<Arc<Moment>>;

#[derive(Clone, Copy, PartialEq)]
enum Metric {
    Generation,
    Prefill,
    Active,
    Queued,
    Longest,
    Gpu,
    Room,
    Paging,
    Compression,
    Compressed,
    Cache,
    KvFill,
    GpuMemory,
    Disk,
    Temperature,
    Power,
    Resident,
}

use Metric::*;

const METRICS: [Metric; 17] = [
    Generation,
    Prefill,
    Active,
    Queued,
    Longest,
    Gpu,
    Room,
    Paging,
    Compression,
    Compressed,
    Cache,
    KvFill,
    GpuMemory,
    Disk,
    Temperature,
    Power,
    Resident,
];

impl Metric {
    fn label(self) -> &'static str {
        match self {
            Generation => "Gen tok/s",
            Prefill => "Prefill tok/s",
            Active => "Active",
            Longest => "Max context",
            Queued => "Queued",
            Gpu => "GPU load",
            Room => "Headroom",
            Paging => "Paging",
            Compression => "Compression",
            Compressed => "Compressed",
            Cache => "Reuse",
            KvFill => "KV occupancy",
            GpuMemory => "GPU memory",
            Disk => "Engine reads",
            Temperature => "GPU temp",
            Power => "GPU power",
            Resident => "Resident RAM",
        }
    }

    fn color(self) -> Color {
        match self {
            Generation | Active | Disk => CYAN,
            Room | Cache => GREEN,
            _ => BLUE,
        }
    }

    fn format(self, value: u64, unit: Unit, change: bool) -> String {
        match self {
            Generation | Prefill => format!("{:.1}", value as f64 / 10.0),
            Active | Queued | Longest => value.to_string(),
            Gpu | Cache | KvFill if change => format!("{value} pp"),
            Gpu | Cache | KvFill => format!("{value}%"),
            Room | Resident | GpuMemory | Compressed => bytes(value),
            Paging | Compression | Disk => rate(value),
            Temperature if change && unit == Unit::Fahrenheit => {
                format!("{:.1}°F", value as f64 * 1.8)
            }
            Temperature => unit.format(value),
            Power => format!("{:.1} W", value as f64 / 1000.0),
        }
    }
}

pub(crate) struct Moment {
    stamp: Option<u64>,
    time: String,
    runtime: String,
    model: String,
    remote: bool,
    status: String,
    pressure: &'static str,
    finding: Finding,
    demand: Option<crate::workload::Demand>,
    // Only the local history number and final context. The proxy repeats
    // recent completions, often reporting sizes for the first time at EOF.
    finished: Vec<(u64, u64)>,
    capacity: Option<Box<crate::workload::Capacity>>,
    can_compare: bool,
    baseline: String,
    unusual: String,
    values: [Option<u64>; METRICS.len()],
    tones: [Option<Tone>; METRICS.len()],
}

pub(crate) fn turn_host(history: &Timeline, t: &crate::agent_turn::Turn) -> String {
    let start = t.end.saturating_sub(t.duration);
    let samples: Vec<_> = history
        .iter()
        .filter(|p| !p.remote && p.stamp.is_some_and(|x| x >= start && x <= t.end))
        .collect();
    if samples.is_empty() {
        return "No host poll during this turn".into();
    }
    let peak = |metric: Metric| {
        let i = METRICS.iter().position(|m| *m == metric)?;
        samples.iter().filter_map(|p| p.values[i]).max()
    };
    let gpu = peak(Gpu).map_or_else(|| "—".into(), |v| format!("{v}%"));
    let paging = peak(Paging).map_or_else(
        || "—".into(),
        |v| format!("{}/s", crate::formatting::bytes(v)),
    );
    let pressure = samples
        .iter()
        .map(|p| p.pressure)
        .max_by_key(|p| match *p {
            "critical" => 3,
            "watch" => 2,
            "normal" => 1,
            _ => 0,
        })
        .unwrap_or("unavailable");
    format!(
        "{} polls · GPU peak {gpu} · paging peak {paging} · pressure {pressure}",
        samples.len()
    )
}

impl Moment {
    pub(crate) fn capture(view: &CollectorView, mut finding: Finding) -> Arc<Self> {
        let s = &view.current;
        let fresh = s.llm_fresh();
        let room = crate::memory_headroom::left_for(s, s.gpu_memory()).map(|left| left.bytes());
        // A recording can come from someone else's machine. Discard control
        // characters before a field reaches the terminal, including in advice.
        let clean = |text: &str| text.chars().filter(|c| !c.is_control()).collect::<String>();
        for part in [
            &mut finding.title,
            &mut finding.evidence,
            &mut finding.context,
            &mut finding.next,
        ] {
            part.retain(|c| !c.is_control());
        }
        let insight = &s.correlation;
        let phase = insight.phase.word();
        let mut baseline = String::new();
        let mut unusual = String::new();
        if fresh {
            if let Some((usual, _)) = insight.usual_speed {
                baseline = format!("Usual {phase} {usual:.1} tok/s");
                if !insight.usual_for.is_empty() {
                    baseline.push_str(" · ");
                    baseline.push_str(&clean(&insight.usual_for));
                }
            } else if let Some((have, needed)) = insight.baseline_progress {
                baseline = format!("Learning {phase} speed · {have}/{needed} samples");
            }
            if !insight.notes.is_empty() {
                unusual = clean(&insight.notes.join(" · "));
            }
        }
        let demand = crate::workload::Demand::of(s);
        let finished = s
            .llm_requests
            .iter()
            .filter(|r| {
                !s.llm_remote
                    && s.llm_status != "stale"
                    && r.completed
                    && !r.queued
                    && !r.id.is_empty()
                    && r.prompt > 0
                    && r.provider == s.llm_provider
                    && r.model == s.llm_model
            })
            .filter_map(|r| {
                Some((
                    view.request_history.entry_for(r)?.number,
                    r.prompt.saturating_add(r.output?),
                ))
            })
            .collect();
        Arc::new(Self {
            stamp: s.ts,
            time: compact_label(&clean(&s.updated), 8),
            runtime: if s.no_runtime() {
                String::new()
            } else {
                clean(&llm_runtime_label(s))
            },
            model: clean(&s.llm_model),
            remote: s.llm_remote,
            status: clean(&s.llm_status),
            pressure: pressure_state_label(s),
            finding,
            demand,
            finished,
            capacity: crate::workload::Capacity::of(s),
            can_compare: (s.no_runtime() || fresh) && !insight.slow && !insight.is_material_drop(),
            baseline,
            unusual,
            tones: METRICS.map(|metric| match metric {
                Generation => Some(view.generation_history.back()?.tone),
                Prefill => Some(view.prefill_history.back()?.tone),
                Cache => Some(view.cache_history.back()?.tone),
                Gpu => Some(view.gpu_history.back()?.tone),
                Room | Resident => Some(s.pressure_tone),
                Compression => Some(view.compression_history.back()?.tone),
                Temperature => Some(view.gpu_temperature_history.back()?.tone),
                Power => Some(view.gpu_power_history.back()?.tone),
                Queued => Some(Tone::Yellow),
                _ => None,
            }),
            values: METRICS.map(|metric| match metric {
                Generation if fresh => view.generation_history.back()?.value,
                Prefill if fresh => view.prefill_history.back()?.value,
                Longest => demand.map(|d| d.context),
                Active if fresh => s.llm_active_requests,
                Queued if fresh => s.llm_waiting_requests,
                Cache if fresh => view.cache_history.back()?.value,
                KvFill if fresh => s
                    .llm_extras
                    .kv_occupancy_ratio
                    .filter(|r| (0.0..=1.0).contains(r))
                    .map(|r| (100.0 * r).round() as u64),
                Disk => s.disk.read,
                Gpu => s.gpu_util.map(u64::from),
                GpuMemory => view.gpu_memory_history.back().copied().flatten(),
                Room => room,
                Resident if room.is_none() => s.resident_memory,
                Paging => s.paging_measured().then(|| s.paging_churn()),
                Compressed if !s.apple_gpu() && s.compressor > 0 => Some(s.compressor),
                Compression if s.apple_gpu() || s.compress > 0 || s.decompress > 0 => {
                    view.compression_history.back()?.value
                }
                Temperature => s.hottest_gpu_celsius(),
                Power => s.gpu_power_mw(),
                _ => None,
            }),
        })
    }

    fn issue(&self) -> Option<Verdict> {
        let f = &self.finding;
        (f.actionable && f.verdict != Verdict::NoRuntime).then_some(f.verdict)
    }

    /// Lead with an inference symptom if there is one. A later transient
    /// host warning should not bury the wait or slowdown being investigated.
    fn priority(&self) -> u8 {
        match self.finding.verdict {
            Verdict::GenerationStalled
            | Verdict::GenerationSlowed
            | Verdict::PrefillSlowed
            | Verdict::FirstTokenWait => 2,
            _ if self.finding.tone == Tone::Red => 1,
            _ => 0,
        }
    }

    fn same_runtime(&self, other: &Self) -> bool {
        self.runtime == other.runtime && self.model == other.model && self.remote == other.remote
    }
}

/// The same contiguous run feeds the live comparison and frozen inspector.
/// Deduplicate by request number independently of repeated sample times.
pub(crate) fn workload_window(
    points: &Timeline,
    cursor: usize,
) -> Vec<(usize, crate::workload::Demand)> {
    let Some(point) = points.get(cursor) else {
        return Vec::new();
    };
    let start = (0..cursor)
        .rev()
        .find(|&i| !point.same_runtime(&points[i]))
        .map_or(0, |i| i + 1);
    let mut demand = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut last = None;
    for (i, p) in points
        .iter()
        .enumerate()
        .skip(start)
        .take_while(|(_, p)| point.same_runtime(p))
    {
        if let Some(d) = p.demand {
            if d.observed.is_none() || d.observed != last {
                last = d.observed;
                demand.push((i, d));
            }
        }
        for &(number, size) in &p.finished {
            if seen.insert(number) {
                demand.push((i, crate::workload::Demand::finished(size)));
            }
        }
    }
    demand
}

/// Draw one column per poll for the current server, keeping gaps. Exclude
/// local GPU readings altogether when watching a remote engine.
pub(crate) fn serving_history(points: &Timeline, width: usize, unit: Unit) -> Vec<Line<'static>> {
    let Some(current) = points.back() else {
        return Vec::new();
    };
    let count = points
        .iter()
        .rev()
        .take(width.saturating_sub(31))
        .take_while(|p| current.same_runtime(p))
        .count();
    if count == 0 {
        return Vec::new();
    }
    let start = points.len() - count;
    let source = if current.remote {
        "remote engine only"
    } else {
        "engine + host"
    };
    let mut lines = vec![Line::from(text(
        format!(" {count} polls · {source} · newest at right · i inspect"),
        MUTED,
    ))
    .style(Style::default().bg(SELECTED_ROW))];
    for metric in [
        Generation,
        Queued,
        KvFill,
        Gpu,
        GpuMemory,
        Power,
        Temperature,
        Paging,
        Room,
        Active,
        Cache,
        Disk,
    ] {
        if current.remote && !matches!(metric, Generation | Queued | KvFill | Active | Cache) {
            continue;
        }
        let slot = METRICS.iter().position(|m| *m == metric).unwrap();
        if !(start..points.len()).any(|i| points[i].values[slot].is_some()) {
            continue;
        }
        let now =
            current.values[slot].map_or_else(|| "—".into(), |v| metric.format(v, unit, false));
        let mut spans = vec![text(
            format!(" {:<14}{:>13}  ", metric.label(), now),
            metric.color(),
        )];
        let peak = trace_peak(points, metric, slot, start..points.len());
        let mut line = InlineTrace::default();
        for p in points.iter().skip(start) {
            let (glyph, color) = trace_point(p, metric, slot, peak, &mut line);
            spans.push(text(glyph.to_string(), color));
        }
        lines.push(Line::from(spans));
    }
    lines
}

fn trace_peak(
    points: &Timeline,
    metric: Metric,
    slot: usize,
    mut indices: std::ops::Range<usize>,
) -> u64 {
    match metric {
        Gpu | Cache | KvFill => 100,
        _ => indices
            .by_ref()
            .filter_map(|i| points[i].values[slot])
            .max()
            .unwrap_or(1)
            .max(1),
    }
}

fn trace_point(
    point: &Moment,
    metric: Metric,
    slot: usize,
    peak: u64,
    line: &mut InlineTrace,
) -> (char, Color) {
    match point.values[slot] {
        None => {
            *line = InlineTrace::default();
            (' ', DIM)
        }
        Some(value) => {
            use crate::{chart_render::plot::Series, domain::ChartMetric};
            let series = match metric {
                Gpu => Series::Metric(ChartMetric::Gpu),
                Power => Series::Metric(ChartMetric::GpuPower),
                Temperature => Series::Temperature,
                GpuMemory | KvFill | Room | Resident | Compressed => Series::Level,
                Cache => Series::Share,
                Generation => Series::Metric(ChartMetric::Generation),
                Prefill => Series::Metric(ChartMetric::Prefill),
                _ => Series::Activity,
            };
            let glyph = series.inline(value, peak, line);
            (
                glyph,
                point.tones[slot].map_or_else(|| metric.color(), Tone::color),
            )
        }
    }
}

/// A click is resolved against the window that was actually drawn.
#[derive(Default, Clone, Copy)]
struct Hits {
    traces: Rect,
    first: usize,
    changes: Rect,
    top: usize,
}

pub(crate) struct Inspector {
    points: Timeline,
    pub(crate) review: Option<crate::workload::Review>,
    /// The first sample of each distinct warning, and its preceding reference.
    issues: Vec<(usize, Option<usize>)>,
    /// Also include changes of model, engine state and recoveries for context.
    changes: Vec<usize>,
    cursor: usize,
    pin: Option<usize>,
    /// None during live inspection, otherwise the number of skipped lines.
    replay: Option<usize>,
    hits: Cell<Hits>,
}

impl Inspector {
    pub(crate) fn new(points: Timeline, replay: Option<usize>) -> Self {
        let mut issues = Vec::new();
        let mut changes = Vec::new();
        let mut last_calm = None;
        for (i, point) in points.iter().enumerate() {
            let prev = i.checked_sub(1).map(|j| &points[j]);
            let different = prev.is_none_or(|p| !p.same_runtime(point));
            if different {
                last_calm = None;
            }
            let transition = different || prev.is_some_and(|p| p.issue() != point.issue());
            if transition || prev.is_some_and(|p| p.status != point.status) {
                changes.push(i);
            }
            if transition && point.issue().is_some() {
                issues.push((i, last_calm));
            }
            if point.issue().is_none()
                && point.can_compare
                && point.finding.verdict != Verdict::CollectingBaseline
            {
                last_calm = Some(i);
            }
        }
        let cursor = issues
            .iter()
            .max_by_key(|&&(i, _)| points[i].priority())
            .map_or(points.len().saturating_sub(1), |&(i, _)| i);
        Self {
            points,
            review: None,
            issues,
            changes,
            cursor,
            pin: None,
            replay,
            hits: Cell::default(),
        }
    }

    pub(crate) fn fill_if_empty(&mut self, timeline: &Timeline) {
        if self.points.is_empty() && !timeline.is_empty() {
            *self = Self::new(timeline.clone(), None);
        }
    }

    pub(crate) fn fit(&mut self, plan: Option<&crate::advisor::AdvisorReport>) {
        if plan.is_some() {
            self.cursor = self.points.len().saturating_sub(1);
        }
        let Some(point) = self.points.get(self.cursor) else {
            return;
        };
        self.review = Some(crate::workload::Review::new(
            point.capacity.as_deref(),
            &workload_window(&self.points, self.cursor),
            plan,
        ));
    }

    pub(crate) fn preview(
        &self,
        live: &Timeline,
    ) -> Option<(usize, usize, crate::advisor::KvPrecision)> {
        let review = self.review.as_ref()?;
        let latest = live.back()?;
        if latest.capacity.is_none() || !self.points.get(self.cursor)?.same_runtime(latest) {
            return None;
        }
        review.preview()
    }

    pub(crate) fn is_replay(&self) -> bool {
        self.replay.is_some()
    }

    fn reference(&self) -> (Option<usize>, &'static str) {
        if let Some(i) = self.pin {
            return (Some(i), "PINNED");
        }
        if self.points[self.cursor].issue().is_some() {
            let at = self.issues.partition_point(|&(i, _)| i <= self.cursor);
            if let Some(i) = self.issues[at - 1].1 {
                return (Some(i), "BEFORE");
            }
        }
        let prev = self
            .cursor
            .checked_sub(1)
            .filter(|&i| self.points[i].same_runtime(&self.points[self.cursor]));
        (prev, "PREVIOUS")
    }

    pub(crate) fn navigate(&mut self, code: KeyCode) {
        if let Some(review) = &mut self.review {
            if let Some(i) = review.navigate(code) {
                self.cursor = i;
                self.review = None;
            }
            return;
        }
        if code == KeyCode::Char('f') {
            self.fit(None);
            return;
        }
        let Some(last) = self.points.len().checked_sub(1) else {
            return;
        };
        let at = self.cursor;
        self.cursor = match code {
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Left => at.saturating_sub(1),
            KeyCode::Right => (at + 1).min(last),
            KeyCode::PageUp => at.saturating_sub(10),
            KeyCode::PageDown => (at + 10).min(last),
            KeyCode::Up => {
                let pos = self.issues.partition_point(|&(i, _)| i < at);
                pos.checked_sub(1).map_or(at, |j| self.issues[j].0)
            }
            KeyCode::Down => {
                let pos = self.issues.partition_point(|&(i, _)| i <= at);
                self.issues.get(pos).map_or(at, |&(i, _)| i)
            }
            KeyCode::Char(' ') => {
                self.pin = self.pin.is_none().then_some(at);
                at
            }
            _ => at,
        };
    }

    pub(crate) fn mouse(&mut self, mouse: MouseEvent) {
        if self.review.is_some() {
            return;
        }
        let hits = self.hits.get();
        let inside = |r: Rect| {
            (r.x..r.right()).contains(&mouse.column) && (r.y..r.bottom()).contains(&mouse.row)
        };
        match mouse.kind {
            MouseEventKind::ScrollUp => self.navigate(KeyCode::Left),
            MouseEventKind::ScrollDown => self.navigate(KeyCode::Right),
            MouseEventKind::Down(MouseButton::Left) if inside(hits.traces) => {
                self.cursor = hits.first + usize::from(mouse.column - hits.traces.x);
            }
            MouseEventKind::Down(MouseButton::Left) if inside(hits.changes) => {
                self.cursor = self.changes[hits.top + usize::from(mouse.row - hits.changes.y)];
            }
            _ => {}
        }
    }
}

fn text(value: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(value.into(), Style::default().fg(color))
}

fn window(index: usize, len: usize, width: usize) -> usize {
    index
        .saturating_sub(width / 2)
        .min(len.saturating_sub(width))
}

/// Number of columns left of the traces, including the leading margin.
const LABEL: usize = 15;
const FIELD: usize = 13;
const TRACE: usize = LABEL + 3 * FIELD + 2;

fn field(value: &str, color: Color) -> Span<'static> {
    let value = compact_label(value, FIELD - 1);
    text(format!("{value:>FIELD$}"), color)
}

impl Inspector {
    pub(crate) fn draw(&self, frame: &mut Frame, app: &App) {
        let area = frame.area();
        self.hits.set(Hits::default());
        if area.is_empty() {
            return;
        }
        if let Some(review) = &self.review {
            let status = if self.is_replay() {
                "REPLAY"
            } else if app.alert.is_some() {
                "▲ LIVE ALARM"
            } else if app.sampler_disconnected {
                "STOPPED"
            } else if app.paused {
                "PAUSED"
            } else {
                "LIVE · fixed window"
            };
            review.draw(
                frame,
                &self.points[self.cursor].model,
                |i| self.points[i].time.clone(),
                status,
                self.preview(&app.collector.timeline).is_some(),
            );
            return;
        }
        frame.render_widget(Block::default().style(Style::default().bg(PANEL)), area);
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let row = |y: usize| Rect::new(area.x, area.y + y as u16, area.width, 1);
        let close = if self.is_replay() {
            "Esc quit"
        } else {
            "Esc back"
        };
        let mut keys = format!(" {close} · ←→ sample");
        let pin = if self.pin.is_some() {
            "Space unpin"
        } else {
            "Space pin"
        };
        for hint in [
            pin,
            "↑↓ issue",
            "f fit",
            "Home/End first/last",
            "PgUp/Dn ±10",
            "m mouse",
            "q quit",
        ] {
            if keys.chars().count() + hint.chars().count() + 3 <= width {
                keys.push_str(" · ");
                keys.push_str(hint);
            }
        }
        frame.render_widget(
            Paragraph::new(Line::from(text(keys, MUTED))),
            row(height - 1),
        );
        let Some(point) = self.points.get(self.cursor) else {
            frame.render_widget(Paragraph::new(" Inspect · waiting for a sample"), row(0));
            return;
        };
        let mut lines = vec![self.header(app, width)];
        let (reference, _) = self.reference();
        let other = reference.map(|i| &self.points[i]);
        let mismatch = other.is_some_and(|p| !point.same_runtime(p));
        Self::assessment(&mut lines, point, width, height, mismatch);
        let mut hits = self.readings(&mut lines, area, app.temperature_unit);
        self.transitions(&mut lines, area, &mut hits);
        self.hits.set(hits);
        lines.truncate(height.saturating_sub(1).max(1));
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn assessment(
        lines: &mut Vec<Line<'static>>,
        point: &Moment,
        width: usize,
        height: usize,
        mismatch: bool,
    ) {
        let room = width.saturating_sub(3);
        let f = &point.finding;
        let symbol = if point.issue().is_some() {
            "▲"
        } else {
            "●"
        };
        let mut verdict = format!(" {symbol} {}", f.title);
        let show_evidence = point.issue().is_some() && !f.evidence.is_empty();
        let beside =
            show_evidence && verdict.chars().count() + f.evidence.chars().count() + 3 <= width;
        if beside {
            verdict.push_str(" · ");
            verdict.push_str(&f.evidence);
        }
        lines.push(
            Line::from(text(compact_label(&verdict, width), f.tone.color()))
                .style(Style::default().add_modifier(Modifier::BOLD)),
        );
        if height >= 9 {
            let identity = if point.runtime.is_empty() {
                format!("Host only · pressure {}", point.pressure)
            } else {
                let remote = if point.remote {
                    "Remote engine · local sensors · "
                } else {
                    ""
                };
                format!(
                    "{remote}{} · {} · pressure {} · {}",
                    point.runtime, point.status, point.pressure, point.model
                )
            };
            lines.push(Line::from(text(
                format!(" {}", compact_label(&identity, room)),
                MUTED,
            )));
            if mismatch {
                lines.push(Line::from(text(
                    " Different engine or model · changes hidden",
                    YELLOW,
                )));
            }
            if height >= 14 && point.issue().is_some() {
                let mut detail = Vec::new();
                if show_evidence && !beside {
                    detail.push(f.evidence.as_str());
                }
                if !f.context.is_empty() && !f.context.starts_with("Pressure ") {
                    detail.push(f.context.as_str());
                }
                if !detail.is_empty() {
                    lines.push(Line::from(text(
                        format!(" {}", compact_label(&detail.join(" · "), room)),
                        Color::White,
                    )));
                }
                if !f.next.is_empty() {
                    let wrapped = crate::view_chrome::hanging(" → ", &f.next, width);
                    let limit = if height >= 24 {
                        3
                    } else if height >= 20 {
                        2
                    } else {
                        1
                    };
                    for (i, line) in wrapped.iter().take(limit).enumerate() {
                        let more = i + 1 == limit && wrapped.len() > limit;
                        let body = if more {
                            format!("{line}…")
                        } else {
                            line.clone()
                        };
                        lines.push(Line::from(text(compact_label(&body, width), MUTED)));
                    }
                }
            }
        }
        // Keep the timeline steady as the cursor crosses a warning.
        let reserved = if height >= 24 {
            7
        } else if height >= 20 {
            6
        } else {
            0
        };
        if lines.len() < reserved && !point.baseline.is_empty() {
            lines.push(Line::from(text(
                format!(" {}", compact_label(&point.baseline, room)),
                CYAN,
            )));
        }
        if lines.len() < reserved && !point.unusual.is_empty() {
            let evidence = format!(" Unusual · {}", point.unusual);
            lines.push(Line::from(text(compact_label(&evidence, width), MUTED)));
        }
        lines.resize_with(reserved.max(lines.len()), Line::default);
    }

    fn readings(&self, lines: &mut Vec<Line<'static>>, area: Rect, unit: Unit) -> Hits {
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let point = &self.points[self.cursor];
        let (reference, label) = self.reference();
        let other = reference.map(|i| &self.points[i]);
        let mismatch = other.is_some_and(|p| !point.same_runtime(p));
        // The time axis is shared. A missing measurement never closes up
        // the gap, even when one engine or one sensor disappears mid-run.
        let count = if width >= TRACE + 12 && height >= 7 {
            width.saturating_sub(TRACE + 1).min(self.points.len())
        } else {
            0
        };
        let first = window(self.cursor, self.points.len(), count);
        let columns = (width.saturating_sub(LABEL) / FIELD).clamp(1, 3);
        let mut titles = vec![text(" READING       ", MUTED), field("SELECTED", CYAN)];
        let mut times = vec![
            text(" TIME          ", DIM),
            field(&point.time, Color::White),
        ];
        if columns >= 2 {
            titles.push(field(label, MUTED));
            times.push(field(other.map_or("—", |p| &p.time), MUTED));
        }
        if columns >= 3 {
            titles.push(field("CHANGE", MUTED));
            times.push(field("", DIM));
        }
        if count > 0 {
            let plural = if count == 1 { "" } else { "s" };
            titles.push(text(format!("  {count} sample{plural}"), MUTED));
            times.push(Span::raw("  "));
            for i in first..first + count {
                times.push(if i == self.cursor {
                    text("▼", CYAN)
                } else if Some(i) == reference {
                    text("◆", Color::White)
                } else if self.points[i].issue().is_some() {
                    text("▲", YELLOW)
                } else {
                    text("─", DIM)
                });
            }
        }
        if height >= 7 {
            lines.extend([
                Line::from(titles).style(Style::default().bg(SELECTED_ROW)),
                Line::from(times),
            ]);
        }
        let table_top = lines.len();
        let mut hits = Hits {
            first,
            ..Hits::default()
        };
        let available = height.saturating_sub(table_top + 1);
        for (slot, &metric) in METRICS.iter().enumerate() {
            if lines.len() >= table_top + available {
                break;
            }
            let value = point.values[slot];
            let before = other.and_then(|p| p.values[slot]);
            if value.is_none()
                && before.is_none()
                && !(first..first + count).any(|i| self.points[i].values[slot].is_some())
            {
                continue;
            }
            let format =
                |v: Option<u64>| v.map_or_else(|| "—".into(), |v| metric.format(v, unit, false));
            let mut spans = vec![
                text(format!(" {:<14}", metric.label()), metric.color()),
                field(&format(value), Color::White),
            ];
            if columns >= 2 {
                spans.push(field(&format(before), MUTED));
            }
            if columns >= 3 {
                let delta = value.zip(before).filter(|_| !mismatch).map(|(v, b)| {
                    let sign = if v > b {
                        "+"
                    } else if v < b {
                        "−"
                    } else {
                        ""
                    };
                    format!("{sign}{}", metric.format(v.abs_diff(b), unit, true))
                });
                spans.push(field(
                    delta.as_deref().unwrap_or("—"),
                    if value != before && delta.is_some() {
                        Color::White
                    } else {
                        DIM
                    },
                ));
            }
            if count > 0 {
                spans.push(Span::raw("  "));
                self.trace(&mut spans, metric, slot, first..first + count, reference);
            }
            lines.push(Line::from(spans));
        }
        if lines.len() == table_top {
            lines.push(Line::from(text(" No readings in this window", MUTED)));
        }
        if count > 0 && height > table_top {
            hits.traces = Rect::new(
                area.x + TRACE as u16,
                area.y + table_top as u16 - 1,
                count as u16,
                (lines.len() - table_top + 1) as u16,
            );
        }
        hits
    }

    fn transitions(&self, lines: &mut Vec<Line<'static>>, area: Rect, hits: &mut Hits) {
        let height = usize::from(area.height);
        let remaining = height.saturating_sub(lines.len() + 1);
        if remaining >= 3 && self.changes.len() > 1 {
            lines.push(Line::from(""));
            lines
                .push(Line::from(text(" CHANGES", MUTED)).style(Style::default().bg(SELECTED_ROW)));
            let at = self
                .changes
                .partition_point(|&i| i <= self.cursor)
                .saturating_sub(1);
            let rows = (remaining - 2).min(self.changes.len());
            hits.top = window(at, self.changes.len(), rows);
            hits.changes = Rect::new(area.x, area.y + lines.len() as u16, area.width, rows as u16);
            for &i in &self.changes[hits.top..hits.top + rows] {
                let p = &self.points[i];
                let marker = if i == self.cursor {
                    "▶"
                } else if Some(i) == self.pin {
                    "◆"
                } else {
                    " "
                };
                let icon = if p.issue().is_some() { "▲" } else { "·" };
                let mut spans = vec![
                    text(
                        format!(" {marker} {:8}  ", p.time),
                        if i == self.cursor { CYAN } else { MUTED },
                    ),
                    text(
                        format!("{icon} {}", p.finding.title),
                        p.finding.tone.color(),
                    ),
                ];
                let details = if p.issue().is_some() {
                    p.finding.evidence.clone()
                } else if i != 0 && !p.same_runtime(&self.points[i - 1]) {
                    format!("{} · {}", p.runtime, p.model)
                } else if !p.runtime.is_empty() {
                    p.status.clone()
                } else {
                    String::new()
                };
                let used: usize = spans.iter().map(Span::width).sum();
                let room = usize::from(area.width).saturating_sub(used + 3);
                if !details.is_empty() && room >= 4 {
                    spans.push(text(format!(" · {}", compact_label(&details, room)), MUTED));
                }
                lines.push(Line::from(spans));
            }
        }
    }

    fn header(&self, app: &App, width: usize) -> Line<'static> {
        let tail = match self.replay {
            Some(0) => String::new(),
            Some(n) => format!("{n} skipped "),
            None if app.alert.is_some() => "▲ LIVE ALARM · Esc ".into(),
            None if app.sampler_disconnected => "STOPPED ".into(),
            None if app.paused => "PAUSED ".into(),
            None => format!("LIVE {} ", app.collector.current.updated),
        };
        let name = if self.is_replay() {
            "REPLAY"
        } else {
            "INSPECT"
        };
        let mut head = format!(" {name}  {}", self.points[self.cursor].time);
        let extra = [
            format!("  {}/{}", self.cursor + 1, self.points.len()),
            format!(
                "  ·  {} issue{}",
                self.issues.len(),
                if self.issues.len() == 1 { "" } else { "s" }
            ),
        ];
        for field in extra {
            if head.chars().count() + field.chars().count() + tail.chars().count() < width {
                head.push_str(&field);
            }
        }
        let space = width.saturating_sub(head.chars().count() + tail.chars().count());
        Line::from(vec![
            text(head, CYAN),
            Span::raw(" ".repeat(space)),
            text(
                tail,
                if app.alert.is_some() || self.replay.is_some_and(|n| n > 0) {
                    YELLOW
                } else {
                    MUTED
                },
            ),
        ])
        .style(
            Style::default()
                .bg(SELECTED_ROW)
                .add_modifier(Modifier::BOLD),
        )
    }

    fn trace(
        &self,
        spans: &mut Vec<Span<'static>>,
        metric: Metric,
        slot: usize,
        indices: std::ops::Range<usize>,
        reference: Option<usize>,
    ) {
        let peak = trace_peak(&self.points, metric, slot, indices.clone());
        let mut line = InlineTrace::default();
        for i in indices {
            let (glyph, color) = trace_point(&self.points[i], metric, slot, peak, &mut line);
            let style = if i == self.cursor {
                Style::default().bg(CYAN).fg(PANEL)
            } else if Some(i) == reference {
                Style::default()
                    .bg(if self.pin.is_some() {
                        Color::White
                    } else {
                        MUTED
                    })
                    .fg(PANEL)
            } else {
                Style::default().fg(color)
            };
            spans.push(Span::styled(glyph.to_string(), style));
        }
    }
}

#[cfg(test)]
#[path = "tests/inspect.rs"]
mod tests;
