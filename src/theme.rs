// SPDX-License-Identifier: MIT
//! The shared terminal palette, semantic tones and panel primitives.
use crate::domain::Tone;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders};
pub(crate) const GREEN: Color = Color::Rgb(88, 211, 147);
/// Warnings: orange, so that yellow means impact alone.
pub(crate) const YELLOW: Color = Color::Rgb(251, 146, 60);
pub(crate) const RED: Color = Color::Rgb(248, 113, 113);
pub(crate) const CYAN: Color = Color::Rgb(90, 202, 225);
pub(crate) const BLUE: Color = Color::Rgb(120, 153, 255);
/// Reserved for impact: no grade or series uses it. A clear yellow; the
/// warning grade is orange beside it.
pub(crate) const UNUSUAL: Color = Color::Rgb(250, 230, 70);
pub(crate) const MUTED: Color = Color::Rgb(139, 151, 168);
pub(crate) const DIM: Color = Color::Rgb(78, 90, 108);
pub(crate) const PANEL: Color = Color::Rgb(18, 24, 34);
pub(crate) const PANEL_RAISED: Color = Color::Rgb(24, 32, 46);
pub(crate) const EDGE: Color = Color::Rgb(54, 68, 88);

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
        .border_style(Style::default().fg(EDGE))
        .style(Style::default().bg(PANEL_RAISED).fg(tone.color()))
}

/// The body of an area beneath its line: one quiet slate for every chart.
/// The line carries the level and its grade; a graded fill would only repeat
/// it, and stripe wherever the grade changes from one sample to the next.
pub(crate) const AREA_FILL: Color = Color::Rgb(33, 42, 56);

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

pub(crate) fn panel(title: &str, tone: Tone) -> Block<'static> {
    Block::default()
        .title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(tone.color())
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(DIM))
        .style(Style::default().bg(PANEL))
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

/// The window's own background behind every panel.
pub(crate) const BACKGROUND: Color = Color::Rgb(10, 14, 21);

/// A colour scheme, chosen in Settings (`theme` in the config). Every view
/// draws in the dark palette above; a frame is then recoloured cell by cell,
/// so a theme never needs a view of its own and no colour is forgotten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Theme {
    #[default]
    Dark,
    Light,
    /// Black panels, brighter text and fuller colours.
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

const GPU_OTHER: Color = Color::Rgb(170, 190, 255);
const OTHER_WIRED: Color = Color::Rgb(74, 96, 178);
const COMPRESSED: Color = Color::Rgb(128, 140, 158);
const CACHED: Color = Color::Rgb(84, 98, 120);
const SELECTED_ROW: Color = Color::Rgb(35, 48, 67);

const LIGHT: [(Color, Color); 20] = [
    (BACKGROUND, Color::Rgb(255, 255, 255)),
    (PANEL, Color::Rgb(250, 251, 252)),
    (PANEL_RAISED, Color::Rgb(241, 244, 248)),
    (EDGE, Color::Rgb(208, 215, 224)),
    (AREA_FILL, Color::Rgb(226, 232, 240)),
    (DIM, Color::Rgb(150, 160, 175)),
    (MUTED, Color::Rgb(88, 100, 118)),
    (Color::White, Color::Rgb(20, 24, 32)),
    (Color::Black, Color::Rgb(255, 255, 255)),
    (GREEN, Color::Rgb(22, 140, 80)),
    (YELLOW, Color::Rgb(205, 90, 10)),
    (RED, Color::Rgb(200, 40, 40)),
    (CYAN, Color::Rgb(0, 122, 160)),
    (BLUE, Color::Rgb(50, 90, 210)),
    (UNUSUAL, Color::Rgb(150, 120, 0)),
    (GPU_OTHER, Color::Rgb(120, 150, 240)),
    (OTHER_WIRED, Color::Rgb(40, 60, 150)),
    (COMPRESSED, Color::Rgb(150, 160, 175)),
    (CACHED, Color::Rgb(190, 198, 210)),
    (SELECTED_ROW, Color::Rgb(220, 228, 240)),
];

const CONTRAST: [(Color, Color); 14] = [
    (BACKGROUND, Color::Rgb(0, 0, 0)),
    (PANEL, Color::Rgb(0, 0, 0)),
    (PANEL_RAISED, Color::Rgb(0, 0, 0)),
    (EDGE, Color::Rgb(150, 150, 150)),
    (AREA_FILL, Color::Rgb(45, 45, 45)),
    (DIM, Color::Rgb(175, 175, 175)),
    (MUTED, Color::Rgb(220, 220, 220)),
    (GREEN, Color::Rgb(0, 255, 120)),
    (YELLOW, Color::Rgb(255, 150, 0)),
    (RED, Color::Rgb(255, 70, 70)),
    (CYAN, Color::Rgb(0, 230, 255)),
    (BLUE, Color::Rgb(120, 160, 255)),
    (UNUSUAL, Color::Rgb(255, 255, 0)),
    (SELECTED_ROW, Color::Rgb(60, 60, 60)),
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

const TERMINAL: [(Color, Color); 20] = [
    (BACKGROUND, Color::Reset),
    (PANEL, Color::Reset),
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
    symbol
        .chars()
        .all(|c| matches!(c, '▁'..='█' | '▔' | '━' | '┃' | '┏' | '┓' | '┗' | '┛' | '─'))
        && !symbol.is_empty()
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
