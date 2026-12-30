// SPDX-License-Identifier: MIT
//! What frames every view: the key bar, help, and the session summary.
use crate::app::App;
use crate::cache_impact;
use crate::theme::{centered_box, centered_rect, modal_block, CYAN, DIM, MUTED, PANEL};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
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

/// Fewest columns of a summary bar's label, the gap after the longest
/// one, and the narrowest and widest bar.
const BAR_LABEL: usize = 14;
const BAR_LABEL_GAP: usize = 3;
const BAR_CELLS: std::ops::RangeInclusive<usize> = 12..=36;

/// The label column the summary's bars share: the longest label and a gap,
/// so `watched 1h 12m` and `requests 3` start their bars in one column.
pub(crate) fn summary_label(rows: &[crate::run::Row]) -> usize {
    rows.iter()
        .filter_map(|row| row.bar.as_ref())
        .map(|bar| bar.label.chars().count() + BAR_LABEL_GAP)
        .max()
        .unwrap_or(0)
        .max(BAR_LABEL)
}

/// One line of the session summary: where it is parts of a whole and
/// `width` holds it, the whole as a bar (`requests 3  ▂▂▂▂▄▄  prompt 85% ·
/// answer 15%`) in the sessions panel's marks and colours; else its words.
/// `label` is the label column, from `summary_label`.
pub(crate) fn summary_line(row: crate::run::Row, label: usize, width: usize) -> Line<'static> {
    let Some(bar) = row.bar else {
        return Line::from(row.text);
    };
    let room = width.saturating_sub(label + 3 + bar.words.chars().count());
    if room < *BAR_CELLS.start() {
        return Line::from(row.text);
    }
    let mut spans = vec![Span::raw(format!("{:<label$}", bar.label))];
    spans.extend(crate::phase_bar::share_spans(
        bar.parts,
        bar.whole,
        room.min(*BAR_CELLS.end()),
    ));
    spans.push(Span::styled(
        format!("   {}", bar.words),
        Style::default().fg(MUTED),
    ));
    Line::from(spans)
}

impl App {
    /// Whether the selected panel is the sessions panel: the queue's panel,
    /// while the runtime lists its requests.
    pub(crate) fn shows_conversations(&self) -> bool {
        self.charts.focused == crate::chart_navigation::Chart::Queue
            && crate::operator_charts::lists_requests(&self.collector.operator_history)
    }

