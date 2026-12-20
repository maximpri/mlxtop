// SPDX-License-Identifier: MIT
//! The Processes view: the runtime's processes and what each holds.
use crate::app::App;
use crate::formatting::{bytes, telemetry_source};
use crate::process_memory;
use crate::processes::process_provider;
use crate::theme::{
    draw_canvas_panel, heading_span, panel_footer_row, render_scrollbar, stipple_meter, CYAN,
    MUTED, SELECTED_ROW,
};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::Frame;

/// The ` · `-separated readings of `text` that fit in `room` columns, whole
/// and in order; the first alone is cut at a word when even it does not fit.
fn whole_readings(text: &str, room: usize) -> String {
    let mut shown = String::new();
    for reading in text.split(" · ") {
        let next = if shown.is_empty() {
            reading.to_owned()
        } else {
            format!("{shown} · {reading}")
        };
        if Line::from(next.as_str()).width() > room {
            break;
        }
        shown = next;
    }
    if shown.is_empty() {
        crate::diagnostics_view::fit_words(text, room)
    } else {
        shown
    }
}

/// Columns of a latency range's name, and the fewest and most cells of its
/// scale.
const LATENCY_NAME: usize = 13;
const LATENCY_CELLS: (usize, usize) = (20, 40);
/// The scale every latency range shares, in decades from 1 ms: to 100 s.
const LATENCY_DECADES: f64 = 5.0;

/// A latency as a figure: `451 ms`, `4.4 s`.
fn latency_label(ms: f64) -> String {
    if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

/// The figures after a range: `p50 451 ms · p95 4.4 s`.
fn latency_words((p50, p95): (f64, Option<f64>)) -> String {
    let mut words = format!("p50 {}", latency_label(p50));
    if let Some(p95) = p95 {
        words.push_str(&format!(" · p95 {}", latency_label(p95)));
    }
    words
}

/// The cells of the scale `ranges` share in `room` columns: what the
/// longest of their figures leaves, so every range is drawn on the same
/// one. `None` where that is too few to read.
pub(crate) fn latency_cells(ranges: &[(f64, Option<f64>)], room: usize) -> Option<usize> {
    let words = ranges
        .iter()
        .map(|pair| latency_words(*pair).chars().count())
        .max()?;
    let cells = room
        .checked_sub(1 + LATENCY_NAME + 3 + words)?
        .min(LATENCY_CELLS.1);
    (cells >= LATENCY_CELLS.0).then_some(cells)
}

/// A runtime's latency percentiles as a range on a log scale from 1 ms to
/// 100 s, `cells` wide: the median a dot, a bar from it to the 95th
/// percentile, the two figures after. A long bar is a long tail: requests
/// far slower than the usual one, which two numbers in a line of readings
/// did not show. One scale for every range, so first token and inter-token
/// compare.
pub(crate) fn latency_line(name: &str, pair: (f64, Option<f64>), cells: usize) -> Line<'static> {
    let cell = |ms: f64| {
        let decades = ms.clamp(1.0, 10f64.powf(LATENCY_DECADES)).log10();
        (decades / LATENCY_DECADES * (cells - 1) as f64).round() as usize
    };
    let from = cell(pair.0);
    let to = pair.1.map_or(from, |p95| cell(p95).max(from));
    let mut range = String::from("●");
    if to > from {
        range.push_str(&"━".repeat(to - from - 1));
        range.push('┥');
    }
    let track = Style::default().fg(crate::theme::DIM);
    Line::from(vec![
        Span::styled(
            format!(" {name:<LATENCY_NAME$}"),
            Style::default().fg(MUTED),
        ),
        Span::styled("·".repeat(from), track),
        Span::styled(range, Style::default().fg(CYAN)),
        Span::styled("·".repeat(cells - 1 - to), track),
        Span::styled(
            format!("   {}", latency_words(pair)),
            Style::default().fg(Color::White),
        ),
    ])
}

