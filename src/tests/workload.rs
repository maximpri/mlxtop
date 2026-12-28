// SPDX-License-Identifier: MIT
use super::*;
use crate::config::Config;
use crate::domain::{RequestUsage, TelemetrySource};
use crate::tests::{render_app, test_app};
use crossterm::event::{KeyEvent, KeyModifiers};
use std::time::Instant;

fn point() -> Sample {
    let mut s = Sample {
        llm_provider: "Splash".into(),
        llm_model: "model".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_active_requests: Some(2),
        total_memory: 16 << 30,
        ..Default::default()
    };
    s.metal.device_name = Some("Apple M4".into());
    s.metal.resource_limit = Some(12 << 30);
    s.model.resident_weights_bytes = Some(6 << 30);
    s.model.context_trained = Some(32_768);
    s.model.kv_bytes_per_token_reported = Some(65_536);
    s.model.kv_dtype = Some("int8".into());
    s.llm_requests = vec![
        RequestUsage {
            prompt: 7_000,
            output: Some(1300),
            ..Default::default()
        },
        RequestUsage {
            prompt: 5_000,
            output: Some(100),
            ..Default::default()
        },
        RequestUsage {
            prompt: 25_000,
            queued: true,
            ..Default::default()
        },
        RequestUsage {
            prompt: 65_536,
            completed: true,
            ..Default::default()
        },
    ];
    s
}

#[test]
fn demand_excludes_nonrunning_partial_mixed_stale_and_remote_readings() {
    let mut s = point();
    let d = Demand::of(&s).unwrap();
    assert_eq!((d.context, d.slots), (8_300, 2));
    s.llm_active_requests = Some(3);
    assert!(Demand::of(&s).is_none());
    s.llm_active_requests = Some(2);
    s.llm_requests[0].model = "other".into();
    assert!(Demand::of(&s).is_none());
    s.llm_requests.clear();
    s.llm_prompt_tokens = Some(9_000);
    assert!(Demand::of(&s).is_none());
    s.llm_active_requests = Some(1);
    assert_eq!(Demand::of(&s).unwrap().context, 9000);
    s.llm_remote = true;
    assert!(Demand::of(&s).is_none() && Capacity::of(&s).is_none());
    s.llm_remote = false;
    s.llm_status = "stale".into();
    assert!(Demand::of(&s).is_none() && Capacity::of(&s).is_none());
}

#[test]
fn review_chooses_a_fitting_plan_and_never_changes_the_server() {
    let mut app = test_app(3);
    let mut collector = crate::collector::Collector::with_host(
        30,
        Config::default(),
        Box::new(crate::test_support::FakeHost::default()),
        crate::host::Platform::MacOs,
        None,
    );
    let mut prior = point();
    prior.llm_model = "other".into();
    collector.conclude(prior, Instant::now());
    let mut s = point();
    s.updated = "10:05:22".into();
    s.llm_observed_at = Some(SystemTime::UNIX_EPOCH);
    collector.conclude(s.clone(), Instant::now());
    collector.conclude(s, Instant::now());
    app.collector = collector.view();
    app.advisor.context_follows_live = false;
    app.advisor.context_index = 0;
    let press =
        |app: &mut crate::app::App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    let fit = KeyCode::Char('f');
    assert!(render_app(&app, 115, 32).contains("f workload fit"));
    press(&mut app, fit);
    let page = render_app(&app, 92, 24);
    for text in [
        "Workload fit",
        "8300 tokens",
        "0/1",
        "1/1",
        "Best fit",
        "First miss 10:05:22",
    ] {
        assert!(page.contains(text), "{text}\n{page}");
    }
    press(&mut app, KeyCode::Down);
    assert!(render_app(&app, 98, 25).contains("Covers every"));
    press(&mut app, KeyCode::Esc);
    assert!(app.inspector.is_none());
    assert_eq!(app.advisor.context_index, 0);
    press(&mut app, fit);
    press(&mut app, KeyCode::Enter);
    assert!(render_app(&app, 92, 24).contains("INSPECT  10:05:22  2/3"));
    press(&mut app, KeyCode::Esc);
    press(&mut app, fit);
    press(&mut app, KeyCode::Down);
    assert!(render_app(&app, 92, 24).contains("t try in Advisor"));
    press(&mut app, KeyCode::Char('t'));
    assert!(app.inspector.is_none());
    assert_eq!(app.advisor.context_tokens(), 16_384);
    assert_eq!(app.advisor.concurrency(), 2);
    assert_eq!(app.collector.current.model.context_configured, None);
}

#[test]
fn replay_explains_the_first_slot_miss_and_jumps_to_the_peak() {
    let path = std::path::Path::new("src/tests/fixtures/splash_five_sessions_2026-12-07.rec");
    let mut app = test_app(0);
    app.inspector = Some(crate::recording::inspect(path, &Config::default(), None).unwrap());
    let mut press = |code| {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        render_app(&app, 96, 26)
    };
    let f = KeyCode::Char('f');
    let screen = press(f);
    for item in [
        "Workload fit",
        "34 busy samples",
        "16456 tokens",
        "4 running",
        "First miss 03:35:11",
        "34/34",
    ] {
        assert!(screen.contains(item), "{item}\n{screen}");
    }
    assert!(press(KeyCode::Enter).contains("REPLAY  03:35:11"));
    press(f);
    press(KeyCode::Down);
    assert!(press(KeyCode::Enter).contains("REPLAY  03:36:00"));
    press(f);
    assert!(press(KeyCode::Esc).contains("REPLAY  03:36:00"));
    press(f);
    press(KeyCode::Down);
    assert!(press(KeyCode::Down).contains("72 tokens over"));
    assert!(!app.quit);
}
