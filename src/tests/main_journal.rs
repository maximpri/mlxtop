// SPDX-License-Identifier: MIT
//! The Journal and alarms: what is written, and when.
use super::*;

#[test]
fn critical_host_conditions_drive_alerts_but_gpu_usage_does_not() {
    assert!(is_critical_state("SWAP THRASHING"));
    assert!(is_critical_state("HEAVY PAGING"));
    assert!(is_critical_state("PAGE-IN RECOVERY"));
    assert!(!is_critical_state("PAGING ACTIVE"));
    assert!(!is_critical_state("WATCH PAGING"));
    assert!(is_critical_state("MEMORY BOTTLENECK"));
    assert!(!is_critical_state("GPU BUSY"));
    assert!(!is_critical_state("THERMAL LIMIT"));
    assert!(!is_critical_state("LLM READY"));
    assert!(!is_critical_state(""));
}

#[test]
fn alarms_off_never_rings_or_raises_the_banner() {
    let (mut app, views) = test_app_with_sender(0);
    app.alarms = false;
    let mut critical = view_with_impact("HEAVY PAGING", "12:00:00");
    critical.current.pressure = "RED".into();
    views.send(critical).unwrap();
    app.tick();
    assert_eq!(app.alert_bells, 0);
    assert!(app.alert.is_none());
    assert_eq!(
        app.collector.current.impact, "HEAVY PAGING",
        "the reading itself still arrives"
    );
}

#[test]
fn critical_memory_alarm_survives_missing_counters_and_acknowledgment() {
    let (mut app, views) = test_app_with_sender(0);
    for utilization in [80, 99, 100] {
        let mut view = view_with_impact("GPU BUSY", "12:00:00");
        view.current.gpu_util = Some(utilization);
        views.send(view).unwrap();
        app.tick();
    }
    assert_eq!(app.alert_bells, 0);
    let mut critical = view_with_impact("DATA LIMITED", "12:00:01");
    critical.current.pressure = "RED".into();
    views.send(critical.clone()).unwrap();
    app.tick();
    assert_eq!(app.alert_bells, 1);
    assert_eq!(app.alert.as_ref().unwrap().state, "MEMORY BOTTLENECK");
    app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
    views
        .send(view_with_impact("DATA LIMITED", "12:00:02"))
        .unwrap();
    views.send(critical.clone()).unwrap();
    app.tick();
    assert_eq!(app.alert_bells, 1);
    assert!(app.alert.is_none());
    // Recovery takes three calm samples.
    for second in 3..6 {
        views
            .send(view_with_impact("GPU BUSY", &format!("12:00:0{second}")))
            .unwrap();
    }
    views.send(critical).unwrap();
    app.tick();
    assert_eq!(app.alert_bells, 2);
}

#[test]
fn paging_alert_banner_shows_until_acknowledged_or_reset() {
    let (mut app, views) = test_app_with_sender(0);
    app.collector.current.impact = "LLM READY".into();
    views
        .send(view_with_impact("HEAVY PAGING", "00:52:54"))
        .expect("test channel should accept views");
    app.tick();
    assert!(app.alert.is_some());

    let rendered = render_app(&app, 180, 50);
    assert!(rendered.contains("⚠ HEAVY PAGING"));
    assert!(rendered.contains("a acknowledge"));

    app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
    assert!(app.alert.is_none());
    let rendered = render_app(&app, 180, 50);
    assert!(!rendered.contains("⚠ HEAVY PAGING"));

    // A fresh episode after recovery (three calm samples) raises again;
    // reset retires it.
    for second in 55..58 {
        views
            .send(view_with_impact("LLM READY", &format!("00:52:{second}")))
            .expect("test channel should accept views");
        app.tick();
    }
    views
        .send(view_with_impact("SWAP THRASHING", "00:52:58"))
        .expect("test channel should accept views");
    app.tick();
    assert_eq!(app.alert_bells, 2);
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    assert!(app.alert.is_none());
    let rendered = render_app(&app, 180, 50);
    assert!(!rendered.contains("⚠ SWAP THRASHING"));
}

#[test]
fn paging_alert_survives_a_quiet_sample_while_paging_persists() {
    // A momentary 0 B/s sample inside an aggressive episode is normal
    // churn noise; the episode ends only when the classifier leaves the
    // aggressive states, so the alert must not flap on a single dip.
    let (mut app, views) = test_app_with_sender(0);
    app.collector.current.impact = "WATCH PAGING".into();
    views
        .send(view_with_impact("PAGE-IN RECOVERY", "00:52:54"))
        .expect("test channel should accept views");
    app.tick();
    assert!(app.alert.is_some());
    assert_eq!(app.alert_bells, 1);
}

#[test]
fn prompt_counts_are_visible_and_request_events_use_the_llm_filter() {
    let mut app = test_app(0);
    app.collector.current.llm_prompt_tokens = Some(32768);
    for (width, height) in [(80, 24), (100, 40), (180, 50)] {
        let rendered = render_app(&app, width, height);
        assert!(
            rendered.contains("prompt 32.8k"),
            "prompt missing at {width}x{height}"
        );
    }
    assert!(JournalFilter::Llm.matches(EventKind::from_state("PROMPT")));
    let reported = Sample {
        llm_source: TelemetrySource::Report,
        llm_generation_tps: Some(30.0),
        ..Sample::default()
    };
    assert!(llm_generation_rate_label(&reported).starts_with("last gen"));
    assert_eq!(chart_rate_value(&reported, ChartMetric::Generation), None);
}

#[test]
fn overview_journal_retains_three_recent_events_at_screenshot_size() {
    let mut app = test_app(0);
    for index in 0..12 {
        app.collector.signals.push_back(SignalEvent {
            time: format!("12:00:{index:02}"),
            recorded_at: SystemTime::now(),
            kind: EventKind::Llm,
            state: "PROMPT".into(),
            summary: format!("Event {index:02} · request observed"),
            tone: Tone::Cyan,
            preview: true,
            conversation: None,
            request: None,
        });
    }
    let screen = render_app(&app, 170, 42);
    for index in 8..12 {
        assert!(screen.contains(&format!("Event {index:02}")), "{screen}");
    }
    // Four rows: the preview shows changes and the requests that stand
    // out, so throughput gets the rest.
    assert!(!screen.contains("Event 07"), "capacity is four event rows");
    assert!(screen.find("Event 11") < screen.find("Event 09"));
    assert!(screen.contains("3 full journal"));
    let compact = render_app(&app, 80, 24);
    assert!(
        !compact.contains("Event 11"),
        "compact Overview uses the journal preview space for the assessment"
    );
    assert!(compact.contains("? help · q quit"));
}

#[test]
fn recent_journal_wraps_messages_without_overwriting_the_next_event() {
    let mut app = test_app(0);
    let long_summary = "Process footprint increased while a request was running; memory pressure stayed normal and throughput recovered after the request completed. ".repeat(3);
    for (time, summary) in [
        ("12:00:00", "older event".into()),
        ("12:00:01", long_summary),
    ] {
        app.collector.signals.push_back(SignalEvent {
            time: time.into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::Llm,
            state: "LLM READY".into(),
            summary,
            tone: Tone::Green,
            preview: true,
            conversation: None,
            request: None,
        });
    }
    let screen = render_view(80, 6, |frame| app.draw_signal_log(frame, frame.area()));
    let lines: Vec<_> = screen.lines().collect();
    assert!(lines[1].contains("12:00:01"));
    assert!(lines[1].contains("Process footprint"));
    assert!(
        lines[2].contains("…"),
        "long messages are explicitly shortened"
    );
    assert!(
        !lines[2].contains("LLM READY"),
        "continuation keeps the timestamp/state columns clear"
    );
    assert!(lines[3].contains("12:00:00"));
    assert!(lines[3].contains("older event"));
    assert!(lines[5].contains(" 2 events "));
}

#[test]
fn recent_journal_keeps_two_event_rows_after_header_compaction() {
    let mut app = test_app(0);
    app.collector.signals = VecDeque::from([
        SignalEvent {
            time: "12:00:00".into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::Llm,
            state: "LLM".into(),
            summary: "request started".into(),
            tone: Tone::Cyan,
            preview: true,
            conversation: None,
            request: None,
        },
        SignalEvent {
            time: "12:00:01".into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::Gpu,
            state: "GPU".into(),
            summary: "compute burst started".into(),
            tone: Tone::Yellow,
            preview: true,
            conversation: None,
            request: None,
        },
    ]);
    let rendered = render_app(&app, 180, 50);
    assert!(rendered.contains("request started"));
    assert!(rendered.contains("compute burst started"));
    assert!(!rendered.contains("Live · sampling system counters"));
}