/// `text`'s ` · `-separated readings without the reading `words`.
fn without_reading(text: &str, words: &str) -> String {
    text.replace(&format!(" · {words}"), "")
        .replace(&format!("{words} · "), "")
        .replace(words, "")
}

/// Rows of the selected process's panel, and the fewest and most the
/// footprint chart takes when the table leaves them.
const SELECTED_ROWS: u16 = 7;
const FOOTPRINT_ROWS: (u16, u16) = (6, 10);

impl App {
    pub(crate) fn draw_llm_top(&self, frame: &mut Frame, area: Rect) {
        let details = self.collector.current.llm_details.as_deref();
        // The table title carries the totals; a panel above it only when the
        // runtime reports engine details worth reading.
        let sample = &self.collector.current;
        let filtered = self.filtered_llm_processes();
        // The runtime's footprint over time, where the table leaves the
        // rows: between it and the selected process.
        // The engine's latency percentiles as ranges, under its line of
        // readings, where the panel is wide enough for every one of them.
        let room = usize::from(area.width.saturating_sub(3));
        let readings = self
            .collector
            .current
            .llm_latency
            .map(|latency| latency.readings())
            .unwrap_or_default();
        let activity = self.collector.run.engine_readings(sample, true).join(" · ");
        let pairs: Vec<(f64, Option<f64>)> = readings.iter().map(|(_, pair, _)| *pair).collect();
        let ranges: Vec<Line> = latency_cells(&pairs, room)
            .map(|cells| {
                readings
                    .iter()
                    .map(|(name, pair, _)| latency_line(name, *pair, cells))
                    .collect()
            })
            .unwrap_or_default();
        // The line of readings, without those the ranges show.
        let details = details
            .map(|text| {
                readings
                    .iter()
                    .filter(|_| !ranges.is_empty())
                    .fold(text.to_owned(), |text, (_, _, words)| {
                        without_reading(&text, words)
                    })
            })
            .unwrap_or_default();
        let mut engine_lines: Vec<_> = [details, activity]
            .into_iter()
            .filter(|text| !text.is_empty())
            .map(|text| {
                Line::from(Span::styled(
                    whole_readings(&text, room),
                    Style::default().fg(CYAN),
                ))
            })
            .collect();
        let has_ranges = !ranges.is_empty();
        engine_lines.extend(ranges);
        let strip = if engine_lines.is_empty() {
            0
        } else {
            2 + engine_lines.len() as u16
        };
        let table_needs = (filtered.len() as u16).saturating_add(3).max(6);
        let spare = area
            .height
            .saturating_sub(strip + table_needs + SELECTED_ROWS);
        let measured = sample.process_memory.as_ref();
        let footprint_rows = if measured.is_some()
            && spare >= FOOTPRINT_ROWS.0
            && crate::footprint_chart::has_trend(&self.collector.footprint_history)
        {
            spare.min(FOOTPRINT_ROWS.1)
        } else {
            0
        };
        let rows = Layout::vertical([
            Constraint::Length(strip),
            Constraint::Min(6),
            Constraint::Length(footprint_rows),
            Constraint::Length(SELECTED_ROWS),
        ])
        .split(area);
        let selected_area = rows[3];
        let mut peak_shown = false;
        if let Some(reading) = measured.filter(|_| footprint_rows > 0) {
            let title = Line::from(vec![
                heading_span("footprint"),
                Span::styled(format!("  PID {}", reading.pid), Style::default().fg(MUTED)),
            ]);
            let right = Line::from(Span::styled(
                format!("{}  ", bytes(reading.footprint)),
                Style::default().fg(CYAN),
            ));
            // Reserve a footer row so a drawn peak guide has a clean label line.
            let footer_placeholder = Line::from(Span::raw(" "));
            let inner =
                draw_canvas_panel(frame, rows[2], title, Some(right), Some(footer_placeholder));
            let peak_drawn = crate::footprint_chart::draw(
                frame,
                inner,
                &self.collector.footprint_history,
                Some(reading.peak),
            );
            if peak_drawn {
                let frame_bottom = frame.area().bottom().saturating_sub(1);
                if let Some(footer_y) = panel_footer_row(rows[2], frame_bottom) {
                    peak_shown = true;
                    frame.buffer_mut().set_string(
                        rows[2].x + 2,
                        footer_y,
                        format!(" ┄ peak {} ", bytes(reading.peak)),
                        Style::default().fg(MUTED).bg(crate::theme::PANEL),
                    );
                }
            }
        }
        let total_rss = filtered.iter().map(|p| p.rss).sum::<u64>();
        // An empty f64 sum is -0.0; adding 0.0 keeps the title at "0.0%".
        let total_cpu = filtered.iter().map(|p| p.cpu).sum::<f64>() + 0.0;
        if !engine_lines.is_empty() {
            let footer = has_ranges.then(|| {
                Line::from(Span::styled(
                    "log scale, 1 ms to 100 s",
                    Style::default().fg(MUTED),
                ))
            });
            let inner = draw_canvas_panel(
                frame,
                rows[0],
                Line::from(vec![
                    heading_span(sample.llm_provider.clone()),
                    Span::styled("  engine", Style::default().fg(MUTED)),
                ]),
                None,
                footer,
            );
            frame.render_widget(Paragraph::new(engine_lines), inner);
        }
        let selected = self.top_selected.min(filtered.len().saturating_sub(1));
        let visible = rows[1].height.saturating_sub(3).max(1) as usize;
        let start = selected
            .saturating_sub(visible.saturating_sub(1))
            .min(filtered.len().saturating_sub(visible));
        let table_mode = if rows[1].width >= 150 {
            2
        } else if rows[1].width >= 95 {
            1
        } else {
            0
        };
        // What each process is charged for, GPU memory included, where the
        // OS gives it: a runtime's resident size leaves its model out.
        let footprints = table_mode > 0 && filtered.iter().any(|p| p.footprint.is_some());
        let total_footprint = filtered.iter().filter_map(|p| p.footprint).sum::<u64>();
        let (mut headers, mut widths): (Vec<&str>, Vec<Constraint>) = match table_mode {
            2 => (
                vec![
                    "PID", "PROCESS", "CPU", "MEM%", "RSS", "PAGEIN/s", "OS STATE", "PROVIDER",
                    "COMMAND",
                ],
                vec![
                    Constraint::Length(8),
                    Constraint::Length(20),
                    Constraint::Length(8),
                    Constraint::Length(10),
                    Constraint::Length(13),
                    Constraint::Length(11),
                    Constraint::Length(9),
                    Constraint::Length(12),
                    Constraint::Min(20),
                ],
            ),
            1 => (
                vec![
                    "PID", "PROCESS", "CPU", "RSS", "PAGEIN/s", "OS STATE", "PROVIDER",
                ],
                vec![
                    // Leave space for both memory columns at 95 cells.
                    // The process name takes any extra width.
                    Constraint::Length(7),
                    Constraint::Min(12),
                    Constraint::Length(7),
                    Constraint::Length(10),
                    Constraint::Length(8),
                    Constraint::Length(8),
                    Constraint::Length(11),
                ],
            ),
            _ => (
                vec!["PID", "PROCESS", "CPU", "RSS", "OS STATE"],
                vec![
                    Constraint::Length(7),
                    Constraint::Min(22),
                    Constraint::Length(8),
                    Constraint::Length(12),
                    Constraint::Length(9),
                ],
            ),
        };
        // Per-process Metal GPU% on wide tables where macOS reports it.
        let gpus = table_mode == 2 && filtered.iter().any(|p| p.gpu_percent.is_some());
        if gpus {
            let at = headers
                .iter()
                .position(|h| *h == "CPU")
                .map_or(0, |i| i + 1);
            headers.insert(at, "GPU%");
            widths.insert(at, Constraint::Length(8));
        }
        let memory_width = Constraint::Length(if table_mode == 1 { 10 } else { 12 });
        if footprints {
            // After RSS, which it is read against.
            let at = headers
                .iter()
                .position(|h| *h == "RSS")
                .map_or(0, |i| i + 1);
            headers.insert(at, "FOOTPRINT");
            widths.insert(at, memory_width);
        }
        // How much of each process's memory the OS holds compressed, where
        // it says (macOS): after the sizes it is a part of.
        let compressed = &self.collector.compressed;
        let compressions = table_mode > 0 && !compressed.holders.is_empty();
        if compressions {
            let at = headers
                .iter()
                .position(|h| *h == if footprints { "FOOTPRINT" } else { "RSS" })
                .map_or(0, |i| i + 1);
            headers.insert(at, "COMPRESSED");
            widths.insert(at, memory_width);
        }
        let table_rows = filtered
            .iter()
            .skip(start)
            .take(visible)
            .map(|process| {
                let pagein = process
                    .pagein_rate
                    .map(|value| format!("{value:.1}"))
                    .unwrap_or_else(|| "—".into());
                let state = if process.state == "?" {
                    "—"
                } else {
                    &process.state
                };
                let provider =
                    process_provider(&process.name, &process.command).unwrap_or_else(|| "—".into());
                let mut cells = vec![
                    Cell::from(process.pid.to_string()),
                    Cell::from(process.name.clone()),
                    Cell::from(format!("{:.1}%", process.cpu)),
                ];
                if gpus {
                    cells.push(Cell::from(
                        process
                            .gpu_percent
                            .map(|value| format!("{value:.1}%"))
                            .unwrap_or_else(|| "—".into()),
                    ));
                }
                if table_mode == 2 {
                    // A three-cell stippled meter beside the share of RAM.
                    cells.push(Cell::from(match process.memory_percent {
                        Some(value) => {
                            let mut spans = stipple_meter(value, 3, CYAN);
                            spans.push(Span::raw(format!(" {value:.1}%")));
                            Line::from(spans)
                        }
                        None => Line::from("—"),
                    }));
                }
                cells.push(Cell::from(bytes(process.rss)));
                if footprints {
                    cells.push(Cell::from(
                        process.footprint.map(bytes).unwrap_or_else(|| "—".into()),
                    ));
                }
                if compressions {
                    cells.push(Cell::from(
                        compressed
                            .of(process.pid)
                            .map(bytes)
                            .unwrap_or_else(|| "—".into()),
                    ));
                }
                if table_mode > 0 {
                    cells.push(Cell::from(pagein));
                }
                cells.push(Cell::from(state.to_owned()));
                if table_mode > 0 {
                    cells.push(Cell::from(provider));
                }
                if table_mode == 2 {
                    cells.push(Cell::from(process.command.clone()));
                }
                Row::new(cells)
            })
            .collect::<Vec<_>>();
        let mut meta = filtered.len().to_string();
        if filtered.len() > 1 {
            if footprints {
                meta.push_str(&format!(" · footprint {}", bytes(total_footprint)));
            }
            meta.push_str(&format!(
                " · RSS {} · CPU {total_cpu:.1}%",
                bytes(total_rss)
            ));
        }
        meta.push_str(&format!(" · sort {}", self.top_sort.label()));
        if filtered.len() > visible {
            meta.push_str(&format!(
                " · {}–{} of {}",
                start + 1,
                (start + visible).min(filtered.len()),
                filtered.len()
            ));
        }
        if !self.top_filter.is_empty() || self.top_filtering {
            meta.push_str(&format!(
                " · filter /{}{}",
                self.top_filter,
                if self.top_filtering {
                    "▏ · Enter/Esc finish"
                } else {
                    ""
                }
            ));
        }
        let room = usize::from(rows[1].width.saturating_sub(4));
        let mut edge = String::from("compressed memory");
        for (name, held) in compressed.largest.iter() {
            let next = format!(
                "{edge} · {} {}",
                crate::formatting::compact_label(name, 24),
                bytes(*held)
            );
            if Line::from(next.as_str()).width() > room {
                break;
            }
            edge = next;
        }
        let table_footer = edge
            .contains(" · ")
            .then(|| Line::from(Span::styled(edge, Style::default().fg(MUTED))));
        let table_inner = draw_canvas_panel(
            frame,
            rows[1],
            Line::from(vec![
                heading_span("processes"),
                Span::styled(format!("  {meta}"), Style::default().fg(MUTED)),
            ]),
            None,
            table_footer,
        );
        let table = Table::new(table_rows, widths)
            .header(
                Row::new(headers).style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD)),
            )
            .row_highlight_style(
                Style::default()
                    .bg(SELECTED_ROW)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        let mut table_state = TableState::default();
        if !filtered.is_empty() {
            table_state.select(Some(selected.saturating_sub(start)));
        }
        frame.render_stateful_widget(table, table_inner, &mut table_state);
        render_scrollbar(frame, table_inner, filtered.len(), visible, start);

        let Some(process) = filtered.get(selected) else {
            let message = if self.top_filter.is_empty() {
                "No local LLM processes detected. Provider telemetry can still be available in Overview."
            } else {
                "No processes match this filter. Press c to clear it or / to edit."
            };
            let inner = draw_canvas_panel(
                frame,
                selected_area,
                Line::from(heading_span("selected process")),
                None,
                None,
            );
            frame.render_widget(
                Paragraph::new(message)
                    .style(Style::default().fg(MUTED))
                    .wrap(Wrap { trim: true }),
                inner,
            );
            return;
        };
        let provider = process_provider(&process.name, &process.command);
        // The wide table already shows these; narrower ones drop some columns.
        let mut detail = Vec::new();
        if table_mode < 2 {
            let mut fields = Vec::new();
            if let Some(gpu) = process.gpu_percent {
                fields.push(format!("GPU {gpu:.1}%"));
            }
            if let Some(ram) = process.memory_percent {
                fields.push(format!("RAM {ram:.1}%"));
            }
            if table_mode == 0 {
                if let Some(rate) = process.pagein_rate {
                    fields.push(format!("PAGEIN {rate:.1} pages/s"));
                }
                if let Some(size) = process
                    .footprint
                    .filter(|_| !measured.is_some_and(|m| m.pid == process.pid))
                {
                    fields.push(format!("footprint {}", bytes(size)));
                }
            }
            if !fields.is_empty() {
                detail.push(Line::from(fields.join(" · ")));
            }
        }
        // The narrow table has no compressed column: say it here.
        if let Some(held) = compressed.of(process.pid).filter(|_| !compressions) {
            detail.push(Line::from(format!("COMPRESSED {}", bytes(held))));
        }
        if let Some(reading) = measured.filter(|m| m.pid == process.pid && !peak_shown) {
            let stats = process_memory::detail(sample, footprint_rows > 0);
            detail.push(Line::from(if footprint_rows > 0 {
                stats
            } else {
                format!("OS footprint {} · {stats}", bytes(reading.footprint))
            }));
        }
        // Provider telemetry is runtime-wide; never attribute it to every PID.
        if provider.as_deref() == Some(sample.llm_provider.as_str()) {
            detail.push(Line::from(Span::styled(
                format!(
                    "RUNTIME {} · {} · {} · {}",
                    sample.llm_provider,
                    sample.llm_model,
                    sample.llm_status.to_uppercase(),
                    telemetry_source(sample)
                ),
                Style::default().fg(CYAN),
            )));
        } else {
            detail.push(Line::from(Span::styled(
                format!(
                    "RUNTIME {} · model/state unavailable",
                    provider.as_deref().unwrap_or("unknown")
                ),
                Style::default().fg(MUTED),
            )));
        }
        detail.push(Line::from(format!("COMMAND {}", process.command)));
        let inner = draw_canvas_panel(
            frame,
            selected_area,
            Line::from(vec![
                heading_span("selected process"),
                Span::styled(
                    format!("  PID {} · {}", process.pid, process.name),
                    Style::default().fg(MUTED),
                ),
            ]),
            None,
            None,
        );
        frame.render_widget(Paragraph::new(detail).wrap(Wrap { trim: true }), inner);
    }
}
