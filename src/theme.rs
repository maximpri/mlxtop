// SPDX-License-Identifier: MIT
//! The shared terminal palette, semantic tones and borderless canvas primitives.
use crate::domain::Tone;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Shadow,
};
use ratatui::Frame;

/// Fresh mint-sage for healthy state, cached tokens and headroom.
pub(crate) const GREEN: Color = Color::Rgb(130, 224, 148);
/// Warnings and waiting: warm amber, so that yellow means impact alone.
pub(crate) const YELLOW: Color = Color::Rgb(245, 176, 86);
/// Critical, saturated and error markers: coral red.
pub(crate) const RED: Color = Color::Rgb(244, 114, 114);
/// Active work and live streams: calm aqua.
pub(crate) const CYAN: Color = Color::Rgb(106, 212, 224);
/// Computed work, bars and GPU memory: clean sky blue.
pub(crate) const BLUE: Color = Color::Rgb(116, 178, 255);
/// Reserved for impact: no grade or series uses it. A clear yellow; the
/// warning grade is amber beside it.
pub(crate) const UNUSUAL: Color = Color::Rgb(250, 224, 96);
pub(crate) const MUTED: Color = Color::Rgb(138, 146, 158);
pub(crate) const DIM: Color = Color::Rgb(72, 78, 90);
/// Flat true-black canvas: panels share the background and separate with whitespace.
pub(crate) const PANEL: Color = Color::Rgb(0, 0, 0);
/// Subtle near-black surface for selected rows and floating overlays.
pub(crate) const PANEL_RAISED: Color = Color::Rgb(18, 20, 26);
pub(crate) const EDGE: Color = Color::Rgb(42, 46, 54);
/// The subtle highlight behind a selected row in Processes or Settings.
pub(crate) const SELECTED_ROW: Color = Color::Rgb(24, 28, 36);

impl Tone {
    pub(crate) fn color(self) -> Color {
        match self {
            Self::Green => GREEN,
            Self::Yellow => YELLOW,
            Self::Red => RED,
            Self::Cyan => CYAN,
            Self::Blue => BLUE,
            Self::Muted => MUTED,
            Self::Unusual => UNUSUAL,
        }
    }
}

pub(crate) fn tone_badge(tone: Tone, label: &str) -> Span<'static> {
    Span::styled(
        format!(" {label} "),
        Style::default()
            .fg(Color::Black)
            .bg(tone.color())
            .add_modifier(Modifier::BOLD),
    )
}

pub(crate) fn card_block<'a>(title: Line<'a>, tone: Tone) -> Block<'a> {
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(DIM))
        .style(Style::default().bg(PANEL_RAISED).fg(tone.color()))
}

/// Renders a consistent vertical right-edge scrollbar whenever `total > viewport`.
pub(crate) fn render_scrollbar(
    frame: &mut Frame,
    area: Rect,
    total: usize,
    viewport: usize,
    position: usize,
) {
    if total <= viewport || area.is_empty() {
        return;
    }
    let mut state = ScrollbarState::new(total)
        .viewport_content_length(viewport)
        .position(position.min(total.saturating_sub(1)));
    frame.render_stateful_widget(
        Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .thumb_symbol("┃")
            .thumb_style(Style::default().fg(CYAN))
            .track_style(Style::default().fg(DIM)),
        area,
        &mut state,
    );
}

/// A thin rounded frame for full-bleed overlays (like Diagnostics) that sit
/// directly above the bottom key bar and should not cast a shadow onto it.
pub(crate) fn overlay_block<'a>(title: Line<'a>, border: Color) -> Block<'a> {
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(PANEL_RAISED))
}

/// A thin rounded frame with a subtle drop shadow for floating modals and
/// overlays so they lift cleanly above the live canvas underneath.
pub(crate) fn modal_block<'a>(title: Line<'a>, border: Color) -> Block<'a> {
    overlay_block(title, border)
        .shadow(Shadow::light_shade().style(Style::default().fg(EDGE).bg(PANEL)))
}

/// The body of an area beneath its line: one quiet dark veil for every chart.
pub(crate) const AREA_FILL: Color = Color::Rgb(20, 24, 30);

