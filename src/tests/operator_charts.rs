use crate::test_support::*;
// SPDX-License-Identifier: MIT
use super::*;

fn live() -> Sample {
    Sample {
        llm_source: TelemetrySource::Live,
        llm_status: "idle".into(),
        llm_provider: "oMLX".into(),
        llm_observed_at: Some(SystemTime::now()),
        llm_active_requests: Some(0),
        llm_waiting_requests: Some(0),
        ..Sample::default()
    }
}

#[test]
fn queue_keeps_idle_zero_but_gaps_stale_and_reported_values() {
    let mut history = History::default();
    let mut sample = live();
    history.observe(&sample, 10);
    assert_eq!(history.points.back().unwrap().active, Some(0));
    sample.llm_status = "stale".into();
    history.observe(&sample, 10);
    assert_eq!(history.points.back().unwrap().active, None);
    sample.llm_status = "idle".into();
    sample.llm_source = TelemetrySource::Report;
    history.observe(&sample, 10);
    assert_eq!(history.points.back().unwrap().waiting, None);
    sample.llm_source = TelemetrySource::Live;
    sample.llm_waiting_requests = None;
    history.observe(&sample, 2);
    assert_eq!(history.points.len(), 2);
    assert_eq!(history.points.back().unwrap().waiting, None);
}

#[test]
fn latency_requires_explicit_measurement_and_deduplicates_requests() {
    let mut sample = live();
    sample.llm_requests.push(domain::RequestUsage {
        provider: "oMLX".into(),
        model: "test".into(),
        id: "one".into(),
        prompt: 100,
        cached: None,
        output: None,
        completed: true,
        observed_at: Some(SystemTime::now()),
        queued: false,
        prefilled: None,
        idle_for: None,
        ttft_ms: None,
        output_tps: None,
        tools: None,
    });
    let mut history = History::default();
    history.observe(&sample, 10);
    assert!(!history.has_latency());
    sample.llm_requests[0].ttft_ms = Some(0);
    history.observe(&sample, 10);
    history.observe(&sample, 10);
    assert!(history.has_latency());
    assert_eq!(history.timings.len(), 1);
    sample.llm_requests[0].model = "other".into();
    history.observe(&sample, 10);
    assert_eq!(history.timings.len(), 2);
}

#[test]
fn stepped_trace_uses_connected_corners_for_rises_and_falls() {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(3, 5)).unwrap();
    terminal
        .draw(|frame| {
            trace(
                frame,
                frame.area(),
                &[Some(0), Some(16), Some(0)],
                &[false; 3],
                16,
                CYAN,
                1,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(1, 4)].symbol(), "┛");
    assert_eq!(buffer[(1, 0)].symbol(), "┏");
    assert_eq!(buffer[(2, 0)].symbol(), "┓");
    assert_eq!(buffer[(2, 4)].symbol(), "┗");
}

#[test]
fn zero_queue_series_share_labeled_baseline_and_keep_border_intact() {
    let mut history = History::default();
    for _ in 0..40 {
        history.observe(&live(), 80);
    }
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(44, 10)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(40, 8)].symbol(), "═");
    assert_eq!(buffer[(40, 8)].fg, Color::White);
    assert_eq!(buffer[(1, 8)].symbol(), "0");
    assert!((2..8).all(|y| buffer[(40, y)].symbol() == " "));
    assert_eq!(buffer[(1, 9)].symbol(), "━");
}

#[test]
fn unequal_queue_counts_use_one_scale_and_missing_series_is_not_overlap() {
    let mut history = History::default();
    let mut sample = live();
    sample.llm_active_requests = Some(8);
    for _ in 0..40 {
        history.observe(&sample, 80);
    }
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(44, 10)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(40, 3)].fg, CYAN);
    assert_eq!(
        buffer[(40, 8)].fg,
        MUTED,
        "an empty wait queue is not a warning"
    );
    history = History::default();
    sample.llm_active_requests = None;
    for _ in 0..40 {
        history.observe(&sample, 80);
    }
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            )
        })
        .unwrap();
    assert_eq!(terminal.backend().buffer()[(40, 8)].symbol(), "━");
    assert_eq!(terminal.backend().buffer()[(40, 8)].fg, MUTED);
}

