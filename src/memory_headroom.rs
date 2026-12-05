// SPDX-License-Identifier: MIT
//! The memory panel, laid out as the hardware is. Where the GPU has no
//! memory of its own (Apple Silicon, NVIDIA's integrated GPUs) there is one
//! pool: what the GPU uses is RAM, so it is drawn as a part of the one RAM
//! bar, never as a second meter. Where cards have their own memory there
//! are two pools and two meters, VRAM and RAM. The panel's headline is how
//! much RAM models can still use before macOS has to page or swap: free
//! memory plus the file cache the OS drops on demand, or the room under the
//! GPU limit where that is less. Past free memory and cache a model can still
//! grow up to the GPU limit, but only by macOS compressing and swapping
//! other apps, so that room is said apart (`GPU limit allows 6.2 GiB`). A
//! share of RAM "resident" reads as an alarm on a machine whose cache is
//! full and whose pressure is normal; the room before swapping does not.
use crate::domain::{Sample, Tone};
use crate::formatting::bytes;
use crate::memory_composition::{draw_composition, gpu_limit, kind_colors, segments};
use crate::theme::{CYAN, EDGE, MUTED, PANEL, RED};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

const PREFIX: u16 = 5;

/// `25.6 / 32.0 GiB` where both share a unit, else both in full.
pub(crate) fn of_total(used: u64, total: u64) -> String {
    let (used, total) = (bytes(used), bytes(total));
    match (used.rsplit_once(' '), total.rsplit_once(' ')) {
        (Some((value, unit)), Some((_, total_unit))) if unit == total_unit => {
            format!("{value} / {total}")
        }
        _ => format!("{used} / {total}"),
    }
}

/// What RAM can still take before macOS pages or swaps: free memory, plus
/// the file cache it drops on demand.
pub(crate) fn left(sizes: [u64; 5]) -> u64 {
    sizes[3].saturating_add(sizes[4])
}

/// What models can still use on one pool before macOS pages or swaps, as
/// the panel's headline says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Left {
    /// Free RAM and the file cache the OS gives back on demand: RAM is the
    /// cap, or no GPU limit is known.
    Ram(u64),
    /// The room under the GPU limit, where that is less than free RAM and
    /// cache: the limit is the cap.
    ToLimit(u64),
    /// GPU memory is past its limit, by this much.
    OverLimit(u64),
}

impl Left {
    /// The headline figure in bytes: nothing once over the limit.
    pub(crate) fn bytes(self) -> u64 {
        match self {
            Left::Ram(bytes) | Left::ToLimit(bytes) => bytes,
            Left::OverLimit(_) => 0,
        }
    }

    /// The figure in a few words, for the Journal, the report and the
    /// assessment: `3.8 GiB before swapping`, `2.0 GiB to GPU limit` or
    /// `over GPU limit by 1.0 GiB`.
    pub(crate) fn short_label(self) -> String {
        match self {
            Left::Ram(room) => format!("{} before swapping", bytes(room)),
            Left::ToLimit(room) => format!("{} to GPU limit", bytes(room)),
            Left::OverLimit(over) => format!("over GPU limit by {}", bytes(over)),
        }
    }
}

/// The room under the GPU limit on one pool, when a limit is known and GPU
/// memory is under it.
pub(crate) fn limit_room(sample: &Sample, memory: crate::gpu::Memory) -> Option<u64> {
    let limit = gpu_limit(sample).filter(|_| memory == crate::gpu::Memory::Shared)?;
    limit.checked_sub(sample.gpu_in_use.unwrap_or(sample.wired))
}

/// What is left on a machine whose GPU memory is `memory`: free RAM and
/// file cache, or on one pool the room under the GPU limit where that is
/// less. Against the limit counts Metal's own count of GPU memory, else
/// wired RAM, which bounds it. `None` when the OS reports no composition.
pub(crate) fn left_for(sample: &Sample, memory: crate::gpu::Memory) -> Option<Left> {
    segments(sample).map(|sizes| left_of(sample, sizes, memory))
}

