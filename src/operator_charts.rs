// SPDX-License-Identifier: MIT
use crate::chart_render::{bar_cells, chart_window_label};
use crate::chart_scale;
use crate::domain::Tone;
use crate::formatting::{compact_tokens, count, progress_percent, telemetry_age};
use crate::operator_history::{History, Phase};
use crate::theme::{
    draw_bordered_panel, draw_canvas_panel, heading_span, BLUE, CYAN, DIM, MUTED, PANEL, YELLOW,
};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::time::Duration;
// At 1×, one column per sample; no connections across missing readings
// or changed process/provider identity. Callers fit the scale to visible samples.
fn trace(
    frame: &mut Frame,
    area: Rect,
    values: &[Option<u64>],
    breaks: &[bool],
    ceiling: u64,
    color: Color,
    zoom: u16,
) {
    if area.is_empty() || ceiling == 0 {
        return;
    }
    let mut previous: Option<u16> = None;
    let mut previous_index = None;
    for column in 0..area.width {
        let from_right = usize::from((area.width - 1 - column) / zoom.max(1));
        let Some(i) = values.len().checked_sub(from_right + 1) else {
            continue;
        };
        let value = &values[i];
        if previous_index != Some(i) && breaks.get(i).copied().unwrap_or(false) {
            previous = None;
        }
        previous_index = Some(i);
        let Some(value) = value else {
            previous = None;
            continue;
        };
        let x = area.x + column;
        let scaled = ((u128::from((*value).min(ceiling)) * u128::from(area.height - 1)
            + u128::from(ceiling) / 2)
            / u128::from(ceiling)) as u16;
        let y = area.bottom() - 1 - scaled;
        let mut glyph = "━";
        if let Some(old_y) = previous.filter(|old_y| *old_y != y) {
            for row in old_y.min(y) + 1..old_y.max(y) {
                frame.buffer_mut()[(x, row)].set_symbol("┃").set_fg(color);
            }
            frame.buffer_mut()[(x, old_y)]
                .set_symbol(if y > old_y { "┓" } else { "┛" })
                .set_fg(color);
            glyph = if y > old_y { "┗" } else { "┏" };
        }
        frame.buffer_mut()[(x, y)]
            .set_symbol(if *value > ceiling { "↑" } else { glyph })
            .set_fg(color);
        previous = Some(y);
    }
}

fn panel_area(
    frame: &mut Frame,
    area: Rect,
    name: &str,
    caption: String,
    subtitle: String,
    footer: Option<Line<'_>>,
) -> Rect {
    let title = Line::from(heading_span(name));
    let right = (!caption.trim().is_empty()).then(|| {
        Line::from(Span::styled(
            format!("{}  ", caption.trim()),
            Style::default().fg(MUTED),
        ))
    });
    let inner = draw_canvas_panel(frame, area, title, right, footer);
    if inner.is_empty() || subtitle.is_empty() {
        return inner;
    }
    frame.render_widget(
        Paragraph::new(subtitle).style(Style::default().fg(MUTED)),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height.saturating_sub(1),
    )
}

fn queue_tick(value: u64) -> String {
    if value < 10_000 {
        return value.to_string();
    }
    let (divisor, suffix) = [
        (1_000_000_000_000_000_000_u64, "E"),
        (1_000_000_000_000_000, "P"),
        (1_000_000_000_000, "T"),
        (1_000_000_000, "G"),
        (1_000_000, "M"),
        (1_000, "k"),
    ]
    .into_iter()
    .find(|(divisor, _)| value >= *divisor)
    .unwrap();
    format!("{:.1}{suffix}", value as f64 / divisor as f64)
}

fn queue_axis(
    history: &History,
    width: u16,
    zoom: u16,
    window: Option<usize>,
) -> (u16, u64, usize) {
    let mut label_width = 3.min(width.saturating_sub(1));
    loop {
        let visible = window
            .unwrap_or(usize::from(width.saturating_sub(label_width)))
            .div_ceil(usize::from(zoom.max(1)))
            .max(1);
        let ceiling = chart_scale::ceiling(
            history
                .points
                .iter()
                .rev()
                .take(visible)
                .flat_map(|point| [point.active, point.waiting])
                .flatten()
                .max()
                .unwrap_or(0),
            1,
        );
        let required = (queue_tick(ceiling).len() as u16 + 1).min(width.saturating_sub(1));
        if required <= label_width {
            return (label_width, ceiling, visible);
        }
        // Recalculate after reserving the tick gutter. Only grow the gutter:
        // an old spike leaving the visible window must not toggle its width.
        label_width = required;
    }
}

// Merge actual stroke directions instead of stamping a cross into every
// occupied cell. Coincident vertical connectors must remain vertical lines.
fn queue_junction(active: char, waiting: char) -> char {
    if active == '↑' || waiting == '↑' {
        return '↑';
    }
    if active == '━' && waiting == '━' {
        return '≈';
    }
    let directions = |glyph| match glyph {
        '━' => 0b1010, // left + right
        '┃' => 0b0101, // up + down
        '┏' => 0b0110,
        '┓' => 0b1100,
        '┗' => 0b0011,
        '┛' => 0b1001,
        _ => 0,
    };
    match directions(active) | directions(waiting) {
        0b0101 => '┃',
        0b0110 => '┏',
        0b1100 => '┓',
        0b0011 => '┗',
        0b1001 => '┛',
        0b0111 => '┣',
        0b1101 => '┫',
        0b1110 => '┳',
        0b1011 => '┻',
        _ => '╋',
    }
}

/// A single live request currently in the server, enriched with any per-request
/// speed, output count, or wait duration reported by the runtime.
struct LiveRequest {
    name: String,
    prompt: u64,
    cached: u64,
    output: Option<u64>,
    tps: Option<f64>,
    state: LiveState,
    show_missing_rate: bool,
}

enum LiveState {
    Prefill { done: u64, held_back: Option<f64> },
    Generate,
    Waiting(f64),
    Queued(f64),
}

