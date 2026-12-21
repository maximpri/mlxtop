// SPDX-License-Identifier: MIT
use super::*;
use std::time::{Duration, SystemTime};
#[test]
fn wrapping_fits_cells_and_preserves_long_words() {
    let text = vec![
        "Some context with a verylongendpointwithoutspaces".into(),
        String::new(),
        "大きいGPU 🙂 status".into(),
    ];
    for width in [12, 24, 80] {
        let lines = wrapped(&text, width);
        assert!(lines.iter().all(|line| line.width() <= width));
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(joined.contains("verylongendpointwithoutspaces"));
    }
}

#[test]
fn diagnostics_navigation_scrolls_without_changing_charts_or_polling() {
    use crate::test_support::*;
    use crate::tests::{populate_dashboard_fixture, render_app, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.current.runtime.provider = Some("Ollama".into());
    let press = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    press(&mut app, KeyCode::Char('d'));
    for (w, h) in [(80, 24), (120, 40), (180, 50)] {
        let screen = render_app(&app, w, h);
        assert!(screen.contains("diagnostics") && screen.contains("ASSESSMENT"));
        assert!(screen.contains("Endpoint:"));
    }
    render_app(&app, 80, 24);
    let chart = app.charts.focused;
    press(&mut app, KeyCode::End);
    assert!(app.diagnostics_scroll > 0);
    assert!(render_app(&app, 80, 24).contains("record requests"));
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::PageUp);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::PageDown);
    assert_eq!(app.charts.focused, chart);
    press(&mut app, KeyCode::Char('p'));
    assert!(app.paused);
    press(&mut app, KeyCode::Home);
    assert!(render_app(&app, 80, 24).contains("PAUSED"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.tab, 1);
    assert!(!app.diagnostics_open);
    app.top_filtering = true;
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(app.top_filter, "d");
    assert!(!app.diagnostics_open);
    app.top_filtering = false;
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Esc);
    assert!(!app.quit && !app.diagnostics_open);
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('q'));
    assert!(app.quit);
}

