// SPDX-License-Identifier: MIT
//! What the runtime's prompt cache does for speed: how much of each prompt it
//! served instead of computing, the prefill time that saved, and what its SSD
//! tier is doing. Drawn as bars, not as raw rates.
use crate::analysis::DISK_ACTIVE_RATE;
use crate::domain::{ChartPoint, DecodeRead, Sample, Tone};
use crate::formatting::{compact_tokens, duration_label};
use crate::theme::{BLUE, CYAN, EDGE, GREEN, MUTED, PANEL};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::collections::VecDeque;

/// The prefill speed cached tokens would otherwise have cost: the median of
/// the measured prefill samples, or the runtime's own figure without any.
pub(crate) fn prefill_speed(history: &VecDeque<ChartPoint>, sample: &Sample) -> Option<f64> {
    let mut measured: Vec<u64> = history
        .iter()
        .filter_map(|point| point.value)
        .filter(|value| *value > 0)
        .collect();
    measured.sort_unstable();
    measured
        .get(measured.len() / 2)
        .map(|value| *value as f64 / 10.0)
        .or(sample.llm_prefill_tps)
        .filter(|speed| speed.is_finite() && *speed > 0.0)
}

/// Seconds of prefill the cache saved: its tokens at the measured prefill speed.
pub(crate) fn saved_seconds(cached: u64, speed: Option<f64>) -> Option<f64> {
    speed.map(|speed| cached as f64 / speed)
}

/// The session's prompt tokens and the share of them the cache served.
pub(crate) fn session(sample: &Sample) -> Option<(u64, u64)> {
    sample
        .llm_total_prompt_tokens
        .zip(sample.llm_total_cached_tokens)
        .filter(|(prompt, cached)| *prompt > 0 && cached <= prompt)
}

/// Where the session's prompt tokens came from: held in memory, loaded back
/// from the SSD, or computed. Known where the cache tier counts its own hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tiers {
    pub(crate) prompt: u64,
    pub(crate) memory: u64,
    pub(crate) disk: u64,
}

pub(crate) fn tiers(sample: &Sample) -> Option<Tiers> {
    let (prompt, cached) = session(sample)?;
    let ssd = sample.ssd_cache?;
    let disk = ssd.disk_hit_tokens?;
    // The same hits the title's rate counts: the bar's two tiers add up to
    // it, whatever the SSD tier's own count of lookups says.
    let hits = cached.min(prompt);
    Some(Tiers {
        prompt,
        memory: hits - disk.min(hits),
        disk: disk.min(hits),
    })
}

/// The title's reading: the KV cache hit rate, the share of this session's
/// prompt tokens served from cache instead of computed.
pub(crate) fn headline(sample: &Sample, speed: Option<f64>, width: u16) -> String {
    let hit = session(sample)
        .map(|(prompt, cached)| cached as f64 / prompt as f64 * 100.0)
        .or(sample.llm_cache_efficiency);
    let Some(hit) = hit else {
        return if sample.disk.weights > 0 {
            "streaming weights".into()
        } else {
            "—".into()
        };
    };
    // Saved since mlxtop started watching: the runtime's lifetime total
    // would credit days of work nobody here saw.
    let saved = sample
        .llm_watched_cached_tokens
        .filter(|cached| *cached > 0)
        .and_then(|cached| saved_seconds(cached, speed))
        .map(|seconds| format!(" · ≈{} saved", duration_label(seconds)));
    match saved {
        Some(saved) if width >= 44 => format!("KV hit {hit:.0}%{saved}"),
        _ => format!("KV hit {hit:.0}%"),
    }
}

/// The prefill time the cache saved since mlxtop started watching:
/// `≈2m 4s saved`. The runtime's lifetime total would credit days of work
/// nobody here saw.
pub(crate) fn saved_label(sample: &Sample, speed: Option<f64>) -> Option<String> {
    sample
        .llm_watched_cached_tokens
        .filter(|cached| *cached > 0)
        .and_then(|cached| saved_seconds(cached, speed))
        .map(|seconds| format!("≈{} saved", duration_label(seconds)))
}

