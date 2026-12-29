// SPDX-License-Identifier: MIT
//! Responsive per-card comparison in Overview, with no aggregate VRAM pool.
use crate::config::Thresholds;
use crate::domain::ChartMetric;
use crate::formatting::{bytes, compact_label};
use crate::gpu;
use crate::theme::{
    draw_canvas_panel, heading_span, stipple_meter, BLUE, CYAN, GREEN, MUTED, PANEL, SELECTED_ROW,
    YELLOW,
};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use std::ops::Range;

/// Project the single Metal device into the same table as driver cards.
/// Never add it to Sample.gpus: its memory is already counted in host RAM.
pub(crate) fn metal_row(s: &crate::domain::Sample) -> Option<gpu::Device> {
    if !s.apple_gpu() {
        return None;
    }
    let clock = s.soc.and_then(|soc| soc.gpu_clock());
    Some(gpu::Device {
        index: 0,
        uuid: String::new(),
        vendor: gpu::Vendor::Apple,
        name: s
            .metal
            .device_name
            .clone()
            .unwrap_or_else(|| "Apple GPU".into()),
        utilization: s.gpu_util,
        used: None,
        total: None,
        temperature: s.gpu_celsius,
        throttle_reasons: None,
        unified: true,
        limits: gpu::Limits {
            ram_used: s.gpu_in_use,
            ram_limit: crate::memory_composition::gpu_limit(s),
            power_mw: s.soc.and_then(|soc| soc.gpu_mw),
            clock_mhz: clock.map(|(mhz, _)| mhz),
            clock_max_mhz: clock.and_then(|(_, max)| max),
            ..Default::default()
        },
    })
}

pub(crate) fn height(count: usize, available: u16) -> u16 {
    // Top border + column labels + at most eight devices + bottom border.
    (count.min(8) as u16 + 3).min(available)
}

pub(crate) fn visible(count: usize, rows: usize, selected: usize) -> Range<usize> {
    if count == 0 || rows == 0 {
        return 0..0;
    }
    let start = selected.min(count - 1) / rows * rows;
    start..(start + rows).min(count)
}

fn gib_pair(used: u64, total: u64) -> String {
    format!(
        "{:.1}/{:.1} GiB",
        used as f64 / (1024.0 * 1024.0 * 1024.0),
        total as f64 / (1024.0 * 1024.0 * 1024.0)
    )
}

/// VRAM used of total; for a GPU without memory of its own, the RAM it
/// holds of the most it may hold.
pub(crate) fn memory_label(device: &gpu::Device) -> String {
    if device.unified {
        return match (device.limits.ram_used, device.limits.ram_limit) {
            (Some(used), Some(limit)) => gib_pair(used, limit),
            (Some(used), None) => bytes(used),
            (None, _) => "—".into(),
        };
    }
    match (device.used, device.total) {
        (Some(used), Some(total)) => gib_pair(used, total),
        (used, total) => format!(
            "{} / {}",
            used.map(bytes).unwrap_or_else(|| "—".into()),
            total.map(bytes).unwrap_or_else(|| "—".into())
        ),
    }
}

/// A clock limit names the state while the card is working; otherwise load.
fn state(device: &gpu::Device, thresholds: Thresholds) -> &'static str {
    if let Some(cause) = device.throttle() {
        if device.busy() {
            return cause.short_label();
        }
    }
    match device.utilization.map(u64::from) {
        None => "unavailable",
        Some(0) => "idle",
        Some(load) if load >= thresholds.gpu_critical_load => "saturated",
        Some(load) if load >= thresholds.gpu_warn_load => "busy",
        Some(_) => "active",
    }
}

/// The table's columns, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Card,
    Name,
    Utilization,
    History,
    State,
    MemoryLoad,
    Memory,
    Power,
    Clock,
    MemoryBusy,
    Link,
    Temperature,
}

