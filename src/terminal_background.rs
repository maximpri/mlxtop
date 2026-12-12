// SPDX-License-Identifier: MIT
//! Whether the terminal's background is light, for the `auto` theme.
//!
//! Asked once at start, in raw mode and before crossterm reads any input:
//! the reply to the colour query (OSC 11) would otherwise reach crossterm
//! as key presses (its `1` switches views, its `r` asks to reset). The
//! query is followed by a device-attributes request (DA1), which every
//! terminal answers, so the wait ends as soon as the terminal has replied
//! to both, whether or not it knows OSC 11. Terminals that do not answer
//! the colour query fall back to `COLORFGBG`, then to dark.
//!
//! Mode 2031, the terminal telling a program when its theme changes, is
//! not enabled: crossterm 0.28 reads its reports (`CSI ? 997 ; n n`) as the
//! start of a sequence that ends only with a `u` or `c`, and would swallow
//! the keys typed after one.

use std::sync::OnceLock;

static LIGHT: OnceLock<bool> = OnceLock::new();

/// How long to wait for the terminal's answer: long enough for a terminal
/// over SSH, and spent only by a terminal that answers neither query.
#[cfg(unix)]
const WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The colour query, then the device attributes request.
#[cfg(unix)]
const QUERY: &[u8] = b"\x1b]11;?\x1b\\\x1b[c";

/// True when [`detect`] found a light background.
pub(crate) fn light() -> bool {
    LIGHT.get().copied().unwrap_or(false)
}

/// Asks the terminal once; later calls keep the first answer. Call in raw
/// mode, before the event loop reads input.
pub(crate) fn detect() {
    LIGHT.get_or_init(|| {
        let reply = ask();
        light_reply(&reply)
            .or_else(|| colorfgbg(&std::env::var("COLORFGBG").unwrap_or_default()))
            .unwrap_or(false)
    });
}

/// Whether the reply to [`QUERY`] says the background is light: its OSC 11
/// part, `ESC ] 11 ; rgb:RRRR/GGGG/BBBB` ended by BEL or ST, with one to four
/// hex digits a channel. `None` when the terminal sent no colour.
pub(crate) fn light_reply(reply: &[u8]) -> Option<bool> {
    let text = String::from_utf8_lossy(reply);
    let start = text.find("]11;rgb:")? + "]11;rgb:".len();
    let rest = &text[start..];
    let end = rest.find(['\x07', '\x1b']).unwrap_or(rest.len());
    let mut channels = rest[..end].split('/').map(channel);
    let (r, g, b) = (channels.next()??, channels.next()??, channels.next()??);
    if channels.next().is_some() {
        return None;
    }
    Some(0.2126 * r + 0.7152 * g + 0.0722 * b > 0.5)
}

/// One channel as a share of its full scale.
fn channel(hex: &str) -> Option<f64> {
    if hex.is_empty() || hex.len() > 4 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let full = (1_u32 << (4 * hex.len())) - 1;
    Some(f64::from(value) / f64::from(full))
}

/// `COLORFGBG`, as rxvt and Konsole set it: `fg;bg`, sometimes with a field
/// between. Background 7 or 15 is light, 0 to 6 and 8 dark.
pub(crate) fn colorfgbg(value: &str) -> Option<bool> {
    match value.rsplit(';').next()?.trim().parse::<u8>().ok()? {
        7 | 15 => Some(true),
        0..=6 | 8 => Some(false),
        _ => None,
    }
}

/// True once `reply` holds the answer to the device attributes request,
/// `ESC [ ? … c`, which comes after any answer to the colour query.
#[cfg(unix)]
pub(crate) fn answered(reply: &[u8]) -> bool {
    reply.windows(3).enumerate().any(|(at, window)| {
        window == b"\x1b[?"
            && reply[at + 3..]
                .iter()
                .find(|byte| !byte.is_ascii_digit() && **byte != b';')
                == Some(&b'c')
    })
}

#[cfg(unix)]
fn ask() -> Vec<u8> {
    use rustix::event::{poll, PollFd, PollFlags};
    use std::io::Write;
    use std::os::fd::AsFd;
    let mut reply = Vec::new();
    let mut out = std::io::stdout();
    if out.write_all(QUERY).and_then(|()| out.flush()).is_err() {
        return reply;
    }
    // Read the descriptor itself: std's buffered stdin would keep bytes that
    // crossterm, which reads the descriptor too, then never sees.
    let stdin = std::io::stdin();
    let input = stdin.as_fd();
    let deadline = std::time::Instant::now() + WAIT;
    let mut chunk = [0_u8; 256];
    while !answered(&reply) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let millis = left.as_millis().min(1000) as i32;
        let mut ready = [PollFd::from_borrowed_fd(input, PollFlags::IN)];
        if millis == 0 || !matches!(poll(&mut ready, millis), Ok(1..)) {
            break;
        }
        match rustix::io::read(input, &mut chunk) {
            Ok(read) if read > 0 => reply.extend_from_slice(&chunk[..read]),
            _ => break,
        }
    }
    reply
}

/// The Windows console has no colour query that crossterm leaves alone.
#[cfg(not(unix))]
fn ask() -> Vec<u8> {
    Vec::new()
}

#[cfg(test)]
#[path = "tests/terminal_background.rs"]
mod tests;