/// What the SSD tier did in the last interval, from the runtime's block
/// counts, or the disk traffic where the runtime keeps no such counts.
pub(crate) fn activity(sample: &Sample) -> Option<(&'static str, Tone)> {
    let disk = sample.disk;
    let traffic = disk.read.zip(disk.write).map(|(r, w)| r.saturating_add(w));
    Some(if disk.weights > 0 {
        ("streaming weights from disk", Tone::Blue)
    } else if disk.evictions > 0 {
        ("evicting old prefixes", Tone::Muted)
    } else if disk.loads > 0 && disk.saves > 0 {
        ("loading and saving prefixes", Tone::Cyan)
    } else if disk.loads > 0 {
        ("loading prefixes from SSD", Tone::Cyan)
    } else if disk.saves > 0 {
        ("saving prefixes to SSD", Tone::Muted)
    } else {
        match traffic? {
            0 => ("disk idle", Tone::Muted),
            rate if rate >= DISK_ACTIVE_RATE => ("disk busy", Tone::Yellow),
            _ => ("light disk traffic", Tone::Muted),
        }
    })
}

/// One reuse bar: the cached share green, the computed rest dim, and what it
/// amounts to on the right.
pub(crate) fn draw_reuse(frame: &mut Frame, row: Rect, label: &str, (prompt, cached): (u64, u64)) {
    if row.is_empty() {
        return;
    }
    let share = cached as f64 / prompt as f64;
    let percent = format!("{:.0}%", share * 100.0);
    let width = usize::from(row.width);
    let prefix = format!("{label:<8}");
    // The longest note that still leaves a bar of eight cells.
    let note = [
        format!("{percent} of {}", compact_tokens(prompt)),
        percent.clone(),
    ]
    .into_iter()
    .find(|note| prefix.len() + Line::from(note.as_str()).width() + 10 <= width)
    .unwrap_or_default();
    let bar = width
        .saturating_sub(prefix.len() + Line::from(note.as_str()).width() + 1)
        .max(1);
    let filled = ((share * bar as f64).round() as usize).min(bar);
    let line = Line::from(vec![
        Span::styled(prefix, Style::default().fg(MUTED)),
        Span::styled("█".repeat(filled), Style::default().fg(GREEN)),
        Span::styled("█".repeat(bar - filled), Style::default().fg(EDGE)),
        Span::styled(format!(" {note}"), Style::default().fg(GREEN)),
    ]);
    frame.render_widget(Paragraph::new(line).style(Style::default().bg(PANEL)), row);
}

/// How decoding depended on the disk: the share of decoding samples that read
/// weights from it, and the median speed with and without those reads.
pub(crate) fn weights(reads: &VecDeque<DecodeRead>) -> Option<(f64, Option<f64>, Option<f64>)> {
    // A few samples that read the disk while decoding are cache traffic
    // that happened to coincide, not a model streamed from it: a row
    // reading 0% is noise.
    let streamed = reads.iter().filter(|read| read.from_disk).count();
    if streamed < 5 || streamed * 100 < reads.len() {
        return None;
    }
    let median = |from_disk: bool| {
        let mut speeds: Vec<f64> = reads
            .iter()
            .filter(|read| read.from_disk == from_disk)
            .map(|read| read.speed)
            .collect();
        speeds.sort_by(f64::total_cmp);
        speeds.get(speeds.len() / 2).copied()
    };
    Some((
        streamed as f64 / reads.len() as f64,
        median(true),
        median(false),
    ))
}

/// The weights bar: decoding samples that read weights from disk, blue, and
/// what that cost in speed against decoding from memory.
pub(crate) fn draw_weights(
    frame: &mut Frame,
    row: Rect,
    (share, from_disk, from_memory): (f64, Option<f64>, Option<f64>),
) {
    if row.is_empty() {
        return;
    }
    let percent = format!("{:.0}%", share * 100.0);
    let speeds = match (from_disk, from_memory) {
        (Some(disk), Some(memory)) => Some(format!("{disk:.0} vs {memory:.0} tok/s")),
        (Some(disk), None) => Some(format!("{disk:.0} tok/s")),
        _ => None,
    };
    let width = usize::from(row.width);
    let prefix = format!("{:<8}", "weights");
    let note = [
        speeds
            .as_ref()
            .map(|speeds| format!("{percent} of decode from disk · {speeds}")),
        speeds
            .as_ref()
            .map(|speeds| format!("{percent} · {speeds}")),
        Some(format!("{percent} of decode from disk")),
        Some(percent.clone()),
    ]
    .into_iter()
    .flatten()
    .find(|note| prefix.len() + Line::from(note.as_str()).width() + 10 <= width)
    .unwrap_or_default();
    let bar = width
        .saturating_sub(prefix.len() + Line::from(note.as_str()).width() + 1)
        .max(1);
    let filled = ((share * bar as f64).round() as usize).min(bar);
    let line = Line::from(vec![
        Span::styled(prefix, Style::default().fg(MUTED)),
        Span::styled("█".repeat(filled), Style::default().fg(BLUE)),
        Span::styled("█".repeat(bar - filled), Style::default().fg(EDGE)),
        Span::styled(format!(" {note}"), Style::default().fg(BLUE)),
    ]);
    frame.render_widget(Paragraph::new(line).style(Style::default().bg(PANEL)), row);
}

