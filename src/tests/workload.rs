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
    assert!(
        page.lines()
            .any(|row| row.trim_end().ends_with("2 running for 1 slot")),
        "{page}"
    );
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

#[test]
fn completed_proxy_requests_size_context_without_guessing_concurrency() {
    let mut app = test_app(3);
    let mut collector = crate::collector::Collector::with_host(
        30,
        Config::default(),
        Box::new(crate::test_support::FakeHost::default()),
        crate::host::Platform::MacOs,
        None,
    );
    let mut s = point();
    s.llm_provider = "Ollama".into();
    s.llm_active_requests = Some(0);
    s.llm_status = "idle".into();
    let req = RequestUsage {
        provider: "Ollama".into(),
        model: "model".into(),
        id: "proxy-1-1".into(),
        prompt: 16000,
        output: Some(401),
        completed: true,
        ..Default::default()
    };
    s.llm_requests = vec![
        req.clone(),
        RequestUsage {
            id: "proxy-1-2".into(),
            prompt: 3400,
            ..req.clone()
        },
        RequestUsage {
            id: "proxy-1-3".into(),
            model: "other".into(),
            ..req.clone()
        },
        RequestUsage {
            id: "proxy-1-4".into(),
            output: None,
            ..req.clone()
        },
        RequestUsage {
            id: "proxy-1-5".into(),
            provider: "other".into(),
            ..req.clone()
        },
        RequestUsage {
            id: "proxy-1-6".into(),
            prompt: 0,
            ..req.clone()
        },
    ];
    for n in 1..=3 {
        s.llm_observed_at = Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n));
        collector.conclude(s.clone(), Instant::now());
    }
    app.collector = collector.view();
    app.advisor.context_follows_live = false;
    app.advisor.context_index = 1;
    let page = render_app(&app, 110, 36);
    assert!(
        page.contains("Best options")
            && page.contains("1/2")
            && page.contains("2/2")
            && page.contains("32768"),
        "{page}"
    );
    assert_eq!(app.advisor.context_tokens(), 16384);
    let key = |app: &mut crate::app::App, c| app.handle_key(KeyEvent::new(c, KeyModifiers::NONE));
    key(&mut app, KeyCode::Char('f'));
    let page = render_app(&app, 100, 30);
    assert!(
        page.contains("2 finished")
            && page.contains("1/2")
            && page.contains("2/2")
            && page.contains("17 tokens over"),
        "{page}"
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Char('t'));
    assert_eq!(app.advisor.context_tokens(), 32768);
    assert_eq!(app.advisor.concurrency(), 1);
}

#[test]
fn compare_finished_requests_and_busy_samples_independently() {
    for (name, requests, busy, full, all_busy) in [
        ("five_sessions", "7/8", "33/34", "8/8", "34/34"),
        ("launch_demo", "9/10", "11/39", "10/10", "39/39"),
    ] {
        let path = format!("src/tests/fixtures/splash_{name}_2026-12-07.rec");
        let mut app = test_app(3);
        let mut collector = crate::collector::Collector::with_host(
            150,
            Config::default(),
            Box::new(crate::test_support::FakeHost::default()),
            crate::host::Platform::MacOs,
            None,
        );
        for line in std::fs::read_to_string(path).unwrap().lines() {
            collector.conclude(serde_json::from_str(line).unwrap(), Instant::now());
        }
        app.collector = collector.view();
        app.advisor.context_follows_live = false;
        app.advisor.context_index = 1;
        app.advisor.concurrency_index = 2;
        let page = render_app(&app, 108, 30);
        assert!(
            page.lines().any(|l| l.contains("Best fit")
                && l.contains("32768")
                && l.contains(full)
                && l.contains(all_busy)),
            "{page}"
        );
        assert!(
            page.lines()
                .any(|l| l.contains("16384") && l.contains(requests) && l.contains(busy)),
            "{page}"
        );
    }
}