#[test]
fn journal_filters_use_structured_event_kinds() {
    assert!(JournalFilter::Llm.matches(EventKind::Llm));
    assert!(JournalFilter::Llm.matches(EventKind::Queue));
    assert!(!JournalFilter::Llm.matches(EventKind::Gpu));
    assert!(JournalFilter::Paging.matches(EventKind::Paging));
}

#[test]
fn overview_review_fixes_keep_one_reading_per_fact_and_identity_during_alarms() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);

    // The live request speed equals the generation headline, so it appears once;
    // a different per-request speed (concurrency) is still shown.
    let screen = render_app(&app, 120, 40);
    assert_eq!(screen.matches("live 35.5 tok/s").count(), 1, "{screen}");
    assert!(screen.contains("Healthy · no bottleneck"), "{screen}");
    assert!(screen.contains("pressure normal"));
    app.collector.current.llm_generation_tps = Some(50.0);
    let shared = render_view(120, 9, |frame| {
        app.draw_unified_requests_chart(frame, frame.area())
    });
    assert!(shared.contains("out 1,200"), "{shared}");
    assert_eq!(shared.matches("35.5 tok/s").count(), 1, "{shared}");
    app.collector.current.llm_generation_tps = Some(35.5);

    // Full view names fit at the minimum width; narrow charts keep units.
    let narrow = render_app(&app, 80, 24);
    for label in [
        "1 Overview",
        "3 Journal",
        "35.5 tok/s",
        "decoding",
        "17.2 / 36.0 GiB",
    ] {
        assert!(narrow.contains(label), "missing {label}\n{narrow}");
    }
    assert!(!narrow.contains("int 64%"));

    // Tall terminals give surplus rows to requests, not throughput.
    render_app(&app, 220, 56);
    let regions = app.charts.regions.borrow().clone();
    let height = |chart| {
        regions
            .iter()
            .find(|(id, _)| *id == chart)
            .unwrap()
            .1
            .height
    };
    // Tall terminals spend extra rows on throughput; the host row and
    // prompt load stop at their ceilings.
    assert!(height(Chart::Generation) >= 12);
    assert!(height(Chart::Prompt) <= 14);
    assert!(height(Chart::Memory) <= 16);

    // An alarm replaces the assessment rows, never SYSINFO's identity and age.
    app.alert = Some(ActiveAlert {
        state: "MEMORY BOTTLENECK".into(),
        summary: "Critical memory pressure".into(),
        time: "16:30:52".into(),
    });
    let alarm = render_app(&app, 120, 40);
    for label in [
        "Qwen3.8-27B-oQ4e-mtp",
        "Qwen3.8-27B-oQ4e-mtp",
        "live",
        "⚠ MEMORY BOTTLENECK",
        "a acknowledge",
    ] {
        assert!(alarm.contains(label), "missing {label}\n{alarm}");
    }
    assert!(!alarm.contains("Healthy"));
    app.diagnostics_open = true;
    assert!(render_app(&app, 120, 40).contains("a acknowledge"));
    app.diagnostics_open = false;
    app.tab = 1;
    assert!(render_app(&app, 120, 40).contains("⚠ MEMORY BOTTLENECK"));
    app.tab = 0;
    app.alert = None;

    // Compact swap uses the assessment's warning threshold for "active".
    for (rate, label) in [
        (4_096, "Light swapping · below warning"),
        (2 * 1024 * 1024, "Watch swapping"),
        (4 * 1024 * 1024, "Swapping"),
    ] {
        let mut history = VecDeque::new();
        push_history_with_tone(&mut history, Some(rate), Tone::Green, 10);
        let screen = render_view(40, 5, |frame| {
            app.render_indicator_chart(frame, frame.area(), "paging", &history, ChartMetric::Swap)
        });
        assert!(screen.contains(label), "missing {label}\n{screen}");
    }
}

#[test]
fn a_request_reported_again_as_it_finishes_gets_one_row_by_its_name() {
    // Splash lists a request while it runs, then reports it once more,
    // finished, in the poll after it leaves the engine. The owner's journal
    // read `PROMPT 967 · 119.9k prompt · 390 out` and then
    // `DONE H·500 119.9k prompt · 390 out`: one request, twice, the first
    // under the runtime's id.
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let idle = Sample {
        impact: "LLM READY".into(),
        llm_status: "idle".into(),
        llm_provider: "oMLX".into(),
        llm_model: "Qwen3.8-27B-oQ4e-mtp".into(),
        llm_source: TelemetrySource::Live,
        llm_active_requests: Some(0),
        ..Sample::default()
    };
    let mut running = decoding(11, 50.0, 300, 0.0, 99);
    running.impact = "GPU BUSY".into();
    running.llm_requests[0].id = "967".into();
    let mut finished = decoding(12, 50.0, 390, 0.0, 99);
    finished.impact = "GPU BUSY".into();
    finished.llm_active_requests = Some(0);
    finished.llm_requests[0].id = "967".into();
    finished.llm_requests[0].completed = true;
    let samples = [idle.clone(), running, finished, idle];
    for pair in samples.windows(2) {
        collector.record_journal_events(Some(&pair[0]), &pair[1]);
    }
    let rows: Vec<String> = collector
        .signals
        .iter()
        .filter(|event| matches!(event.state.as_str(), "PROMPT" | "DONE"))
        .map(|event| format!("{} {}", event.state, event.summary))
        .collect();
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert!(rows[0].starts_with("DONE #1"), "{rows:#?}");
    assert!(
        rows[0].contains("390 out"),
        "the finished record's output: {rows:#?}"
    );
    assert!(!rows[0].contains("967"), "{rows:#?}");
    // The row carries its numbers too, for the bars a wide Journal draws.
    let marks = collector
        .signals
        .iter()
        .find(|event| event.state == "DONE")
        .and_then(|event| event.request.clone())
        .expect("a finished request's row has its numbers");
    assert_eq!(
        (marks.name.as_str(), marks.tail.as_str()),
        ("#1", "390 out")
    );
    assert!(rows[0].contains(&format!("{} prompt", compact_tokens(marks.prompt))));
}

#[test]
fn the_journal_has_one_row_for_each_request_when_it_ends() {
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let idle = Sample {
        impact: "LLM READY".into(),
        llm_status: "idle".into(),
        llm_generation_tps: Some(55.1),
        llm_provider: "oMLX".into(),
        llm_model: "Qwen3.8-27B-oQ4e-mtp".into(),
        llm_source: TelemetrySource::Live,
        gpu_util: Some(2),
        llm_active_requests: Some(0),
        ..Sample::default()
    };
    let mut prefill = decoding(11, 0.0, 0, 0.0, 99);
    prefill.impact = "GPU BUSY".into();
    prefill.llm_requests[0].output = None;
    prefill.llm_requests[0].prefilled = Some(67_776);
    let mut generating = decoding(12, 45.0, 1_200, 0.05, 99);
    generating.impact = "GPU BUSY".into();
    let mut second = generating.clone();
    second.llm_observed_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(13));
    second.llm_requests[0].id = "f00baa".into();
    second.llm_requests[0].output = None;
    second.llm_requests[0].prefilled = Some(0);
    let mut queued = second.clone();
    queued.llm_requests[0].id = "c0ffee".into();
    queued.llm_requests[0].queued = true;
    let samples = [
        idle.clone(),
        prefill,
        generating,
        second,
        idle.clone(),
        queued,
        idle,
    ];
    collector.gpu_band = None;
    for pair in samples.windows(2) {
        collector.record_journal_events(Some(&pair[0]), &pair[1]);
    }
    let rows: Vec<String> = collector
        .signals
        .iter()
        .map(|event| format!("{} {}", event.state, event.summary))
        .collect();
    assert_eq!(
        rows,
        // Starting and queued requests are prompt load's and the queue's:
        // a request's one row is written when it ends. One conversation
        // needs no letter: requests carry one once a second session runs.
        [
            "DONE #1    67.8k prompt · 99% cached · 1.2k out",
            "DONE #2    67.8k prompt · 99% cached · no answer seen",
        ],
        "{rows:#?}"
    );
    let conversations: Vec<Option<String>> = collector
        .signals
        .iter()
        .map(|e| e.conversation.clone())
        .collect();
    assert_eq!(conversations, [Some("A".into()), Some("A".into())]);
    // The Overview's recent Journal shows only the one that ended without
    // an answer; the full Journal keeps both.
    let preview: Vec<bool> = collector.signals.iter().map(|e| e.preview).collect();
    assert_eq!(preview, [false, true]);
    assert_eq!(EventKind::from_state("DONE"), EventKind::Llm);

    // Output already reported, a rate and a first-token time end the row.
    let finished = domain::RequestUsage {
        provider: "llama.cpp".into(),
        model: "m".into(),
        id: "r1".into(),
        prompt: 800,
        cached: Some(200),
        output: Some(64),
        completed: true,
        queued: false,
        prefilled: None,
        idle_for: None,
        ttft_ms: Some(310),
        output_tps: Some(41.2),
        observed_at: None,
        tools: None,
        ..domain::RequestUsage::default()
    };
    assert_eq!(
        finished.journal_line(),
        "r1 · 800 prompt · 25% cached · 64 out · 41.2 tok/s · first token 310 ms"
    );
}