impl LiveState {
    fn sort_key(&self) -> u8 {
        match self {
            Self::Prefill { .. } => 0,
            Self::Generate => 1,
            Self::Waiting(_) => 2,
            Self::Queued(_) => 3,
        }
    }

    fn is_waiting(&self) -> bool {
        matches!(self, Self::Waiting(_) | Self::Queued(_))
    }
}

fn collect_live_requests(history: &History) -> Vec<LiveRequest> {
    let show_missing_rate = !history.running.is_empty();
    let stretch_for = |id: &str| {
        history
            .stretches
            .iter()
            .rev()
            .find(|stretch| stretch.id == id && stretch.running)
    };
    let latest = history
        .points
        .back()
        .map(|point| point.requests.as_slice())
        .unwrap_or(&[]);

    let mut live: Vec<LiveRequest> = if !latest.is_empty() {
        latest
            .iter()
            .map(|req| {
                let running = history.running.iter().find(|r| r.id == req.id);
                let stretch = stretch_for(&req.id);
                let phase = running.map_or(req.phase, |r| r.phase);
                let prompt = running
                    .map(|r| r.prompt)
                    .filter(|p| *p > 0)
                    .unwrap_or(req.prompt);
                let name = running
                    .map(|r| r.name.as_str())
                    .filter(|n| !n.is_empty())
                    .unwrap_or(req.name.as_str())
                    .to_owned();
                let state = match phase {
                    Phase::Prefill(_) if stretch.is_some_and(|s| s.waiting_now) => {
                        LiveState::Waiting(stretch.map_or(0.0, |s| s.waiting))
                    }
                    Phase::Prefill(done) => LiveState::Prefill {
                        done,
                        held_back: stretch.and_then(|s| s.held_back),
                    },
                    Phase::Generate => LiveState::Generate,
                    Phase::Queued => LiveState::Queued(stretch.map_or(0.0, |s| s.waiting)),
                };
                LiveRequest {
                    name,
                    prompt,
                    cached: running.map_or(0, |r| r.cached),
                    output: running.and_then(|r| r.output),
                    tps: running.and_then(|r| r.tps),
                    state,
                    show_missing_rate,
                }
            })
            .collect()
    } else {
        history
            .running
            .iter()
            .map(|r| {
                let stretch = stretch_for(&r.id);
                let state = match r.phase {
                    Phase::Prefill(_) if stretch.is_some_and(|s| s.waiting_now) => {
                        LiveState::Waiting(stretch.map_or(0.0, |s| s.waiting))
                    }
                    Phase::Prefill(done) => LiveState::Prefill {
                        done,
                        held_back: stretch.and_then(|s| s.held_back),
                    },
                    Phase::Generate => LiveState::Generate,
                    Phase::Queued => LiveState::Queued(stretch.map_or(0.0, |s| s.waiting)),
                };
                LiveRequest {
                    name: r.name.clone(),
                    prompt: r.prompt,
                    cached: r.cached,
                    output: r.output,
                    tps: r.tps,
                    state,
                    show_missing_rate: true,
                }
            })
            .collect()
    };

    live.sort_by_key(|req| req.state.sort_key());
    live
}

