// SPDX-License-Identifier: MIT
//! Draws a slowdown onto the dashboards: the panel that holds its cause.
use crate::chart_navigation::Chart;
use crate::domain::{CorrelationCause, CorrelationInsight};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::Frame;

/// The panel that shows a signal a slowdown can be explained by.
pub(crate) fn chart_of(cause: CorrelationCause) -> Option<Chart> {
    Some(match cause {
        CorrelationCause::Paging => Chart::Paging,
        CorrelationCause::Compression => Chart::Compression,
        CorrelationCause::MemoryPressure
        | CorrelationCause::ModelMemory
        | CorrelationCause::MetalMemory => Chart::Memory,
        CorrelationCause::Thermal | CorrelationCause::GpuIdle => Chart::Gpu,
        CorrelationCause::GpuPowerDrop => Chart::GpuPower,
        CorrelationCause::DiskIo => Chart::RuntimeDisk,
        CorrelationCause::ConcurrentPrefill => Chart::Prefill,
        CorrelationCause::Queueing => Chart::Queue,
        // The runtime's CPU is a figure in the header, and draft acceptance
        // one on the generation chart's edge: neither has a chart of its own.
        // Nor do recomputed requests, said in Diagnostics, or earlier
        // runs, which are the generation chart's own usual speed.
        CorrelationCause::Cpu
        | CorrelationCause::DraftAcceptance
        | CorrelationCause::KvPressure
        | CorrelationCause::KvPreemption
        | CorrelationCause::EarlierRuns
        | CorrelationCause::Stall
        | CorrelationCause::None => return None,
    })
}

/// The panel showing the signal a slowdown or stall is given as the reason
/// for: the first unusual one, or what the host was doing beside a stall.
/// Sharing the model is expected, so it tags no panel.
pub(crate) fn linked(insight: &CorrelationInsight) -> Option<Chart> {
    if !insight.is_material_drop() || insight.lead.is_empty() || insight.is_sharing() {
        return None;
    }
    match insight.cause {
        // A stall names a host reading only when it ran differently while
        // the model was fast; readings as usual are not marked.
        CorrelationCause::Stall => insight.unusual.first().copied().and_then(chart_of),
        cause => chart_of(cause),
    }
}

/// The Overview panel that draws `chart`: compression and file paging are
/// shown inside the paging panel, so a slowdown put on either tags it.
pub(crate) fn panel_of(chart: Chart) -> Chart {
    match chart {
        Chart::Compression | Chart::FileIo => Chart::Paging,
        chart => chart,
    }
}

/// What the linked panel is tagged with: that this signal is what slowed
/// generation, and by how much, in the widest form that fits `room` cells.
pub(crate) fn tag(insight: &CorrelationInsight, room: usize) -> String {
    let stall = insight.cause == CorrelationCause::Stall;
    let drop = insight
        .delta_percent
        .filter(|_| !stall)
        .map(|percent| format!(" ↓{:.0}%", percent.abs()))
        .unwrap_or_default();
    let (verb, short) = match (stall, insight.phase) {
        (true, _) => ("with gen stall", " ▼ stall "),
        (false, crate::domain::Phase::Generation) => ("with gen drop", " ▼ gen "),
        (false, crate::domain::Phase::Prefill) => ("with prefill drop", " ▼ prefill "),
    };
    [
        format!(" ▲ {verb}{drop} "),
        format!(" ▲ {verb} "),
        short.to_owned(),
    ]
    .into_iter()
    .find(|text| Line::from(text.as_str()).width() <= room)
    .unwrap_or_else(|| short.to_owned())
}

/// Room for the tag on a panel `width` cells wide: one gutter cell on each side.
pub(crate) fn tag_room(width: u16) -> usize {
    usize::from(width).saturating_sub(2)
}

/// Marks the panel at `area` as the one behind the slowdown: tints its rounded
/// border yellow (when bordered), accents the title marker with `▲`, and
/// places the slowdown tag right-aligned on its bottom edge.
pub(crate) fn mark(frame: &mut Frame, area: Rect, insight: &CorrelationInsight) {
    let tag = tag(insight, tag_room(area.width) / 2);
    let trimmed = tag.trim();
    let width = Line::from(trimmed).width() as u16;
    if area.height < 2 || area.width < width + 4 {
        return;
    }
    let color = crate::domain::Tone::Unusual.color();
    let bordered = crate::theme::has_panel_border(area);
    if bordered {
        crate::theme::tint_panel_border(frame, area, color);
    }
    let frame_bottom = frame.area().bottom().saturating_sub(1);
    let tag_y = crate::theme::panel_footer_row(area, frame_bottom).unwrap_or(area.bottom() - 1);
    let buffer = frame.buffer_mut();
    let marker_x = if bordered { area.x + 1 } else { area.x };
    let marker = &mut buffer[(marker_x, area.y)];
    marker.set_symbol("▲");
    marker.set_fg(color);
    marker.modifier.insert(Modifier::BOLD);
    let pad = if bordered {
        format!(" {trimmed} ")
    } else {
        trimmed.to_owned()
    };
    let pad_w = Line::from(pad.as_str()).width() as u16;
    let tag_x = area.right().saturating_sub(1 + pad_w);
    buffer.set_string(
        tag_x,
        tag_y,
        pad,
        Style::default()
            .fg(color)
            .bg(crate::theme::PANEL)
            .add_modifier(Modifier::BOLD),
    );
}