#[test]
fn unsized_work_uses_the_selected_targets_and_never_invents_a_peak() {
    let mut s = point();
    let mut state = AdvisorState::default();
    state.concurrency_index = 1;
    state.context_index = 1;
    let plan = crate::advisor::AdvisorReport::build(&s, &[], &state);
    let mut review = Review::new(Capacity::of(&s).as_deref(), &[], Some(&plan));
    let best = &review.rows[review.best.unwrap()];
    assert_eq!((best.pick.slots, best.pick.ctx), (2, 16384));
    assert_eq!(review.navigate(KeyCode::Enter), None);
    s.model.resident_weights_bytes = Some(15 << 30);
    let review = Review::new(Capacity::of(&s).as_deref(), &[], None);
    assert!(review.best.is_none());
    assert!(review.overview(80, 5)[0].to_string().contains("No fit"));
    s.model.resident_weights_bytes = Some(6 << 30);
    let review = Review::new(
        Capacity::of(&s).as_deref(),
        &[(7, Demand::finished(99999))],
        None,
    );
    assert!(review.overview(80, 5)[0]
        .to_string()
        .contains("No sized work fits"));
}

#[test]
fn tied_minimum_coverage_uses_the_stronger_fraction_before_raw_counts() {
    let mut s = point();
    s.model.kv_bytes_per_token_reported = Some(180_000);
    let mut demand = vec![(0, Demand::finished(20_000))];
    demand.extend((1..5).map(|i| (i, Demand::finished(40_000))));
    demand.extend((5..15).map(|i| {
        (
            i,
            Demand {
                context: 4000,
                slots: 4,
                observed: None,
            },
        )
    }));
    let review = Review::new(Capacity::of(&s).as_deref(), &demand, None);
    let best = &review.rows[review.best.unwrap()];
    assert_eq!((best.done, best.hits), (0, 10), "{best:?}");
}

#[test]
fn mixed_workload_explains_a_final_length_miss_even_if_all_active_polls_fit() {
    let mut app = test_app(3);
    let mut collector = crate::collector::Collector::with_host(
        20,
        Config::default(),
        Box::new(crate::test_support::FakeHost::default()),
        crate::host::Platform::MacOs,
        None,
    );
    let mut s = point();
    s.llm_requests.push(RequestUsage {
        provider: s.llm_provider.clone(),
        model: s.llm_model.clone(),
        id: "ended".into(),
        prompt: 20_000,
        output: Some(100),
        completed: true,
        ..Default::default()
    });
    collector.conclude(s, Instant::now());
    app.collector = collector.view();
    app.advisor.context_follows_live = false;
    app.advisor.context_index = 1;
    app.advisor.concurrency_index = 1;
    app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    let screen = render_app(&app, 100, 30);
    assert!(
        screen.contains("Finished over context 1") && screen.contains("busy over context 0"),
        "{screen}"
    );
}

#[test]
fn measured_result_breaks_a_tie_but_never_sacrifices_demand() {
    let mut s = point();
    let d = Demand::of(&s).unwrap();
    for (winner, ctx) in [("32768x2/int8", 32768), ("8192x2/int8", 16384)] {
        s.trials.winner = Some(winner.into());
        let cap = Capacity::of(&s).unwrap();
        let review = Review::new(Some(&cap), &[(1, d)], None);
        let pick = review.rows[review.best.unwrap()].pick;
        assert_eq!(pick.ctx, ctx);
        assert_eq!(pick.slots, 2);
    }
}

#[test]
fn proxy_host_overlap_uses_only_local_samples_in_the_turn() {
    let mut collector = crate::collector::Collector::with_host(
        30,
        Config::default(),
        Box::new(crate::test_support::FakeHost::default()),
        crate::host::Platform::MacOs,
        None,
    );
    let mut history = crate::inspect::Timeline::new();
    for (ts, load, remote) in [
        (100, 99, false),
        (600, 27, false),
        (700, 64, false),
        (800, 89, true),
        (1001, 100, false),
    ] {
        let mut s = point();
        s.ts = Some(ts);
        s.gpu_util = Some(load);
        s.llm_remote = remote;
        let finding = collector.observe(s);
        history.push_back(crate::inspect::Moment::capture(&collector.view(), finding));
    }
    let turn = crate::agent_turn::Turn {
        end: 1000,
        duration: 500,
        local: true,
        ..Default::default()
    };
    let line = crate::inspect::turn_host(&history, &turn);
    assert!(line.contains("2 polls") && line.contains("64%"), "{line}");
}
