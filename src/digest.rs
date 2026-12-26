// SPDX-License-Identifier: MIT
//! The digest: what matters most, as lines, on a terminal too small for
//! the dashboard's charts.
//!
//! Below the dashboard's minimum size its panels do not fit. Saying only so
//! would tell the user nothing about the model they came to watch, so the
//! digest is one column, the most important first, as many lines as there
//! are rows, each cut at a whole field to the width:
//!
//! 1. the verdict, and its advice where rows allow;
//! 2. the speeds now, each conversation's own where the runtime gives them;
//! 3. a line per conversation: its letter, context, what it is doing, and its
//!    speed or how long it has waited;
//! 4. what memory models still have, and the pressure level;
//! 5. the GPU, the KV cache and whether paging can slow the model;
//! 6. from `CHART_FROM_ROWS` rows, small histories of generation and GPU
//!    load, then the newest Journal rows;
//! 7. on the last row, the keys that act here.
//!
//! Under `MIN_WIDTH`×`MIN_HEIGHT` only the verdict is drawn.
use crate::app::App;
use crate::diagnosis;
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::formatting::{compact_tokens, duration_label, pressure_state_label};
use crate::memory_headroom::{left_for, limit_room, Left};
use crate::theme::{modal_block, BACKGROUND, BLUE, CYAN, DIM, MUTED, YELLOW};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;
use std::collections::VecDeque;

/// The dashboard's charts need this many columns and rows; smaller, the
/// digest is drawn. 22 rows is where each Overview row still has its
/// designed floor (host six, prompt load seven, throughput four, under the
/// tabs, the runtime strip, the verdict's two rows and the keys), so a
/// terminal of 80×24 with a tmux status line, 80×23, keeps its charts.
pub(crate) const DASHBOARD_MIN_WIDTH: u16 = 72;
pub(crate) const DASHBOARD_MIN_HEIGHT: u16 = 22;
/// With the cards' table above the charts, the rows it takes more.
pub(crate) const DASHBOARD_MIN_HEIGHT_CARDS: u16 = 24;

/// Smaller than this, the verdict alone.
const MIN_WIDTH: u16 = 30;
const MIN_HEIGHT: u16 = 6;
/// The small histories need this many rows on screen, and take three each.
const CHART_FROM_ROWS: u16 = 14;
const CHART_ROWS: u16 = 3;
/// Two small histories sit side by side from this width.
const CHARTS_ABREAST: u16 = 60;
/// Columns a small history's name and reading take at its left.
const CHART_GUTTER: u16 = 6;
/// One field of a digest line. Fields are joined in order; when the line
/// is too long for the width the fields with the highest `rank` go first,
/// whole and together (every conversation's speed or none), never cut mid-word.
/// Rank 0 always stays.
struct Field {
    /// What separates it from the field before it.
    lead: &'static str,
    spans: Vec<Span<'static>>,
    rank: u8,
}

impl Field {
    fn new(lead: &'static str, rank: u8, spans: Vec<Span<'static>>) -> Self {
        Self { lead, spans, rank }
    }

    fn text(lead: &'static str, rank: u8, text: impl Into<String>, color: Color) -> Self {
        Self::new(
            lead,
            rank,
            vec![Span::styled(text.into(), Style::default().fg(color))],
        )
    }

    fn width(&self) -> usize {
        self.spans.iter().map(Span::width).sum()
    }
}

/// `fields` as one line no wider than `width`: the least important fields
/// dropped until it fits. A lone rank-0 field longer than the width is left
/// for the frame to clip.
fn fitted(mut fields: Vec<Field>, width: usize) -> Line<'static> {
    let measure = |fields: &[Field]| {
        fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                field.width()
                    + if index == 0 {
                        0
                    } else {
                        Line::from(field.lead).width()
                    }
            })
            .sum::<usize>()
    };
    while measure(&fields) > width {
        // The least important fields go first, all of a rank together.
        let Some(worst) = fields.iter().map(|field| field.rank).max() else {
            break;
        };
        if worst == 0 {
            break;
        }
        fields.retain(|field| field.rank != worst);
    }
    let mut line = Line::default();
    for (index, field) in fields.into_iter().enumerate() {
        if index > 0 {
            line.spans
                .push(Span::styled(field.lead, Style::default().fg(DIM)));
        }
        line.spans.extend(field.spans);
    }
    line
}