#[test]
fn the_journal_says_when_heat_begins_changes_and_ends_once_each() {
    use ThermalLevel::{Heavy, Moderate, Nominal, Trapping};
    let at = |level: Option<ThermalLevel>| {
        let thermal_state = ThermalState {
            level,
            cpu_speed_limit: None,
        };
        Sample {
            thermal: thermal_state.label(),
            thermal_state,
            ..Sample::default()
        }
    };
    // A level that could not be read for a few seconds, with nominal on
    // either side, is not news, nor is Moderate on its own; heat that
    // limits the machine beginning, rising and ending is.
    let samples = [
        at(Some(Nominal)),
        at(None),
        at(Some(Nominal)),
        at(Some(Moderate)),
        at(Some(Heavy)),
        at(Some(Heavy)),
        at(Some(Trapping)),
        at(Some(Nominal)),
    ];
    let mut collector = Collector::with_host(
        200,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    for pair in samples.windows(2) {
        collector.record_journal_events(Some(&pair[0]), &pair[1]);
    }
    let rows: Vec<(String, Tone)> = collector
        .signals
        .iter()
        .filter(|event| event.state == "THERMAL")
        .map(|event| (event.summary.clone(), event.tone))
        .collect();
    assert_eq!(
        rows,
        [
            ("heavy".to_owned(), Tone::Yellow),
            ("trapping".to_owned(), Tone::Yellow),
            ("nominal".to_owned(), Tone::Green),
        ]
    );
}

#[test]
fn a_prefill_too_short_for_a_live_rate_is_charted_when_it_ends() {
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let start = SystemTime::now();
    let request = |prefilled, at| RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "r".into(),
        prompt: 68_598,
        cached: None,
        output: None,
        output_tps: None,
        completed: false,
        queued: false,
        prefilled,
        ttft_ms: None,
        idle_for: None,
        observed_at: Some(start + Duration::from_secs(at)),
        tools: None,
        ..RequestUsage::default()
    };
    // oMLX's own picture: the cache restored 68,416 tokens, 182 were left,
    // and its speed stayed at the zero sentinel.
    let reading = Sample {
        llm_requests: vec![request(Some(68_416), 0)],
        ..Sample::default()
    };
    let answering = Sample {
        llm_requests: vec![request(None, 1)],
        ..Sample::default()
    };
    collector
        .view
        .request_history
        .observe(&reading.llm_requests);
    collector.chart_finished_prefills(None, &reading);
    push_history_with_tone(&mut collector.view.prefill_history, None, Tone::Muted, 60);
    collector
        .view
        .request_history
        .observe(&answering.llm_requests);
    collector.chart_finished_prefills(Some(&reading), &answering);
    // 182 tokens over the second the polls saw it read: 182.0 tok/s.
    assert_eq!(
        collector.view.prefill_history.back().unwrap().value,
        Some(1_820)
    );
    assert_eq!(
        collector.view.prefill_history.back().unwrap().tone,
        Tone::Blue
    );
    assert!(collector.prefill_starts.is_empty());
}

#[test]
fn a_finished_requests_time_lines_up_in_a_column_of_its_own() {
    let request = |id: &str, prompt, cached, output| domain::RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt,
        cached: Some(cached),
        output: Some(output),
        output_tps: None,
        completed: false,
        queued: false,
        prefilled: None,
        ttft_ms: None,
        idle_for: None,
        observed_at: None,
        tools: None,
        ..domain::RequestUsage::default()
    };
    let timing = |prefill, decode| crate::request_history::Timing {
        queued: 0.0,
        prefill,
        decode,
        ..Default::default()
    };
    let long = crate::collector::done_summary(
        &request(
            "5594eacd-1eff-4a30-8139-9a7eb2261976",
            32_800,
            32_144,
            1_400,
        ),
        "#9",
        Some(timing(5.0, 25.0)),
    );
    let short = crate::collector::done_summary(
        &request("bd22ad16-dc51-411a-ae2f-49162e374a90", 3_600, 72, 93),
        "#10",
        Some(timing(98.0, 1.0)),
    );
    assert!(
        long.starts_with("#9    32.8k prompt · 98% cached · 1.4k out"),
        "{long}"
    );
    assert!(
        short.starts_with("#10   3.6k prompt · 2% cached · 93 out"),
        "{short}"
    );
    // The request's number, never the runtime's id, and the times in one
    // column.
    assert!(!long.contains("5594") && !long.contains("1eff"));
    assert_eq!(long.find("prompt 5s"), short.find("prompt 1m 38s"));
}

#[test]
fn the_recent_journal_keeps_a_finished_requests_time_in_its_column() {
    let mut app = test_app(0);
    for (time, summary) in [
        (
            "12:00:00",
            "#13   1.2k prompt · 241 out                         answer 3s",
        ),
        (
            "12:00:01",
            "#14   16.5k prompt · 292 out                        answer 3s",
        ),
    ] {
        app.collector.signals.push_back(SignalEvent {
            time: time.into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::Llm,
            state: "DONE".into(),
            summary: summary.into(),
            tone: Tone::Cyan,
            preview: true,
            conversation: None,
            request: None,
        });
    }
    let screen = render_view(120, 6, |frame| app.draw_signal_log(frame, frame.area()));
    let column = |name: &str| {
        let line = screen.lines().find(|line| line.contains(name)).unwrap();
        line.find("answer 3s")
    };
    // Padding survives: the times line up instead of following each row.
    assert!(screen.contains("241 out     "), "{screen}");
    assert_eq!(column("#13"), column("#14"), "{screen}");
}

#[test]
fn a_finished_request_stands_out_only_when_something_about_it_does() {
    use crate::collector::stands_out;
    use crate::request_history::Timing;
    let done = |output| domain::RequestUsage {
        output,
        prompt: 1_200,
        ..domain::RequestUsage::default()
    };
    let ran = |queued, decode| {
        Some(Timing {
            queued,
            prefill: 0.0,
            decode,
            ..Default::default()
        })
    };
    let usual = [3.0, 2.0, 3.0, 4.0, 3.0];
    // The requests before it did not wait.
    let none = [0.0; 5];
    let answered = done(Some(241));
    // An ordinary request: answered, no wait, near the usual time.
    assert!(!stands_out(&answered, ran(0.0, 3.0), &usual, &none, false));
    // No answer, or ended while reading its prompt.
    assert!(stands_out(&done(None), ran(0.0, 3.0), &usual, &none, false));
    assert!(stands_out(
        &done(Some(0)),
        ran(0.0, 3.0),
        &usual,
        &none,
        false
    ));
    // Waited ten seconds or more for the model, where requests do not
    // usually wait. (Long turns before it, so its total is not the news.)
    let slow = [60.0; 5];
    assert!(stands_out(&answered, ran(10.0, 3.0), &slow, &none, false));
    assert!(!stands_out(&answered, ran(9.0, 3.0), &slow, &none, false));
    // Where sessions share the model and every request waits, a wait like
    // the ones before it is not news; twice as long is.
    let chronic = [30.0, 40.0, 35.0, 30.0, 45.0];
    assert!(!stands_out(
        &answered,
        ran(40.0, 3.0),
        &slow,
        &chronic,
        false
    ));
    assert!(stands_out(
        &answered,
        ran(70.0, 3.0),
        &slow,
        &chronic,
        false
    ));
    // Twice the median of the requests before it, once five are known.
    assert!(stands_out(&answered, ran(0.0, 6.0), &usual, &none, false));
    assert!(!stands_out(&answered, ran(0.0, 5.9), &usual, &none, false));
    assert!(!stands_out(
        &answered,
        ran(0.0, 60.0),
        &usual[..4],
        &none,
        false
    ));
    // Ended during a slowdown.
    assert!(stands_out(&answered, ran(0.0, 3.0), &usual, &none, true));
}

