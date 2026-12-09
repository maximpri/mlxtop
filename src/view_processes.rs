// SPDX-License-Identifier: MIT
//! The Processes view: the runtime's processes and what each holds.
use crate::app::App;
use crate::chart_render::meter_cells;
use crate::domain::Tone;
use crate::formatting::{bytes, telemetry_source};
use crate::process_memory;
use crate::processes::process_provider;
use crate::theme::{panel, CYAN, EDGE, MUTED};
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
        let strip = if details.is_some() { 3 } else { 0 };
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
        if let Some(reading) = measured.filter(|_| footprint_rows > 0) {
            let block = panel(&format!("footprint · PID {}", reading.pid), Tone::Cyan).title(
                Line::from(Span::styled(
                    format!(" {}  ", bytes(reading.footprint)),
                    Style::default().fg(CYAN),
                ))
                .alignment(ratatui::layout::Alignment::Right),
            );
            let inner = block.inner(rows[2]);
            frame.render_widget(block, rows[2]);
            let peak_drawn = crate::footprint_chart::draw(
                frame,
                inner,
                &self.collector.footprint_history,
                Some(reading.peak),
            );
            // The dashed line is named on the border under it.
            if peak_drawn {
                frame.buffer_mut().set_string(
                    rows[2].x + 1,
                    rows[2].bottom() - 1,
                    format!(" ┄ peak {} ", bytes(reading.peak)),
                    Style::default().fg(MUTED),
                );
            }
        }
        let total_rss = filtered.iter().map(|p| p.rss).sum::<u64>();
        // An empty f64 sum is -0.0; adding 0.0 keeps the title at "0.0%".
        let total_cpu = filtered.iter().map(|p| p.cpu).sum::<f64>() + 0.0;
        if let Some(text) = details {
            // One line inside the border: later readings drop whole before
            // one is cut. Diagnostics has them all.
            let room = usize::from(rows[0].width.saturating_sub(3));
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!(" {}", whole_readings(text, room)),
                    Style::default().fg(CYAN),
                )))
                .block(panel(
                    &format!("{} ENGINE", sample.llm_provider),
                    Tone::Cyan,
                )),
                rows[0],
            );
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
                    Constraint::Length(7),
                    Constraint::Min(20),
                    Constraint::Length(8),
                    Constraint::Length(12),
                    Constraint::Length(10),
                    Constraint::Length(9),
                    Constraint::Length(12),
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
        if footprints {
            // After RSS, which it is read against.
            let at = headers
                .iter()
                .position(|h| *h == "RSS")
                .map_or(0, |i| i + 1);
            headers.insert(at, "FOOTPRINT");
            widths.insert(at, Constraint::Length(12));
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
            widths.insert(at, Constraint::Length(12));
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
                if table_mode == 2 {
                    // A three-cell meter on a dim track beside the share of RAM.
                    cells.push(Cell::from(match process.memory_percent {
                        Some(value) => Line::from(vec![
                            Span::styled(meter_cells(value, 3), Style::default().fg(CYAN).bg(EDGE)),
                            Span::raw(format!(" {value:.1}%")),
                        ]),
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
        let mut title = format!(
            "LLM PROCESSES · {} · {}RSS {} · CPU {:.1}% · sort {}",
            filtered.len(),
            if footprints {
                format!("footprint {} · ", bytes(total_footprint))
            } else {
                String::new()
            },
            bytes(total_rss),
            total_cpu,
            self.top_sort.label()
        );
        if filtered.len() > visible {
            title.push_str(&format!(
                " · {}–{} of {}",
                start + 1,
                (start + visible).min(filtered.len()),
                filtered.len()
            ));
        }
        if !self.top_filter.is_empty() || self.top_filtering {
            title.push_str(&format!(
                " · filter /{}{}",
                self.top_filter,
                if self.top_filtering {
                    "▏ · Enter/Esc finish"
                } else {
                    ""
                }
            ));
        }
        let table = Table::new(table_rows, widths)
            .header(
                Row::new(headers).style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD)),
            )
            .row_highlight_style(
                Style::default()
                    .bg(Color::Rgb(35, 48, 67))
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ")
            .block({
                let block = panel(&title, Tone::Blue);
                // Who holds compressed memory now, every program on the
                // machine, most first: the runtime's rows above are only
                // its own. As many as the edge has room for.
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
                if edge.contains(" · ") {
                    block.title_bottom(Line::from(Span::styled(
                        format!(" {edge} "),
                        Style::default().fg(MUTED),
                    )))
                } else {
                    block
                }
            });
        let mut table_state = TableState::default();
        if !filtered.is_empty() {
            table_state.select(Some(selected.saturating_sub(start)));
        }
        frame.render_stateful_widget(table, rows[1], &mut table_state);

        let Some(process) = filtered.get(selected) else {
            let message = if self.top_filter.is_empty() {
                "No local LLM processes detected. Provider telemetry can still be available in Overview."
            } else {
                "No processes match this filter. Press c to clear it or / to edit."
            };
            frame.render_widget(
                Paragraph::new(message)
                    .wrap(Wrap { trim: true })
                    .block(panel("SELECTED PROCESS", Tone::Muted)),
                selected_area,
            );
            return;
        };
        let provider = process_provider(&process.name, &process.command);
        // The wide table already shows these; narrower ones drop some columns.
        let mut detail = Vec::new();
        if table_mode < 2 {
            detail.push(Line::from(format!(
                "CPU {:.1}% · RSS {} · RAM {} · OS {} · PAGEIN {} pages/s",
                process.cpu,
                bytes(process.rss),
                process
                    .memory_percent
                    .map(|v| format!("{v:.1}%"))
                    .unwrap_or_else(|| "—".into()),
                process.state,
                process
                    .pagein_rate
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "—".into())
            )));
        }
        // The narrow table has no compressed column: say it here.
        if let Some(held) = compressed.of(process.pid).filter(|_| !compressions) {
            detail.push(Line::from(format!("COMPRESSED {}", bytes(held))));
        }
        if sample
            .process_memory
            .as_ref()
            .is_some_and(|reading| reading.pid == process.pid)
        {
            detail.push(Line::from(format!(
                "OS footprint {} · {}",
                bytes(sample.process_memory.as_ref().unwrap().footprint),
                process_memory::detail(sample, footprint_rows > 0)
            )));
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
        frame.render_widget(
            Paragraph::new(detail)
                .wrap(Wrap { trim: true })
                .block(panel(
                    &format!("SELECTED PROCESS · PID {} · {}", process.pid, process.name),
                    Tone::Cyan,
                )),
            selected_area,
        );
    }
}
