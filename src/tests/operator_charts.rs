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
    sample.llm_active_requests = Some(1);
    sample.llm_waiting_requests = Some(2);
    sample.llm_requests.push(domain::RequestUsage::default());
    history.observe(&sample, 10);
    assert_eq!(history.points.back().unwrap().active, None);
    assert_eq!(queue_counts(&history, &sample), (None, None));
    assert_eq!(
        live_status_summary(&history, &sample, 40).to_string(),
        "stale"
    );
    sample.llm_requests.clear();
    sample.llm_active_requests = Some(0);
    sample.llm_waiting_requests = Some(0);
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
        ..domain::RequestUsage::default()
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
    assert_eq!(buffer[(0, 9)].symbol(), "╰");
    assert_eq!(buffer[(42, 9)].symbol(), "─");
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
            ..domain::RequestUsage::default()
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
            ..domain::RequestUsage::default()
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
        .take_while(|row| !row.contains("╭ queue") && !row.trim_start().starts_with("queue "))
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

#[test]
fn live_requests_panel_lists_active_requests_and_10m_metrics_over_bordered_queue() {
    let history = two_sessions();
    let (text, buffer) = panel_at(&history, 100, 9);
    let top = sessions_of(&text);
    let rows: Vec<&str> = top.lines().collect();
    assert!(
        rows[0].contains("requests") && rows[0].contains("1 active"),
        "{text}"
    );
    // Live generating request is listed directly with its speed; no guessed A/B session rows.
    let gen_row = row_of(&text, "● GEN").expect(&text);
    assert!(rows[gen_row].contains("96.0 tok/s"), "{text}");
    assert_eq!(buffer[(1, gen_row as u16)].fg, CYAN, "{text}");
    assert!(
        !text.contains("one-off calls") && !text.contains("idle 38s"),
        "{text}"
    );
    // Bordered queue strip sits underneath.
    let strip: Vec<&str> = text.lines().skip(rows.len()).collect();
    assert!(
        strip[0].contains("queue") && strip[0].contains("1 active"),
        "{text}"
    );
    // Bottom border carries first-token wait, concurrency trade-off, and longest wait.
    let bottom = rows.last().unwrap();
    assert!(
        bottom.contains("first token: median 4s · worst 7s"),
        "{text}"
    );
    assert!(bottom.contains("together 177 · alone 121 tok/s"), "{text}");
    assert!(bottom.contains("longest wait 3s"), "{text}");
}

#[test]
fn idle_requests_panel_summarizes_last_10m_without_guessed_sessions() {
    let mut tracker = crate::conversations::Tracker::default();
    let mut stretches = Vec::new();
    for (index, prompt) in [50_000, 40_000, 30_000].into_iter().enumerate() {
        let ended = 180 - index as u64 * 60;
        let id = tracker.join(prompt, ago(ended));
        stretches.push(stretch(
            id,
            &format!("s{index}"),
            ended,
            (0.0, 2.0, 10.0),
            false,
        ));
    }
    let mut history = History::default();
    history.observe(&doing(&[]), 60);
    history.mark_conversations(|_| None, &tracker, stretches, ago(0));
    let (text, _) = panel_at(&history, 80, 9);
    assert!(text.contains("requests") && text.contains("idle"), "{text}");
    assert!(text.contains("No active requests"), "{text}");
    assert!(
        text.contains("Last 10m: 3 requests · no queue wait"),
        "{text}"
    );
}

/// Request `a2` sat in its prompt phase for `waited` seconds with nothing read; `b2` generates.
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
    assert!(rows[0].contains("1 active · 1 waiting"), "{text}");
    assert!(!text.contains("PREFILL"), "{text}");
    let gen = row_of(&text, "● GEN").expect(&text);
    let wait = row_of(&text, "○ WAITING").expect(&text);
    assert!(
        rows[wait].contains("63.9k in") && rows[wait].contains("waiting 1m 8s"),
        "{text}"
    );
    assert!(gen < wait, "{text}");
    let x = column_of(rows[wait], "waiting");
    assert_eq!(buffer[(x, wait as u16)].fg, YELLOW, "{text}");
}

#[test]
fn a_short_wait_is_said_without_the_warning_colour() {
    let history = one_waiting(6.0);
    let (text, buffer) = panel_at(&history, 100, 9);
    let rows: Vec<&str> = text.lines().collect();
    let wait = row_of(&text, "waiting 6s").expect(&text);
    let x = column_of(rows[wait], "waiting");
    assert_eq!(buffer[(x, wait as u16)].fg, Color::White, "{text}");
}

#[test]
fn a_prompt_being_read_shows_tokens_left_and_percentage() {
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
    let (text, _) = panel_at(&history, 100, 9);
    let rows: Vec<&str> = text.lines().collect();
    assert!(rows[0].contains("2 active"), "{text}");
    let pre = row_of(&text, "◐ PREFILL").expect(&text);
    assert!(
        rows[pre].contains("63.9k") && rows[pre].contains("84%"),
        "{text}"
    );
}