#[test]
fn the_recent_journal_leaves_ordinary_requests_to_the_full_journal() {
    let mut app = test_app(0);
    for (time, state, summary, preview) in [
        ("12:00:00", "LLM READY", "detected oMLX", true),
        ("12:00:01", "DONE", "#1    731 prompt · 152 out", false),
        ("12:00:02", "DONE", "#2    751 prompt · no output", true),
        ("12:00:03", "DONE", "#3    3.0k prompt · 212 out", false),
    ] {
        app.collector.signals.push_back(SignalEvent {
            time: time.into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::Llm,
            state: state.into(),
            summary: summary.into(),
            tone: Tone::Cyan,
            preview,
            conversation: None,
            request: None,
        });
    }
    let recent = render_view(120, 8, |frame| app.draw_signal_log(frame, frame.area()));
    assert!(recent.contains("detected oMLX"), "{recent}");
    assert!(recent.contains("#2    751 prompt"), "{recent}");
    assert!(
        !recent.contains("#1 ") && !recent.contains("#3 "),
        "{recent}"
    );
    assert!(recent.contains("2 events · 2 more requests"), "{recent}");
    let full = render_view(120, 12, |frame| {
        app.draw_journal_events(frame, frame.area())
    });
    for row in ["#1", "#2", "#3", "detected oMLX"] {
        assert!(full.contains(row), "missing {row}\n{full}");
    }
    app.collector.signals.truncate(2);
    let single = render_view(100, 8, |frame| app.draw_signal_log(frame, frame.area()));
    assert!(single.contains("1 event · 1 more request "), "{single}");
    assert_eq!(single.matches("full journal").count(), 1);
}

/// Two interleaved conversations, A growing from 60.0k and B from 9.0k, as
/// the owner's two agent sessions ran: request numbers 1–6 in arrival order.
/// (A request continues the largest context it can, so the larger one comes
/// first: started the other way round, 60.0k would continue 9.0k's chain.)
fn two_sessions() -> crate::request_history::History {
    let mut history = crate::request_history::History::default();
    for (n, prompt) in [60_000u64, 9_000, 61_000, 9_900, 62_500, 14_500]
        .into_iter()
        .enumerate()
    {
        history.observe(&[RequestUsage {
            provider: "Splash".into(),
            model: "m".into(),
            id: format!("r{n}"),
            prompt,
            output: Some(100),
            observed_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(n as u64 * 10)),
            ..RequestUsage::default()
        }]);
    }
    history
}

#[test]
fn a_finished_request_is_named_with_its_session() {
    let history = two_sessions();
    let request = |n: usize| history.entries[n].usage.clone();
    assert_eq!(history.name(&request(0)), "#1");
    assert_eq!(history.name(&request(1)), "#2");
    assert_eq!(history.name(&request(4)), "#5");
    assert_eq!(
        history.conversation_letter(&request(5)).as_deref(),
        Some("B")
    );
    // A side call has no letter and keeps its number alone.
    let mut with_side = history.clone();
    with_side.observe(&[RequestUsage {
        provider: "Splash".into(),
        model: "m".into(),
        id: "title".into(),
        prompt: 626,
        observed_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(70)),
        ..RequestUsage::default()
    }]);
    let side = with_side.entries.back().unwrap().usage.clone();
    assert_eq!(with_side.name(&side), "#7");
}

#[test]
fn a_cache_miss_says_whose_prompt_came_between() {
    let history = two_sessions();
    // A's third request (r4) came after B's 9.9k prompt (r3), sent since
    // A's previous one (r2).
    assert_eq!(
        history.room_taken_before("r4").as_deref(),
        Some("B's 9.9k prompt")
    );
    // A session's first request has nothing before it to lose.
    assert_eq!(history.room_taken_before("r0"), None);
}

#[test]
fn a_request_is_long_against_its_own_session_once_it_has_five() {
    let mut history = crate::request_history::History::default();
    let mut n = 0u64;
    let mut add = |history: &mut crate::request_history::History, prompt: u64, seconds: f64| {
        n += 1;
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(n * 100);
        let usage = RequestUsage {
            provider: "Splash".into(),
            model: "m".into(),
            id: format!("r{n}"),
            prompt,
            output: Some(10),
            observed_at: Some(at),
            ..RequestUsage::default()
        };
        history.observe(std::slice::from_ref(&usage));
        history.entries.back_mut().unwrap().timing.decode = seconds;
        usage
    };
    // Session A takes about 40 s a turn; B about 4 s. A's larger context
    // comes first, so B's starts a session of its own.
    let mut last = None;
    for step in 0..6u64 {
        add(&mut history, 60_000 + step * 1_000, 40.0);
        last = Some(add(&mut history, 10_000 + step * 1_000, 4.0));
    }
    let b = last.unwrap();
    let own = history.conversation_totals(&[], &b);
    assert!(own.iter().all(|total| *total == 4.0), "{own:?}");
    // Mixed in with A's, B's 9 s turn would not be long; against its own
    // 4 s turns it is.
    let mixed = history.finished_totals(&[], &b);
    assert!(mixed.contains(&40.0));
    let timing = crate::request_history::Timing {
        decode: 9.0,
        ..Default::default()
    };
    assert!(crate::collector::stands_out(
        &b,
        Some(timing),
        &own,
        &[],
        false
    ));
    assert!(!crate::collector::stands_out(
        &b,
        Some(timing),
        &mixed,
        &[],
        false
    ));
}

#[test]
fn the_full_journal_filters_by_session_after_the_kinds() {
    let mut app = test_app(0);
    for (state, summary, conversation) in [
        ("DONE", "A·1   9.1k prompt · 100 out", Some("A")),
        ("DONE", "B·2   63.9k prompt · 100 out", Some("B")),
        ("PRESSURE", "pressure normal → warning", None),
        ("DONE", "A·3   10.0k prompt · 100 out", Some("A")),
    ] {
        app.collector.signals.push_back(SignalEvent {
            time: "12:00:00".into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::from_state(state),
            state: state.into(),
            summary: summary.into(),
            tone: Tone::Cyan,
            preview: true,
            conversation: conversation.map(str::to_owned),
            request: None,
        });
    }
    assert_eq!(app.journal_conversations(), ["A", "B"]);
    // f walks the kinds, then each session, then back to all.
    let mut seen = Vec::new();
    for _ in 0..10 {
        app.journal_filter = app.next_journal_filter(true);
        seen.push(app.journal_filter_label());
    }
    assert_eq!(
        &seen[5..10],
        ["SYSTEM", "session A", "session B", "ALL", "LLM"],
        "{seen:?}"
    );
    app.journal_filter = JournalFilter::Conversation(0);
    let rows: Vec<&str> = app
        .filtered_journal_events()
        .iter()
        .map(|event| event.summary.as_str())
        .collect();
    assert_eq!(
        rows,
        [
            "A·1   9.1k prompt · 100 out",
            "A·3   10.0k prompt · 100 out"
        ]
    );
    // [ goes back the same way.
    assert_eq!(app.next_journal_filter(false), JournalFilter::System);
    app.journal_filter = JournalFilter::All;
    assert_eq!(
        app.next_journal_filter(false),
        JournalFilter::Conversation(1)
    );
}