/// One live request row: phase indicator, label, request number, context, and
/// phase-specific progress, speed, or wait time.
///
/// ```text
/// ◐ PREFILL #12   35.6k in · 356 left        99%
/// ● GEN     #11   114.5k ctx · 1.4k out    82.1 tok/s
/// ○ QUEUED  #13   8.2k in                  waiting 12s
/// ```
fn live_request_row(request: &LiveRequest, width: usize, selected: bool) -> (Line<'static>, bool) {
    let mut output_shown = false;
    let (mark, mark_color, label) = match &request.state {
        LiveState::Prefill { held_back, .. } => (
            '◐',
            if held_back.is_some() { YELLOW } else { CYAN },
            "PREFILL",
        ),
        LiveState::Generate => ('●', CYAN, "GEN"),
        LiveState::Waiting(waited) => (
            '○',
            if *waited >= crate::request_history::LONG_WAIT {
                YELLOW
            } else {
                Color::White
            },
            "WAITING",
        ),
        LiveState::Queued(_) => ('○', YELLOW, "QUEUED"),
    };
    let mut spans = vec![
        Span::styled(format!("{mark} "), Style::default().fg(mark_color)),
        Span::styled(format!("{label:<7} "), Style::default().fg(Color::White)),
    ];
    if !request.name.is_empty() {
        let name = format!("{:<5} ", request.name);
        if width >= 2 + 8 + name.chars().count() + 12 {
            spans.push(Span::styled(name, Style::default().fg(Color::White)));
        }
    }
    let used: usize = spans.iter().map(Span::width).sum();
    let room = width.saturating_sub(used);
    let reading = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);
    match &request.state {
        LiveState::Prefill { .. } if request.prompt == 0 => {
            let text = if room >= 12 { "size pending" } else { "…" };
            spans.push(Span::styled(text, Style::default().fg(MUTED)));
        }
        LiveState::Prefill { done, held_back } => {
            let cached = request.cached.min(*done);
            let percent = progress_percent(done.saturating_sub(cached), request.prompt - cached);
            let held_tail = held_back.map(|secs| {
                format!(
                    " {percent:>2}% · {}",
                    crate::formatting::duration_label(secs)
                )
            });
            let tail = held_tail
                .filter(|t| t.len() + 6 <= room)
                .unwrap_or_else(|| format!(" {percent:>2}%"));
            let size = compact_tokens(request.prompt);
            let left = compact_tokens(request.prompt.saturating_sub(*done));
            let available = room.saturating_sub(tail.len());
            let detail = if selected {
                // The selected prompt already has its exact counts and ETA.
                let label = if cached > 0 {
                    "new tokens read"
                } else {
                    "prompt read"
                };
                if label.len() <= available {
                    label.to_owned()
                } else {
                    String::new()
                }
            } else {
                [
                    format!("{size} in · {left} left"),
                    format!("{left} left"),
                    size,
                ]
                .into_iter()
                .find(|v| v.len() <= available)
                .unwrap_or_default()
            };
            spans.push(Span::styled(
                format!("{detail:<available$}"),
                Style::default().fg(MUTED),
            ));
            let tail_style = if held_back.is_some() {
                Style::default().fg(YELLOW).add_modifier(Modifier::BOLD)
            } else {
                reading
            };
            spans.push(Span::styled(tail, tail_style));
        }
        LiveState::Generate => {
            let rate = request
                .tps
                .filter(|tps| tps.is_finite() && *tps >= 0.0)
                .map(|tps| format!("{tps:.1} tok/s"));
            let output = request.output.map(compact_tokens);
            let ctx = (request.prompt > 0).then(|| compact_tokens(request.prompt));
            let rate_width = rate
                .as_ref()
                .map_or(usize::from(request.show_missing_rate), String::len);
            let candidates = [
                ctx.as_ref()
                    .zip(output.as_ref())
                    .map(|(c, o)| (format!("{c} ctx · {o} out"), true)),
                output.as_ref().map(|o| (format!("{o} out"), true)),
                output.map(|o| (o, true)),
                ctx.map(|c| (format!("{c} ctx"), false)),
            ];
            let (detail, shown) = candidates
                .into_iter()
                .flatten()
                .find(|(detail, _)| detail.len() + rate_width + usize::from(rate_width > 0) <= room)
                .unwrap_or_default();
            output_shown = shown;
            let gap = room.saturating_sub(detail.len() + rate_width);
            spans.push(Span::styled(detail, Style::default().fg(MUTED)));
            if rate_width > 0 {
                spans.push(Span::raw(" ".repeat(gap)));
                spans.push(match rate {
                    Some(rate) => Span::styled(rate, reading),
                    None => Span::styled("—", Style::default().fg(MUTED)),
                });
            }
        }
        LiveState::Waiting(waited) | LiveState::Queued(waited) => {
            let prompt_text = if request.prompt > 0 {
                format!("{} in", compact_tokens(request.prompt))
            } else {
                "size pending".to_owned()
            };
            let wait_text = if *waited >= 1.0 {
                format!("waiting {}", crate::formatting::duration_label(*waited))
            } else {
                String::new()
            };
            let wait_color = if *waited >= crate::request_history::LONG_WAIT {
                YELLOW
            } else {
                Color::White
            };
            if !wait_text.is_empty() && prompt_text.len() + 1 + wait_text.len() <= room {
                let gap = room.saturating_sub(prompt_text.len() + wait_text.len());
                spans.push(Span::styled(prompt_text, Style::default().fg(MUTED)));
                spans.push(Span::raw(" ".repeat(gap)));
                spans.push(Span::styled(
                    wait_text,
                    Style::default().fg(wait_color).add_modifier(Modifier::BOLD),
                ));
            } else if !wait_text.is_empty() && wait_text.len() <= room {
                spans.push(Span::styled(
                    wait_text,
                    Style::default().fg(wait_color).add_modifier(Modifier::BOLD),
                ));
            } else if prompt_text.len() <= room {
                spans.push(Span::styled(prompt_text, Style::default().fg(MUTED)));
            }
        }
    }
    (Line::from(spans), output_shown)
}

pub(super) fn queue_plot_width(history: &History, width: u16) -> u16 {
    let inner = width.saturating_sub(2);
    if lists_requests(history) {
        return inner.max(1);
    }
    let (gutter, _, _) = queue_axis(history, inner, 1, None);
    inner.saturating_sub(gutter)
}

/// The bordered queue strip under the live requests panel: its title carries
/// active/waiting counts and one row of bars holds recent queue depth.
const QUEUE_STRIP: u16 = 3;
/// Shorter than this the panel shows live requests alone.
const STRIP_FROM: u16 = 8;

pub(super) fn queue(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    interval: Duration,
    zoom: u16,
    window: Option<usize>,
) {
    if lists_requests(history) {
        // Expanded (`Enter`): live requests card on top, full multi-row queue
        // history chart underneath.
        if window.is_none() && area.height >= 16 {
            let live_count = collect_live_requests(history).len() as u16;
            let top_h = (live_count.max(2) + 2).clamp(5, area.height / 2);
            live_requests_panel(frame, Rect::new(area.x, area.y, area.width, top_h), history);
            let below = Rect::new(area.x, area.y + top_h, area.width, area.height - top_h);
            queue_history(frame, below, history, interval, zoom, None);
            return;
        }
        if area.height >= STRIP_FROM {
            let frame_bottom = frame.area().bottom().saturating_sub(1);
            let strip = if area.bottom() < frame_bottom {
                QUEUE_STRIP
            } else {
                QUEUE_STRIP - 1
            };
            let split = area.height - strip;
            live_requests_panel(frame, Rect::new(area.x, area.y, area.width, split), history);
            queue_history(
                frame,
                Rect::new(area.x, area.y + split, area.width, strip),
                history,
                interval,
                zoom,
                window,
            );
            return;
        }
        if area.height > 3 {
            live_requests_panel(frame, area, history);
            return;
        }
    }
    queue_history(frame, area, history, interval, zoom, window);
}

/// Whether the runtime has listed individual requests: then the panel shows
/// live in-flight requests above the queue strip.
pub(crate) fn lists_requests(history: &History) -> bool {
    !history.stretches.is_empty()
        || !history.running.is_empty()
        || history
            .points
            .iter()
            .any(|point| !point.requests.is_empty())
}

/// The marks used by request phase bars in the Journal: waiting as a dot,
/// the prompt as a low bar and the answer as a half-height one.
pub(crate) const WAITING_MARK: &str = "·";
pub(crate) const PROMPT_MARK: &str = "▂";
pub(crate) const ANSWER_MARK: &str = "▄";

