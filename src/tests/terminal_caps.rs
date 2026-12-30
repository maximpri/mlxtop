// SPDX-License-Identifier: MIT
use super::*;
use std::collections::HashMap;

fn caps(pairs: &[(&str, &str)]) -> TerminalCaps {
    let map: HashMap<&str, &str> = pairs.iter().copied().collect();
    TerminalCaps::from_env(|key| map.get(key).map(|v| (*v).to_owned()))
}

#[test]
fn local_modern_terminals_enable_enhanced_visuals() {
    for (env, expected_name, proto) in [
        (
            vec![("GHOSTTY_RESOURCES_DIR", "/Applications/Ghostty.app")],
            "Ghostty",
            Some("Kitty"),
        ),
        (
            vec![("KITTY_WINDOW_ID", "1"), ("TERM", "xterm-kitty")],
            "Kitty",
            Some("Kitty"),
        ),
        (vec![("TERM_PROGRAM", "WezTerm")], "WezTerm", Some("Kitty")),
        (
            vec![("TERM_PROGRAM", "iTerm.app"), ("ITERM_SESSION_ID", "w0t0")],
            "iTerm2",
            Some("iTerm2"),
        ),
        (vec![("TERM_PROGRAM", "Alacritty")], "Alacritty", None),
        (vec![("TERM_PROGRAM", "WarpTerminal")], "Warp", None),
        (vec![("TERM_PROGRAM", "vscode")], "VS Code", None),
    ] {
        let detected = caps(&env);
        assert_eq!(detected.name, expected_name);
        assert_eq!(detected.graphics_protocol, proto);
        assert!(!detected.is_ssh);
        assert!(detected.enhanced(), "{detected:?}");
    }
}

#[test]
fn mac_terminal_and_ssh_sessions_default_to_standard_rendering() {
    let mac = caps(&[("TERM_PROGRAM", "Apple_Terminal")]);
    assert_eq!(mac.name, "Terminal.app");
    assert!(!mac.enhanced());
    assert_eq!(mac.summary(), "Terminal.app · local · standard");

    // Even a modern terminal defaults to standard over SSH unless opted in.
    let ssh_ghostty = caps(&[
        ("TERM_PROGRAM", "ghostty"),
        ("SSH_CONNECTION", "192.168.50.1 51234 192.168.50.132 22"),
    ]);
    assert!(ssh_ghostty.is_ssh);
    assert!(!ssh_ghostty.enhanced());
    assert_eq!(ssh_ghostty.summary(), "Ghostty · SSH · standard");

    // Explicit opt-in enables enhanced over SSH; NO_COLOR always disables it.
    let opted_in = caps(&[
        ("TERM_PROGRAM", "ghostty"),
        ("SSH_TTY", "/dev/ttys001"),
        ("MLXTOP_GRAPHICS", "enhanced"),
    ]);
    assert!(opted_in.enhanced());
    assert_eq!(
        opted_in.summary(),
        "Ghostty · SSH · enhanced (Kitty graphics)"
    );

    let no_color = caps(&[
        ("TERM_PROGRAM", "ghostty"),
        ("MLXTOP_GRAPHICS", "enhanced"),
        ("NO_COLOR", "1"),
    ]);
    assert!(!no_color.enhanced());
}

#[test]
fn gradient_bar_color_and_panel_icons_adapt_to_tier() {
    let standard = TerminalCaps::standard();
    let enhanced = caps(&[("TERM_PROGRAM", "ghostty")]);
    let base = Color::Rgb(100, 200, 150);
    assert_eq!(standard.gradient_bar_color(base, 3, 4), base);
    let top = enhanced.gradient_bar_color(base, 0, 4);
    let bottom = enhanced.gradient_bar_color(base, 3, 4);
    assert_eq!(top, base);
    assert_ne!(bottom, base);

    set_enhanced_active(false);
    assert_eq!(panel_icon("memory"), None);
    set_enhanced_active(true);
    assert_eq!(panel_icon("memory"), Some("◆"));
    assert_eq!(panel_icon("GPU"), Some("◇"));
    assert_eq!(panel_icon("recent journal"), Some("≣"));
    assert_eq!(panel_icon("unknown panel"), None);
    set_enhanced_active(false);
}