#[test]
fn summary_shows_evidence_without_turning_gpu_load_into_a_bottleneck() {
    use crate::tests::{populate_dashboard_fixture, render_app, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.current.gpu_util = Some(99);
    app.collector.current.correlation = Default::default();
    for (w, h) in [(80, 24), (120, 40), (180, 50)] {
        let screen = render_app(&app, w, h);
        assert!(
            screen.contains("✓ Host healthy · learning usual speed"),
            "{screen}"
        );
        // A healthy verdict leaves the numbers to the panels below it.
        assert!(!screen.contains("no bottleneck · GPU 99%"), "{screen}");
        assert!(!screen.contains("GPU busy"));
        assert!(screen.contains("d diagnostics"));
        assert!(
            screen.contains("prompt load")
                && (screen.contains(" paging ") || screen.contains(" swap "))
        );
    }
    app.collector.current.llm_remote = true;
    assert!(render_app(&app, 80, 24).contains("Local host:"));
    assert!(render_app(&app, 80, 24)
        .contains("Remote inference is not correlated with local hardware."));
    app.collector.current.pressure = "RED".into();
    assert!(render_app(&app, 80, 24).contains("Local host: Memory bottleneck"));
}

#[test]
fn advice_that_does_not_fit_ends_at_a_word() {
    assert_eq!(fit_words("close other apps", 40), "close other apps");
    assert_eq!(
        fit_words("The model no longer fits in RAM: close other apps", 34),
        "The model no longer fits in RAM…"
    );
    assert_eq!(fit_words("unbreakable", 4), "…");
}

#[test]
fn long_prefill_with_only_historical_rates_explains_the_wait_before_first_token() {
    use crate::tests::{populate_dashboard_fixture, render_app, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let sample = &mut app.collector.current;
    sample.llm_status = "prefilling".into();
    sample.llm_generation_tps_live = false;
    sample.llm_prefill_tps = Some(4230.7);
    sample.llm_prefill_tps_live = false;
    sample.gpu_util = Some(100);
    let mut request = app
        .collector
        .request_history
        .entries
        .back()
        .unwrap()
        .usage
        .clone();
    request.prompt = 31_803;
    request.prefilled = Some(29_696);
    request.completed = false;
    request.queued = false;
    sample.llm_requests = vec![request];
    let screen = render_app(&app, 170, 42);
    assert!(
        screen.contains("Reading prompt · before first token"),
        "{screen}"
    );
    assert!(screen
        .contains("2,107 prompt tokens left · no requests waiting · prefill speed not reported"));
    assert!(!screen.contains("Prefill slowed"));
}

#[test]
fn an_idle_engine_reporting_live_zero_rates_is_not_reading_a_prompt() {
    use crate::diagnosis::assess_overview;
    // The 2026-12-06 demo: Splash idle, its prefill and decode rates live at
    // 0, no request listed. The verdict had kept `Reading prompt + generating
    // · before first token` with the header saying idle.
    let mut app = two_sessions_with(&[]);
    let sample = &mut app.collector.current;
    sample.llm_provider = "Splash".into();
    sample.llm_status = "idle".into();
    sample.llm_active_requests = Some(0);
    sample.llm_prefill_tps = Some(0.0);
    sample.llm_prefill_tps_live = true;
    sample.llm_generation_tps = Some(0.0);
    sample.llm_generation_tps_live = true;
    let finding = assess_overview(&app.collector);
    assert!(
        !finding.title.contains("Reading prompt"),
        "{}",
        finding.title
    );
    assert!(
        !finding.next.contains("Awaiting prompt size"),
        "{}",
        finding.next
    );
    // A live prefill rate above zero is a prompt being read.
    app.collector.current.llm_prefill_tps = Some(1225.3);
    let finding = assess_overview(&app.collector);
    assert!(
        finding.title.starts_with("Reading prompt"),
        "{}",
        finding.title
    );
}

/// An app whose server has two sessions: A's and B's first requests done,
/// and their next ones in the server as `now` lists them (id, prompt,
/// tokens of the prompt read or `None` once answering, seconds stalled).
fn two_sessions_with(now: &[(&str, u64, Option<u64>, f64)]) -> crate::app::App {
    use crate::domain::{RequestUsage, TelemetrySource};
    use crate::tests::{populate_dashboard_fixture, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let at = |second: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + second);
    let request = |id: &str, prompt: u64, read: Option<u64>, second: u64| RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt,
        prefilled: read,
        output: read.is_none().then_some(120),
        observed_at: Some(at(second)),
        ..RequestUsage::default()
    };
    let mut history = crate::request_history::History::default();
    history.observe(&[request("a1", 60_000, None, 0)]);
    history.observe(&[request("b1", 9_000, None, 10)]);
    let mut listed = Vec::new();
    for (id, prompt, read, stalled) in now {
        let usage = request(id, *prompt, *read, 20);
        history.observe(std::slice::from_ref(&usage));
        let entry = history.entries.back_mut().unwrap();
        entry.timing.stalled = *stalled;
        entry.still = *stalled;
        listed.push(usage);
    }
    app.collector.request_history = history;
    let sample = &mut app.collector.current;
    sample.correlation = Default::default();
    sample.llm_source = TelemetrySource::Live;
    sample.llm_provider = "oMLX".into();
    sample.llm_model = "m".into();
    sample.llm_status = "prefilling".into();
    sample.llm_generation_tps_live = false;
    sample.llm_prefill_tps_live = false;
    sample.llm_waiting_requests = Some(0);
    sample.llm_active_requests = Some(listed.len() as u64);
    sample.llm_observed_at = Some(at(100));
    sample.llm_requests = listed;
    app
}

#[test]
fn a_request_that_waited_ten_seconds_for_its_first_token_is_the_verdict() {
    use crate::diagnosis::{assess_overview, Verdict};
    use crate::tests::render_app;
    // A's next request has sat in its prompt phase for 68 s with nothing
    // read, while B's answer is written.
    let app = two_sessions_with(&[("a2", 63_900, Some(0), 68.0), ("b2", 9_100, None, 0.0)]);
    let finding = assess_overview(&app.collector);
    assert_eq!(finding.verdict, Verdict::FirstTokenWait);
    assert_eq!(finding.tone, Tone::Yellow);
    assert!(finding.actionable);
    assert_eq!(finding.title, "Waiting for first token · #3 1m 8s");
    assert_eq!(
        finding.evidence,
        "1 prompt waiting while 1 answer is written"
    );
    assert_eq!(finding.next, "Fewer requests at once shortens the wait.");
    // On screen: the warning's icon, and the step as a step.
    let screen = render_app(&app, 170, 42);
    assert!(
        screen.contains("▲ Waiting for first token · #3 1m 8s · 1 prompt waiting while 1 answer"),
        "{screen}"
    );
    assert!(
        screen.contains("→ Fewer requests at once shortens the wait."),
        "{screen}"
    );
    assert!(!screen.contains("Reading prompt"), "{screen}");
    assert!(!screen.contains("no requests waiting"), "{screen}");
}

#[test]
fn with_nothing_read_or_written_the_wait_says_what_the_machine_shows() {
    use crate::diagnosis::assess_overview;
    // Three prompts waiting, none read, no answer: the GPU idle and the
    // runtime reading from disk, as the owner's server did with five
    // sessions. What is seen is said; no cause is claimed.
    let mut app = two_sessions_with(&[
        ("a2", 63_900, Some(0), 68.0),
        ("b2", 9_100, Some(0), 66.0),
        ("c1", 0, Some(0), 12.0),
    ]);
    app.collector.current.gpu_util = Some(0);
    app.collector.current.disk.read = Some(36 * 1024 * 1024);
    let finding = assess_overview(&app.collector);
    assert_eq!(
        finding.title,
        "Waiting for first token · #3 1m 8s · #4 1m 6s · #5 12s"
    );
    assert_eq!(finding.evidence, "3 prompts waiting · none being read");
    assert_eq!(
        finding.next,
        "The GPU is idle while the runtime reads 36.0 MiB/s from disk. Fewer requests at once shortens the wait."
    );
    // A busy GPU is not said to be idle.
    app.collector.current.gpu_util = Some(96);
    assert_eq!(
        assess_overview(&app.collector).next,
        "Fewer requests at once shortens the wait."
    );
    // More than three waiting: the longest three, and how many more.
    let app = two_sessions_with(&[
        ("a2", 63_900, Some(0), 68.0),
        ("b2", 9_100, Some(0), 66.0),
        ("c1", 0, Some(0), 12.0),
        ("d1", 0, Some(0), 11.0),
    ]);
    assert!(
        assess_overview(&app.collector)
            .title
            .ends_with("· #5 12s · +1"),
        "{}",
        assess_overview(&app.collector).title
    );
}

#[test]
fn a_short_wait_or_a_prompt_being_read_is_not_the_wait_verdict() {
    use crate::diagnosis::{assess_overview, Verdict};
    // Seven seconds with nothing read: waiting, but not yet news. The
    // reading line stays, without claiming that nothing waits.
    let app = two_sessions_with(&[("a2", 63_900, Some(0), 7.0), ("b2", 9_100, None, 0.0)]);
    let finding = assess_overview(&app.collector);
    assert_ne!(finding.verdict, Verdict::FirstTokenWait);
    assert!(finding.title.starts_with("Reading prompt + generating"));
    assert!(
        !finding.next.contains("no requests waiting"),
        "{}",
        finding.next
    );
    assert!(finding.next.contains("prefill speed not reported"));
    // A long prompt that is being read is not waiting, however long.
    let mut app = two_sessions_with(&[("a2", 63_900, Some(40_000), 0.0)]);
    app.collector
        .request_history
        .entries
        .back_mut()
        .unwrap()
        .timing
        .prefill = 90.0;
    let finding = assess_overview(&app.collector);
    assert_ne!(finding.verdict, Verdict::FirstTokenWait);
    assert!(
        finding.next.contains("no requests waiting"),
        "{}",
        finding.next
    );
}

#[test]
fn a_warning_keeps_the_line_over_a_first_token_wait() {
    use crate::diagnosis::{assess_overview, Verdict};
    let mut app = two_sessions_with(&[("a2", 63_900, Some(0), 68.0)]);
    app.collector.current.pressure = "RED".into();
    let finding = assess_overview(&app.collector);
    assert_eq!(finding.verdict, Verdict::MemoryBottleneck);
}

#[test]
fn a_lone_request_waiting_is_not_told_to_run_fewer_sessions() {
    use crate::diagnosis::assess_overview;
    use crate::tests::{populate_dashboard_fixture, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let usage = crate::domain::RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "only".into(),
        prompt: 30_000,
        prefilled: Some(0),
        observed_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
        ..Default::default()
    };
    let mut history = crate::request_history::History::default();
    history.observe(std::slice::from_ref(&usage));
    let entry = history.entries.back_mut().unwrap();
    entry.timing.stalled = 25.0;
    entry.still = 25.0;
    app.collector.request_history = history;
    let sample = &mut app.collector.current;
    sample.correlation = Default::default();
    sample.llm_source = crate::domain::TelemetrySource::Live;
    sample.llm_status = "prefilling".into();
    sample.llm_requests = vec![usage];
    let finding = assess_overview(&app.collector);
    // One conversation: its request by number, and no advice about others.
    assert_eq!(finding.title, "Waiting for first token · #1 25s");
    assert_eq!(finding.evidence, "1 prompt waiting · none being read");
    assert_eq!(finding.next, "Check the runtime's log if it repeats.");
}

/// Sessions sharing one model as the owner's server showed them, through
/// the collector as a live server would feed it: A's and C's requests sit
/// in the prompt phase with nothing read while B answers. The verdict, the
/// sessions panel and the Journal all say waiting, none of them reading.
#[test]
fn the_overview_says_who_waits_for_a_first_token_on_every_panel() {
    use crate::domain::RequestUsage;
    use crate::test_support::{offline_config, FakeHost};
    use crate::tests::{populate_dashboard_fixture, render_app, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let mut base = app.collector.current.clone();
    base.correlation = Default::default();
    base.llm_status = "generating".into();
    base.llm_waiting_requests = Some(0);
    base.llm_prefill_tps_live = false;
    // In the prompt phase with `read` tokens read, or answering.
    let request = |id: &str, prompt: u64, read: Option<u64>| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prompt,
        output: read.is_none().then_some(120),
        prefilled: read,
        ..RequestUsage::default()
    };
    let mut steps: Vec<Vec<RequestUsage>> = Vec::new();
    // A's first turn, then B's, with a side call beside it.
    steps.extend((0..8).map(|_| vec![request("a1", 62_500, None)]));
    steps.extend((0..2).map(|read| {
        vec![
            request("a1", 62_500, None),
            request("b1", 8_400, Some(4_200 * (read + 1))),
        ]
    }));
    steps.extend((0..10).map(|_| vec![request("b1", 8_400, None)]));
    steps.extend((0..3).map(|_| vec![request("b1", 8_400, None), request("t1", 626, None)]));
    // A's next request arrives and sits at zero tokens read: beside B's
    // answer, then beside C's request, which waits too, then beside B's
    // next answer. Seventy seconds for A, forty-five for C.
    let waiting = |id: &str, prompt: u64| request(id, prompt, Some(0));
    steps.extend((0..25).map(|_| vec![waiting("a2", 63_947), request("b1", 8_400, None)]));
    steps.extend((0..25).map(|_| vec![waiting("a2", 63_947), waiting("c1", 5_000)]));
    steps.extend((0..21).map(|_| {
        vec![
            waiting("a2", 63_947),
            waiting("c1", 5_000),
            request("b2", 9_092, None),
        ]
    }));
    let mut collector = crate::collector::Collector::with_host(
        600,
        offline_config(),
        Box::new(FakeHost::default()),
        crate::host::Platform::MacOs,
        None,
    );
    let start = SystemTime::now() - Duration::from_secs(steps.len() as u64);
    let mut previous: Option<crate::domain::Sample> = None;
    for (second, requests) in steps.into_iter().enumerate() {
        let mut sample = base.clone();
        let at = start + Duration::from_secs(second as u64);
        sample.llm_observed_at = Some(at);
        sample.llm_active_requests = Some(requests.len() as u64);
        sample.llm_requests = requests
            .into_iter()
            .map(|mut request| {
                request.observed_at = Some(at);
                request
            })
            .collect();
        collector.record_journal_events(previous.as_ref(), &sample);
        previous = Some(sample);
    }
    app.collector.request_history = collector.view.request_history.clone();
    app.collector.operator_history = collector.view.operator_history.clone();
    app.collector.signals = collector.view.signals.clone();
    app.collector.current = previous.unwrap();
    let screen = render_app(&app, 180, 42);
    if let Some(path) = std::env::var_os("MLXTOP_RENDER_OUT") {
        std::fs::write(path, &screen).unwrap();
    }
    // The verdict: who waits and for how long, and what is being done.
    assert!(
        screen.contains("▲ Waiting for first token · #4 1m 10s · #5 45s"),
        "{screen}"
    );
    assert!(
        screen.contains("→ Fewer requests at once shortens the wait."),
        "{screen}"
    );
    // The unified requests panel: live generating + waiting requests, no guessed session letters.
    for words in [
        "3 active · 2 waiting for first token",
        "0 queued",
        "● GEN",
        "○ WAITING",
        "waiting 1m 10s",
        "waiting 45s",
    ] {
        assert!(screen.contains(words), "missing {words}\n{screen}");
    }
    assert!(!screen.contains("reading prompt"), "{screen}");
    // The Journal told it once, when A had waited ten seconds.
    let told: Vec<&str> = collector
        .view
        .signals
        .iter()
        .filter(|event| event.state == "FIRST TOKEN")
        .map(|event| event.summary.as_str())
        .collect();
    assert_eq!(told, ["1 request waiting · longest #4 10s"]);
    assert!(screen.contains("FIRST TOKEN"), "{screen}");
}

#[test]
fn a_model_read_from_disk_while_it_answers_is_named_with_both_speeds() {
    use crate::diagnosis::{assess_overview, Verdict};
    use crate::domain::DecodeRead;
    use crate::tests::{populate_dashboard_fixture, test_app};
    let answering = |reads: &[(f64, bool)]| {
        let mut app = test_app(0);
        populate_dashboard_fixture(&mut app);
        let sample = &mut app.collector.current;
        sample.correlation = Default::default();
        sample.llm_source = crate::domain::TelemetrySource::Live;
        sample.llm_status = "generating".into();
        sample.llm_generation_tps = Some(118.0);
        sample.llm_generation_tps_live = true;
        sample.llm_requests.clear();
        app.collector.request_history = Default::default();
        app.collector.decode_reads = reads
            .iter()
            .map(|(speed, from_disk)| DecodeRead {
                speed: *speed,
                from_disk: *from_disk,
                from_table: false,
            })
            .collect();
        app
    };
    // The owner's server: three answering seconds in four read weights from
    // disk, at 118 tok/s against 172 without.
    let mut reads = vec![(118.0, true); 30];
    reads.extend(vec![(172.0, false); 10]);
    let app = answering(&reads);
    let finding = assess_overview(&app.collector);
    assert_eq!(finding.verdict, Verdict::WeightsFromDisk);
    assert_eq!(
        finding.title,
        "Weights read from disk while answering · 118 vs 172 tok/s"
    );
    assert_eq!(finding.evidence, "75% of answering time");
    assert!(finding.actionable && finding.next.contains("does not all fit in memory"));

    // Reads that cost no speed are not a bottleneck.
    let mut even = vec![(165.0, true); 30];
    even.extend(vec![(172.0, false); 10]);
    assert_ne!(
        assess_overview(&answering(&even).collector).verdict,
        Verdict::WeightsFromDisk
    );
    // Nor a minority of the answering time.
    let mut rare = vec![(118.0, true); 10];
    rare.extend(vec![(172.0, false); 30]);
    assert_ne!(
        assess_overview(&answering(&rare).collector).verdict,
        Verdict::WeightsFromDisk
    );
    // Not while nothing is answering.
    let mut idle = answering(&reads);
    idle.collector.current.llm_generation_tps_live = false;
    assert_ne!(
        assess_overview(&idle.collector).verdict,
        Verdict::WeightsFromDisk
    );
    // A warning keeps the line.
    let mut pressed = answering(&reads);
    pressed.collector.current.pressure = "RED".into();
    assert_eq!(
        assess_overview(&pressed.collector).verdict,
        Verdict::MemoryBottleneck
    );
}

#[test]
fn a_memory_verdict_names_the_room_left_and_the_prompt_being_read() {
    use crate::diagnosis::{assess_overview, Verdict};
    use crate::tests::{populate_dashboard_fixture, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let sample = &mut app.collector.current;
    sample.correlation = Default::default();
    sample.pressure = "YELLOW".into();
    sample.impact = "MEMORY STRESS".into();
    sample.llm_requests = vec![crate::domain::RequestUsage {
        provider: sample.llm_provider.clone(),
        model: sample.llm_model.clone(),
        id: "max".into(),
        prompt: 261_889,
        prefilled: Some(225_280),
        ..Default::default()
    }];
    let finding = assess_overview(&app.collector);
    assert_eq!(finding.verdict, Verdict::MemoryStress);
    // What models have left, as the memory panel says it.
    let room = app.collector.current.memory_use_label();
    assert!(finding.next.starts_with(&room), "{}", finding.next);
    assert!(
        finding.next.contains("a 261.9k prompt is being read"),
        "{}",
        finding.next
    );
    assert!(
        !finding.next.contains("stop unused models"),
        "{}",
        finding.next
    );
    // With no prompt in hand: the room, and the steps that apply.
    app.collector.current.llm_requests.clear();
    let finding = assess_overview(&app.collector);
    assert!(
        finding.next.contains("quitting other apps"),
        "{}",
        finding.next
    );
}

#[test]
fn shared_prompts_with_zero_waiting_report_read_at_once() {
    use crate::diagnosis::{assess_overview, Verdict};
    use crate::domain::{RequestUsage, TelemetrySource};
    use crate::tests::{populate_dashboard_fixture, test_app};
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let request = |id: &str| RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt: 50_000,
        cached: Some(0),
        prefilled: Some(4_000),
        ..RequestUsage::default()
    };
    let sample = &mut app.collector.current;
    sample.correlation = Default::default();
    sample.llm_source = TelemetrySource::Live;
    sample.llm_status = "prefilling".into();
    sample.llm_provider = "oMLX".into();
    sample.llm_model = "m".into();
    sample.llm_requests = vec![request("1"), request("2")];
    app.collector.request_history = Default::default();
    app.collector.request_history.observe(&sample.llm_requests);
    // Mark both entries as sharing the model with slow first-token estimates,
    // without being queued or stalled.
    for entry in &mut app.collector.request_history.entries {
        entry.timing.prefill = 12.0;
        entry.alone = Some(4.0);
        entry.still = 0.0;
    }
    let finding = assess_overview(&app.collector);
    assert_eq!(finding.verdict, Verdict::FirstTokenWait);
    assert_eq!(finding.evidence, "2 prompts read at once");
}