/// The header and the queue use the same population. A prompt can be
/// waiting for its first token while it already holds an active slot.
fn queue_counts(history: &History, sample: &crate::domain::Sample) -> (Option<u64>, Option<u64>) {
    let last = history.points.back();
    // History leaves a gap on stale polls. Never refill it with old counts.
    let fresh = sample.llm_fresh().then_some(sample);
    let active = last
        .and_then(|p| p.active)
        .or_else(|| fresh?.llm_active_requests);
    let waiting = last
        .and_then(|p| p.waiting)
        .or_else(|| fresh?.llm_waiting_requests);
    if active.is_some() && waiting.is_some() {
        return (active, waiting);
    }
    let mut live = 0;
    let mut queued = 0;
    if let Some(point) = last.filter(|p| !p.requests.is_empty()) {
        for request in &point.requests {
            live += 1;
            queued += u64::from(matches!(request.phase, Phase::Queued));
        }
    } else if let Some(sample) = fresh {
        for request in sample.llm_requests.iter().filter(|r| !r.completed) {
            live += 1;
            queued += u64::from(request.queued);
        }
    }
    (
        active.or((live > 0).then_some(live - queued)),
        waiting.or((live > 0).then_some(queued)),
    )
}

/// Top-right status spans for the unified requests card.
pub(crate) fn live_status_summary(
    history: &History,
    sample: &crate::domain::Sample,
    room: usize,
) -> Line<'static> {
    let (active, waiting) = queue_counts(history, sample);
    let idle = sample.llm_fresh() && (active, waiting) == (Some(0), Some(0));
    let (active, waiting) = (active.unwrap_or_default(), waiting.unwrap_or_default());

    let mut spans = Vec::new();
    if active > 0 {
        spans.push(Span::styled(
            format!("{active} active"),
            Style::default().fg(CYAN),
        ));
    }
    if waiting > 0 {
        if !spans.is_empty() {
            spans.push(Span::styled(" · ", Style::default().fg(MUTED)));
        }
        spans.push(Span::styled(
            format!("{waiting} queued"),
            Style::default().fg(YELLOW),
        ));
    }
    if idle {
        spans.push(Span::styled("idle", Style::default().fg(MUTED)));
    } else if sample.llm_status == "stale" {
        spans.push(Span::styled("stale", Style::default().fg(MUTED)));
    }
    // A stalled prefill can still occupy an active slot. It is not queued.
    let mut append = |label: String, color| {
        let fits = spans.iter().map(Span::width).sum::<usize>() + 3 + label.chars().count() <= room;
        if fits {
            if !spans.is_empty() {
                spans.push(Span::styled(" · ", Style::default().fg(DIM)));
            }
            spans.push(Span::styled(label, Style::default().fg(color)));
        }
        fits
    };
    if active > 0 && history.stretches.iter().any(|s| s.running && s.waiting_now) {
        let stalled = collect_live_requests(history)
            .iter()
            .filter(|request| matches!(request.state, LiveState::Waiting(_)))
            .count();
        if stalled > 0 {
            append(format!("{stalled} waiting for first token"), YELLOW);
        }
    }
    if let Some((median, worst)) = first_token_wait(&history.stretches) {
        let median = crate::formatting::phase_seconds(median);
        let worst = crate::formatting::phase_seconds(worst);
        if !append(format!("TTFT {median} median"), MUTED) {
            append(format!("TTFT {median}"), MUTED);
        } else if worst != median {
            append(format!("worst {worst}"), MUTED);
        }
    }
    Line::from(spans)
}

/// Waiting includes time stalled before the first token, even in an active slot.
pub(crate) fn extra_footer_notes(history: &History) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some((together, alone)) = trade_off(history) {
        notes.push(format!("together {together:.0} · alone {alone:.0} tok/s"));
    }
    let longest = history
        .stretches
        .iter()
        .map(|s| s.waiting)
        .fold(0.0_f64, f64::max);
    if longest >= 2.0 {
        notes.push(format!(
            "longest wait {}",
            crate::formatting::phase_seconds(longest)
        ));
    }
    notes
}