pub(crate) fn llm_status_tone(status: &str) -> Tone {
    match status.to_ascii_lowercase().as_str() {
        "ready" | "idle" => Tone::Green,
        "waiting" | "busy" | "generating" => Tone::Cyan,
        "stale" => Tone::Yellow,
        "last result" | "offline" => Tone::Muted,
        "error" => Tone::Red,
        _ => Tone::Cyan,
    }
}

/// Bold white heading span for a canvas panel. On local modern terminals
/// (`TerminalTier::Enhanced`), prefixes a crisp single-cell geometric glyph.
pub(crate) fn heading_span(title: impl Into<String>) -> Span<'static> {
    let title = title.into();
    let label = match crate::terminal_caps::panel_icon(&title) {
        Some(icon) => format!("{icon} {title}"),
        None => title,
    };
    Span::styled(
        label,
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    )
}

/// A horizontal meter with filled blocks in `color` and a stippled `░` empty
/// track in `DIM`, matching the borderless canvas share bars.
pub(crate) fn stipple_meter(percent: f64, width: usize, color: Color) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let eighths = ((percent.clamp(0.0, 100.0) / 100.0) * (width * 8) as f64).round() as usize;
    let full = eighths / 8;
    let remainder = eighths % 8;
    let mut filled = "█".repeat(full);
    if full < width && remainder > 0 {
        const PARTIALS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
        filled.push(PARTIALS[remainder]);
    }
    let filled_cells = full + usize::from(full < width && remainder > 0);
    let empty = width.saturating_sub(filled_cells);
    let mut spans = Vec::new();
    if !filled.is_empty() {
        spans.push(Span::styled(filled, Style::default().fg(color)));
    }
    if empty > 0 {
        spans.push(Span::styled("░".repeat(empty), Style::default().fg(DIM)));
    }
    spans
}

/// Whether a borderless panel at `area` keeps its bottom row (`area.bottom() - 1`)
/// blank as a vertical gutter separating it from the panel below.
/// Whether a panel has enough vertical and horizontal room to draw thin
/// rounded borders (`╭─╮│╰─╯`). Panels shorter than 5 rows skip full borders
/// to preserve scarce plot/indicator rows.
pub(crate) fn has_panel_border(area: Rect) -> bool {
    area.height >= 5 && area.width >= 8
}

/// The row where a panel's footer caption sits, when it has room.
pub(crate) fn panel_footer_row(area: Rect, _frame_bottom: u16) -> Option<u16> {
    (area.height >= 3).then(|| area.bottom() - 1)
}

/// Recolors the border strokes (`╭─╮│╰─╯`) of a bordered panel in `color`,
/// leaving any title, reading or footer text embedded in the top/bottom edge
/// untouched.
pub(crate) fn tint_panel_border(frame: &mut Frame, area: Rect, color: Color) {
    if !has_panel_border(area) {
        return;
    }
    let buffer = frame.buffer_mut();
    let is_edge = |sym: &str| matches!(sym, "╭" | "╮" | "╰" | "╯" | "─" | "│");
    for x in area.x..area.right() {
        for y in [area.y, area.bottom() - 1] {
            let cell = &mut buffer[(x, y)];
            if is_edge(cell.symbol()) {
                cell.set_fg(color);
            }
        }
    }
    for y in (area.y + 1)..(area.bottom() - 1) {
        for x in [area.x, area.right() - 1] {
            let cell = &mut buffer[(x, y)];
            if is_edge(cell.symbol()) {
                cell.set_fg(color);
            }
        }
    }
}

