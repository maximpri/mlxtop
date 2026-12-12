// SPDX-License-Identifier: MIT
use super::*;
use crate::theme::Theme;

#[test]
fn a_terminal_reporting_a_white_background_is_light() {
    // kitty and Ghostty end with ST, xterm and others with BEL; then DA1.
    let white = b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c";
    assert_eq!(light_reply(white), Some(true));
    let paper = b"\x1b]11;rgb:fdfd/f6f6/e3e3\x07\x1b[?1;2c";
    assert_eq!(light_reply(paper), Some(true));
    // Two hex digits a channel.
    assert_eq!(light_reply(b"\x1b]11;rgb:f0/f0/f0\x07"), Some(true));
}

#[test]
fn a_dark_background_and_no_colour_are_not_light() {
    let dark = b"\x1b]11;rgb:0a0a/0e0e/1515\x1b\\\x1b[?62c";
    assert_eq!(light_reply(dark), Some(false));
    // A terminal that knows only DA1.
    assert_eq!(light_reply(b"\x1b[?1;2c"), None);
    assert_eq!(light_reply(b""), None);
    // Malformed channels.
    assert_eq!(light_reply(b"\x1b]11;rgb:ffff/ffff\x07"), None);
    assert_eq!(light_reply(b"\x1b]11;rgb:fffff/0/0\x07"), None);
    assert_eq!(light_reply(b"\x1b]11;rgb:zz/zz/zz\x07"), None);
    assert_eq!(light_reply(b"\x1b]11;rgb:ff/ff/ff/ff\x07"), None);
}

#[test]
fn colorfgbg_names_the_background_last() {
    assert_eq!(colorfgbg("0;15"), Some(true));
    assert_eq!(colorfgbg("0;default;7"), Some(true));
    assert_eq!(colorfgbg("15;0"), Some(false));
    assert_eq!(colorfgbg("7;8"), Some(false));
    assert_eq!(colorfgbg("15;default"), None);
    assert_eq!(colorfgbg(""), None);
    assert_eq!(colorfgbg("0;12"), None);
}

#[cfg(unix)]
#[test]
fn the_wait_ends_once_device_attributes_arrive() {
    assert!(!answered(b""));
    assert!(!answered(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\"));
    assert!(!answered(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22"));
    assert!(answered(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c"));
    assert!(answered(b"\x1b[?1;2c"));
    // Another reply that is not DA1 does not end the wait.
    assert!(!answered(b"\x1b[?997;1n"));
}

#[test]
fn auto_follows_the_background_and_a_named_theme_does_not() {
    assert_eq!(Theme::chosen(None, true), Theme::Light);
    assert_eq!(Theme::chosen(None, false), Theme::Dark);
    assert_eq!(Theme::chosen(Some("auto"), true), Theme::Light);
    assert_eq!(Theme::chosen(Some("sepia"), false), Theme::Dark);
    assert_eq!(Theme::chosen(Some("dark"), true), Theme::Dark);
    assert_eq!(Theme::chosen(Some("Contrast"), true), Theme::Contrast);
    // Only auto, or no theme, asks the terminal at start.
    let config = |theme: Option<&str>| crate::config::Config {
        theme: theme.map(str::to_string),
        ..Default::default()
    };
    assert!(crate::app::follows_terminal(&config(None)));
    assert!(crate::app::follows_terminal(&config(Some("auto"))));
    assert!(!crate::app::follows_terminal(&config(Some("light"))));
    // Settings offer auto first, then every theme by name.
    assert_eq!(Theme::CHOICES[0], "auto");
    assert_eq!(Theme::parse("auto"), None);
    assert!(Theme::CHOICES[1..]
        .iter()
        .all(|name| Theme::parse(name).is_some()));
}