/// `left_for` over RAM's composition, `sizes`.
fn left_of(sample: &Sample, sizes: [u64; 5], memory: crate::gpu::Memory) -> Left {
    let ram = left(sizes);
    let limit = gpu_limit(sample).filter(|_| memory == crate::gpu::Memory::Shared);
    let limited = sample.gpu_in_use.unwrap_or(sample.wired);
    match limit {
        Some(limit) if limited > limit => Left::OverLimit(limited - limit),
        Some(limit) if limit - limited < ram => Left::ToLimit(limit - limited),
        _ => Left::Ram(ram),
    }
}

/// GPU memory's colour: the colour of wired RAM, which it is the larger
/// part of on a machine running a model. The header's meter uses it too.
pub(crate) fn gpu_fill() -> Color {
    kind_colors()[0]
}

/// The part of GPU memory that is not the model's weights.
const GPU_OTHER: Color = Color::Rgb(170, 190, 255);

/// Wired RAM the GPU does not hold: the kernel and locked pages.
const OTHER_WIRED: Color = Color::Rgb(74, 96, 178);

/// The warning colour of GPU memory near its limit, as the header's meter.
pub(crate) fn gpu_tone(used: u64, limit: u64) -> Option<Tone> {
    let percent = used as f64 * 100.0 / limit as f64;
    if percent >= 97.0 {
        Some(Tone::Red)
    } else if percent >= 90.0 {
        Some(Tone::Yellow)
    } else {
        None
    }
}

/// A row of what a meter measures, with what is left at its right. The
/// first wording on the left that fits is used; the reading always stays.
fn text(frame: &mut Frame, row: Rect, left: Vec<Vec<Span<'static>>>, right: Span<'static>) {
    let room = usize::from(row.width);
    let right_width = right.width();
    let mut line = left
        .into_iter()
        .map(Line::from)
        .find(|line| line.width() + 1 + right_width <= room)
        .unwrap_or_default();
    let gap = room.saturating_sub(line.width() + right_width);
    line.spans.push(Span::raw(" ".repeat(gap)));
    line.spans.push(right);
    frame.render_widget(Paragraph::new(line).style(Style::default().bg(PANEL)), row);
}

/// A labelled meter row: prefix, bar, reading. Returns the bar's area.
fn meter(frame: &mut Frame, row: Rect, prefix: &str, reading: &str, color: Color) -> Rect {
    let reading_width = Line::from(reading).width() as u16 + 2;
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{prefix:<5}"), Style::default().fg(MUTED)),
            Span::raw(" ".repeat(usize::from(
                row.width.saturating_sub(PREFIX + reading_width),
            ))),
            Span::styled(format!("  {reading}"), Style::default().fg(color)),
        ]))
        .style(Style::default().bg(PANEL)),
        row,
    );
    Rect::new(
        row.x + PREFIX,
        row.y,
        row.width.saturating_sub(PREFIX + reading_width),
        1,
    )
}

/// Cells the history's axis labels take (`36.0 GiB` and a space).
pub(crate) const AXIS_GUTTER: u16 = 9;

/// The model's own GPU memory, when the runtime reports it and it is part
/// of what the GPU holds: the rest is the KV cache, working memory and
/// anything else on the GPU.
fn model_share(sample: &Sample, used: u64) -> Option<u64> {
    sample
        .llm_model_memory
        .filter(|model| *model > 0 && *model <= used)
}

/// One entry of the breakdown: a kind of memory, its colour and its size.
#[derive(Clone, Copy)]
struct Part {
    name: &'static str,
    color: Color,
    size: u64,
}

/// The breakdown as legend rows: one row where it fits, else two balanced
/// rows of whole entries. `None` when the sizes cannot be shown whole.
fn legend_rows(parts: &[Part], room: usize, rows: usize) -> Option<Vec<Vec<Span<'static>>>> {
    // Room around each swatch to tell the entries apart, tighter only where
    // that is what lets the sizes fit.
    SPACINGS
        .into_iter()
        .find_map(|(swatch, gap)| legend_rows_spaced(parts, room, rows, swatch, gap))
}

/// A swatch with its space, and the gap between entries: roomy first.
const SPACINGS: [(&str, usize); 3] = [("█ ", 2), ("█ ", 1), ("█", 1)];