/// Draws a rounded bordered panel (`╭─╮│╰─╯`) into any `area` with
/// `height >= 3 && width >= 8`, embedding `title` and optional `reading` in
/// the top edge and optional `footer` in the bottom edge.
pub(crate) fn draw_bordered_panel(
    frame: &mut Frame,
    area: Rect,
    title: Line<'_>,
    reading: Option<Line<'_>>,
    footer: Option<Line<'_>>,
) -> Rect {
    let reading = reading.filter(|line| line.width() > 0);
    let footer = footer.filter(|line| line.width() > 0);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(EDGE))
        .style(Style::default().bg(PANEL));
    frame.render_widget(block, area);

    let edge_x = area.x + 1;
    let edge_w = area.width - 2;
    fn pad_line(line: Line<'_>, max_w: u16) -> Line<'_> {
        if line.width() + 2 > usize::from(max_w) {
            return line;
        }
        let starts_space = line
            .spans
            .first()
            .is_some_and(|s| s.content.starts_with(' '));
        let ends_space = line.spans.last().is_some_and(|s| s.content.ends_with(' '));
        let mut spans = Vec::with_capacity(line.spans.len() + 2);
        if !starts_space {
            spans.push(Span::styled(" ", Style::default().bg(PANEL)));
        }
        spans.extend(line.spans);
        if !ends_space {
            spans.push(Span::styled(" ", Style::default().bg(PANEL)));
        }
        Line::from(spans)
    }
    let left_line = pad_line(title, edge_w);
    if let Some(reading) = reading {
        let right_line = pad_line(reading, edge_w);
        let left_w = (left_line.width() as u16).min(edge_w);
        let right_w = (right_line.width() as u16).min(edge_w);
        let (keep_left, right_x, right_room) = if left_w + 1 + right_w <= edge_w {
            (left_w, edge_x + edge_w - right_w, right_w)
        } else {
            let keep = left_w.min(edge_w.saturating_sub(1));
            let room = edge_w.saturating_sub(keep + 1);
            (keep, edge_x + keep + 1, room)
        };
        if keep_left > 0 {
            frame.render_widget(
                Paragraph::new(left_line).style(Style::default().bg(PANEL)),
                Rect::new(edge_x, area.y, keep_left, 1),
            );
        }
        if right_room > 0 {
            frame.render_widget(
                Paragraph::new(right_line).style(Style::default().bg(PANEL)),
                Rect::new(right_x, area.y, right_room, 1),
            );
        }
    } else {
        let left_w = (left_line.width() as u16).min(edge_w);
        if left_w > 0 {
            frame.render_widget(
                Paragraph::new(left_line).style(Style::default().bg(PANEL)),
                Rect::new(edge_x, area.y, left_w, 1),
            );
        }
    }

    if let Some(footer) = footer {
        let foot_line = pad_line(footer, edge_w);
        let foot_w = (foot_line.width() as u16).min(edge_w);
        if foot_w > 0 {
            frame.render_widget(
                Paragraph::new(foot_line).style(Style::default().bg(PANEL)),
                Rect::new(edge_x, area.bottom() - 1, foot_w, 1),
            );
        }
    }

    Rect::new(area.x + 1, area.y + 1, area.width - 2, area.height - 2)
}

