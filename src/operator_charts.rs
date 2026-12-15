// SPDX-License-Identifier: MIT
use crate::chart_render::{bar_cells, chart_window_label};
use crate::chart_scale;
use crate::conversations::Lane;
use crate::domain::Tone;
use crate::formatting::{compact_tokens, count, progress_percent, telemetry_age};
use crate::operator_history::{History, Phase, Running};
use crate::theme::{
    draw_canvas_panel, heading_span, stipple_meter, BLUE, CYAN, DIM, MUTED, PANEL, YELLOW,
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

/// One request as a row of fixed columns, so states line up down the panel:
/// a state mark, its label, its number, then the phase's own progress.
///
/// ```text
/// ◐ PREFILL #12   35.6k ▕███████████▏ 99%
/// ● GEN     #11   1.4k out      25.8 tok/s
/// ○ QUEUED  #13   8.2k in
/// ```
fn request_row(request: &Running, width: usize) -> Line<'static> {
    let (mark, mark_color, label) = match request.phase {
        Phase::Prefill(_) => ('◐', CYAN, "PREFILL"),
        Phase::Generate => ('●', CYAN, "GEN"),
        Phase::Queued => ('○', YELLOW, "QUEUED"),
    };
    let mut spans = vec![
        Span::styled(format!("{mark} "), Style::default().fg(mark_color)),
        Span::styled(format!("{label:<7} "), Style::default().fg(Color::White)),
    ];
    // The number goes first when room is short: state and progress outrank it.
    let name = format!("{:<5} ", request.name);
    if width >= 2 + 8 + name.chars().count() + 12 {
        spans.push(Span::styled(name, Style::default().fg(Color::White)));
    }
    let used: usize = spans.iter().map(Span::width).sum();
    let room = width.saturating_sub(used);
    let reading = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);
    match request.phase {
        Phase::Prefill(_) if request.prompt == 0 => {
            let label = if room >= 12 { "size pending" } else { "…" };
            spans.push(Span::styled(label, Style::default().fg(MUTED)));
        }
        Phase::Prefill(done) => {
            let cached = request.cached.min(done);
            let percent = progress_percent(done - cached, request.prompt - cached);
            let tail = format!(" {percent:>2}%");
            let size = format!("{} ", compact_tokens(request.prompt));
            let bar_room = room.saturating_sub(tail.len());
            let size = if bar_room >= size.len() + 4 {
                size
            } else {
                String::new()
            };
            let bar = bar_room.saturating_sub(size.len());
            if !size.is_empty() {
                spans.push(Span::styled(size, Style::default().fg(MUTED)));
            }
            if bar >= 3 {
                spans.extend(stipple_meter(percent as f64, bar, CYAN));
            }
            spans.push(Span::styled(tail, reading));
        }
        Phase::Generate => {
            let rate = request
                .tps
                .filter(|tps| tps.is_finite() && *tps >= 0.0)
                .map(|tps| format!("{tps:.1} tok/s"));
            let output = request.output.map(compact_tokens);
            let rate_width = rate.as_ref().map_or(1, String::len);
            let detail = [
                output.as_ref().map(|output| format!("{output} out")),
                output.clone(),
            ]
            .into_iter()
            .flatten()
            .find(|detail| detail.len() + 1 + rate_width <= room)
            .unwrap_or_default();
            let gap = room.saturating_sub(detail.len() + rate_width);
            spans.push(Span::styled(detail, Style::default().fg(MUTED)));
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(match rate {
                // Without its own rate the row keeps its place and says so.
                Some(rate) => Span::styled(rate, reading),
                None => Span::styled("—", Style::default().fg(MUTED)),
            });
        }
        Phase::Queued => {
            let prompt = format!("{} in", compact_tokens(request.prompt));
            if prompt.len() <= room {
                spans.push(Span::styled(prompt, Style::default().fg(MUTED)));
            }
        }
    }
    Line::from(spans)
}

