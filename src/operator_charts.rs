// SPDX-License-Identifier: MIT
use crate::chart_render::{bar_cells, chart_window_label, meter_cells};
use crate::chart_scale;
use crate::domain::Tone;
use crate::formatting::{compact_tokens, count, progress_percent, telemetry_age};
use crate::operator_history::{History, Phase, Running};
use crate::sessions::Lane;
use crate::theme::{panel, BLUE, CYAN, DIM, EDGE, MUTED, PANEL, YELLOW};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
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
    footer: Option<String>,
) -> Rect {
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(DIM))
        .style(Style::default().bg(PANEL))
        .title(Line::from(vec![
            Span::styled(
                format!(" {name} "),
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(caption, Style::default().fg(MUTED)),
        ]));
    if let Some(footer) = footer {
        block = block.title_bottom(Line::from(Span::styled(
            format!(" {footer} "),
            Style::default().fg(MUTED),
        )));
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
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
                spans.push(Span::styled(
                    meter_cells(percent as f64, bar),
                    Style::default().fg(CYAN).bg(EDGE),
                ));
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
                format!(" {} active", count(active)),
                Style::default().fg(Color::White),
            ),
            Span::styled(" · ", Style::default().fg(MUTED)),
            Span::styled(
                format!("{} waiting ", count(waiting)),
                Style::default().fg(waiting_color),
            ),
        ]
    } else {
        vec![
            Span::styled(format!(" ●{}", count(active)), Style::default().fg(CYAN)),
            Span::styled(
                format!(" ○{} ", count(waiting)),
                Style::default().fg(waiting_color),
            ),
        ]
    };
    let mut block = panel(if counts { "queue" } else { "now" }, Tone::Cyan);
    // Enlarged, the timeline below names the counts.
    if counts {
        block = block.title(Line::from(counts_line).right_aligned());
    }
    let hidden = history.running.len().saturating_sub(rows);
    if hidden > 0 {
        block = block.title_bottom(
            Line::from(Span::styled(
                format!(" +{hidden} more "),
                Style::default().fg(MUTED),
            ))
            .right_aligned(),
        );
    }
    let lines: Vec<Line> = history
        .running
        .iter()
        .take(rows)
        .map(|request| request_row(request, inner_width))
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

pub(super) fn queue_plot_width(history: &History, width: u16) -> u16 {
    let inner = width.saturating_sub(2);
    if lists_requests(history) {
        return inner.saturating_sub(LANE_GUTTER).max(1);
    }
    let (gutter, _, _) = queue_axis(history, inner, 1, None);
    inner.saturating_sub(gutter)
}

pub(super) fn queue(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    interval: Duration,
    zoom: u16,
    window: Option<usize>,
) {
    // When the runtime lists its requests, the panel is the client sessions'
    // lanes. Enlarged, the requests in the server now are listed above them.
    if area.height > 5 && window.is_none() && !history.running.is_empty() && area.height >= 12 {
        let rows = (history.running.len() as u16 + 2).min(area.height / 2);
        request_list(
            frame,
            Rect::new(area.x, area.y, area.width, rows),
            history,
            false,
        );
        let below = Rect::new(area.x, area.y + rows, area.width, area.height - rows);
        if !session_lanes(frame, below, history, interval, zoom, window) {
            queue_history(frame, below, history, interval, zoom, window);
        }
        return;
    }
    if area.height > 3 && session_lanes(frame, area, history, interval, zoom, window) {
        return;
    }
    queue_history(frame, area, history, interval, zoom, window);
}

/// A session lane's gutter: its letter and its context now, `AA 67.2k`.
const LANE_GUTTER: u16 = 10;

/// Whether the runtime has listed its requests in the history: then the
/// panel is the sessions' lanes.
fn lists_requests(history: &History) -> bool {
    history
        .points
        .iter()
        .any(|point| !point.requests.is_empty())
}

/// What a lane's session was doing in one sample, the busiest last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Doing {
    Waiting,
    Prompt,
    Answer,
}

impl Doing {
    fn of(phase: Phase) -> Self {
        match phase {
            Phase::Queued => Self::Waiting,
            Phase::Prefill(_) => Self::Prompt,
            Phase::Generate => Self::Answer,
        }
    }
}