/// Draws a panel into `area` and returns its inner body rect.
///
/// - When `area` has room (`height >= 5 && width >= 8`), renders thin rounded
///   borders (`╭─╮│╰─╯`) in subtle `EDGE` on the true-black canvas, placing
///   `title` and optional `reading` cleanly in the top border and optional
///   `footer` in the bottom border so zero extra body rows are lost to chrome.
/// - When space is tight (`height <= 4`), skips box borders to save screen
///   space and preserve plot/indicator height.
pub(crate) fn draw_canvas_panel(
    frame: &mut Frame,
    area: Rect,
    title: Line<'_>,
    reading: Option<Line<'_>>,
    footer: Option<Line<'_>>,
) -> Rect {
    if area.is_empty() {
        return Rect::default();
    }
    if area.width < 3 {
        frame.render_widget(Block::default().style(Style::default().bg(PANEL)), area);
        return Rect::default();
    }

    if has_panel_border(area) {
        return draw_bordered_panel(frame, area, title, reading, footer);
    }

    let reading = reading.filter(|line| line.width() > 0);
    let footer = footer.filter(|line| line.width() > 0);

    // Compact space-saving mode (`height <= 4`): skip box borders to preserve rows.
    frame.render_widget(Block::default().style(Style::default().bg(PANEL)), area);
    let content_x = area.x + 1;
    let content_w = area.width - 2;
    if let Some(reading) = reading {
        let title_w = (title.width() as u16).min(content_w);
        let right_w = (reading.width() as u16).min(content_w);
        let (left_w, right_x, right_room) = if title_w + 1 + right_w <= content_w {
            (title_w, content_x + content_w - right_w, right_w)
        } else {
            let keep = title_w.min(content_w.saturating_sub(1));
            let room = content_w.saturating_sub(keep + 1);
            (keep, content_x + keep + 1, room)
        };
        if left_w > 0 {
            frame.render_widget(
                Paragraph::new(title),
                Rect::new(content_x, area.y, left_w, 1),
            );
        }
        if right_room > 0 {
            frame.render_widget(
                Paragraph::new(reading),
                Rect::new(right_x, area.y, right_room, 1),
            );
        }
    } else {
        frame.render_widget(
            Paragraph::new(title),
            Rect::new(content_x, area.y, content_w, 1),
        );
    }

    if area.height < 2 {
        return Rect::default();
    }
    let has_footer = footer.is_some() && area.height >= 3;
    if let (Some(footer), true) = (footer, has_footer) {
        frame.render_widget(
            Paragraph::new(footer),
            Rect::new(content_x, area.bottom() - 1, content_w, 1),
        );
    }
    let body_height = area.height.saturating_sub(1 + u16::from(has_footer));
    if body_height == 0 {
        return Rect::default();
    }
    Rect::new(content_x, area.y + 1, content_w, body_height)
}

pub(crate) fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

/// A centred rectangle sized to `width` × `height`, clamped to `area`.
pub(crate) fn centered_box(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// The window's own background behind every panel: pure black.
pub(crate) const BACKGROUND: Color = Color::Rgb(0, 0, 0);

/// A colour scheme, chosen in Settings (`theme` in the config). Every view
/// draws in the dark palette above; a frame is then recoloured cell by cell,
/// so a theme never needs a view of its own and no colour is forgotten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Theme {
    #[default]
    Dark,
    Light,
    /// Pure black canvas, brighter muted text and fuller primaries.
    Contrast,
    /// Okabe–Ito hues: no grade relies on telling red from green.
    Colorblind,
    /// The terminal's own background and text colour; its red, yellow and
    /// green for grades and its colours for bars. Nothing assumes the
    /// background is dark: information is the terminal's text colour, and
    /// secondary text is dimmed rather than grey.
    Terminal,
}

impl Theme {
    /// The Settings choices: `auto`, then every theme.
    pub(crate) const CHOICES: [&'static str; 6] = [
        "auto",
        "dark",
        "light",
        "contrast",
        "colorblind",
        "terminal",
    ];

    /// The theme a configured name selects. `auto`, no name or a name mlxtop
    /// does not know follow the terminal: light on a light background.
    pub(crate) fn chosen(name: Option<&str>, light_background: bool) -> Self {
        name.and_then(Self::parse).unwrap_or(if light_background {
            Self::Light
        } else {
            Self::Dark
        })
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "dark" => Self::Dark,
            "light" => Self::Light,
            "contrast" | "high-contrast" => Self::Contrast,
            "colorblind" | "colourblind" => Self::Colorblind,
            "terminal" | "ansi" => Self::Terminal,
            _ => return None,
        })
    }

    /// Recolours a drawn frame from the dark palette into this theme.
    pub(crate) fn apply(self, buffer: &mut ratatui::buffer::Buffer) {
        match self {
            Self::Dark => {}
            Self::Terminal => buffer.content.iter_mut().for_each(terminal_cell),
            _ => {
                for cell in buffer.content.iter_mut() {
                    cell.fg = self.color(cell.fg, false);
                    cell.bg = self.color(cell.bg, true);
                }
            }
        }
    }

    /// `color` from the dark palette in this theme; `background` for a
    /// cell's background, which the terminal theme leaves to the terminal.
    pub(crate) fn color(self, color: Color, background: bool) -> Color {
        let table: &[(Color, Color)] = match self {
            Self::Dark => return color,
            Self::Light => &LIGHT,
            Self::Contrast => &CONTRAST,
            Self::Colorblind => &COLORBLIND,
            Self::Terminal => &TERMINAL,
        };
        if let Some((_, to)) = table.iter().find(|(from, _)| *from == color) {
            return if self == Self::Terminal && background && dark(color) {
                Color::Reset
            } else {
                *to
            };
        }
        match (self, color) {
            // A colour mixed at run time, such as a dimmed band.
            (Self::Light, Color::Rgb(r, g, b)) => inverted_lightness(r, g, b),
            (Self::Terminal, Color::Rgb(..)) if background && dark(color) => Color::Reset,
            (Self::Terminal, Color::Rgb(r, g, b)) => nearest_ansi(r, g, b),
            _ => color,
        }
    }
}