/// The requests in the server, a row each, with the runtime's counts in the
/// top border and what did not fit in the bottom one.
fn request_list(frame: &mut Frame, area: Rect, history: &History, counts: bool) {
    let last = history.points.back();
    let active = last.and_then(|p| p.active);
    let waiting = last.and_then(|p| p.waiting);
    let waiting_color = if waiting.is_some_and(|n| n > 0) {
        YELLOW
    } else {
        MUTED
    };
    let inner_width = usize::from(area.width.saturating_sub(2));
    let rows = usize::from(area.height.saturating_sub(2));
    let words = format!("{} active · {} waiting", count(active), count(waiting));
    // Marks stand in for words when the border is short.
    let counts_line = if words.chars().count() + 10 <= inner_width {
        vec![
            Span::styled(
                format!("{} active", count(active)),
                Style::default().fg(Color::White),
            ),
            Span::styled(" · ", Style::default().fg(DIM)),
            Span::styled(
                format!("{} waiting  ", count(waiting)),
                Style::default().fg(waiting_color),
            ),
        ]
    } else {
        vec![
            Span::styled(format!("●{}", count(active)), Style::default().fg(CYAN)),
            Span::styled(
                format!(" ○{}  ", count(waiting)),
                Style::default().fg(waiting_color),
            ),
        ]
    };
    let hidden = history.running.len().saturating_sub(rows);
    let footer = (hidden > 0).then(|| {
        Line::from(Span::styled(
            format!("+{hidden} more"),
            Style::default().fg(MUTED),
        ))
    });
    let inner = draw_canvas_panel(
        frame,
        area,
        Line::from(heading_span(if counts { "queue" } else { "now" })),
        counts.then(|| Line::from(counts_line)),
        footer,
    );
    let lines: Vec<Line> = history
        .running
        .iter()
        .take(usize::from(inner.height))
        .map(|request| request_row(request, usize::from(inner.width)))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn queue_plot_width(history: &History, width: u16) -> u16 {
    let inner = width.saturating_sub(2);
    // The sessions panel keeps its own ten-minute axis: it sets nothing for
    // the charts that share a window.
    if lists_requests(history) {
        return inner.max(1);
    }
    let (gutter, _, _) = queue_axis(history, inner, 1, None);
    inner.saturating_sub(gutter)
}

/// The queue strip under the sessions panel: its title carries the counts
/// and one row of bars holds the window's shape. Three rows, so the
/// conversations keep the rows above it.
const QUEUE_STRIP: u16 = 3;
/// Shorter than this the panel is the sessions alone: a strip would leave
/// the conversations no row of their own.
const STRIP_FROM: u16 = 8;

pub(super) fn queue(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    interval: Duration,
    zoom: u16,
    window: Option<usize>,
) {
    // When the runtime lists its requests, the panel is the sessions panel
    // with the queue under it: the counts and the window's bars never leave
    // the screen, whichever the runtime reports. Enlarged, the requests in
    // the server now are listed above instead.
    if lists_requests(history) {
        if window.is_none() && !history.running.is_empty() && area.height >= 16 {
            let rows = (history.running.len() as u16 + 2).min(area.height / 3);
            request_list(
                frame,
                Rect::new(area.x, area.y, area.width, rows),
                history,
                false,
            );
            let below = Rect::new(area.x, area.y + rows, area.width, area.height - rows);
            conversation_panel(frame, below, history);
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
            conversation_panel(frame, Rect::new(area.x, area.y, area.width, split), history);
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
            conversation_panel(frame, area, history);
            return;
        }
    }
    queue_history(frame, area, history, interval, zoom, window);
}

/// Whether the runtime has listed its requests: then the panel is the
/// sessions panel.
pub(crate) fn lists_requests(history: &History) -> bool {
    !history.stretches.is_empty()
        || history
            .points
            .iter()
            .any(|point| !point.requests.is_empty())
}

/// A conversation with no request for this long is dimmed: it is still listed
/// until it is over, but it is not what the server is doing.
const QUIET: f64 = 120.0;

/// The fewest columns the timelines keep, whatever the words need.
const TIMELINE_MIN: u16 = 12;

/// The marks of a timeline: waiting as a dot, the prompt as a low bar and
/// the answer as a half-height one. None fills its cell, so the rows of two
/// conversations never run together into one tall block.
pub(crate) const WAITING_MARK: &str = "·";
pub(crate) const PROMPT_MARK: &str = "▂";
pub(crate) const ANSWER_MARK: &str = "▄";

/// One conversation as the panel lists it.
struct ConversationRow<'a> {
    lane: Lane,
    /// What it is by its client's tool set, where the runtime's log gives
    /// tool sets; `None` for the shared rows, and for every row when no
    /// tool set is known.
    kind: Option<crate::conversations::Kind>,
    /// The latest moment it had a request in the server.
    latest: std::time::SystemTime,
    stretches: Vec<&'a crate::conversations::Stretch>,
}