fn legend_rows_spaced(
    parts: &[Part],
    room: usize,
    rows: usize,
    swatch: &'static str,
    gap: usize,
) -> Option<Vec<Vec<Span<'static>>>> {
    // Every size with its unit: `GPU 26.1 GiB`, never a bare `26.1`.
    let item = |index: usize| {
        let part = parts[index];
        vec![
            Span::styled(swatch, Style::default().fg(part.color)),
            Span::styled(
                format!("{} {}", part.name, bytes(part.size)),
                Style::default().fg(MUTED),
            ),
        ]
    };
    let line = |indent: usize, range: std::ops::Range<usize>| {
        let mut spans = vec![Span::raw(" ".repeat(indent))];
        for index in range {
            if spans.len() > 1 {
                spans.push(Span::raw(" ".repeat(gap)));
            }
            spans.extend(item(index));
        }
        spans
    };
    let width = |spans: &[Span]| spans.iter().map(Span::width).sum::<usize>();
    for indent in [usize::from(PREFIX), 0] {
        let whole = line(indent, 0..parts.len());
        if rows >= 1 && width(&whole) <= room {
            return Some(vec![whole]);
        }
    }
    if rows < 2 {
        return None;
    }
    for indent in [usize::from(PREFIX), 0] {
        // The split that leaves the two rows nearest in width.
        let split = (1..parts.len())
            .map(|at| (line(indent, 0..at), line(indent, at..parts.len())))
            .filter(|(first, second)| width(first) <= room && width(second) <= room)
            .min_by_key(|(first, second)| width(first).max(width(second)));
        if let Some((first, second)) = split {
            return Some(vec![first, second]);
        }
    }
    None
}

/// Draw the panel body: one bar of all RAM by what holds it, GPU memory
/// first; what is left, and how much more context fits; each part's size;
/// who holds the most; and the same parts over time. `columns` gives, for a
/// plot of that many columns, each column's memory. Returns false when the
/// OS reports no composition.
pub(crate) fn draw(
    frame: &mut Frame,
    area: Rect,
    sample: &Sample,
    columns: impl Fn(usize) -> Vec<Option<Column>>,
) -> bool {
    draw_for(frame, area, sample, sample.gpu_memory(), columns)
}