/// Utilization, memory and temperature at every width; the load state from
/// 100 columns of table and a memory bar from 120; power from 110, clock and
/// memory activity from 150 and the PCIe link from 180, each only when a
/// card reports it, so no column is all dashes.
fn plan(width: u16, devices: &[gpu::Device]) -> Vec<Column> {
    let reports = |reading: fn(&gpu::Device) -> bool| devices.iter().any(reading);
    let mut columns = vec![Column::Card, Column::Name, Column::Utilization];
    if width >= 150 {
        columns.push(Column::History);
    }
    if width >= 100 {
        columns.push(Column::State);
    }
    // RAM held has a bar only against a limit (an APU's GTT); DGX Spark's
    // limit is all of RAM, which the memory panel already shows.
    if width >= 120
        && (!devices.iter().all(|gpu| gpu.unified) || reports(|gpu| gpu.ram_percent().is_some()))
    {
        columns.push(Column::MemoryLoad);
    }
    columns.push(Column::Memory);
    if width >= 110 && reports(|gpu| gpu.limits.power_mw.is_some()) {
        columns.push(Column::Power);
    }
    if width >= 150 && reports(|gpu| gpu.limits.clock_mhz.is_some()) {
        columns.push(Column::Clock);
    }
    if width >= 150 && reports(|gpu| gpu.limits.memory_busy.is_some()) {
        columns.push(Column::MemoryBusy);
    }
    // An integrated GPU has no slot.
    if width >= 180
        && reports(|gpu| {
            !gpu.unified
                && (gpu.limits.link_gen_max.is_some() || gpu.limits.link_width_max.is_some())
        })
    {
        columns.push(Column::Link);
    }
    columns.push(Column::Temperature);
    columns
}

fn constraint(column: Column, width: u16) -> Constraint {
    match column {
        Column::Card => Constraint::Length(if width >= 150 { 5 } else { 7 }),
        Column::Name if width >= 150 => Constraint::Length(26),
        Column::History => Constraint::Fill(3),
        Column::Name => Constraint::Fill(if width >= 120 { 3 } else { 2 }),
        Column::Utilization if width >= 100 => Constraint::Fill(2),
        Column::Utilization => Constraint::Length(17),
        Column::State => Constraint::Length(14), // 13 for "thermal limit" plus a gap
        Column::MemoryLoad => Constraint::Fill(2),
        Column::Memory => Constraint::Length(21),
        Column::Power => Constraint::Length(12),
        Column::Clock => Constraint::Length(15),
        Column::MemoryBusy => Constraint::Length(10),
        Column::Link => Constraint::Length(10),
        Column::Temperature => Constraint::Length(7),
    }
}

/// What the memory columns hold: a card's own VRAM, or the RAM a GPU
/// without memory of its own holds, against a limit or not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    Vram,
    Ram,
    RamOfLimit,
}

impl Held {
    fn of(devices: &[gpu::Device]) -> Self {
        if !devices.iter().all(|gpu| gpu.unified) {
            Self::Vram
        } else if devices.iter().any(|gpu| gpu.limits.ram_limit.is_some()) {
            Self::RamOfLimit
        } else {
            Self::Ram
        }
    }
}

fn label(column: Column, held: Held) -> &'static str {
    match column {
        Column::Card => "GPU",
        Column::Name => "DEVICE",
        Column::Utilization => "UTILIZATION",
        Column::History => "LOAD TREND",
        Column::State => "STATE",
        Column::MemoryLoad if held == Held::Vram => "VRAM LOAD",
        Column::MemoryLoad => "RAM LOAD",
        Column::Memory => match held {
            Held::Vram => "VRAM USED / TOTAL",
            Held::RamOfLimit => "RAM USED / LIMIT",
            Held::Ram => "RAM USED",
        },
        Column::Power => "POWER",
        Column::Clock => "CLOCK",
        Column::MemoryBusy => "MEM BUSY",
        Column::Link => "PCIE",
        Column::Temperature => "TEMP",
    }
}

fn columns(area: Rect, plan: &[Column]) -> Vec<Rect> {
    let widths: Vec<Constraint> = plan
        .iter()
        .map(|column| constraint(*column, area.width))
        .collect();
    Layout::horizontal(widths).split(area).to_vec()
}

// Use the same poll window as the rest of Overview, including when
// scrubbing. The table margins and trend gutter each take two cells.
pub(crate) fn trend_width(width: u16, devices: &[gpu::Device]) -> Option<usize> {
    let header = Rect::new(0, 0, width.saturating_sub(2), 1);
    let plan = plan(header.width, devices);
    let index = plan.iter().position(|c| matches!(c, Column::History))?;
    Some(usize::from(
        columns(header, &plan)[index].width.saturating_sub(2),
    ))
}