/// A line's name at its left, muted: `gen `, `memory `, `GPU `.
fn name(text: &'static str) -> Span<'static> {
    Span::styled(text, Style::default().fg(MUTED))
}

fn white(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(Color::White))
}

/// What a conversation's state reads as, and its colour. A state this view does
/// not know (one a later version adds) is shown in its own words, yellow if
/// it is a kind of waiting.
fn state_words(state: &str) -> (String, Color) {
    match state {
        "answering" => ("answering".into(), CYAN),
        "reading_prompt" => ("reading prompt".into(), BLUE),
        // As the sessions panel says it: no request of it in the server.
        "client_turn" => ("idle".into(), MUTED),
        other => {
            let words = other.replace('_', " ");
            let color = if words.starts_with("waiting") || words.starts_with("stalled") {
                YELLOW
            } else {
                Color::White
            };
            (words, color)
        }
    }
}

impl App {
    /// The smallest terminal the dashboard's charts are drawn on, in
    /// columns and rows.
    pub(crate) fn dashboard_minimum(&self) -> (u16, u16) {
        (
            DASHBOARD_MIN_WIDTH,
            if self.collector.current.has_discrete_gpus() {
                DASHBOARD_MIN_HEIGHT_CARDS
            } else {
                DASHBOARD_MIN_HEIGHT
            },
        )
    }

    /// Whether `area` is too small for the dashboard, so the digest is drawn.
    pub(crate) fn too_small_for_charts(&self, area: Rect) -> bool {
        let (width, height) = self.dashboard_minimum();
        area.width < width || area.height < height
    }

    /// The verdict as the dashboard's first assessment row says it, in
    /// fields: its icon and title, then its evidence, so a narrow terminal
    /// drops whole clauses instead of cutting a word. A first clause wider
    /// than `width` on its own is cut at a word, with `…`.
    fn digest_verdict(&self, finding: &diagnosis::Finding, width: usize) -> Vec<Field> {
        let bold = |text: String, color: Color| {
            vec![Span::styled(
                text,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )]
        };
        // A verdict on the last sample would read as current; it is not.
        if self.sampler_disconnected {
            let red = Tone::Red.color();
            return vec![
                Field::new(" · ", 0, bold("✖ Sampling stopped".into(), red)),
                Field::new(" · ", 1, bold("restart mlxtop".into(), red)),
                Field::new(" · ", 2, bold("details in the log".into(), red)),
            ];
        }
        // A critical alarm leads, as it takes the assessment's rows on the
        // dashboard: what it is, and the key that acknowledges it.
        if let Some(alert) = &self.alert {
            return vec![
                Field::new(
                    " ",
                    0,
                    bold(format!("⚠ {}", alert.state), Tone::Red.color()),
                ),
                Field::new(" ", 2, bold(alert.summary.clone(), Color::White)),
                Field::text(" · ", 1, "a acknowledge", MUTED),
                Field::text(" · ", 3, format!("raised {}", alert.time), MUTED),
            ];
        }
        let icon = match finding.tone {
            Tone::Green => '✓',
            Tone::Yellow => '▲',
            Tone::Red => '✖',
            _ => '●',
        };
        let color = finding.tone.color();
        let mut fields = Vec::new();
        for (index, part) in finding.title.split(" · ").enumerate() {
            fields.push(if index == 0 {
                let lead = format!("{icon} {}", if self.paused { "PAUSED · " } else { "" });
                let room = width.saturating_sub(Line::from(lead.as_str()).width());
                Field::new(
                    " · ",
                    0,
                    bold(
                        format!("{lead}{}", crate::diagnostics_view::fit_words(part, room)),
                        color,
                    ),
                )
            } else {
                Field::new(" · ", (index as u8).min(4), bold(part.to_owned(), color))
            });
        }
        // A healthy verdict needs no supporting numbers.
        if finding.tone != Tone::Green && !finding.evidence.is_empty() {
            for part in finding.evidence.split(" · ") {
                fields.push(Field::text(" · ", 5, part.to_owned(), MUTED));
            }
        }
        fields
    }

