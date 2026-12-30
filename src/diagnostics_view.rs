// SPDX-License-Identifier: MIT
//! Compact assessment and scrollable read-only diagnostics over existing samples.
use crate::app::App;
use crate::diagnosis;
use crate::domain::Tone;
use crate::report::diagnostic_lines;
use crate::theme::{overlay_block, render_scrollbar, CYAN, DIM, MUTED};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

/// The assessment strip combines the current sample and run history.
pub(crate) fn summary(
    frame: &mut Frame,
    area: Rect,
    view: &crate::collector::CollectorView,
    paused: bool,
    stopped: bool,
    right: Option<Line<'static>>,
) {
    // A verdict on the last sample would read as current; it is not.
    if stopped {
        let line = Line::from(Span::styled(
            " ✖ Sampling stopped · restart mlxtop · details in the log",
            Style::default()
                .fg(Tone::Red.color())
                .add_modifier(Modifier::BOLD),
        ));
        frame.render_widget(Paragraph::new(line), area);
        return;
    }
    let finding = diagnosis::assess_overview(view);
    let recovery = view.recovery_line().filter(|_| !finding.actionable);
    // An icon carries the verdict's severity before any words do.
    let icon = match finding.tone {
        Tone::Green => '✓',
        Tone::Yellow => '▲',
        Tone::Red => '✖',
        _ => '●',
    };
    let title = format!(
        " {icon} {}{}",
        if paused { "PAUSED · " } else { "" },
        finding.title
    );
    let mut headline = Line::from(Span::styled(
        title,
        Style::default()
            .fg(finding.tone.color())
            .add_modifier(Modifier::BOLD),
    ));
    // Reserve process attribution before fitting complete workload fields.
    let sample = &view.current;
    if sample.llm_fresh() && finding.tone == Tone::Green && !finding.actionable {
        let remaining =
            usize::from(area.width).saturating_sub(right.as_ref().map_or(0, |v| v.width() + 3));
        let mut add = |value: String, color: Color| {
            let field = format!(" · {value}");
            if headline.width() + field.chars().count() <= remaining {
                headline
                    .spans
                    .push(Span::styled(field, Style::default().fg(color)));
            }
        };
        if let Some(rate) = view
            .generation_history
            .back()
            .and_then(|p| p.value)
            .filter(|v| *v > 0 && sample.generation_moving())
        {
            add(format!("{:.1} tok/s", rate as f64 / 10.), CYAN);
        }
        if let Some(n) = sample.llm_active_requests {
            add(format!("{n} active"), Color::White);
        }
        if let Some(n) = sample.llm_waiting_requests {
            add(
                if n == 0 {
                    "no queue".into()
                } else {
                    format!("{n} waiting")
                },
                if n == 0 { MUTED } else { crate::theme::YELLOW },
            );
        }
    }
    let evidence = format!(" · {}", finding.evidence);
    if finding.verdict != diagnosis::Verdict::NoRuntime
        && finding.tone != Tone::Green
        && !finding.evidence.is_empty()
        && headline.width() + Line::from(evidence.as_str()).width() <= usize::from(area.width)
    {
        headline
            .spans
            .push(Span::styled(evidence, Style::default().fg(MUTED)));
    }
    // What the runtime uses, at the right of the verdict's row where it fits.
    if let Some(right) = right {
        let width = usize::from(area.width);
        let right_width = right.width() + 1;
        if headline.width() + right_width + 2 <= width {
            frame.render_widget(
                Paragraph::new(right),
                Rect::new(
                    area.right() - right_width as u16,
                    area.y,
                    right_width as u16 - 1,
                    1,
                ),
            );
            let left = Rect::new(area.x, area.y, area.width - right_width as u16, 1);
            frame.render_widget(Paragraph::new(headline), left);
        } else {
            frame.render_widget(
                Paragraph::new(headline),
                Rect::new(area.x, area.y, area.width, 1),
            );
        }
    } else {
        frame.render_widget(
            Paragraph::new(headline),
            Rect::new(area.x, area.y, area.width, 1),
        );
    }
    if area.height > 1 {
        if finding.verdict == diagnosis::Verdict::NoRuntime {
            let key = Style::default().fg(CYAN).add_modifier(Modifier::BOLD);
            let line = Line::from(vec![
                Span::styled(" → Start a runtime", Style::default().fg(Color::White)),
                Span::raw("  ·  "),
                Span::styled("d", key),
                Span::raw(" diagnostics  ·  "),
                Span::styled("5", key),
                Span::raw(" settings"),
            ]);
            frame.render_widget(
                Paragraph::new(line),
                Rect::new(area.x, area.y + 1, area.width, 1),
            );
            return;
        }
        // Keep the remedy and recovery messages first. A compact view
        // of hardware spread fits to the right when the verdict is healthy.
        let mut advice_width = area.width;
        if !finding.actionable
            && finding.tone == Tone::Green
            && sample.gpus.len() > 1
            && !sample.llm_remote
        {
            let loads: Option<Vec<_>> = sample.gpus.iter().map(|g| g.utilization).collect();
            if let Some(values) = loads {
                let low = values.iter().min().unwrap();
                let high = values.iter().max().unwrap();
                let mut note = format!("GPU {low}–{high}% · {} pp spread", high - low);
                if let Some((used, total)) = crate::gpu::memory_totals(&sample.gpus)
                    .filter(|_| sample.gpus.iter().all(|g| !g.unified))
                {
                    note += &format!(" · VRAM {}", crate::memory_headroom::of_total(used, total));
                }
                let words = finding.next.chars().count()
                    + recovery.as_deref().map_or(0, |s| s.chars().count() + 4);
                let recovered = " · pressure recovered";
                if sample.pressure == "GREEN"
                    && !sample.memory_tight()
                    && view.inference.iter().rev().take(30).any(|p| p.tight)
                    && words + note.chars().count() + recovered.chars().count() + 7
                        <= usize::from(area.width)
                {
                    note += recovered;
                }
                let size = note.chars().count();
                if size + words + 7 <= usize::from(area.width) {
                    advice_width -= size as u16 + 2;
                    frame.render_widget(
                        Paragraph::new(note).style(Style::default().fg(MUTED)),
                        Rect::new(area.x + advice_width + 1, area.y + 1, size as u16, 1),
                    );
                }
            }
        }
        advice(
            frame,
            Rect::new(area.x, area.y + 1, advice_width, 1),
            &finding,
            recovery.as_deref(),
        );
    }
}

