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
    assert_eq!(buffer[(1, 9)].symbol(), "─");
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
        })
        .collect();
    sample
}

/// Ties each request to its session as the request history would, in the
/// order they arrived.
fn sessionize(history: &mut History) {
    let mut tracker = crate::sessions::Tracker::default();
    let mut joined: Vec<(String, u64)> = Vec::new();
    for (index, point) in history.points.iter_mut().enumerate() {
        for request in &mut point.requests {
            let session = match joined.iter().find(|(id, _)| *id == request.id) {
                Some((_, session)) => *session,
                None => {
                    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(index as u64);
                    let session = tracker.join(request.prompt, at);
                    joined.push((request.id.clone(), session));
                    session
                }
            };
            request.session = Some(session);
        }
    }
    history.sessions = tracker;
}

/// Two agent sessions working at once and a side call: session A answers,
/// thinks, then reads its next prompt and answers; B waits 3 s while A
/// works, then reads its prompt and answers beside it.
fn two_sessions() -> History {
    let answer = QPhase::Generate;
    let read = QPhase::Prefill(5);
    let wait = QPhase::Queued;
    let mut history = History::default();
    let mut steps: Vec<Vec<(&str, u64, QPhase)>> = Vec::new();
    steps.extend((0..6).map(|_| vec![("a1", 30_000, answer)]));
    steps.extend((0..3).map(|_| vec![("a1", 30_000, answer), ("b1", 9_000, wait)]));
    steps.extend((0..2).map(|_| vec![("b1", 9_000, read)]));
    steps.extend((0..4).map(|_| vec![("b1", 9_000, answer), ("t1", 600, answer)]));
    steps.push(vec![]);
    steps.extend((0..2).map(|_| vec![("a2", 31_000, read), ("b1", 9_000, answer)]));
    steps.extend((0..6).map(|_| vec![("a2", 31_000, answer), ("b1", 9_000, answer)]));
    for step in &steps {
        history.observe(&doing(step), 60);
    }
    number_requests(&mut history);
    sessionize(&mut history);
    history
}