    /// The speeds now: `gen live 126.5 tok/s · A 48 · C 78 · prefill last
    /// 1250.2 tok/s`, as the generation and prefill charts' titles read.
    fn digest_speeds(&self) -> Vec<Field> {
        // Wide enough for the titles' fullest wording.
        let wide = Rect::new(0, 0, 200, 1);
        let mut fields = Vec::new();
        let generation = self.chart_reading(
            wide,
            &self.collector.generation_history,
            ChartMetric::Generation,
        );
        for (index, part) in generation.split(" · ").enumerate() {
            if index == 0 {
                fields.push(Field::new(
                    " · ",
                    0,
                    vec![name("gen "), white(part.to_owned())],
                ));
                continue;
            }
            // A conversation's own speed, its letter in its colour; an age or
            // another qualifier otherwise.
            let spans = match part.split_once(' ') {
                Some((letter, speed))
                    if letter.chars().all(|c| c.is_ascii_uppercase()) && !letter.is_empty() =>
                {
                    vec![
                        Span::styled(
                            letter.to_owned(),
                            Style::default()
                                .fg(crate::conversations::color(letter))
                                .add_modifier(Modifier::BOLD),
                        ),
                        white(format!(" {speed}")),
                    ]
                }
                _ => vec![Span::styled(part.to_owned(), Style::default().fg(MUTED))],
            };
            fields.push(Field::new(" · ", 3, spans));
        }
        let prefill =
            self.chart_reading(wide, &self.collector.prefill_history, ChartMetric::Prefill);
        for (index, part) in prefill.split(" · ").enumerate() {
            fields.push(if index == 0 {
                Field::new(" · ", 1, vec![name("prefill "), white(part.to_owned())])
            } else {
                Field::text(" · ", 4, part.to_owned(), MUTED)
            });
        }
        fields
    }

    /// A line per conversation, in letter order: `A 93.7k answering 48
    /// tok/s`, `C 43.9k reading prompt 95% · 54s`, `E 34.2k idle 4s`. The
    /// state is the export's, so a state added there shows here in
    /// its own words; the time beside a request that is not answering yet is
    /// how long it has been in the server before its first token.
    fn digest_conversations(&self) -> Vec<Vec<Field>> {
        let sample = &self.collector.current;
        let history = &self.collector.request_history;
        let now = sample
            .llm_observed_at
            .unwrap_or_else(std::time::SystemTime::now);
        crate::export::ClientConversation::all(sample, history)
            .into_iter()
            .map(|conversation| {
                // Owned, so this reads the same whatever the export keeps
                // the state as.
                let state = conversation.state.to_string();
                let state = state.as_str();
                let (words, color) = state_words(state);
                let tracked = history.conversations.conversations.iter().find(|tracked| {
                    tracked.letter.as_deref() == Some(conversation.letter.as_str())
                });
                // Its requests in the server now, with their history entries.
                let running: Vec<_> = sample
                    .llm_requests
                    .iter()
                    .filter(|request| !request.completed)
                    .filter_map(|request| {
                        let entry = history.entry_for(request)?;
                        (entry.conversation.is_some()
                            && entry.conversation == tracked.map(|t| t.id))
                        .then_some((request, entry))
                    })
                    .collect();
                let mut fields = vec![
                    Field::new(
                        " ",
                        0,
                        vec![Span::styled(
                            conversation.letter.clone(),
                            Style::default()
                                .fg(crate::conversations::color(&conversation.letter))
                                .add_modifier(Modifier::BOLD),
                        )],
                    ),
                    Field::text(" ", 3, compact_tokens(conversation.context_tokens), MUTED),
                    Field::new(
                        " ",
                        0,
                        vec![Span::styled(
                            words,
                            Style::default().fg(color).add_modifier(Modifier::BOLD),
                        )],
                    ),
                ];
                match state {
                    "answering" => {
                        let speed = running
                            .iter()
                            .filter(|(request, _)| !request.queued && request.prefilled.is_none())
                            .filter_map(|(request, _)| request.output_tps)
                            .filter(|speed| speed.is_finite() && *speed > 0.0)
                            .reduce(f64::max);
                        if let Some(speed) = speed {
                            fields.push(Field::new(
                                " ",
                                1,
                                vec![white(format!("{speed:.0} tok/s"))],
                            ));
                        }
                    }
                    "client_turn" => {
                        let idle = tracked
                            .and_then(|tracked| now.duration_since(tracked.last_active).ok())
                            .map_or(0.0, |idle| idle.as_secs_f64());
                        fields.push(Field::text(" ", 1, duration_label(idle), MUTED));
                    }
                    _ => {
                        // Reading, waiting, or a state added later: how far
                        // the prompt is, and how long before a first token.
                        let waiting: Vec<_> = running
                            .iter()
                            .filter(|(request, _)| request.queued || request.prefilled.is_some())
                            .collect();
                        let progress = waiting
                            .iter()
                            .filter(|(request, _)| request.prompt > 0)
                            .filter_map(|(request, _)| {
                                request
                                    .prefilled
                                    .map(|done| done.min(request.prompt) * 100 / request.prompt)
                            })
                            .max();
                        if let Some(percent) = progress.filter(|_| state == "reading_prompt") {
                            fields.push(Field::new(
                                " ",
                                2,
                                vec![Span::styled(
                                    format!("{percent}%"),
                                    Style::default().fg(color),
                                )],
                            ));
                        }
                        let elapsed = waiting
                            .iter()
                            .map(|(_, entry)| entry.timing.first_token())
                            .fold(0.0_f64, f64::max);
                        if elapsed >= 1.0 {
                            fields.push(Field::text(" · ", 1, duration_label(elapsed), color));
                        }
                    }
                }
                fields
            })
            .collect()
    }

