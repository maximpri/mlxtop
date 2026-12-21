// SPDX-License-Identifier: MIT
//! The Journal: the Overview's recent events and the full, filterable view.
use crate::app::App;
use crate::domain::{RequestMarks, SignalEvent};
use crate::formatting::{compact_label, compact_tokens, telemetry_age};
use crate::phase_bar::{cached_spans, phase_spans};
use crate::theme::{draw_canvas_panel, heading_span, render_scrollbar, DIM, MUTED};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

/// Columns the preview keeps for a row's tag: every tag fits, so none is
/// cut with an ellipsis.
pub(crate) const TAG_WIDTH: usize = 13;

/// A row's tag as the Journal shows it. The host states with long names are
/// told by a shorter one, in the preview and the full Journal alike, so the
/// tag column fits every row whole; what the state is stays in the summary.
pub(crate) fn journal_tag(state: &str) -> &str {
    match state {
        "COMPRESSION ACTIVE" => "COMPRESSION",
        "MEMORY BOTTLENECK" => "MEMORY FULL",
        "SWAP THRASHING" => "SWAP THRASH",
        "PAGE-IN RECOVERY" => "PAGE-IN",
        other => other,
    }
}

/// Cells of the bar for the share of a prompt the cache held.
const CACHE_CELLS: usize = 8;
/// Cells of the bar for where a request's time went, and of the shorter
/// one a narrower Journal draws.
const PHASE_CELLS: [usize; 2] = [16, 8];
/// The column a request's time starts in, past its prompt and answer.
const TIME_COLUMN: usize = 50;

/// A request's row with its numbers as bars: the share of the prompt the
/// cache held (green on the computed blue, as the prompt load chart) and
/// where its time went (waiting, prompt, answer, as the sessions panel),
/// its length against `top`, the slowest request shown. The words keep the
/// exact figures. `None` where `room` columns do not hold it: the caller
/// draws the row's words alone.
pub(crate) fn request_row(marks: &RequestMarks, top: f64, room: usize) -> Option<Line<'static>> {
    let white = Style::default().fg(Color::White);
    let mut words = Vec::new();
    if let Some(cached) = marks.cached {
        words.push(format!(
            "{}% cached",
            cached.min(marks.prompt) * 100 / marks.prompt.max(1)
        ));
    }
    if !marks.tail.is_empty() {
        words.push(marks.tail.clone());
    }
    let head = format!("{:<5} {:>6}  ", marks.name, compact_tokens(marks.prompt));
    let words = format!(" {}", words.join(" · "));
    let left = head.chars().count() + CACHE_CELLS + words.chars().count();
    let mut spans = vec![Span::styled(head, white)];
    match marks.cached {
        Some(cached) => spans.extend(cached_spans(cached, marks.prompt, CACHE_CELLS)),
        None => spans.push(Span::raw(" ".repeat(CACHE_CELLS))),
    }
    spans.push(Span::styled(words, white));
    let Some(timing) = marks.timing.filter(|timing| timing.total() > 0.0) else {
        return (left <= room).then(|| Line::from(spans));
    };
    let label = crate::collector::timing_label(&timing);
    let column = left.max(TIME_COLUMN);
    let cells = PHASE_CELLS
        .into_iter()
        .find(|cells| column + 2 + cells + 2 + label.chars().count() <= room)?;
    spans.push(Span::raw(" ".repeat(column - left + 2)));
    spans.extend(phase_spans(
        [timing.waited(), timing.prefill, timing.decode],
        top,
        cells,
    ));
    spans.push(Span::styled(format!("  {label}"), white));
    Some(Line::from(spans))
}

/// Keep each reading and its unit on the same line when a request cannot
/// fit its bars. A field wider than the entire column still needs word wrap.
fn request_lines(event: &SignalEvent, room: usize) -> Option<Vec<String>> {
    event.request.as_ref()?;
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut width = 0;
    for field in event.summary.split(" · ") {
        let size = Line::from(field).width();
        if size > room {
            return None;
        }
        if !line.is_empty() {
            if width + 3 + size <= room {
                line.push_str(" · ");
                width += 3;
            } else {
                lines.push(std::mem::take(&mut line));
                width = 0;
            }
        }
        line.push_str(field);
        width += size;
    }
    lines.push(line);
    Some(lines)
}

/// The longest time among `events`' finished requests: what a full bar is.
fn slowest<'a>(events: impl Iterator<Item = &'a SignalEvent>) -> f64 {
    events
        .filter_map(|event| event.request.as_ref()?.timing)
        .map(|timing| timing.total())
        .fold(0.0, f64::max)
}