#[test]
fn a_status_or_gpu_load_that_flips_back_within_half_a_minute_stays_out_of_the_preview() {
    use crate::collector::flip_flop_key;
    assert_eq!(
        flip_flop_key("LLM", "status idle → untracked · oMLX"),
        Some("status")
    );
    // GPU BUSY is a state of the host, as the row it replaces was.
    assert_eq!(flip_flop_key("GPU BUSY", "GPU 100% busy"), Some("host"));
    assert_eq!(
        flip_flop_key("GPU", "GPU load eased · 40% busy"),
        Some("gpu")
    );
    assert_eq!(flip_flop_key("LLM", "detected oMLX · m"), None);
    assert_eq!(flip_flop_key("DONE", "status"), None);
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let sample = |status: &str| Sample {
        impact: "LLM READY".into(),
        llm_status: status.into(),
        llm_provider: "oMLX".into(),
        llm_model: "m".into(),
        llm_source: TelemetrySource::Live,
        llm_active_requests: Some(0),
        ..Sample::default()
    };
    // idle → untracked and back within seconds: both rows leave the
    // preview; the full Journal keeps them.
    collector.record_journal_events(Some(&sample("idle")), &sample("untracked"));
    let first = collector.signals.back().unwrap();
    assert!(first.summary.starts_with("status idle → untracked"));
    assert!(first.preview, "a change shows until it reverses");
    collector.record_journal_events(Some(&sample("untracked")), &sample("idle"));
    let statuses: Vec<bool> = collector
        .signals
        .iter()
        .filter(|event| event.summary.starts_with("status "))
        .map(|event| event.preview)
        .collect();
    assert_eq!(statuses, [false, false]);
    // A status that sticks still shows: one row of its kind in 30 s.
    let mut later = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    later.record_journal_events(Some(&sample("idle")), &sample("error"));
    assert!(later.signals.back().unwrap().preview);
}

/// A host state at a second, as the Journal is handed it.
fn host_at(impact: &str, second: u64) -> Sample {
    let compressing = impact == "MEMORY STRESS";
    Sample {
        impact: impact.into(),
        impact_tone: match impact {
            "MEMORY STRESS" => Tone::Yellow,
            "HEAVY PAGING" => Tone::Red,
            _ => Tone::Green,
        },
        compress: if compressing { 60 * MIB } else { 0 },
        decompress: if compressing { 20 * MIB } else { 0 },
        ts: Some((1_000 + second) * 1_000),
        ..Sample::default()
    }
}

fn journal_collector() -> Collector {
    Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    )
}

/// The Journal's rows as `STATE shown` or `STATE hidden` (from the
/// Overview's preview).
fn previews(collector: &Collector) -> Vec<String> {
    collector
        .signals
        .iter()
        .map(|event| {
            format!(
                "{} {}",
                event.state,
                if event.preview { "shown" } else { "hidden" }
            )
        })
        .collect()
}

#[test]
fn a_host_state_that_goes_back_within_half_a_minute_stays_out_of_the_preview() {
    // The owner's server: a second of compression between two ready
    // samples wrote a state row and an LLM READY row into the preview.
    let mut collector = journal_collector();
    let samples = [
        host_at("LLM READY", 0),
        host_at("MEMORY STRESS", 1),
        host_at("LLM READY", 2),
    ];
    collector.record_journal_events(Some(&samples[0]), &samples[1]);
    assert_eq!(previews(&collector), ["MEMORY STRESS shown"]);
    collector.record_journal_events(Some(&samples[1]), &samples[2]);
    assert_eq!(
        previews(&collector),
        ["MEMORY STRESS hidden", "LLM READY hidden"],
        "the full Journal keeps both"
    );
}

#[test]
fn a_return_without_a_row_of_its_own_still_takes_the_excursion_out() {
    // The Journal does not tell a state again within ten samples, so a
    // return to ready soon after the last LLM READY row has no row of its
    // own; the excursion it ends must leave the preview all the same.
    let mut collector = journal_collector();
    let mut previous = host_at("LLM READY", 0);
    let mut feed = |collector: &mut Collector, impact: &str, second: u64| {
        let sample = host_at(impact, second);
        collector.record_journal_events(Some(&previous), &sample);
        previous = sample;
    };
    feed(&mut collector, "MEMORY STRESS", 1);
    feed(&mut collector, "LLM READY", 2);
    // Minutes later, two samples on: a second at the thermal limit.
    feed(&mut collector, "THERMAL LIMIT", 300);
    assert_eq!(
        previews(&collector).last().unwrap(),
        "THERMAL LIMIT shown",
        "a new state is news until it goes back"
    );
    feed(&mut collector, "LLM READY", 301);
    assert_eq!(
        previews(&collector),
        [
            "MEMORY STRESS hidden",
            "LLM READY hidden",
            "THERMAL LIMIT hidden"
        ],
        "four samples, three rows: ready was told two samples before"
    );
}

#[test]
fn a_state_that_flip_flops_and_then_holds_is_told_after_all() {
    let mut collector = journal_collector();
    let mut previous = host_at("LLM READY", 0);
    let mut feed = |collector: &mut Collector, impact: &str, second: u64| {
        let sample = host_at(impact, second);
        collector.record_journal_events(Some(&previous), &sample);
        previous = sample;
    };
    feed(&mut collector, "MEMORY STRESS", 1);
    feed(&mut collector, "LLM READY", 2);
    feed(&mut collector, "MEMORY STRESS", 3);
    assert_eq!(
        previews(&collector),
        ["MEMORY STRESS hidden", "LLM READY hidden"]
    );
    // It stays: until half a minute is up it could still go back.
    for second in (6..=30).step_by(3) {
        feed(&mut collector, "MEMORY STRESS", second);
    }
    assert_eq!(
        previews(&collector),
        ["MEMORY STRESS hidden", "LLM READY hidden"]
    );
    // Then the compression is news after all.
    for second in (33..=45).step_by(3) {
        feed(&mut collector, "MEMORY STRESS", second);
    }
    assert_eq!(
        previews(&collector),
        ["MEMORY STRESS shown", "LLM READY hidden"]
    );
    // And when it ends after holding, that is told too.
    feed(&mut collector, "LLM READY", 120);
    assert_eq!(
        previews(&collector),
        ["MEMORY STRESS shown", "LLM READY hidden", "LLM READY shown"]
    );
}

#[test]
fn a_state_that_holds_and_one_told_in_red_always_show() {
    // Held for a minute, then over: both rows are news.
    let mut held = journal_collector();
    let samples = [
        host_at("LLM READY", 0),
        host_at("MEMORY STRESS", 1),
        host_at("LLM READY", 61),
    ];
    held.record_journal_events(Some(&samples[0]), &samples[1]);
    held.record_journal_events(Some(&samples[1]), &samples[2]);
    assert_eq!(previews(&held), ["MEMORY STRESS shown", "LLM READY shown"]);
    // Two seconds of heavy paging are news however brief.
    let mut red = journal_collector();
    let samples = [
        host_at("LLM READY", 0),
        host_at("HEAVY PAGING", 1),
        host_at("LLM READY", 3),
    ];
    red.record_journal_events(Some(&samples[0]), &samples[1]);
    red.record_journal_events(Some(&samples[1]), &samples[2]);
    assert_eq!(previews(&red), ["HEAVY PAGING shown", "LLM READY shown"]);
}

#[test]
fn paging_that_starts_and_clears_within_half_a_minute_stays_out_of_the_preview() {
    let paging = |swap_in: u64, second: u64| Sample {
        swap_in,
        ..host_at("LLM READY", second)
    };
    let mut collector = journal_collector();
    let samples = [paging(0, 0), paging(4096, 1), paging(0, 2)];
    collector.record_journal_events(Some(&samples[0]), &samples[1]);
    assert_eq!(previews(&collector), ["PAGING shown"]);
    collector.record_journal_events(Some(&samples[1]), &samples[2]);
    assert_eq!(previews(&collector), ["PAGING hidden", "PAGING hidden"]);
    // Paging that lasts and then clears shows both of its rows.
    let mut lasting = journal_collector();
    let samples = [paging(0, 0), paging(4096, 1), paging(0, 45)];
    lasting.record_journal_events(Some(&samples[0]), &samples[1]);
    lasting.record_journal_events(Some(&samples[1]), &samples[2]);
    assert_eq!(previews(&lasting), ["PAGING shown", "PAGING shown"]);
}

