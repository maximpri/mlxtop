// SPDX-License-Identifier: MIT
//! Terminal lifecycle, restoration and the interactive event loop.
use crate::app::App;
use crate::logging::{diagnostics_log, log_field, panic_payload};
use crossterm::event::{DisableMouseCapture, EnableMouseCapture, Event};
use crossterm::terminal::{disable_raw_mode, LeaveAlternateScreen};
use crossterm::{event, execute};
use ratatui::backend::Backend;
use ratatui::Terminal;
use std::io::{stdout, Write};
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};
use std::{io, panic};
/// Set by a termination signal, or when the terminal goes away: the loop
/// then ends through the same path as `q`, so the terminal is restored.
static STOP: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicBool>> =
    std::sync::OnceLock::new();

pub(crate) fn stop_flag() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    STOP.get_or_init(Default::default).clone()
}

pub(crate) fn stop_requested() -> bool {
    STOP.get()
        .is_some_and(|stop| stop.load(std::sync::atomic::Ordering::SeqCst))
}

/// End the run on SIGTERM, SIGINT, SIGHUP and SIGQUIT the way `q` does.
pub(crate) fn stop_on_signals() {
    #[cfg(unix)]
    for signal in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGHUP,
        signal_hook::consts::SIGQUIT,
    ] {
        if let Err(error) = signal_hook::flag::register(signal, stop_flag()) {
            diagnostics_log(
                "WARN",
                "signal_register_failed",
                format!("signal={signal} error={}", log_field(&error.to_string())),
            );
        }
    }
}

/// Terminal polls started, and whether one is under way: what the
/// [watchdog](watch_for_a_lost_terminal) reads.
static POLLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static IN_POLL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Watchdog ticks one poll may span before the terminal counts as lost: three
/// seconds, for a poll that waits at most 100 ms.
pub(crate) const STUCK_TICKS: u32 = 12;
const WATCH_TICK: Duration = Duration::from_millis(250);

/// Whether the event loop is stuck in one terminal poll. crossterm 0.28 and
/// 0.29 read a terminal that has hung up (its SSH session or window gone)
/// in a loop that never returns: each read gives 0 bytes or EIO and is tried
/// again. The run then held a core at 100% for weeks, and SIGTERM or SIGHUP
/// only set a flag the stuck loop never read again. Counted in the
/// watchdog's own ticks, so a run stopped (Ctrl-Z) and resumed is not
/// taken for stuck; a loop blocked writing a frame (Ctrl-S) is not in a
/// poll, and is not either.
#[derive(Debug, Default)]
pub(crate) struct PollWatch {
    seen: Option<u64>,
    stuck: u32,
}

impl PollWatch {
    /// One tick: `in_poll` and the count of polls started. True once a
    /// single poll has lasted [`STUCK_TICKS`] ticks.
    pub(crate) fn tick(&mut self, in_poll: bool, polls: u64) -> bool {
        if in_poll && self.seen == Some(polls) {
            self.stuck += 1;
        } else {
            self.stuck = 0;
            self.seen = Some(polls);
        }
        self.stuck >= STUCK_TICKS
    }
}

/// Ends the run when its terminal is gone and the event loop is stuck
/// reading it (see [`PollWatch`]): the terminal is restored as far as it
/// still can be, and the process exits.
pub(crate) fn watch_for_a_lost_terminal() {
    let spawned = std::thread::Builder::new()
        .name("terminal-watchdog".into())
        .spawn(|| {
            let mut watch = PollWatch::default();
            loop {
                std::thread::sleep(WATCH_TICK);
                let in_poll = IN_POLL.load(std::sync::atomic::Ordering::SeqCst);
                let polls = POLLS.load(std::sync::atomic::Ordering::SeqCst);
                if watch.tick(in_poll, polls) {
                    diagnostics_log(
                        "WARN",
                        "terminal_lost",
                        format!(
                            "stuck_in_poll_ms={} stop_requested={}",
                            u128::from(STUCK_TICKS) * WATCH_TICK.as_millis(),
                            stop_requested()
                        ),
                    );
                    restore_terminal();
                    std::process::exit(0);
                }
            }
        });
    if let Err(error) = spawned {
        diagnostics_log(
            "WARN",
            "terminal_watchdog_failed",
            format!("error={}", log_field(&error.to_string())),
        );
    }
}

/// Gives the terminal back: cooked mode, the pointer, the cursor and the
/// main screen. Errors are ignored: the terminal may be gone.
fn restore_terminal() {
    let _ = disable_raw_mode();
    let mut out = stdout();
    let _ = execute!(out, event::DisableBracketedPaste);
    // A run that ends abruptly still gives the pointer back.
    if crate::overview_layout::POINTER_CHANGED.load(std::sync::atomic::Ordering::Relaxed) {
        let _ = out.write_all(crate::overview_layout::pointer_shape_request("default").as_bytes());
    }
    let _ = execute!(
        out,
        crossterm::cursor::Show,
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    crate::logging::set_tui_active(false);
}

pub(crate) struct TerminalGuard {
    pub(crate) active: bool,
}

impl TerminalGuard {
    pub(crate) fn new() -> Self {
        Self { active: true }
    }

    pub(crate) fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if self.active {
            restore_terminal();
            crate::logging::report_deferred_panic();
        }
    }
}