/// The verdict's second row carries context or the most recent stall recovery.
pub(crate) fn advice(
    frame: &mut Frame,
    area: Rect,
    finding: &diagnosis::Finding,
    recovery: Option<&str>,
) {
    let room = usize::from(area.width).saturating_sub(3);
    let line = match recovery {
        Some(recovery) => {
            let details = format!("{}    {recovery}", finding.next);
            let spans = if !finding.next.is_empty() && Line::from(details.as_str()).width() <= room
            {
                vec![
                    Span::styled(
                        format!("   {}    ", finding.next),
                        Style::default().fg(MUTED),
                    ),
                    Span::styled(recovery, Style::default().fg(CYAN)),
                ]
            } else {
                vec![Span::styled(
                    format!("   {}", fit_words(recovery, room)),
                    Style::default().fg(CYAN),
                )]
            };
            Line::from(spans)
        }
        None if finding.next.is_empty() => return,
        None => {
            // The run's biggest limit drops its numbers before its key.
            let next = crate::limits::fit_line(&finding.next, room)
                .or_else(|| short_remedy(&finding.next, room))
                .unwrap_or_else(|| fit_words(&finding.next, room));
            if finding.actionable {
                Line::from(Span::styled(
                    format!(" → {next}"),
                    Style::default().fg(Color::White),
                ))
            } else {
                Line::from(Span::styled(
                    format!("   {next}"),
                    Style::default().fg(MUTED),
                ))
            }
        }
    };
    frame.render_widget(Paragraph::new(line), area);
}

/// Keep a complete remedy on narrow screens by dropping an alternative
/// first, then the parenthesized measurement if necessary.
fn short_remedy(text: &str, room: usize) -> Option<String> {
    if Line::from(text).width() <= room {
        return None;
    }
    if let Some(short) = text.strip_suffix(" at this time.") {
        return Some(fit_words(&format!("{short}."), room));
    }
    let (first, _) = text.split_once(", or ")?;
    let short = format!("{first}.");
    if Line::from(short.as_str()).width() <= room {
        return Some(short);
    }
    let (cause, rest) = first.split_once(" (")?;
    let (_, action) = rest.split_once("): ")?;
    Some(fit_words(&format!("{cause}: {action}."), room))
}