#[test]
fn no_journal_tag_is_cut_with_an_ellipsis() {
    use crate::view_journal::{journal_tag, TAG_WIDTH};
    // Every state the host can be in has a tag the column holds whole.
    for state in [
        "SWAP THRASHING",
        "HEAVY PAGING",
        "MEMORY BOTTLENECK",
        "PAGE-IN RECOVERY",
        "CPU OFFLOAD",
        "VRAM FULL",
        "GPU THROTTLED",
        "MEMORY STRESS",
        "THERMAL LIMIT",
        "PAGING ACTIVE",
        "COMPRESSION ACTIVE",
        "WATCH PAGING",
        "GPU BUSY",
        "LLM READY",
        "IDLE",
        "DATA LIMITED",
        "KV CACHE FULL",
        "CACHE MISS",
        "MODEL LOAD",
        "RECOVERED",
    ] {
        assert!(
            journal_tag(state).chars().count() <= TAG_WIDTH,
            "{state} → {}",
            journal_tag(state)
        );
    }
    assert_eq!(journal_tag("COMPRESSION ACTIVE"), "COMPRESSION");
    assert_eq!(journal_tag("DONE"), "DONE");

    let mut app = test_app(0);
    let push = |app: &mut App, state: &str, summary: &str| {
        app.collector.signals.push_back(SignalEvent {
            time: "12:00:00".into(),
            recorded_at: SystemTime::now(),
            kind: EventKind::from_state(state),
            state: state.into(),
            summary: summary.into(),
            tone: Tone::Yellow,
            preview: true,
            conversation: None,
            request: None,
        });
    };
    push(&mut app, "COMPRESSION ACTIVE", "what is compressing");
    push(&mut app, "DONE", "#14   16.5k prompt · 292 out");
    let preview = render_view(100, 5, |frame| app.draw_signal_log(frame, frame.area()));
    assert!(
        preview.contains("COMPRESSION   what is compressing"),
        "{preview}"
    );
    assert!(!preview.contains('…'), "{preview}");
    // The full Journal shows the same tag.
    let full = render_view(100, 6, |frame| app.draw_journal_events(frame, frame.area()));
    assert!(full.contains("COMPRESSION "), "{full}");
    assert!(!full.contains("COMPRESSION ACTIVE"), "{full}");
    assert!(!full.contains('…'), "{full}");
    // A tag longer than the column, should one ever be added, widens the
    // column for the rows showing instead of being cut.
    push(&mut app, "A TAG OF TWENTY CHARS", "something new");
    let preview = render_view(100, 6, |frame| app.draw_signal_log(frame, frame.area()));
    assert!(
        preview.contains("A TAG OF TWENTY CHARS something new"),
        "{preview}"
    );
    let column = |text: &str| {
        preview
            .lines()
            .find(|line| line.contains(text))
            .and_then(|line| line.find(text))
    };
    assert_eq!(
        column("something new"),
        column("what is compressing"),
        "{preview}"
    );
}

/// How many rows of each tag the Journal writes over a recording, and how
/// many of them the Overview's preview keeps: the count a change to what
/// the preview shows is judged by. Run by hand:
/// `MLXTOP_RECORDING=FILE cargo test -- --ignored journal_rows_over_a_recording --nocapture`
#[test]
#[ignore = "run by hand on a recording"]
fn journal_rows_over_a_recording() {
    let Some(path) = std::env::var_os("MLXTOP_RECORDING") else {
        return;
    };
    let file = std::fs::File::open(path).unwrap();
    let (mut samples, _) = crate::recording::read_counted(std::io::BufReader::new(file)).unwrap();
    let mut collector = journal_collector();
    let mut engine = crate::analysis::CorrelationEngine::default();
    let thresholds = collector.thresholds;
    let mut tally: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    // The rows of the states the Journal follows, each as it ended up.
    let mut followed: Vec<String> = Vec::new();
    let mut count = |event: &SignalEvent| {
        let row = tally.entry(event.state.clone()).or_default();
        row.0 += 1;
        row.1 += usize::from(event.preview);
        if crate::collector::flip_flop_key(&event.state, &event.summary).is_some() {
            followed.push(format!(
                "{} {:<7} {:<20} {}",
                event.time,
                if event.preview { "shown" } else { "hidden" },
                event.state,
                event.summary
            ));
        }
    };
    let mut previous: Option<Sample> = None;
    for sample in samples.iter_mut() {
        sample.correlation = engine.observe(sample, thresholds);
        collector.record_journal_events(previous.as_ref(), sample);
        // Rows a hundred back can no longer leave or rejoin the preview.
        while collector.view.signals.len() > 100 {
            count(&collector.view.signals.pop_front().unwrap());
        }
        previous = Some(sample.clone());
    }
    collector.view.signals.iter().for_each(&mut count);
    println!("{} samples", samples.len());
    println!("{:<20} {:>5} {:>8}", "TAG", "ROWS", "PREVIEW");
    for (state, (rows, shown)) in &tally {
        println!("{state:<20} {rows:>5} {shown:>8}");
    }
    let (rows, shown) = tally
        .values()
        .fold((0, 0), |sum, row| (sum.0 + row.0, sum.1 + row.1));
    println!("{:<20} {rows:>5} {shown:>8}", "all");
    for row in &followed {
        println!("{row}");
    }
}

/// Five agent sessions as the owner ran them, fed through the collector:
/// answers one at a time, then two and three at once, a second of
/// compression in between, and three requests the runtime has listed but
/// not tokenized yet.
fn five_sessions() -> App {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let mut base = app.collector.current.clone();
    base.llm_status = "generating".into();
    base.llm_waiting_requests = Some(0);
    base.llm_generation_tps_live = true;
    base.impact = "LLM READY".into();
    base.impact_tone = Tone::Green;
    let request = |id: &str, prompt: u64, tps: f64| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prompt,
        output: Some(120),
        output_tps: Some(tps),
        ..RequestUsage::default()
    };
    let awaiting = |id: &str| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prefilled: Some(0),
        ..RequestUsage::default()
    };
    // Each session's first prompt is smaller than the ones before it, so
    // each is a conversation of its own; its next continues it.
    let mut steps: Vec<Vec<RequestUsage>> = Vec::new();
    for (id, prompt, tps) in [
        ("a1", 90_000, 100.0),
        ("b1", 50_000, 110.0),
        ("c1", 44_000, 120.0),
        ("d1", 40_000, 90.0),
        ("e1", 34_000, 95.0),
    ] {
        steps.extend((0..4).map(|_| vec![request(id, prompt, tps)]));
    }
    steps.extend((0..10).map(|_| vec![request("a2", 91_200, 48.0), request("c2", 45_100, 78.0)]));
    steps.extend((0..10).map(|second| {
        let mut running = vec![
            request("b2", 51_300, 56.0),
            request("d2", 41_400, 57.0),
            request("e2", 35_200, 30.0),
        ];
        if second >= 6 {
            running.extend(["w1", "w2", "w3"].map(awaiting));
        }
        running
    }));
    let mut collector = journal_collector();
    let start = SystemTime::now() - Duration::from_secs(steps.len() as u64);
    let mut previous: Option<Sample> = None;
    let mut speeds = VecDeque::new();
    for (second, requests) in steps.into_iter().enumerate() {
        let mut sample = base.clone();
        let at = start + Duration::from_secs(second as u64);
        sample.llm_observed_at = Some(at);
        sample.llm_active_requests = Some(requests.len() as u64);
        // A second of compression while A and C answer.
        if second == 24 {
            sample.impact = "COMPRESSION ACTIVE".into();
            sample.impact_tone = Tone::Yellow;
        }
        speeds.push_back(
            requests
                .iter()
                .filter(|request| request.prefilled.is_none())
                .map(|r| (r.id.clone(), (r.output_tps.unwrap_or(0.0) * 10.0) as u64))
                .collect::<Vec<_>>(),
        );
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
    app.collector.generation_history = speeds
        .iter()
        .map(|sample: &Vec<(String, u64)>| {
            ChartPoint::new(
                Some(sample.iter().map(|(_, speed)| speed).sum()),
                Tone::Green,
            )
        })
        .collect();
    app.collector.generation_requests = speeds;
    app.collector.current = previous.unwrap();
    app
}