/// `draw` for a machine whose GPU memory is `memory`.
pub(crate) fn draw_for(
    frame: &mut Frame,
    area: Rect,
    sample: &Sample,
    memory: crate::gpu::Memory,
    columns: impl Fn(usize) -> Vec<Option<Column>>,
) -> bool {
    let Some(sizes) = segments(sample) else {
        return false;
    };
    if area.is_empty() {
        return true;
    }
    let [wired, app, compressed, cache, _] = sizes;
    // Cards with memory of their own: a second pool, with its own meter.
    let dedicated = match memory {
        crate::gpu::Memory::Dedicated { used, total } => Some((used, total)),
        _ => None,
    };
    let shared = memory == crate::gpu::Memory::Shared;
    let limit = gpu_limit(sample).filter(|_| shared);
    // Shared memory: what the GPU holds is part of wired RAM. A count
    // above wired RAM is not a part of it to draw: the kinds then stay
    // whole and the count is only held against the limit.
    let gpu = sample.gpu_in_use.filter(|gpu| shared && *gpu <= wired);
    // Against the limit: Metal's own count, else wired RAM, which bounds it.
    let limited = sample.gpu_in_use.unwrap_or(sample.wired);
    let warning = limit
        .and_then(|limit| gpu_tone(limited, limit))
        .map(Tone::color);
    let model = gpu.and_then(|gpu| model_share(sample, gpu));
    // Each meter gets a second row once there is room for it.
    let detailed = area.height >= 2 * (1 + u16::from(dedicated.is_some()));
    let mut y = area.y;
    let mut bottom = area.bottom();
    let row = |y: u16| Rect::new(area.x, y, area.width, 1);
    let tone = sample.pressure_tone.color();

    if let Some((vram, total)) = dedicated {
        let near_full = gpu_tone(vram, total).map(Tone::color);
        let bar = meter(
            frame,
            row(y),
            "VRAM",
            &of_total(vram, total),
            near_full.unwrap_or(CYAN),
        );
        let filled =
            (u128::from(vram.min(total)) * u128::from(bar.width) / u128::from(total)) as u16;
        for x in 0..bar.width {
            frame.buffer_mut()[(bar.x + x, bar.y)]
                .set_symbol(" ")
                .set_bg(if x < filled {
                    near_full.unwrap_or_else(gpu_fill)
                } else {
                    EDGE
                });
        }
        y += 1;
        if detailed && y < bottom {
            text(
                frame,
                row(y),
                vec![vec![]],
                Span::styled(
                    format!("{} left", bytes(total.saturating_sub(vram))),
                    Style::default().fg(near_full.unwrap_or(CYAN)),
                ),
            );
            y += 1;
        }
        if y >= bottom {
            return true;
        }
    }

    // All of RAM in one bar.
    let used = wired + app + compressed;
    let bar = meter(
        frame,
        row(y),
        "RAM",
        &of_total(used, sample.total_memory),
        tone,
    );
    draw_composition(frame, bar, sample, false);
    // The wired segment split: the model's weights, the rest of what the
    // GPU holds, then wired RAM that is not the GPU's.
    if let Some(gpu) = gpu.filter(|_| wired > 0) {
        let wired_color = kind_colors()[0];
        let cells = (0..bar.width)
            .take_while(|x| frame.buffer_mut()[(bar.x + x, bar.y)].bg == wired_color)
            .count() as u64;
        let share = |value: u64| {
            ((u128::from(value) * u128::from(cells) * 2 + u128::from(wired))
                / (u128::from(wired) * 2)) as u64
        };
        let gpu_cells = share(gpu);
        let model_cells = model.map_or(gpu_cells, share);
        for x in 0..cells {
            let fill = if x >= gpu_cells {
                OTHER_WIRED
            } else if let Some(warning) = warning {
                warning
            } else if x < model_cells {
                gpu_fill()
            } else {
                GPU_OTHER
            };
            frame.buffer_mut()[(bar.x + x as u16, bar.y)].set_bg(fill);
        }
    }
    y += 1;

    let room = usize::from(area.width);
    // The breakdown, most detailed first: the GPU's part split where the
    // runtime gives its model's size.
    let mut breakdowns: Vec<Vec<Part>> = Vec::new();
    let rest = [
        Part {
            name: "app",
            color: kind_colors()[1],
            size: app,
        },
        Part {
            name: "comp",
            color: kind_colors()[2],
            size: compressed,
        },
        Part {
            name: "cache",
            color: kind_colors()[3],
            size: cache,
        },
    ];
    match gpu {
        Some(gpu) => {
            let gpu_color = warning.unwrap_or_else(gpu_fill);
            // Beside the GPU's own entry, wired RAM is the rest of it.
            let other = Part {
                name: "wired",
                color: OTHER_WIRED,
                size: wired - gpu,
            };
            if let Some(model) = model {
                let mut parts = vec![
                    Part {
                        name: "model",
                        color: gpu_color,
                        size: model,
                    },
                    Part {
                        name: "KV cache & other",
                        color: warning.unwrap_or(GPU_OTHER),
                        size: gpu - model,
                    },
                    other,
                ];
                parts.extend(rest);
                breakdowns.push(parts);
            }
            let mut parts = vec![
                Part {
                    name: "GPU",
                    color: gpu_color,
                    size: gpu,
                },
                other,
            ];
            parts.extend(rest);
            breakdowns.push(parts);
        }
        None => {
            let mut parts = vec![Part {
                name: "wired",
                color: kind_colors()[0],
                size: wired,
            }];
            parts.extend(rest);
            breakdowns.push(parts);
        }
    }

    // The same pool over time, where there is width for it and samples.
    let points = (area.width > AXIS_GUTTER + 2)
        .then(|| columns(usize::from(area.width - AXIS_GUTTER)))
        .filter(|points| points.iter().any(Option::is_some));
    // The kinds and their sizes on the panel's bottom edge, the most
    // detailed that fits; without an edge under this area, its last rows
    // (two where the sizes need them and the panel is tall enough).
    // Names alone are the last resort: the sizes are the point.
    let names = || {
        breakdowns.iter().find_map(|parts| {
            let mut spans = Vec::new();
            for part in parts {
                spans.push(Span::styled("█", Style::default().fg(part.color)));
                spans.push(Span::styled(
                    format!("{} ", part.name),
                    Style::default().fg(MUTED),
                ));
            }
            (spans.iter().map(Span::width).sum::<usize>() <= room).then_some(vec![spans])
        })
    };
    let sized = |rows: usize| {
        breakdowns
            .iter()
            .find_map(|parts| legend_rows(parts, room, rows))
    };
    let (legend, at) = if area.bottom() < frame.area().bottom() {
        match sized(1) {
            Some(legend) => (Some(legend), area.bottom()),
            // Too narrow for the sizes on the edge: two rows inside, where
            // the history keeps rows of its own; else the names on the edge.
            None => match sized(2).filter(|_| y + 2 + 4 <= bottom) {
                Some(legend) => {
                    bottom -= legend.len() as u16;
                    (Some(legend), bottom)
                }
                None => (names(), area.bottom()),
            },
        }
    } else if y + 1 < bottom {
        let legend = sized(1)
            .or_else(|| sized(2).filter(|_| y + 4 < bottom))
            .or_else(names);
        bottom -= legend.as_ref().map_or(0, |rows| rows.len() as u16);
        (legend, bottom)
    } else {
        (None, bottom)
    };
    for (offset, spans) in legend.unwrap_or_default().into_iter().enumerate() {
        let spans: Vec<Span> = spans
            .into_iter()
            .skip_while(|span| span.content.trim().is_empty())
            .collect();
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(area.x, at + offset as u16, area.width, 1),
        );
    }
    // What models can still use before macOS pages or swaps, on the right;
    // under it, where RAM is the cap, the GPU limit's larger room; then how
    // much more context the headline holds. The GPU's share of its limit is
    // the header's.
    if detailed && y < bottom {
        let headroom = left_of(sample, sizes, memory);
        let wordings: Vec<(String, Color)> = match headroom {
            Left::OverLimit(over) => vec![(format!("over GPU limit by {}", bytes(over)), RED)],
            Left::ToLimit(room) => vec![
                (
                    format!("{} for models · GPU limit", bytes(room)),
                    warning.unwrap_or(tone),
                ),
                (
                    format!("{} to GPU limit", bytes(room)),
                    warning.unwrap_or(tone),
                ),
            ],
            Left::Ram(room) => vec![
                (format!("{} for models before swapping", bytes(room)), tone),
                (format!("{} before swapping", bytes(room)), tone),
            ],
        };
        let (wording, color) = wordings
            .iter()
            .find(|(wording, _)| Line::from(wording.as_str()).width() <= room)
            .or(wordings.last())
            .cloned()
            .unwrap_or((String::new(), tone));
        text(
            frame,
            row(y),
            vec![vec![]],
            Span::styled(wording, Style::default().fg(color)),
        );
        y += 1;
        let chart_rows = |y: u16| bottom.saturating_sub(y);
        let keeps_chart = |y: u16| match &points {
            Some(_) => chart_rows(y + 1) >= 2,
            None => y < bottom,
        };
        // Past free memory and cache a model can still grow to the GPU
        // limit, but only by macOS compressing and swapping other apps.
        if let (Left::Ram(ram), Some(allowed)) = (headroom, limit_room(sample, memory)) {
            let line = format!("GPU limit allows {}", bytes(allowed));
            if allowed > ram
                && y < bottom
                && keeps_chart(y)
                && Line::from(line.as_str()).width() <= room
            {
                text(
                    frame,
                    row(y),
                    vec![vec![]],
                    Span::styled(line, Style::default().fg(MUTED)),
                );
                y += 1;
            }
        }
        // How much more context the headline holds, under it: the first row
        // to go, shown only where the history keeps its rows (or there is
        // none).
        let forecast = crate::context_left::forecast_for(sample, memory)
            .and_then(|forecast| {
                forecast
                    .labels()
                    .into_iter()
                    .find(|label| Line::from(label.as_str()).width() <= room)
            })
            .filter(|_| y < bottom && keeps_chart(y) && (points.is_none() || chart_rows(y) > 2));
        if let Some(label) = forecast {
            text(
                frame,
                row(y),
                vec![vec![]],
                Span::styled(label, Style::default().fg(MUTED)),
            );
            y += 1;
        }
    }
    // The headline over time, on its own scale, so a margin shrinking
    // shows: what models can use before swapping (free RAM and file cache,
    // or the room under the GPU limit where that is less), or a card's own
    // memory left. Each column in its sample's grade.
    let rows = bottom.saturating_sub(y);
    let Some(points) = points.filter(|_| rows >= 2) else {
        return true;
    };
    let limit = gpu_limit(sample).filter(|_| shared);
    let left_at = |column: &Column| -> u64 {
        let ram = left(column.sizes);
        match (dedicated, limit) {
            (Some((_, total)), _) => column.gpu.map_or(ram, |vram| total.saturating_sub(vram)),
            (None, Some(limit)) => {
                let held = column.gpu.unwrap_or(column.sizes[0]);
                limit.saturating_sub(held).min(ram)
            }
            (None, None) => ram,
        }
    };
    let peak = points.iter().flatten().map(left_at).max().unwrap_or(0);
    let top = crate::chart_scale::ceiling(peak.div_ceil(1 << 30).max(1), 1) << 30;
    level_chart(
        frame,
        Rect::new(area.x, y, area.width, rows),
        // A plain scale: the panel's reading above says what is left now.
        None,
        top,
        &points,
        |column| {
            let color = column.tone.color();
            Some(([0, 0, 0, left_at(column)], [color; 4]))
        },
    );
    true
}