/// One lane: a session with its own letter, or every side call together.
struct LaneRow {
    lane: Lane,
    /// The session's context now; none for `other`.
    context: Option<u64>,
    /// Orders lanes by when their session started, `other` last.
    order: u64,
    /// The newest visible column it was busy in, to keep the most recently
    /// active lanes when not all fit.
    last_column: usize,
    running_now: bool,
}

/// The client sessions on the time axis every chart shares, a lane each,
/// newest at the right: `░` waiting (yellow once a wait reaches 2 s), `▒`
/// reading its prompt (blue), `█` writing its answer (cyan), blank while the
/// client works between requests. Sessions are inferred (see `sessions`);
/// side calls share the `other` lane. Returns false, drawing nothing, where
/// the runtime lists no requests.
fn session_lanes(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    interval: Duration,
    zoom: u16,
    window: Option<usize>,
) -> bool {
    if !lists_requests(history) {
        return false;
    }
    let sessions = &history.sessions;
    let step = interval.as_secs_f64();
    let plot_width = area.width.saturating_sub(2 + LANE_GUTTER).max(1);
    let visible = window
        .unwrap_or(usize::from(plot_width))
        .div_ceil(usize::from(zoom.max(1)))
        .max(1);
    let len = history.points.len();
    let indices: Vec<Option<usize>> = (0..usize::from(plot_width))
        .map(|column| len.checked_sub(visible - column * visible / usize::from(plot_width)))
        .collect();
    let lane_of = |session: Option<u64>| sessions.lane(session);
    // How long each request waited, over the whole history.
    let mut waits: Vec<(&str, usize)> = Vec::new();
    for point in &history.points {
        for request in point.requests.iter().filter(|r| r.phase == Phase::Queued) {
            match waits.iter_mut().find(|(id, _)| *id == request.id) {
                Some(wait) => wait.1 += 1,
                None => waits.push((&request.id, 1)),
            }
        }
    }
    let waited = |id: &str| waits.iter().find(|w| w.0 == id).map_or(0, |w| w.1);
    let long_wait = |id: &str| waited(id) as f64 * step >= 2.0;
    let now = history.points.back();
    // The lanes the window shows.
    let mut lanes: Vec<LaneRow> = Vec::new();
    for (column, index) in indices.iter().enumerate() {
        let Some(point) = index.map(|i| &history.points[i]) else {
            continue;
        };
        for request in &point.requests {
            let lane = lane_of(request.session);
            let row = match lanes.iter().position(|row| row.lane == lane) {
                Some(position) => &mut lanes[position],
                None => {
                    let session = request.session.and_then(|id| sessions.get(id));
                    lanes.push(LaneRow {
                        order: match lane {
                            Lane::Own(_) => session.map_or(u64::MAX - 1, |s| s.id),
                            Lane::Other => u64::MAX,
                        },
                        context: match lane {
                            Lane::Own(_) => session.map(|s| s.last_prompt),
                            Lane::Other => None,
                        },
                        lane: lane.clone(),
                        last_column: column,
                        running_now: false,
                    });
                    lanes.last_mut().unwrap()
                }
            };
            row.last_column = column;
        }
    }
    if let Some(point) = now {
        for request in point.requests.iter().filter(|r| r.phase != Phase::Queued) {
            let lane = lane_of(request.session);
            if let Some(row) = lanes.iter_mut().find(|row| row.lane == lane) {
                row.running_now = true;
            }
        }
    }
    // The most sessions running together in the window, and the longest wait.
    let running_sessions = |point: &crate::operator_history::Point| {
        let mut running: Vec<String> = point
            .requests
            .iter()
            .filter(|r| r.phase != Phase::Queued)
            .map(|r| r.session.map_or_else(|| r.id.clone(), |s| s.to_string()))
            .collect();
        running.sort_unstable();
        running.dedup();
        running.len()
    };
    let peak = indices
        .iter()
        .flatten()
        .map(|i| running_sessions(&history.points[*i]))
        .max()
        .unwrap_or(0);
    let shown_waits: Vec<&str> = indices
        .iter()
        .flatten()
        .flat_map(|i| history.points[*i].requests.iter())
        .filter(|r| r.phase == Phase::Queued)
        .map(|r| r.id.as_str())
        .collect();
    let longest_wait = shown_waits.iter().map(|id| waited(id)).max().unwrap_or(0);
    let any_long_wait = shown_waits.iter().any(|id| long_wait(id));

    // Title: sessions with a request running now, and the runtime's queue.
    let active = now.map_or(0, running_sessions);
    let waiting = now.and_then(|p| p.waiting);
    let waiting_color = if waiting.is_some_and(|n| n > 0) {
        YELLOW
    } else {
        MUTED
    };
    let mut counts = Line::from(vec![
        Span::styled(
            format!(" {active} active"),
            Style::default().fg(Color::White),
        ),
        Span::styled(" · ", Style::default().fg(MUTED)),
        Span::styled(
            format!("{} waiting ", count(waiting)),
            Style::default().fg(waiting_color),
        ),
    ]);
    if counts.width() + "sessions".len() + 6 > usize::from(area.width) {
        counts = Line::from(vec![
            Span::styled(format!(" ●{active}"), Style::default().fg(CYAN)),
            Span::styled(
                format!(" ○{} ", count(waiting)),
                Style::default().fg(waiting_color),
            ),
        ]);
    }
    let mut block = panel("sessions", Tone::Cyan).title(counts.right_aligned());
    // The bottom edge: the key, then the worst seen; the worst outranks the
    // key when both don't fit.
    let inner_width = usize::from(area.width.saturating_sub(4));
    let mut legend = Line::from(vec![
        Span::styled("░", Style::default().fg(MUTED)),
        Span::styled(" waiting ", Style::default().fg(MUTED)),
        Span::styled("▒", Style::default().fg(BLUE)),
        Span::styled(" prompt ", Style::default().fg(MUTED)),
        Span::styled("█", Style::default().fg(CYAN)),
        Span::styled(" answer ", Style::default().fg(MUTED)),
    ]);
    let mut worst = Vec::new();
    if peak > 1 {
        worst.push(format!("{peak} at once"));
    }
    if longest_wait > 0 {
        worst.push(format!(
            "longest wait {}",
            crate::formatting::phase_seconds(longest_wait as f64 * step)
        ));
    }
    let worst = Span::styled(
        format!(" {} ", worst.join(" · ")),
        Style::default().fg(if any_long_wait { YELLOW } else { MUTED }),
    );
    let worst_width = if worst.width() > 2 {
        worst.width() + 1
    } else {
        0
    };
    if legend.width() + worst_width > inner_width {
        legend = Line::default();
    }
    block = block.title_bottom(legend);
    if worst_width > 0 && worst_width <= inner_width {
        block = block.title_bottom(Line::from(worst).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width <= LANE_GUTTER {
        return true;
    }
    // Lanes by when their session started, `other` last. When not all fit,
    // the most recently active stay and one row says how many did not.
    lanes.sort_by_key(|row| row.order);
    let rows = usize::from(inner.height);
    let mut hidden = 0;
    if lanes.len() > rows {
        let keep = rows.saturating_sub(1).max(1);
        let mut recent: Vec<(usize, u64)> = lanes
            .iter()
            .map(|row| (row.last_column, row.order))
            .collect();
        recent.sort_by_key(|key| std::cmp::Reverse(*key));
        recent.truncate(keep);
        hidden = lanes.len() - keep;
        lanes.retain(|row| recent.contains(&(row.last_column, row.order)));
    }
    let reserved = usize::from(hidden > 0);
    let height =
        ((rows - reserved) / lanes.len().max(1)).clamp(1, if window.is_some() { 2 } else { 3 });
    // A lane of two rows or more leaves its last row as space between lanes.
    let drawn = if height >= 2 { height - 1 } else { 1 } as u16;
    let plot_x = inner.x + LANE_GUTTER;
    for (number, row) in lanes.iter().enumerate() {
        let y = inner.y + (number * height) as u16;
        if y >= inner.bottom() - reserved as u16 {
            break;
        }
        let (name, context) = match &row.lane {
            Lane::Own(letter) => (
                format!("{letter:<3}"),
                row.context.map(compact_tokens).unwrap_or_default(),
            ),
            Lane::Other => ("other".to_owned(), String::new()),
        };
        let name_style = if row.running_now {
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(name, name_style),
                Span::styled(context, Style::default().fg(MUTED)),
            ])),
            Rect::new(inner.x, y, LANE_GUTTER - 1, 1),
        );
        for (column, index) in indices.iter().enumerate() {
            let Some(point) = index.map(|i| &history.points[i]) else {
                continue;
            };
            let mine: Vec<_> = point
                .requests
                .iter()
                .filter(|r| lane_of(r.session) == row.lane)
                .collect();
            let Some(doing) = mine.iter().map(|r| Doing::of(r.phase)).max() else {
                continue;
            };
            let unusual = point.unusual.then(|| Tone::Unusual.color());
            let x = plot_x + column as u16;
            for line in 0..drawn {
                let cell_y = y + line;
                if cell_y >= inner.bottom() {
                    break;
                }
                let cell = &mut frame.buffer_mut()[(x, cell_y)];
                match doing {
                    Doing::Waiting => {
                        let color = if mine.iter().any(|r| long_wait(&r.id)) {
                            YELLOW
                        } else {
                            MUTED
                        };
                        cell.set_symbol("░").set_fg(unusual.unwrap_or(color));
                    }
                    Doing::Prompt => {
                        cell.set_symbol("▒").set_fg(unusual.unwrap_or(BLUE));
                    }
                    Doing::Answer => {
                        // A filled background: block glyphs leave gaps
                        // between rows in many terminals.
                        let color = unusual.unwrap_or(CYAN);
                        cell.set_symbol(" ").set_fg(color).set_bg(color);
                    }
                }
            }
        }
    }
    if hidden > 0 {
        frame.render_widget(
            Paragraph::new(format!("+{hidden} more")).style(Style::default().fg(MUTED)),
            Rect::new(inner.x, inner.bottom() - 1, inner.width, 1),
        );
    }
    true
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
                format!(" {} active", count(active)),
                Style::default().fg(active_color),
            ),
            Span::styled(" · ", Style::default().fg(MUTED)),
            Span::styled(
                format!("{} waiting ", count(waiting)),
                Style::default().fg(waiting_color(queued)),
            ),
        ])
        .right_aligned();
        let active_line = Line::from(Span::styled(
            format!("{} active", count(active)),
            Style::default().fg(active_color),
        ));
        let waiting_line = Line::from(Span::styled(
            format!("{} waiting", count(waiting)),
            Style::default().fg(waiting_color(queued)),
        ));
        // Too narrow for the counts beside the name: they take the rows.
        if counts.width() + "queue".len() + 6 > usize::from(area.width) {
            let mut block = panel("queue", Tone::Cyan);
            let mut lines = vec![active_line.clone(), waiting_line.clone()];
            if area.height < 4 {
                // Too short for both rows: the waiting count on the edge.
                block = block.title_bottom(waiting_line);
                lines.pop();
            }
            if area.height < 3 {
                block = panel(&format!("queue {} active", count(active)), Tone::Cyan).title_bottom(
                    Line::from(Span::styled(
                        format!(" {} waiting ", count(waiting)),
                        Style::default().fg(waiting_color(queued)),
                    )),
                );
                lines.clear();
            }
            frame.render_widget(Paragraph::new(lines).block(block), area);
            return;
        }
        let block = panel("queue", Tone::Cyan).title(counts);
        let inner = block.inner(area);
        frame.render_widget(block, area);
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
    let plot = panel_area(
        frame,
        area,
        "queue",
        if narrow {
            String::new()
        } else {
            format!("{} active · {} waiting ", count(active), count(waiting))
        },
        subtitle,
        None,
    );
    if plot.height < 2 || plot.width <= label_width {
        return;
    }
    let legend_width = usize::from(area.width.saturating_sub(if narrow { 2 } else { 4 }));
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
    frame.render_widget(
        Paragraph::new(legend),
        // Keep the legend in the bottom border so a six-row panel still has
        // three plot rows: the 0, 1 and 2 levels must remain distinguishable.
        Rect::new(
            area.x + if narrow { 1 } else { 2 },
            area.bottom() - 1,
            area.width.saturating_sub(if narrow { 2 } else { 4 }),
            1,
        ),
    );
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