/// The owner's five-session screens of rc.15, put right: the preview
/// without the compression flip-flop, the generation lanes equal and in
/// the order of their letters, the rows under prompt load's bars named.
#[test]
fn five_sessions_read_cleanly_on_the_overview() {
    let mut app = five_sessions();
    let screen = render_app(&app, 180, 43);
    if let Some(path) = std::env::var_os("MLXTOP_RENDER_OUT") {
        std::fs::write(path, &screen).unwrap();
    }
    // A second of compression writes no state row and no return from it:
    // a compressor spike is told once, when it ends, with what it moved.
    let flip_flop: Vec<&SignalEvent> = app
        .collector
        .signals
        .iter()
        .filter(|event| matches!(event.state.as_str(), "COMPRESSION ACTIVE" | "LLM READY"))
        .collect();
    assert!(flip_flop.is_empty(), "{screen}");
    assert!(
        !screen.contains("COMPRESSION") && !screen.contains("LLM READY"),
        "{screen}"
    );
    assert!(screen.contains("total 143.0 tok/s"), "{screen}");
    assert!(!screen.contains("tok/s per request"), "{screen}");
    // Enter reveals the individual requests on a shared scale.
    app.charts.focused = Chart::Generation;
    app.charts.expanded = true;
    let expanded = render_app(&app, 180, 43);
    let lane = |label: &str| {
        expanded
            .lines()
            .position(|line| line.chars().skip(1).take(6).collect::<String>().trim() == label)
    };
    let rows: Vec<usize> = ["#8", "#9", "#10"]
        .iter()
        .map(|label| lane(label).unwrap_or_else(|| panic!("no lane {label}\n{expanded}")))
        .collect();
    let gaps: Vec<usize> = rows.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(
        gaps.iter().all(|gap| *gap == gaps[0] && *gap > 0),
        "{rows:?}\n{screen}"
    );
    // Prompt load: its rows are named, and the three requests awaiting
    // their size are one count.
    assert!(screen.contains(" prompt "), "{screen}");
    assert!(screen.contains(" tok/s "), "{screen}");
    assert!(screen.contains("+3 awaiting size▲"), "{screen}");
    assert_eq!(screen.matches('…').count(), 0, "{screen}");
}

/// A live poll at `second` listing `requests`, with nothing else to tell.
fn served(second: u64, requests: Vec<RequestUsage>) -> Sample {
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + second);
    Sample {
        impact: "LLM READY".into(),
        llm_status: if requests.is_empty() {
            "idle"
        } else {
            "prefilling"
        }
        .into(),
        llm_provider: "oMLX".into(),
        llm_model: "m".into(),
        llm_source: TelemetrySource::Live,
        llm_active_requests: Some(requests.len() as u64),
        llm_waiting_requests: Some(0),
        llm_observed_at: Some(at),
        llm_requests: requests
            .into_iter()
            .map(|request| RequestUsage {
                observed_at: Some(at),
                ..request
            })
            .collect(),
        ..Sample::default()
    }
}

#[test]
fn a_first_token_wait_is_one_row_when_it_starts_and_one_when_it_is_over() {
    let mut collector = Collector::with_host(
        200,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let request = |read: Option<u64>, out: Option<u64>| RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "a".into(),
        prompt: 60_000,
        prefilled: read,
        output: out,
        ..RequestUsage::default()
    };
    // Forty polls in the prompt phase with nothing read, the whole prompt
    // in the next, three polls of answer, then an idle minute.
    let mut samples = vec![served(0, Vec::new())];
    samples.extend((1..=40).map(|second| served(second, vec![request(Some(0), None)])));
    samples.push(served(41, vec![request(Some(60_000), None)]));
    samples.extend((42..=44).map(|second| served(second, vec![request(None, Some(second))])));
    samples.extend((45..=80).map(|second| served(second, Vec::new())));
    let mut told: Vec<(usize, String, String, bool)> = Vec::new();
    for (index, pair) in samples.windows(2).enumerate() {
        collector.record_journal_events(Some(&pair[0]), &pair[1]);
        for event in collector.signals.drain(..) {
            told.push((index + 1, event.state, event.summary, event.preview));
        }
    }
    let rows: Vec<(usize, &str, &str)> = told
        .iter()
        .map(|(second, state, summary, _)| (*second, state.as_str(), summary.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            // Ten seconds waited: the wait is news, once.
            (11, "FIRST TOKEN", "1 request waiting · longest #1 10s"),
            // Its own row says where its time went: waiting, not reading.
            (
                45,
                "DONE",
                "#1    60.0k prompt · 44 out                     waited 39s → prompt 2s → answer 3s"
            ),
            // Half a minute with nobody waiting that long: it is over.
            (71, "FIRST TOKEN", "waits over after 30s · worst 40s"),
        ],
        "{told:#?}"
    );
    // Both rows of the wait, and the request that waited, are on the
    // Overview's preview; they are the queue's kind in the full Journal.
    assert!(told.iter().all(|(_, _, _, preview)| *preview), "{told:#?}");
    assert_eq!(EventKind::from_state("FIRST TOKEN"), EventKind::Queue);
    // `journal.queue: false` leaves them out.
    let quiet = crate::config::JournalConfig {
        queue: Some(false),
        ..Default::default()
    };
    assert!(!crate::collector::journal_records(
        &quiet,
        "FIRST TOKEN",
        false
    ));
}

#[test]
fn requests_taking_turns_wait_as_one_story_not_a_row_each() {
    let mut collector = Collector::with_host(
        400,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let request = |id: &str, prompt: u64, read: Option<u64>, out: Option<u64>| RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt,
        prefilled: read,
        output: out,
        ..RequestUsage::default()
    };
    // Two sessions take turns for ten minutes: while one answers for
    // twenty seconds the other's next request sits in its prompt phase with
    // nothing read, then they swap. Every request waits about that long.
    let mut samples = vec![served(0, Vec::new())];
    for second in 1..=600u64 {
        let turn = (second - 1) / 20;
        let (answering, waiting) = if turn.is_multiple_of(2) {
            ("a", "b")
        } else {
            ("b", "a")
        };
        let prompt = |conversation: &str, turn: u64| {
            if conversation == "a" {
                60_000 + turn * 100
            } else {
                9_000 + turn * 100
            }
        };
        samples.push(served(
            second,
            vec![
                request(
                    &format!("{answering}{turn}"),
                    prompt(answering, turn),
                    None,
                    Some(second),
                ),
                request(
                    &format!("{waiting}{}", turn + 1),
                    prompt(waiting, turn + 1),
                    Some(0),
                    None,
                ),
            ],
        ));
    }
    let mut rows: Vec<(String, bool)> = Vec::new();
    for pair in samples.windows(2) {
        collector.record_journal_events(Some(&pair[0]), &pair[1]);
        for event in collector.signals.drain(..) {
            rows.push((event.state, event.preview));
        }
    }
    // One row for the waits, however many requests waited in turn.
    let waits = rows.iter().filter(|(state, _)| state == "FIRST TOKEN");
    assert_eq!(waits.count(), 1, "{rows:#?}");
    // The finished requests are all in the full Journal; once waiting ten
    // seconds is the usual thing, it no longer puts each on the preview.
    let done: Vec<bool> = rows
        .iter()
        .filter(|(state, _)| state == "DONE")
        .map(|(_, preview)| *preview)
        .collect();
    assert!(done.len() >= 25, "{rows:#?}");
    // The first to wait stood out: nobody had waited before it.
    assert!(done.iter().take(3).any(|preview| *preview), "{done:?}");
    assert!(
        done.iter().skip(8).all(|preview| !preview),
        "ordinary once waiting is usual: {done:?}"
    );
}

// --- request rows as bars ----------------------------------------------------

fn request_event(time: &str, marks: crate::domain::RequestMarks) -> SignalEvent {
    SignalEvent {
        time: time.into(),
        recorded_at: SystemTime::now(),
        kind: EventKind::Llm,
        state: "DONE".into(),
        summary: crate::collector::done_summary(
            &RequestUsage {
                prompt: marks.prompt,
                cached: marks.cached,
                output: Some(418),
                ..RequestUsage::default()
            },
            &marks.name,
            marks.timing,
        ),
        tone: Tone::Cyan,
        preview: true,
        conversation: None,
        request: Some(marks),
    }
}

fn timed(
    name: &str,
    cached: u64,
    waited: f64,
    prefill: f64,
    decode: f64,
) -> crate::domain::RequestMarks {
    crate::domain::RequestMarks {
        name: name.into(),
        prompt: 20_000,
        cached: Some(cached),
        tail: "418 out".into(),
        timing: Some(crate::request_history::Timing {
            queued: waited,
            stalled: 0.0,
            prefill,
            decode,
        }),
    }
}

fn journal_buffer(
    width: u16,
    height: u16,
    draw: impl FnOnce(&mut Frame),
) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(draw).unwrap();
    terminal.backend().buffer().clone()
}