    /// The conversations in one line, where there is a row for no more:
    /// `5 sessions · 2 answering · 1 reading prompt`.
    fn digest_conversation_counts(&self) -> Vec<Field> {
        let sample = &self.collector.current;
        let conversations =
            crate::export::ClientConversation::all(sample, &self.collector.request_history);
        let mut fields = vec![Field::new(
            " · ",
            0,
            vec![white(format!(
                "{} session{}",
                conversations.len(),
                if conversations.len() == 1 { "" } else { "s" }
            ))],
        )];
        let mut seen: Vec<(String, Color, usize)> = Vec::new();
        for conversation in &conversations {
            let state = conversation.state.to_string();
            if state == "client_turn" {
                continue;
            }
            // One word a state here: `reading`, not `reading prompt`.
            let (words, color) = state_words(&state);
            let word = match state.as_str() {
                "reading_prompt" => "reading".to_owned(),
                _ => words,
            };
            match seen.iter_mut().find(|(known, _, _)| *known == word) {
                Some(entry) => entry.2 += 1,
                None => seen.push((word, color, 1)),
            }
        }
        // What waits leads, then what reads, then what answers: the last
        // to be dropped is the one a person most needs to know of.
        let order = |color: &Color| match *color {
            YELLOW => 0,
            BLUE => 1,
            CYAN => 3,
            _ => 2,
        };
        seen.sort_by_key(|(_, color, _)| order(color));
        for (index, (word, color, count)) in seen.into_iter().enumerate() {
            fields.push(Field::text(
                " · ",
                1 + index as u8,
                format!("{count} {word}"),
                color,
            ));
        }
        fields
    }

    /// With no conversation to name: the runtime's own counts, while it has
    /// requests in it.
    fn digest_requests(&self) -> Option<Vec<Field>> {
        let sample = &self.collector.current;
        if !sample.llm_fresh() {
            return None;
        }
        let active = sample.llm_active_requests.unwrap_or(0);
        let waiting = sample.llm_waiting_requests.unwrap_or(0);
        (active + waiting > 0).then(|| {
            let mut fields = vec![Field::new(
                " · ",
                0,
                vec![name("requests "), white(format!("{active} active"))],
            )];
            if sample.llm_waiting_requests.is_some() {
                fields.push(Field::text(
                    " · ",
                    1,
                    format!("{waiting} waiting"),
                    if waiting > 0 { YELLOW } else { MUTED },
                ));
            }
            fields
        })
    }

