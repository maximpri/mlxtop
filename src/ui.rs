// SPDX-License-Identifier: MIT
//! Rendering for Overview, Top, Journal and their overlays.
use crate::app::App;
use crate::chart_navigation::Chart;
use crate::chart_render::{
    bar_cells, chart_axis_label, chart_columns, chart_columns_for_plot, chart_display_value,
    chart_form, chart_scale, chart_stat_label, chart_stats_for_width, chart_window_label,
    draw_trace, normalize_chart_value, stretch_chart_columns, trace_point, ChartForm, TraceCell,
};
use crate::cli::VERSION;
use crate::domain::{ChartMetric, ChartPoint, Tone};
use crate::formatting::{activity_frame, spinner_frame, telemetry_age};
use crate::host::Platform;
use crate::theme::{
    draw_canvas_panel, heading_span, modal_block, stipple_meter, BLUE, CYAN, DIM, GREEN, MUTED,
    PANEL_RAISED, RED, UNUSUAL, YELLOW,
};
use crate::{drop_marks, gpu_dashboard, model_dashboard, operator_charts, request_dashboard};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Clear, Paragraph, Tabs, Wrap};
use ratatui::Frame;
use std::collections::VecDeque;
use std::time::Instant;

/// At 40 terminal rows there is room for both stacked host charts,
/// the full Requests card and eight or more rows of throughput.
const FULL_LAYOUT_ROWS: u16 = 35;
/// The runtime strip: one row, no box.
const OVERVIEW_INFO_HEIGHT: u16 = 1;

/// Allocate host, requests, throughput and Journal from terminal space
/// alone. Neither the first prompt nor a change of queue depth may move a
/// border, including the ones above and below the Requests panel.
pub(crate) fn default_rows(available: u16, compact: bool) -> [u16; 4] {
    if !compact && available >= FULL_LAYOUT_ROWS {
        return crate::overview_layout::apportion(
            available,
            crate::overview_layout::DEFAULT_ROWS,
            [11, 8, 8, 4],
        );
    }
    // Short terminals reserve enough space for the live request and rates.
    let journal = if compact {
        0
    } else {
        (available * 18 / 100).max(4)
    };
    let requests = if available >= 17 { 7 } else { 6 };
    let share = if compact { 40 } else { 30 };
    let remaining = available.saturating_sub(journal + requests);
    let host = (available * share / 100)
        .min(remaining.saturating_sub(4))
        .max(6);
    [host, requests, remaining.saturating_sub(host), journal]
}

/// The subtle close glyph drawn on a dashboard's top-right border when hovered.
pub(crate) const CLOSE_MARK: &str = "×";

/// The cell a dashboard's close mark is drawn in: the top border's last
/// cell before the corner, where a panel is wide enough to have one.
pub(crate) fn close_cell(area: Rect) -> Option<(u16, u16)> {
    (area.width >= 4 && area.height >= 1)
        .then(|| (area.right() - 2, area.y))
        .filter(|(x, _)| *x >= area.x)
}

/// The last `visible` samples of a per-sample history spread over `width`
/// plot columns, right-aligned, as every Overview chart's window is.
fn window_columns<T: Copy>(
    history: &VecDeque<Option<T>>,
    visible: usize,
    width: usize,
) -> Vec<Option<T>> {
    if visible == 0 || width == 0 {
        return Vec::new();
    }
    let start = history.len().saturating_sub(visible);
    let padding = visible - (history.len() - start);
    (0..width)
        .map(|column| {
            (column * visible / width)
                .checked_sub(padding)
                .and_then(|offset| history.get(start + offset).copied().flatten())
        })
        .collect()
}

/// `text` with trailing ` · ` fields dropped until it fits `room`: a field
/// goes whole, never cut mid-word. A single field longer than the room is
/// left for the frame to clip.
pub(crate) fn whole_fields(text: &str, room: usize) -> String {
    let mut kept = text;
    while kept.chars().count() > room {
        match kept.rsplit_once(" · ") {
            Some((rest, _)) => kept = rest,
            None => break,
        }
    }
    kept.to_owned()
}

/// What a chart's bars are made of, where the chart does not say: the
/// engine's weight reads among its disk traffic.
fn chart_legend(
    metric: ChartMetric,
    history: &VecDeque<ChartPoint>,
    visible: usize,
) -> Vec<Span<'static>> {
    let swatch = |glyph: &str, tone: Tone, label: &str| {
        [
            Span::styled(glyph.to_owned(), Style::default().fg(tone.color())),
            Span::styled(format!(" {label} "), Style::default().fg(MUTED)),
        ]
    };
    match metric {
        // The lanes name read and write themselves; a bar is blue while the
        // engine read weights, named only while the window holds any.
        ChartMetric::Disk
            if history
                .iter()
                .rev()
                .take(visible)
                .any(|point| point.tone == Tone::Blue) =>
        {
            swatch("█", Tone::Blue, "weights").to_vec()
        }
        _ => Vec::new(),
    }
}

/// The latest visible marked speed carries its own reason, even after the
/// live verdict has moved on. Do not attribute old bars to new work.
fn past_slowdown(
    history: &VecDeque<ChartPoint>,
    visible: usize,
    summary: &str,
    room: usize,
) -> Option<Line<'static>> {
    let mut marked = history
        .iter()
        .rev()
        .take(visible)
        .filter(|point| point.value.is_some() && point.tone == Tone::Unusual);
    let cause = marked.next()?.slowdown;
    let mixed = marked.any(|point| point.slowdown != cause);
    let reason = match cause {
        Some(crate::domain::CorrelationCause::None) => "cause unknown",
        Some(cause) => cause.label(),
        None => "",
    };
    let label = if mixed {
        "slowdowns · latest"
    } else {
        "earlier slowdown"
    };
    let short = if mixed { "slowdowns" } else { "slowdown" };
    let key = if reason.is_empty() {
        short.to_owned()
    } else if label.len() + reason.len() + 5 <= room {
        format!("{label} · {reason}")
    } else if !mixed && short.len() + reason.len() + 5 <= room {
        format!("{short} · {reason}")
    } else {
        short.to_owned()
    };
    // With an abbreviated rate in the title, keep the unit on the edge.
    let key = if summary.starts_with("tok/s") && room < "■ slowdown · tok/s".chars().count() {
        "slow".to_owned()
    } else {
        key
    };
    let mut line = Line::from(vec![
        Span::styled("■ ", Style::default().fg(UNUSUAL)),
        Span::styled(key, Style::default().fg(MUTED)),
    ]);
    if line.width() > room {
        return None;
    }
    let remaining = room.saturating_sub(line.width() + 3);
    let extra = whole_fields(summary, remaining);
    if !extra.is_empty() && Line::from(extra.as_str()).width() <= remaining {
        line.spans.push(Span::styled(
            format!(" · {extra}"),
            Style::default().fg(MUTED),
        ));
    }
    Some(line)
}

/// A bar that always stands on the baseline: a measured zero is the thinnest
/// sliver in its grade (a missing sample draws nothing), and any rate at all
/// is taller than that. Zero and a trickle then sit on one line instead of
/// at two heights.
fn baseline_bar(mut glyphs: Vec<char>, value: u64) -> Vec<char> {
    match (glyphs.as_slice(), value) {
        ([], 0) => glyphs.push('▁'),
        ([], _) => glyphs.push('▂'),
        (['▁'], rate) if rate > 0 => glyphs[0] = '▂',
        _ => {}
    }
    glyphs
}

/// `points` as bars across `area`, the newest at the right, `ceiling`
/// filling its height: each column in its sample's grade, `scale` mapping a
/// stored value to the one plotted (a percent metric's normalisation).
pub(crate) fn draw_bars(
    frame: &mut Frame,
    area: Rect,
    points: &[crate::chart_render::RenderPoint],
    ceiling: u64,
    scale: impl Fn(u64) -> u64,
) {
    if area.is_empty() {
        return;
    }
    let ceiling = ceiling.max(1);
    for (column, point) in points.iter().enumerate() {
        let Some(value) = point.value else {
            continue;
        };
        let value = scale(value);
        let display = (u128::from(value) * 100 / u128::from(ceiling)).min(100) as u64;
        let glyphs = baseline_bar(bar_cells(display, usize::from(area.height)), value);
        let color = point.tone.color();
        for (height, glyph) in glyphs.into_iter().enumerate() {
            let cell = &mut frame.buffer_mut()
                [(area.x + column as u16, area.bottom() - 1 - height as u16)];
            if glyph == '█' {
                cell.set_symbol(" ").set_bg(color);
            } else {
                cell.set_symbol(&glyph.to_string()).set_fg(color);
            }
        }
    }
}

/// How far back "now" reaches for the paging panel's title: what moved in
/// the last ten seconds, so a title does not come and go with every sample.
/// Whether a file-paging sample counted against memory: read or written
/// while memory was tight, at a rate its grade marks. Outside tight memory
/// the collector colours it blue (the file cache at work); a trickle under
/// the warning rate stays green.
pub(crate) fn counted_file_paging(point: &ChartPoint) -> bool {
    matches!(point.tone, Tone::Yellow | Tone::Red | Tone::Unusual)
}

pub(crate) const PAGING_NOW: std::time::Duration = std::time::Duration::from_secs(10);

/// The paging panel's verdict: what memory is doing now. The OS's pressure
/// level where it is not normal, then what moves and how fast; nothing of
/// either is `memory not tight`. The lanes keep what happened earlier.
pub(crate) struct PagingVerdict {
    /// The OS's level, `pressure watch` or `pressure critical`.
    pub(crate) level: Option<&'static str>,
    /// What moves now, with its rate: `compressing 865.6 MiB/s`.
    pub(crate) moving: Option<String>,
    /// The worst of the two.
    pub(crate) tone: Tone,
    /// The processes a compressor spike still recent moved, and the colour
    /// that spike is told in: the panel's bottom edge.
    pub(crate) who: Option<(String, Tone)>,
}

impl PagingVerdict {
    /// The title with room for all of it: `pressure watch · compressing
    /// 865.6 MiB/s`, one of the two, or `memory not tight`.
    pub(crate) fn text(&self) -> String {
        match (self.level, &self.moving) {
            (Some(level), Some(moving)) => format!("{level} · {moving}"),
            (Some(level), None) => level.to_owned(),
            (None, Some(moving)) => moving.clone(),
            (None, None) => "memory not tight".into(),
        }
    }

    /// The title short of room: the level alone, else what moves.
    pub(crate) fn short(&self) -> String {
        match (self.level, &self.moving) {
            (Some(level), _) => level.to_owned(),
            (None, Some(moving)) => moving.clone(),
            (None, None) => "normal".into(),
        }
    }
}

impl App {
    /// Draws a frame, then recolours it in the chosen theme.
    pub(crate) fn draw(&self, frame: &mut Frame) {
        crate::simulation::use_poll_time(&self.collector.current);
        crate::terminal_caps::set_enhanced_active(self.terminal_caps.enhanced());
        self.draw_frame(frame);
        crate::terminal_caps::set_enhanced_active(false);
        self.theme.apply(frame.buffer_mut());
    }