/// The panel at `width` × `height` on the Overview's shared window, and its
/// buffer for colours.
fn lanes(history: &History, width: u16, height: u16) -> (String, ratatui::buffer::Buffer) {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| {
            queue(
                frame,
                frame.area(),
                history,
                Duration::from_secs(1),
                1,
                Some(history.points.len()),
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

#[test]
fn the_queue_is_a_lane_for_each_session_and_side_calls_share_one() {
    let history = two_sessions();
    // Wide enough for the key and the worst on the bottom edge; on the
    // Overview's shared window each sample spans a column or more.
    let (text, buffer) = lanes(&history, 70, 8);
    let rows: Vec<&str> = text.lines().collect();
    assert!(
        rows[0].contains("sessions") && rows[0].contains("2 active · 0 waiting"),
        "{text}"
    );
    // A lane per session in the order they started, its letter and the
    // context it has now; the side call in `other`, last.
    let row = |label: &str| rows.iter().position(|row| row.contains(label));
    let (a, b, other) = (row("│A  31.0k"), row("│B  9.0k"), row("│other"));
    assert!(a.is_some() && b.is_some() && other.is_some(), "{text}");
    assert!(a < b && b < other, "{text}");
    // Never a runtime id or a request number: sessions are the subject.
    assert!(!text.contains("a1") && !text.contains("#1"), "{text}");
    // The bottom edge keys the marks, then the worst: two at once and B's
    // 3 s wait, yellow because it reached 2 s.
    let bottom = rows.last().unwrap();
    assert!(bottom.contains("░ waiting ▒ prompt █ answer"), "{text}");
    assert!(bottom.contains("2 at once · longest wait 3s"), "{text}");
    // Lane by lane, what each did when: B's wait in yellow, its prompt in
    // blue, A's answer as a filled cyan cell, and a gap while A's client
    // worked between its two requests.
    let cells = |y: usize| -> Vec<(String, Color, Color)> {
        (11..69)
            .map(|x| {
                let cell = &buffer[(x, y as u16)];
                (cell.symbol().to_owned(), cell.fg, cell.bg)
            })
            .collect()
    };
    let a_cells = cells(a.unwrap());
    let b_cells = cells(b.unwrap());
    assert!(a_cells.iter().any(|c| c.2 == CYAN), "{a_cells:?}");
    assert!(
        a_cells.iter().any(|c| c.0 == "▒" && c.1 == BLUE),
        "{a_cells:?}"
    );
    let busy: Vec<bool> = a_cells.iter().map(|c| c.0 != " " || c.2 == CYAN).collect();
    let first_idle = busy.iter().position(|busy| !busy).unwrap();
    assert!(
        busy[first_idle..].iter().any(|busy| *busy),
        "A's lane has a gap\n{text}"
    );
    assert!(
        b_cells.iter().any(|c| c.0 == "░" && c.1 == YELLOW),
        "{b_cells:?}"
    );
    assert!(
        b_cells.iter().any(|c| c.0 == "▒" && c.1 == BLUE),
        "{b_cells:?}"
    );
    // The lanes line up with every chart's window: one column per sample.
    assert_eq!(queue_plot_width(&history, 70), 58);
}

#[test]
fn a_short_wait_stays_muted_in_its_lane() {
    let mut history = History::default();
    history.observe(
        &doing(&[
            ("a1", 30_000, QPhase::Generate),
            ("b1", 9_000, QPhase::Queued),
        ]),
        60,
    );
    for _ in 0..5 {
        history.observe(&doing(&[("b1", 9_000, QPhase::Generate)]), 60);
    }
    sessionize(&mut history);
    let (text, buffer) = lanes(&history, 40, 6);
    let b = text.lines().position(|row| row.contains("│B ")).unwrap() as u16;
    let mut waits: Vec<Color> = (0..40)
        .filter(|x| buffer[(*x, b)].symbol() == "░")
        .map(|x| buffer[(x, b)].fg)
        .collect();
    waits.dedup();
    assert_eq!(waits, vec![MUTED], "{text}");
    assert!(text.contains("longest wait 1s"), "{text}");
}

#[test]
fn sessions_that_do_not_fit_leave_the_most_recent_and_say_how_many_more() {
    let mut history = History::default();
    // Five sessions, one after another, each smaller than the last so
    // none continues another.
    for (index, prompt) in [50_000, 40_000, 30_000, 20_000, 10_000]
        .into_iter()
        .enumerate()
    {
        let id = format!("s{index}");
        for _ in 0..3 {
            history.observe(&doing(&[(id.as_str(), prompt, QPhase::Generate)]), 60);
        }
    }
    sessionize(&mut history);
    // Three rows inside: two lanes and the count of the rest.
    let (text, _) = lanes(&history, 40, 5);
    assert!(text.contains("+3 more"), "{text}");
    assert!(text.contains("│D ") && text.contains("│E "), "{text}");
    assert!(!text.contains("│A "), "{text}");
}

#[test]
fn enlarged_the_requests_now_sit_above_the_session_lanes() {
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
        "41.0 tok/s│",
        "sessions",
        "answer",
    ] {
        assert!(enlarged.contains(label), "missing {label}\n{enlarged}");
    }
    assert_eq!(enlarged.matches("0 waiting").count(), 1, "{enlarged}");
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
        rows[1].ends_with(" 99%│") && !text.contains("100%"),
        "{text}"
    );
    assert!(rows[2].contains("● GEN     #1    1.4k out"), "{text}");
    assert!(rows[3].contains("○ QUEUED  #3    8.2k in"), "{text}");
    // Readings share the right edge.
    assert!(rows[2].ends_with("25.8 tok/s│"), "{text}");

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
        line(1).starts_with("│◐ PREFILL 35.6k") && line(1).ends_with("99%│"),
        "{}",
        line(1)
    );
    assert!(
        !line(2).contains("#1") && line(2).ends_with("25.8 tok/s│"),
        "{}",
        line(2)
    );
    // Marks carry state colour; the words beside them use text colours.
    assert_eq!(buffer[(1, 1)].fg, CYAN);
    assert_eq!(buffer[(1, 3)].fg, YELLOW);
    assert_eq!(buffer[(3, 3)].fg, Color::White);
    // The timeline's counts become marks on a short border.
    assert!((5..16).any(|y| line(y).contains("●2 ○1")), "no counts");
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
    assert_eq!(both.matches("—│").count(), 2, "{both}");
    // A runtime that never reports a speed lists no rows; its timeline stays.
    let mut vllm = History::default();
    vllm.observe(&running("vLLM", 0, &[("x", 30, None), ("y", 40, None)]), 10);
    let usual = queue_text(&vllm, 16, None);
    assert!(!usual.contains("—│") && usual.contains("answer"), "{usual}");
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
    let colours: Vec<_> = (1..4).rev().filter_map(|y| drawn(column, y)).collect();
    assert_eq!(colours.first(), Some(&CYAN), "active at the bottom");
    assert_eq!(colours.last(), Some(&YELLOW), "waiting above it");
    // One request alone is one row, not the whole panel.
    let height = |x: u16| (1..4).filter(|y| drawn(x, *y).is_some()).count();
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
