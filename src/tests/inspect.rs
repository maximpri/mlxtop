// SPDX-License-Identifier: MIT
use super::*;
use crate::collector::Collector;
use crate::config::Config;
use crate::domain::{Sample, TelemetrySource};
use crate::host::Platform;
use crate::test_support::{FakeHost, TempDir};
use crate::tests::{render_app, test_app, test_app_with_sender};
use crossterm::event::{KeyEvent, KeyModifiers};
use std::time::{Duration, Instant, SystemTime};

fn press(app: &mut App, key: KeyCode) {
    app.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
}

fn poll(t: u64) -> Sample {
    Sample {
        updated: format!("01:02:{t:02}"),
        llm_provider: "oMLX".into(),
        llm_model: "test".into(),
        llm_status: "generating".into(),
        llm_source: TelemetrySource::Live,
        llm_observed_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(t)),
        llm_generation_tps_live: true,
        llm_generation_tps: Some(100.0 - 2.0 * t as f64),
        llm_active_requests: Some(1),
        llm_waiting_requests: Some(0),
        llm_cache_interval_efficiency: Some(80.0),
        disk: crate::domain::DiskActivity {
            read: Some(0),
            ..Default::default()
        },
        gpu_util: Some((20 + t) as u8),
        gpu_celsius: Some(50 + t),
        pressure: if matches!(t, 2..=4 | 8) {
            "RED"
        } else {
            "GREEN"
        }
        .into(),
        vm_available: true,
        swap_available: true,
        rate_ready: true,
        total_memory: 16 << 30,
        wired: 10 << 30,
        availability: Some(40),
        ..Sample::default()
    }
}

fn run(n: u64, limit: usize) -> Collector {
    let mut collector = Collector::with_host(
        limit,
        Config::default(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    for t in 0..n {
        collector.conclude(poll(t), Instant::now());
    }
    collector
}

#[test]
fn live_inspection_stays_put_and_returns_to_current_data() {
    let (mut app, views) = test_app_with_sender(2);
    let mut collector = run(10, 10);
    views.send(collector.view()).unwrap();
    app.tick();
    assert!(render_app(&app, 125, 30).contains("i inspect"));
    press(&mut app, KeyCode::Char('ш'));
    let screen = render_app(&app, 90, 24);
    for word in [
        "INSPECT  01:02:08",
        "2 issues",
        "BEFORE",
        "01:02:07",
        "−2.0",
        "+1 pp",
        "Space pin",
    ] {
        assert!(screen.contains(word), "{word}\n{screen}");
    }
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Right);
    assert_eq!(
        app.inspector.as_ref().unwrap().reference(),
        (Some(1), "BEFORE")
    );
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Down);
    assert!(!app.paused);
    // Even after the source ring completely rolls over both points survive.
    for t in 10..22 {
        collector.conclude(poll(t), Instant::now());
    }
    views.send(collector.view()).unwrap();
    app.tick();
    let screen = render_app(&app, 100, 28);
    for word in [
        "LIVE 01:02:21",
        "01:02:08",
        "PINNED",
        "01:02:03",
        "−10.0",
        "+5 pp",
    ] {
        assert!(screen.contains(word), "{word}\n{screen}");
    }
    for key in [
        KeyCode::Char(' '),
        KeyCode::Char('r'),
        KeyCode::Char('5'),
        KeyCode::Esc,
    ] {
        press(&mut app, key);
    }
    assert_eq!(app.tab, 2);
    assert!(!app.reset_prompt && app.inspector.is_none() && !app.quit_prompt);
    assert_eq!(app.collector.current.updated, "01:02:21");
    assert_eq!(app.collector.timeline.len(), 10);
    collector.reset();
    assert!(collector.timeline.is_empty());
}