pub(crate) const GPU_OTHER: Color = Color::Rgb(170, 198, 255);
pub(crate) const OTHER_WIRED: Color = Color::Rgb(78, 108, 184);
pub(crate) const COMPRESSED: Color = Color::Rgb(128, 138, 152);
pub(crate) const CACHED: Color = Color::Rgb(84, 94, 110);

const LIGHT: [(Color, Color); 19] = [
    (BACKGROUND, Color::Rgb(255, 255, 255)),
    (PANEL_RAISED, Color::Rgb(242, 244, 248)),
    (EDGE, Color::Rgb(210, 216, 226)),
    (AREA_FILL, Color::Rgb(230, 236, 244)),
    (DIM, Color::Rgb(165, 174, 188)),
    (MUTED, Color::Rgb(92, 102, 118)),
    (Color::White, Color::Rgb(18, 22, 30)),
    (Color::Black, Color::Rgb(255, 255, 255)),
    (GREEN, Color::Rgb(22, 140, 80)),
    (YELLOW, Color::Rgb(200, 96, 12)),
    (RED, Color::Rgb(202, 42, 42)),
    (CYAN, Color::Rgb(0, 126, 158)),
    (BLUE, Color::Rgb(46, 94, 208)),
    (UNUSUAL, Color::Rgb(156, 124, 0)),
    (GPU_OTHER, Color::Rgb(116, 150, 238)),
    (OTHER_WIRED, Color::Rgb(42, 64, 150)),
    (COMPRESSED, Color::Rgb(146, 156, 170)),
    (CACHED, Color::Rgb(186, 194, 206)),
    (SELECTED_ROW, Color::Rgb(224, 232, 244)),
];

const CONTRAST: [(Color, Color); 12] = [
    (PANEL_RAISED, Color::Rgb(20, 20, 20)),
    (EDGE, Color::Rgb(140, 140, 140)),
    (AREA_FILL, Color::Rgb(40, 40, 40)),
    (DIM, Color::Rgb(165, 165, 165)),
    (MUTED, Color::Rgb(220, 220, 220)),
    (GREEN, Color::Rgb(0, 255, 120)),
    (YELLOW, Color::Rgb(255, 165, 0)),
    (RED, Color::Rgb(255, 70, 70)),
    (CYAN, Color::Rgb(0, 230, 255)),
    (BLUE, Color::Rgb(120, 170, 255)),
    (UNUSUAL, Color::Rgb(255, 255, 0)),
    (SELECTED_ROW, Color::Rgb(55, 55, 55)),
];

/// Okabe–Ito: healthy is bluish green, a warning orange, critical
/// vermillion, impact yellow; each also differs in lightness.
const COLORBLIND: [(Color, Color); 6] = [
    (GREEN, Color::Rgb(60, 200, 160)),
    (YELLOW, Color::Rgb(230, 159, 0)),
    (RED, Color::Rgb(240, 100, 30)),
    (CYAN, Color::Rgb(86, 180, 233)),
    (BLUE, Color::Rgb(120, 140, 245)),
    (UNUSUAL, Color::Rgb(240, 228, 66)),
];