/// Send an OSC 22 pointer-shape request straight to the terminal, between
/// frames. A terminal that does not know it ignores it.
fn write_pointer_request(request: &str) {
    let mut out = stdout();
    let _ = out.write_all(request.as_bytes());
    let _ = out.flush();
}

/// Enable or disable terminal mouse capture between frames (`m` toggle).
/// Disabling mouse capture hands drag-selection and copy back to the terminal.
fn write_mouse_capture(enabled: bool) {
    let mut out = stdout();
    if enabled {
        let _ = execute!(out, EnableMouseCapture);
    } else {
        let _ = execute!(out, DisableMouseCapture);
    }
}

/// Wait up to `timeout` for one terminal event.
pub(crate) fn next_terminal_event(timeout: Duration) -> io::Result<Option<Event>> {
    POLLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    IN_POLL.store(true, std::sync::atomic::Ordering::SeqCst);
    let event = poll_terminal(timeout);
    IN_POLL.store(false, std::sync::atomic::Ordering::SeqCst);
    event
}

fn poll_terminal(timeout: Duration) -> io::Result<Option<Event>> {
    match event::poll(timeout) {
        Ok(false) => Ok(None),
        Ok(true) => event::read().map(Some).inspect_err(|error| {
            diagnostics_log(
                "ERROR",
                "input_read_error",
                format!("error={}", log_field(&error.to_string())),
            );
        }),
        Err(error) => {
            diagnostics_log(
                "ERROR",
                "input_poll_error",
                format!("error={}", log_field(&error.to_string())),
            );
            Err(error)
        }
    }
}

fn draw_frame<B: Backend>(
    terminal: &mut Terminal<B>,
    app: &mut App,
) -> Result<(), Box<dyn std::error::Error>>
where
    B::Error: 'static,
{
    let app_for_draw = &mut *app;
    let draw_result = panic::catch_unwind(AssertUnwindSafe(|| {
        terminal
            .draw(move |frame| app_for_draw.draw(frame))
            .map(|_| ())
    }));
    let terminal_size = || {
        terminal
            .size()
            .ok()
            .map(|size| format!("{}x{}", size.width, size.height))
            .unwrap_or_else(|| "unknown".into())
    };
    let draw_result = match draw_result {
        Ok(result) => result,
        Err(payload) => {
            diagnostics_log(
                "ERROR",
                "tui_draw_panic",
                format!(
                    "tab={} terminal={} status={} message={}",
                    app.tab,
                    terminal_size(),
                    log_field(&app.collector.current.llm_status),
                    log_field(&panic_payload(payload.as_ref()))
                ),
            );
            panic::resume_unwind(payload);
        }
    };
    if let Err(error) = draw_result {
        diagnostics_log(
            "ERROR",
            "terminal_draw_error",
            format!("error={}", log_field(&error.to_string())),
        );
        return Err(error.into());
    }
    Ok(())
}

pub(crate) fn run_app<B: Backend>(
    terminal: &mut Terminal<B>,
    app: &mut App,
    next_event: &mut dyn FnMut(Duration) -> io::Result<Option<Event>>,
) -> Result<(), Box<dyn std::error::Error>>
where
    B::Error: 'static,
{
    diagnostics_log("INFO", "tui_start", "interactive_session_started");
    let mut repaint = true;
    let mut animating = false;
    let mut last_draw = Instant::now();
    loop {
        let changed =
            panic::catch_unwind(AssertUnwindSafe(|| app.tick())).unwrap_or_else(|payload| {
                diagnostics_log(
                    "ERROR",
                    "tui_tick_panic",
                    format!(
                        "tab={} status={} message={}",
                        app.tab,
                        log_field(&app.collector.current.llm_status),
                        log_field(&panic_payload(payload.as_ref()))
                    ),
                );
                panic::resume_unwind(payload)
            });
        // Poll the keyboard at the same cadence as before. A timeout need
        // not rebuild the dashboard. Keep spinner frames and the first
        // frame after progress clears, and update age labels every second.
        let now = Instant::now();
        let spinner = !app.paused && app.sampler.progress.current(now).is_some();
        if repaint
            || changed
            || spinner
            || animating
            || now.duration_since(last_draw) >= Duration::from_secs(1)
        {
            draw_frame(terminal, app)?;
            last_draw = now;
        }
        animating = spinner;
        if app.quit || stop_requested() {
            break;
        }
        let event = next_event(Duration::from_millis(100))?;
        repaint = event.is_some();
        match event {
            Some(Event::Key(key)) => app.handle_key(key),
            Some(Event::Paste(text)) => app.handle_paste(&text),
            Some(Event::Mouse(mouse)) => app.handle_mouse(mouse),
            // A new size redraws every cell, so nothing of the old layout
            // stays behind.
            Some(Event::Resize(..)) => terminal.clear()?,
            Some(_) | None => {}
        }
        // Toggle terminal mouse capture when changed live (`m` or Settings).
        if let Some(enabled) = app.mouse_capture_update() {
            write_mouse_capture(enabled);
        }
        // The pointer's shape follows what it is over: a resize arrow on a
        // border, a hand on a chart. Asked only when it changes.
        if let Some(request) = app.pointer_update() {
            write_pointer_request(&request);
        }
    }
    diagnostics_log("INFO", "tui_stop", "interactive_session_stopped");
    Ok(())
}

#[cfg(test)]
#[path = "tests/terminal.rs"]
mod tests;