/// `text` as it fits in `room` cells: whole, or cut at a word with `…`.
pub(crate) fn fit_words(text: &str, room: usize) -> String {
    if Line::from(text).width() <= room {
        return text.to_owned();
    }
    let mut fitted = String::new();
    for word in text.split_whitespace() {
        let next = if fitted.is_empty() {
            word.to_owned()
        } else {
            format!("{fitted} {word}")
        };
        if Line::from(next.as_str()).width() + 1 > room {
            break;
        }
        fitted = next;
    }
    format!("{}…", fitted.trim_end_matches([',', ':', ';', '·', ' ']))
}

/// Wrap once so rendering and scroll bounds use identical terminal-cell widths.
fn wrapped(text: &[String], width: usize) -> Vec<Line<'static>> {
    let width = width.max(1);
    let mut result = Vec::new();
    for line in text {
        let start = result.len();
        if line.is_empty() {
            result.push(Line::default());
            continue;
        }
        let mut current = String::new();
        for word in line.split_whitespace() {
            let additional = Line::from(word).width() + usize::from(!current.is_empty());
            if !current.is_empty() && Line::from(current.as_str()).width() + additional > width {
                result.push(Line::from(std::mem::take(&mut current)));
            }
            if !current.is_empty() {
                current.push(' ');
            }
            for ch in word.chars().filter(|ch| !ch.is_control()) {
                if Line::from(current.as_str()).width() + Line::from(ch.to_string()).width() > width
                {
                    result.push(Line::from(std::mem::take(&mut current)));
                }
                current.push(ch);
            }
        }
        result.push(Line::from(current));
        if matches!(line.as_str(), "ASSESSMENT" | "CONNECTION" | "SETUP")
            || line.starts_with("CAPABILITIES")
        {
            for row in &mut result[start..] {
                *row = row.clone().style(
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                );
            }
        }
    }
    result
}

impl App {
    pub(crate) fn draw_diagnostics(&self, frame: &mut Frame, mut area: Rect) {
        let reserved = self.alert_rows().min(area.height);
        area.y += reserved;
        area.height -= reserved;
        let block = overlay_block(
            Line::from(Span::styled(
                " diagnostics ",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )),
            DIM,
        );
        let inner = block.inner(area);
        let mut lines = diagnostic_lines(&self.collector.current, Some(&self.collector.run.decode));
        let readings = self
            .collector
            .run
            .engine_readings(&self.collector.current, true);
        if !readings.is_empty() {
            lines.insert(2, format!("Engine · {}", readings.join(" · ")));
        }
        if let Some(pos) = lines.iter().position(|line| line == "CONNECTION") {
            lines.insert(
                pos + 1,
                format!("Terminal: {}", self.terminal_caps.summary()),
            );
        }
        if self.paused {
            lines.insert(
                0,
                "PAUSED · retained observations; resume with Space".into(),
            );
        }
        let pad = u16::from(inner.width >= 82);
        let content = Rect::new(
            inner.x + pad,
            inner.y,
            inner.width.saturating_sub(pad * 2),
            inner.height,
        );
        let lines = wrapped(&lines, usize::from(content.width));
        let max = lines
            .len()
            .saturating_sub(usize::from(content.height))
            .min(u16::MAX as usize) as u16;
        self.diagnostics_max_scroll.set(max);
        let scroll = self.diagnostics_scroll.min(max);
        frame.render_widget(Clear, area);
        let block = block.title_bottom(Line::from(Span::styled(
            format!(
                " {}–{} / {} lines · Esc closes ",
                scroll + 1,
                (usize::from(scroll) + usize::from(content.height)).min(lines.len()),
                lines.len()
            ),
            Style::default().fg(MUTED),
        )));
        frame.render_widget(block, area);
        let total_lines = lines.len();
        frame.render_widget(
            Paragraph::new(lines)
                .scroll((scroll, 0))
                .style(Style::default().fg(MUTED)),
            content,
        );
        let border_track = Rect::new(
            area.x,
            area.y.saturating_add(1),
            area.width,
            area.height.saturating_sub(2),
        );
        render_scrollbar(
            frame,
            border_track,
            total_lines,
            usize::from(content.height),
            usize::from(scroll),
        );
    }
}

#[cfg(test)]
#[path = "tests/diagnostics_view.rs"]
mod tests;