impl ConversationRow<'_> {
    /// Whether one of its requests is in the server now.
    fn running(&self) -> bool {
        self.stretches.iter().any(|stretch| stretch.running)
    }

    /// Its conversation's id, to keep running conversations in a steady order.
    fn conversation(&self) -> u64 {
        self.stretches
            .iter()
            .find_map(|stretch| stretch.conversation)
            .unwrap_or(u64::MAX)
    }
}

/// What a conversation is doing now.
#[derive(Clone, Debug, PartialEq)]
enum Doing {
    Answering,
    /// Tokens of its prompt are being read: how far, where the size is known,
    /// and the seconds to its first token so far once it is held up long by
    /// the prompts read beside it.
    Reading(Option<u64>, Option<f64>),
    /// Queued, or in its prompt phase with nothing read, for this long.
    Waiting(f64),
    /// No request in the server since this many seconds.
    Idle(f64),
}

impl Doing {
    /// The word the title counts it under.
    fn word(&self) -> &'static str {
        match self {
            Self::Answering => "answering",
            Self::Reading(..) => "reading",
            Self::Waiting(_) => "waiting",
            Self::Idle(_) => "idle",
        }
    }

    /// Whether the row is dimmed: idle for two minutes or more.
    fn quiet(&self) -> bool {
        matches!(self, Self::Idle(since) if *since >= QUIET)
    }
}

/// `idle 21s`, `idle 1m 36s`, then whole minutes: a conversation quiet for
/// minutes is not timed to the second.
fn idle_label(seconds: f64) -> String {
    if seconds >= QUIET {
        format!("idle {}m", (seconds / 60.0).floor() as u64)
    } else {
        format!("idle {}", crate::formatting::duration_label(seconds))
    }
}

/// What a conversation is doing now: answering, reading its prompt while tokens
/// of it are being read, waiting while its request is queued or sits in the
/// prompt phase with nothing read, or idle since its last request ended.
fn conversation_doing(
    history: &History,
    row: &ConversationRow,
    now: std::time::SystemTime,
) -> Doing {
    let request_of = |id: &str| {
        history
            .points
            .back()
            .and_then(|point| point.requests.iter().find(|r| r.id == id))
    };
    // The furthest along of its requests in the server; of two waiting, the
    // longer wait.
    let mut doing: Option<(u8, Doing)> = None;
    for stretch in row.stretches.iter().filter(|s| s.running) {
        let Some(request) = request_of(&stretch.id) else {
            continue;
        };
        let state = match request.phase {
            Phase::Generate => (3, Doing::Answering),
            // In the prompt phase with nothing read is waiting, not reading.
            Phase::Prefill(_) if stretch.waiting_now => (1, Doing::Waiting(stretch.waiting)),
            Phase::Prefill(done) => (
                2,
                Doing::Reading(
                    (request.prompt > 0).then(|| progress_percent(done, request.prompt)),
                    stretch.held_back,
                ),
            ),
            Phase::Queued => (1, Doing::Waiting(stretch.waiting)),
        };
        let longer = |a: &Doing, b: &Doing| match (a, b) {
            (Doing::Waiting(a), Doing::Waiting(b)) => a > b,
            _ => false,
        };
        if doing
            .as_ref()
            .is_none_or(|d| state.0 > d.0 || (state.0 == d.0 && longer(&state.1, &d.1)))
        {
            doing = Some(state);
        }
    }
    doing.map_or_else(
        || {
            Doing::Idle(
                row.stretches
                    .iter()
                    .map(|s| s.end())
                    .max()
                    .and_then(|end| now.duration_since(end).ok())
                    .map_or(0.0, |gap| gap.as_secs_f64()),
            )
        },
        |(_, doing)| doing,
    )
}

/// The running request's own speed in this conversation, where the runtime
/// reports one.
fn conversation_speed(history: &History, row: &ConversationRow) -> Option<f64> {
    row.stretches
        .iter()
        .filter(|s| s.running)
        .filter_map(|s| history.running.iter().find(|r| r.id == s.id))
        .filter(|r| r.phase == Phase::Generate)
        .filter_map(|r| r.tps)
        .reduce(f64::max)
}