impl App {
    pub(crate) fn draw_signal_log(&self, frame: &mut Frame, area: Rect) {
        // Changes, and only the finished requests that stand out: the rest
        // are in the full Journal, and the footer counts them.
        let shown: Vec<_> = self
            .collector
            .signals
            .iter()
            .filter(|event| event.preview)
            .collect();
        let hidden = self.collector.signals.len() - shown.len();
        let requests = self
            .collector
            .signals
            .iter()
            .filter(|event| !event.preview && matches!(event.state.as_str(), "DONE" | "PROMPT"))
            .count();
        let footer = (!self.collector.signals.is_empty()).then(|| {
            let event = if shown.len() == 1 { "event" } else { "events" };
            let mut count = format!("{} {event}", shown.len());
            if hidden > 0 {
                let request = if requests == 1 { "request" } else { "requests" };
                let more = match (requests, hidden - requests) {
                    (0, others) => format!(" · {others} more"),
                    (_, 0) => format!(" · {requests} more {request}"),
                    (_, 1) => format!(" · {requests} more {request} and 1 other event"),
                    (_, others) => {
                        format!(" · {requests} more {request} and {others} other events")
                    }
                };
                if count.len() + more.chars().count() + 4 <= usize::from(area.width) {
                    count.push_str(&more);
                } else {
                    count.push_str(&format!(" · {hidden} more"));
                }
            }
            Line::from(Span::styled(count, Style::default().fg(MUTED)))
        });
        let inner = draw_canvas_panel(
            frame,
            area,
            Line::from(heading_span("recent journal")),
            Some(Line::from(Span::styled(
                "3 full journal  ",
                Style::default().fg(MUTED),
            ))),
            footer,
        );
        if inner.is_empty() {
            return;
        }
        if shown.is_empty() {
            frame.render_widget(
                Paragraph::new(if hidden > 0 {
                    "No changes yet."
                } else {
                    "No events yet."
                })
                .style(Style::default().fg(MUTED))
                .wrap(Wrap { trim: true }),
                inner,
            );
            return;
        }
        // The tag column fits the longest tag showing: a tag is never cut.
        let tag_width = shown
            .iter()
            .map(|event| journal_tag(&event.state).chars().count())
            .max()
            .unwrap_or(0)
            .max(TAG_WIDTH) as u16;
        let message_x = inner.x + (11 + tag_width).min(inner.width);
        let message_width = inner.right().saturating_sub(message_x);
        let mut y = inner.y;
        // A full bar is the slowest of the rows that can show.
        let top = slowest(shown.iter().rev().take(usize::from(inner.height)).copied());
        for event in shown.into_iter().rev() {
            if y >= inner.bottom() || message_width == 0 {
                break;
            }
            let graphic = event
                .request
                .as_ref()
                .and_then(|marks| request_row(marks, top, usize::from(message_width)));
            let mut lines = Vec::new();
            let mut line = String::new();
            // A row that fits keeps its spacing: a finished request's time
            // stands in a column of its own. Only a longer one is rewrapped.
            let fits = graphic.is_some()
                || Line::from(event.summary.as_str()).width() <= usize::from(message_width);
            if fits {
                lines.push(event.summary.clone());
            }
            for word in event.summary.split_whitespace().filter(|_| !fits) {
                let next = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if Line::from(next.as_str()).width() > usize::from(message_width)
                    && !line.is_empty()
                {
                    lines.push(std::mem::take(&mut line));
                    line = compact_label(word, usize::from(message_width));
                } else {
                    line = compact_label(&next, usize::from(message_width));
                }
            }
            if !line.is_empty() {
                lines.push(line);
            }
            if lines.is_empty() {
                lines.push(String::new());
            }
            let height = lines.len().min(2).min(usize::from(inner.bottom() - y));
            if lines.len() > height {
                lines[height - 1] = format!(
                    "{}…",
                    compact_label(
                        &lines[height - 1],
                        usize::from(message_width).saturating_sub(1)
                    )
                );
            }
            frame.render_widget(
                Paragraph::new(event.time.as_str()).style(Style::default().fg(MUTED)),
                Rect::new(inner.x, y, 9, 1),
            );
            frame.render_widget(
                Paragraph::new(journal_tag(&event.state)).style(
                    Style::default()
                        .fg(event.tone.color())
                        .add_modifier(Modifier::BOLD),
                ),
                Rect::new(
                    inner.x + 10,
                    y,
                    tag_width.min(inner.width.saturating_sub(10)),
                    1,
                ),
            );
            frame.render_widget(
                Paragraph::new(match graphic {
                    Some(line) => vec![line],
                    None => lines
                        .into_iter()
                        .take(height)
                        .map(Line::from)
                        .collect::<Vec<_>>(),
                })
                .style(Style::default().fg(Color::White)),
                Rect::new(message_x, y, message_width, height as u16),
            );
            y += height as u16;
        }
    }
    pub(crate) fn draw_journal_events(&self, frame: &mut Frame, area: Rect) {
        let capacity = area.height.saturating_sub(2) as usize;
        let filtered_events = self.filtered_journal_events();
        // Rows wrap: count the rows each event takes, so the last page ends
        // at the oldest event and the title's range is what is shown.
        let inner = usize::from(area.width.saturating_sub(3)).max(1);
        // What is left of a row for its message, past the time and the tag.
        let room =
            |event: &SignalEvent| inner.saturating_sub(event.time.chars().count() + 2 + 16 + 5);
        let graphic = |event: &SignalEvent, top: f64| {
            event
                .request
                .as_ref()
                .and_then(|marks| request_row(marks, top, room(event)))
        };
        let rows = |event: &&crate::domain::SignalEvent| {
            // A request's row with its bars is one line.
            if graphic(event, 0.0).is_some() {
                return 1;
            }
            if let Some(lines) = request_lines(event, room(event)) {
                return lines.len();
            }
            let width = event.time.chars().count() + 2 + 16 + 5 + event.summary.chars().count();
            // Word wrap leaves part of a line empty; count conservatively.
            width.div_ceil((inner * 4 / 5).max(1)).max(1)
        };
        let newest_first: Vec<_> = filtered_events.iter().rev().collect();
        let fits = |events: &[&&crate::domain::SignalEvent]| {
            let mut used = 0;
            events
                .iter()
                .take_while(|event| {
                    used += rows(event);
                    used <= capacity
                })
                .count()
                .max(1)
        };
        let oldest: Vec<_> = newest_first.iter().rev().copied().collect();
        let max_scroll = newest_first.len().saturating_sub(fits(&oldest));
        self.journal_max_scroll.set(max_scroll);
        let scroll = self.journal_scroll.min(max_scroll);
        let shown = fits(&newest_first[scroll.min(newest_first.len())..]);
        // A full bar is the slowest of the rows on this page.
        let top = slowest(
            filtered_events
                .iter()
                .rev()
                .skip(scroll)
                .take(shown)
                .copied(),
        );
        let lines = filtered_events
            .iter()
            .rev()
            .skip(scroll)
            .take(shown)
            .flat_map(|event| {
                let mut spans = vec![
                    Span::styled(format!(" {} ", event.time), Style::default().fg(MUTED)),
                    Span::styled(
                        format!("{:<16}", journal_tag(&event.state)),
                        Style::default()
                            .fg(event.tone.color())
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("  │  ", Style::default().fg(DIM)),
                ];
                if let Some(line) = graphic(event, top) {
                    spans.extend(line.spans);
                    return vec![Line::from(spans)];
                }
                let messages = request_lines(event, room(event))
                    .unwrap_or_else(|| vec![event.summary.clone()]);
                let mut lines = Vec::with_capacity(messages.len());
                for message in messages {
                    if spans.is_empty() {
                        let indent = inner - room(event);
                        spans.push(Span::styled(
                            format!("{:>indent$}", "│  "),
                            Style::default().fg(DIM),
                        ));
                    }
                    spans.push(Span::styled(message, Style::default().fg(Color::White)));
                    lines.push(Line::from(std::mem::take(&mut spans)));
                }
                lines
            })
            .collect::<Vec<_>>();
        let text = if lines.is_empty() {
            Text::from(Line::from(Span::styled(
                " No events yet.",
                Style::default().fg(MUTED),
            )))
        } else {
            Text::from(lines)
        };
        // One heading covers the filter, the visible range and recency.
        // If everything fits, a second count adds no information.
        let filtered = filtered_events.len();
        let total = self.collector.signals.len();
        let mut range = self.journal_filter_label().to_owned();
        if shown < filtered {
            range.push_str(&format!(
                " · {}–{} of {filtered}",
                scroll + 1,
                scroll + shown
            ));
            if filtered != total {
                range.push_str(&format!(" · {total} total"));
            } else {
                range.push_str(" events");
            }
        } else if filtered != total {
            range.push_str(&format!(" · {filtered} of {total} events"));
        } else if total > 0 {
            range.push_str(&format!(
                " · {total} {}",
                if total == 1 { "event" } else { "events" }
            ));
        }
        let title = Line::from(vec![
            heading_span("journal"),
            Span::styled(format!("  {range}"), Style::default().fg(MUTED)),
        ]);
        let latest = filtered_events
            .last()
            .map(|event| {
                Line::styled(
                    format!("latest {} ", telemetry_age(Some(event.recorded_at))),
                    Style::default().fg(MUTED),
                )
            })
            .filter(|line| title.width() + line.width() + 7 <= usize::from(area.width));
        let content = draw_canvas_panel(frame, area, title, latest, None);
        frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), content);
        render_scrollbar(frame, content, filtered_events.len(), capacity, scroll);
    }
}