#[test]
fn queue_large_ticks_fit_their_gutter_without_truncating_or_covering_the_trace() {
    for value in [2_000, 20_000, u64::MAX] {
        let mut history = History::default();
        let mut sample = live();
        sample.llm_active_requests = Some(value);
        for _ in 0..44 {
            history.observe(&sample, 80);
        }
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(44, 10)).unwrap();
        terminal
            .draw(|frame| {
                queue(
                    frame,
                    frame.area(),
                    &history,
                    Duration::from_secs(1),
                    1,
                    None,
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let (gutter, ceiling, _) = queue_axis(&history, 42, 1, None);
        let label = queue_tick(ceiling);
        let rendered: String = (1..=gutter).map(|x| buffer[(x, 2)].symbol()).collect();
        assert_eq!(rendered.trim_end(), label);
        assert!(
            gutter as usize > label.len(),
            "leave a gap before the trace"
        );
        assert!((2..8).any(|y| buffer[(42, y)].fg == CYAN));
        assert_eq!(buffer[(42, 8)].fg, MUTED);
    }
}

#[test]
fn queue_range_and_time_window_use_the_actual_graph_width_after_reserving_ticks() {
    for (zoom, recent) in [(1, 24), (2, 12)] {
        let mut history = History::default();
        let mut sample = live();
        sample.llm_active_requests = Some(10_000);
        history.observe(&sample, 80);
        sample.llm_active_requests = Some(1);
        for _ in 0..recent {
            history.observe(&sample, 80);
        }
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(30, 10)).unwrap();
        terminal
            .draw(|frame| {
                queue(
                    frame,
                    frame.area(),
                    &history,
                    Duration::from_secs(1),
                    zoom,
                    None,
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let (gutter, ceiling, visible) = queue_axis(&history, 28, zoom, None);
        assert_eq!(visible, (28 - gutter).div_ceil(zoom) as usize);
        assert_eq!(ceiling, 2, "off-screen spike must not flatten the trace");
        let subtitle: String = (1..29).map(|x| buffer[(x, 1)].symbol()).collect();
        // Expanded, the queue names its window; the axis ticks give the range.
        assert!(subtitle.contains(&format!("{visible}s")), "{subtitle}");
        assert!(!subtitle.contains("auto"), "{subtitle}");
        assert_eq!(buffer[(28, 5)].fg, CYAN);
    }
}

/// A live sample from `provider` with these running requests: id, tokens out, own speed.
fn running(provider: &str, waiting: u64, requests: &[(&str, u64, Option<f64>)]) -> Sample {
    let mut sample = live();
    sample.llm_provider = provider.into();
    sample.llm_active_requests = Some(requests.len() as u64);
    sample.llm_waiting_requests = Some(waiting);
    sample.llm_requests = requests
        .iter()
        .map(|(id, out, tps)| domain::RequestUsage {
            provider: provider.into(),
            model: "test".into(),
            id: (*id).into(),
            prompt: 20,
            cached: None,
            output: Some(*out),
            output_tps: *tps,
            completed: false,
            queued: false,
            prefilled: None,
            idle_for: None,
            ttft_ms: None,
            observed_at: Some(SystemTime::now()),
            tools: None,
        })
        .collect();
    sample
}

/// The queue panel as text, on Overview (`Some` window) or enlarged (`None`).
fn queue_text(history: &History, height: u16, window: Option<usize>) -> String {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(44, height)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                history,
                Duration::from_secs(1),
                1,
                window,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..44).map(|x| buffer[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Names each request as the request history would: its order of arrival.
fn number_requests(history: &mut History) {
    let mut seen: Vec<String> = Vec::new();
    for point in &history.points {
        for request in &point.requests {
            if !seen.contains(&request.id) {
                seen.push(request.id.clone());
            }
        }
    }
    let name = |id: &str| format!("#{}", seen.iter().position(|s| s == id).unwrap() + 1);
    for point in &mut history.points {
        for request in &mut point.requests {
            request.name = name(&request.id);
        }
    }
    for request in &mut history.running {
        request.name = name(&request.id);
    }
}

/// The queue's phases; the test prelude has the slowdown's `Phase`.
type QPhase = crate::operator_history::Phase;

/// A live sample with these requests: id, prompt size, what it is doing.
fn doing(requests: &[(&str, u64, QPhase)]) -> Sample {
    let mut sample = live();
    sample.llm_active_requests =
        Some(requests.iter().filter(|r| r.2 != QPhase::Queued).count() as u64);
    sample.llm_waiting_requests =
        Some(requests.iter().filter(|r| r.2 == QPhase::Queued).count() as u64);
    sample.llm_requests = requests
        .iter()
        .map(|(id, prompt, phase)| domain::RequestUsage {
            provider: "oMLX".into(),
            model: "test".into(),
            id: (*id).into(),
            prompt: *prompt,
            cached: None,
            output: Some(10),
            output_tps: None,
            completed: false,
            queued: *phase == QPhase::Queued,
            prefilled: match phase {
                QPhase::Prefill(done) => Some(*done),
                _ => None,
            },
            idle_for: None,
            ttft_ms: None,
            observed_at: Some(SystemTime::now()),
            tools: None,
        })
        .collect();
    sample
}

/// Ties each request to its session as the request history would, in the
/// order they arrived.
fn sessionize(history: &mut History) {
    let mut tracker = crate::conversations::Tracker::default();
    let mut joined: Vec<(String, u64)> = Vec::new();
    for (index, point) in history.points.iter_mut().enumerate() {
        for request in &mut point.requests {
            let conversation = match joined.iter().find(|(id, _)| *id == request.id) {
                Some((_, conversation)) => *conversation,
                None => {
                    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(index as u64);
                    let conversation = tracker.join(request.prompt, at);
                    joined.push((request.id.clone(), conversation));
                    conversation
                }
            };
            request.conversation = Some(conversation);
        }
    }
    history.conversations = tracker;
}

/// The panel at `width` × `height` on the Overview, and its buffer for
/// colours.
/// The sessions panel's own rows: the queue strip under it is the panel's
/// last three rows, and the sessions keep what is above.
fn sessions_of(text: &str) -> String {
    text.lines()
        .take_while(|row| !row.trim_start().starts_with("queue "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn panel_at(history: &History, width: u16, height: u16) -> (String, ratatui::buffer::Buffer) {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                history,
                Duration::from_secs(1),
                1,
                Some(60),
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer().clone();
    let text = (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (text, buffer)
}

/// Seconds before `NOW`, the moment the panel is drawn at.
const NOW: u64 = 10_000;
fn ago(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(NOW - seconds)
}

fn stretch(
    conversation: u64,
    id: &str,
    ended: u64,
    (waiting, prompt, answer): (f64, f64, f64),
    running: bool,
) -> crate::conversations::Stretch {
    crate::conversations::Stretch::ending(
        Some(conversation),
        id,
        ago(ended),
        crate::request_history::Timing {
            queued: waiting,
            prefill: prompt,
            decode: answer,
            ..Default::default()
        },
        running,
    )
}

/// Two agent sessions, as the owner runs them, and a side call: A is
/// answering its second request at 96 tok/s; B's last request (3 s waiting,
/// 4 s prompt, 30 s answer) ended 38 s ago, so B is idle.
fn two_sessions() -> History {
    let mut tracker = crate::conversations::Tracker::default();
    let a = tracker.join(30_000, ago(400));
    let b = tracker.join(9_000, ago(300));
    let side = tracker.join(600, ago(200));
    assert_eq!(tracker.join(47_900, ago(30)), a);
    assert_eq!(tracker.join(9_100, ago(75)), b);
    let mut history = History::default();
    history.observe(&doing(&[("a2", 47_900, QPhase::Generate)]), 60);
    history.running = vec![crate::operator_history::Running {
        id: "a2".into(),
        name: "#5".into(),
        prompt: 47_900,
        cached: 0,
        phase: QPhase::Generate,
        output: Some(900),
        tps: Some(96.0),
    }];
    let now = ago(0);
    history.mark_conversations(
        |id| (id == "a2").then_some(a),
        &tracker,
        vec![
            stretch(a, "a1", 330, (0.0, 5.0, 60.0), false),
            stretch(side, "t1", 200, (0.0, 0.5, 1.0), false),
            stretch(b, "b1", 38, (3.0, 4.0, 30.0), false),
            stretch(a, "a2", 0, (0.0, 3.0, 25.0), true),
        ],
        now,
    );
    history.started = Some(ago(540));
    history.alone = (0..25).map(|_| 121.0).collect();
    history.together = (0..25).map(|_| 177.0).collect();
    history
}

/// The row of the panel's text that holds `label`.
fn row_of(text: &str, label: &str) -> Option<usize> {
    text.lines().position(|row| row.contains(label))
}

/// The marks of a session's timeline on row `y`, from column `from`: each
/// cell's symbol and colour.
fn marks(buffer: &ratatui::buffer::Buffer, y: usize, from: u16) -> Vec<(String, Color)> {
    (from..buffer.area.width - 1)
        .map(|x| {
            let cell = &buffer[(x, y as u16)];
            (cell.symbol().to_owned(), cell.fg)
        })
        .collect()
}

#[test]
fn the_sessions_panel_gives_each_session_one_row_with_its_last_ten_minutes() {
    let history = two_sessions();
    let (text, buffer) = panel_at(&history, 100, 9);
    // The sessions panel, with the queue strip under it.
    let sessions = sessions_of(&text);
    let rows: Vec<&str> = sessions.lines().collect();
    assert!(
        rows[0].contains("sessions") && rows[0].contains("2 sessions · 1 answering"),
        "{text}"
    );
    // One row each: letter, context, what it is doing in a few words. The
    // session with a request in the server first, then the idle one, then
    // the one-off calls.
    let a = row_of(&text, " A  47.9k  answering 96 tok/s").expect(&text);
    let b = row_of(&text, " B  9.1k   idle 38s").expect(&text);
    let other = row_of(&text, " one-off calls").expect(&text);
    assert_eq!((a, b, other), (1, 2, 3), "{text}");
    // Never a runtime id, a request number or a count of requests.
    assert!(
        !text.contains("a1") && !text.contains("#5") && !text.contains("request"),
        "{text}"
    );
    assert!(!text.contains("client's turn"), "{text}");
    // The time scale, ten minutes back to now.
    let scale = rows[rows.len() - 2];
    assert!(scale.contains("-10m") && scale.contains("now"), "{text}");
    // Under the sessions, the queue: its counts and its window's bars.
    let strip: Vec<&str> = text.lines().skip(rows.len()).collect();
    assert!(
        strip[0].contains("queue") && strip[0].contains("1 active"),
        "{text}"
    );
    // The footer keys the marks, then says how long requests took to
    // their first token (5 s, 0.5 s, 7 s and 3 s here): it comes before the
    // measured trade-off, which goes first when room is short.
    let bottom = rows.last().unwrap();
    assert!(bottom.contains("· waiting  ▂ prompt  ▄ answer"), "{text}");
    assert!(
        bottom.contains("first token: median 4s · worst 7s"),
        "{text}"
    );
    // With two extra columns freed by the borderless canvas, the trade-off fits at 100 cols;
    // at 88 cols it drops whole while first-token wait stays.
    assert!(bottom.contains("together 177 · alone 121 tok/s"), "{text}");
    let (tight, _) = panel_at(&history, 88, 9);
    let tight_sessions = sessions_of(&tight);
    let tight_bottom = tight_sessions.lines().last().unwrap();
    assert!(!tight_bottom.contains("together"), "{tight}");
    // With room, the trade-off and B's 3 s wait follow.
    let (wide, _) = panel_at(&history, 140, 9);
    let wide_sessions = sessions_of(&wide);
    let bottom = wide_sessions.lines().last().unwrap();
    assert!(
        bottom.contains("first token: median 4s · worst 7s · together 177 · alone 121 tok/s"),
        "{wide}"
    );
    assert!(bottom.contains("longest wait 3s"), "{wide}");
    // Its timeline is on the same row, past the words: A's answers as cyan
    // half-height bars with a gap between its two requests, the newest at
    // the right edge, now.
    let a_marks = marks(&buffer, a, 34);
    let busy: Vec<usize> = (0..a_marks.len())
        .filter(|x| a_marks[*x] == ("▄".to_owned(), CYAN))
        .collect();
    assert!(busy.len() >= 2, "{text}");
    assert!(
        busy.windows(2).any(|pair| pair[1] - pair[0] > 1),
        "A's timeline has a gap\n{text}"
    );
    assert_eq!(a_marks.last().unwrap(), &("▄".to_owned(), CYAN), "{text}");
    // Its prompt is a low blue bar; B waited (a yellow dot) before its own.
    assert!(a_marks.contains(&("▂".to_owned(), BLUE)), "{text}");
    let b_marks = marks(&buffer, b, 34);
    assert!(b_marks.contains(&("·".to_owned(), YELLOW)), "{text}");
    assert!(b_marks.contains(&("▄".to_owned(), CYAN)), "{text}");
}

#[test]
fn timelines_never_fill_their_cells_so_two_rows_do_not_run_together() {
    // A and B answered over the same minutes: with filled cells their rows
    // read as one tall block. No cell of the panel is filled in a phase's
    // colour, and every mark leaves the upper half of its cell empty.
    let mut tracker = crate::conversations::Tracker::default();
    let a = tracker.join(60_000, ago(400));
    let b = tracker.join(9_000, ago(400));
    let mut history = History::default();
    history.observe(&doing(&[]), 60);
    history.mark_conversations(
        |_| None,
        &tracker,
        vec![
            stretch(a, "a1", 100, (20.0, 60.0, 120.0), false),
            stretch(b, "b1", 100, (20.0, 60.0, 120.0), false),
        ],
        ago(0),
    );
    let (text, buffer) = panel_at(&history, 100, 6);
    let (a, b) = (
        row_of(&text, " A  60.0k").expect(&text),
        row_of(&text, " B  9.0k").expect(&text),
    );
    assert_eq!(b, a + 1, "{text}");
    for y in [a, b] {
        let row = marks(&buffer, y, 30);
        for mark in ["·", "▂", "▄"] {
            assert!(row.iter().any(|(symbol, _)| symbol == mark), "{text}");
        }
        assert!(
            row.iter()
                .all(|(symbol, _)| [" ", "·", "▂", "▄"].contains(&symbol.as_str())),
            "{text}"
        );
    }
    for y in 0..6 {
        for x in 0..100 {
            let bg = buffer[(x, y)].bg;
            assert!(bg != BLUE && bg != CYAN && bg != YELLOW, "{x},{y}\n{text}");
        }
    }
}

/// Five sessions, one after another, each smaller than the last so none
/// continues another; the newest ended a minute ago, the others earlier by
/// a minute each. Then a side call.
fn five_sessions() -> History {
    let mut tracker = crate::conversations::Tracker::default();
    let mut stretches = Vec::new();
    for (index, prompt) in [50_000, 40_000, 30_000, 20_000, 10_000]
        .into_iter()
        .enumerate()
    {
        let ended = 300 - index as u64 * 60;
        let id = tracker.join(prompt, ago(ended));
        stretches.push(stretch(
            id,
            &format!("s{index}"),
            ended,
            (0.0, 2.0, 10.0),
            false,
        ));
    }
    let side = tracker.join(600, ago(30));
    stretches.push(stretch(side, "t1", 30, (0.0, 0.5, 1.0), false));
    let mut history = History::default();
    history.observe(&doing(&[]), 60);
    history.mark_conversations(|_| None, &tracker, stretches, ago(0));
    history
}

#[test]
fn idle_sessions_are_listed_by_last_activity_and_dim_after_two_minutes() {
    let history = five_sessions();
    // Ten rows of sessions, the queue strip's three under them.
    let (text, buffer) = panel_at(&history, 70, 13);
    // The most recently active first; minutes alone once it is minutes.
    let listed: Vec<usize> = [
        " E  10.0k  idle 1m 0s",
        " D  20.0k  idle 2m",
        " C  30.0k  idle 3m",
        " B  40.0k  idle 4m",
        " A  50.0k  idle 5m",
        " one-off calls",
    ]
    .into_iter()
    .map(|label| row_of(&text, label).expect(&text))
    .collect();
    assert_eq!(listed, [1, 2, 3, 4, 5, 6], "{text}");
    assert!(!text.contains("more"), "{text}");
    // E, idle a minute, keeps its letter's colour; from two minutes the
    // whole row steps back: letter, context and state in the dim colour,
    // its marks dimmed.
    let colour = |y: usize, x: u16| buffer[(x, y as u16)].fg;
    assert_eq!(
        colour(listed[0], 1),
        crate::conversations::color("E"),
        "{text}"
    );
    assert_eq!(colour(listed[0], 11), MUTED, "{text}");
    for (y, letter) in [(listed[1], "D"), (listed[4], "A")] {
        assert_ne!(colour(y, 1), crate::conversations::color(letter), "{text}");
        assert_eq!(colour(y, 1), DIM, "{text}");
        assert_eq!(colour(y, 4), DIM, "{text}");
        assert_eq!(colour(y, 11), DIM, "{text}");
    }
    let dimmed = |y: usize| {
        (22..69)
            .map(|x| &buffer[(x, y as u16)])
            .filter(|cell| cell.symbol() == "▄")
            .all(|cell| cell.modifier.contains(Modifier::DIM))
    };
    assert!(dimmed(listed[4]) && !dimmed(listed[0]), "{text}");
    // Each timeline is on its session's own row: E's answer, which ended a
    // minute ago, near the right; nothing under the words.
    let e = listed[0];
    assert!(
        (40..69).any(|x| buffer[(x, e as u16)].symbol() == "▄"),
        "{text}"
    );
    assert!(
        (1..20).all(|x| buffer[(x, e as u16)].symbol() != "▄"),
        "{text}"
    );
}

#[test]
fn short_of_rows_the_one_off_calls_go_first_then_the_sessions_idle_longest() {
    let history = five_sessions();
    // Five rows inside and the scale: the one-off calls give way. Eleven
    // rows leave them after the queue strip's three.
    let (text, _) = panel_at(&history, 70, 11);
    assert!(!text.contains("one-off"), "{text}");
    assert!(text.contains(" A ") && text.contains(" E "), "{text}");
    assert!(!text.contains("more"), "{text}");
    // Three rows inside: the two most recently active and how many more.
    let (text, _) = panel_at(&history, 70, 6);
    assert!(text.contains("+3 more"), "{text}");
    assert!(text.contains(" E ") && text.contains(" D "), "{text}");
    assert!(!text.contains(" A ") && !text.contains("one-off"), "{text}");
}

/// Session A's request has sat in its prompt phase for `waited` seconds
/// with nothing read; B is answering.
fn one_waiting(waited: f64) -> History {
    let mut tracker = crate::conversations::Tracker::default();
    let a = tracker.join(60_000, ago(400));
    let b = tracker.join(9_000, ago(300));
    assert_eq!(tracker.join(63_900, ago(waited as u64)), a);
    assert_eq!(tracker.join(9_100, ago(20)), b);
    let mut history = History::default();
    history.observe(
        &doing(&[
            ("a2", 63_900, QPhase::Prefill(0)),
            ("b2", 9_100, QPhase::Generate),
        ]),
        60,
    );
    let waiting = crate::conversations::Stretch {
        waiting_now: true,
        ..stretch(a, "a2", 0, (waited, 0.0, 0.0), true)
    };
    history.mark_conversations(
        |id| Some(if id == "a2" { a } else { b }),
        &tracker,
        vec![
            stretch(a, "a1", 330, (0.0, 5.0, 60.0), false),
            stretch(b, "b1", 200, (0.0, 2.0, 30.0), false),
            waiting,
            stretch(b, "b2", 0, (0.0, 2.0, 18.0), true),
        ],
        ago(0),
    );
    history
}

/// Where `word` starts on `row`, in cells.
fn column_of(row: &str, word: &str) -> u16 {
    row.find(word)
        .map(|byte| row[..byte].chars().count() as u16)
        .unwrap()
}

#[test]
fn a_prompt_phase_with_nothing_read_is_waiting_not_reading() {
    let history = one_waiting(68.0);
    let (text, buffer) = panel_at(&history, 100, 9);
    let rows: Vec<&str> = text.lines().collect();
    // The title counts it as waiting; nothing is reading.
    assert!(
        rows[0].contains("2 sessions · 1 answering · 1 waiting"),
        "{text}"
    );
    assert!(!text.contains("reading prompt"), "{text}");
    // In words, with how long, in yellow from ten seconds. Both sessions
    // have a request in the server: they keep their order.
    let a = row_of(&text, " A  63.9k  waiting 1m 8s").expect(&text);
    let b = row_of(&text, " B  9.1k   answering").expect(&text);
    assert_eq!((a, b), (1, 2), "{text}");
    let x = column_of(rows[a], "waiting");
    assert_eq!(buffer[(x, a as u16)].fg, YELLOW, "{text}");
    // Its timeline, on the same row, shows those seconds as waiting dots,
    // never as prompt.
    let line = marks(&buffer, a, 30);
    assert!(
        line.iter().rev().take(5).all(|(symbol, _)| symbol == "·"),
        "{text}"
    );
    let dots = line.iter().filter(|(symbol, _)| symbol == "·").count();
    assert!(
        dots >= 7,
        "68 s of ten minutes is a tenth of the row\n{text}"
    );
    assert!(
        !line
            .iter()
            .rev()
            .take(dots)
            .any(|(symbol, _)| symbol == "▂"),
        "{text}"
    );
}

#[test]
fn a_short_wait_is_said_without_the_warning_colour() {
    let history = one_waiting(6.0);
    let (text, buffer) = panel_at(&history, 100, 9);
    let rows: Vec<&str> = text.lines().collect();
    let a = row_of(&text, " A  63.9k  waiting 6s").expect(&text);
    let x = column_of(rows[a], "waiting");
    assert_eq!(buffer[(x, a as u16)].fg, Color::White, "{text}");
}

#[test]
fn a_prompt_being_read_says_how_far_it_is() {
    // Tokens of A's prompt have been read for 40 s: 54,000 of 63,900.
    let mut history = one_waiting(0.0);
    history.observe(
        &doing(&[
            ("a2", 63_900, QPhase::Prefill(54_000)),
            ("b2", 9_100, QPhase::Generate),
        ]),
        60,
    );
    let tracker = history.conversations.clone();
    let (a, b) = (
        history.stretches[0].conversation.unwrap(),
        history.stretches[1].conversation.unwrap(),
    );
    history.mark_conversations(
        |id| Some(if id == "a2" { a } else { b }),
        &tracker,
        vec![
            stretch(a, "a1", 330, (0.0, 5.0, 60.0), false),
            stretch(b, "b1", 200, (0.0, 2.0, 30.0), false),
            stretch(a, "a2", 0, (0.0, 40.0, 0.0), true),
            stretch(b, "b2", 0, (0.0, 2.0, 18.0), true),
        ],
        ago(0),
    );
    let (text, buffer) = panel_at(&history, 100, 9);
    let rows: Vec<&str> = text.lines().collect();
    assert!(
        rows[0].contains("2 sessions · 1 answering · 1 reading"),
        "{text}"
    );
    let a = row_of(&text, " A  63.9k  reading prompt 84%").expect(&text);
    assert_eq!(
        buffer[(column_of(rows[a], "reading"), a as u16)].fg,
        BLUE,
        "{text}"
    );
    // Those seconds are prompt on its row: low blue bars up to now.
    let line = marks(&buffer, a, 34);
    assert!(
        line.iter()
            .rev()
            .take(4)
            .all(|mark| *mark == ("▂".to_owned(), BLUE)),
        "{text}"
    );
}

#[test]
fn the_first_token_wait_needs_three_requests_that_answered() {
    let two = vec![
        stretch(1, "a", 100, (30.0, 2.0, 5.0), false),
        stretch(1, "b", 50, (0.0, 4.0, 5.0), false),
        // Still waiting: it has produced no first token yet.
        stretch(1, "c", 0, (60.0, 0.0, 0.0), true),
    ];
    assert_eq!(first_token_wait(&two), None);
    let mut three = two;
    three.push(stretch(2, "d", 20, (10.0, 0.0, 3.0), false));
    // 32 s, 4 s and 10 s to a first token: the middle one, and the worst.
    assert_eq!(first_token_wait(&three), Some((10.0, 32.0)));
}

/// A and B have each finished a request; two requests sit in the server
/// with no prompt size reported, so with no session yet: one for two
/// minutes, one for twenty seconds. On the owner's server nearly all the
/// waiting was done in that state.
fn two_unsized() -> History {
    let mut tracker = crate::conversations::Tracker::default();
    let a = tracker.join(60_000, ago(300));
    let b = tracker.join(9_000, ago(200));
    let mut history = History::default();
    history.observe(
        &doing(&[("p1", 0, QPhase::Prefill(0)), ("p2", 0, QPhase::Prefill(0))]),
        60,
    );
    let unsized_request = |id: &str, waited: f64| crate::conversations::Stretch {
        conversation: None,
        waiting_now: true,
        ..stretch(0, id, 0, (waited, 0.0, 0.0), true)
    };
    history.mark_conversations(
        |_| None,
        &tracker,
        vec![
            stretch(a, "a1", 27, (40.0, 2.0, 30.0), false),
            stretch(b, "b1", 75, (0.0, 2.0, 20.0), false),
            unsized_request("p1", 121.0),
            unsized_request("p2", 20.0),
        ],
        ago(0),
    );
    history
}

#[test]
fn requests_whose_size_is_not_known_yet_wait_on_a_row_of_their_own() {
    let history = two_unsized();
    let (text, buffer) = panel_at(&history, 100, 10);
    let rows: Vec<&str> = text.lines().collect();
    // They count as waiting, though no session can be named for them.
    assert!(rows[0].contains("2 sessions · 2 waiting"), "{text}");
    // They are in the server now: before the sessions that are idle.
    let unsized_row = row_of(&text, " ?  2 requests  waiting 2m 1s").expect(&text);
    let a = row_of(&text, " A  60.0k  idle 27s").expect(&text);
    let b = row_of(&text, " B  9.0k   idle 1m 15s").expect(&text);
    assert_eq!((unsized_row, a, b), (1, 2, 3), "{text}");
    // The longest wait, in the warning colour; their dots on the same row.
    let x = column_of(rows[unsized_row], "waiting");
    assert_eq!(buffer[(x, unsized_row as u16)].fg, YELLOW, "{text}");
    assert_eq!(buffer[(98, unsized_row as u16)].symbol(), "·", "{text}");
    // They are not one-off calls.
    assert!(!text.contains("one-off"), "{text}");
}

#[test]
fn what_a_session_is_doing_is_never_cut_on_a_narrow_panel() {
    let history = two_unsized();
    // The widest words set the column the timelines start at.
    let (text, _) = panel_at(&history, 60, 6);
    for words in [
        " ?  2 requests  waiting 2m 1s",
        " A  60.0k  idle 27s",
        " B  9.0k   idle 1m 15s",
    ] {
        assert!(text.contains(words), "missing {words}\n{text}");
    }
    assert!(text.contains("-10m") || text.contains("-5m"), "{text}");
    // Narrower than the words and a dozen columns of timeline: the
    // timelines keep their dozen.
    let (text, buffer) = panel_at(&history, 36, 6);
    let unsized_row = row_of(&text, " ?  2 requests").expect(&text);
    assert_eq!(buffer[(34, unsized_row as u16)].symbol(), "·", "{text}");
}

/// The owner's server on 2026-12-05: their agent session A at 53.2k, two
/// small sessions B and C, then one test prompt at the model's whole
/// context (261.9k), after which A went on at 54.6k and 55.1k.
fn after_a_one_off_at_full_context() -> History {
    let mut tracker = crate::conversations::Tracker::default();
    let a = tracker.join(49_200, ago(560));
    assert_eq!(tracker.join(50_600, ago(520)), a);
    let b = tracker.join(11_300, ago(470));
    assert_eq!(tracker.join(51_100, ago(440)), a);
    assert_eq!(tracker.join(53_000, ago(400)), a);
    let c = tracker.join(11_100, ago(380));
    assert_eq!(tracker.join(53_200, ago(350)), a);
    let side = tracker.join(700, ago(330));
    // The one-off: five times A's context is no turn of A's conversation.
    let d = tracker.join(261_900, ago(300));
    assert!(![a, b, c, side].contains(&d));
    // A's own next requests still join it.
    assert_eq!(tracker.join(54_600, ago(60)), a);
    assert_eq!(tracker.join(55_100, ago(20)), a);
    assert_eq!(tracker.get(a).unwrap().last_prompt, 55_100);
    assert_eq!(tracker.get(d).unwrap().last_prompt, 261_900);
    let mut history = History::default();
    history.observe(&doing(&[("a7", 55_100, QPhase::Generate)]), 60);
    history.running = vec![crate::operator_history::Running {
        id: "a7".into(),
        name: "A·36".into(),
        prompt: 55_100,
        cached: 0,
        phase: QPhase::Generate,
        output: Some(815),
        tps: Some(110.0),
    }];
    history.mark_conversations(
        |id| (id == "a7").then_some(a),
        &tracker,
        vec![
            stretch(a, "a1", 540, (0.0, 2.0, 18.0), false),
            stretch(a, "a2", 500, (0.0, 2.0, 16.0), false),
            stretch(b, "b1", 455, (0.0, 4.0, 11.0), false),
            stretch(a, "a3", 420, (0.0, 2.0, 18.0), false),
            stretch(a, "a4", 385, (0.0, 1.0, 14.0), false),
            stretch(c, "c1", 370, (0.0, 4.0, 6.0), false),
            stretch(a, "a5", 335, (0.0, 1.0, 14.0), false),
            stretch(side, "t1", 328, (0.0, 0.5, 1.5), false),
            // Three and a half minutes of prompt, then a short answer.
            stretch(d, "d1", 80, (0.0, 212.0, 8.0), false),
            stretch(a, "a6", 28, (36.0, 2.0, 5.0), false),
            stretch(a, "a7", 0, (0.0, 1.0, 19.0), true),
        ],
        ago(0),
    );
    history.started = Some(ago(600));
    history
}

#[test]
fn a_one_off_at_full_context_is_its_own_session_and_the_others_keep_their_letters() {
    let history = after_a_one_off_at_full_context();
    let (text, buffer) = panel_at(&history, 79, 11);
    if let Some(path) = std::env::var_os("MLXTOP_SESSIONS_PANEL_OUT") {
        std::fs::write(path, &text).unwrap();
    }
    let rows: Vec<&str> = text.lines().collect();
    assert!(rows[0].contains("4 sessions · 1 answering"), "{text}");
    // A is still the owner's agent session, at its own context, answering;
    // the test prompt is D, idle since it ended; B and C, idle for minutes,
    // step back.
    let listed: Vec<usize> = [
        " A  55.1k   answering 110 tok/s",
        " D  261.9k  idle 1m 20s",
        " C  11.1k   idle 6m",
        " B  11.3k   idle 7m",
        " one-off calls",
    ]
    .into_iter()
    .map(|label| row_of(&text, label).expect(&text))
    .collect();
    assert_eq!(listed, [1, 2, 3, 4, 5], "{text}");
    // D's row is its long prompt, low and blue, then its answer.
    let d = marks(&buffer, listed[1], 34);
    let prompt = d
        .iter()
        .filter(|mark| **mark == ("▂".to_owned(), BLUE))
        .count();
    assert!(prompt >= 12, "212 s of ten minutes\n{text}");
    // A waited behind it: yellow dots before its last requests.
    let a = marks(&buffer, listed[0], 34);
    assert!(a.contains(&("·".to_owned(), YELLOW)), "{text}");
    assert_eq!(a.last().unwrap(), &("▄".to_owned(), CYAN), "{text}");
}

#[test]
fn enlarged_the_requests_now_sit_above_the_session_rows() {
    let mut history = History::default();
    for _ in 0..10 {
        history.observe(
            &running(
                "oMLX",
                0,
                &[("105", 1742, Some(41.0)), ("106", 918, Some(54.7))],
            ),
            60,
        );
    }
    number_requests(&mut history);
    sessionize(&mut history);
    let enlarged = queue_text(&history, 16, None);
    for label in [
        "● GEN     #1    1.7k out",
        "41.0 tok/s ",
        "sessions",
        "answer",
    ] {
        assert!(enlarged.contains(label), "missing {label}\n{enlarged}");
    }
}

#[test]
fn queue_rows_show_each_phase_with_its_own_indicator() {
    let mut sample = running(
        "oMLX",
        1,
        &[
            ("gen-a1", 1400, Some(25.8)),
            ("pre-b2", 0, None),
            ("que-c3", 0, None),
        ],
    );
    sample.llm_requests[1].prompt = 35_628;
    sample.llm_requests[1].prefilled = Some(35_616);
    sample.llm_requests[2].prompt = 8_200;
    sample.llm_requests[2].queued = true;
    sample.llm_active_requests = Some(2);
    let mut history = History::default();
    history.observe(&sample, 10);
    number_requests(&mut history);
    let text = queue_text(&history, 16, None);
    let rows: Vec<&str> = text.lines().collect();
    // The prefill leads even though the runtime lists it second, and it
    // reads 99% while tokens remain: unfinished work never shows 100%.
    assert!(rows[1].contains("◐ PREFILL #2    35.6k"), "{text}");
    assert!(
        rows[1].trim_end().ends_with(" 99%") && !text.contains("100%"),
        "{text}"
    );
    assert!(rows[2].contains("● GEN     #1    1.4k out"), "{text}");
    assert!(rows[3].contains("○ QUEUED  #3    8.2k in"), "{text}");
    // Readings share the right edge.
    assert!(rows[2].trim_end().ends_with("25.8 tok/s"), "{text}");

    // Narrow: the number goes first; the state, bar and reading stay.
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(28, 16)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let line = |y: u16| (0..28).map(|x| buffer[(x, y)].symbol()).collect::<String>();
    assert!(
        line(1).starts_with(" ◐ PREFILL 35.6k") && line(1).trim_end().ends_with("99%"),
        "{}",
        line(1)
    );
    assert!(
        !line(2).contains("#1") && line(2).trim_end().ends_with("25.8 tok/s"),
        "{}",
        line(2)
    );
    // Marks carry state colour; the words beside them use text colours.
    assert_eq!(buffer[(1, 1)].fg, CYAN);
    assert_eq!(buffer[(1, 3)].fg, YELLOW);
    assert_eq!(buffer[(3, 3)].fg, Color::White);
    // The sessions panel sits under the list.
    assert!((4..16).any(|y| line(y).contains("sessions")), "no sessions");
}

#[test]
fn a_request_without_its_own_rate_keeps_its_row() {
    // Splash measures a request's speed only while it runs alone.
    let mut history = History::default();
    history.observe(&running("oMLX", 0, &[("a1", 300, Some(38.2))]), 10);
    // The Overview's timeline carries no rates: prompt load lists them.
    assert!(!queue_text(&history, 8, Some(60)).contains("38.2 tok/s"));
    history.observe(
        &running("oMLX", 0, &[("a1", 340, None), ("b2", 4, None)]),
        10,
    );
    number_requests(&mut history);
    let both = queue_text(&history, 16, None);
    for label in ["#1    340 out", "#2    4 out"] {
        assert!(both.contains(label), "missing {label}\n{both}");
    }
    assert_eq!(both.matches(" — ").count(), 2, "{both}");
    // A runtime that never reports a speed lists no rows; its timeline stays.
    let mut vllm = History::default();
    vllm.observe(&running("vLLM", 0, &[("x", 30, None), ("y", 40, None)]), 10);
    let usual = queue_text(&vllm, 16, None);
    assert!(
        !usual.contains(" — ") && usual.contains("answer"),
        "{usual}"
    );
}

#[test]
fn compact_queue_keeps_exact_counts_when_there_is_no_room_for_a_scale() {
    let mut history = History::default();
    let mut sample = live();
    sample.llm_active_requests = Some(1234);
    sample.llm_waiting_requests = Some(5678);
    history.observe(&sample, 80);
    for height in [2, 3, 4, 5] {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(20, height)).unwrap();
        terminal
            .draw(|frame| {
                queue(
                    frame,
                    frame.area(),
                    &history,
                    Duration::from_secs(1),
                    1,
                    None,
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text = (0..height)
            .map(|y| (0..20).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("1234 active"), "height {height}: {text}");
        assert!(text.contains("5678 waiting"), "height {height}: {text}");
        assert!(text.contains("queue"), "height {height}: {text}");
        assert!(!text.contains("0–"), "a compact summary has no fake axis");
        assert!(!text.contains("Enter: history"), "no filler line");
    }
}

#[test]
fn six_row_queue_distinguishes_one_request_from_the_two_request_tick() {
    let mut history = History::default();
    let mut sample = live();
    sample.llm_active_requests = Some(1);
    sample.llm_waiting_requests = Some(0);
    history.observe(&sample, 80);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(50, 6)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(1, 2)].symbol(), "2");
    assert_ne!(buffer[(48, 2)].fg, CYAN);
    assert_eq!(buffer[(48, 3)].fg, CYAN);
    assert_eq!(buffer[(48, 4)].fg, MUTED);
}

#[test]
fn waiting_requests_turn_the_waiting_series_yellow() {
    let mut history = History::default();
    let mut sample = live();
    sample.llm_active_requests = Some(2);
    sample.llm_waiting_requests = Some(0);
    history.observe(&sample, 80);
    sample.llm_waiting_requests = Some(1);
    history.observe(&sample, 80);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(50, 8)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert!(buffer.content.iter().any(|cell| cell.fg == YELLOW));
    let legend: String = (0..50).map(|x| buffer[(x, 7)].symbol()).collect();
    assert!(legend.contains("━ active  ━ waiting  ═ equal"), "{legend}");
}

#[test]
fn narrow_queue_preserves_both_counts_and_complete_window_labels() {
    for (active, waiting) in [(1, 0), (1234, 5678)] {
        let mut sample = live();
        sample.llm_active_requests = Some(active);
        sample.llm_waiting_requests = Some(waiting);
        let mut history = History::default();
        for _ in 0..40 {
            history.observe(&sample, 80);
        }
        let text = super::super::tests::render_view(20, 8, |frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            );
        });
        assert!(text.contains(&format!("{active} active")), "{text}");
        assert!(text.contains(&format!("{waiting} waiting")), "{text}");
        if active == 1 {
            assert!(text.contains("window 15s"), "{text}");
        }
    }
}

#[test]
fn trace_preserves_gaps_boundaries_and_overflow() {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(5, 5)).unwrap();
    terminal
        .draw(|frame| {
            trace(
                frame,
                frame.area(),
                &[Some(0), None, Some(16), Some(0), Some(u64::MAX)],
                &[false, false, false, true, false],
                16,
                CYAN,
                1,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(1, 2)].symbol(), " ");
    assert_eq!(buffer[(3, 2)].symbol(), " ");
    assert_eq!(buffer[(4, 0)].symbol(), "↑");
}

#[test]
fn queue_crossings_and_rounded_unequal_values_do_not_claim_equality() {
    for pairs in [vec![(0, 1), (1, 0)], vec![(100, 101), (100, 101)]] {
        let mut history = History::default();
        for (active, waiting) in pairs {
            let mut sample = live();
            sample.llm_active_requests = Some(active);
            sample.llm_waiting_requests = Some(waiting);
            history.observe(&sample, 80);
        }
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(44, 10)).unwrap();
        terminal
            .draw(|frame| {
                queue(
                    frame,
                    frame.area(),
                    &history,
                    Duration::from_secs(1),
                    1,
                    None,
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert!((2..9)
            .flat_map(|y| (4..43).map(move |x| (x, y)))
            .all(|xy| buffer[xy].symbol() != "═"));
        assert!((2..9)
            .flat_map(|y| (4..43).map(move |x| (x, y)))
            .any(|xy| matches!(buffer[xy].symbol(), "┳" | "┻" | "≈")));
    }
}

#[test]
fn shared_queue_window_uses_the_same_samples_at_different_widths() {
    let mut history = History::default();
    for i in 0..30 {
        let mut sample = live();
        sample.llm_active_requests = Some(if i == 25 { 4 } else { 0 });
        history.observe(&sample, 80);
    }
    for width in [44, 90] {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, 10)).unwrap();
        terminal
            .draw(|frame| {
                queue(
                    frame,
                    frame.area(),
                    &history,
                    Duration::from_secs(1),
                    1,
                    Some(10),
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        // On the Overview the top bar names the shared window; the plot
        // starts on the first row inside the border.
        let heading: String = (1..width - 1).map(|x| buffer[(x, 1)].symbol()).collect();
        assert!(!heading.contains("10s"), "{heading}");
        let graph_start = 4;
        let graph_width = width - 1 - graph_start;
        let spike_start = graph_start + graph_width.div_ceil(2);
        assert!((1..8).any(|y| buffer[(spike_start, y)].fg == CYAN));
        assert!((1..8).all(|y| buffer[(width - 2, y)].fg != CYAN));
    }
}

#[test]
fn swapping_active_and_waiting_draws_clean_connectors_without_ladder_ticks() {
    let mut history = History::default();
    for i in 0..34 {
        let mut sample = live();
        sample.llm_active_requests = Some(if i == 14 { 0 } else { 1 });
        sample.llm_waiting_requests = Some(if i == 14 { 1 } else { 0 });
        history.observe(&sample, 80);
    }
    for (width, height) in [(44, 12), (80, 20)] {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                queue(
                    frame,
                    frame.area(),
                    &history,
                    Duration::from_secs(1),
                    1,
                    Some(34),
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let junction_columns: Vec<_> = (4..width - 1)
            .filter(|x| (2..height - 1).any(|y| buffer[(*x, y)].symbol() == "┳"))
            .collect();
        assert_eq!(junction_columns.len(), 2, "one departure and one return");
        for x in junction_columns {
            let top = (2..height - 1)
                .find(|y| buffer[(x, *y)].symbol() == "┳")
                .unwrap();
            let bottom = (top + 1..height - 1)
                .find(|y| buffer[(x, *y)].symbol() == "┻")
                .unwrap();
            for y in top + 1..bottom {
                assert_eq!(
                    buffer[(x, y)].symbol(),
                    "┃",
                    "connector must not look like ticks"
                );
                assert_eq!(buffer[(x, y)].fg, MUTED);
            }
        }
        assert!((2..height - 1)
            .flat_map(|y| (4..width - 1).map(move |x| (x, y)))
            .all(|xy| !matches!(buffer[xy].symbol(), "┼" | "═")));
    }
}

#[test]
fn compact_queue_puts_counts_on_its_edge_and_stacks_waiting_over_active() {
    let mut history = History::default();
    for (active, waiting) in [(1, 0), (1, 0), (2, 0), (1, 3), (1, 5)] {
        let mut sample = live();
        sample.llm_active_requests = Some(active);
        sample.llm_waiting_requests = Some(waiting);
        history.observe(&sample, 80);
    }
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(40, 5)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                &history,
                Duration::from_secs(1),
                1,
                None,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let line = |y: u16| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
    // The counts are on the edge, in the colours of the bars below.
    assert!(line(0).contains("1 active · 5 waiting"), "{}", line(0));
    let at = |text: &str| line(0).find(text).unwrap();
    let x = |text: &str| line(0)[..at(text)].chars().count() as u16;
    assert_eq!(buffer[(x("1 active"), 0)].fg, CYAN);
    assert_eq!(buffer[(x("5 waiting"), 0)].fg, YELLOW);
    // The newest column: one running at the bottom, five waiting above it.
    let column = 38;
    let drawn = |x: u16, y: u16| {
        let cell = &buffer[(x, y)];
        (cell.symbol() != " " || cell.bg != PANEL).then_some(cell.fg)
    };
    let colours: Vec<_> = (1..5).rev().filter_map(|y| drawn(column, y)).collect();
    assert_eq!(colours.first(), Some(&CYAN), "active at the bottom");
    assert_eq!(colours.last(), Some(&YELLOW), "waiting above it");
    // One request alone is one row, not the whole panel.
    let height = |x: u16| (1..5).filter(|y| drawn(x, *y).is_some()).count();
    assert_eq!(height(column - 4), 1, "one request, one row");
    assert!(height(column - 4) < height(column));
}

#[test]
fn first_token_bars_are_solid_with_eighth_block_tops() {
    let mut history = History::default();
    for (id, ttft) in [("a", 400), ("b", 300)] {
        let mut sample = live();
        sample.llm_requests.push(domain::RequestUsage {
            provider: "oMLX".into(),
            model: "test".into(),
            id: id.into(),
            prompt: 100,
            cached: None,
            output: None,
            completed: true,
            observed_at: Some(SystemTime::now()),
            queued: false,
            prefilled: None,
            idle_for: None,
            ttft_ms: Some(ttft),
            output_tps: None,
            tools: None,
        });
        history.observe(&sample, 10);
    }
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(20, 10)).unwrap();
    terminal
        .draw(|frame| latency(frame, frame.area(), &history, 1))
        .unwrap();
    let buffer = terminal.backend().buffer();
    // Newest at the right: 300 ms, then 400 ms; full cells are filled backgrounds.
    let height = |x: u16| (0..10).filter(|y| buffer[(x, *y)].bg == BLUE).count();
    assert!(height(17) > height(18), "{} vs {}", height(17), height(18));
    assert!(
        (0..10).all(|y| buffer[(18, y)].symbol() != "▇"),
        "no striped glyph cells"
    );
}

#[test]
fn the_queue_colours_samples_that_were_unusual_beside_a_slowdown() {
    let mut history = History::default();
    let mut sample = live();
    sample.llm_active_requests = Some(1);
    for _ in 0..6 {
        history.observe(&sample, 60);
    }
    // Two requests waiting where none is usual, as generation slows: known
    // at the slowdown's third sample, so the two before it are marked too.
    sample.llm_active_requests = Some(2);
    history.observe(&sample, 60);
    history.observe(&sample, 60);
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Queueing,
        unusual: vec![CorrelationCause::Queueing],
        notes: vec!["2 waiting (usual 0)".into()],
        episode: Some(DropEpisode {
            reference: 50.0,
            low: 25.0,
            seconds: 2.0,
            samples: 3,
        }),
        ..CorrelationInsight::default()
    };
    history.observe(&sample, 60);
    let marked: Vec<bool> = history.points.iter().map(|point| point.unusual).collect();
    assert_eq!(
        marked,
        [false, false, false, false, false, false, true, true, true]
    );
    // A slowdown with another reason leaves the queue alone.
    sample.correlation.unusual = vec![CorrelationCause::Paging];
    history.observe(&sample, 60);
    assert!(!history.points.back().unwrap().unusual);

    let buffer_of = |history: &History, width: u16, height: u16| {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                queue(
                    frame,
                    frame.area(),
                    history,
                    Duration::from_secs(1),
                    1,
                    None,
                )
            })
            .unwrap();
        terminal.backend().buffer().clone()
    };
    // The history plot: the stroke over the marked samples, and only there.
    let plot = buffer_of(&history, 60, 9);
    let unusual: Vec<u16> = (0..60)
        .filter(|x| (1..8).any(|y| plot[(*x, y)].fg == Tone::Unusual.color()))
        .collect();
    assert!(!unusual.is_empty(), "the marked samples are drawn");
    let (first, last) = (unusual[0], *unusual.last().unwrap());
    assert_eq!(unusual.len() as u16, last - first + 1, "one run of columns");
    assert!(first > 30 && last < 58, "{unusual:?}");
    assert!((1..8).any(|y| plot[(first - 2, y)].fg == CYAN));

    // The compact panel: its count on the edge and the newest bar, while
    // the latest sample is marked.
    let active_at = |buffer: &ratatui::buffer::Buffer| {
        let edge: String = (0..40).map(|x| buffer[(x, 0)].symbol()).collect();
        let x = edge[..edge.find(" active").unwrap()]
            .chars()
            .count()
            .saturating_sub(1) as u16;
        buffer[(x, 0)].fg
    };
    let compact = buffer_of(&history, 40, 4);
    assert_ne!(active_at(&compact), Tone::Unusual.color());
    history.points.back_mut().unwrap().unusual = true;
    let compact = buffer_of(&history, 40, 4);
    assert_eq!(active_at(&compact), Tone::Unusual.color());
    assert_eq!(compact[(38, 2)].fg, Tone::Unusual.color());
}

#[test]
fn together_and_alone_need_twenty_samples_each_and_are_medians() {
    let mut history = History::default();
    history.alone = (0..25).map(|n| 100.0 + n as f64).collect();
    history.together = (0..19).map(|_| 170.0).collect();
    assert_eq!(trade_off(&history), None);
    history.together.push_back(180.0);
    assert_eq!(trade_off(&history), Some((170.0, 112.0)));
    // Through the collector's history: one request writing counts alone,
    // two together, none and stale samples nowhere.
    let mut history = History::default();
    let mut sample = doing(&[("a", 9_000, QPhase::Generate)]);
    sample.llm_generation_tps = Some(121.0);
    sample.llm_generation_tps_live = true;
    history.observe(&sample, 60);
    let mut both = doing(&[
        ("a", 9_000, QPhase::Generate),
        ("b", 30_000, QPhase::Generate),
    ]);
    both.llm_generation_tps = Some(177.0);
    both.llm_generation_tps_live = true;
    history.observe(&both, 60);
    let mut reading = doing(&[("a", 9_000, QPhase::Prefill(10))]);
    reading.llm_generation_tps = Some(5.0);
    reading.llm_generation_tps_live = true;
    history.observe(&reading, 60);
    assert_eq!(history.alone, [121.0]);
    assert_eq!(history.together, [177.0]);
}

/// Five sessions as the owner's server saw them: an agent (34 tools) idle
/// longest, four subagents it started (8 tools), and a side call.
fn agent_and_subagents() -> History {
    let mut history = five_sessions();
    let ids: Vec<u64> = history
        .conversations
        .conversations
        .iter()
        .map(|conversation| conversation.id)
        .collect();
    // A (the largest, idle five minutes) is the agent; B–E its subagents.
    history.conversations.note_tools(ids[0], "34·9569e382");
    for id in &ids[1..5] {
        history.conversations.note_tools(*id, "8·a77cb447");
    }
    history
}

#[test]
fn tool_sets_tell_the_agent_from_its_subagents() {
    let history = agent_and_subagents();
    let (text, _) = panel_at(&history, 80, 13);
    let sessions = sessions_of(&text);
    // The title counts them by kind, not as five sessions.
    assert!(sessions.contains("1 agent · 4 subagents"), "{text}");
    assert!(!sessions.contains("5 sessions"), "{text}");
    // The agent leads though it is idle longest; each row says what it is.
    let agent = row_of(&text, " A  agent     50.0k").expect(&text);
    let subagent = row_of(&text, " E  subagent  10.0k").expect(&text);
    assert!(agent < subagent, "{text}");
    // Short of rows, what is not shown is told by kind.
    let (text, _) = panel_at(&history, 80, 6);
    assert!(text.contains(" A  agent"), "{text}");
    assert!(text.contains("+3 more · 3 subagents"), "{text}");
}

#[test]
fn without_tool_sets_the_panel_reads_as_before() {
    let history = five_sessions();
    let (text, _) = panel_at(&history, 80, 13);
    assert!(sessions_of(&text).contains("5 sessions"), "{text}");
    assert!(!text.contains("agent"), "{text}");
}

/// The owner's server on 2026-12-08: every request sent the same 4 tools,
/// and one session had not finished a request yet. Calling each an agent,
/// and the newest a "session", said nothing: with no subagent the panel
/// reads as it does without tool sets.
#[test]
fn one_tool_set_for_every_session_names_no_kinds() {
    let mut history = five_sessions();
    let ids: Vec<u64> = history
        .conversations
        .conversations
        .iter()
        .map(|conversation| conversation.id)
        .collect();
    for id in &ids[..4] {
        history.conversations.note_tools(*id, "4·f088f416");
    }
    let (text, _) = panel_at(&history, 80, 13);
    assert!(sessions_of(&text).contains("5 sessions"), "{text}");
    assert!(!text.contains("agent"), "{text}");
    assert!(!text.contains(" session "), "{text}");
}

#[test]
fn an_agent_is_the_largest_tool_set_and_a_subagent_half_it_or_less() {
    use crate::conversations::{kind, Kind};
    assert_eq!(kind(Some("34·a"), Some(34)), Kind::Agent);
    assert_eq!(kind(Some("8·b"), Some(34)), Kind::Subagent);
    assert_eq!(kind(Some("17·c"), Some(34)), Kind::Subagent);
    // Two clients of similar size are two agents.
    assert_eq!(kind(Some("30·d"), Some(34)), Kind::Agent);
    assert_eq!(kind(None, Some(34)), Kind::Session);
}