/// The words of a state, and their colour: `answering 110 tok/s` (cyan),
/// `reading prompt 86%` (blue), `waiting 36s` (yellow from ten seconds),
/// `idle 4m` (muted; dim once the row is).
fn state_words(doing: &Doing, speed: Option<f64>) -> (String, Color) {
    match doing {
        Doing::Answering => (
            match speed {
                Some(tps) => format!("answering {tps:.0} tok/s"),
                None => "answering".to_owned(),
            },
            CYAN,
        ),
        // A prompt read beside others long enough to hold its first token
        // up says for how long, in the wait's colour.
        Doing::Reading(percent, Some(held)) => (
            format!(
                "reading prompt{} · {}",
                percent.map_or_else(String::new, |percent| format!(" {percent}%")),
                crate::formatting::duration_label(*held)
            ),
            YELLOW,
        ),
        Doing::Reading(Some(percent), None) => (format!("reading prompt {percent}%"), BLUE),
        Doing::Reading(None, None) => ("reading prompt".to_owned(), BLUE),
        Doing::Waiting(waited) => (
            if *waited >= 1.0 {
                format!("waiting {}", crate::formatting::duration_label(*waited))
            } else {
                "waiting".to_owned()
            },
            // A short wait is ordinary; a long one holds the conversation up.
            if *waited >= crate::request_history::LONG_WAIT {
                YELLOW
            } else {
                Color::White
            },
        ),
        Doing::Idle(since) if doing.quiet() => (idle_label(*since), DIM),
        Doing::Idle(since) => (idle_label(*since), MUTED),
    }
}