/// Renders the left pane (`live` in-flight requests + compact `queue` bar
/// strip) inside the unified Row 2 `requests` card.
/// Return the space left for window totals and whether the selected output is listed.
pub(crate) fn draw_live_and_queue_pane(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    request_history: &crate::request_history::History,
    sample: &crate::domain::Sample,
    window: Option<usize>,
    selected: Option<&str>,
) -> (Rect, bool) {
    if area.is_empty() || area.width < 10 {
        return (Rect::default(), false);
    }
    let mut output_listed = false;
    let mut live = collect_live_requests(history);
    if live.is_empty() && sample.llm_fresh() {
        // Fall back to live requests reported directly on the current sample
        // (e.g. runtimes or fixtures before operator_history records a point).
        for req in sample.llm_requests.iter().filter(|r| !r.completed) {
            let state = if req.queued {
                LiveState::Queued(0.0)
            } else if let Some(done) = req.prefilled {
                LiveState::Prefill {
                    done,
                    held_back: None,
                }
            } else {
                LiveState::Generate
            };
            live.push(LiveRequest {
                name: request_history.name(req),
                prompt: req.prompt,
                cached: req.cached.unwrap_or(0),
                output: req.output,
                tps: req.output_tps,
                state,
                show_missing_rate: false,
            });
        }
        live.sort_by_key(|req| req.state.sort_key());
    }
    let (active, waiting) = queue_counts(history, sample);
    let count = window.unwrap_or(usize::from(area.width));
    let samples = history.points.iter().rev().take(count);
    let had_queue = samples.clone().any(|p| p.waiting.is_some_and(|n| n > 0));
    let varying = samples.filter_map(|p| p.active).any(|n| Some(n) != active);
    let show_queue = area.height >= 3 && (had_queue || varying || waiting.is_some_and(|n| n > 0));
    let quiet = !show_queue && area.height >= 3;
    let queue_rows = if show_queue { 2 } else { u16::from(quiet) };
    let live_area = Rect::new(
        area.x,
        area.y,
        area.width,
        area.height.saturating_sub(queue_rows),
    );
    let reported_active = active.unwrap_or_default();
    let reported_waiting = waiting.unwrap_or_default();
    let mut spare = live_area;
    if live_area.height >= 1 {
        let body = live_area;
        let capacity = usize::from(body.height);
        if live.is_empty() {
            // The title already has counts. Use this space for history or
            // explain why the engine has no per-request rows to display.
            let mut lines = Vec::new();
            if reported_active > 0 || reported_waiting > 0 {
                lines.push(Line::from(Span::styled(
                    "Aggregate counts only",
                    Style::default().fg(MUTED),
                )));
            }
            if capacity > lines.len() && !history.stretches.is_empty() {
                let total = history.stretches.len();
                let waited = history
                    .stretches
                    .iter()
                    .filter(|s| s.waiting >= 1.0)
                    .count();
                let req_word = if total == 1 { "request" } else { "requests" };
                let wait_note = if waited > 0 {
                    format!(" · {waited} waited")
                } else {
                    " · no queue wait".to_owned()
                };
                let full = format!("Last 10m: {total} {req_word}{wait_note}");
                let summary = if full.chars().count() <= usize::from(body.width) {
                    full
                } else {
                    format!("Last 10m: {total} {req_word}")
                };
                lines.push(Line::from(Span::styled(summary, Style::default().fg(DIM))));
            }
            spare.y += lines.len() as u16;
            spare.height -= lines.len() as u16;
            frame.render_widget(Paragraph::new(lines), body);
        } else {
            let overflow = capacity > 1 && live.len() > capacity;
            let shown = if overflow {
                capacity.saturating_sub(1)
            } else {
                live.len().min(capacity)
            };
            let mut lines: Vec<Line<'static>> = live
                .iter()
                .take(shown)
                .map(|req| {
                    let chosen = Some(req.name.as_str()) == selected;
                    let (line, shows_output) =
                        live_request_row(req, usize::from(body.width), chosen);
                    output_listed |= shows_output && chosen;
                    line
                })
                .collect();
            if overflow {
                let hidden = live.len() - shown;
                lines.push(Line::from(Span::styled(
                    format!("+{hidden} more"),
                    Style::default().fg(MUTED),
                )));
            }
            spare.y += lines.len() as u16;
            spare.height -= lines.len() as u16;
            frame.render_widget(Paragraph::new(lines), body);
        }
    }

    if show_queue {
        let queue_y = area.bottom() - 2;
        // Current counts are in the panel title. Key the timeline by colour.
        let mut header = Line::from(vec![
            Span::styled("queue  ", Style::default().fg(DIM)),
            Span::styled("▪ active", Style::default().fg(CYAN)),
        ]);
        if had_queue || reported_waiting > 0 {
            header
                .spans
                .push(Span::styled("  ▪ queued", Style::default().fg(YELLOW)));
        } else if reported_active > 0 && waiting == Some(0) {
            // Distinguish work waiting inside an active slot from a queue.
            header
                .spans
                .push(Span::styled("  · 0 queued", Style::default().fg(MUTED)));
        }
        frame.render_widget(
            Paragraph::new(header),
            Rect::new(area.x, queue_y, area.width, 1),
        );
        stacked_counts(
            frame,
            Rect::new(area.x, queue_y + 1, area.width, 1),
            history,
            count,
        );
    } else if quiet {
        frame.render_widget(
            Paragraph::new(match (active, waiting) {
                (Some(0), Some(0)) => "queue idle",
                (_, Some(0)) => "0 queued",
                _ => "queue —",
            })
            .style(Style::default().fg(MUTED)),
            Rect::new(area.x, area.bottom() - 1, area.width, 1),
        );
    }
    (spare, output_listed)
}