fn text(frame: &mut Frame, area: Rect, value: impl Into<String>, color: Color) {
    frame.render_widget(
        Paragraph::new(value.into()).style(Style::default().fg(color)),
        area,
    );
}

fn meter(frame: &mut Frame, area: Rect, percent: Option<u16>, color: Color) {
    let bar_width = area.width.saturating_sub(6);
    if let Some(percent) = percent {
        let spans = stipple_meter(f64::from(percent), usize::from(bar_width), color);
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(area.x, area.y, bar_width, 1),
        );
    } else {
        text(frame, Rect::new(area.x, area.y, bar_width, 1), "—", MUTED);
    }
    frame.render_widget(
        Paragraph::new(
            percent
                .map(|n| format!("{n}%"))
                .unwrap_or_else(|| "—".into()),
        )
        .alignment(Alignment::Right)
        .style(Style::default().fg(if percent.is_some() {
            Color::White
        } else {
            MUTED
        })),
        Rect::new(area.x + bar_width, area.y, 5.min(area.width), 1),
    );
}

pub(crate) fn draw(frame: &mut Frame, area: Rect, devices: &[gpu::Device], app: &crate::app::App) {
    let selected = app.gpu_selected;
    let thresholds = app.thresholds;
    let unit = app.temperature_unit;
    let history = &app.collector.gpu_series;
    if area.width < 4 || area.height < 2 || devices.is_empty() {
        return;
    }
    let dense = area.height < 4 || (area.height == 4 && devices.len() > 1);
    let visible_rows = area.height.saturating_sub(if dense { 1 } else { 3 }) as usize;
    let range = visible(devices.len(), visible_rows.max(1), selected);
    let footer = if range.len() < devices.len() {
        format!(
            "device-wide · cards {}–{} / {} · [ / ] select GPU",
            range.start + 1,
            range.end,
            devices.len()
        )
    } else if devices.len() > 1 {
        crate::inference::balance(devices)
            .map(|explanation| {
                crate::ui::whole_fields(
                    &format!("{explanation} · [ / ] select GPU"),
                    usize::from(area.width.saturating_sub(5)),
                )
            })
            .unwrap_or_else(|| "device-wide · VRAM belongs to each card · [ / ] select GPU".into())
    } else if devices[0].vendor == gpu::Vendor::Apple {
        "Metal · GPU memory is part of unified RAM".into()
    } else {
        format!("device-wide · {}", gpu::source(devices))
    };
    let title = Line::from(vec![
        heading_span("GPU devices"),
        Span::styled("  g details", Style::default().fg(CYAN)),
        Span::styled(
            if devices[0].vendor == gpu::Vendor::Apple {
                "  Apple · unified memory".to_owned()
            } else {
                format!(
                    "  {} · {} {}",
                    gpu::vendors(devices),
                    devices.len(),
                    if devices.len() == 1 { "card" } else { "cards" }
                )
            },
            Style::default().fg(MUTED),
        ),
    ]);
    // Keep combined board power when sensor charts give way to the
    // table. Never present a partial sum as the fleet's power.
    let power_label = |mw, cap| match (devices[0].vendor, mw) {
        (gpu::Vendor::Apple, Some(mw)) => crate::ioreport::watts_label(mw),
        _ => gpu::power_label(mw, cap),
    };
    let power = gpu::board_power_mw(devices)
        .filter(|_| devices.len() > 1 || area.width < 112)
        .map(|mw| power_label(Some(mw), gpu::power_cap_mw(devices)))
        .map(|value| {
            if devices.len() > 1 {
                format!("total {value}")
            } else {
                value
            }
        })
        .filter(|s| title.width() + s.len() + 7 <= usize::from(area.width))
        .map(|s| Line::styled(s, Style::default().fg(MUTED)));
    let compact_power = power
        .as_ref()
        .filter(|_| dense && devices.len() == 1)
        .map(ToString::to_string);
    let inner = if dense {
        frame.render_widget(Block::default().style(Style::default().bg(PANEL)), area);
        Rect::new(area.x + 1, area.y, area.width - 2, area.height)
    } else {
        draw_canvas_panel(
            frame,
            area,
            title,
            power,
            Some(Line::from(Span::styled(footer, Style::default().fg(MUTED)))),
        )
    };
    // A dense table uses every body row. Mark the header gutter
    // without painting over the last device's sensor readings.
    if matches!(
        crate::drop_marks::linked(&app.collector.current.correlation),
        Some(crate::chart_navigation::Chart::Gpu | crate::chart_navigation::Chart::GpuPower)
    ) {
        let x = area.x + u16::from(crate::theme::has_panel_border(area));
        frame.buffer_mut()[(x, area.y)]
            .set_symbol("▲")
            .set_fg(crate::theme::UNUSUAL);
    }
    if inner.height < 2 || inner.width < 2 {
        return;
    }
    let header = Rect::new(inner.x, inner.y, inner.width, 1);
    let plan = plan(header.width, devices);
    let held = Held::of(devices);
    for (area, column) in columns(header, &plan).into_iter().zip(&plan) {
        if dense && *column == Column::Name {
            if devices.len() == 1 {
                let slot = Rect::new(header.x, header.y, area.right() - header.x, 1);
                let watts = compact_power.as_deref().unwrap_or("");
                let hint = if watts.len() + 17 <= usize::from(slot.width) {
                    " · g"
                } else {
                    ""
                };
                text(frame, slot, format!("GPU devices{hint}  {watts}"), CYAN);
            } else {
                text(
                    frame,
                    area,
                    format!("GPU devices · {} · g", devices.len()),
                    CYAN,
                );
            }
        } else if dense && *column == Column::Card {
            if devices.len() > 1 {
                text(frame, area, "[ / ]", MUTED);
            }
        } else {
            text(frame, area, label(*column, held), MUTED);
        }
    }
    for (row, i) in range.enumerate() {
        let device = &devices[i];
        let y = header.y + 1 + row as u16;
        if y >= inner.bottom() {
            break;
        }
        let row_area = Rect::new(header.x, y, header.width, 1);
        let selected = i == selected.min(devices.len() - 1);
        frame.render_widget(
            Block::default().style(Style::default().bg(if selected {
                SELECTED_ROW
            } else {
                PANEL
            })),
            row_area,
        );
        let load_color = device
            .utilization
            .map(|n| ChartMetric::Gpu.tone(u64::from(n), thresholds).color())
            .unwrap_or(MUTED);
        let memory_color = device
            .memory_percent()
            .and_then(|percent| thresholds.gpu_memory_tone(f64::from(percent)))
            .map(crate::domain::Tone::color);
        let limits = &device.limits;
        for (cell, column) in columns(row_area, &plan).into_iter().zip(&plan) {
            match column {
                Column::Card => text(
                    frame,
                    cell,
                    format!("{} {}", if selected { "▸" } else { " " }, device.index),
                    if selected { CYAN } else { MUTED },
                ),
                Column::Name => text(
                    frame,
                    cell,
                    {
                        let room = cell.width.saturating_sub(2) as usize;
                        let name = device.name.trim_start_matches("SIM NVIDIA ");
                        compact_label(name, room)
                    },
                    Color::White,
                ),
                Column::Utilization => {
                    meter(frame, cell, device.utilization.map(u16::from), load_color)
                }
                Column::History => {
                    let plot = Rect::new(cell.x, cell.y, cell.width.saturating_sub(2), 1);
                    app.draw_load_trend(frame, plot, device);
                }
                Column::State => {
                    let fault =
                        device.throttle().is_some_and(|cause| cause.is_fault()) && device.busy();
                    let color = if fault { YELLOW } else { load_color };
                    text(frame, cell, state(device, thresholds), color);
                }
                Column::MemoryLoad if device.unified => {
                    meter(frame, cell, device.ram_percent(), BLUE);
                }
                Column::MemoryLoad => meter(
                    frame,
                    cell,
                    device.memory_percent(),
                    memory_color.unwrap_or(BLUE),
                ),
                Column::Memory => {
                    let label = memory_label(device);
                    let len = label.chars().count() as u16;
                    text(frame, cell, label, memory_color.unwrap_or(Color::White));
                    if let Some(delta) = history.allocation_change(device) {
                        let n = delta.unsigned_abs().div_ceil(1 << 20);
                        let change = if n < 1024 {
                            format!("{n}M")
                        } else {
                            format!("{:.1}G", n as f64 / 1024.)
                        };
                        let glyph = if delta > 0 { "+" } else { "−" };
                        if len + change.len() as u16 + 3 <= cell.width {
                            frame.buffer_mut().set_string(
                                cell.x + len + 1,
                                cell.y,
                                format!("{glyph}{change}"),
                                Style::default().fg(if delta > 0 { BLUE } else { GREEN }),
                            );
                        }
                    }
                }
                Column::Power => text(
                    frame,
                    cell,
                    power_label(limits.power_mw, limits.power_cap_mw),
                    MUTED,
                ),
                Column::Clock => text(
                    frame,
                    cell,
                    gpu::clock_label(limits.clock_mhz, limits.clock_max_mhz),
                    MUTED,
                ),
                Column::MemoryBusy => text(
                    frame,
                    cell,
                    limits
                        .memory_busy
                        .map(|busy| format!("{busy}%"))
                        .unwrap_or_else(|| "—".into()),
                    MUTED,
                ),
                // What the card and its slot allow: an idle card slows its
                // link, so the current one is told only when it costs.
                Column::Link => text(
                    frame,
                    cell,
                    gpu::link_label(limits.link_gen_max, limits.link_width_max),
                    MUTED,
                ),
                Column::Temperature => text(
                    frame,
                    cell,
                    device
                        .temperature
                        .map(|n| unit.format(n))
                        .unwrap_or_else(|| "—".into()),
                    device
                        .temperature
                        .map(|n| thresholds.gpu_temp_tone(n).color())
                        .unwrap_or(MUTED),
                ),
            }
        }
    }
}