const TERMINAL: [(Color, Color); 19] = [
    (BACKGROUND, Color::Reset),
    (PANEL_RAISED, Color::Reset),
    (AREA_FILL, Color::Reset),
    (EDGE, Color::DarkGray),
    (DIM, Color::DarkGray),
    (MUTED, Color::Gray),
    (Color::White, Color::Reset),
    (Color::Black, Color::Black),
    (GREEN, Color::Green),
    (YELLOW, Color::Yellow),
    (RED, Color::Red),
    (CYAN, Color::Cyan),
    (BLUE, Color::Blue),
    (UNUSUAL, Color::LightYellow),
    (GPU_OTHER, Color::LightBlue),
    (OTHER_WIRED, Color::Blue),
    (COMPRESSED, Color::Gray),
    (CACHED, Color::DarkGray),
    (SELECTED_ROW, Color::DarkGray),
];

/// One cell in the terminal theme. Text takes the terminal's own colour
/// unless it is a grade, so it reads on whatever background the terminal
/// has; a filled block keeps a colour, which shows on any background.
fn terminal_cell(cell: &mut ratatui::buffer::Cell) {
    use ratatui::style::Modifier;
    cell.bg = Theme::Terminal.color(cell.bg, true);
    let (fg, dimmed) = match cell.fg {
        GREEN => (Color::Green, false),
        YELLOW => (Color::Yellow, false),
        RED => (Color::Red, false),
        // The terminal has no orange to set a warning apart from yellow:
        // impact takes magenta here.
        UNUSUAL => (Color::LightMagenta, false),
        // Badge text on a coloured block.
        Color::Black => (Color::Black, false),
        MUTED | DIM | EDGE | COMPRESSED | CACHED => (Color::Reset, true),
        // A bar's partial block keeps its colour, as a filled cell does.
        other if is_block(cell.symbol()) => (Theme::Terminal.color(other, false), false),
        _ => (Color::Reset, false),
    };
    cell.fg = fg;
    if dimmed {
        cell.modifier.insert(Modifier::DIM);
    }
}

/// Whether a cell holds a bar's block rather than text.
fn is_block(symbol: &str) -> bool {
    symbol.chars().all(|c| {
        matches!(
            c,
            '▁'..='█' | '▔' | '░' | '▒' | '▓' | '━' | '┃' | '┏' | '┓' | '┗' | '┛' | '─'
        )
    }) && !symbol.is_empty()
}

/// Whether a colour is dark enough to be a background in the dark palette.
fn dark(color: Color) -> bool {
    match color {
        Color::Rgb(r, g, b) => u32::from(r) + u32::from(g) + u32::from(b) < 3 * 60,
        _ => false,
    }
}

/// The same hue with its lightness turned over, for a light background.
fn inverted_lightness(r: u8, g: u8, b: u8) -> Color {
    let [r, g, b] = [r, g, b].map(|c| f64::from(c) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let lightness = (max + min) / 2.0;
    let target = (1.0 - lightness).clamp(0.12, 0.97);
    // Scale the channels about their middle to move lightness, keeping hue.
    let shift = target - lightness;
    let channel = |c: f64| ((c + shift).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::Rgb(channel(r), channel(g), channel(b))
}

/// The closest of the terminal's sixteen colours, by their usual values.
fn nearest_ansi(r: u8, g: u8, b: u8) -> Color {
    const ANSI: [(Color, [i32; 3]); 14] = [
        (Color::Red, [205, 49, 49]),
        (Color::Green, [13, 188, 121]),
        (Color::Yellow, [229, 229, 16]),
        (Color::Blue, [36, 114, 200]),
        (Color::Magenta, [188, 63, 188]),
        (Color::Cyan, [17, 168, 205]),
        (Color::Gray, [204, 204, 204]),
        (Color::DarkGray, [102, 102, 102]),
        (Color::LightRed, [241, 76, 76]),
        (Color::LightGreen, [35, 209, 139]),
        (Color::LightYellow, [245, 245, 67]),
        (Color::LightBlue, [59, 142, 234]),
        (Color::LightCyan, [41, 184, 219]),
        (Color::White, [229, 229, 229]),
    ];
    let [r, g, b] = [r, g, b].map(i32::from);
    ANSI.iter()
        .min_by_key(|(_, [ar, ag, ab])| (r - ar).pow(2) + (g - ag).pow(2) + (b - ab).pow(2))
        .map_or(Color::Reset, |(color, _)| *color)
}