/// The conversations of the last ten minutes, a row each: its letter in
/// its colour, its context, what it is doing now in a few words, then its
/// last ten minutes on the panel's own time axis, on the same row. Waiting
/// is a yellow `·`, the prompt a low blue bar and the answer a half-height
/// cyan one, so the rows of two conversations never run together; blank is the
/// client's turn. Waiting is the runtime's queue and the prompt phase while
/// no token is read.
///
/// Conversations with a request in the server come first, then the others by
/// their last activity; one idle for two minutes is dimmed. Requests whose
/// size is not reported yet belong to no conversation so far and share a `?`
/// row. One-off small calls share one dim row, and only while the window
/// holds any. Short of rows, that row goes first, then the conversations idle
/// longest, with how many are not shown. The bottom edge keys the marks,
/// then gives how long requests waited for their first token and the
/// server's measured speed together and alone.
fn conversation_panel(frame: &mut Frame, area: Rect, history: &History) {
    let conversations = &history.conversations;
    let now = history.now.unwrap_or_else(std::time::SystemTime::now);
    let mut rows: Vec<ConversationRow> = Vec::new();
    for stretch in &history.stretches {
        // A request in the server whose size is not reported yet has no
        // conversation so far: such requests share one row. (With five conversations
        // on one model nearly all the waiting is done in that state: the
        // size arrives a second before the answer.)
        let lane = if stretch.conversation.is_none() && stretch.running {
            Lane::Unsized
        } else {
            conversations.lane(stretch.conversation)
        };
        let latest = stretch.end();
        match rows.iter_mut().find(|row| row.lane == lane) {
            Some(row) => {
                row.latest = row.latest.max(latest);
                row.stretches.push(stretch);
            }
            None => rows.push(ConversationRow {
                lane,
                kind: None,
                latest,
                stretches: vec![stretch],
            }),
        }
    }
    // What each conversation is, by its client's tool set: the largest set
    // in the window is an agent's, one half its size or smaller a
    // subagent's. Only where some tool set is known (Splash's log).
    let tools_of = |row: &ConversationRow| {
        conversations
            .get(row.conversation())
            .and_then(|conversation| conversation.tools.clone())
    };
    let most = rows
        .iter()
        .filter(|row| matches!(row.lane, Lane::Own(_)))
        .filter_map(|row| {
            tools_of(row)
                .as_deref()
                .and_then(crate::splash_log::tool_count)
        })
        .max();
    if most.is_some() {
        for row in rows
            .iter_mut()
            .filter(|row| matches!(row.lane, Lane::Own(_)))
        {
            row.kind = Some(crate::conversations::kind(tools_of(row).as_deref(), most));
        }
        // The words earn their place only where tool sets tell sessions
        // apart: with no subagent in the window, every session sends the
        // same set and calling each one an agent says nothing.
        if !rows
            .iter()
            .any(|row| row.kind == Some(crate::conversations::Kind::Subagent))
        {
            for row in &mut rows {
                row.kind = None;
            }
        }
    }
    // What the server works on first: conversations with a request in it, in a
    // steady order; the requests no conversation can be named for yet; then the
    // idle conversations, the most recently active first; one-off calls last.
    // Where tool sets tell them apart, the agents lead, busy or not: the
    // subagents they started are theirs.
    rows.sort_by(|a, b| {
        let group = |row: &ConversationRow| match row.lane {
            Lane::Own(_) if row.kind == Some(crate::conversations::Kind::Agent) => 0,
            Lane::Own(_) if row.running() => 1,
            Lane::Unsized => 2,
            Lane::Own(_) => 3,
            Lane::Other => 4,
        };
        group(a).cmp(&group(b)).then_with(|| match group(a) {
            0 | 1 => a.conversation().cmp(&b.conversation()),
            _ => b
                .latest
                .cmp(&a.latest)
                .then(a.conversation().cmp(&b.conversation())),
        })
    });
    let doings: Vec<Doing> = rows
        .iter()
        .map(|row| conversation_doing(history, row, now))
        .collect();
    let count_doing = |word: &str| {
        rows.iter()
            .zip(&doings)
            .filter(|(row, doing)| matches!(row.lane, Lane::Own(_)) && doing.word() == word)
            .count()
    };
    // Requests with no conversation yet that are waiting count with the conversations
    // that are: each is some conversation's next request.
    let unsized_waiting = rows
        .iter()
        .filter(|row| row.lane == Lane::Unsized)
        .flat_map(|row| row.stretches.iter())
        .filter(|stretch| stretch.waiting_now)
        .count();
    let (answering, reading, waiting) = (
        count_doing("answering"),
        count_doing("reading"),
        count_doing("waiting") + unsized_waiting,
    );
    let total = rows
        .iter()
        .filter(|row| matches!(row.lane, Lane::Own(_)))
        .count();
    // `1 agent · 4 subagents` where tool sets tell them apart, else
    // `5 sessions`.
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let by_kind = |rows: &mut dyn Iterator<Item = &ConversationRow>| -> Vec<String> {
        use crate::conversations::Kind;
        let kinds: Vec<Kind> = rows.filter_map(|row| row.kind).collect();
        [Kind::Agent, Kind::Subagent, Kind::Session]
            .into_iter()
            .map(|kind| (kind, kinds.iter().filter(|k| **k == kind).count()))
            .filter(|(_, n)| *n > 0)
            .map(|(kind, n)| plural(n, kind.word()))
            .collect()
    };
    let kinds = by_kind(&mut rows.iter());
    let mut title = vec![Span::styled(
        if kinds.is_empty() {
            format!(" {}", plural(total, "session"))
        } else {
            format!(" {}", kinds.join(" · "))
        },
        Style::default().fg(Color::White),
    )];
    for (n, word, color) in [
        (answering, "answering", CYAN),
        (reading, "reading", BLUE),
        (waiting, "waiting", YELLOW),
    ] {
        if n > 0 {
            title.push(Span::styled(" · ", Style::default().fg(MUTED)));
            title.push(Span::styled(
                format!("{n} {word}"),
                Style::default().fg(color),
            ));
        }
    }
    title.push(Span::raw("  "));
    let mut title = Line::from(title);
    if title.width() + 12 > usize::from(area.width) {
        title = Line::from(Span::styled(
            format!("{total} · {answering} answering  "),
            Style::default().fg(Color::White),
        ));
    }
    // The bottom edge: the key, then the measured trade-off and the longest
    // wait as room allows.
    let inner_width = usize::from(area.width.saturating_sub(2));
    let key = vec![
        Span::styled(WAITING_MARK, Style::default().fg(YELLOW)),
        Span::styled(" waiting  ", Style::default().fg(MUTED)),
        Span::styled(PROMPT_MARK, Style::default().fg(BLUE)),
        Span::styled(" prompt  ", Style::default().fg(MUTED)),
        Span::styled(ANSWER_MARK, Style::default().fg(CYAN)),
        Span::styled(" answer", Style::default().fg(MUTED)),
    ];
    // What contention costs first: how long requests waited for their first
    // token in the window, in the longest wording that fits beside the key
    // (on the Overview's panel that is the median alone). Then what running
    // together buys.
    let mut notes = Vec::new();
    if let Some((median, worst)) = first_token_wait(&history.stretches) {
        let (median, worst) = (
            crate::formatting::phase_seconds(median),
            crate::formatting::phase_seconds(worst),
        );
        let key_width = Line::from(key.clone()).width();
        let fits = |note: &String| key_width + note.chars().count() + 3 <= inner_width;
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
    let mut edge = Line::from(key.clone());
    for note in notes {
        let span = Span::styled(format!(" · {note}"), Style::default().fg(MUTED));
        if edge.width() + span.width() <= inner_width {
            edge.spans.push(span);
        }
    }
    if edge.width() > inner_width {
        edge = Line::default();
    }
    // Sessions and its queue strip belong to one dashboard, so keep every row
    // inside `sessions` for conversations (the queue strip carries the bottom
    // gutter separating from the row below).
    let inner = if area.height >= 5 && area.height <= 8 && area.bottom() < frame.area().bottom() {
        let mut inner = draw_canvas_panel(
            frame,
            Rect::new(area.x, area.y, area.width, area.height),
            Line::from(heading_span("sessions")),
            Some(title),
            None,
        );
        // Place the key/metrics footer directly on `area.bottom() - 1` so the
        // conversations keep all rows above it.
        if edge.width() > 0 && area.height >= 3 {
            let footer_y = area.bottom() - 1;
            frame.render_widget(
                Paragraph::new(edge),
                Rect::new(area.x + 1, footer_y, area.width.saturating_sub(2), 1),
            );
            inner.height = footer_y.saturating_sub(inner.y);
        }
        inner
    } else {
        draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span("sessions")),
            Some(title),
            Some(edge),
        )
    };
    if inner.height < 2 || inner.width <= 4 {
        return;
    }
    // One row a conversation, the time scale last. Short of rows the one-off
    // calls go first, then the conversations idle longest (the rows are in that
    // order already), with a row saying how many are not shown.
    let available = usize::from(inner.height - 1);
    let mut hidden = 0;
    let mut shown: Vec<(ConversationRow, Doing)> = rows.into_iter().zip(doings).collect();
    if shown.len() > available {
        shown.retain(|(row, _)| row.lane != Lane::Other);
    }
    let mut hidden_kinds = Vec::new();
    if shown.len() > available {
        // One row is the `+N more` line.
        let keep = available.saturating_sub(1);
        hidden = shown.len() - keep;
        hidden_kinds = by_kind(&mut shown[keep..].iter().map(|(row, _)| row));
        shown.truncate(keep);
    }
    // Each row's words, in columns: the letter, the context, the state.
    let context_of = |row: &ConversationRow| -> Option<String> {
        row.stretches
            .iter()
            .find_map(|s| s.conversation.and_then(|id| conversations.get(id)))
            .map(|conversation| compact_tokens(conversation.last_prompt))
    };
    let context_width = shown
        .iter()
        .filter(|(row, _)| matches!(row.lane, Lane::Own(_)))
        .filter_map(|(row, _)| context_of(row))
        .map(|context| context.chars().count())
        .max()
        .unwrap_or(0);
    let kind_width = shown
        .iter()
        .filter_map(|(row, _)| row.kind)
        .map(|kind| kind.word().len())
        .max()
        .unwrap_or(0);
    let words_of = |row: &ConversationRow, doing: &Doing| -> Line<'static> {
        match &row.lane {
            Lane::Own(letter) => {
                let quiet = doing.quiet();
                let (state, color) = state_words(doing, conversation_speed(history, row));
                let busy = !matches!(doing, Doing::Idle(_));
                // The letter in the conversation's colour, as every panel names
                // it; a conversation idle for minutes steps back whole.
                let letter_style = if quiet {
                    Style::default().fg(DIM)
                } else {
                    Style::default()
                        .fg(crate::conversations::color(letter))
                        .add_modifier(Modifier::BOLD)
                };
                let context = context_of(row).unwrap_or_default();
                // What it is, where tool sets say: `agent`, `subagent`.
                let kind = match row.kind {
                    Some(kind) if kind_width > 0 => format!("{:<kind_width$}  ", kind.word()),
                    _ if kind_width > 0 => " ".repeat(kind_width + 2),
                    _ => String::new(),
                };
                Line::from(vec![
                    Span::styled(format!("{letter:<3}"), letter_style),
                    Span::styled(
                        kind,
                        Style::default().fg(if quiet { DIM } else { Color::White }),
                    ),
                    Span::styled(
                        format!("{context:<context_width$}  "),
                        Style::default().fg(if quiet { DIM } else { MUTED }),
                    ),
                    Span::styled(
                        state,
                        Style::default().fg(color).add_modifier(if busy {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                    ),
                ])
            }
            // Requests whose size is not known yet: how many, and how long
            // the longest of them has waited. `?` stands where a conversation's
            // letter would.
            Lane::Unsized => {
                let count = row.stretches.len();
                let waited = row
                    .stretches
                    .iter()
                    .filter(|stretch| stretch.waiting_now)
                    .map(|stretch| stretch.waiting)
                    .fold(None, |longest: Option<f64>, waited| {
                        Some(longest.map_or(waited, |longest| longest.max(waited)))
                    });
                let (state, color) = match waited {
                    Some(waited) => state_words(&Doing::Waiting(waited), None),
                    None => ("arriving".to_owned(), Color::White),
                };
                Line::from(vec![
                    Span::styled(
                        "?  ",
                        Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("{count} request{}  ", if count == 1 { "" } else { "s" }),
                        Style::default().fg(MUTED),
                    ),
                    Span::styled(
                        state,
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                ])
            }
            Lane::Other => Line::from(Span::styled("one-off calls", Style::default().fg(DIM))),
        }
    };
    let lines: Vec<Line<'static>> = shown
        .iter()
        .map(|(row, doing)| words_of(row, doing))
        .collect();
    // The timelines start in one column, past the widest words; what a
    // conversation is doing is never cut while they keep a dozen columns.
    let widest = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 2;
    let indent = widest.min(inner.width.saturating_sub(TIMELINE_MIN));
    let plot = Rect::new(
        inner.x + indent,
        inner.y,
        inner.width - indent,
        inner.height,
    );
    let width = usize::from(plot.width);
    let started = history.started;
    let window = crate::conversations::WINDOW.as_secs_f64();
    let from = now.checked_sub(crate::conversations::WINDOW).unwrap_or(now);
    let column_at = |at: std::time::SystemTime| {
        at.duration_since(from)
            .ok()
            .map(|since| ((since.as_secs_f64() / window * width as f64) as usize).min(width))
    };
    let mut y = inner.y;
    for ((row, doing), line) in shown.iter().zip(lines) {
        if y >= inner.bottom() - 1 {
            break;
        }
        frame.render_widget(
            Paragraph::new(line),
            Rect::new(inner.x, y, indent.saturating_sub(1).max(1), 1),
        );
        // A row that stepped back keeps its marks' colours, dimmed.
        let dim = if doing.quiet() || row.lane == Lane::Other {
            Modifier::DIM
        } else {
            Modifier::empty()
        };
        let marks = crate::conversations::timeline(&row.stretches, now, width);
        for (column, mark) in marks.iter().enumerate() {
            let Some(mark) = mark else { continue };
            let (symbol, color) = match mark {
                crate::conversations::Doing::Waiting => (WAITING_MARK, YELLOW),
                crate::conversations::Doing::Prompt => (PROMPT_MARK, BLUE),
                crate::conversations::Doing::Answer => (ANSWER_MARK, CYAN),
            };
            frame.buffer_mut()[(plot.x + column as u16, y)]
                .set_symbol(symbol)
                .set_style(Style::default().fg(color).bg(PANEL).add_modifier(dim));
        }
        y += 1;
    }
    if hidden > 0 && y < inner.bottom() - 1 {
        // What the rows not shown are, where tool sets say: `+4 more · 3
        // subagents · 1 session`.
        let full = format!("+{hidden} more · {}", hidden_kinds.join(" · "));
        let text = if !hidden_kinds.is_empty() && full.chars().count() <= usize::from(inner.width) {
            full
        } else {
            format!("+{hidden} more")
        };
        frame.render_widget(
            Paragraph::new(text).style(Style::default().fg(MUTED)),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
    // The time scale: minutes back from now, as many ticks as fit.
    let scale_y = inner.bottom() - 1;
    let step = [1u64, 2, 5, 10]
        .into_iter()
        .find(|step| width / (10 / *step as usize).max(1) >= 7)
        .unwrap_or(10);
    // Before mlxtop's first sample the timelines know nothing: dim there.
    if let Some(column) = started.and_then(column_at).filter(|c| *c > 0) {
        for x in plot.x..plot.x + column.min(width) as u16 {
            frame.buffer_mut()[(x, scale_y)].set_symbol("╌").set_fg(DIM);
        }
    }
    let mut minute: u64 = 10;
    loop {
        let column =
            ((10 - minute) as f64 / 10.0 * (width.saturating_sub(1)) as f64).round() as u16;
        let label = if minute == 0 {
            "now".to_owned()
        } else {
            format!("-{minute}m")
        };
        let label_width = label.chars().count() as u16;
        let x = if minute == 10 {
            plot.x
        } else if minute == 0 {
            plot.right().saturating_sub(label_width)
        } else {
            (plot.x + column).saturating_sub(label_width / 2)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(label, Style::default().fg(MUTED))),
            Rect::new(
                x,
                scale_y,
                label_width.min(plot.right().saturating_sub(x)),
                1,
            ),
        );
        if minute == 0 {
            break;
        }
        minute = minute.saturating_sub(step);
    }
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
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span("queue")),
            Some(counts),
            None,
        );
        stacked_counts(frame, inner, history);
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
    let latest = history.timings.iter().rev().find(|p| p.1.is_some());
    let caption = latest
        .map(|p| format!("{} ms · REPORTED ", p.1.unwrap()))
        .unwrap_or_else(|| "— ".into());
    let visible = area.width.saturating_sub(2).div_ceil(zoom.max(1)) as usize;
    let ceiling = chart_scale::ceiling(
        history
            .timings
            .iter()
            .rev()
            .take(visible)
            .filter_map(|point| point.1)
            .max()
            .unwrap_or(0),
        1,
    );
    let subtitle = latest
        .map(|p| format!("0–{ceiling} ms · {}", telemetry_age(Some(p.2))))
        .unwrap_or_default();
    let plot = panel_area(frame, area, "first token", caption, subtitle, None);
    let values: Vec<_> = history.timings.iter().map(|p| p.1).collect();
    // Each bar is one observed request; zoom only widens it.
    for column in 0..plot.width {
        let i = usize::from(column / zoom.max(1));
        if let Some(Some(value)) = values
            .len()
            .checked_sub(i + 1)
            .and_then(|index| values.get(index))
        {
            let x = plot.right() - 1 - column;
            // Eighth-block tops and filled cells, as the throughput bars.
            let percent = ((*value).min(ceiling) as u128 * 100 / ceiling.max(1) as u128) as u64;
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
            if *value > ceiling {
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
fn stacked_counts(frame: &mut Frame, area: Rect, history: &History) {
    if area.is_empty() {
        return;
    }
    let width = usize::from(area.width);
    let rows = usize::from(area.height);
    let points: Vec<_> = history.points.iter().rev().take(width).collect();
    let most = points
        .iter()
        .map(|point| point.active.unwrap_or(0) + point.waiting.unwrap_or(0))
        .max()
        .unwrap_or(0)
        .max(rows as u64);
    let cells_for = |n: u64| ((n * rows as u64 * 8).div_ceil(most) as usize).min(rows * 8);
    let buffer = frame.buffer_mut();
    for (offset, point) in points.iter().enumerate() {
        let x = area.right() - 1 - offset as u16;
        let active = point.active.unwrap_or(0);
        let total = active + point.waiting.unwrap_or(0);
        let (low, high) = (cells_for(active), cells_for(total));
        for row in 0..rows {
            let y = area.bottom() - 1 - row as u16;
            let from = row * 8;
            let filled = high.saturating_sub(from).min(8);
            if filled == 0 {
                break;
            }
            // A sample with unusually many running beside a slowdown takes
            // the anomaly colour, that sample alone.
            let color = match (low > from, point.unusual) {
                (true, true) => Tone::Unusual.color(),
                (true, false) => CYAN,
                (false, _) => YELLOW,
            };
            // A full cell is its background: terminals leave a gap between
            // rows of block glyphs.
            if filled == 8 {
                buffer[(x, y)].set_symbol(" ").set_fg(color).set_bg(color);
            } else {
                let glyph = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇"][filled];
                buffer[(x, y)].set_symbol(glyph).set_fg(color);
            }
        }
    }
}