    /// What memory models still have before the machine pages or swaps, as
    /// the memory panel's headline says it, and the pressure level. Short
    /// of width the headline keeps its number and gives up words.
    fn digest_memory(&self, width: usize) -> Vec<Field> {
        let sample = &self.collector.current;
        let tone = sample.pressure_tone.color();
        let memory = sample.gpu_memory();
        let size = crate::formatting::bytes;
        let (wordings, color): (Vec<String>, Color) = match left_for(sample, memory) {
            Some(Left::OverLimit(over)) => (
                vec![format!("over GPU limit by {}", size(over))],
                Tone::Red.color(),
            ),
            Some(Left::ToLimit(room)) => (
                vec![
                    format!("{} for models · GPU limit", size(room)),
                    format!("{} to GPU limit", size(room)),
                ],
                Color::White,
            ),
            Some(Left::Ram(room)) => (
                vec![
                    format!("{} for models before swapping", size(room)),
                    format!("{} before swapping", size(room)),
                ],
                Color::White,
            ),
            None => (vec![sample.memory_use_label()], Color::White),
        };
        // The fullest wording that fits, with the line's name where that
        // fits too; the shortest when none does.
        let named = wordings.iter().map(|wording| (true, wording.as_str()));
        let bare = wordings.iter().map(|wording| (false, wording.as_str()));
        let (with_name, wording) = named
            .chain(bare)
            .find(|(with_name, wording)| {
                Line::from(*wording).width() + usize::from(*with_name) * 7 <= width
            })
            .unwrap_or((false, wordings.last().map_or("", String::as_str)));
        let mut spans = Vec::new();
        if with_name {
            spans.push(name("memory "));
        }
        spans.push(Span::styled(wording.to_owned(), Style::default().fg(color)));
        let mut fields = vec![Field::new(" · ", 0, spans)];
        fields.push(Field::new(
            " · ",
            1,
            vec![
                name("pressure "),
                Span::styled(pressure_state_label(sample), Style::default().fg(tone)),
            ],
        ));
        // Where RAM is the cap, the GPU limit's larger room.
        if let (Some(Left::Ram(ram)), Some(limit)) =
            (left_for(sample, memory), limit_room(sample, memory))
        {
            if limit > ram {
                fields.push(Field::text(
                    " · ",
                    2,
                    format!("GPU limit allows {}", crate::formatting::bytes(limit)),
                    MUTED,
                ));
            }
        }
        fields
    }

    /// The GPU's load in its grade and its power, the KV cache's hit rate,
    /// and whether paging can slow the model.
    fn digest_host(&self) -> Vec<Field> {
        let sample = &self.collector.current;
        let wide = Rect::new(0, 0, 200, 1);
        let mut fields = Vec::new();
        if let Some(g) = sample
            .gpus
            .get(self.gpu_selected)
            .filter(|_| self.multi_gpu())
        {
            let load = g
                .utilization
                .map_or_else(|| "—".into(), |v| format!("{v}%"));
            fields.push(Field::text(
                " · ",
                0,
                format!("GPU {} {load}", g.index),
                CYAN,
            ));
            if let Some(v) = g.limits.power_mw {
                fields.push(Field::text(
                    " · ",
                    2,
                    crate::ioreport::watts_label(v),
                    MUTED,
                ));
            }
            if let Some(c) = g.temperature {
                fields.push(Field::text(
                    " · ",
                    2,
                    self.temperature_unit.format(c),
                    self.thresholds.gpu_temp_tone(c).color(),
                ));
            }
            if let Some(v) = g.memory_percent() {
                fields.push(Field::text(" · ", 3, format!("VRAM {v}%"), MUTED));
            }
        } else {
            let load = self.collector.gpu_history.back();
            fields.push(Field::new(
                " · ",
                0,
                vec![
                    name("GPU "),
                    Span::styled(
                        self.chart_reading(wide, &self.collector.gpu_history, ChartMetric::Gpu),
                        Style::default()
                            .fg(load.map_or(MUTED, |point| point.tone.color()))
                            .add_modifier(Modifier::BOLD),
                    ),
                ],
            ));
            if let Some(power) = self
                .collector
                .gpu_power_history
                .back()
                .and_then(|point| point.value)
            {
                fields.push(Field::new(
                    " · ",
                    3,
                    vec![white(crate::ioreport::watts_label(power))],
                ));
            }
        }
        // The hit rate while the runtime reports one at all.
        let cache = self.chart_reading(wide, &self.collector.cache_history, ChartMetric::Cache);
        let value = cache
            .split(" · ")
            .next()
            .unwrap_or(&cache)
            .trim_start_matches("hit ")
            .to_owned();
        if value != "—" {
            let tone = self
                .collector
                .cache_history
                .iter()
                .rev()
                .find(|point| point.value.is_some())
                .map_or(MUTED, |point| point.tone.color());
            fields.push(Field::new(
                " · ",
                1,
                vec![
                    name("KV cache "),
                    Span::styled(value, Style::default().fg(tone)),
                ],
            ));
        }
        if sample.vm_available {
            let paging = self.paging_verdict();
            let (verdict, tone) = (paging.text(), paging.tone);
            // The cause first; what it means for memory after it.
            for (index, part) in verdict.split(" · ").enumerate() {
                fields.push(Field::text(
                    " · ",
                    if index == 0 { 2 } else { 4 },
                    part.to_owned(),
                    tone.color(),
                ));
            }
        }
        fields
    }