    fn draw_frame(&self, frame: &mut Frame) {
        let area = frame.area();
        self.charts.regions.borrow_mut().clear();
        self.charts.geometry.set(Default::default());
        self.charts.close.borrow_mut().clear();
        self.charts.overview_samples.set(None);
        self.compact.set(self.too_small_for_charts(area));
        if let Some(inspector) = &self.inspector {
            inspector.draw(frame, self);
            return;
        }
        if self.compact.get() {
            // Too small for the dashboard's charts, but not for what they
            // say: the digest, whatever the view.
            self.draw_digest(frame, area);
            if self.help {
                self.draw_digest_help(frame, area);
            }
            if self.quit_prompt {
                self.draw_quit_prompt(frame, area);
            }
            if self.reset_prompt {
                self.draw_reset_prompt(frame, area);
            }
            return;
        }
        frame.render_widget(
            Block::default().style(Style::default().bg(crate::theme::BACKGROUND)),
            area,
        );
        let outer = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(5),
                Constraint::Length(1),
            ])
            .split(area);
        self.draw_controls(frame, outer[2]);
        match self.tab {
            0 => self.draw_overview(frame, outer[1]),
            1 => self.draw_llm_top(frame, outer[1]),
            2 => self.draw_journal_events(frame, outer[1]),
            3 => self.draw_advisor(frame, outer[1]),
            _ => self.draw_settings(frame, outer[1]),
        }
        // After the content: the header names the window the Overview chose.
        self.draw_header(frame, outer[0]);
        if self.tab == 0 {
            if self.charts.expanded {
                frame.render_widget(Clear, outer[1]);
                self.charts.overview_samples.set(None);
                // An enlarged chart has no borders to drag.
                self.charts.geometry.set(Default::default());
                self.draw_selected_chart(frame, outer[1]);
            }
            // Over a border, or dragging one, only that border is marked:
            // the selected chart's frame would read as part of it.
            if self.resizing().is_empty() {
                self.charts.decorate(frame);
            }
            self.highlight_dragged_border(frame);
            self.draw_close_marks(frame);
        }
        if self.alert.is_some() {
            if self.alert_uses_assessment_strip() {
                self.draw_alert_strip(frame, outer[1]);
            } else {
                self.draw_alert_banner(frame, outer[1]);
            }
        }
        if self.diagnostics_open {
            self.draw_diagnostics(frame, outer[1]);
        }
        if self.summary_open {
            self.draw_summary(frame, outer[1]);
        }
        if self.limits_open {
            self.draw_limits(frame, outer[1]);
        }
        if self.help {
            self.draw_help(frame, area);
        }
        if self.quit_prompt {
            self.draw_quit_prompt(frame, area);
        }
        if self.reset_prompt {
            self.draw_reset_prompt(frame, area);
        }
    }

    /// `r`: a reset clears what the run drew and counted, and `f`
    /// forgets the usual speeds kept across runs as well.
    pub(crate) fn draw_reset_prompt(&self, frame: &mut Frame, area: Rect) {
        let key = Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD);
        let muted = Style::default().fg(MUTED);
        let mut text = vec![
            Line::from("Clears charts, the Journal and session totals."),
            Line::from(""),
            Line::from(vec![
                Span::styled("y", key),
                Span::styled(" reset · any other key keeps everything", muted),
            ]),
        ];
        if self.baselines {
            text.push(Line::from(vec![
                Span::styled("f", key),
                Span::styled(" also forgets usual speeds kept across sessions", muted),
            ]));
        }
        let width = area.width.min(54);
        let height = area.height.min(text.len() as u16 + 2);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(text)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true })
                .block(modal_block(
                    Line::from(Span::styled(
                        " reset? ",
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    )),
                    YELLOW,
                )),
            popup,
        );
    }

    /// Esc with nothing open: quitting discards the run's charts, prompts and Journal.
    pub(crate) fn draw_quit_prompt(&self, frame: &mut Frame, area: Rect) {
        let width = area.width.min(44);
        let height = area.height.min(5);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, popup);
        let key = Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD);
        let text = vec![
            Line::from("Session history will be lost."),
            Line::from(""),
            Line::from(vec![
                Span::styled("y", key),
                Span::styled(" / ", Style::default().fg(MUTED)),
                Span::styled("q", key),
                Span::styled(" quit · any other key stays", Style::default().fg(MUTED)),
            ]),
        ];
        frame.render_widget(
            Paragraph::new(text)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true })
                .block(modal_block(
                    Line::from(Span::styled(
                        " quit mlxtop? ",
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    )),
                    YELLOW,
                )),
            popup,
        );
    }

    /// The verdict's rows: the verdict, and its advice under it. Fixed, so
    /// an alarm never moves the charts.
    pub(crate) fn summary_height(&self) -> u16 {
        2
    }

    /// Overview keeps SYSINFO (what is running, and how fresh) visible during an
    /// incident: the alarm replaces the assessment rows that would repeat it.
    pub(crate) fn alert_uses_assessment_strip(&self) -> bool {
        self.tab == 0 && !self.charts.expanded
    }

    /// Rows at the top of the tab content that an active alarm occupies.
    pub(crate) fn alert_rows(&self) -> u16 {
        match (&self.alert, self.alert_uses_assessment_strip()) {
            (None, _) => 0,
            (Some(_), true) => OVERVIEW_INFO_HEIGHT + self.summary_height(),
            (Some(_), false) => 3,
        }
    }

    pub(crate) fn draw_alert_strip(&self, frame: &mut Frame, area: Rect) {
        let Some(alert) = &self.alert else {
            return;
        };
        if area.height < OVERVIEW_INFO_HEIGHT + self.summary_height() || area.width < 20 {
            return;
        }
        let strip = Rect::new(
            area.x,
            area.y + OVERVIEW_INFO_HEIGHT,
            area.width,
            self.summary_height(),
        );
        frame.render_widget(Clear, strip);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    format!(" ⚠ {} ", alert.state),
                    Style::default().fg(RED).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    alert.summary.clone(),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  ·  raised {}  ·  a acknowledge", alert.time),
                    Style::default().fg(MUTED),
                ),
            ]))
            .style(Style::default().bg(PANEL_RAISED)),
            strip,
        );
        let sample = &self.collector.current;
        if sample.has_discrete_gpus() && strip.height >= 2 {
            let mut r = Rect::new(strip.x, strip.bottom() - 1, strip.width, 1);
            if self.offset() > 0 {
                let text = whole_fields(&self.cursor_line(), r.width.into());
                frame.render_widget(Paragraph::new(text).style(Style::default().fg(CYAN)), r);
            } else {
                r.width = r.width.saturating_sub(1);
                let usage = model_dashboard::usage(sample, r.width.into());
                frame.render_widget(Paragraph::new(usage).alignment(Alignment::Right), r);
            }
        }
    }

    /// Overlay strip at the top of the tab content: a critical condition demands
    /// attention without stealing a permanent layout row from the panels.
    pub(crate) fn draw_alert_banner(&self, frame: &mut Frame, area: Rect) {
        let Some(alert) = &self.alert else {
            return;
        };
        let height = area.height.min(3);
        if height == 0 || area.width < 20 {
            return;
        }
        let banner = Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height,
        };
        frame.render_widget(Clear, banner);
        let text = Line::from(vec![
            Span::styled(
                format!(" ⚠ {} ", alert.state),
                Style::default().fg(RED).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                alert.summary.clone(),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  ·  raised {}  ·  a acknowledge", alert.time),
                Style::default().fg(MUTED),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(text).block(modal_block(Line::default(), RED)),
            banner,
        );
    }

    pub(crate) fn draw_header(&self, frame: &mut Frame, area: Rect) {
        // Full view names fit from the 80-column minimum supported width:
        // below 104 cols we tighten the brand and tab dividers so all five
        // full labels and the heartbeat stay visible together.
        let compact_tabs = area.width < 80;
        let tight_header = area.width < 104;
        let tab_labels = if compact_tabs {
            vec![
                Line::from("1 OVR"),
                Line::from("2 TOP"),
                Line::from("3 JRN"),
                Line::from("4 ADV"),
                Line::from("5 SET"),
            ]
        } else {
            vec![
                Line::from("1 Overview"),
                Line::from("2 Processes"),
                Line::from("3 Journal"),
                Line::from("4 Advisor"),
                Line::from("5 Settings"),
            ]
        };
        let divider_str = if tight_header { " " } else { " · " };
        let tabs_width = tab_labels.iter().map(Line::width).sum::<usize>()
            + tab_labels.len().saturating_sub(1) * divider_str.chars().count();
        let demo = crate::simulation::PREVIEW.get().map(|p| {
            let mode = if p.recorded() { "REC" } else { "SIM" };
            let os = match p.target {
                Platform::MacOs => "MAC",
                Platform::Windows => "WIN",
                Platform::Linux => "LNX",
            };
            format!("{mode} {os}")
        });
        let title = if tight_header {
            Line::from(Span::styled(
                demo.map_or_else(|| " mlxtop".into(), |p| format!(" {p}")),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ))
        } else {
            Line::from(vec![
                Span::styled(
                    " mlxtop ",
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    demo.unwrap_or_else(|| format!("v{VERSION}")),
                    Style::default().fg(MUTED),
                ),
            ])
        };
        let chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(u16::try_from(title.width() + 2).unwrap_or(22)),
                // One cell keeps the last tab off the status.
                Constraint::Length(u16::try_from(tabs_width + 1).unwrap_or(62)),
                Constraint::Fill(1),
            ])
            .split(area);
        frame.render_widget(Paragraph::new(title), chunks[0]);

        let tabs = Tabs::new(tab_labels)
            .select(self.tab)
            .highlight_style(
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            )
            .style(Style::default().fg(MUTED))
            .padding("", "")
            .divider(Span::styled(divider_str, Style::default().fg(DIM)));
        frame.render_widget(tabs, chunks[1]);
        // A heartbeat that turns with every sample, the refresh interval, and
        // the one time window every Overview chart shares.
        let step = self.sampler.progress.current(Instant::now());
        let mut status = if let Some(age) = self.sampling_silent() {
            // The heartbeat would only stand still; say that sampling stopped.
            let text = if self.sampler_disconnected {
                "STOPPED".to_owned()
            } else {
                format!("NO SAMPLE {}s", age.as_secs())
            };
            let mut spans = vec![Span::styled(
                text.clone(),
                Style::default().fg(RED).add_modifier(Modifier::BOLD),
            )];
            // A sample still under way says what holds it.
            if let Some((step, _)) = step.as_ref().filter(|_| !self.sampler_disconnected) {
                let room = usize::from(chunks[2].width).saturating_sub(text.chars().count() + 2);
                let words = format!(" · {step}");
                if words.chars().count() < room {
                    spans.push(Span::styled(words, Style::default().fg(MUTED)));
                }
            }
            spans
        } else if self.paused {
            vec![Span::styled(
                "PAUSED",
                Style::default().fg(YELLOW).add_modifier(Modifier::BOLD),
            )]
        } else if let Some((text, running)) = &step {
            // A sample is taking long: a spinner that turns with time, what
            // it is doing, and for how long, so the screen is not taken for
            // frozen. The name goes where it fits.
            let seconds = format!(" {:.1}s", running.as_secs_f64());
            let named = format!(" {text}{seconds}");
            let room = usize::from(chunks[2].width).saturating_sub(2);
            let words = if named.chars().count() < room {
                named
            } else {
                seconds
            };
            vec![
                Span::styled(
                    spinner_frame(*running).to_string(),
                    Style::default().fg(CYAN),
                ),
                Span::styled(words, Style::default().fg(MUTED)),
            ]
        } else {
            vec![Span::styled(
                activity_frame(&self.collector.current).to_string(),
                Style::default().fg(CYAN),
            )]
        };
        if self.tab == 0
            && self.inference_cursor_enabled()
            && !self.charts.expanded
            && self.inference_count() > 1
        {
            let count = self.inference_count();
            let text = format!(
                "{} → now · {} polls · , . inspect   ",
                self.age_label(count - 1),
                count
            );
            if text.chars().count() + status.iter().map(Span::width).sum::<usize>() + 1
                < usize::from(chunks[2].width)
            {
                status.insert(0, Span::styled(text, Style::default().fg(MUTED)));
            }
        }
        status.push(Span::raw(" "));
        frame.render_widget(
            Paragraph::new(Line::from(status)).alignment(Alignment::Right),
            chunks[2],
        );
    }

    pub(crate) fn draw_request_chart(&self, frame: &mut Frame, area: Rect) {
        self.charts.register(Chart::Prompt, area);
        if self.serving_stats() {
            self.draw_serving(frame, area);
            return;
        }
        request_dashboard::draw(
            frame,
            area,
            &self.collector.request_history,
            &self.collector.current,
            self.request_scroll,
            self.charts.zoom(Chart::Prompt),
        );
        self.mark_if_linked(frame, area, Chart::Prompt);
    }

    /// Unified Row 2 `requests` card combining live in-flight requests, queue
    /// depth, and recent prompt load bars into one coherent story.
    pub(crate) fn draw_unified_requests_chart(&self, frame: &mut Frame, area: Rect) {
        self.charts.register(Chart::Prompt, area);
        let panes = request_dashboard::draw_unified(
            frame,
            area,
            &self.collector.request_history,
            &self.collector.operator_history,
            &self.collector.current,
            self.request_scroll,
            self.charts.zoom(Chart::Prompt),
            self.charts.arrangement.get().requests_split,
            self.charts.expanded,
            self.charts
                .overview_samples
                .get()
                .map(|width| self.charts.visible_samples(Chart::Queue, width)),
        );
        if !self.charts.expanded {
            let mut geometry = self.charts.geometry.get();
            geometry.requests = panes;
            self.charts.geometry.set(geometry);
        }
        self.mark_if_linked(frame, area, Chart::Prompt);
        self.mark_if_linked(frame, area, Chart::Queue);
    }

    /// Tags the panel a slowdown is attributed to, in the slowdown's colour.
    pub(crate) fn mark_if_linked(&self, frame: &mut Frame, area: Rect, chart: Chart) {
        let insight = &self.collector.current.correlation;
        // Tag the panel that actually draws the linked chart: on 30+ row macOS
        // terminals compression has its own panel under paging, while on
        // compact terminals it is drawn as a lane inside paging.
        let target = match drop_marks::linked(insight) {
            Some(Chart::Compression)
                if self.charts.compression_split.get() || self.charts.expanded =>
            {
                Some(Chart::Compression)
            }
            other => other.map(drop_marks::panel_of),
        };
        if target == Some(chart) {
            drop_marks::mark(frame, area, insight);
        }
    }

    pub(crate) fn draw_operator_chart(&self, frame: &mut Frame, area: Rect, chart: Chart) {
        self.charts.register(chart, area);
        let zoom = self.charts.zoom(chart);
        match chart {
            Chart::Queue => operator_charts::queue(
                frame,
                area,
                &self.collector.operator_history,
                self.interval,
                zoom,
                self.charts.overview_samples.get(),
            ),
            Chart::Latency => {
                operator_charts::latency(frame, area, &self.collector.operator_history, zoom)
            }
            _ => unreachable!("operator chart expected"),
        }
        self.mark_if_linked(frame, area, chart);
    }

    pub(crate) fn draw_selected_chart(&self, frame: &mut Frame, area: Rect) {
        if self.multi_gpu() && self.charts.focused == Chart::Memory && area.height >= 12 {
            let [host, devices] = crate::overview_layout::stacked(area, None);
            self.render_indicator_chart(
                frame,
                host,
                "memory",
                &self.collector.load_history,
                ChartMetric::Memory,
            );
            self.gpu_lanes(frame, devices, crate::gpu_series::Metric::Memory);
            self.charts.register(Chart::Memory, area);
            return;
        }
        if (!self.collector.current.gpus.is_empty() && self.charts.focused == Chart::Gpu)
            || (self.multi_gpu() && self.charts.focused == Chart::GpuPower)
        {
            self.charts.register(self.charts.focused, area);
            return self.compare_gpus(frame, area);
        }
        match self.charts.focused {
            Chart::GpuMemory if !self.collector.current.gpus.is_empty() => {
                self.charts.register(Chart::GpuMemory, area);
                self.gpu_lanes(frame, area, crate::gpu_series::Metric::Memory);
            }
            Chart::GpuMemory => self.draw_gpu_chart(frame, area),
            Chart::Service => self.service_panel(frame, area),
            Chart::Prompt if self.charts.serving && self.has_serving_metrics() => {
                self.charts.register(Chart::Prompt, area);
                self.draw_serving(frame, area);
            }
            Chart::Prompt if self.serving_stats() => self.draw_request_chart(frame, area),
            Chart::Prompt
                if area.width >= request_dashboard::UNIFIED_MIN_WIDTH
                    && self
                        .panels()
                        .row(1)
                        .contains(&crate::panels::Dashboard::Sessions) =>
            {
                self.draw_unified_requests_chart(frame, area)
            }
            Chart::Prompt => self.draw_request_chart(frame, area),
            chart @ (Chart::Queue | Chart::Latency) => self.draw_operator_chart(frame, area, chart),
            chart => {
                let (name, history, metric) = match chart {
                    Chart::Generation => (
                        "generation",
                        &self.collector.generation_history,
                        ChartMetric::Generation,
                    ),
                    Chart::Prefill => (
                        "prefill",
                        &self.collector.prefill_history,
                        ChartMetric::Prefill,
                    ),
                    Chart::Cache => {
                        // Enlarged, the hit chart alone; the disk lanes are
                        // the runtime disk chart's while it has any.
                        self.charts.disk_split.set(self.shows_runtime_disk());
                        self.cache_panel()
                    }
                    Chart::RuntimeDisk => (
                        "runtime disk",
                        &self.collector.disk_history,
                        ChartMetric::Disk,
                    ),
                    Chart::Gpu => {
                        self.charts.gpu_power_split.set(self.shows_gpu_sensors());
                        (
                            self.gpu_chart_title(),
                            &self.collector.gpu_history,
                            ChartMetric::Gpu,
                        )
                    }
                    Chart::GpuPower => return self.draw_gpu_power_chart(frame, area),
                    Chart::Memory => ("memory", &self.collector.load_history, ChartMetric::Memory),
                    Chart::Paging => {
                        if self.inference_active() && self.collector.current.paging_unavailable {
                            self.inference_io(frame, area, true);
                        } else {
                            self.draw_paging_charts(frame, area);
                        }
                        return;
                    }
                    Chart::FileIo => (
                        "file I/O",
                        &self.collector.file_history,
                        ChartMetric::FileIo,
                    ),
                    Chart::Compression => (
                        "compression",
                        &self.collector.compression_history,
                        ChartMetric::Compression,
                    ),
                    _ => unreachable!("indicator chart expected"),
                };
                self.render_indicator_chart(frame, area, name, history, metric);
            }
        }
    }

    pub(crate) fn draw_overview(&self, frame: &mut Frame, area: Rect) {
        if self.collector.current.has_discrete_gpus() {
            self.draw_gpu_overview(frame, area);
        } else {
            self.draw_overview_layout(frame, area, false);
        }
    }

    pub(crate) fn draw_gpu_overview(&self, frame: &mut Frame, area: Rect) {
        self.draw_overview_layout(frame, area, true);
    }

    pub(crate) fn draw_overview_layout(&self, frame: &mut Frame, area: Rect, devices: bool) {
        let compact = area.height < 30;
        let info_height = OVERVIEW_INFO_HEIGHT;
        let device_height = if devices {
            gpu_dashboard::height(
                self.collector.current.gpus.len(),
                if compact {
                    4
                } else {
                    area.height.saturating_sub(28).clamp(6, 11)
                },
            )
        } else {
            0
        };
        // Host resources come first in a compact row: memory, the runtime's
        // cache and paging decide whether a model keeps its speed, but on a
        // model server they are usually quiet. Prompt size drives KV-cache
        // memory, so it follows. Throughput is the outcome and what moves
        // with every request, so it takes the height left.
        let summary_height = self.summary_height();
        // Rows left for charts and Journal once the context strips are placed.
        let available = area
            .height
            .saturating_sub(info_height + summary_height + device_height);
        // Which dashboards are on (`panels` in the config): a row with none
        // left in it takes no rows, and what it had goes to the rest.
        let panels = self.visible_panels();
        let request_row = panels.row(1);
        let shown = [
            panels.row_shown(0),
            panels.row_shown(1),
            panels.row_shown(2),
            panels.row_shown(3),
        ];
        let [mut host_height, mut request_height, mut rates_height, mut journal_height] =
            default_rows(available, compact);
        // Rows the user arranged keep their shares at any size, each at
        // least its minimum; compact terminals keep their own rows.
        if let Some(shares) = self.charts.arrangement.get().rows.filter(|_| !compact) {
            let total = host_height + request_height + rates_height + journal_height;
            [host_height, request_height, rates_height, journal_height] =
                crate::overview_layout::apportion(total, shares, crate::overview_layout::ROW_MIN);
        }
        [host_height, request_height, rates_height, journal_height] =
            crate::overview_layout::drop_hidden(
                [host_height, request_height, rates_height, journal_height],
                shown,
            );
        // A dashboard turned off is not drawn, and so not focusable: its
        // charts leave the regions the pointer and the arrow keys walk.
        self.charts
            .regions
            .borrow_mut()
            .retain(|(chart, _)| panels.shown(crate::panels::Dashboard::of(*chart)));
        // Fit every captured observation into even the narrowest plot, then
        // widen those same observations across larger panels. No decimation.
        // Only the three chart rows give up width. Keep the status lines
        // and journal full width, and never change saved row heights.
        let mut workload_row = panels.row(2);
        let inference = self.inference_active();
        let rail = area.width >= if inference { 120 } else { 144 }
            && host_height + request_height + rates_height >= if inference { 18 } else { 21 }
            && workload_row.len() > 1
            && workload_row.contains(&crate::panels::Dashboard::Gpu)
            && (inference || self.shows_gpu_sensors());
        let mut main = area;
        if rail {
            workload_row.retain(|d| *d != crate::panels::Dashboard::Gpu);
            main.width -= if inference {
                (area.width / 4).clamp(34, 56)
            } else {
                (area.width / 5).clamp(32, 44)
            };
        }
        let host = self.host_columns(main);
        let grid = self.grid(main);
        let queue_width =
            operator_charts::queue_plot_width(&self.collector.operator_history, grid[2].width);
        let samples = [
            host[0]
                .width
                .saturating_sub(2 + crate::memory_headroom::AXIS_GUTTER),
            host[1].width.saturating_sub(14),
            host.last()
                .map_or(0, |column| column.width.saturating_sub(14)),
            grid[0].width.saturating_sub(8),
            grid[1].width.saturating_sub(8),
            grid[2].width.saturating_sub(7),
            queue_width,
        ]
        .into_iter()
        .min()
        .unwrap_or(1)
        .max(1);
        let samples = if rail {
            samples.min(area.width - main.width - if self.multi_gpu() { 14 } else { 8 })
        } else {
            samples
        };
        // Do not paint a blank pre-history while the machine warms up.
        let samples = if inference && !self.collector.inference.is_empty() {
            usize::from(samples).min(self.collector.inference.len())
        } else {
            usize::from(samples)
        };
        self.charts.overview_samples.set(Some(samples.max(1)));
        let mut rows: [Rect; 7] = Layout::vertical([
            Constraint::Length(info_height),
            Constraint::Length(summary_height),
            Constraint::Length(device_height),
            Constraint::Length(host_height),
            Constraint::Length(request_height),
            Constraint::Length(rates_height),
            Constraint::Length(journal_height),
        ])
        .areas(area);
        if rail {
            for row in &mut rows[3..6] {
                row.width = main.width;
            }
            let gpu = Rect::new(
                main.right(),
                rows[3].y,
                area.width - main.width,
                rows[5].bottom() - rows[3].y,
            );
            if inference && !self.sensor_priority() {
                self.inference_rail(frame, gpu);
            } else {
                self.draw_gpu_stack(frame, gpu);
            }
        }
        model_dashboard::draw(
            frame,
            rows[0],
            &self.collector.current,
            &self.collector.request_history,
        );
        crate::diagnostics_view::summary(
            frame,
            rows[1],
            &self.collector,
            self.paused,
            self.sampler_disconnected,
            Some(model_dashboard::usage(
                &self.collector.current,
                usize::from(rows[1].width / 2),
            )),
        );
        if inference && !self.charts.expanded && self.offset() > 0 {
            let line = self.cursor_line();
            let r = Rect::new(rows[1].x, rows[1].bottom() - 1, rows[1].width, 1);
            frame.render_widget(Clear, r);
            frame.render_widget(
                Paragraph::new(whole_fields(&line, r.width.into()))
                    .style(Style::default().fg(CYAN)),
                r,
            );
        }
        if devices {
            gpu_dashboard::draw(
                frame,
                rows[2],
                &self.collector.current.gpus,
                self.gpu_selected,
                self.thresholds,
                self.temperature_unit,
            );
        }
        let host_row = panels.row(0);
        if inference
            && !self.shows_compression()
            && rows[3].height >= 5
            && host_row.len() == 3
            && self.charts.arrangement.get().cache_split.is_none()
            && grid.iter().all(|r| r.width >= 24)
        {
            self.inference_resources(frame, rows[3], rail && !self.sensor_priority());
        } else {
            self.draw_resource_charts(frame, rows[3], &host_row);
        }
        self.draw_supporting_charts(frame, rows[4], &request_row);
        self.draw_workload_charts(frame, rows[5], &workload_row);
        // Only register column edges that survived panel merging and hiding.
        let mut geometry = self.charts.geometry.get();
        geometry.rows = (!compact).then_some([rows[3], rows[4], rows[5], rows[6]]);
        geometry.columns = Some(grid);
        geometry.grid_borders = [grid[1].x, grid[2].x].map(|edge| {
            [rows[3], rows[4], rows[5]].map(|row| {
                let visible = self
                    .charts
                    .regions
                    .borrow()
                    .iter()
                    .any(|(_, panel)| panel.y == row.y && panel.x == edge);
                if visible {
                    Rect::new(edge.saturating_sub(1), row.y, 2, row.height)
                } else {
                    Rect::default()
                }
            })
        });
        self.charts.geometry.set(geometry);
        let journal = rows[6].height > 0 && shown[3];
        let latency = self.collector.operator_history.has_latency() && area.width >= 120;
        if journal {
            if latency {
                let columns =
                    Layout::horizontal([Constraint::Percentage(70), Constraint::Percentage(30)])
                        .split(rows[6]);
                self.draw_signal_log(frame, columns[0]);
                self.draw_operator_chart(frame, columns[1], Chart::Latency);
            } else {
                self.draw_signal_log(frame, rows[6]);
            }
        }
        // Every panel drawn, for the close mark in its corner. A dashboard
        // is more than one panel sometimes — the queue under the sessions,
        // GPU power under the GPU, the runtime disk under the cache — and
        // each of those carries its own mark: pressing any of them hides the
        // dashboard the panel belongs to, mark and all.
        let mut close: Vec<(crate::panels::Dashboard, Rect)> = self
            .charts
            .regions
            .borrow()
            .iter()
            .map(|(chart, area)| (crate::panels::Dashboard::of(*chart), *area))
            .collect();
        if journal {
            // The Journal's own panel is not a chart, so it is not in the
            // regions; the latency chart beside it is.
            let panel = if latency {
                Layout::horizontal([Constraint::Percentage(70), Constraint::Percentage(30)])
                    .split(rows[6])[0]
            } else {
                rows[6]
            };
            close.push((crate::panels::Dashboard::Journal, panel));
        }
        *self.charts.close.borrow_mut() = close;
    }

    /// The close mark in a dashboard's top-right border corner: a small `×`
    /// that hides the dashboard when pressed. Drawn subtly in `MUTED` while the
    /// pointer is over that dashboard, highlighting in `RED` when directly over
    /// the mark itself.
    ///
    /// Only under the pointer, because a mark always there would sit against
    /// the titles that run to the corner — `memory not tight ╮` — and read as
    /// part of them. Point at a dashboard and its `×` appears; press it and
    /// the dashboard goes, its row laying out without it.
    fn draw_close_marks(&self, frame: &mut Frame) {
        if self.charts.expanded {
            return;
        }
        let pointer = self.charts.pointer.get();
        let shown: Vec<(u16, u16)> = self
            .charts
            .close
            .borrow()
            .iter()
            .filter(|(_, panel)| {
                pointer.is_some_and(|(x, y)| {
                    x >= panel.x && x < panel.right() && y >= panel.y && y < panel.bottom()
                })
            })
            .filter_map(|(_, panel)| close_cell(*panel))
            .collect();
        for (x, y) in shown {
            // A title that reaches the corner keeps its last word.
            let symbol = frame.buffer_mut()[(x, y)].symbol().to_owned();
            if !matches!(symbol.as_str(), "─" | " ") {
                continue;
            }
            let hovered = pointer == Some((x, y));
            let cell = &mut frame.buffer_mut()[(x, y)];
            let mut style = cell.style();
            style.fg = Some(if hovered { RED } else { MUTED });
            if hovered {
                style.add_modifier |= Modifier::BOLD;
            } else {
                style.add_modifier.remove(Modifier::BOLD);
            }
            cell.set_style(style);
            cell.set_symbol(CLOSE_MARK);
        }
    }

    /// macOS has compressor counters; Linux has none to chart, so its queue
    /// takes the whole third supporting column.
    pub(crate) fn shows_compression(&self) -> bool {
        self.collector.platform == Platform::MacOs
    }

    /// The shared Overview column grid: default widths, or the shares
    /// the user dragged them to.
    pub(crate) fn grid(&self, area: Rect) -> [Rect; 3] {
        crate::overview_layout::columns(area, self.charts.arrangement.get().columns)
    }

    /// The borders being dragged, or the ones under the pointer.
    pub(crate) fn resizing(&self) -> Vec<crate::overview_layout::Split> {
        match self.charts.drag.borrow().as_ref() {
            Some(drag) => drag.splits(),
            None => self.charts.hover.get().splits(),
        }
    }

    /// The border being dragged, or the one under the pointer, drawn as a
    /// heavy white line where a press grabs it, with arrows at the pointer
    /// for the way it moves: `◀▶` across a column border, `↕` on a row
    /// border. A plain border is thin and dim and the selected chart's frame
    /// is cyan, so the line to drag is told from both, in every terminal,
    /// pointer shapes or not.
    fn highlight_dragged_border(&self, frame: &mut Frame) {
        let area = frame.area();
        let geometry = self.charts.geometry.get();
        let pointer = self.charts.pointer.get();
        let grab = Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD);
        for split in self.resizing() {
            let cells: Vec<(u16, u16)> = geometry
                .border_cells(split)
                .into_iter()
                .filter(|(x, y)| *x < area.right() && *y < area.bottom())
                .collect();
            let line_glyph = if split.moves_horizontally() {
                "┃"
            } else {
                "━"
            };
            for (x, y) in &cells {
                let cell = &mut frame.buffer_mut()[(*x, *y)];
                let heavy = match cell.symbol() {
                    " " | "─" | "═" | "│" | "║" => Some(line_glyph),
                    "┌" | "╔" => Some("┏"),
                    "┐" | "╗" => Some("┓"),
                    "└" | "╚" => Some("┗"),
                    "┘" | "╝" => Some("┛"),
                    _ => None,
                };
                if let Some(heavy) = heavy {
                    cell.set_symbol(heavy);
                }
                cell.set_style(grab);
            }
            let Some((px, py)) = pointer else {
                continue;
            };
            match split {
                // The two edge columns at the pointer's row: left and right.
                split if split.moves_horizontally() => {
                    let mut edges: Vec<u16> = cells
                        .iter()
                        .filter(|(_, y)| *y == py)
                        .map(|(x, _)| *x)
                        .collect();
                    edges.sort_unstable();
                    if let [left, right] = edges.as_slice() {
                        frame.buffer_mut()[(*left, py)].set_symbol("◀");
                        frame.buffer_mut()[(*right, py)].set_symbol("▶");
                    }
                }
                // The grab line at the pointer's column: up and down.
                _ => {
                    if let Some((x, y)) = cells.iter().find(|(x, _)| *x == px) {
                        frame.buffer_mut()[(*x, *y)].set_symbol("↕");
                    }
                }
            }
        }
    }

    /// Every Overview row shares one three-column grid, so panel edges line
    /// up vertically.
    pub(crate) fn host_columns(&self, area: Rect) -> Vec<Rect> {
        self.grid(area).to_vec()
    }

    /// Memory, the runtime's cache and paging: what the model's memory holds,
    /// what the cache saves and costs on disk, and what the OS pages.
    pub(crate) fn draw_resource_charts(
        &self,
        frame: &mut Frame,
        area: Rect,
        shown: &[crate::panels::Dashboard],
    ) {
        let columns = crate::panels::row_columns(self.grid(area), shown);
        for (column, dashboard) in columns.iter().zip(shown) {
            match dashboard {
                crate::panels::Dashboard::Memory => self.render_indicator_chart(
                    frame,
                    *column,
                    "memory",
                    &self.collector.load_history,
                    ChartMetric::Memory,
                ),
                crate::panels::Dashboard::KvCache => self.draw_cache_column(frame, *column),
                crate::panels::Dashboard::Paging => self.draw_paging_charts(frame, *column),
                _ => {}
            }
        }
    }

    /// Whether the runtime reports its own disk traffic, or weights read
    /// while decoding, anywhere in the history: then the KV cache column
    /// has a runtime disk chart under its hit chart.
    pub(crate) fn shows_runtime_disk(&self) -> bool {
        self.collector
            .disk_history
            .iter()
            .any(|point| point.value.is_some())
            || crate::cache_impact::weights(&self.collector.decode_reads).is_some()
    }

    pub(crate) fn has_gpu_temperature(&self) -> bool {
        self.collector.gpu_temperature_seen
            || (self.multi_gpu()
                && self
                    .collector
                    .current
                    .gpus
                    .iter()
                    .any(|g| g.temperature.is_some()))
    }

    fn shows_gpu_sensors(&self) -> bool {
        self.has_gpu_temperature() || self.shows_gpu_power()
    }

    /// Whether the GPU has a power reading anywhere in the history: the
    /// Apple GPU's own, or the cards' board power.
    pub(crate) fn shows_gpu_power(&self) -> bool {
        if self.multi_gpu() {
            return self
                .collector
                .current
                .gpus
                .iter()
                .any(|g| g.limits.power_mw.is_some())
                || self.collector.gpu_series.has_power();
        }
        self.collector
            .gpu_power_history
            .iter()
            .any(|point| point.value.is_some())
    }

    /// The KV cache column: its hit rate, and under it the runtime's own
    /// disk traffic while the runtime reports any and each chart keeps five
    /// rows. Otherwise the hit chart takes the column and draws the disk
    /// lanes inside it, as it did before the split.
    pub(crate) fn draw_cache_column(&self, frame: &mut Frame, area: Rect) {
        let split = self.shows_runtime_disk() && area.height >= 10;
        self.charts.disk_split.set(split);
        let (name, history, metric) = self.cache_panel();
        if !split {
            self.render_indicator_chart(frame, area, name, history, metric);
            self.mark_if_linked(frame, area, Chart::RuntimeDisk);
            return;
        }
        let [cache, disk] =
            crate::overview_layout::stacked(area, self.charts.arrangement.get().cache_split);
        let mut geometry = self.charts.geometry.get();
        geometry.cache = Some([cache, disk]);
        self.charts.geometry.set(geometry);
        self.render_indicator_chart(frame, cache, name, history, metric);
        self.render_indicator_chart(
            frame,
            disk,
            "runtime disk",
            &self.collector.disk_history,
            ChartMetric::Disk,
        );
    }

    /// What memory is doing now, in words and in its grade: the paging
    /// panel's title, and the digest's on a terminal too small for the
    /// panel. "Now" is the last ten seconds ([`PAGING_NOW`]); what happened
    /// before that is in the lanes, not the title. It leads with the OS's
    /// pressure level where that is not normal, then names what moves, the
    /// worst first, with the most it reached: swap at its warning rate,
    /// heavy compression, file paging while memory is tight. Under pressure
    /// lighter traffic is named too, since the pressure explains it. Pages
    /// read back alone are a process waking, not a shortage. File paging
    /// has no lane, so the title is where its rate is.
    pub(crate) fn paging_verdict(&self) -> PagingVerdict {
        // The points of the last ten seconds, by the newest one's clock.
        fn recent(history: &VecDeque<ChartPoint>) -> impl Iterator<Item = &ChartPoint> {
            let newest = history.back().map(|point| point.observed_at);
            history.iter().rev().take_while(move |point| {
                newest.is_some_and(|newest| {
                    newest
                        .duration_since(point.observed_at)
                        .map_or(true, |age| age <= PAGING_NOW)
                })
            })
        }
        let thresholds = self.thresholds;
        let sample = &self.collector.current;
        let level = match sample.pressure.as_str() {
            "YELLOW" => Some(("pressure watch", Tone::Yellow)),
            "RED" => Some(("pressure critical", Tone::Red)),
            _ => None,
        };
        // A burst is history once the current reading returns to zero.
        // Require two high polls for the headline, but report OS pressure immediately.
        let mut swaps = recent(&self.collector.swap_history);
        let swap = swaps.next().and_then(|p| p.value).unwrap_or(0);
        let sustained = swaps
            .next()
            .and_then(|p| p.value)
            .is_some_and(|rate| rate > 0 && rate >= thresholds.swap_warn_rate);
        // File paging counts only while memory is tight: blue otherwise.
        let file = recent(&self.collector.file_history)
            .filter(|point| point.tone != Tone::Blue)
            .filter_map(|point| point.value)
            .max()
            .unwrap_or(0);
        let compression =
            || recent(&self.collector.compression_history).filter(|_| self.shows_compression());
        let compressed = |point: &ChartPoint| point.split.map_or(0, |split| split.lower);
        // Heavy compression: the samples the lane grades (a slowdown's
        // mark, drawn over one, does not make it less so).
        let heavy = compression()
            .filter(|point| matches!(point.tone, Tone::Yellow | Tone::Red | Tone::Unusual))
            .map(compressed)
            .filter(|rate| *rate >= thresholds.compression_warn_exit)
            .max();
        let lighter = compression().map(compressed).max().unwrap_or(0);
        let read_back = compression()
            .filter(|point| point.tone == Tone::Blue)
            .filter_map(|point| Some(point.value?.saturating_sub(compressed(point))))
            .max();
        let rate = crate::formatting::rate;
        let swap_tone = ChartMetric::Swap.tone(swap, thresholds);
        let file_tone = ChartMetric::FileIo.tone(file, thresholds);
        let (moving, moving_tone) =
            if swap >= thresholds.swap_warn_rate && swap > 0 && (sustained || level.is_some()) {
                (Some(format!("swapping {}", rate(swap))), swap_tone)
            } else if let Some(heavy) = heavy {
                (Some(format!("compressing {}", rate(heavy))), Tone::Yellow)
            } else if file > 0 && matches!(file_tone, Tone::Yellow | Tone::Red) {
                (Some(format!("file paging {}", rate(file))), file_tone)
            } else if level.is_some() {
                // Under pressure, what moves at all: the pressure is why.
                if lighter >= crate::compressed_memory::trigger(thresholds) {
                    (Some(format!("compressing {}", rate(lighter))), Tone::Green)
                } else if swap > 0 {
                    (Some(format!("swapping {}", rate(swap))), Tone::Green)
                } else if file > 0 {
                    (Some(format!("file paging {}", rate(file))), Tone::Green)
                } else {
                    (None, Tone::Green)
                }
            } else if let Some(read_back) = read_back {
                (
                    Some(format!("decompressing {}", rate(read_back))),
                    Tone::Blue,
                )
            } else {
                (None, Tone::Green)
            };
        let worst = |a: Tone, b: Tone| match (a, b) {
            (Tone::Red, _) | (_, Tone::Red) => Tone::Red,
            (Tone::Yellow, _) | (_, Tone::Yellow) => Tone::Yellow,
            (Tone::Blue, _) | (_, Tone::Blue) => Tone::Blue,
            _ => Tone::Green,
        };
        // The processes a spike moved, while it is moving or just over.
        let who = self
            .collector
            .compressed
            .recent_spike()
            .filter(|_| self.shows_compression())
            .and_then(|spike| Some((spike.who()?, spike.tone())))
            .filter(|(who, _)| who != "no single process");
        PagingVerdict {
            level: level.map(|(words, _)| words),
            moving,
            tone: worst(level.map_or(Tone::Green, |(_, tone)| tone), moving_tone),
            who,
        }
    }

    /// Swap and, on macOS, compression in one panel, a lane each on the
    /// time axis every chart shares: its name and reading on the left, its
    /// history beside them, each sample in the grade of its own rate and on
    /// a scale no lower than its warning rate, so a trickle stays small. A
    /// lane with no traffic in the window keeps two rows; the others share
    /// the rest. The title says what memory is doing now (the lanes keep
    /// what it did before), file paging included: it has no lane, since
    /// outside tight memory it is every process's ordinary file reading, and
    /// the cache panel's `weights` row shows the runtime's own reads from
    /// disk. The bottom edge names the processes a compressor spike moved,
    /// while it moves and for half a minute after.
    /// Paging: swap (and file paging while it counts) in one chart, and on
    /// macOS compression in a chart of its own under it, on a terminal of
    /// 30 rows or more whose column has four rows for each. Short of that,
    /// one panel with a lane each. The terminal decides, not the requests:
    /// the host row shrinks as they arrive, and the charts must not move.
    pub(crate) fn draw_paging_charts(&self, frame: &mut Frame, area: Rect) {
        let split = self.shows_compression() && frame.area().height >= 30 && area.height >= 8;
        self.charts.compression_split.set(split);
        if split {
            let [paging, compression] =
                crate::overview_layout::stacked(area, self.charts.arrangement.get().paging_split);
            let mut geometry = self.charts.geometry.get();
            geometry.paging = Some([paging, compression]);
            self.charts.geometry.set(geometry);
            self.draw_paging_panel(frame, paging, false);
            self.render_indicator_chart(
                frame,
                compression,
                "compression",
                &self.collector.compression_history,
                ChartMetric::Compression,
            );
            // Place compression-spike attribution on the compression panel's
            // own bottom border right beneath the bar it explains.
            if let Some((who, spike_tone)) = self.paging_verdict().who {
                if compression.height >= 3
                    && who.chars().count() + 4 <= usize::from(compression.width)
                {
                    let text = format!(" {who} ");
                    let width = (text.chars().count() as u16).min(compression.width - 2);
                    frame.render_widget(
                        Paragraph::new(Span::styled(
                            text,
                            Style::default()
                                .fg(spike_tone.color())
                                .bg(crate::theme::PANEL),
                        )),
                        Rect::new(compression.x + 1, compression.bottom() - 1, width, 1),
                    );
                }
            }
        } else {
            self.draw_paging_panel(frame, area, self.shows_compression());
        }
    }

    /// The paging panel: a lane each for swap, compression where
    /// `compression`, and file paging while it counts.
    fn draw_paging_panel(&self, frame: &mut Frame, area: Rect, compression: bool) {
        self.charts.register(Chart::Paging, area);
        let sample = &self.collector.current;
        const GUTTER: u16 = 12;
        let inner_width = area.width.saturating_sub(2 + GUTTER);
        let visible = self
            .charts
            .visible_samples(Chart::Paging, usize::from(inner_width));
        let shown = |history: &VecDeque<ChartPoint>| {
            history
                .iter()
                .rev()
                .take(visible)
                .filter(|point| point.value.is_some_and(|value| value > 0))
                .map(|point| point.tone)
                .collect::<Vec<_>>()
        };
        // File paging that counted against memory (read while it was tight,
        // at a graded rate), and nothing for the rest: the file cache at
        // work is every process's ordinary reading.
        let counted_files: VecDeque<ChartPoint> = self
            .collector
            .file_history
            .iter()
            .map(|point| ChartPoint {
                value: point
                    .value
                    .map(|value| if counted_file_paging(point) { value } else { 0 }),
                ..*point
            })
            .collect();
        let mut lanes = vec![("swap", &self.collector.swap_history, ChartMetric::Swap)];
        if compression {
            lanes.push((
                "compression",
                &self.collector.compression_history,
                ChartMetric::Compression,
            ));
        }
        // A lane only while the window holds some, so a HEAVY PAGING or a
        // `file paging` title always has its samples on the chart.
        if !shown(&counted_files).is_empty() {
            lanes.push(("file paging", &counted_files, ChartMetric::FileIo));
        }
        let verdict = self.paging_verdict();
        let single = lanes.len() == 1;
        let width = usize::from(area.width);
        let swaps = &self.collector.swap_history;
        let latest = swaps.back().and_then(|p| p.value);
        let peak = swaps
            .iter()
            .rev()
            .take(visible)
            .filter_map(|p| p.value)
            .max()
            .unwrap_or_default();
        let idle = latest == Some(0);
        let plain = verdict.level.is_none() && verdict.moving.is_none();
        let idle_title = single && idle && plain;
        // A single lane can shorten “swap activity” to “swap” to fit the rate.
        let title_room = width.saturating_sub(if single { 12 } else { 14 });
        let title_text = if idle_title {
            "Idle · 0 B/s".to_owned()
        } else if verdict.text().chars().count() <= title_room {
            verdict.text()
        } else {
            verdict.short()
        };
        let tone = verdict.tone;
        let heading = if !single {
            "paging"
        } else if title_text.chars().count() + 21 <= width {
            "swap activity"
        } else {
            "swap"
        };
        let header_left = Line::from(heading_span(heading));
        let pad = if title_text.chars().count() + heading.len() + 8 <= width {
            "  "
        } else {
            ""
        };
        let header_right = Line::from(Span::styled(
            format!("{title_text}{pad}"),
            Style::default().fg(tone.color()),
        ));
        // When compression is a lane inside paging (compact terminals), show
        // its spike attribution on paging's bottom edge; when split out, the
        // compression card renders it on its own bottom edge.
        let footer = if compression {
            verdict
                .who
                .filter(|(who, _)| who.chars().count() + 4 <= usize::from(area.width))
                .map(|(who, spike_tone)| {
                    Line::from(Span::styled(who, Style::default().fg(spike_tone.color())))
                })
        } else {
            None
        };
        let footer = footer.or_else(|| {
            if !sample.swap_available || sample.swap_total == 0 || area.height < 4 {
                return None;
            }
            let mut text = format!("{} in swap", crate::formatting::bytes(sample.swap_used));
            if idle_title && text.len() + 23 <= width {
                text.push_str(" · memory not tight");
            }
            (text.len() + 4 <= width)
                .then(|| Line::from(Span::styled(text, Style::default().fg(MUTED))))
        });
        let inner = draw_canvas_panel(frame, area, header_left, Some(header_right), footer);
        self.mark_if_linked(frame, area, Chart::Paging);
        if inner.height == 0 || inner.width <= GUTTER {
            return;
        }
        // Two rows for a quiet lane (name and reading), the rest to busy ones.
        let busy: Vec<bool> = lanes
            .iter()
            .map(|(_, history, _)| !shown(history).is_empty())
            .collect();
        let quiet_rows = 2 * busy.iter().filter(|busy| !**busy).count() as u16;
        let busy_count = busy.iter().filter(|busy| **busy).count() as u16;
        let constraints: Vec<Constraint> = busy
            .iter()
            .map(|busy| {
                if *busy || busy_count == 0 {
                    Constraint::Fill(1)
                } else if inner.height >= quiet_rows + 2 * busy_count {
                    Constraint::Length(2)
                } else {
                    Constraint::Fill(1)
                }
            })
            .collect();
        let rows = Layout::vertical(constraints).split(inner);
        for ((name, history, metric), lane) in lanes.into_iter().zip(rows.iter()) {
            if lane.height == 0 {
                continue;
            }
            let current = history.back().and_then(|point| point.value);
            let swap = metric == ChartMetric::Swap;
            let mut reading = current;
            let mut color = if current.is_some_and(|v| v > 0) {
                history.back().map_or(MUTED, |point| point.tone.color())
            } else {
                MUTED
            };
            let label = if swap && idle_title {
                reading = (peak > 0).then_some(peak);
                if peak > 0 {
                    "peak"
                } else {
                    ""
                }
            } else if swap && idle {
                "swap · idle"
            } else if swap && single {
                if plain {
                    color = MUTED;
                }
                "now"
            } else {
                name
            };
            if !label.is_empty() {
                let style = Style::default().fg(if swap && idle_title {
                    MUTED
                } else {
                    Color::White
                });
                frame.render_widget(
                    Paragraph::new(label).style(style),
                    Rect::new(lane.x, lane.y, GUTTER - 1, 1),
                );
                frame.render_widget(
                    Paragraph::new(reading.map_or_else(|| "—".into(), crate::formatting::rate))
                        .style(Style::default().fg(color)),
                    Rect::new(lane.x, lane.y + lane.height.min(2) - 1, GUTTER - 1, 1),
                );
            }
            // Stretch the common window across the whole lane.
            let width = lane.width - GUTTER;
            let plot = Rect::new(lane.right() - width, lane.y, width, lane.height);
            let quiet = shown(history).is_empty();
            if quiet || swap {
                // Traffic always uses the same quiet zero axis.
                for x in plot.x..plot.right() {
                    frame.buffer_mut()[(x, plot.bottom() - 1)]
                        .set_symbol("─")
                        .set_fg(DIM);
                }
                if quiet {
                    continue;
                }
            }
            self.draw_sparkline(frame, plot, history, metric);
        }
    }

    /// Unified `requests` card when both prompt load and queue/sessions are
    /// enabled (the default Overview), or individual panels when one is hidden.
    pub(crate) fn draw_supporting_charts(
        &self,
        frame: &mut Frame,
        area: Rect,
        shown: &[crate::panels::Dashboard],
    ) {
        if !self.serving_stats()
            && area.width >= request_dashboard::UNIFIED_MIN_WIDTH
            && shown.contains(&crate::panels::Dashboard::PromptLoad)
            && shown.contains(&crate::panels::Dashboard::Sessions)
        {
            self.draw_unified_requests_chart(frame, area);
            return;
        }
        let columns = crate::panels::row_columns(self.grid(area), shown);
        for (column, dashboard) in columns.iter().zip(shown) {
            match dashboard {
                crate::panels::Dashboard::PromptLoad => self.draw_request_chart(frame, *column),
                crate::panels::Dashboard::Sessions => {
                    self.draw_operator_chart(frame, *column, Chart::Queue)
                }
                _ => {}
            }
        }
    }

    /// The cache panel plots the runtime's own disk traffic where the OS
    /// reports it: per-request reuse is in prompt load, and disk is where a
    /// cache stalls an answer. Without it, the reuse of each interval.
    pub(crate) fn cache_panel(&self) -> (&'static str, &VecDeque<ChartPoint>, ChartMetric) {
        (
            "KV cache",
            &self.collector.cache_history,
            ChartMetric::Cache,
        )
    }

    pub(crate) fn draw_workload_charts(
        &self,
        frame: &mut Frame,
        area: Rect,
        shown: &[crate::panels::Dashboard],
    ) {
        let columns = crate::panels::row_columns(self.grid(area), shown);
        for (column, dashboard) in columns.iter().zip(shown) {
            match dashboard {
                crate::panels::Dashboard::Generation => self.render_indicator_chart(
                    frame,
                    *column,
                    "generation",
                    &self.collector.generation_history,
                    ChartMetric::Generation,
                ),
                crate::panels::Dashboard::Prefill => self.render_indicator_chart(
                    frame,
                    *column,
                    "prefill",
                    &self.collector.prefill_history,
                    ChartMetric::Prefill,
                ),
                crate::panels::Dashboard::Gpu => self.draw_gpu_chart(frame, *column),
                _ => {}
            }
        }
    }

    /// Give the empty runtime panels' space to host readings on first use.
    /// Only filter the default layout, never the selection saved to disk.
    pub(crate) fn visible_panels(&self) -> crate::panels::Selection {
        use crate::panels::Dashboard;
        let mut panels = self.panels();
        if !self.collector.runtime_seen
            && self.collector.current.no_runtime()
            && self.collector.current.rate_ready
            && panels.is_default()
            && self.charts.arrangement.get().is_default()
        {
            for dashboard in [
                Dashboard::KvCache,
                Dashboard::PromptLoad,
                Dashboard::Sessions,
                Dashboard::Generation,
                Dashboard::Prefill,
            ] {
                panels.toggle(dashboard.id());
            }
        }
        panels
    }

    /// Which dashboards the Overview shows (`panels` in the config).
    pub(crate) fn panels(&self) -> crate::panels::Selection {
        crate::panels::Selection::from_value(self.settings.doc.get("panels"))
    }

    /// A single GPU column. Power and temperature keep their shared
    /// selection, so either opens the larger pair with Enter.
    fn draw_gpu_stack(&self, frame: &mut Frame, area: Rect) {
        let watts = self.shows_gpu_power();
        let temp = self.has_gpu_temperature();
        let pair = watts && temp;
        let share =
            self.charts
                .arrangement
                .get()
                .gpu_split
                .unwrap_or(if pair && !self.multi_gpu() {
                    1.0 / 3.0
                } else {
                    0.5
                });
        let [top, rest] = crate::overview_layout::apportion(
            area.height,
            [share, 1.0 - share],
            [4, if pair { 8 } else { 4 }],
        );
        let load = Rect::new(area.x, area.y, area.width, top);
        let sensors = Rect::new(area.x, load.bottom(), area.width, rest);
        let mut geometry = self.charts.geometry.get();
        geometry.gpu = Some([load, sensors]);
        geometry.gpu_column = true;
        self.charts.geometry.set(geometry);
        self.charts.gpu_power_split.set(true);
        self.render_indicator_chart(
            frame,
            load,
            self.gpu_chart_title(),
            &self.collector.gpu_history,
            ChartMetric::Gpu,
        );
        let [power, temperature] = if pair {
            crate::overview_layout::stacked(sensors, None)
        } else {
            [sensors, sensors]
        };
        if watts {
            self.render_indicator_chart(
                frame,
                power,
                "GPU power",
                &self.collector.gpu_power_history,
                ChartMetric::GpuPower,
            );
        }
        if temp && self.multi_gpu() {
            self.gpu_lanes(frame, temperature, crate::gpu_series::Metric::Temperature);
        } else if temp {
            let count = self
                .charts
                .visible_samples(Chart::GpuPower, usize::from(temperature.width - 8));
            crate::gpu_temperature::Plot::new(
                &self.collector.gpu_temperature_history,
                count,
                self.collector.current.temperature_unit,
                self.thresholds,
            )
            .draw(frame, temperature, true);
        }
        self.charts.register(Chart::GpuPower, sensors);
    }

    /// Keep at least four rows for load and four for the available sensors.
    pub(crate) fn draw_gpu_chart(&self, frame: &mut Frame, area: Rect) {
        let split = self.shows_gpu_sensors()
            && area.height >= 8
            && (!self.inference_active() || self.sensor_priority());
        self.charts.gpu_power_split.set(split);
        let (load, power) = if split {
            let [load, power] =
                crate::overview_layout::stacked(area, self.charts.arrangement.get().gpu_split);
            let mut geometry = self.charts.geometry.get();
            geometry.gpu = Some([load, power]);
            self.charts.geometry.set(geometry);
            (load, Some(power))
        } else {
            (area, None)
        };
        self.render_indicator_chart(
            frame,
            load,
            self.gpu_chart_title(),
            &self.collector.gpu_history,
            ChartMetric::Gpu,
        );
        if let Some(power) = power {
            self.draw_gpu_power_chart(frame, power);
        }
    }

    /// Two independent axes, one focus target and one time window.
    pub(crate) fn draw_gpu_power_chart(&self, frame: &mut Frame, area: Rect) {
        let has_power = self.shows_gpu_power();
        let pair = has_power && self.has_gpu_temperature() && area.width >= 36 && area.height >= 4;
        // Leave the degree axis one extra cell for three-digit Fahrenheit values.
        let mut power = area;
        let mut temperature = area;
        if pair {
            power.width = (area.width - 2) / 2;
            temperature.x = power.right() + 1;
            temperature.width = area.right() - temperature.x;
        }
        if self.multi_gpu() {
            if has_power && self.has_gpu_temperature() && !pair && area.height >= 4 {
                power.height = area.height / 2;
                temperature.y = power.bottom();
                temperature.height = area.bottom() - temperature.y;
            }
            if has_power {
                self.gpu_lanes(frame, power, crate::gpu_series::Metric::Power);
            }
            if !has_power || pair || temperature != power {
                self.gpu_lanes(frame, temperature, crate::gpu_series::Metric::Temperature);
            }
            self.charts.register(Chart::GpuPower, area);
            return;
        }
        if pair || !has_power {
            // The two panels show the same polls, even after zooming.
            let width = if pair {
                power.width - 7
            } else {
                temperature.width.saturating_sub(8)
            };
            let count = self
                .charts
                .visible_samples(Chart::GpuPower, usize::from(width));
            crate::gpu_temperature::Plot::new(
                &self.collector.gpu_temperature_history,
                count,
                self.collector.current.temperature_unit,
                self.thresholds,
            )
            .draw(frame, temperature, false);
        }
        if has_power {
            self.render_indicator_chart(
                frame,
                power,
                "GPU power",
                &self.collector.gpu_power_history,
                ChartMetric::GpuPower,
            );
        }
        // Either half expands and zooms the pair together.
        self.charts.register(Chart::GpuPower, area);
    }

    /// `clock held 1204/1578 MHz` in red, while the GPU is at least 90%
    /// busy below 90% of its highest clock (`SocReading::held_clock`).
    fn held_clock_edge(&self) -> Option<Line<'static>> {
        let (mhz, max) = self
            .collector
            .current
            .soc
            .and_then(|soc| soc.held_clock())?;
        Some(Line::from(Span::styled(
            format!(" clock held {mhz}/{max} MHz "),
            Style::default().fg(RED).add_modifier(Modifier::BOLD),
        )))
    }

    /// Recent history without axes. Keep lines where there are at least
    /// three rows, and use eighth-block sparklines in shorter plots.
    pub(crate) fn draw_sparkline(
        &self,
        frame: &mut Frame,
        area: Rect,
        history: &VecDeque<ChartPoint>,
        metric: ChartMetric,
    ) {
        if area.is_empty() {
            return;
        }
        let width = usize::from(area.width);
        let visible = self.charts.visible_samples(Chart::from(metric), width);
        let mut samples = chart_columns(history, visible);
        if metric == ChartMetric::Gpu {
            crate::gpu_plot::trace(
                frame,
                area,
                &samples,
                100,
                Some((
                    self.thresholds.gpu_warn_load,
                    self.thresholds.gpu_critical_load,
                )),
            );
            return;
        }
        if metric == ChartMetric::Swap {
            // Grade before stretching. A wide bar at high zoom is still one poll.
            // Retain slowdown attribution even for a single interval.
            let high = |v: u64| v > 0 && v >= self.thresholds.swap_warn_rate;
            let mut previous_high = history
                .iter()
                .rev()
                .nth(visible)
                .and_then(|point| point.value)
                .is_some_and(high);
            for point in &mut samples {
                let above = point.value.is_some_and(high);
                if above && !previous_high && point.tone != Tone::Unusual {
                    point.tone = Tone::Blue;
                }
                previous_high = above;
            }
        }
        if matches!(metric, ChartMetric::Prefill | ChartMetric::Swap) {
            for point in &mut samples {
                point.value = point.value.filter(|value| *value > 0);
            }
        }
        let points = stretch_chart_columns(&samples, width);
        if area.height >= 3 && chart_form(metric) == ChartForm::Line {
            let mut cells = vec![vec![TraceCell::EMPTY; width]; usize::from(area.height)];
            draw_trace(
                &mut cells,
                &points,
                metric,
                chart_scale(history, metric, visible),
                self.thresholds,
            );
            crate::chart_render::paint_trace(frame, area, &cells);
            return;
        }
        let percent = matches!(
            metric,
            ChartMetric::Memory | ChartMetric::Gpu | ChartMetric::Cache
        );
        // Paging and compression are judged against their warning rates, as
        // on the full chart: a trickle stays a small bar, not a full one.
        let floor = match metric {
            ChartMetric::Swap | ChartMetric::FileIo => self.thresholds.swap_warn_rate,
            ChartMetric::Compression => self.thresholds.compression_warn_rate,
            _ => 1,
        };
        let ceiling = if percent {
            100
        } else {
            points
                .iter()
                .filter_map(|point| point.value)
                .max()
                .unwrap_or(0)
                .max(floor)
                .max(1)
        };
        draw_bars(frame, area, &points, ceiling, |value| {
            if percent {
                normalize_chart_value(metric, value)
            } else {
                value
            }
        });
    }

    /// The composition samples behind each memory chart column, aligned with
    /// the memory history exactly as its points are: the newest at the right,
    /// spread over the plot width.
    pub(crate) fn composition_columns(
        &self,
        visible: usize,
        width: usize,
    ) -> Vec<Option<[u64; 5]>> {
        window_columns(&self.collector.composition_history, visible, width)
    }

    /// GPU memory in use per plot column, over the same window.
    pub(crate) fn gpu_memory_columns(&self, visible: usize, width: usize) -> Vec<Option<u64>> {
        window_columns(&self.collector.gpu_memory_history, visible, width)
    }

    pub(crate) fn lane_speeds(&self, metric: ChartMetric) -> &VecDeque<Vec<(String, u64)>> {
        if metric == ChartMetric::Prefill {
            &self.collector.request_history.prefill_requests
        } else {
            &self.collector.generation_requests
        }
    }

    /// A generation lane's label and colour: the request's plain `#N` name.
    pub(crate) fn generation_lane_name(&self, key: &str) -> (String, Color) {
        (self.collector.request_history.name_of_id(key), MUTED)
    }

    pub(crate) fn gpu_chart_title(&self) -> &'static str {
        if self.collector.current.has_discrete_gpus() && self.collector.current.gpus.len() > 1 {
            "GPU max"
        } else {
            "GPU"
        }
    }

    pub(crate) fn render_indicator_chart(
        &self,
        frame: &mut Frame,
        area: Rect,
        name: &'static str,
        history: &VecDeque<ChartPoint>,
        metric: ChartMetric,
    ) {
        self.charts.register(Chart::from(metric), area);
        if self.multi_gpu() && matches!(metric, ChartMetric::Gpu | ChartMetric::GpuPower) {
            let kind = if metric == ChartMetric::Gpu {
                crate::gpu_series::Metric::Load
            } else {
                crate::gpu_series::Metric::Power
            };
            self.gpu_lanes(frame, area, kind);
            self.mark_if_linked(frame, area, Chart::from(metric));
            return;
        }
        if self.inference_active()
            && !self.charts.expanded
            && area.width >= 34
            && area.height >= 5
            && matches!(metric, ChartMetric::Generation | ChartMetric::Prefill)
            && !self.collector.inference.is_empty()
        {
            return self.inference_rate(frame, area, name, history, metric);
        }
        let zoom = usize::from(self.charts.zoom(Chart::from(metric)));
        let sample = &self.collector.current;
        let current = history.back().and_then(|point| point.value);
        let current_label = self.chart_reading(area, history, metric);
        let current_tone = history
            .back()
            .map(|point| point.tone)
            .unwrap_or(Tone::Muted);
        let current_tone = if metric == ChartMetric::Memory {
            self.collector.current.pressure_tone
        } else if metric == ChartMetric::Gpu {
            current.map_or(Tone::Muted, |v| metric.tone(v, self.thresholds))
        } else {
            current_tone
        };
        let rate_chart = matches!(metric, ChartMetric::Generation | ChartMetric::Prefill);
        let label_width = if crate::lane_chart::lanes(metric) {
            // Room for a direction's arrow beside its rate.
            14
        } else if metric.is_byte_rate() {
            12
        } else if rate_chart
            || metric == ChartMetric::Gpu
            || (metric == ChartMetric::GpuPower && self.charts.geometry.get().gpu_column)
        {
            6
        } else {
            5
        }
        .min(area.width.saturating_sub(2) as usize);
        let plot_width = (area.width.saturating_sub(2) as usize).saturating_sub(label_width);
        let visible_count = self.charts.visible_samples(Chart::from(metric), plot_width);
        let visible_missing = history
            .iter()
            .rev()
            .take(visible_count)
            .all(|point| point.value.is_none());
        // Paging and compression are judged against their warning rates: the
        // axis never shrinks below one, so a trickle stays a small bar and the
        // threshold has a place on the chart.
        let warning = match metric {
            ChartMetric::Swap | ChartMetric::FileIo => Some(self.thresholds.swap_warn_rate),
            ChartMetric::Compression => Some(self.thresholds.compression_warn_rate),
            _ => None,
        };
        // A speed chart draws its usual speed: dashed and grey while the
        // speed is healthy, so a fall shows before it is called a slowdown;
        // solid in the anomaly colour while slow, and the gap under it is
        // the drop. Until a usual speed is known, the plain midline.
        let insight = &sample.correlation;
        let slowed =
            insight.concerns(metric) && insight.is_material_drop() && !insight.is_sharing();
        let normal = insight
            .episode
            .filter(|episode| slowed && episode.reference > 0.0)
            .map(|episode| (episode.reference * 10.0).round() as u64);
        let usual = insight
            .usual_speed
            .filter(|_| rate_chart && insight.concerns(metric))
            .map(|(usual, _)| (usual * 10.0).round() as u64)
            .filter(|usual| *usual > 0);
        let (warning, guide_tone) = match (normal, usual) {
            (Some(normal), _) => (Some(normal), Tone::Unusual),
            (None, Some(usual)) => (Some(usual), Tone::Muted),
            (None, None) => (warning, Tone::Yellow),
        };
        let speed_guide = normal.or(usual).is_some();
        let scale = chart_scale(history, metric, visible_count);
        let scale = match warning {
            Some(rate) => (
                0,
                scale.1.max(if metric.is_byte_rate() && !speed_guide {
                    crate::chart_scale::ceiling_bytes(rate, 1)
                } else {
                    crate::chart_scale::ceiling(rate, if speed_guide { 10 } else { 1 })
                }),
            ),
            None => scale,
        };
        let top_axis = chart_axis_label(metric, scale.1);
        let (average, peak) = chart_stats_for_width(history, metric, visible_count);
        let window = format!(
            "{} · {zoom}×",
            chart_window_label(history.len().min(visible_count), self.interval)
        );
        // Two corners, two spaces around each field and a divider.
        // Compact panels only need their two margins, divider and end space.
        // Include the actual icon width when the terminal supports it.
        let padding = if crate::theme::has_panel_border(area) {
            7
        } else {
            4
        };
        let room = usize::from(area.width.saturating_sub(padding));
        let fits = |name: &str, label: &str| {
            heading_span(name).width() + Line::from(label).width() <= room
        };
        // Narrow rate charts keep their precision and the per-second unit.
        let current_label = if (metric == ChartMetric::Prefill && !fits(name, &current_label))
            || (metric == ChartMetric::Generation && !fits("gen", &current_label))
        {
            current_label.replace(" tok/s", "/s")
        } else {
            current_label
        };
        let crowded = |name: &str| !fits(name, &current_label);
        let name = if metric == ChartMetric::Generation && crowded(name) {
            "gen"
        } else if metric == ChartMetric::Prefill && crowded(name) {
            "pref"
        } else if metric == ChartMetric::Disk && crowded(name) {
            "disk"
        } else if metric == ChartMetric::Gpu && name == "GPU" && !crowded("GPU load") {
            "GPU load"
        } else if metric == ChartMetric::GpuPower && crowded(name) {
            if crowded("power") {
                "W"
            } else {
                "power"
            }
        } else if metric == ChartMetric::Memory && area.width < 20 {
            "RAM"
        } else {
            name
        };
        let mut title = Line::from(vec![heading_span(name)]);
        // Which colour or shade is which source, where the edge holds it.
        let legend = if slowed
            && history
                .iter()
                .rev()
                .take(visible_count)
                .any(|p| p.tone == Tone::Unusual)
        {
            vec![
                Span::styled("■ ", Style::default().fg(UNUSUAL)),
                Span::styled("slowdown", Style::default().fg(MUTED)),
            ]
        } else {
            chart_legend(metric, history, visible_count)
        };
        let legend_width: usize = legend.iter().map(Span::width).sum();
        let reading_width = Line::from(current_label.as_str()).width();
        if !legend.is_empty() && title.width() + 2 + legend_width + reading_width <= room {
            title.spans.push(Span::raw("  "));
            title.spans.extend(legend);
        }
        // Whole metadata fields fit or disappear. Never clip a token rate,
        // unit, time window or PID to squeeze in lower-priority statistics.
        let mut details = Vec::new();
        if self.charts.expanded {
            details.push(window);
        }
        // Memory's history is RAM by kind. The GPU's live reading
        // already describes a flat window, so skip duplicate figures.
        let by_kind =
            metric == ChartMetric::Memory && crate::memory_composition::segments(sample).is_some();
        let low = if metric == ChartMetric::Gpu {
            history
                .iter()
                .rev()
                .take(visible_count)
                .filter_map(|p| p.value)
                .min()
        } else {
            None
        };
        if average.is_some() && !by_kind && low != peak {
            if let Some(low) = low {
                details.push(format!("low {low}%"));
            }
            details.extend([
                format!("avg {}", chart_stat_label(metric, average)),
                format!("peak {}", chart_stat_label(metric, peak)),
            ]);
        }
        // What this chart's slowdowns are judged against.
        if let Some((usual, slow_below)) = insight.usual_speed.filter(|_| insight.concerns(metric))
        {
            details.push(format!("usual {usual:.1} · slow below {slow_below:.1}"));
        }
        if let Some(episode) = insight.episode.filter(|_| slowed) {
            details.push(format!(
                "slow {:.0}s · low {:.1}",
                episode.seconds, episode.low
            ));
        }
        // The Overview shares one window, shown once in the top bar; only an
        // expanded chart, which zooms on its own, names its window here.
        let gpu_column = self.charts.geometry.get().gpu_column
            && matches!(metric, ChartMetric::Gpu | ChartMetric::GpuPower);
        if (self.charts.expanded || (metric == ChartMetric::Gpu && !gpu_column)) && area.width >= 38
        {
            for detail in &details {
                let span = Span::styled(format!(" · {detail}"), Style::default().fg(MUTED));
                if title.width() + span.width() + reading_width <= room {
                    title.spans.push(span);
                }
            }
        }
        // Leave a spare space for the close mark where the edge allows it.
        let end = if title.width() + reading_width < room {
            "  "
        } else {
            " "
        };
        let reading = Line::from(Span::styled(
            format!("{current_label}{end}"),
            Style::default()
                .fg(current_tone.color())
                .add_modifier(Modifier::BOLD),
        ));
        let summary = self.chart_summary(area, history, metric).map(|summary| {
            // Keep units for a phase-only title and for the scale of
            // per-request lanes. A rate in the title already carries them.
            let text = if rate_chart && current_label.contains("tok/s") {
                if summary == "tok/s" {
                    ""
                } else {
                    summary.strip_prefix("tok/s · ").unwrap_or(&summary)
                }
            } else {
                &summary
            };
            whole_fields(text, usize::from(area.width.saturating_sub(4)))
        });
        // A closed paging panel says its state on its one row, not its edge.
        let closed = matches!(
            metric,
            ChartMetric::Swap | ChartMetric::FileIo | ChartMetric::Compression
        ) && area.height <= 3;
        let summary = if closed { None } else { summary };
        // The GPU power chart's edge says a held clock, in red, while there
        // is one; nothing else is said there.
        let held = (metric == ChartMetric::GpuPower)
            .then(|| self.held_clock_edge())
            .flatten();
        let summary = if held.is_some() {
            Some(String::new())
        } else {
            summary
        };
        let footer = summary.map(|summary| {
            let summary = if rate_chart {
                if area.width < 38 {
                    summary
                        .replace(" gen", "")
                        .replace(" prefill", "")
                        .replace("server avg", "avg")
                } else {
                    summary
                }
            } else {
                summary
            };
            // The panel behind a slowdown carries its tag at the right of
            // this footer; a summary that would run into it gives way.
            let tag = if drop_marks::linked(insight) == Some(Chart::from(metric)) {
                let room = drop_marks::tag_room(area.width) / 2;
                Line::from(drop_marks::tag(insight, room).as_str()).width()
            } else {
                0
            };
            let summary = if tag > 0
                && Line::from(summary.as_str()).width() + tag + 4 > usize::from(area.width)
            {
                String::new()
            } else {
                summary
            };
            // While generation is slow, its chart says why under the trace
            // that shows it, in the anomaly colour: ▼ and what else is unusual.
            let room = usize::from(area.width.saturating_sub(4));
            if rate_chart && !slowed {
                if let Some(legend) = past_slowdown(history, visible_count, &summary, room) {
                    return legend;
                }
            }
            let reason = slowed
                .then(|| {
                    let lead = insight.lead.split(" → ").next().unwrap_or("");
                    let mut reasons = Vec::new();
                    if !lead.is_empty() {
                        reasons.push(format!("▼ {lead}"));
                        reasons.push(format!("▼ {}", lead.split(" · ").next().unwrap_or("")));
                        reasons.push(format!("▼ {}", lead.split(" (").next().unwrap_or("")));
                    }
                    if insight.cause == crate::domain::CorrelationCause::None {
                        reasons.push(format!(
                            "▼ usual → median of last {} slow samples",
                            crate::domain::SLOW_SAMPLES
                        ));
                        reasons.push("▼ cause unknown".into());
                    } else {
                        reasons.push(format!("▼ {}", insight.cause.label()));
                    }
                    reasons.push("▼".to_owned());
                    reasons
                        .into_iter()
                        .find(|text| Line::from(text.as_str()).width() + 2 <= room)
                })
                .flatten();
            match reason {
                Some(reason) => Line::from(Span::styled(
                    reason,
                    Style::default()
                        .fg(Tone::Unusual.color())
                        .add_modifier(Modifier::BOLD),
                )),
                None if summary.is_empty() => held.clone().unwrap_or_default(),
                None => Line::from(Span::styled(
                    summary,
                    Style::default().fg(match metric {
                        ChartMetric::Gpu => current_tone.color(),
                        _ => MUTED,
                    }),
                )),
            }
        });
        // Reserve the narrow column's title for the current reading.
        // Sensor warnings and device limits take priority over statistics.
        let footer = footer.or_else(|| {
            if !gpu_column
                || peak.is_none()
                || low == peak
                || metric != ChartMetric::Gpu
                || drop_marks::linked(insight) == Some(Chart::Gpu)
            {
                return None;
            }
            let text = whole_fields(
                &details.join(" · "),
                usize::from(area.width.saturating_sub(4)),
            );
            Some(Line::styled(text, Style::default().fg(MUTED)))
        });
        let mut inner = draw_canvas_panel(frame, area, title, Some(reading), footer);
        self.mark_if_linked(frame, area, Chart::from(metric));
        if inner.is_empty() {
            return;
        }
        if closed {
            // The panel's state over the window it would chart, not the last
            // poll: traffic that comes and goes would flip the words every
            // second. How it came and went is the small history beside them.
            let peak = history
                .iter()
                .rev()
                .take(visible_count)
                .filter_map(|point| point.value)
                .max();
            let unread = !sample.rate_ready || sample.paging_unavailable;
            let text = match metric {
                ChartMetric::Swap => {
                    let state = match peak {
                        _ if unread => "swap traffic unavailable",
                        Some(peak) if peak >= self.thresholds.swap_warn_rate => {
                            "swapping: memory is short"
                        }
                        Some(peak) if peak > 0 => "light swapping",
                        _ => "no swapping",
                    };
                    let held = if sample.swap_available && sample.swap_total > 0 {
                        crate::memory_headroom::of_total(sample.swap_used, sample.swap_total)
                    } else if sample.swap_available {
                        "0 B".into()
                    } else {
                        "—".into()
                    };
                    whole_fields(
                        &format!("{state} · {held} swap used"),
                        usize::from(inner.width),
                    )
                }
                ChartMetric::FileIo => match peak {
                    _ if unread => "file paging unavailable",
                    Some(peak) if peak > 0 && sample.memory_tight() => {
                        "file paging · memory is tight"
                    }
                    Some(peak) if peak > 0 => "file paging · memory not tight",
                    _ => "no file paging",
                }
                .into(),
                _ => match peak {
                    None => "Compression unavailable",
                    Some(0) => "No compression traffic",
                    _ if current_tone == Tone::Unusual => "Elevated during slowdown",
                    Some(peak) if peak >= self.thresholds.compression_warn_rate => {
                        "Elevated compression"
                    }
                    _ => "Below warning rate",
                }
                .into(),
            };
            let width = Line::from(text.as_str()).width() as u16;
            frame.render_widget(
                Paragraph::new(text).style(Style::default().fg(MUTED)),
                Rect::new(inner.x, inner.y, inner.width, 1),
            );
            let room = inner.width.saturating_sub(width + 2);
            if room >= 8 && peak.is_some_and(|peak| peak > 0) {
                self.draw_sparkline(
                    frame,
                    Rect::new(inner.right() - room, inner.y, room, 1),
                    history,
                    metric,
                );
            }
            return;
        }
        // Each panel's own rows above its plot; a panel that says all it
        // has to say in them is done.
        if self.draw_panel_rows(frame, area, &mut inner, history, metric, current_tone) {
            return;
        }
        let compact_percent =
            inner.height < 3 && matches!(metric, ChartMetric::Memory | ChartMetric::Gpu);
        if compact_percent {
            let measured = current.map(|value| (value as f64, format!("{value}%"), current_tone));
            if let Some((value, label, tone)) = measured {
                let tail = format!(" {label}");
                let bar_w = usize::from(inner.width).saturating_sub(tail.len());
                let mut spans = stipple_meter(value, bar_w, tone.color());
                spans.push(Span::styled(tail, Style::default().fg(tone.color())));
                frame.render_widget(
                    Paragraph::new(Line::from(spans)),
                    Rect::new(inner.x, inner.y, inner.width, 1),
                );
                if inner.height > 1 {
                    self.draw_sparkline(
                        frame,
                        Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1),
                        history,
                        metric,
                    );
                }
            } else {
                frame.render_widget(
                    Paragraph::new(if inner.width < 19 {
                        "Unavailable"
                    } else {
                        "Reading unavailable"
                    })
                    .style(Style::default().fg(MUTED)),
                    inner,
                );
            }
            return;
        }
        if visible_missing {
            // While a prompt is in hand the panel says so: "no prompts
            // read" or "no samples" beside a prompt that has been read for
            // minutes contradicts the rest of the screen.
            let in_hand = request_dashboard::prompt_phase(&self.collector.request_history, sample)
                .and_then(|phase| match metric {
                    ChartMetric::Cache => Some(phase.cache_words(inner.width)),
                    ChartMetric::Generation => phase.generation_words(inner.width),
                    ChartMetric::Prefill => Some(phase.prefill_words(inner.width)),
                    _ => None,
                });
            // One vocabulary for absent data: "in this window" when older
            // samples exist, "yet" when none have been captured.
            let idle = match metric {
                // Hit rate needs prompt tokens read in the window.
                ChartMetric::Cache
                    if history.iter().any(|point| point.value.is_some()) && inner.width >= 30 =>
                {
                    "No prompts read in this window"
                }
                // The badge and the panel's title already say idle. A panel
                // too narrow for the sentence gets a shorter one, whole.
                _ if history.iter().any(|point| point.value.is_some()) => {
                    if inner.width >= 25 {
                        "No samples in this window"
                    } else {
                        "No samples in window"
                    }
                }
                ChartMetric::Cache if inner.width < 20 => "No cache samples",
                ChartMetric::Cache => "No cache samples yet",
                ChartMetric::Generation | ChartMetric::Prefill
                    if sample.llm_status == "untracked" =>
                {
                    if inner.width >= 34 {
                        "Busy outside oMLX · no live rates"
                    } else {
                        "No live rates"
                    }
                }
                // A prompt read before mlxtop started was not seen.
                ChartMetric::Prefill if inner.width >= 36 => "No prompt read since mlxtop started",
                ChartMetric::Generation | ChartMetric::Prefill => "No rate samples yet",
                _ => "No samples yet",
            };
            let message = in_hand.unwrap_or_else(|| idle.to_owned());
            frame.render_widget(
                Paragraph::new(message)
                    .alignment(Alignment::Center)
                    .style(Style::default().fg(MUTED)),
                Rect::new(
                    inner.x,
                    inner.y + inner.height.saturating_sub(1) / 2,
                    inner.width,
                    1,
                ),
            );
            return;
        }
        // In Overview's compact KV cache panel, a horizontal cached-vs-computed
        // share bar plus a time-aligned hit/miss strip replaces vertical
        // full-height bars (which look like a green barcode on healthy runs).
        // Expanding the panel (`Enter`) or giving it >=7 plot rows shows the
        // full 0–100% history plot.
        if metric == ChartMetric::Cache && !self.charts.expanded && inner.height <= 6 {
            self.draw_cache_gauge_panel(frame, inner, history);
            return;
        }
        // Zero is a measurement, not an absent sample. Keep the zero trace
        // and its gaps, but do not invent a 1 B/s ceiling for an idle window.
        let paging_idle = metric.is_byte_rate() && peak == Some(0);
        if rate_chart && inner.height < 3 {
            self.draw_sparkline(frame, inner, history, metric);
            return;
        }

        // Historical observations end where sampling stopped. Explain the
        // trailing gap without drawing a zero or holding the old rate live.
        if current.is_none() && inner.height >= 4 && !rate_chart && metric != ChartMetric::Cache {
            if let Some((observed_at, value)) = history
                .iter()
                .rev()
                .take(visible_count)
                .find_map(|point| point.value.map(|value| (point.observed_at, value)))
            {
                let value_label = chart_stat_label(metric, Some(value));
                let mut label = if rate_chart {
                    format!("last sample {value_label} tok/s")
                } else if metric == ChartMetric::Cache {
                    format!("last interval {value_label}")
                } else {
                    format!("last {value_label}")
                };
                if Line::from(label.as_str()).width() > usize::from(inner.width) {
                    label = if rate_chart {
                        format!("last {value_label} tok/s")
                    } else {
                        format!("last int {value_label}")
                    };
                }
                let with_age = format!("{label} · {}", telemetry_age(Some(observed_at)));
                if Line::from(with_age.as_str()).width() <= usize::from(inner.width) {
                    label = with_age;
                }
                frame.render_widget(
                    Paragraph::new(label).style(Style::default().fg(MUTED)),
                    Rect::new(inner.x, inner.y, inner.width, 1),
                );
                inner.y += 1;
                inner.height -= 1;
            }
        }

        if (gpu_column || metric == ChartMetric::Gpu) && inner.height >= 2 {
            crate::gpu_plot::history(
                frame,
                inner,
                history,
                visible_count,
                scale.1,
                |v| chart_axis_label(metric, v),
                (metric == ChartMetric::Gpu).then_some((
                    self.thresholds.gpu_warn_load,
                    self.thresholds.gpu_critical_load,
                )),
            );
            return;
        }
        // Disk traffic: what was read and what was written, a lane each.
        if crate::lane_chart::lanes(metric) {
            // Paging is judged against its warning rate; the engine's own
            // disk traffic against a megabyte a second.
            let floor = if metric == ChartMetric::Disk {
                crate::domain::MIB
            } else {
                self.thresholds.swap_warn_rate
            };
            crate::lane_chart::draw(frame, inner, history, visible_count, label_width, floor);
            return;
        }
        // Overview retains one engine timeline as requests come and go.
        if rate_chart
            && self.charts.expanded
            && crate::lane_chart::requests(
                frame,
                inner,
                history,
                self.lane_speeds(metric),
                visible_count,
                metric,
                &|key| self.generation_lane_name(key),
            )
        {
            return;
        }
        // Reserve large numerals for expansion. Keep the Overview plot
        // at full height even as the latest rate switches to or from zero.
        if rate_chart && self.charts.expanded && inner.height >= 10 && inner.width >= 40 {
            if let Some(value) = current.filter(|value| *value > 0) {
                let figure = format!("{:.1}", value as f64 / 10.0);
                let digits = crate::chart_render::big_digits(&figure);
                let digit_w = Line::from(digits[0].as_str()).width();
                if digit_w + 10 <= usize::from(inner.width) {
                    let live = match metric {
                        ChartMetric::Generation => sample.llm_generation_tps_live,
                        ChartMetric::Prefill => sample.llm_prefill_tps_live,
                        _ => false,
                    };
                    let unit_line = if live {
                        "tok/s · live"
                    } else {
                        "tok/s · last"
                    };
                    let compare = insight
                        .usual_speed
                        .filter(|_| insight.concerns(metric))
                        .map(|(usual, _)| format!("usual {usual:.1} ──▶ now"))
                        .unwrap_or_default();
                    let accent = current_tone.color();
                    for (row, glyph_row) in digits.iter().enumerate() {
                        let mut spans = vec![Span::styled(
                            glyph_row.clone(),
                            Style::default()
                                .fg(Color::White)
                                .add_modifier(Modifier::BOLD),
                        )];
                        match row {
                            0 => {
                                spans.push(Span::raw("  "));
                                spans.push(Span::styled(unit_line, Style::default().fg(accent)));
                            }
                            1 if !compare.is_empty() => {
                                spans.push(Span::raw("  "));
                                spans.push(Span::styled(
                                    compare.clone(),
                                    Style::default().fg(MUTED),
                                ));
                            }
                            _ => {}
                        }
                        frame.render_widget(
                            Paragraph::new(Line::from(spans)),
                            Rect::new(inner.x, inner.y + row as u16, inner.width, 1),
                        );
                    }
                    inner.y += 4;
                    inner.height -= 4;
                }
            }
        }
        let plot_height = inner.height as usize;
        // Render the newest sample at the right edge and let older samples
        // leave from the left. Every displayed column maps to one captured
        // sample: smoothing uses only the causal prefix and the current chart
        // resolution. Auto-scaling changes coordinates, never captured values,
        // ordering or colors; there is no future-sample smoothing.
        let form = chart_form(metric);
        let bars = form == ChartForm::Bars;
        // Bars retain raw samples, including brief dips in load.
        let points = if bars || rate_chart {
            chart_columns(history, visible_count)
        } else {
            chart_columns_for_plot(history, visible_count, metric, plot_height, scale)
        };
        let visible_points = stretch_chart_columns(&points, plot_width);
        let axis_rows = plot_height;
        let mut cells = vec![vec![TraceCell::EMPTY; plot_width]; plot_height];
        // The reference line: a rate chart's warning threshold where it has
        // one, otherwise the middle of the axis.
        let guide_row = match warning {
            Some(rate) => trace_point(chart_display_value(metric, rate, scale), plot_height)
                .map(|(row, _)| row)
                .filter(|row| row + 1 < plot_height),
            None => (!paging_idle).then_some(axis_rows.saturating_sub(1) / 2),
        };
        for (row, row_cells) in cells.iter_mut().enumerate() {
            let guide = if row + 1 == axis_rows {
                // Thin quiet baseline beneath both trend bars and stepped lines.
                Some(('─', Tone::Muted))
            } else if Some(row) == guide_row {
                Some((
                    if normal.is_some() { '━' } else { '┄' },
                    if warning.is_some() {
                        guide_tone
                    } else {
                        Tone::Muted
                    },
                ))
            } else {
                None
            };
            if let Some((glyph, tone)) = guide {
                row_cells.fill(TraceCell { glyph, tone });
            }
        }

        if bars {
            // With two or more columns per sample, the last one of each stays
            // empty for discrete bursts. Both token charts keep adjoining
            // columns so consecutive measurements appear as one run.
            let samples = points.len().max(1);
            let gaps = !rate_chart
                && plot_width >= 2 * samples
                && !matches!(metric, ChartMetric::Gpu | ChartMetric::GpuPower);
            for (column, point) in visible_points.iter().enumerate() {
                let Some(value) = point.value else {
                    continue;
                };
                // A measured pause between prompt bursts belongs on the
                // quiet axis. A blue tick would look like continuing work.
                if metric == ChartMetric::Prefill && value == 0 {
                    continue;
                }
                if gaps && (column + 1) * samples / plot_width != column * samples / plot_width {
                    continue;
                }
                // A cache interval is a full bar, split into hit and computed.
                let value = if metric == ChartMetric::Cache && point.split.is_some() {
                    100
                } else {
                    value
                };
                let display_value = chart_display_value(metric, value, scale);
                let glyphs = baseline_bar(bar_cells(display_value, plot_height), value);
                // A partial cached cell shares its background with the
                // computed part. Rounding up to a full row turns 95% into 100%.
                let lower = point.split.map(|split| {
                    bar_cells(chart_display_value(metric, split.lower, scale), plot_height)
                });
                for (height, glyph) in glyphs.into_iter().enumerate() {
                    let (glyph, tone) = match (
                        point.split,
                        lower.as_ref().and_then(|cells| cells.get(height)),
                    ) {
                        (Some(split), Some(&part)) if metric == ChartMetric::Cache => {
                            (part, split.lower_tone)
                        }
                        (Some(split), Some(_)) => (glyph, split.lower_tone),
                        (Some(split), None) => (glyph, split.upper_tone),
                        _ => (glyph, point.tone),
                    };
                    cells[plot_height - 1 - height][column] = TraceCell { glyph, tone };
                }
            }
        } else {
            draw_trace(&mut cells, &visible_points, metric, scale, self.thresholds);
        }

        let mut lines = Vec::with_capacity(plot_height);
        for (row, row_cells) in cells.iter().enumerate() {
            let label = if row == 0 && !paging_idle {
                format!("{top_axis} ")
            } else if row + 1 == axis_rows {
                format!("{} ", chart_axis_label(metric, scale.0))
            } else if Some(row) == guide_row && scale.1.saturating_sub(scale.0) > 1 {
                format!(
                    "{} ",
                    chart_axis_label(metric, warning.unwrap_or(scale.0 + (scale.1 - scale.0) / 2))
                )
            } else {
                String::new()
            };
            let mut spans = vec![Span::styled(
                format!("{label:>label_width$}"),
                Style::default().fg(DIM),
            )];
            let mut run = String::new();
            let mut run_style = None;
            for (column, cell) in row_cells.iter().enumerate() {
                let quiet_guide = cell.tone == Tone::Muted && matches!(cell.glyph, '─' | '┄');
                let color = if quiet_guide {
                    DIM
                } else if bars && self.terminal_caps.enhanced() {
                    self.terminal_caps
                        .gradient_bar_color(cell.tone.color(), row, plot_height)
                } else {
                    cell.tone.color()
                };
                let mut style = Style::default().fg(color);
                let mut glyph = cell.glyph;
                if glyph == '█' {
                    // Filled backgrounds avoid seams between terminal rows.
                    style = style.bg(color);
                    glyph = ' ';
                } else if metric == ChartMetric::Cache
                    && matches!(glyph, '▁' | '▂' | '▃' | '▄' | '▅' | '▆' | '▇')
                {
                    if let Some(split) = visible_points[column].split {
                        style = style.bg(split.upper_tone.color());
                    }
                }
                if run_style != Some(style) {
                    if let Some(old) = run_style {
                        spans.push(Span::styled(std::mem::take(&mut run), old));
                    }
                    run_style = Some(style);
                }
                run.push(glyph);
            }
            if let Some(style) = run_style {
                spans.push(Span::styled(run, style));
            }
            lines.push(Line::from(spans));
        }
        frame.render_widget(Paragraph::new(Text::from(lines)), inner);
        // An idle disk panel keeps its baseline: the rows above it say what
        // the cache holds, and a sentence would cover them.
        // An idle paging panel keeps its baseline too: "no paging" is
        // already its bottom edge, and a sentence repeating it is noise.
        if paging_idle
            && inner.height >= 4
            && !matches!(
                metric,
                ChartMetric::Disk | ChartMetric::Swap | ChartMetric::FileIo
            )
        {
            frame.render_widget(
                Paragraph::new(match (metric, inner.width >= 32) {
                    (ChartMetric::Compression, true) => "No compression in this window",
                    (ChartMetric::Compression, false) => "No compression",
                    (ChartMetric::Disk, true) => "No disk reads or writes in this window",
                    (ChartMetric::Disk, false) => "Disk idle",
                    (_, true) => "No paging traffic in this window",
                    (_, false) => "No paging traffic",
                })
                .alignment(Alignment::Center)
                .style(Style::default().fg(MUTED)),
                Rect::new(inner.x, inner.y + inner.height / 2 - 1, inner.width, 1),
            );
        }
    }

    /// Compact KV cache panel: a horizontal cached-vs-computed share gauge for
    /// the visible interval history plus a time-aligned event strip (`hits`)
    /// underneath, replacing tall green vertical barcodes on healthy sessions.
    fn draw_cache_gauge_panel(
        &self,
        frame: &mut Frame,
        inner: Rect,
        history: &VecDeque<ChartPoint>,
    ) {
        let prefix = if inner.width >= 18 { "hits " } else { "" };
        let strip_w = usize::from(inner.width).saturating_sub(prefix.len()).max(1);
        let strip_visible = self.charts.visible_samples(Chart::Cache, strip_w);
        let points = chart_columns(history, strip_visible);

        // Summarise only measured intervals in the visible window (never
        // substituting the server's lifetime average).
        let (mut sum, mut count, mut misses, mut cold_opens) = (0_u64, 0_u64, 0_u64, 0_u64);
        let (mut any_unusual, mut any_red, mut any_yellow) = (false, false, false);
        for point in history.iter().rev().take(strip_visible) {
            let Some(raw) = point.value else {
                continue;
            };
            let value = normalize_chart_value(ChartMetric::Cache, raw);
            sum = sum.saturating_add(value);
            count += 1;
            match point.tone {
                Tone::Unusual => {
                    any_unusual = true;
                    misses += 1;
                }
                Tone::Red => {
                    any_red = true;
                    misses += 1;
                }
                Tone::Yellow => {
                    any_yellow = true;
                    misses += 1;
                }
                Tone::Cyan if value == 0 => cold_opens += 1,
                _ => {}
            }
        }
        let avg_hit = if count > 0 {
            ((sum * 2 + count) / (2 * count)).min(100)
        } else {
            return;
        };
        let computed_color = if any_unusual {
            UNUSUAL
        } else if any_red {
            RED
        } else if any_yellow {
            YELLOW
        } else {
            BLUE
        };
        let label_color = if any_unusual {
            UNUSUAL
        } else if avg_hit == 0 && any_red {
            RED
        } else if avg_hit == 0 && cold_opens > 0 {
            BLUE
        } else {
            match ChartMetric::Cache.tone(avg_hit, self.thresholds) {
                Tone::Red if any_red => RED,
                Tone::Yellow if any_yellow || any_red => YELLOW,
                Tone::Red | Tone::Yellow => BLUE,
                _ => GREEN,
            }
        };

        // Row 0: horizontal cached vs computed share bar + percentage reading.
        let tail = if inner.width >= 26 {
            format!("  avg {avg_hit}% cached")
        } else {
            format!(" avg {avg_hit}%")
        };
        let bar_w = usize::from(inner.width).saturating_sub(tail.len());
        let mut bar_spans = Vec::new();
        if bar_w > 0 {
            let eighths = ((avg_hit as f64 / 100.0) * (bar_w * 8) as f64).round() as usize;
            let full = (eighths / 8).min(bar_w);
            let remainder = if full < bar_w { eighths % 8 } else { 0 };
            if full > 0 {
                bar_spans.push(Span::styled("█".repeat(full), Style::default().fg(GREEN)));
            }
            if remainder > 0 {
                const PARTIALS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
                bar_spans.push(Span::styled(
                    PARTIALS[remainder].to_string(),
                    Style::default().fg(GREEN).bg(computed_color),
                ));
            }
            let rest = bar_w.saturating_sub(full + usize::from(remainder > 0));
            if rest > 0 {
                bar_spans.push(Span::styled(
                    "█".repeat(rest),
                    Style::default().fg(computed_color),
                ));
            }
        }
        bar_spans.push(Span::styled(
            tail,
            Style::default()
                .fg(label_color)
                .add_modifier(Modifier::BOLD),
        ));
        frame.render_widget(
            Paragraph::new(Line::from(bar_spans)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        if inner.height < 2 {
            return;
        }

        // Optional quiet legend row when the panel has 4..=6 inner rows.
        if inner.height >= 4 {
            let mut legend = vec![
                Span::styled("■ ", Style::default().fg(GREEN)),
                Span::styled("cached  ", Style::default().fg(MUTED)),
                Span::styled("■ ", Style::default().fg(computed_color)),
                Span::styled(
                    if any_red || any_unusual {
                        "missed"
                    } else {
                        "computed"
                    },
                    Style::default().fg(MUTED),
                ),
            ];
            let summary = if misses > 0 {
                format!(" · {misses} miss / {count}")
            } else if cold_opens > 0 {
                format!(" · {cold_opens} new / {count}")
            } else {
                format!(" · {count} hit{}", if count == 1 { "" } else { "s" })
            };
            let used: usize = legend.iter().map(Span::width).sum();
            if used + summary.len() <= usize::from(inner.width) {
                legend.push(Span::styled(
                    summary,
                    Style::default().fg(if misses > 0 { computed_color } else { MUTED }),
                ));
            }
            if legend.iter().map(Span::width).sum::<usize>() <= usize::from(inner.width) {
                frame.render_widget(
                    Paragraph::new(Line::from(legend)),
                    Rect::new(inner.x, inner.y + 1, inner.width, 1),
                );
            }
        }

        // Bottom row: time-aligned event strip on the shared Overview window.
        let mut strip = Vec::with_capacity(strip_w + 1);
        if !prefix.is_empty() {
            strip.push(Span::styled(prefix, Style::default().fg(MUTED)));
        }
        // One mark per interval even at 8×. Repeating the dot across
        // stretched columns makes a single miss look like several.
        for (index, point) in points.iter().enumerate() {
            let slots = (index + 1) * strip_w / strip_visible - index * strip_w / strip_visible;
            if slots > 1 {
                strip.push(Span::raw(" ".repeat(slots - 1)));
            }
            let Some(raw) = point.value else {
                strip.push(Span::raw(" "));
                continue;
            };
            let value = normalize_chart_value(ChartMetric::Cache, raw);
            let (glyph, color) = match point.tone {
                Tone::Unusual => ("●", UNUSUAL),
                Tone::Red => ("●", RED),
                Tone::Yellow => (if value > 0 { "◐" } else { "●" }, YELLOW),
                Tone::Cyan if value == 0 => ("●", BLUE),
                Tone::Cyan if value < 80 => ("◐", BLUE),
                _ if value < 80 => ("◐", GREEN),
                _ => ("●", GREEN),
            };
            strip.push(Span::styled(glyph, Style::default().fg(color)));
        }
        let strip_y = inner.bottom() - 1;
        frame.render_widget(
            Paragraph::new(Line::from(strip)),
            Rect::new(inner.x, strip_y, inner.width, 1),
        );
    }
}

/// Requests generating now, from the runtime's request list.
pub(crate) fn generating_requests(sample: &crate::domain::Sample) -> usize {
    sample
        .llm_requests
        .iter()
        .filter(|r| !r.completed && !r.queued && r.prefilled.is_none())
        .count()
}
