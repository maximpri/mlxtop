// SPDX-License-Identifier: MIT
//! What frames every view: the key bar, help, and the session summary.
use crate::app::App;
use crate::cache_impact;
use crate::theme::{centered_rect, CYAN, MUTED, PANEL, PANEL_RAISED};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

/// `body` after `lead`, wrapped at words to `width` columns, the lines
/// after the first indented to where the body began.
pub(crate) fn hanging(lead: &str, body: &str, width: usize) -> Vec<String> {
    let indent = " ".repeat(lead.chars().count());
    let room = width.saturating_sub(indent.len()).max(8);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in body.split_whitespace() {
        let fits = line.is_empty() || line.chars().count() + 1 + word.chars().count() <= room;
        if !fits {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| format!("{}{line}", if index == 0 { lead } else { &indent }))
        .collect()
}

impl App {
    /// Whether the selected panel is the sessions panel: the queue's panel,
    /// while the runtime lists its requests.
    pub(crate) fn shows_conversations(&self) -> bool {
        self.charts.focused == crate::chart_navigation::Chart::Queue
            && crate::operator_charts::lists_requests(&self.collector.operator_history)
    }

    pub(crate) fn draw_controls(&self, frame: &mut Frame, area: Rect) {
        frame.render_widget(
            Block::default().style(Style::default().bg(PANEL_RAISED)),
            area,
        );
        let help = Line::from(vec![
            Span::styled(
                " d",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if self.diagnostics_open {
                    " close "
                } else {
                    " diagnostics "
                },
                Style::default().fg(MUTED),
            ),
            Span::styled(
                " ?",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" help ", Style::default().fg(MUTED)),
            Span::styled(
                " q",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" quit ", Style::default().fg(MUTED)),
        ]);
        let available = usize::from(area.width).saturating_sub(help.width());
        let mut line = Line::from(Span::styled(
            if self.diagnostics_open {
                " Diagnostics ".into()
            } else if self.tab == 0 && self.shows_conversations() {
                // The queue's panel holds the sessions and the queue under
                // them while the runtime lists its requests. The sessions
                // are on their own ten-minute axis, which the charts' zoom
                // does not touch.
                " sessions · queue ".into()
            } else if self.tab == 0 {
                format!(
                    " {} · {}× ",
                    self.charts.focused.label(),
                    self.charts.zoom(self.charts.focused)
                )
            } else if self.tab == 1 {
                " Processes ".into()
            } else if self.tab == 2 {
                " Journal ".into()
            } else {
                " Settings ".into()
            },
            Style::default().fg(CYAN),
        ));
        let hints = if self.diagnostics_open {
            vec![
                ("↑↓", "scroll"),
                ("PgUp/Dn", "page"),
                ("Tab", "view"),
                ("Space", if self.paused { "resume" } else { "pause" }),
            ]
        } else {
            let resizing = self.resizing();
            let on_border = !resizing.is_empty();
            // What a drag does there, with the arrows drawn on the border.
            let columns = resizing
                .iter()
                .any(|split| matches!(split, crate::overview_layout::Split::Column(_)));
            let rows = resizing
                .iter()
                .any(|split| !matches!(split, crate::overview_layout::Split::Column(_)));
            let resize_hint = match (rows, columns) {
                (true, true) => ("drag", "to resize rows and columns · double-click resets"),
                (false, true) => ("drag ◀▶", "to resize columns · double-click resets"),
                _ => ("drag ↕", "to resize rows · double-click resets"),
            };
            // While the panels are arranged by hand, the key that puts them
            // back is on the footer; with the built-in arrangement it has
            // nothing to do and stays in the help.
            let arranged = !self.charts.arrangement.get().is_default();
            match self.tab {
                // Over a border, what it does there.
                0 if on_border && arranged => vec![resize_hint, ("L", "resets all")],
                0 if on_border => vec![resize_hint],
                0 => vec![
                    (
                        "Enter",
                        if self.charts.expanded {
                            "restore"
                        } else {
                            "expand"
                        },
                    ),
                    // Empty unless the panels are arranged by hand.
                    if arranged {
                        ("L", "reset layout")
                    } else {
                        ("", "")
                    },
                    // Empty unless a dashboard is hidden: the key that
                    // brings them all back.
                    if self.panels().is_default() {
                        ("", "")
                    } else {
                        ("X", "show all")
                    },
                    ("↑↓←→", "chart"),
                    ("+/−", "zoom"),
                    ("Tab", "view"),
                    ("Space", if self.paused { "resume" } else { "pause" }),
                    ("Shift+↑↓", "requests"),
                    ("{ / }", "interval"),
                ],
                1 => vec![
                    ("↑↓", "select"),
                    ("s", "sort"),
                    ("/", "filter"),
                    ("Tab", "view"),
                    ("Space", if self.paused { "resume" } else { "pause" }),
                ],
                2 => vec![
                    ("↑↓", "scroll"),
                    ("f", "filter"),
                    ("Tab", "view"),
                    ("r", "reset"),
                    ("Space", if self.paused { "resume" } else { "pause" }),
                ],
                _ if self.settings.editing.is_some() => {
                    vec![("Enter", "save"), ("Esc", "cancel")]
                }
                _ => vec![
                    ("↑↓", "select"),
                    ("Enter", "edit"),
                    ("x", "default"),
                    ("Tab", "view"),
                ],
            }
        };
        for (key, label) in hints.into_iter().filter(|(key, _)| !key.is_empty()) {
            let key = Span::styled(
                format!(" {key}"),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            );
            let label = Span::styled(format!(" {label} "), Style::default().fg(MUTED));
            if line.width() + key.width() + label.width() <= available {
                line.spans.extend([key, label]);
            }
        }
        frame.render_widget(
            Paragraph::new(line),
            Rect::new(area.x, area.y, available as u16, 1),
        );
        frame.render_widget(
            Paragraph::new(help),
            Rect::new(
                area.x + available as u16,
                area.y,
                area.width - available as u16,
                1,
            ),
        );
    }
    /// The run's lines: what it amounted to, the change worth making first.
    pub(crate) fn summary_lines(&self) -> Vec<String> {
        let sample = &self.collector.current;
        let saved = sample.llm_watched_cached_tokens.and_then(|cached| {
            cache_impact::saved_seconds(
                cached,
                cache_impact::prefill_speed(&self.collector.prefill_history, sample),
            )
        });
        let mut lines = crate::run::lines(
            &self.collector.run,
            &self.collector.request_history,
            sample,
            saved,
        );
        // What limited the run, ranked, right under how long it was
        // watched: the change worth making is the one at the top.
        let limits = crate::limits::of(&self.collector);
        if !limits.is_empty() {
            let mut section = vec!["What limits this server (b for the full list):".to_owned()];
            section.extend(crate::limits::text_lines(&limits));
            let at = 1.min(lines.len());
            lines.splice(at..at, section);
        }
        lines
    }

    /// What limits this server (`b`): each finding's title and cost, what
    /// was measured, the step it supports and how it was measured, ranked
    /// by cost. The arrows scroll a list longer than the panel.
    pub(crate) fn draw_limits(&self, frame: &mut Frame, area: Rect) {
        let popup = if area.width < 110 {
            centered_rect(96, 84, area)
        } else {
            centered_rect(76, 72, area)
        };
        frame.render_widget(Clear, popup);
        let block = Block::default()
            .borders(Borders::ALL)
            .title(Span::styled(
                " what limits this server ",
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ))
            .title_bottom(" ↑↓ scroll · any other key closes ")
            .border_style(Style::default().fg(CYAN))
            .style(Style::default().bg(PANEL));
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        let limits = crate::limits::of(&self.collector);
        let mut text: Vec<Line> = Vec::new();
        if limits.is_empty() {
            text.push(Line::from(Span::styled(
                "Nothing has limited this server so far.",
                Style::default().fg(Color::White),
            )));
            text.push(Line::from(""));
            text.push(Line::from(Span::styled(
                "Findings appear once the session has measured them: answers slowed by weights read from disk, requests waiting for the model, memory pressure, prompts that lost their cache, heat, and what answers side by side cost each other.",
                Style::default().fg(MUTED),
            )));
        }
        for (index, limit) in limits.iter().enumerate() {
            let mut head = vec![Span::styled(
                format!("{}. {}", index + 1, limit.title),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )];
            if !limit.cost.is_empty() {
                head.push(Span::styled(" · ", Style::default().fg(MUTED)));
                head.push(Span::styled(
                    limit.cost.clone(),
                    Style::default().fg(crate::theme::YELLOW),
                ));
            }
            text.push(Line::from(head));
            // Each part wrapped under its own start, so a long sentence
            // keeps its place under the finding.
            let width = usize::from(inner.width);
            for (lead, body, color) in [
                ("   ", limit.what.clone(), Color::White),
                ("   → ", limit.step.clone(), CYAN),
                ("   measured ", limit.measured.clone(), MUTED),
            ] {
                for line in hanging(lead, &body, width) {
                    text.push(Line::from(Span::styled(line, Style::default().fg(color))));
                }
            }
            text.push(Line::from(""));
        }
        // Never scrolled past its last line.
        let last = text.len().saturating_sub(usize::from(inner.height)) as u16;
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .scroll((self.limits_scroll.min(last), 0)),
            inner,
        );
    }
    pub(crate) fn draw_summary(&self, frame: &mut Frame, area: Rect) {
        let popup = if area.width < 100 {
            centered_rect(96, 80, area)
        } else {
            centered_rect(70, 60, area)
        };
        frame.render_widget(Clear, popup);
        let block = Block::default()
            .borders(Borders::ALL)
            .title(" Session summary ")
            .title_bottom(" any key closes ")
            .border_style(Style::default().fg(CYAN))
            .style(Style::default().bg(PANEL));
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        frame.render_widget(
            Paragraph::new(
                self.summary_lines()
                    .into_iter()
                    .map(Line::from)
                    .collect::<Vec<_>>(),
            )
            .wrap(Wrap { trim: false }),
            inner,
        );
    }
    pub(crate) fn draw_help(&self, frame: &mut Frame, area: Rect) {
        let popup = if area.width < 120 || area.height < 36 {
            // A short terminal keeps every key line: the layout keys and the
            // dashboard keys are all of them.
            centered_rect(94, 96, area)
        } else {
            centered_rect(60, 58, area)
        };
        frame.render_widget(Clear, popup);
        let mut text = vec![
            Line::from(Span::styled(
                "CONTROLS",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from("1 / 2 / 3 / 4   Overview / Processes / Journal / Settings"),
            Line::from("d               diagnostics and runtime setup"),
            Line::from("u               session summary · b  what limits this server"),
            Line::from("Tab / Shift-Tab next / previous view"),
            Line::from("Space / p       pause or resume"),
            Line::from("r               reset history, chart zoom and alarm"),
            Line::from("{ / }           change refresh interval (1–60s)"),
            Line::from("a               acknowledge critical system alarm"),
            Line::from("q / Ctrl-C      quit; Esc asks first · ? / h closes help"),
            Line::from(""),
        ];
        text.extend(match self.tab {
            0 => vec![
                Line::from("Arrow keys      select a neighboring chart"),
                Line::from("+ / - / wheel   zoom (time series linked); 0 reset"),
                Line::from("Enter / Esc     enlarge / restore chart"),
                Line::from("Mouse click     select chart; double / right-click enlarge"),
                Line::from("Drag a border   resize panels; double-click it resets"),
                Line::from("Ctrl/Alt-arrows widen, narrow, heighten, shorten the chart"),
                Line::from("L               reset the panels' layout to the default"),
                Line::from("x / X           hide this dashboard / show all"),
                Line::from("Shift-↑↓        newer / older prompt"),
                Line::from("Home / End      newest / oldest prompt"),
                Line::from("PgUp / PgDn     move by ten requests"),
                Line::from(if self.collector.current.has_discrete_gpus() {
                    "[ / ] GPUs      select previous / next GPU card"
                } else {
                    ""
                }),
            ],
            1 => vec![
                Line::from("↑↓ / PgUp/PgDn  select process / move ten rows"),
                Line::from("Home / End      first / last process"),
                Line::from("s               cycle RSS / CPU / PID / name sort"),
                Line::from("f or /          filter processes; c clears filter"),
            ],
            3 => vec![
                Line::from("↑↓ / Home / End select a setting"),
                Line::from("Enter           edit, or toggle on / off"),
                Line::from("x / Delete      reset to the default"),
                Line::from("Esc             cancel an edit"),
            ],
            _ => vec![
                Line::from("↑↓ / PgUp/PgDn  newer / older events"),
                Line::from("Home / End      newest / oldest event"),
                Line::from("f / [ / ]       cycle event filters"),
            ],
        });
        frame.render_widget(
            Paragraph::new(text).wrap(Wrap { trim: true }).block(
                Block::default()
                    .title(" HELP ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(CYAN))
                    .style(Style::default().bg(PANEL)),
            ),
            popup,
        );
    }
}