#[test]
fn no_samples_then_first_sample_and_compact_key_handling() {
    let (mut app, views) = test_app_with_sender(0);
    render_app(&app, 46, 14);
    press(&mut app, KeyCode::Char('i'));
    press(&mut app, KeyCode::End);
    assert!(render_app(&app, 46, 14).contains("waiting for a sample"));
    views.send(run(1, 20).view()).unwrap();
    app.tick();
    assert!(render_app(&app, 46, 14).contains("01:02:00"));
    press(&mut app, KeyCode::Char('ι'));
    assert!(app.inspector.is_none());
    app.top_filtering = true;
    app.tab = 1;
    render_app(&app, 100, 30);
    press(&mut app, KeyCode::Char('i'));
    assert_eq!(app.top_filter, "i");
    assert!(app.inspector.is_none());
}

#[test]
fn keys_and_clicks_move_the_same_cursor_at_the_drawn_positions() {
    let mut app = test_app(0);
    app.collector = run(30, 30).view();
    press(&mut app, KeyCode::Char('i'));
    let cursor = |app: &App| app.inspector.as_ref().unwrap().cursor;
    for (key, wanted) in [
        (KeyCode::End, 29),
        (KeyCode::Right, 29),
        (KeyCode::PageUp, 19),
        (KeyCode::PageDown, 29),
        (KeyCode::Home, 0),
        (KeyCode::Left, 0),
        (KeyCode::Up, 0),
        (KeyCode::Down, 2),
    ] {
        press(&mut app, key);
        assert_eq!(cursor(&app), wanted);
    }
    let mouse = |app: &mut App, kind, column, row| {
        app.handle_mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let screen = render_app(&app, 72, 35);
    let marker = screen.lines().position(|line| line.contains('▼')).unwrap() as u16;
    let click = MouseEventKind::Down(MouseButton::Left);
    mouse(&mut app, click, TRACE as u16 + 4, marker + 1);
    assert_eq!(cursor(&app), 4);
    mouse(&mut app, MouseEventKind::ScrollUp, 0, 0);
    assert_eq!(cursor(&app), 3);
    mouse(&mut app, MouseEventKind::ScrollDown, 0, 0);
    assert_eq!(cursor(&app), 4);
    let changes = screen
        .lines()
        .position(|line| line.contains("CHANGES"))
        .unwrap() as u16;
    mouse(&mut app, click, 2, changes + 1);
    assert_eq!(cursor(&app), 0);
    mouse(&mut app, click, 1, 1);
    assert_eq!(cursor(&app), 0);
    press(&mut app, KeyCode::Char('m'));
    mouse(&mut app, click, TRACE as u16 + 7, marker);
    assert_eq!(cursor(&app), 0);
    app.paused = true;
    assert!(render_app(&app, 80, 24).contains("PAUSED"));
    app.sampler_disconnected = true;
    assert!(render_app(&app, 80, 24).contains("STOPPED"));
    press(&mut app, KeyCode::Char('q'));
    assert!(app.quit);
}

#[test]
fn offline_file_opens_on_a_first_token_wait_even_with_later_host_warnings() {
    let dir = TempDir::new("inspect");
    let fixture = include_str!("fixtures/splash_five_sessions_2026-12-07.rec");
    let path = dir.write("example.rec", &format!("{fixture}\n{{bad\n"));
    let mut app = test_app(0);
    app.inspector = Some(crate::recording::inspect(&path, &Config::default(), None).unwrap());
    app.tick();
    assert!(!app.sampler_disconnected);
    let screen = render_app(&app, 80, 24);
    for word in [
        "REPLAY",
        "/70",
        "1 skipped",
        "Waiting for first token",
        "Prefill tok/s",
        "03:35:21",
        "Esc quit",
    ] {
        assert!(screen.contains(word), "{word}\n{screen}");
    }
    for (w, h) in [
        (1, 1),
        (12, 4),
        (30, 6),
        (42, 10),
        (60, 17),
        (72, 22),
        (125, 34),
        (176, 44),
    ] {
        let text = render_app(&app, w, h);
        if w >= 30 {
            assert!(text.contains("REPLAY"), "{text}");
        }
        if w >= 72 {
            assert!(
                text.contains("Gen tok/s") && text.contains("BEFORE"),
                "{text}"
            );
        }
    }
    press(&mut app, KeyCode::Home);
    assert!(render_app(&app, 80, 24).contains("03:35:02"));
    press(&mut app, KeyCode::End);
    assert!(render_app(&app, 80, 24).contains("70/70"));
    press(&mut app, KeyCode::Esc);
    assert!(app.quit);
    let empty = dir.write("empty", "\n{bad\n");
    assert!(crate::recording::inspect(&empty, &Config::default(), None).is_err());
    assert!(
        crate::recording::inspect(&path, &Config::default(), Some(&dir.0.join("missing"))).is_err()
    );
}

#[test]
fn unknown_stale_and_unlike_measurements_never_give_false_deltas() {
    let mut collector = run(1, 20);
    let mut stale = poll(1);
    stale.llm_status = "stale".into();
    stale.gpu_util = None;
    collector.conclude(stale, Instant::now());
    let mut other = poll(2);
    other.llm_model = "\x1b[31msecond\nmodel".into();
    other.llm_remote = true;
    other.llm_generation_tps = Some(0.0);
    collector.conclude(other, Instant::now());
    let mut app = test_app(0);
    app.collector = collector.view();
    app.temperature_unit = Unit::Fahrenheit;
    for key in [
        KeyCode::Char('i'),
        KeyCode::Home,
        KeyCode::Char(' '),
        KeyCode::Right,
    ] {
        press(&mut app, key);
    }
    let screen = render_app(&app, 92, 24);
    for metric in ["Gen tok/s", "Active", "GPU load", "Reuse"] {
        let line = screen.lines().find(|l| l.contains(metric)).unwrap();
        assert_eq!(line.matches('—').count(), 2, "{line}");
    }
    assert!(screen.contains("+1.8°F"), "{screen}");
    press(&mut app, KeyCode::Right);
    let screen = render_app(&app, 100, 30);
    assert!(
        screen.contains("Remote engine · local sensors") && screen.contains("changes hidden"),
        "{screen}"
    );
    assert!(screen.contains("secondmodel") && !screen.contains('\x1b'));
    let gen = screen.lines().find(|l| l.contains("Gen tok/s")).unwrap();
    assert!(
        gen.contains("0.0") && gen.contains("100.0") && gen.contains('—'),
        "{gen}"
    );
}

#[test]
fn replay_options_allow_either_order_and_reject_ambiguous_flags() {
    let parse = |words: &str| {
        crate::cli::parse_args(
            &words
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
            &Config::default(),
        )
    };
    for args in [
        "replay run --inspect --baselines kept",
        "replay run --baselines kept --inspect",
    ] {
        assert_eq!(
            parse(args).unwrap(),
            crate::cli::CliAction::Replay {
                path: "run".into(),
                inspect: true,
                baselines: Some("kept".into())
            }
        );
    }
    for args in [
        "replay --inspect",
        "replay run --inspect --inspect",
        "replay run --baselines --inspect",
        "replay run --baselines a --baselines b",
    ] {
        assert!(parse(args).is_err(), "{args}");
    }
}

#[test]
fn inspect_distinguishes_a_workload_baseline_from_the_previous_reading() {
    let mut collector = run(0, 32);
    for t in 0..18 {
        let mut sample = poll(t);
        sample.pressure = "GREEN".into();
        sample.llm_generation_tps = Some(if t < 14 { 100.0 } else { 50.0 });
        sample.llm_extras.kv_occupancy_ratio = Some(if t < 14 { 0.4 } else { 0.96 });
        sample.llm_tokens_per_pass = Some(2.0);
        collector.conclude(sample, Instant::now());
    }
    let mut app = test_app(0);
    app.collector = collector.view();
    press(&mut app, KeyCode::Char('i'));
    let screen = render_app(&app, 128, 32);
    for item in [
        "Usual generation 100.0 tok/s",
        "01:02:13",
        "KV occupancy",
        "+56 pp",
        "96% full",
    ] {
        assert!(screen.contains(item), "{item}\n{screen}");
    }
    press(&mut app, KeyCode::Home);
    assert!(render_app(&app, 128, 32).contains("Learning generation speed"));
}