    /// One small history: its name and reading in a gutter at the left,
    /// a stepped line beside them, the newest at the right.
    fn digest_chart(
        &self,
        frame: &mut Frame,
        area: Rect,
        title: &'static str,
        reading: String,
        history: &VecDeque<ChartPoint>,
        metric: ChartMetric,
    ) {
        if area.width <= CHART_GUTTER + 2 || area.height == 0 {
            return;
        }
        frame.render_widget(
            Paragraph::new(Span::styled(title, Style::default().fg(MUTED))),
            Rect::new(area.x, area.y, CHART_GUTTER, 1),
        );
        if area.height > 1 {
            let color = history.back().map_or(MUTED, |point| point.tone.color());
            frame.render_widget(
                Paragraph::new(Span::styled(reading, Style::default().fg(color))),
                Rect::new(area.x, area.y + 1, CHART_GUTTER, 1),
            );
        }
        let plot = Rect::new(
            area.x + CHART_GUTTER,
            area.y,
            area.width - CHART_GUTTER,
            area.height,
        );
        for x in plot.x..plot.right() {
            frame.buffer_mut()[(x, plot.bottom() - 1)]
                .set_symbol("─")
                .set_fg(DIM);
        }
        self.draw_sparkline(frame, plot, history, metric);
    }