/// A request's row draws the share its cache held and where its time went
/// as bars, in the colours the prompt load chart and the sessions panel
/// use, and keeps the exact figures in words.
#[test]
fn a_request_row_draws_its_cache_share_and_its_time_as_bars() {
    let line = crate::view_journal::request_row(&timed("#3", 17_600, 1.0, 8.0, 2.0), 22.0, 120)
        .expect("fits 120 columns");
    let text: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(
        text.starts_with("#3     20.0k  ▄▄▄▄▄▄▄▄ 88% cached · 418 out"),
        "{text:?}"
    );
    // Eleven seconds of the slowest's twenty-two: half of sixteen cells.
    assert!(
        text.contains(&format!(
            "  ·▂▂▂▂▂▂▄{}waited 1s → prompt 8s → answer 2s",
            " ".repeat(10)
        )),
        "{text:?}"
    );
    let color_of = |mark: &str| {
        line.spans
            .iter()
            .find(|span| span.content.starts_with(mark))
            .and_then(|span| span.style.fg)
    };
    assert_eq!(line.spans[1].style.fg, Some(GREEN));
    assert_eq!(line.spans[1].style.bg, None);
    assert_eq!(line.spans[2].style.fg, Some(BLUE));
    assert_eq!(line.spans[2].style.bg, None);
    assert_eq!(color_of("·"), Some(YELLOW));
    assert_eq!(color_of("▂"), Some(BLUE));
    assert_eq!(
        line.spans
            .iter()
            .rev()
            .find(|span| span.content.starts_with('▄'))
            .and_then(|span| span.style.fg),
        Some(CYAN)
    );
    // A narrower Journal draws the shorter bar, and a narrow one the words.
    let narrower = crate::view_journal::request_row(&timed("#3", 17_600, 1.0, 8.0, 2.0), 22.0, 98)
        .expect("fits with the shorter bar");
    let text: String = narrower
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(text.contains("  ·▂▂▄      waited 1s"), "{text:?}");
    assert!(
        crate::view_journal::request_row(&timed("#3", 17_600, 1.0, 8.0, 2.0), 22.0, 80).is_none()
    );
    // No cached count from the runtime: no bar, and no share in words.
    let mut unknown = timed("#4", 0, 0.0, 2.0, 0.0);
    unknown.cached = None;
    let text: String = crate::view_journal::request_row(&unknown, 22.0, 120)
        .unwrap()
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(
        text.starts_with(&format!("#4     20.0k{}418 out", " ".repeat(11))),
        "{text:?}"
    );
}

/// Both Journals draw the bars where they fit, the slowest row's bar full,
/// and fall back to the row's words where they do not.
#[test]
fn both_journals_draw_request_bars_wide_and_words_narrow() {
    let mut app = test_app(0);
    app.collector.signals.push_back(request_event(
        "12:00:00",
        timed("#1", 20_000, 0.0, 2.0, 2.0),
    ));
    app.collector
        .signals
        .push_back(request_event("12:00:09", timed("#2", 0, 4.0, 8.0, 4.0)));
    for (width, full) in [(150u16, false), (150, true)] {
        let buffer = journal_buffer(width, 8, |frame| {
            if full {
                app.draw_journal_events(frame, frame.area())
            } else {
                app.draw_signal_log(frame, frame.area())
            }
        });
        let rows = buffer_rows(&buffer);
        let row = |name: &str| rows.iter().position(|row| row.contains(name)).unwrap();
        // The slowest fills sixteen cells; a quarter of its time, four.
        assert!(
            rows[row("#2")].contains(&format!(
                "{}{}{}",
                "·".repeat(4),
                "▂".repeat(8),
                "▄".repeat(4)
            )),
            "{rows:#?}"
        );
        assert!(
            rows[row("#1")].contains(&format!(
                "  {}{}{}  prompt 2s",
                "▂".repeat(2),
                "▄".repeat(2),
                " ".repeat(12)
            )),
            "{rows:#?}"
        );
        // A whole prompt from the cache is green; none of it, the blue track.
        let cell = |name: &str| {
            let y = row(name) as u16;
            let x = rows[y as usize].chars().position(|c| c == 'k').unwrap() as u16 + 3;
            (
                buffer[(x, y)].symbol().to_owned(),
                buffer[(x, y)].fg,
                buffer[(x, y)].bg,
            )
        };
        assert_eq!(
            cell("#1"),
            ("▄".to_owned(), GREEN, crate::theme::PANEL),
            "full journal: {full}"
        );
        assert_eq!(
            cell("#2"),
            ("▄".to_owned(), BLUE, crate::theme::PANEL),
            "full journal: {full}"
        );
    }
    // Eighty columns: the words, as before.
    let narrow = render_view(80, 8, |frame| app.draw_signal_log(frame, frame.area()));
    assert!(
        narrow.contains("20.0k prompt · 100% cached · 418 out") && !narrow.contains('▂'),
        "{narrow}"
    );
    let narrow = render_view(80, 8, |frame| app.draw_journal_events(frame, frame.area()));
    assert!(
        narrow.contains("20.0k prompt · 0% cached") && !narrow.contains('▂'),
        "{narrow}"
    );
}

#[test]
fn proxy_completion_reaches_the_journal_once_while_retained() {
    let mut collector = journal_collector();
    let mut running = decoding(11, 50.0, 100, 0.0, 99);
    let mut finished = decoding(12, 50.0, 200, 0.0, 99);
    // A client may omit the model, which arrives with the reply.
    running.llm_requests[0].model = "unknown".into();
    running.llm_requests[0].id = "proxy-100-1".into();
    let request = &mut finished.llm_requests[0];
    request.id = "proxy-100-1".into();
    request.completed = true;
    request.reasoning_tokens = Some(150);
    request.first_visible_token_ms = Some(840);
    request.finish_reason = Some("length".into());
    let words = request.journal_line();
    for field in ["75% thinking", "token limit", "visible 840 ms"] {
        assert!(words.contains(field), "{words}");
    }
    collector.record_journal_events(None, &running);
    collector.record_journal_events(Some(&running), &finished);
    let rows = |collector: &Collector| {
        collector
            .signals
            .iter()
            .filter(|event| matches!(event.state.as_str(), "DONE" | "PROMPT"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let results = rows(&collector);
    assert_eq!(results.len(), 1);
    assert!(results[0].preview);
    let tail = &results[0].request.as_ref().unwrap().tail;
    for field in ["200 out", "75% thinking", "token limit"] {
        assert!(tail.contains(field), "{tail}");
        assert!(results[0].summary.contains(field));
    }
    collector.record_journal_events(Some(&finished), &finished);
    collector.record_journal_events(Some(&finished), &Sample::default());
    assert_eq!(rows(&collector).len(), 1);
}

#[test]
fn journal_never_guesses_thinking_or_cutoffs_from_output_size() {
    let mut request = domain::RequestUsage {
        output: Some(128),
        reasoning_tokens: Some(129),
        finish_reason: Some("stop".into()),
        ttft_ms: Some(200),
        first_visible_token_ms: Some(200),
        ..Default::default()
    };
    assert!(request.output_notes().is_empty());
    request.reasoning_tokens = Some(1);
    request.finish_reason = Some("max_tokens".into());
    assert_eq!(request.output_notes(), ["token limit", "<1% thinking"]);
    request.output = None;
    assert_eq!(request.output_notes(), ["token limit"]);
}

#[test]
fn narrow_journal_wraps_between_readings_and_keeps_their_units() {
    let mut app = test_app(0);
    let mut event = request_event("12:00:00", timed("#4", 0, 0.0, 0.0, 2.0));
    let marks = event.request.as_mut().unwrap();
    marks.tail = "563 out · 70% thinking · visible 2735 ms".into();
    event.summary =
        "#4    20.0k prompt · 0% cached · 563 out · 70% thinking · visible 2735 ms  answer 2s"
            .into();
    app.collector.signals.push_back(event);
    for width in [80, 100, 104, 116] {
        let screen = render_view(width, 8, |frame| {
            app.draw_journal_events(frame, frame.area())
        });
        let row = |label: &str| {
            screen
                .lines()
                .find(|line| line.contains(label))
                .unwrap_or_else(|| panic!("{label} missing at {width}\n{screen}"))
        };
        let offset = |label: &str| row(label).split(label).next().unwrap().chars().count();
        assert!(offset("visible 2735 ms") >= offset("#4"), "{screen}");
        assert!(row("70% thinking").contains("│  "), "{screen}");
        assert!(
            !screen
                .lines()
                .any(|line| line.trim_end_matches(['│', ' ']).ends_with('·')),
            "{screen}"
        );
    }
}
