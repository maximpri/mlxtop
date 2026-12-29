// SPDX-License-Identifier: MIT
//! Auto-detection of terminal capabilities for adaptive visuals.
//!
//! Local modern terminals (`Ghostty`, `Kitty`, `WezTerm`, `iTerm2`, `Alacritty`,
//! `Warp`, `VS Code`) receive enhanced visuals (true-color vertical bar
//! gradients and crisp single-cell geometric panel glyphs). Apple
//! `Terminal.app`, SSH sessions, and `NO_COLOR` environments stay on clean,
//! universal standard rendering unless explicitly opted in via
//! `MLXTOP_GRAPHICS=enhanced`.
use ratatui::style::Color;
use std::cell::Cell;

thread_local! {
    static ENHANCED_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

/// Sets whether enhanced terminal visuals are active for the current frame.
pub(crate) fn set_enhanced_active(active: bool) {
    ENHANCED_ACTIVE.with(|flag| flag.set(active));
}

/// Whether enhanced terminal visuals are active for the current frame.
pub(crate) fn enhanced_active() -> bool {
    ENHANCED_ACTIVE.with(Cell::get)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalTier {
    /// Clean universal rendering for Apple `Terminal.app`, SSH, and basic terminals.
    Standard,
    /// Enhanced true-color gradients and crisp single-cell geometric icons for
    /// local modern graphics-capable terminals.
    Enhanced,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalCaps {
    pub(crate) name: String,
    pub(crate) is_ssh: bool,
    pub(crate) graphics_protocol: Option<&'static str>,
    pub(crate) tier: TerminalTier,
}

impl Default for TerminalCaps {
    fn default() -> Self {
        Self::standard()
    }
}

impl TerminalCaps {
    /// Deterministic standard profile used as the default in tests.
    pub(crate) fn standard() -> Self {
        Self {
            name: "standard".into(),
            is_ssh: false,
            graphics_protocol: None,
            tier: TerminalTier::Standard,
        }
    }

    /// Auto-detects the current terminal's capabilities from environment
    /// variables without blocking stdin/stdout probes.
    pub(crate) fn detect() -> Self {
        Self::from_env(|key| std::env::var(key).ok())
    }

    pub(crate) fn from_env<F>(env: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let non_empty = |key: &str| env(key).filter(|v| !v.trim().is_empty());
        let is_ssh = non_empty("SSH_CONNECTION").is_some()
            || non_empty("SSH_CLIENT").is_some()
            || non_empty("SSH_TTY").is_some();
        let no_color = env("NO_COLOR").is_some();
        let term_program = non_empty("TERM_PROGRAM").unwrap_or_default();
        let term = non_empty("TERM").unwrap_or_default();

        let (name, graphics_protocol, graphics_capable) = if non_empty("GHOSTTY_RESOURCES_DIR")
            .is_some()
            || term_program.eq_ignore_ascii_case("ghostty")
            || term == "xterm-ghostty"
        {
            ("Ghostty".into(), Some("Kitty"), true)
        } else if non_empty("KITTY_WINDOW_ID").is_some() || term == "xterm-kitty" {
            ("Kitty".into(), Some("Kitty"), true)
        } else if non_empty("WEZTERM_EXECUTABLE").is_some()
            || term_program.eq_ignore_ascii_case("WezTerm")
        {
            ("WezTerm".into(), Some("Kitty"), true)
        } else if non_empty("ITERM_SESSION_ID").is_some()
            || term_program.eq_ignore_ascii_case("iTerm.app")
        {
            ("iTerm2".into(), Some("iTerm2"), true)
        } else if non_empty("ALACRITTY_WINDOW_ID").is_some()
            || term_program.eq_ignore_ascii_case("Alacritty")
            || term == "alacritty"
        {
            ("Alacritty".into(), None, true)
        } else if term_program.eq_ignore_ascii_case("WarpTerminal") {
            ("Warp".into(), None, true)
        } else if term_program.eq_ignore_ascii_case("vscode") {
            ("VS Code".into(), None, true)
        } else if term_program.eq_ignore_ascii_case("Apple_Terminal") {
            ("Terminal.app".into(), None, false)
        } else if !term_program.is_empty() {
            (term_program, None, false)
        } else if !term.is_empty() {
            (term, None, false)
        } else {
            ("unknown".into(), None, false)
        };

        let override_mode = non_empty("MLXTOP_GRAPHICS").map(|v| v.to_ascii_lowercase());
        let tier = if no_color {
            TerminalTier::Standard
        } else {
            match override_mode.as_deref() {
                Some("enhanced" | "rich" | "on" | "1") => TerminalTier::Enhanced,
                Some("standard" | "basic" | "off" | "0") => TerminalTier::Standard,
                _ => {
                    if !is_ssh && graphics_capable {
                        TerminalTier::Enhanced
                    } else {
                        TerminalTier::Standard
                    }
                }
            }
        };

        Self {
            name,
            is_ssh,
            graphics_protocol,
            tier,
        }
    }

    pub(crate) fn enhanced(&self) -> bool {
        self.tier == TerminalTier::Enhanced
    }

    /// Plain summary for Diagnostics (`d`).
    pub(crate) fn summary(&self) -> String {
        let locality = if self.is_ssh { "SSH" } else { "local" };
        match (self.tier, self.graphics_protocol) {
            (TerminalTier::Enhanced, Some(proto)) => {
                format!("{} · {locality} · enhanced ({proto} graphics)", self.name)
            }
            (TerminalTier::Enhanced, None) => {
                format!("{} · {locality} · enhanced", self.name)
            }
            (TerminalTier::Standard, _) => format!("{} · {locality} · standard", self.name),
        }
    }

    /// Smooth true-color vertical luminance gradient for filled bars in
    /// enhanced local terminals: deeper tone at baseline, vivid peak at top.
    pub(crate) fn gradient_bar_color(&self, base: Color, row: usize, height: usize) -> Color {
        if !self.enhanced() || height <= 1 {
            return base;
        }
        let Color::Rgb(r, g, b) = base else {
            return base;
        };
        let progress = 1.0 - (row as f32 / (height - 1) as f32).clamp(0.0, 1.0);
        let scale = 0.62 + 0.38 * progress;
        Color::Rgb(
            (f32::from(r) * scale).round().clamp(0.0, 255.0) as u8,
            (f32::from(g) * scale).round().clamp(0.0, 255.0) as u8,
            (f32::from(b) * scale).round().clamp(0.0, 255.0) as u8,
        )
    }
}

/// Crisp single-cell geometric icon for a known panel title when enhanced
/// visuals are active; `None` in standard mode or for unknown titles.
pub(crate) fn panel_icon(title: &str) -> Option<&'static str> {
    if !enhanced_active() {
        return None;
    }
    let trimmed = title.trim();
    match trimmed {
        "memory" => Some("◆"),
        "KV cache" => Some("◧"),
        "runtime disk" => Some("▤"),
        "paging" => Some("⇄"),
        "compression" => Some("≈"),
        "prompt load" => Some("◩"),
        "requests" => Some("◉"),
        "sessions" => Some("◉"),
        "queue" => Some("≡"),
        "generation" => Some("▸"),
        "prefill" => Some("▹"),
        "GPU" | "GPU load" | "GPU devices" => Some("◇"),
        "GPU power" => Some("◈"),
        // U+2630 is double-width in some terminals and shifts the next row.
        "recent journal" => Some("≣"),
        _ => None,
    }
}

#[cfg(test)]
#[path = "tests/terminal_caps.rs"]
mod tests;