#[test]
fn the_first_token_wait_needs_three_requests_that_answered() {
    let two = vec![
        stretch(1, "a", 100, (30.0, 2.0, 5.0), false),
        stretch(1, "b", 50, (0.0, 4.0, 5.0), false),
        stretch(1, "c", 0, (60.0, 0.0, 0.0), true),
    ];
    assert_eq!(first_token_wait(&two), None);
    let mut three = two;
    three.push(stretch(2, "d", 20, (10.0, 0.0, 3.0), false));
    assert_eq!(first_token_wait(&three), Some((10.0, 32.0)));
}

#[test]
fn unsized_waiting_requests_show_size_pending_and_wait_duration() {
    let mut tracker = crate::conversations::Tracker::default();
    let a = tracker.join(60_000, ago(300));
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
            unsized_request("p1", 121.0),
            unsized_request("p2", 20.0),
        ],
        ago(0),
    );
    let (text, buffer) = panel_at(&history, 100, 10);
    let rows: Vec<&str> = text.lines().collect();
    assert!(rows[0].contains("2 waiting"), "{text}");
    let row = row_of(&text, "waiting 2m 1s").expect(&text);
    assert!(rows[row].contains("size pending"), "{text}");
    let x = column_of(rows[row], "waiting");
    assert_eq!(buffer[(x, row as u16)].fg, YELLOW, "{text}");
}

#[test]
fn enlarged_requests_panel_sits_above_full_queue_history_chart() {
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
        "requests",
        "● GEN     #1",
        "1.7k out",
        "41.0 tok/s",
        "queue",
        "━ active",
    ] {
        assert!(
            enlarged.contains(label),
            "missing {label}
{enlarged}"
        );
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
    assert!(rows[1].contains("◐ PREFILL #2    35.6k"), "{text}");
    assert!(
        rows[1].ends_with(" 99%│") && !text.contains("100%"),
        "{text}"
    );
    assert!(
        rows[2].contains("● GEN     #1") && rows[2].contains("1.4k out"),
        "{text}"
    );
    assert!(rows[3].contains("○ QUEUED  #3    8.2k in"), "{text}");
    assert!(rows[2].ends_with("25.8 tok/s│"), "{text}");

    // Narrow: the number drops first; phase, remaining tokens and speed stay legible.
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
        line(1).starts_with("│◐ PREFILL 12 left") && line(1).ends_with("99%│"),
        "{}",
        line(1)
    );
    assert!(
        !line(2).contains("#1") && line(2).ends_with("25.8 tok/s│"),
        "{}",
        line(2)
    );
    assert_eq!(buffer[(1, 1)].fg, CYAN);
    assert_eq!(buffer[(1, 3)].fg, YELLOW);
    assert_eq!(buffer[(3, 3)].fg, Color::White);
    assert!((4..16).any(|y| line(y).contains("queue")), "no queue chart");
}

#[test]
fn a_request_without_its_own_rate_keeps_its_row() {
    let mut history = History::default();
    history.observe(&running("oMLX", 0, &[("a1", 300, Some(38.2))]), 10);
    history.observe(
        &running("oMLX", 0, &[("a1", 340, None), ("b2", 4, None)]),
        10,
    );
    number_requests(&mut history);
    let both = queue_text(&history, 16, None);
    for label in ["#1", "340 out", "#2", "4 out"] {
        assert!(
            both.contains(label),
            "missing {label}
{both}"
        );
    }
    assert_eq!(both.matches(" — ").count(), 2, "{both}");
    // A runtime that never reports a speed omits the missing-rate dash.
    let mut vllm = History::default();
    vllm.observe(&running("vLLM", 0, &[("x", 30, None), ("y", 40, None)]), 10);
    let usual = queue_text(&vllm, 16, None);
    assert!(
        !usual.contains(" — ") && usual.contains("requests"),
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
            tools: None,
            ..domain::RequestUsage::default()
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

#[test]
fn compact_queue_keeps_small_waits_visible_and_scales_only_the_selected_window() {
    let mut history = History::default();
    for (active, waiting) in [(100, 0), (0, 0), (4, 1)] {
        let mut sample = live();
        sample.llm_active_requests = Some(active);
        sample.llm_waiting_requests = Some(waiting);
        history.observe(&sample, 80);
    }
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(8, 1)).unwrap();
    terminal
        .draw(|frame| stacked_counts(frame, frame.area(), &history, 2))
        .unwrap();
    let buffer = terminal.backend().buffer();
    for x in 0..4 {
        assert_eq!(buffer[(x, 0)].symbol(), "─");
        let cell = &buffer[(x + 4, 0)];
        assert_eq!((cell.symbol(), cell.fg, cell.bg), ("▇", CYAN, YELLOW));
    }
}

#[test]
fn latency_caption_never_reports_a_timing_outside_the_window() {
    let mut history = History::default();
    let now = SystemTime::now();
    history.timings.push_back(("old".into(), Some(1234), now));
    for i in 0..6 {
        history.timings.push_back((i.to_string(), None, now));
    }
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 6)).unwrap();
    terminal
        .draw(|frame| latency(frame, frame.area(), &history, 8))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("No samples in this window"), "{text}");
    assert!(!text.contains("1234"), "{text}");
}