/// Live in-flight requests and real 10-minute latency/concurrency facts — no
/// guessed session letters or idle clutter.
fn live_requests_panel(frame: &mut Frame, area: Rect, history: &History) {
    let now = history.now.unwrap_or_else(std::time::SystemTime::now);
    let live = collect_live_requests(history);
    let waiting_count = live.iter().filter(|r| r.state.is_waiting()).count();
    let active_count = live.len().saturating_sub(waiting_count);

    // Top-right status summary: active / waiting counts when busy, plain `idle`
    // when nothing is in flight.
    let mut title_spans = Vec::new();
    if active_count > 0 {
        title_spans.push(Span::styled(
            format!(" {active_count} active"),
            Style::default().fg(CYAN),
        ));
    }
    if waiting_count > 0 {
        if !title_spans.is_empty() {
            title_spans.push(Span::styled(" · ", Style::default().fg(MUTED)));
        } else {
            title_spans.push(Span::raw(" "));
        }
        title_spans.push(Span::styled(
            format!("{waiting_count} waiting"),
            Style::default().fg(YELLOW),
        ));
    }
    if title_spans.is_empty() {
        title_spans.push(Span::styled(" idle", Style::default().fg(MUTED)));
    }
    title_spans.push(Span::raw("  "));
    let mut title = Line::from(title_spans);
    if title.width() + 12 > usize::from(area.width) {
        title = Line::from(Span::styled(
            format!("●{active_count} ○{waiting_count}  "),
            Style::default().fg(Color::White),
        ));
    }

    // Bottom edge: first-token latency, concurrency speed trade-off, and
    // longest wait as room allows.
    let inner_width = usize::from(area.width.saturating_sub(2));
    let mut notes = Vec::new();
    if let Some((median, worst)) = first_token_wait(&history.stretches) {
        let (median, worst) = (
            crate::formatting::phase_seconds(median),
            crate::formatting::phase_seconds(worst),
        );
        let fits = |note: &String| note.chars().count() + 2 <= inner_width;
        let wordings = [
            format!("first token: median {median} · worst {worst}"),
            format!("first token median {median}"),
            format!("first token {median}"),
        ];
        notes.extend(wordings.into_iter().find(fits));
    }
    if let Some((together, alone)) = trade_off(history) {
        notes.push(format!("together {together:.0} · alone {alone:.0} tok/s"));
    }
    let longest = history
        .stretches
        .iter()
        .map(|s| s.waiting)
        .fold(0.0_f64, f64::max);
    if longest >= 2.0 {
        notes.push(format!(
            "longest wait {}",
            crate::formatting::phase_seconds(longest)
        ));
    }
    if notes.is_empty() {
        let observed = history
            .started
            .and_then(|s| now.duration_since(s).ok())
            .map(|d| d.as_secs_f64());
        let label = match observed {
            Some(secs) if secs >= 10.0 && secs < crate::conversations::WINDOW.as_secs_f64() => {
                format!("observed {}", crate::formatting::duration_label(secs))
            }
            _ => "last 10m".to_owned(),
        };
        if label.chars().count() + 2 <= inner_width {
            notes.push(label);
        }
    }
    let mut edge = Line::default();
    for note in notes {
        let text = if edge.spans.is_empty() {
            format!(" {note}")
        } else {
            format!(" · {note}")
        };
        let span = Span::styled(text, Style::default().fg(MUTED));
        if edge.width() + span.width() < inner_width {
            edge.spans.push(span);
        }
    }
    if !edge.spans.is_empty() {
        edge.spans.push(Span::raw(" "));
    }

    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(heading_span("requests")),
        Some(title),
        Some(edge),
    );
    if inner.is_empty() {
        return;
    }

    let capacity = usize::from(inner.height);
    if live.is_empty() {
        let mut lines = vec![Line::from(Span::styled(
            "No active requests",
            Style::default().fg(MUTED),
        ))];
        if capacity >= 2 && !history.stretches.is_empty() {
            let total = history.stretches.len();
            let waited = history
                .stretches
                .iter()
                .filter(|s| s.waiting >= 1.0)
                .count();
            let req_word = if total == 1 { "request" } else { "requests" };
            let wait_note = if waited > 0 {
                format!(
                    " · {waited} waited (max {})",
                    crate::formatting::phase_seconds(longest)
                )
            } else {
                " · no queue wait".to_owned()
            };
            let full = format!("Last 10m: {total} {req_word}{wait_note}");
            let summary = if full.chars().count() <= usize::from(inner.width) {
                full
            } else {
                format!("Last 10m: {total} {req_word}")
            };
            lines.push(Line::from(Span::styled(summary, Style::default().fg(DIM))));
        }
        frame.render_widget(Paragraph::new(lines), inner);
        return;
    }

    let overflow = capacity > 1 && live.len() > capacity;
    let shown = if overflow {
        capacity.saturating_sub(1)
    } else {
        live.len()
    };
    let mut lines: Vec<Line<'static>> = live
        .iter()
        .take(shown)
        .map(|req| live_request_row(req, usize::from(inner.width), false).0)
        .collect();
    if overflow {
        let hidden = live.len() - shown;
        lines.push(Line::from(Span::styled(
            format!("+{hidden} more"),
            Style::default().fg(MUTED),
        )));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

/// How long the window's requests took to their first token (waiting, then
/// reading the prompt): the median and the worst, once three of them have
/// produced one. With several conversations it is what sharing the model costs.
pub(crate) fn first_token_wait(stretches: &[crate::conversations::Stretch]) -> Option<(f64, f64)> {
    const ENOUGH: usize = 3;
    let waits: Vec<f64> = stretches
        .iter()
        .filter(|stretch| stretch.answer > 0.0)
        .map(crate::conversations::Stretch::first_token)
        .collect();
    if waits.len() < ENOUGH {
        return None;
    }
    let worst = waits.iter().copied().fold(0.0_f64, f64::max);
    Some((crate::conversations::median(&waits)?, worst))
}

/// The server's median generation speed with two or more requests writing
/// against one alone, once each has 20 samples this run.
pub(crate) fn trade_off(history: &History) -> Option<(f64, f64)> {
    const ENOUGH: usize = 20;
    if history.together.len() < ENOUGH || history.alone.len() < ENOUGH {
        return None;
    }
    let together: Vec<f64> = history.together.iter().copied().collect();
    let alone: Vec<f64> = history.alone.iter().copied().collect();
    Some((
        crate::conversations::median(&together)?,
        crate::conversations::median(&alone)?,
    ))
}

fn queue_history(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    interval: Duration,
    zoom: u16,
    window: Option<usize>,
) {
    let last = history.points.back();
    let active = last.and_then(|p| p.active);
    let waiting = last.and_then(|p| p.waiting);
    // Yellow means "worth inspecting": an empty wait queue stays neutral.
    let waiting_color = |queued: bool| if queued { YELLOW } else { MUTED };
    // A short panel: the counts on its edge, in the colours of the bars
    // under them, and the window as stacked bars, active under waiting.
    // Expanding it reveals the full history with its axis.
    if area.height <= 5 {
        let queued = waiting.is_some_and(|n| n > 0);
        // Unusually many beside a slowdown: the anomaly colour.
        let active_color = if last.is_some_and(|point| point.unusual) {
            Tone::Unusual.color()
        } else {
            CYAN
        };
        let counts = Line::from(vec![
            Span::styled(
                format!("{} active", count(active)),
                Style::default().fg(active_color),
            ),
            Span::styled(" · ", Style::default().fg(DIM)),
            Span::styled(
                format!("{} waiting  ", count(waiting)),
                Style::default().fg(waiting_color(queued)),
            ),
        ]);
        let active_line = Line::from(Span::styled(
            format!("{} active", count(active)),
            Style::default().fg(active_color),
        ));
        let waiting_line = Line::from(Span::styled(
            format!("{} waiting", count(waiting)),
            Style::default().fg(waiting_color(queued)),
        ));
        // Too narrow for the counts beside the name: they take the rows.
        if counts.width() + "queue".len() + 4 > usize::from(area.width) {
            let (title, footer, lines) = if area.height < 3 {
                (
                    Line::from(heading_span(format!("queue {} active", count(active)))),
                    None,
                    vec![waiting_line],
                )
            } else if area.height < 4 {
                (
                    Line::from(heading_span("queue")),
                    Some(waiting_line),
                    vec![active_line],
                )
            } else {
                (
                    Line::from(heading_span("queue")),
                    None,
                    vec![active_line, waiting_line],
                )
            };
            let inner = draw_canvas_panel(frame, area, title, None, footer);
            frame.render_widget(Paragraph::new(lines), inner);
            return;
        }
        let inner = if area.height >= 3 && area.width >= 8 {
            draw_bordered_panel(
                frame,
                area,
                Line::from(heading_span("queue")),
                Some(counts),
                None,
            )
        } else {
            draw_canvas_panel(
                frame,
                area,
                Line::from(heading_span("queue")),
                Some(counts),
                None,
            )
        };
        let width = usize::from(inner.width);
        let visible = window
            .unwrap_or(width)
            .min(width)
            .div_ceil(usize::from(zoom.max(1)));
        stacked_counts(frame, inner, history, visible);
        return;
    }
    let narrow = area.width < 38;
    let (label_width, ceiling, visible) =
        queue_axis(history, area.width.saturating_sub(2), zoom, window);
    let waiting_tone = waiting_color(
        history
            .points
            .iter()
            .rev()
            .take(visible)
            .any(|point| point.waiting.is_some_and(|n| n > 0)),
    );
    let ceiling_label = queue_tick(ceiling);
    let counts = format!("{} active {} waiting", count(active), count(waiting));
    let split_counts = narrow && counts.len() > usize::from(area.width.saturating_sub(2));
    let overview = window.is_some();
    let window = chart_window_label(
        if window.is_some() {
            visible
        } else {
            history.points.len().min(visible)
        },
        interval,
    );
    // On the Overview the axis ticks give the range and the top bar the
    // window, so the plot gets the row; an expanded queue names its window.
    let subtitle = if split_counts {
        format!("{} active", count(active))
    } else if overview {
        String::new()
    } else {
        window
    };
    let legend_width = usize::from(area.width.saturating_sub(2));
    let legend = if narrow {
        Line::from(vec![
            Span::styled(
                if split_counts {
                    String::new()
                } else {
                    format!("{} active ", count(active))
                },
                Style::default().fg(CYAN),
            ),
            Span::styled(
                format!("{} waiting", count(waiting)),
                Style::default().fg(waiting_tone),
            ),
        ])
    } else {
        // Swatches name each stroke; ═ marks samples where both counts match.
        let mut legend = Line::from(vec![
            Span::styled("━ active  ", Style::default().fg(CYAN)),
            Span::styled("━ waiting", Style::default().fg(waiting_tone)),
        ]);
        let equal = Span::styled("  ═ equal", Style::default().fg(Color::White));
        if legend.width() + equal.width() <= legend_width {
            legend.spans.push(equal);
        }
        legend
    };
    let plot = panel_area(
        frame,
        area,
        "queue",
        if narrow {
            String::new()
        } else {
            format!("{} active · {} waiting", count(active), count(waiting))
        },
        subtitle,
        Some(legend),
    );
    if plot.height < 2 || plot.width <= label_width {
        return;
    }
    let graph = Rect::new(
        plot.x + label_width,
        plot.y,
        plot.width - label_width,
        plot.height,
    );
    for (y, label) in [(graph.y, ceiling_label), (graph.bottom() - 1, "0".into())] {
        frame.render_widget(
            Paragraph::new(label).style(Style::default().fg(MUTED)),
            Rect::new(plot.x, y, label_width, 1),
        );
    }
    for x in graph.x..graph.right() {
        frame.buffer_mut()[(x, graph.bottom() - 1)]
            .set_symbol("─")
            .set_fg(DIM);
    }
    // Expand the shared ordinal sample window across this graph, retaining gaps.
    let indices: Vec<_> = (0..usize::from(graph.width))
        .map(|column| {
            let offset = column * visible / usize::from(graph.width);
            history.points.len().checked_sub(visible - offset)
        })
        .collect();
    let active_values: Vec<_> = indices
        .iter()
        .map(|i| i.and_then(|i| history.points[i].active))
        .collect();
    let waiting_values: Vec<_> = indices
        .iter()
        .map(|i| i.and_then(|i| history.points[i].waiting))
        .collect();
    let breaks: Vec<_> = indices
        .iter()
        .enumerate()
        .map(|(column, i)| {
            i.is_some_and(|i| i > 0 && history.points[i].provider != history.points[i - 1].provider)
                && (column == 0 || indices[column - 1] != *i)
        })
        .collect();
    trace(frame, graph, &active_values, &breaks, ceiling, CYAN, 1);
    let active_cells: Vec<_> = (graph.y..graph.bottom())
        .flat_map(|y| (graph.x..graph.right()).map(move |x| (x, y)))
        .filter_map(|(x, y)| {
            let cell = &frame.buffer_mut()[(x, y)];
            (cell.fg == CYAN).then_some((x, y, cell.symbol().chars().next().unwrap_or(' ')))
        })
        .collect();
    trace(
        frame,
        graph,
        &waiting_values,
        &breaks,
        ceiling,
        waiting_tone,
        1,
    );
    // Equality is a fact about the samples, not an intersection of rasterized
    // connectors. Preserve stroke geometry and mark rounded collisions separately.
    for (x, y, active_glyph) in active_cells {
        if frame.buffer_mut()[(x, y)].fg == waiting_tone {
            let column = usize::from(x - graph.x);
            let equal = active_values[column]
                .zip(waiting_values[column])
                .filter(|(active, waiting)| active == waiting)
                .is_some_and(|(value, _)| {
                    let scaled = ((u128::from(value.min(ceiling)) * u128::from(graph.height - 1)
                        + u128::from(ceiling) / 2)
                        / u128::from(ceiling)) as u16;
                    y == graph.bottom() - 1 - scaled
                });
            let waiting_glyph = frame.buffer_mut()[(x, y)]
                .symbol()
                .chars()
                .next()
                .unwrap_or(' ');
            let glyph = if equal && active_glyph != '↑' && waiting_glyph != '↑' {
                '═'
            } else {
                queue_junction(active_glyph, waiting_glyph)
            };
            frame.buffer_mut()[(x, y)]
                .set_symbol(&glyph.to_string())
                .set_fg(if equal { Color::White } else { MUTED });
        }
    }
    // Samples whose counts were unusual beside a slowdown take the anomaly
    // colour, as on every other chart.
    for (column, index) in indices.iter().enumerate() {
        if index.is_some_and(|index| history.points[index].unusual) {
            for y in graph.y..graph.bottom() {
                let cell = &mut frame.buffer_mut()[(graph.x + column as u16, y)];
                if cell.symbol() != " " && cell.fg != DIM {
                    cell.set_fg(Tone::Unusual.color());
                }
            }
        }
    }
    if active_values
        .iter()
        .chain(&waiting_values)
        .all(Option::is_none)
    {
        // Same empty-state vocabulary as the indicator charts.
        let earlier = history
            .points
            .iter()
            .any(|point| point.active.is_some() || point.waiting.is_some());
        frame.render_widget(
            Paragraph::new(if earlier {
                "No samples in this window"
            } else {
                "No queue samples yet"
            })
            .style(Style::default().fg(MUTED)),
            graph,
        );
    }
}

pub(super) fn latency(frame: &mut Frame, area: Rect, history: &History, zoom: u16) {
    let visible = usize::from(area.width.saturating_sub(2).div_ceil(zoom.max(1)));
    let shown = history.timings.iter().rev().take(visible);
    let latest = shown.clone().find(|point| point.1.is_some());
    let caption = latest
        .map(|point| format!("{} ms · REPORTED ", point.1.unwrap()))
        .unwrap_or_default();
    let ceiling = chart_scale::ceiling(
        shown.filter_map(|point| point.1).max().unwrap_or_default(),
        1,
    );
    let subtitle = latest
        .map(|point| format!("0–{ceiling} ms · {}", telemetry_age(Some(point.2))))
        .unwrap_or_default();
    let plot = panel_area(frame, area, "first token", caption, subtitle, None);
    if plot.is_empty() {
        return;
    }
    if latest.is_none() {
        let message = if history.has_latency() {
            "No samples in this window"
        } else {
            "No timings yet"
        };
        frame.render_widget(
            Paragraph::new(message).style(Style::default().fg(MUTED)),
            plot,
        );
        return;
    }
    // Each bar is one observed request; zoom only widens it.
    for column in 0..plot.width {
        let i = usize::from(column / zoom.max(1));
        if let Some(value) = history
            .timings
            .len()
            .checked_sub(i + 1)
            .and_then(|index| history.timings[index].1)
        {
            let x = plot.right() - 1 - column;
            // Eighth-block tops and filled cells, as on the prompt bars.
            let percent = (value.min(ceiling) as u128 * 100 / ceiling.max(1) as u128) as u64;
            let mut glyphs = bar_cells(percent, usize::from(plot.height));
            if glyphs.is_empty() {
                glyphs.push('▁');
            }
            for (height, glyph) in glyphs.into_iter().enumerate() {
                let cell = &mut frame.buffer_mut()[(x, plot.bottom() - 1 - height as u16)];
                if glyph == '█' {
                    cell.set_symbol(" ").set_bg(BLUE);
                } else {
                    cell.set_symbol(&glyph.to_string()).set_fg(BLUE);
                }
            }
            if value > ceiling {
                frame.buffer_mut()[(x, plot.y)]
                    .set_symbol("↑")
                    .set_fg(BLUE)
                    .set_bg(PANEL);
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/operator_charts.rs"]
mod tests;

/// The queue over the window as one column a sample, newest at the right:
/// requests running stacked under those waiting, a row for each request
/// while they fit, so one request is one row; a queue taller than the
/// panel is scaled to it.
fn stacked_counts(frame: &mut Frame, area: Rect, history: &History, visible: usize) {
    if area.is_empty() {
        return;
    }
    const BLOCKS: [&str; 8] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇"];
    let width = usize::from(area.width);
    let rows = usize::from(area.height);
    let visible = visible.clamp(1, width);
    let counts = |point: &crate::operator_history::Point| {
        let active = u128::from(point.active.unwrap_or(0));
        (active, active + u128::from(point.waiting.unwrap_or(0)))
    };
    let most = history
        .points
        .iter()
        .rev()
        .take(visible)
        .map(|point| counts(point).1)
        .max()
        .unwrap_or(0)
        .max(rows as u128);
    let cells_for = |n: u128| (n * rows as u128 * 8).div_ceil(most) as usize;
    let buffer = frame.buffer_mut();
    for column in 0..width {
        let back = visible - column * visible / width;
        let Some(index) = history.points.len().checked_sub(back) else {
            continue;
        };
        let point = &history.points[index];
        let x = area.x + column as u16;
        let (active, total) = counts(point);
        if total == 0 && point.active.is_some() && point.waiting.is_some() {
            buffer[(x, area.bottom() - 1)].set_symbol("─").set_fg(DIM);
        }
        let high = cells_for(total);
        // Keep at least one eighth for a non-empty queue, even at high concurrency.
        let low = cells_for(active).min(high.saturating_sub(usize::from(total > active)));
        let running = if point.unusual {
            Tone::Unusual.color()
        } else {
            CYAN
        };
        for row in 0..rows {
            let from = row * 8;
            let filled = high.saturating_sub(from).min(8);
            if filled == 0 {
                break;
            }
            let cell = &mut buffer[(x, area.bottom() - 1 - row as u16)];
            let lower = low.saturating_sub(from).min(8);
            // In a full mixed cell the lower block is active and the
            // background is waiting. Partial cells need the background for
            // empty space, so the waiting colour takes priority.
            let color = if lower < filled { YELLOW } else { running };
            if filled < 8 {
                cell.set_symbol(BLOCKS[filled]).set_fg(color);
            } else if (1..8).contains(&lower) {
                cell.set_symbol(BLOCKS[lower])
                    .set_fg(running)
                    .set_bg(YELLOW);
            } else {
                cell.set_symbol(" ").set_fg(color).set_bg(color);
            }
        }
    }
}