/// One line per card for the static report: identity, every reading the
/// card gave, and its state. Readings it does not report are left out.
pub(crate) fn static_lines(
    devices: &[gpu::Device],
    thresholds: Thresholds,
    unit: crate::temperature::Unit,
) -> Vec<String> {
    devices
        .iter()
        .map(|device| {
            let limits = &device.limits;
            let mut fields = vec![
                device.name.clone(),
                device.uuid.clone(),
                format!(
                    "utilization {}",
                    device
                        .utilization
                        .map(|n| format!("{n}%"))
                        .unwrap_or_else(|| "—".into())
                ),
                format!(
                    "{} {}",
                    if device.unified { "RAM" } else { "VRAM" },
                    memory_label(device)
                ),
                format!(
                    "temperature {}",
                    device
                        .temperature
                        .map(|n| unit.format(n))
                        .unwrap_or_else(|| "—".into())
                ),
            ];
            if limits.power_mw.is_some() {
                fields.push(format!(
                    "power {}",
                    gpu::power_label(limits.power_mw, limits.power_cap_mw)
                ));
            }
            if limits.clock_mhz.is_some() {
                fields.push(format!(
                    "clock {}",
                    gpu::clock_label(limits.clock_mhz, limits.clock_max_mhz)
                ));
            }
            if let Some(n) = limits.memory_clock_mhz {
                fields.push(format!("memory clock {n} MHz"));
            }
            if let Some(n) = limits.fan_target_percent {
                fields.push(format!("fan target {n}%"));
            }
            if let Some(busy) = limits.memory_busy {
                fields.push(format!("memory busy {busy}%"));
            }
            let now = (limits.link_gen, limits.link_width);
            let max = (limits.link_gen_max, limits.link_width_max);
            if !device.unified && (now != (None, None) || max != (None, None)) {
                fields.push(if now == max || now == (None, None) {
                    format!("PCIe {}", gpu::link_label(max.0, max.1))
                } else {
                    format!(
                        "PCIe {} of {}",
                        gpu::link_label(now.0, now.1),
                        gpu::link_label(max.0, max.1)
                    )
                });
            }
            if let (false, Some(used)) = (device.unified, limits.ram_used) {
                fields.push(format!(
                    "GTT {}",
                    match limits.ram_limit {
                        Some(limit) => gib_pair(used, limit),
                        None => bytes(used),
                    }
                ));
            }
            fields.push(state(device, thresholds).into());
            format!("GPU {:<8}{}", device.index, fields.join(" · "))
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/gpu_dashboard.rs"]
mod tests;