/// A level over time against `top`: up to four stacked bands per column,
/// each given by where it ends, drawn dim with the stack's top to the
/// eighth of a row. The gutter gives the top, then the chart's name where
/// there are two charts, else zero at the bottom.
fn level_chart(
    frame: &mut Frame,
    area: Rect,
    name: Option<&str>,
    top: u64,
    points: &[Option<Column>],
    stack: impl Fn(&Column) -> Option<([u64; 4], [Color; 4])>,
) {
    const BLOCKS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let rows = area.height;
    let plot = Rect::new(area.x + AXIS_GUTTER, area.y, area.width - AXIS_GUTTER, rows);
    let gutter = |y: u16| Rect::new(area.x, y, AXIS_GUTTER, 1);
    frame_label(frame, gutter(plot.y), bytes(top));
    match name {
        Some(name) if rows >= 2 => frame_label(frame, gutter(plot.y + 1), name.to_owned()),
        Some(_) => {}
        None => frame_label(frame, gutter(plot.bottom() - 1), "0".into()),
    }
    let eighths =
        |value: u64| (u128::from(value.min(top)) * u128::from(rows) * 8 / u128::from(top)) as u16;
    for (column, point) in points.iter().enumerate() {
        let Some(point) = point else {
            continue;
        };
        let Some((ends, colors)) = stack(point) else {
            continue;
        };
        let tops = ends.map(eighths);
        // Any reading shows, however small against the top.
        let height = tops[3].max(u16::from(ends[3] > 0));
        let mut top_level = 0;
        for level in 0..rows {
            let base = level * 8;
            if base >= height {
                break;
            }
            // The band at the cell's middle, or the topmost where the stack
            // ends inside the cell; its top is drawn to the eighth.
            let middle = (base + 4).min(height - 1);
            let band = tops.iter().position(|end| middle < *end).unwrap_or(3);
            let filled = usize::from((height - base).min(8));
            let cell = &mut frame.buffer_mut()[(plot.x + column as u16, plot.bottom() - 1 - level)];
            if filled == 8 {
                cell.set_symbol(" ").set_bg(colors[band]);
            } else {
                cell.set_symbol(BLOCKS[filled])
                    .set_fg(colors[band])
                    .set_bg(PANEL);
            }
            top_level = level;
        }
        // A sample marked as part of a slowdown: its column's top in the
        // anomaly colour, as on every other chart.
        if point.tone == Tone::Unusual {
            frame.buffer_mut()[(plot.x + column as u16, plot.bottom() - 1 - top_level)]
                .set_symbol(" ")
                .set_bg(crate::theme::UNUSUAL);
        }
    }
}

/// One column of the panel's history: RAM by kind, what the GPU holds (its
/// own memory, or its part of RAM), and the tone its sample was marked in.
#[derive(Clone, Copy)]
pub(crate) struct Column {
    pub(crate) sizes: [u64; 5],
    pub(crate) gpu: Option<u64>,
    pub(crate) tone: Tone,
}

fn frame_label(frame: &mut Frame, area: Rect, value: String) {
    frame.render_widget(
        Paragraph::new(format!("{value:>8} ")).style(Style::default().fg(MUTED)),
        area,
    );
}