    /// The newest Journal rows the Overview's preview would show, one line
    /// each: time, kind, what happened.
    fn digest_journal(&self, rows: usize, width: usize) -> Vec<Line<'static>> {
        self.collector
            .signals
            .iter()
            .rev()
            .filter(|event| event.preview)
            .take(rows)
            .map(|event| {
                let mut line = Line::from(vec![
                    Span::styled(format!("{} ", event.time), Style::default().fg(MUTED)),
                    Span::styled(
                        format!("{} ", event.state),
                        Style::default()
                            .fg(event.tone.color())
                            .add_modifier(Modifier::BOLD),
                    ),
                ]);
                // A row that fits keeps its spacing; a longer one gives up
                // its column padding, then its last words, for `…`.
                let room = width.saturating_sub(line.width());
                let summary = if Line::from(event.summary.as_str()).width() <= room {
                    event.summary.clone()
                } else {
                    let squeezed = event
                        .summary
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    crate::diagnostics_view::fit_words(&squeezed, room)
                };
                line.spans.push(white(summary));
                line
            })
            .collect()
    }

    /// The keys that act in the digest, and the size the charts need.
    fn digest_hints(&self) -> Vec<Field> {
        let key = |text: &'static str| {
            Span::styled(
                text,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
        };
        let label = |text: String| Span::styled(text, Style::default().fg(MUTED));
        let mut hints = vec![
            Field::new(" · ", 0, vec![key("q"), label(" quit".into())]),
            Field::new(
                " · ",
                1,
                vec![
                    key("Space"),
                    label(if self.paused { " resume" } else { " pause" }.into()),
                ],
            ),
            Field::new(
                " · ",
                2,
                vec![label({
                    let (width, height) = self.dashboard_minimum();
                    format!("charts from {width}×{height}")
                })],
            ),
            Field::new(" · ", 3, vec![key("?"), label(" help".into())]),
        ];
        if self.multi_gpu() {
            hints.push(Field::new(" · ", 1, vec![key("[ ]"), label(" GPU".into())]));
        }
        hints
    }

    /// What runs, for the last row's right end: the runtime and its model,
    /// or the model alone, whichever fits in `room`.
    fn digest_identity(&self, room: usize) -> Option<Span<'static>> {
        let sample = &self.collector.current;
        if matches!(sample.llm_provider.as_str(), "not detected" | "none") {
            return None;
        }
        let model = sample.llm_model.clone();
        let full = format!("{} · {model}", crate::formatting::llm_runtime_label(sample));
        [full, model]
            .into_iter()
            .find(|text| !text.is_empty() && Line::from(text.as_str()).width() <= room)
            .map(|text| Span::styled(text, Style::default().fg(MUTED)))
    }

    /// The digest: see the module's description.
    pub(crate) fn draw_digest(&self, frame: &mut Frame, area: Rect) {
        frame.render_widget(
            Block::default().style(Style::default().bg(BACKGROUND)),
            area,
        );
        if area.is_empty() {
            return;
        }
        let finding = diagnosis::assess_overview(&self.collector);
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            // The verdict alone, from the first cell: no room for a margin.
            frame.render_widget(
                Paragraph::new(fitted(
                    self.digest_verdict(&finding, usize::from(area.width)),
                    usize::from(area.width),
                )),
                Rect::new(area.x, area.y, area.width, 1),
            );
            return;
        }
        // One column inside a cell's margin, as the dashboard's strips have.
        let column = Rect::new(area.x + 1, area.y, area.width - 2, area.height);
        let width = usize::from(column.width);
        // The last row is the keys; the rest is planned top down.
        let body = area.height - 1;
        let mut lines: Vec<Line<'static>> = Vec::new();

        // The lines that are always there: speeds, memory, GPU and cache.
        let fixed = 3u16;
        let mut left = body.saturating_sub(1 + fixed);
        // Conversations: each its line; short of rows, the most there is room
        // for and how many more; with one row, their counts.
        let conversations = self.digest_conversations();
        let mut conversation_lines: Vec<Line<'static>> = Vec::new();
        if conversations.is_empty() {
            if let Some(requests) = self.digest_requests().filter(|_| left > 0) {
                conversation_lines.push(fitted(requests, width));
            }
        } else if conversations.len() <= usize::from(left) {
            conversation_lines.extend(
                conversations
                    .into_iter()
                    .map(|fields| fitted(fields, width)),
            );
        } else if left >= 2 {
            let shown = usize::from(left) - 1;
            let hidden = conversations.len() - shown;
            conversation_lines.extend(
                conversations
                    .into_iter()
                    .take(shown)
                    .map(|fields| fitted(fields, width)),
            );
            conversation_lines.push(Line::from(Span::styled(
                format!("+{hidden} more"),
                Style::default().fg(MUTED),
            )));
        } else if left == 1 {
            conversation_lines.push(fitted(self.digest_conversation_counts(), width));
        }
        left -= conversation_lines.len() as u16;

        // The verdict's advice, where a row is left for it.
        let recovery = self
            .collector
            .recovery_line()
            .filter(|_| !finding.actionable);
        let advice = !self.sampler_disconnected
            && self.alert.is_none()
            && (!finding.next.is_empty() || recovery.is_some());
        let verdict_rows = if advice && left > 0 { 2 } else { 1 };
        left -= verdict_rows - 1;

        lines.push(fitted(self.digest_speeds(), width));
        lines.extend(conversation_lines);
        lines.push(fitted(self.digest_memory(width), width));
        lines.push(fitted(self.digest_host(), width));
        // Reserve the histories before adding optional engine readings.
        // On a narrow terminal the GPU fits below generation when there
        // are six rows. A blank separator costs less than either plot.
        let abreast = area.width >= CHARTS_ABREAST;
        let chart_rows = if area.height < CHART_FROM_ROWS || left < CHART_ROWS {
            0
        } else if !abreast && left >= 2 * CHART_ROWS {
            2 * CHART_ROWS
        } else {
            CHART_ROWS
        };
        left -= chart_rows;
        if left > 0 {
            let readings = self
                .collector
                .run
                .engine_readings(&self.collector.current, false);
            let fields: Vec<_> = readings
                .into_iter()
                .enumerate()
                .filter(|(_, part)| Line::from(part.as_str()).width() <= width)
                .map(|(index, part)| Field::text(" · ", index as u8, part, CYAN))
                .collect();
            if !fields.is_empty() {
                lines.push(fitted(fields, width));
                left -= 1;
            }
        }

        let spacer = u16::from(chart_rows > 0 && left > 0);
        left -= spacer;
        // The newest Journal rows take what is left, after a blank row
        // where there is one to spare.
        let journal_gap = u16::from(left >= 2 && self.collector.signals.iter().any(|e| e.preview));
        let journal = self.digest_journal(usize::from(left - journal_gap), width);

        frame.render_widget(
            Paragraph::new(fitted(self.digest_verdict(&finding, width), width)),
            Rect::new(column.x, area.y, column.width, 1),
        );
        if verdict_rows > 1 {
            crate::diagnostics_view::advice(
                frame,
                Rect::new(area.x, area.y + 1, area.width, 1),
                &finding,
                recovery.as_deref(),
            );
        }
        let mut y = area.y + verdict_rows;
        let text_rows = lines.len() as u16;
        frame.render_widget(
            Paragraph::new(lines),
            Rect::new(column.x, y, column.width, text_rows),
        );
        y += text_rows + spacer;
        if chart_rows > 0 {
            let generation = self
                .collector
                .generation_history
                .back()
                .and_then(|point| point.value)
                .map_or_else(
                    || "—".to_owned(),
                    |value| format!("{:.0}/s", value as f64 / 10.0),
                );
            let gpu = self
                .collector
                .gpu_history
                .back()
                .and_then(|point| point.value)
                .map_or_else(|| "—".to_owned(), |value| format!("{value}%"));
            let (first, second) = if abreast {
                let half = column.width / 2;
                (
                    Rect::new(column.x, y, half.saturating_sub(1), CHART_ROWS),
                    Some(Rect::new(
                        column.x + half + 1,
                        y,
                        column.width - half - 1,
                        CHART_ROWS,
                    )),
                )
            } else {
                (
                    Rect::new(column.x, y, column.width, CHART_ROWS),
                    (chart_rows > CHART_ROWS)
                        .then(|| Rect::new(column.x, y + CHART_ROWS, column.width, CHART_ROWS)),
                )
            };
            self.digest_chart(
                frame,
                first,
                "gen",
                generation,
                &self.collector.generation_history,
                ChartMetric::Generation,
            );
            if let Some(second) = second {
                if self.multi_gpu() {
                    self.gpu_lanes(frame, second, crate::gpu_series::Metric::Load);
                } else {
                    self.digest_chart(
                        frame,
                        second,
                        "GPU",
                        gpu,
                        &self.collector.gpu_history,
                        ChartMetric::Gpu,
                    );
                }
            }
            y += chart_rows;
        }
        if !journal.is_empty() {
            y += journal_gap;
            let rows = journal.len() as u16;
            frame.render_widget(
                Paragraph::new(journal),
                Rect::new(column.x, y, column.width, rows),
            );
        }
        // The last row: the keys at the left, what runs at the right where
        // it fits beside them.
        let hints = fitted(self.digest_hints(), width);
        let used = hints.width();
        let last = Rect::new(column.x, area.bottom() - 1, column.width, 1);
        frame.render_widget(Paragraph::new(hints), last);
        if let Some(identity) = self.digest_identity(width.saturating_sub(used + 3)) {
            let identity_width = identity.width() as u16;
            frame.render_widget(
                Paragraph::new(identity),
                Rect::new(last.right() - identity_width, last.y, identity_width, 1),
            );
        }
    }

    /// `?` in the digest: the keys that act there.
    pub(crate) fn draw_digest_help(&self, frame: &mut Frame, area: Rect) {
        let (columns, rows) = self.dashboard_minimum();
        let text = vec![
            Line::from("Space / p   pause or resume"),
            Line::from("i           inspect history"),
            Line::from("q / Ctrl-C  quit; Esc asks first"),
            Line::from("? / h       close help"),
            Line::from(""),
            Line::from(Span::styled(
                format!(
                    "The charts and the other views need {columns}×{rows} cells; this terminal has {}×{}.",
                    area.width, area.height
                ),
                Style::default().fg(MUTED),
            )),
        ];
        let width = area.width.min(46);
        let height = area.height.min(9);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(text)
                .wrap(ratatui::widgets::Wrap { trim: true })
                .block(modal_block(
                    Line::from(Span::styled(
                        " help ",
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    )),
                    DIM,
                )),
            popup,
        );
    }
}