/// Where the session's cached prompt tokens came from, in whole percentages
/// of its prompt tokens: `RAM 88% · SSD <1%`. The RAM share is what is left
/// of the hit rate after the SSD share, so the two add up to the title's.
pub(crate) fn tiers_label(tiers: Tiers) -> String {
    let share = |tokens: u64| tokens as f64 / tiers.prompt as f64 * 100.0;
    let disk = share(tiers.disk);
    let whole = |percent: f64| format!("{percent:.0}").parse::<f64>().unwrap_or(percent);
    let small_disk = tiers.disk > 0 && disk < 1.0;
    let disk_whole = if small_disk { 0.0 } else { whole(disk) };
    let memory_whole = (whole(share(tiers.memory + tiers.disk)) - disk_whole).max(0.0);
    let disk_label = if small_disk {
        "<1%".to_owned()
    } else {
        format!("{disk_whole:.0}%")
    };
    format!("RAM {memory_whole:.0}% · SSD {disk_label}")
}

/// The session's prompt tokens as one bar: green from memory, cyan loaded
/// from the SSD (never thinner than a cell when it served any), dim computed.
pub(crate) fn draw_tiers(frame: &mut Frame, row: Rect, tiers: Tiers) {
    if row.is_empty() {
        return;
    }
    let share = |tokens: u64| tokens as f64 / tiers.prompt as f64 * 100.0;
    let (memory, disk) = (share(tiers.memory), share(tiers.disk));
    // Whole percentages as the title prints them. The RAM share is what is
    // left of the title's rate after the SSD share, so the two never add up
    // to a point more or less than it (89% and 2% under "KV hit 90%").
    let whole = |percent: f64| format!("{percent:.0}").parse::<f64>().unwrap_or(percent);
    let small_disk = tiers.disk > 0 && disk < 1.0;
    let disk_whole = if small_disk { 0.0 } else { whole(disk) };
    let memory_whole = (whole(share(tiers.memory + tiers.disk)) - disk_whole).max(0.0);
    let disk_label = if small_disk {
        "<1%".to_owned()
    } else {
        format!("{disk_whole:.0}%")
    };
    let width = usize::from(row.width);
    let prefix = format!("{:<8}", "reused");
    let note = [
        format!("RAM {memory_whole:.0}% · SSD {disk_label}"),
        format!("{memory_whole:.0}% · {disk_label}"),
    ]
    .into_iter()
    .find(|note| prefix.len() + Line::from(note.as_str()).width() + 10 <= width)
    .unwrap_or_default();
    let bar = width
        .saturating_sub(prefix.len() + Line::from(note.as_str()).width() + 1)
        .max(1);
    let cells = |percent: f64| ((percent / 100.0 * bar as f64).round() as usize).min(bar);
    let disk_cells = if tiers.disk > 0 {
        cells(disk).max(1)
    } else {
        0
    };
    let memory_cells = cells(memory).min(bar - disk_cells);
    let rest = bar - disk_cells - memory_cells;
    let line = Line::from(vec![
        Span::styled(prefix, Style::default().fg(MUTED)),
        Span::styled("█".repeat(memory_cells), Style::default().fg(GREEN)),
        Span::styled("█".repeat(disk_cells), Style::default().fg(CYAN)),
        Span::styled("█".repeat(rest), Style::default().fg(EDGE)),
        Span::styled(format!(" {note}"), Style::default().fg(GREEN)),
    ]);
    frame.render_widget(Paragraph::new(line).style(Style::default().bg(PANEL)), row);
}