    pub(crate) fn draw_controls(&self, frame: &mut Frame, area: Rect) {
        frame.render_widget(Block::default().style(Style::default().bg(PANEL)), area);
        let sep = || Span::styled(" · ", Style::default().fg(DIM));
        let key_style = Style::default().fg(Color::White);
        let label_style = Style::default().fg(MUTED);
        let help = Line::from(vec![
            Span::styled("d", key_style),
            Span::styled(
                if self.diagnostics_open {
                    " close"
                } else {
                    " diagnostics"
                },
                label_style,
            ),
            sep(),
            Span::styled("?", key_style),
            Span::styled(" help", label_style),
            sep(),
            Span::styled("q", key_style),
            Span::styled(" quit ", label_style),
        ]);
        let available = usize::from(area.width).saturating_sub(help.width());
        let mut line = Line::from(Span::styled(
            if self.diagnostics_open {
                " diagnostics".into()
            } else if self.tab == 0
                && (self.serving_stats()
                    || (self.charts.expanded && self.charts.serving && self.has_serving_metrics()))
                && self.charts.focused == crate::chart_navigation::Chart::Prompt
            {
                format!(" {} serving", self.collector.current.llm_provider)
            } else if self.tab == 0 && self.shows_conversations() {
                // Live requests and queue strip share this panel while the
                // runtime lists individual requests.
                " requests · queue".into()
            } else if self.tab == 0 {
                format!(
                    " {} · {}×",
                    if self.charts.focused == crate::chart_navigation::Chart::GpuPower
                        && !self.shows_gpu_power()
                    {
                        "GPU temperature"
                    } else {
                        self.charts.focused.label()
                    },
                    self.charts.zoom(self.charts.focused)
                )
            } else if self.tab == 1 {
                " processes".into()
            } else if self.tab == 2 {
                " journal".into()
            } else if self.tab == 3 {
                " advisor".into()
            } else {
                " settings".into()
            },
            Style::default().fg(CYAN),
        ));
        let mouse_hint = (
            "m",
            if self.mouse_capture {
                "select"
            } else {
                "enable mouse"
            },
        );
        let mut hints = if self.diagnostics_open {
            vec![
                ("↑↓", "scroll"),
                ("PgUp/Dn", "page"),
                ("Tab", "view"),
                ("Space", if self.paused { "resume" } else { "pause" }),
                mouse_hint,
            ]
        } else {
            let resizing = self.resizing();
            let on_border = !resizing.is_empty();
            // What a drag does there, with the arrows drawn on the border.
            let columns = resizing.iter().any(|split| split.moves_horizontally());
            let rows = resizing.iter().any(|split| !split.moves_horizontally());
            let resize_hint = match (rows, columns) {
                (true, true) => ("drag", "to resize rows and columns · double-click resets"),
                (false, true) => ("drag ◀▶", "to resize columns · double-click resets"),
                _ => ("drag ↕", "to resize rows · double-click resets"),
            };
            // Whether the layout differs from the built-in one: borders
            // dragged, or a dashboard hidden. Over a border it says what `L`
            // would undo; on the Overview the key is shown whatever the
            // layout is, since a key you have to remember is a key that is
            // not there when you need it.
            let arranged =
                !self.charts.arrangement.get().is_default() || !self.panels().is_default();
            match self.tab {
                // Over a border, what it does there.
                0 if on_border && arranged => vec![resize_hint, ("L", "resets all")],
                0 if on_border => vec![resize_hint],
                0 => vec![
                    ("b", "limits"),
                    (
                        "Enter",
                        if self.charts.expanded {
                            "restore"
                        } else {
                            "expand"
                        },
                    ),
                    ("i", "inspect"),
                    ("L", "reset layout"),
                    ("↑↓←→", "chart"),
                    ("+/−", "zoom"),
                    ("Space", if self.paused { "resume" } else { "pause" }),
                    ("Tab", "view"),
                    mouse_hint,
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
                    ("i", "inspect"),
                    ("Tab", "view"),
                    ("r", "reset"),
                    ("Space", if self.paused { "resume" } else { "pause" }),
                ],
                3 => vec![
                    ("f", "workload fit"),
                    ("↑↓", "parameter"),
                    ("←→", "adjust"),
                    ("0", "reset"),
                    ("PgUp/Dn", "tips"),
                    ("Tab", "view"),
                ],
                _ if self.settings.editing.is_some() => {
                    vec![("Enter", "save"), ("Esc", "cancel")]
                }
                _ => vec![
                    ("↑↓", "select"),
                    (
                        "Enter",
                        match self.settings.field().kind {
                            crate::settings::Kind::Toggle { .. } => "toggle",
                            crate::settings::Kind::Choice { .. } => "choose",
                            _ => "edit",
                        },
                    ),
                    ("x", "default"),
                    ("PgUp/Dn", "section"),
                    ("Tab", "view"),
                ],
            }
        };
        if self.tab == 0
            && self.charts.expanded
            && self.charts.focused == crate::chart_navigation::Chart::Gpu
            && self.collector.current.has_gpu_details()
            && !self.diagnostics_open
        {
            if self.multi_gpu() {
                hints.insert(0, ("[ ]", "GPU"));
            }
            if !self.collector.current.no_runtime() || self.shows_runtime_disk() {
                hints.insert(
                    0,
                    (
                        "t",
                        if self.gpu_sensors {
                            "workload"
                        } else {
                            "sensors"
                        },
                    ),
                );
            }
        }
        if self.tab == 0 && self.inference_cursor_enabled() && !self.diagnostics_open {
            hints.insert(0, ("[,] [.]", "history"));
            if self.paused {
                hints.retain(|h| h.0 != "Space");
                hints.insert(0, ("Space", "resume"));
            }
        }
        // Even a narrow footer needs to show how to get border drags back.
        if !self.mouse_capture {
            hints.sort_by_key(|(key, _)| *key != "m");
        }
        for (key, label) in hints.into_iter().filter(|(key, _)| !key.is_empty()) {
            let divider = sep();
            let key = Span::styled(key, key_style);
            let label = Span::styled(format!(" {label}"), label_style);
            if line.width() + divider.width() + key.width() + label.width() < available {
                line.spans.extend([divider, key, label]);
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
    /// The run's lines in words, as the exit summary prints them.
    pub(crate) fn summary_lines(&self) -> Vec<String> {
        self.summary_rows()
            .into_iter()
            .map(|row| row.text)
            .collect()
    }

    /// The run's lines: what it amounted to, the change worth making first.
    pub(crate) fn summary_rows(&self) -> Vec<crate::run::Row> {
        let sample = &self.collector.current;
        let saved = sample.llm_watched_cached_tokens.and_then(|cached| {
            cache_impact::saved_seconds(
                cached,
                cache_impact::prefill_speed(&self.collector.prefill_history, sample),
            )
        });
        let mut lines = crate::run::rows(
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
            lines.splice(at..at, section.into_iter().map(crate::run::Row::from));
        }
        lines
    }

    /// What limits this server (`b`): each finding's title and cost, what
    /// was measured, the step it supports and how it was measured, ranked
    /// by cost. The arrows scroll a list longer than the panel.
    pub(crate) fn draw_limits(&self, frame: &mut Frame, area: Rect) {
        let popup_width = if area.width < 110 {
            (area.width * 96 / 100).max(20)
        } else {
            (area.width * 76 / 100).min(112)
        };
        let inner_width = usize::from(popup_width.saturating_sub(4)).max(16);
        let limits = crate::limits::of(&self.collector);
        let mut text: Vec<Line> = Vec::new();
        if limits.is_empty() {
            // The Journal's slowdowns are said even before a finding is
            // ranked: the two must not disagree.
            let offline = self.collector.current.no_runtime();
            let lead = crate::limits::unranked_line(&self.collector.run).unwrap_or_else(|| {
                if offline {
                    "No runtime detected."
                } else {
                    "No limits measured yet."
                }
                .into()
            });
            for line in hanging("", &lead, inner_width) {
                text.push(Line::from(Span::styled(
                    line,
                    Style::default().fg(Color::White),
                )));
            }
            text.push(Line::from(""));
            let hint = if offline {
                "Start a runtime. Close this panel and press d to check the connection."
            } else {
                "Run a few requests. When mlxtop has enough samples, each finding shows its cost and what to try."
            };
            for line in hanging("", hint, inner_width) {
                text.push(Line::from(Span::styled(line, Style::default().fg(MUTED))));
            }
        }
        let mut work = limits
            .iter()
            .filter(|limit| limit.wait_share.is_none())
            .filter_map(|limit| limit.lost_s);
        // A lone estimate has no peer to scale against.
        let max_work = work.next().filter(|_| work.next().is_some());
        for (index, limit) in limits.iter().enumerate() {
            let heading = Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD);
            let color = if limit.wait_share.is_some() {
                CYAN
            } else {
                crate::theme::YELLOW
            };
            let mut head = Line::from(Span::styled(
                format!("{}. {}", index + 1, limit.title),
                heading,
            ));
            if !limit.cost.is_empty() {
                let cost = Span::styled(limit.cost.clone(), Style::default().fg(color));
                if head.width() + 3 + cost.width() > inner_width {
                    text.push(head);
                    head = Line::from(Span::raw("   "));
                } else {
                    head.spans
                        .push(Span::styled(" · ", Style::default().fg(DIM)));
                }
                head.spans.push(cost);
            }
            text.push(head);
            // Waits accumulate per request. Work is compared only to work.
            let meter = if let Some(share) = limit.wait_share {
                Some((share, format!("{:.0}% of request time", 100.0 * share)))
            } else {
                limit
                    .lost_s
                    .zip(max_work)
                    .map(|(lost, largest)| (lost / largest, "relative work lost".into()))
            };
            if let Some((share, label)) = meter {
                let width = inner_width.saturating_sub(5 + label.len()).min(28);
                let mut bar = vec![Span::raw("   ")];
                bar.extend(crate::theme::stipple_meter(share * 100.0, width, color));
                bar.push(Span::styled(
                    format!("  {label}"),
                    Style::default().fg(MUTED),
                ));
                text.push(Line::from(bar));
            }
            // Each part wrapped under its own start, so a long sentence
            // keeps its place under the finding.
            for (lead, body, color) in [
                ("   ", limit.what.clone(), Color::White),
                ("   → ", limit.step.clone(), CYAN),
                ("   measured ", limit.measured.clone(), MUTED),
            ] {
                for line in hanging(lead, &body, inner_width) {
                    text.push(Line::from(Span::styled(line, Style::default().fg(color))));
                }
            }
            if index + 1 < limits.len() {
                text.push(Line::from(""));
            }
        }
        let max_height = if area.width < 110 {
            area.height * 84 / 100
        } else {
            area.height * 76 / 100
        }
        .max(6);
        let desired_height = (text.len() as u16 + 4).clamp(7, max_height);
        let popup = centered_box(popup_width, desired_height, area);
        frame.render_widget(Clear, popup);
        let block = modal_block(
            Line::from(Span::styled(
                " what limits this server ",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            DIM,
        );
        let inner = block.inner(popup);
        let keys = if text.len() > usize::from(inner.height) {
            " ↑↓ scroll · Home/End jump · Esc close "
        } else {
            " Esc close "
        };
        let block = block.title_bottom(Line::from(Span::styled(keys, Style::default().fg(MUTED))));
        frame.render_widget(block, popup);
        let content = Rect::new(
            inner.x + 1,
            inner.y,
            inner.width.saturating_sub(2),
            inner.height,
        );
        // Never scrolled past its last line.
        let last = text.len().saturating_sub(usize::from(content.height)) as u16;
        self.limits_max_scroll.set(last);
        let scroll = self.limits_scroll.min(last);
        let total = text.len();
        frame.render_widget(Paragraph::new(text).scroll((scroll, 0)), content);
        crate::theme::render_scrollbar(
            frame,
            Rect::new(popup.x, inner.y, popup.width, inner.height),
            total,
            usize::from(content.height),
            usize::from(scroll),
        );
    }
    pub(crate) fn draw_summary(&self, frame: &mut Frame, area: Rect) {
        let popup_width = if area.width < 100 {
            (area.width * 96 / 100).max(20)
        } else {
            (area.width * 72 / 100).min(104)
        };
        let rows = self.summary_rows();
        let label = summary_label(&rows);
        let inner_width = usize::from(popup_width.saturating_sub(4)).max(16);
        let rendered: Vec<Line> = rows
            .into_iter()
            .map(|row| summary_line(row, label, inner_width))
            .collect();
        let max_height = if area.width < 100 {
            area.height * 84 / 100
        } else {
            area.height * 74 / 100
        }
        .max(6);
        // Allow extra rows for wrapped prose lines.
        let wrapped_rows: usize = rendered
            .iter()
            .map(|line| line.width().div_ceil(inner_width).max(1))
            .sum();
        let desired_height = (wrapped_rows as u16 + 4).clamp(7, max_height);
        let popup = centered_box(popup_width, desired_height, area);
        frame.render_widget(Clear, popup);
        let block = modal_block(
            Line::from(Span::styled(
                " Session summary ",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            DIM,
        )
        .title_bottom(Line::from(Span::styled(
            " any key closes ",
            Style::default().fg(MUTED),
        )));
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        let content = Rect::new(
            inner.x + 1,
            inner.y,
            inner.width.saturating_sub(2),
            inner.height,
        );
        frame.render_widget(Paragraph::new(rendered).wrap(Wrap { trim: false }), content);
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
                "◆ CONTROLS",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from("1–5             Overview / Processes / Journal / Advisor / Settings"),
            Line::from("d               diagnostics and runtime setup · i  inspect history"),
            Line::from("u               session summary · b  what limits this server"),
            Line::from("Tab / Shift-Tab next / previous view"),
            Line::from("Space / p       pause or resume · m  mouse / select text"),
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
                Line::from("L               reset the layout to the default"),
                Line::from("x / X           hide this dashboard / show all"),
                Line::from("Shift-↑↓        newer / older prompt"),
                Line::from("Home / End      newest / oldest prompt"),
                Line::from("PgUp / PgDn     move by ten requests"),
                Line::from(if self.collector.current.has_discrete_gpus() {
                    "g GPU details   [ / ] select previous / next GPU card"
                } else if self.collector.current.apple_gpu() {
                    "g GPU details   t switches workload and sensor histories"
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
                Line::from("↑↓              pick parameter (Quant, Context, KV, Users, Engine)"),
                Line::from("←→ / Enter      adjust the selected parameter live"),
                Line::from("w / c / k / n   jump straight to quant, context, KV cache, or users"),
                Line::from("[ / ] or e      switch inference engine (17 supported)"),
                Line::from("0 / a           reset to live engine and defaults"),
                Line::from("PgUp / PgDn     scroll engine parameter advice"),
            ],
            4 => vec![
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
        let block = modal_block(
            Line::from(Span::styled(
                " help ",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            DIM,
        )
        .title_bottom(Line::from(Span::styled(
            " ? / h / Esc closes ",
            Style::default().fg(MUTED),
        )));
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        frame.render_widget(
            Paragraph::new(text).wrap(Wrap { trim: true }),
            Rect::new(
                inner.x + 1,
                inner.y,
                inner.width.saturating_sub(2),
                inner.height,
            ),
        );
    }
}
