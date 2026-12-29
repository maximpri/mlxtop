// SPDX-License-Identifier: MIT
//! Finding slowdowns and stalls: usual speeds, similar work, reasons.
use super::*;

#[test]
fn linux_pressure_follows_load_and_stall() {
    assert_eq!(linux_pressure_state(10, None, defaults()).0, "GREEN");
    assert_eq!(linux_pressure_state(70, None, defaults()).0, "YELLOW");
    assert_eq!(linux_pressure_state(85, None, defaults()).0, "RED");
    // Sustained full stalls escalate an otherwise idle machine.
    assert_eq!(linux_pressure_state(10, Some(2.0), defaults()).0, "YELLOW");
    assert_eq!(linux_pressure_state(10, Some(6.0), defaults()).0, "RED");
}

#[test]
fn parses_memory_pressure_stall_average() {
    let text = "some avg10=0.00 avg60=0.00 avg300=0.00 total=18031870\n\
                full avg10=2.50 avg60=1.00 avg300=0.20 total=17677407\n";
    assert_eq!(parse_memory_pressure_stall(text), Some(2.5));
    assert_eq!(parse_memory_pressure_stall(""), None);
}

#[test]
fn gpu_journal_uses_load_words_and_measured_recovery_colors() {
    let transition = |previous: u8, current: u8, thresholds: Thresholds| {
        let mut band = None;
        gpu_journal_transition(&mut band, Some(previous), thresholds);
        gpu_journal_transition(&mut band, Some(current), thresholds)
    };
    for (previous, current, label, tone) in [
        (20, 95, "GPU load saturated · 95% busy", Tone::Red),
        (98, 78, "GPU load eased · 78% busy", Tone::Yellow),
        (98, 0, "GPU idle · 0% busy", Tone::Green),
        (20, 85, "busy burst started · 85% busy", Tone::Yellow),
        (85, 40, "GPU load eased · 40% busy", Tone::Green),
    ] {
        let (summary, actual) = transition(previous, current, defaults()).unwrap();
        assert_eq!(summary, label);
        assert_eq!(actual, tone);
        assert!(!summary.contains("critical"));
    }
    let mut band = None;
    assert!(gpu_journal_transition(&mut band, None, defaults()).is_none());
    assert!(gpu_journal_transition(&mut band, Some(0), defaults()).is_none());
    assert!(transition(75, 74, defaults()).is_none());
    let thresholds = Thresholds {
        gpu_critical_load: 95,
        ..defaults()
    };
    assert!(transition(89, 94, thresholds).is_none());
    assert!(transition(94, 95, thresholds)
        .unwrap()
        .0
        .contains("saturated"));
    // A configured exit level holds the busy band down to it.
    let thresholds = Thresholds {
        gpu_warn_exit: 50,
        ..defaults()
    };
    assert!(transition(84, 55, thresholds).is_none());
}

#[test]
fn paging_alert_rings_once_per_episode_and_rearms() {
    let (mut app, views) = test_app_with_sender(0);
    app.collector.current.impact = "LLM READY".into();

    views
        .send(view_with_impact("HEAVY PAGING", "00:52:54"))
        .expect("test channel should accept views");
    app.tick();
    let alert = app.alert.as_ref().expect("alert should raise");
    assert_eq!(alert.state, "HEAVY PAGING");
    assert_eq!(alert.summary, "swap 0 B/s / growth 0 B/s");
    assert_eq!(alert.time, "00:52:54");
    assert_eq!(app.alert_bells, 1);

    // Staying aggressive must not re-ring; escalation refreshes the
    // banner without raising a second alert.
    views
        .send(view_with_impact("SWAP THRASHING", "00:52:55"))
        .expect("test channel should accept views");
    app.tick();
    let alert = app.alert.as_ref().expect("alert persists while paging");
    assert_eq!(alert.state, "SWAP THRASHING");
    assert_eq!(alert.time, "00:52:55");
    assert_eq!(app.alert_bells, 1);

    // Recovery (three calm samples) retires the alert and re-arms it.
    for second in 56..59 {
        views
            .send(view_with_impact("LLM READY", &format!("00:52:{second}")))
            .expect("test channel should accept views");
        app.tick();
    }
    assert!(app.alert.is_none());
    views
        .send(view_with_impact("HEAVY PAGING", "00:53:10"))
        .expect("test channel should accept views");
    app.tick();
    assert_eq!(app.alert_bells, 2);
    assert_eq!(app.alert.as_ref().expect("rearmed").time, "00:53:10");
}

#[test]
fn splash_engine_under_another_runtime_never_becomes_the_provider() {
    let omlx = "100 2097152 3.0 1.0 S 0 omlx-server /usr/local/bin/omlx-server --port 8000";
    let engine = "200 20971520 90.0 30.0 R 0 splash \
                  /opt/homebrew/Cellar/splash/1.3.0/libexec/engine/splash --port 53122";
    // oMLX 0.7.1 serves models through a Splash child on a private port;
    // either ps order selects oMLX, and both count as LLM processes.
    for rows in [format!("{omlx}\n{engine}"), format!("{engine}\n{omlx}")] {
        let snapshot = parse_processes(&rows);
        assert_eq!(snapshot.provider.as_deref(), Some("oMLX"), "{rows}");
        assert_eq!(snapshot.llm_count, 2);
        assert_eq!(snapshot.top_llm.map(|process| process.pid), Some(200));
        assert_eq!(snapshot.hosted_splash_cpu, Some(90.0));
    }
    // Splash on its own is still Splash, and hosts nothing.
    let alone = parse_processes(engine);
    assert_eq!(alone.provider.as_deref(), Some("Splash"));
    assert_eq!(alone.hosted_splash_cpu, None);
    assert_eq!(parse_processes(omlx).hosted_splash_cpu, None);
}

#[test]
fn bars_fill_whole_cells_then_an_eighth_block_and_never_vanish() {
    assert_eq!(bar_cells(0, 4), Vec::<char>::new());
    assert_eq!(bar_cells(100, 4), ['█'; 4]);
    assert_eq!(bar_cells(50, 4), ['█', '█']);
    // 60% of 4 rows is 19.2 eighths: two full cells and a three-eighth top.
    assert_eq!(bar_cells(60, 4), ['█', '█', '▃']);
    // A measured rate too small for an eighth still shows.
    assert_eq!(bar_cells(1, 4), ['▁']);
    assert_eq!(bar_cells(250, 2), ['█', '█'], "clamped to the plot");
}

#[test]
fn severity_thresholds_have_a_recovery_band() {
    assert!(!threshold_with_hysteresis(
        69,
        false,
        70,
        defaults().gpu_warn_exit
    ));
    assert!(threshold_with_hysteresis(
        75,
        false,
        70,
        defaults().gpu_warn_exit
    ));
    assert!(threshold_with_hysteresis(
        71,
        true,
        80,
        defaults().gpu_warn_exit
    ));
    assert!(!threshold_with_hysteresis(
        69,
        true,
        80,
        defaults().gpu_warn_exit
    ));
}

#[test]
fn omlx_prefill_initial_speed_is_missing_until_a_chunk_rate_exists() {
    let health = json!({"status":"healthy", "default_model":"model"});
    let mut stats = json!({
        "avg_prefill_tps":120.6,
        "active_models":{"models":[{
            "id":"model", "active_requests":1, "waiting_requests":0,
            "prefilling":[{"processed":0,"total":2947,"speed":0,"prompt_tokens":2947}]
        }]}
    });
    let telemetry = parse_omlx_telemetry(&health, Some(&stats));
    assert_eq!(telemetry.status.as_deref(), Some("prefilling"));
    assert_eq!(telemetry.prefill_tps, Some(120.6));
    assert!(!telemetry.prefill_tps_live);
    assert_eq!(
        chart_rate_value(
            &Sample {
                llm_prefill_tps: telemetry.prefill_tps,
                llm_prefill_tps_live: telemetry.prefill_tps_live,
                ..Sample::default()
            },
            ChartMetric::Prefill
        ),
        None
    );

    stats["active_models"]["models"][0]["prefilling"][0]["processed"] = json!(2048);
    stats["active_models"]["models"][0]["prefilling"][0]["speed"] = json!(118.5);
    let telemetry = parse_omlx_telemetry(&health, Some(&stats));
    assert!(telemetry.prefill_tps_live);
    assert_eq!(telemetry.prefill_tps, Some(118.5));

    // The same placeholder appears in distributed per-request progress.
    let model = json!({"cluster":{"live":{"metrics":{"active_request_metrics":[{
        "request_id":"r1", "status":"running",
        "prefill_progress":{"active":true,"speed":0}
    }]}}}});
    let requests = providers::omlx_model_requests(&model);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].phase, providers::OmlxPhase::Prefilling);
    assert_eq!(requests[0].rate, None);
}

#[test]
fn correlation_ignores_retained_idle_rates() {
    let mut engine = CorrelationEngine::default();
    engine.observe(
        &Sample {
            llm_provider: "oMLX".into(),
            llm_model: "model".into(),
            llm_generation_tps: Some(30.0),
            ..Sample::default()
        },
        defaults(),
    );
    let insight = engine.observe(
        &Sample {
            llm_provider: "oMLX".into(),
            llm_model: "model".into(),
            llm_generation_tps: Some(25.0),
            ..Sample::default()
        },
        defaults(),
    );

    assert_eq!(insight.direction, ThroughputDirection::Unknown);
    assert_eq!(insight.cause, CorrelationCause::None);
    assert!(insight.summary.is_empty());
}

#[test]
fn partially_specified_endpoint_settings_keep_discovered_values() {
    let discovered = parse_omlx_server_env("OMLX_HOST=10.0.0.5\nOMLX_PORT=9000\n");

    let host_only: Config = serde_json::from_str(r#"{"omx":{"host":"192.168.1.20"}}"#)
        .expect("valid json should parse");
    assert_eq!(
        resolve_omlx_endpoint(&discovered, &host_only),
        ("192.168.1.20".to_owned(), 9000)
    );

    let port_only: Config =
        serde_json::from_str(r#"{"omx":{"port":8123}}"#).expect("valid json should parse");
    assert_eq!(
        resolve_omlx_endpoint(&discovered, &port_only),
        ("10.0.0.5".to_owned(), 8123)
    );
}

#[test]
fn remote_api_rates_are_not_correlated_with_local_gpu_or_memory() {
    let mut engine = CorrelationEngine::default();
    let sample = Sample {
        llm_remote: true,
        llm_generation_tps: Some(20.0),
        llm_generation_tps_live: true,
        gpu_util: Some(100),
        ..Sample::default()
    };
    let insight = engine.observe(&sample, defaults());
    assert_eq!(insight.direction, ThroughputDirection::Unknown);
    assert!(engine.speed.level().is_none());
}

#[test]
fn speculative_decoding_jitter_within_a_request_is_not_a_slowdown() {
    let mut engine = CorrelationEngine::default();
    for (second, tps) in CAPTURED_SPEEDS.iter().enumerate() {
        let insight = engine.observe(
            &decoding(second as u64, *tps, 1_000 + second as u64 * 45, 0.05, 99),
            defaults(),
        );
        assert!(
            !insight.is_material_drop(),
            "second {second} at {tps} tok/s: {}",
            insight.summary
        );
    }
}

#[test]
fn a_slowdown_keeps_its_reason_after_the_reason_passes() {
    // The server, 11 Nov 17:25: a new prompt's prefill and disk writes
    // slowed an answer, then ended while the answer was still slow. The
    // headline said nothing explained it; the slowdown is still theirs.
    let thresholds = defaults();
    let mut engine = CorrelationEngine::default();
    let mut last = CorrelationInsight::default();
    for second in 0..30u64 {
        let slow = second >= 20;
        let tps = if slow {
            15.0
        } else {
            CAPTURED_SPEEDS[second as usize % 17]
        };
        let mut sample = decoding(second, tps, 1_000 + second * 40, 0.05, 99);
        sample.rate_ready = true;
        sample.swap_in = if (20..24).contains(&second) {
            thresholds.swap_warn_rate * 4
        } else {
            0
        };
        last = engine.observe(&sample, thresholds);
        if second == 23 {
            assert_eq!(last.cause, CorrelationCause::Paging, "{}", last.summary);
        }
    }
    assert!(last.is_material_drop(), "{}", last.summary);
    assert_eq!(last.cause, CorrelationCause::Paging, "{}", last.summary);
    assert!(last.lead.ends_with(" earlier"), "{}", last.lead);
    assert!(
        !last.summary.contains("nothing else unusual"),
        "{}",
        last.summary
    );
    assert!(last.unusual.is_empty(), "nothing is unusual in this sample");
}

#[test]
fn a_stall_does_not_blame_disk_writes_that_ran_as_fast_as_ever() {
    // The server, 11 Nov 17:02:44–17:03:06: two requests wrote ~38 MiB/s to
    // disk at 60–85 tok/s; then for seven seconds no token came, the GPU
    // idle, the writes unchanged; then 80 tok/s again. The writes ran the
    // same while it was fast, so they are not why it stopped.
    let mib = 1024 * 1024;
    let mut engine = CorrelationEngine::default();
    let mut out = 1_000;
    let mut stalled = None;
    // (tok/s, disk write MiB/s, GPU %), one second each.
    let mut seconds: Vec<(f64, u64, u8)> = Vec::new();
    for _ in 0..3 {
        seconds.extend([(58.0, 39, 99), (68.0, 34, 99), (52.0, 0, 99), (50.0, 0, 99)]);
    }
    seconds.extend([(77.0, 1, 99), (44.0, 20, 99)]);
    seconds.extend([(0.0, 37, 0); 6]);
    seconds.extend([(86.0, 38, 99), (75.0, 31, 99)]);
    let mut idle = 0.0;
    for (second, (tps, write, gpu)) in seconds.into_iter().enumerate() {
        if tps > 0.0 {
            out += tps as u64;
            idle = 0.05;
        } else {
            idle += 1.0;
        }
        let mut sample = decoding(second as u64, tps, out, idle, gpu);
        sample.disk.write = Some(write * mib);
        sample.disk.read = Some(0);
        let insight = engine.observe(&sample, defaults());
        if insight.cause == CorrelationCause::Stall && insight.is_material_drop() {
            stalled.get_or_insert(insight);
        }
    }
    let stall = stalled.expect("the pause is a stall");
    assert!(stall.unusual.is_empty(), "{:?}", stall.unusual);
    assert!(
        stall
            .lead
            .contains("GPU idle · as when it ran fast: disk write"),
        "{}",
        stall.lead
    );
    assert!(crate::drop_marks::linked(&stall).is_none());

    // Writes it had not done while fast are still named.
    let mut engine = CorrelationEngine::default();
    let mut stall = None;
    for second in 0..20u64 {
        let pause = second >= 14;
        let tps = if pause { 0.0 } else { 50.0 };
        let mut sample = decoding(
            second,
            tps,
            1_000 + second.min(14) * 50,
            if pause { (second - 13) as f64 } else { 0.05 },
            if pause { 0 } else { 99 },
        );
        sample.disk.write = Some(if pause { 400 * mib } else { 0 });
        sample.disk.read = Some(0);
        let insight = engine.observe(&sample, defaults());
        if insight.cause == CorrelationCause::Stall && insight.is_material_drop() {
            stall.get_or_insert(insight);
        }
    }
    let stall = stall.expect("the pause is a stall");
    assert_eq!(stall.unusual, vec![CorrelationCause::DiskIo]);
    assert_eq!(crate::drop_marks::linked(&stall), Some(Chart::RuntimeDisk));
}

#[test]
fn a_stall_is_named_with_what_the_host_was_doing_and_journaled_with_its_end() {
    // The captured stall: 1,693 tokens out, then none for four polls while
    // the GPU sat idle and Metal memory stayed at 97%, then 31 tok/s again.
    let mut engine = CorrelationEngine::default();
    let mut samples = Vec::new();
    for (second, tps) in CAPTURED_SPEEDS.iter().enumerate() {
        samples.push(decoding(
            second as u64,
            *tps,
            1_000 + second as u64 * 40,
            0.05,
            99,
        ));
    }
    for (offset, idle) in [1.38, 2.39, 3.41, 4.41].iter().enumerate() {
        samples.push(decoding(17 + offset as u64, 0.0, 1_693, *idle, 0));
    }
    samples.push(decoding(21, 31.0, 1_724, 0.01, 99));
    for sample in &mut samples {
        sample.correlation = engine.observe(sample, defaults());
    }
    // Before 1.5 s without a token there is no verdict.
    assert!(!samples[17].correlation.is_material_drop());
    let stall = &samples[18].correlation;
    assert_eq!(stall.cause, CorrelationCause::Stall);
    assert_eq!(stall.lead, "no new token for 2s at 1.7k out · GPU idle");
    // A busy GPU and a full Metal heap hold all along; neither is the reason.
    assert!(!stall.summary.contains("Metal"), "{}", stall.summary);
    assert_eq!(stall.tone(), Tone::Red);
    assert!(samples[21].correlation.stall_seconds.is_none());

    // The Journal: one STALL row with the next step, one RESUMED row.
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    for pair in samples.windows(2) {
        collector.record_journal_events(Some(&pair[0]), &pair[1]);
    }
    let rows: Vec<(String, String)> = collector
        .signals
        .iter()
        .map(|event| (event.state.clone(), event.summary.clone()))
        .filter(|(state, _)| matches!(state.as_str(), "STALL" | "RESUMED" | "SLOWDOWN"))
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                "STALL".to_owned(),
                "no new token for 2s at 1.7k out · GPU idle → Token output paused while the GPU was idle. Check the runtime log at this time.".to_owned()
            ),
            (
                "RESUMED".to_owned(),
                "No output for 4s · resumed at 31.0 tok/s".to_owned()
            ),
        ]
    );

    // The chart says why under the bars that show it, in the anomaly colour.
    let mut app = test_app(0);
    app.collector.current = samples[20].clone();
    let history = VecDeque::from([
        ChartPoint::new(Some(420), Tone::Green),
        ChartPoint::new(Some(0), Tone::Red),
    ]);
    let buffer = {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(60, 8)).unwrap();
        terminal
            .draw(|frame| {
                app.render_indicator_chart(
                    frame,
                    frame.area(),
                    "generation",
                    &history,
                    ChartMetric::Generation,
                )
            })
            .unwrap();
        terminal.backend().buffer().clone()
    };
    let bottom: String = (0..60).map(|x| buffer[(x, 7)].symbol()).collect();
    assert!(
        bottom.contains("▼ no new token for 4s at 1.7k out · GPU idle"),
        "{bottom}"
    );
    let x = bottom
        .find('▼')
        .map(|byte| bottom[..byte].chars().count())
        .unwrap() as u16;
    assert_eq!(buffer[(x, 7)].fg, UNUSUAL);
}

#[test]
fn a_stall_beside_cache_reads_names_the_disk_and_points_at_it() {
    let mut engine = CorrelationEngine::default();
    let mut samples: Vec<Sample> = CAPTURED_SPEEDS
        .iter()
        .enumerate()
        .map(|(second, tps)| decoding(second as u64, *tps, 1_000 + second as u64 * 40, 0.05, 99))
        .collect();
    samples.push(with_disk(decoding(17, 0.0, 1_693, 1.2, 0), 900 * MIB, 40));
    samples.push(with_disk(decoding(18, 0.0, 1_693, 2.3, 0), 850 * MIB, 38));
    samples.last_mut().unwrap().ssd_cache = Some(domain::SsdCache {
        used: 100,
        capacity: 100,
        ..Default::default()
    });
    samples.last_mut().unwrap().disk.evictions = 5;
    for sample in &mut samples {
        sample.correlation = engine.observe(sample, defaults());
    }
    let stall = &samples[18].correlation;
    assert_eq!(stall.cause, CorrelationCause::Stall);
    assert_eq!(
        stall.lead,
        "no new token for 2s at 1.7k out · GPU idle · disk read 850.0 MiB/s · 38 SSD cache blocks loaded · SSD cache full"
    );
    let advice = crate::diagnosis::slowdown_next_step(&samples[18]);
    assert!(advice.starts_with("Disk activity coincided with the pause"));
    assert!(!advice.contains("faster disk") && !advice.contains("larger cache"));
    let mut not_full = samples[18].clone();
    not_full.correlation.cause = CorrelationCause::DiskIo;
    not_full.correlation.lead = "1 SSD cache block saved".into();
    assert_eq!(
        crate::diagnosis::slowdown_next_step(&not_full),
        format!(
            "Disk activity coincided with the slowdown ({}). Check disk latency during the next occurrence.",
            not_full.correlation.lead
        )
    );
    not_full.correlation.lead = "x".into();
    assert!(crate::diagnosis::slowdown_next_step(&not_full)
        .starts_with("The runtime used its disk mid-answer (x)"));
}

#[test]
fn a_slowdown_draws_its_usual_speed_and_its_samples_in_the_anomaly_colour() {
    let mut app = test_app(0);
    app.collector.current = slowed_by_paging();
    let generation = history_with_drop(500, 250, Tone::Unusual);
    let buffer = chart_buffer(
        &app,
        60,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    );
    let rows = buffer_rows(&buffer);
    let text = rows.join("\n");
    // What else is unusual sits under the trace, in the anomaly colour.
    let bottom = &rows[9];
    assert!(bottom.contains("▼ paging 2.0 MiB/s (usual none)"), "{text}");
    let x = bottom
        .find('▼')
        .map(|byte| bottom[..byte].chars().count())
        .unwrap() as u16;
    assert_eq!(buffer[(x, 9)].fg, UNUSUAL);
    // The solid yellow reference is exposed above the slow samples.
    let usual = rows
        .iter()
        .position(|row| row.trim_start_matches('│').trim_start().starts_with("50 "))
        .unwrap() as u16;
    let slow = (1..9)
        .find(|y| "▁▂▃▄▅▆▇".contains(buffer[(58, *y)].symbol()) || buffer[(58, *y)].bg == UNUSUAL)
        .unwrap();
    assert!(slow > usual, "{text}");
    assert!(
        (54..59).all(|x| buffer[(x, usual)].symbol() == "━" && buffer[(x, usual)].fg == UNUSUAL)
    );
    assert!((43..53).all(|x| buffer[(x, usual)].fg == GREEN));
    assert!((53..59).all(|x| buffer[(x, slow)].fg == UNUSUAL));
    assert!((43..59).all(|x| buffer[(x, 8)].bg == if x < 53 { GREEN } else { UNUSUAL }));

    // A chart whose signal was usual carries no mark at all.
    let gpu = history_with_drop(99, 40, Tone::Green);
    let buffer = chart_buffer(&app, 60, 10, "GPU", &gpu, ChartMetric::Gpu);
    assert!(!buffer_rows(&buffer).join("\n").contains('▼'));
    assert!((0..60).all(|x| (0..10).all(|y| buffer[(x, y)].fg != UNUSUAL)));

    // With nothing else unusual the chart says so instead of leaving the
    // arrow alone, also on a narrow panel.
    let mut unexplained = app.collector.current.correlation.clone();
    unexplained.cause = CorrelationCause::None;
    unexplained.lead = String::new();
    app.collector.current.correlation = unexplained;
    for width in [60, 30] {
        let buffer = chart_buffer(
            &app,
            width,
            10,
            "generation",
            &generation,
            ChartMetric::Generation,
        );
        let text = buffer_rows(&buffer).join("\n");
        assert!(
            text.contains(if width == 60 {
                "▼ usual → median of last 3 slow samples"
            } else {
                "▼ cause unknown"
            }),
            "{text}"
        );
    }

    // Once the slowdown is over the line and the reason go; the samples
    // keep their colour in the history.
    app.collector.current.correlation = CorrelationInsight::default();
    let buffer = chart_buffer(
        &app,
        60,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    );
    let text = buffer_rows(&buffer).join("\n");
    assert!(!text.contains('▼'), "{text}");
    assert!((54..59).all(|x| buffer[(x, usual)].fg != UNUSUAL));
    assert!((53..59).all(|x| buffer[(x, slow)].fg == UNUSUAL));
}

#[test]
fn the_panel_behind_a_slowdown_is_tagged_in_the_anomaly_colour() {
    let mut app = test_app(0);
    app.collector.current = slowed_by_paging();
    let swap = defaults().swap_warn_rate;
    let paging_history = history_with_drop(0, swap * 2, Tone::Yellow);
    let buffer = chart_buffer(
        &app,
        60,
        10,
        "paging / I/O",
        &paging_history,
        ChartMetric::Swap,
    );
    let rows = buffer_rows(&buffer);
    assert!(rows[9].contains("▲ with gen drop ↓50%"), "{}", rows[9]);
    // The rounded border and title marker take the anomaly colour; the summary keeps its own.
    assert_eq!(buffer[(0, 0)].symbol(), "╭");
    assert_eq!(buffer[(0, 0)].fg, UNUSUAL);
    assert_eq!(buffer[(1, 0)].symbol(), "▲");
    assert_eq!(buffer[(1, 0)].fg, UNUSUAL);
    assert!(rows[9].contains("swapping: memory is short"), "{}", rows[9]);
    // A summary that would run into the tag gives way to it.
    let narrow = chart_buffer(
        &app,
        30,
        10,
        "paging / I/O",
        &paging_history,
        ChartMetric::Swap,
    );
    let bottom = buffer_rows(&narrow).pop().unwrap();
    assert!(
        bottom.contains("▼ gen") && !bottom.contains("in "),
        "{bottom}"
    );
    // Other panels are left alone.
    let gpu = history_with_drop(99, 40, Tone::Green);
    let buffer = chart_buffer(&app, 60, 10, "GPU", &gpu, ChartMetric::Gpu);
    assert_ne!(buffer[(0, 0)].fg, UNUSUAL);

    // Each cause points at the panel that shows its signal.
    let panel = |cause: CorrelationCause, lead: &str| {
        let mut insight = app.collector.current.correlation.clone();
        insight.cause = cause;
        insight.lead = lead.into();
        // A stall names what ran differently from when the model was fast,
        // as the engine does; readings as usual name nothing.
        if cause == CorrelationCause::Stall {
            let named = lead.split(" · as when").next().unwrap_or("");
            insight.unusual = [
                ("disk ", CorrelationCause::DiskIo),
                ("SSD cache", CorrelationCause::DiskIo),
                ("paging", CorrelationCause::Paging),
                ("memory pressure", CorrelationCause::MemoryPressure),
            ]
            .into_iter()
            .filter(|(word, _)| named.contains(word))
            .map(|(_, cause)| cause)
            .collect();
        }
        crate::drop_marks::linked(&insight)
    };
    for (cause, lead, chart) in [
        (CorrelationCause::Paging, "paging", Some(Chart::Paging)),
        (CorrelationCause::Compression, "x", Some(Chart::Compression)),
        (CorrelationCause::MemoryPressure, "x", Some(Chart::Memory)),
        (CorrelationCause::ModelMemory, "x", Some(Chart::Memory)),
        (CorrelationCause::MetalMemory, "x", Some(Chart::Memory)),
        (CorrelationCause::Thermal, "x", Some(Chart::Gpu)),
        (CorrelationCause::GpuIdle, "x", Some(Chart::Gpu)),
        // The runtime's CPU is a figure in the header, not a chart.
        (CorrelationCause::Cpu, "x", None),
        (CorrelationCause::DiskIo, "x", Some(Chart::RuntimeDisk)),
        // A prompt read beside an answer is sharing the model, expected:
        // no panel is tagged as its cause.
        (CorrelationCause::ConcurrentPrefill, "x", None),
        (CorrelationCause::Queueing, "x", Some(Chart::Queue)),
        (
            CorrelationCause::Stall,
            "no new token for 2s · disk read 1 GiB/s",
            Some(Chart::RuntimeDisk),
        ),
        (
            CorrelationCause::Stall,
            "no new token for 2s · 3 SSD cache blocks loaded",
            Some(Chart::RuntimeDisk),
        ),
        (
            CorrelationCause::Stall,
            "no new token for 2s · paging 80 MiB/s",
            Some(Chart::Paging),
        ),
        (
            CorrelationCause::Stall,
            "no new token for 2s · memory pressure",
            Some(Chart::Memory),
        ),
        (
            CorrelationCause::Stall,
            "no new token for 2s · GPU idle",
            None,
        ),
        // Disk writes at the rate they ran while the model was fast are
        // not the reason it stopped: nothing is tagged.
        (
            CorrelationCause::Stall,
            "no new token for 2s · GPU idle · as when it ran fast: disk write 38.0 MiB/s",
            None,
        ),
        // Nothing else unusual: nothing is tagged.
        (CorrelationCause::None, "", None),
    ] {
        assert!(panel(cause, lead) == chart, "{cause:?} {lead}");
    }
    let mut healthy = app.collector.current.correlation.clone();
    healthy.direction = ThroughputDirection::Flat;
    assert!(crate::drop_marks::linked(&healthy).is_none());

    // A stall is tagged as one; the queue and prompt panels carry tags too.
    app.collector.current.correlation.cause = CorrelationCause::Stall;
    app.collector.current.correlation.lead = "no new token for 2s · paging 80 MiB/s".into();
    let buffer = chart_buffer(
        &app,
        60,
        10,
        "paging / I/O",
        &paging_history,
        ChartMetric::Swap,
    );
    assert!(buffer_rows(&buffer)[9].contains("▲ with gen stall"));
    app.collector.current.correlation.cause = CorrelationCause::Queueing;
    let queue = render_view(60, 8, |frame| {
        app.draw_operator_chart(frame, frame.area(), Chart::Queue)
    });
    assert!(queue.contains("with gen drop"), "{queue}");
    // Too small to hold the tag: the panel is left as drawn.
    let tiny = render_view(8, 3, |frame| app.draw_request_chart(frame, frame.area()));
    assert!(!tiny.contains('▼') && !tiny.contains('▲'), "{tiny}");
}

#[test]
fn a_slowdown_is_three_slow_samples_and_ends_after_three_usual_ones() {
    let swap = defaults().swap_warn_rate * 2;
    let mut rest: Vec<Sample> = (10..20).map(|second| paging(second, 25.0, swap)).collect();
    rest.extend((20..25).map(|second| paging(second, 50.0, 0)));
    let samples = after_usual(rest);
    let reason = format!("paging {} (usual none)", rate(swap));

    // One slow poll, or two, is not a slowdown.
    assert!(!samples[10].correlation.is_material_drop());
    assert!(!samples[11].correlation.is_material_drop());
    let began = &samples[12].correlation;
    assert_eq!(began.direction, ThroughputDirection::Down);
    assert_eq!(began.cause, CorrelationCause::Paging);
    assert_eq!(
        began.summary,
        format!("gen ↓50.0% (50.0→25.0 tok/s) · unusual: {reason}")
    );
    assert_eq!(began.lead, reason);
    assert_eq!(began.details, format!("paging · {reason}"));
    assert_eq!(began.unusual, vec![CorrelationCause::Paging]);
    assert!(began.slow);
    // It is counted from its first slow sample.
    assert_eq!(
        began.episode,
        Some(DropEpisode {
            reference: 50.0,
            low: 25.0,
            seconds: 2.0,
            samples: 3,
        })
    );
    // Its usual speed stays fixed however long it lasts.
    assert_eq!(samples[19].correlation.episode.unwrap().reference, 50.0);
    assert_eq!(samples[19].correlation.episode.unwrap().seconds, 9.0);

    // Two polls back at the usual speed do not end it; the third does.
    for index in [20, 21] {
        let insight = &samples[index].correlation;
        assert!(insight.is_material_drop(), "{index}");
        assert!(!insight.slow, "{index}: this sample is not itself slow");
        assert!(insight.summary.starts_with("gen ↓50.0% (50.0→25.0 tok/s)"));
    }
    let over = &samples[22].correlation;
    assert_eq!(over.direction, ThroughputDirection::Flat);
    assert_eq!(
        over.ended,
        Some(DropEnd {
            finished: false,
            settled: false,
            seconds: 12.0,
            low: 25.0,
            rate: 50.0,
            reference: 50.0,
        })
    );
    assert!(samples[23].correlation.ended.is_none());

    // The Journal: one row as it begins, one as it ends.
    assert_eq!(
        journal_rows(&samples, &["SLOWDOWN", "RECOVERED", "SETTLED"]),
        vec![
            (
                "SLOWDOWN".to_owned(),
                format!(
                    "gen ↓50.0% (50.0→25.0 tok/s) · {reason} → The model no longer fits in RAM: close other apps or models, or use a smaller quant."
                )
            ),
            (
                "RECOVERED".to_owned(),
                "generation back to 50.0 tok/s after 12s · low 25.0 tok/s".to_owned()
            ),
        ]
    );
}

#[test]
fn speed_that_jumps_about_is_usual_and_a_steady_runtime_shows_a_small_drop() {
    // The oMLX server's own log: speculative decoding swings between ~25
    // and ~120 tok/s from one second to the next. A run of slow polls is
    // what this runtime ordinarily does.
    let mut engine = CorrelationEngine::default();
    let jumpy = [
        56.0, 62.0, 67.0, 14.0, 30.0, 16.0, 25.0, 29.0, 79.0, 28.0, 28.0, 17.0, 34.0, 7.0, 52.0,
        62.0, 116.0, 105.0, 115.0, 117.0, 122.0, 50.0, 80.0, 72.0, 43.0, 48.0, 30.0, 21.0, 17.0,
        34.0, 19.0, 86.0, 119.0, 88.0, 109.0, 114.0, 81.0, 123.0, 45.0, 62.0, 80.0, 39.0, 17.0,
        32.0, 16.0,
    ];
    for (second, tps) in jumpy.iter().enumerate() {
        let insight = engine.observe(&paging(second as u64, *tps, 0), defaults());
        assert!(!insight.is_material_drop(), "{second}: {}", insight.summary);
    }
    // A runtime that holds 50 ± 1 tok/s: 38 is a slowdown, 44 is not (less
    // than a fifth below its usual speed).
    let steady = |slow: f64| {
        let mut samples: Vec<Sample> = (0..20)
            .map(|second| paging(second, 49.0 + (second % 3) as f64, 0))
            .collect();
        samples.extend((20..24).map(|second| paging(second, slow, 0)));
        observe_all(&mut CorrelationEngine::default(), &mut samples);
        samples.pop().unwrap().correlation
    };
    assert!(!steady(44.0).is_material_drop());
    let slowed = steady(38.0);
    assert!(slowed.is_material_drop());
    assert_eq!(
        slowed.summary,
        "gen ↓24.0% (50.0→38.0 tok/s) · cause unknown"
    );
    assert_eq!(slowed.cause, CorrelationCause::None);
    assert!(slowed.lead.is_empty() && slowed.details.is_empty());
}

#[test]
fn a_slowdown_with_nothing_else_unusual_becomes_the_usual_speed_after_thirty_seconds() {
    let samples = after_usual((10..60).map(|second| paging(second, 30.0, 0)).collect());
    assert!(samples[41].correlation.is_material_drop());
    let settled = &samples[42].correlation;
    assert_eq!(settled.direction, ThroughputDirection::Flat);
    assert_eq!(
        settled.ended,
        Some(DropEnd {
            finished: false,
            settled: true,
            seconds: 32.0,
            low: 30.0,
            rate: 30.0,
            reference: 50.0,
        })
    );
    // From then on thirty is the usual speed: nothing more is reported.
    assert!(
        samples[43..]
            .iter()
            .all(|sample| !sample.correlation.is_material_drop()
                && sample.correlation.ended.is_none())
    );
    assert_eq!(samples[59].correlation.delta_percent, Some(0.0));
    assert_eq!(
        journal_rows(&samples, &["SLOWDOWN", "RECOVERED", "SETTLED"]),
        vec![
            (
                "SLOWDOWN".to_owned(),
                "gen ↓40.0% (50.0→30.0 tok/s) · usual → slow median → Cause unknown. No matching signal. Check the runtime log for this interval.".to_owned()
            ),
            (
                "SETTLED".to_owned(),
                "holding 30.0 tok/s for 32s, down from 50.0 · nothing else unusual; now the usual speed".to_owned()
            ),
        ]
    );
}

#[test]
fn a_signal_at_its_usual_level_is_not_the_reason_and_one_that_grew_says_from_what() {
    // Paging ran at the same rate while speed was usual: it is not what
    // changed when speed fell.
    let swap = defaults().swap_warn_rate * 2;
    let mut samples: Vec<Sample> = (0..10).map(|second| paging(second, 50.0, swap)).collect();
    samples.extend((10..14).map(|second| paging(second, 25.0, swap)));
    // Then it grew fourfold.
    samples.extend((14..16).map(|second| paging(second, 25.0, swap * 4)));
    observe_all(&mut CorrelationEngine::default(), &mut samples);
    let held = &samples[13].correlation;
    assert!(held.is_material_drop());
    assert_eq!(held.cause, CorrelationCause::None, "{}", held.summary);
    assert!(held.unusual.is_empty());
    let grew = &samples[15].correlation;
    assert_eq!(grew.cause, CorrelationCause::Paging);
    assert_eq!(
        grew.lead,
        format!("paging {} (usual {})", rate(swap * 4), rate(swap))
    );
}

#[test]
fn each_signal_that_is_unusual_beside_a_slowdown_is_named_host_limits_first() {
    let compression = defaults().compression_warn_rate * 2;
    let usual = |second: u64| {
        let mut sample = paging(second, 50.0, 0);
        sample.disk.read = Some(0);
        sample.disk.write = Some(0);
        sample.pressure = "GREEN".into();
        sample.thermal_state.level = Some(ThermalLevel::Nominal);
        sample.llm_waiting_requests = Some(0);
        sample.llm_model_memory = Some(80);
        sample.llm_model_memory_max = Some(100);
        sample.llm_count = 1;
        sample.llm_cpu = 95.0;
        sample
    };
    let slowed = |change: &dyn Fn(Sample) -> Sample| {
        let mut samples: Vec<Sample> = (0..10).map(usual).collect();
        samples.extend((10..13).map(|second| {
            let mut sample = usual(second);
            sample.llm_generation_tps = Some(25.0);
            change(sample)
        }));
        observe_all(&mut CorrelationEngine::default(), &mut samples);
        samples.pop().unwrap().correlation
    };
    type Change = Box<dyn Fn(Sample) -> Sample>;
    let cases: Vec<(CorrelationCause, String, Change)> = vec![
        (
            CorrelationCause::Thermal,
            "thermal pressure heavy".into(),
            Box::new(|mut s| {
                s.thermal_state.level = Some(ThermalLevel::Heavy);
                s
            }),
        ),
        (
            CorrelationCause::Thermal,
            "CPU speed limit 60%".into(),
            Box::new(|mut s| {
                s.thermal_state.cpu_speed_limit = Some(60);
                s
            }),
        ),
        (
            CorrelationCause::MemoryPressure,
            "memory pressure critical".into(),
            Box::new(|mut s| {
                s.pressure = "RED".into();
                s
            }),
        ),
        (
            CorrelationCause::MemoryPressure,
            "memory pressure watch".into(),
            Box::new(|mut s| {
                s.pressure = "YELLOW".into();
                s
            }),
        ),
        (
            CorrelationCause::DiskIo,
            "disk read 900.0 MiB/s · 40 SSD cache blocks loaded (usual none)".into(),
            Box::new(|s| with_disk(s, 900 * MIB, 40)),
        ),
        (
            CorrelationCause::DiskIo,
            "1 SSD cache block saved (usual none)".into(),
            Box::new(|mut s| {
                s.disk.saves = 1;
                s
            }),
        ),
        (
            CorrelationCause::ConcurrentPrefill,
            "35.6k prefill beside generation".into(),
            Box::new(|s| beside(s, 35_628, true)),
        ),
        (
            CorrelationCause::Compression,
            format!("compression {} (usual none)", rate(compression)),
            Box::new(move |mut s| {
                s.compress = compression;
                s
            }),
        ),
        (
            CorrelationCause::Queueing,
            "2 waiting (usual 0)".into(),
            Box::new(|mut s| {
                s.llm_waiting_requests = Some(2);
                s
            }),
        ),
        (
            CorrelationCause::ModelMemory,
            "model MEM 95% of ceiling (usual 80%)".into(),
            Box::new(|mut s| {
                s.llm_model_memory = Some(95);
                s
            }),
        ),
        (
            CorrelationCause::MetalMemory,
            "Metal MEM 100% (usual 97%)".into(),
            Box::new(|mut s| {
                s.gpu_in_use = Some(100);
                s
            }),
        ),
        (
            CorrelationCause::Cpu,
            "runtime CPU 380% (usual 95%)".into(),
            Box::new(|mut s| {
                s.llm_cpu = 380.0;
                s
            }),
        ),
        (
            CorrelationCause::GpuIdle,
            "GPU 40% (usual 99%)".into(),
            Box::new(|mut s| {
                s.gpu_util = Some(40);
                s
            }),
        ),
    ];
    for (cause, lead, change) in &cases {
        let insight = slowed(change.as_ref());
        assert_eq!(insight.cause, *cause, "{}", insight.summary);
        assert_eq!(&insight.lead, lead);
        assert_eq!(insight.unusual, vec![*cause]);
        assert_eq!(insight.notes, vec![lead.clone()]);
        assert_eq!(insight.note(*cause), Some(lead.as_str()));
        // What it is judged against: slow from a fifth below the usual 50.
        assert_eq!(insight.usual_speed, Some((50.0, 40.0)));
        assert_eq!(
            insight.event_key,
            Some(CorrelationKey {
                direction: ThroughputDirection::Down,
                cause: *cause,
            })
        );
    }
    // A change short of mattering is not named: memory a point higher, a
    // prompt a few tokens longer, compression under its warning rate, a
    // little more CPU, a GPU still mostly busy.
    let quiet = slowed(&|mut s| {
        s.llm_cpu = 130.0;
        s.gpu_util = Some(85);
        s.llm_model_memory = Some(81);
        s.llm_requests[0].prompt += 500;
        s.compress = compression / 4;
        s
    });
    assert_eq!(quiet.cause, CorrelationCause::None, "{}", quiet.summary);

    // Several at once: the host's limits lead, the summary names two, the
    // details all of them.
    let both = slowed(&|mut s| {
        s.thermal_state.level = Some(ThermalLevel::Moderate);
        s.llm_waiting_requests = Some(2);
        s
    });
    assert_eq!(
        both.note(CorrelationCause::Queueing),
        Some("2 waiting (usual 0)")
    );
    assert_eq!(both.note(CorrelationCause::Paging), None);
    // An idle GPU is what a slowdown looks like: it is named last.
    let starved = slowed(&|mut s| {
        s.gpu_util = Some(40);
        s.llm_cpu = 380.0;
        s
    });
    assert_eq!(
        starved.unusual,
        vec![CorrelationCause::Cpu, CorrelationCause::GpuIdle]
    );
    assert_eq!(starved.marked_samples(), 3, "known at its third sample");
    let mut later = starved.clone();
    later.episode.as_mut().unwrap().samples = 4;
    assert_eq!(later.marked_samples(), 1);
    assert_eq!(both.cause, CorrelationCause::Thermal);
    assert_eq!(
        both.summary,
        "gen ↓50.0% (50.0→25.0 tok/s) · unusual: thermal pressure moderate + 2 waiting (usual 0)"
    );
    assert_eq!(
        both.details,
        "thermal limiting · thermal pressure moderate · 2 waiting (usual 0)"
    );
    assert_eq!(
        both.unusual,
        vec![CorrelationCause::Thermal, CorrelationCause::Queueing]
    );
}

#[test]
fn heat_is_a_slowdowns_reason_only_while_macos_raises_its_thermal_pressure() {
    use ThermalLevel::{Heavy, Moderate, Nominal};
    // Ten samples at the usual speed, then three at half of it, with the
    // pressure level each was read at (`None`: it could not be read).
    let run = |usual: Option<ThermalLevel>, slow: Option<ThermalLevel>| {
        let mut samples: Vec<Sample> = (0..13)
            .map(|second| {
                let slowed = second >= 10;
                let mut sample = paging(second, if slowed { 25.0 } else { 50.0 }, 0);
                sample.thermal_state.level = if slowed { slow } else { usual };
                sample
            })
            .collect();
        observe_all(&mut CorrelationEngine::default(), &mut samples);
        samples.pop().unwrap().correlation
    };
    // Nominal names nothing, and neither does a level never read.
    for level in [Some(Nominal), None] {
        let insight = run(level, level);
        assert!(insight.is_material_drop(), "{level:?}");
        assert_eq!(insight.cause, CorrelationCause::None, "{level:?}");
        assert!(insight.unusual.is_empty(), "{level:?}");
    }
    // A raised level names heat.
    let hot = run(Some(Nominal), Some(Moderate));
    assert_eq!(hot.cause, CorrelationCause::Thermal);
    assert_eq!(hot.lead, "thermal pressure moderate");
    assert_eq!(
        hot.summary,
        "gen ↓50.0% (50.0→25.0 tok/s) · unusual: thermal pressure moderate"
    );
    // A level that held while speed was usual is not the reason; heat that
    // rises from it is.
    assert_eq!(
        run(Some(Moderate), Some(Moderate)).cause,
        CorrelationCause::None
    );
    assert_eq!(
        run(Some(Moderate), Some(Heavy)).lead,
        "thermal pressure heavy"
    );
}

#[test]
fn a_prompt_several_times_longer_is_new_work_and_is_learned_not_called_slow() {
    let long = |second: u64| {
        let mut sample = paging(second, 30.0, 0);
        sample.llm_requests[0].prompt = 203_379;
        sample
    };
    let samples = after_usual((10..30).map(long).collect());
    // Slower than the shorter prompt ran, and expected to be: it is never
    // a slowdown, and once seen it has a usual speed of its own.
    assert!(samples.iter().all(|s| !s.correlation.is_material_drop()));
    assert!(samples.iter().all(|s| !s.correlation.slow));
    assert_eq!(samples[17].correlation.usual_speed, None);
    let learned = &samples[29].correlation;
    assert_eq!(learned.usual_speed.unwrap().0, 30.0);
    assert!(
        learned.usual_for.starts_with("1 request · 205."),
        "{}",
        learned.usual_for
    );
}

#[test]
fn a_stall_inside_a_slowdown_is_journaled_once_and_the_slowdown_is_not_repeated() {
    let swap = defaults().swap_warn_rate * 2;
    let mut rest: Vec<Sample> = (10..14).map(|second| paging(second, 25.0, swap)).collect();
    // The request goes quiet, stalls for two polls, then resumes slow.
    let mut quiet = paging(14, 0.0, swap);
    quiet.llm_requests[0].idle_for = Some(Duration::from_secs_f64(0.9));
    rest.push(quiet);
    for (second, idle) in [(15, 2.0), (16, 3.1)] {
        let mut stalled = paging(second, 0.0, swap);
        stalled.llm_requests[0].idle_for = Some(Duration::from_secs_f64(idle));
        rest.push(stalled);
    }
    rest.extend((17..20).map(|second| paging(second, 25.0, swap)));
    let samples = after_usual(rest);
    // Going quiet is neither slow nor back to usual: the slowdown holds,
    // at the speed it had.
    assert!(samples[14].correlation.is_material_drop());
    assert!(!samples[14].correlation.slow);
    assert!(samples[14].correlation.summary.contains("50.0→25.0"));
    let stall = &samples[15].correlation;
    assert_eq!(stall.cause, CorrelationCause::Stall);
    assert!(stall.slow && stall.unusual.is_empty());
    assert_eq!(stall.summary, format!("gen stalled · {}", stall.lead));
    assert_eq!(stall.episode.unwrap().samples, 6);
    assert!(samples[17].correlation.repeat);
    let rows = journal_rows(&samples, &["SLOWDOWN", "STALL", "RESUMED"]);
    assert_eq!(
        rows.iter()
            .map(|(state, _)| state.as_str())
            .collect::<Vec<_>>(),
        ["SLOWDOWN", "STALL", "RESUMED"]
    );
}

#[test]
fn a_slowdown_that_repeats_its_reason_within_a_minute_is_one_journal_story() {
    let swap = defaults().swap_warn_rate * 2;
    let burst = |from: u64| -> Vec<Sample> {
        (from..from + 5)
            .map(|second| paging(second, 25.0, swap))
            .chain((from + 5..from + 10).map(|second| paging(second, 50.0, 0)))
            .collect()
    };
    // Two bursts ten seconds apart, and a third two minutes later.
    let mut rest = burst(10);
    rest.extend(burst(20));
    rest.extend(burst(140));
    let samples = after_usual(rest);
    assert!(samples[22].correlation.is_material_drop());
    assert!(samples[22].correlation.repeat);
    assert!(
        samples[27].correlation.ended.is_none(),
        "told as part of the first: its end is not a row either"
    );
    let rows = journal_rows(&samples, &["SLOWDOWN", "RECOVERED"]);
    assert_eq!(
        rows.iter()
            .map(|(state, _)| state.as_str())
            .collect::<Vec<_>>(),
        ["SLOWDOWN", "RECOVERED", "SLOWDOWN", "RECOVERED"]
    );
}

#[test]
fn a_slowdown_waits_while_nothing_generates_and_is_over_after_thirty_idle_seconds() {
    let idle = |second: u64| {
        let mut sample = paging(second, 0.0, 0);
        sample.llm_generation_tps_live = false;
        sample.llm_requests.clear();
        sample.llm_active_requests = Some(0);
        sample
    };
    let swap = defaults().swap_warn_rate * 2;
    let samples = after_usual(vec![
        paging(10, 25.0, swap),
        paging(11, 25.0, swap),
        // Between two requests there is no speed to judge.
        idle(12),
        paging(13, 25.0, swap),
        paging(14, 25.0, swap),
        paging(15, 25.0, swap),
        paging(16, 25.0, swap),
        idle(17),
        paging(18, 25.0, swap),
        // Idle for longer than a slowdown takes to settle: it is over.
        idle(19),
        paging(50, 25.0, swap),
    ]);
    assert_eq!(
        samples[12].correlation.direction,
        ThroughputDirection::Unknown
    );
    // The first poll after a pause covers part of an interval: not judged.
    assert!(!samples[13].correlation.is_material_drop());
    assert!(
        !samples[13].correlation.slow,
        "a partial interval is never slow"
    );
    assert!(!samples[14].correlation.is_material_drop());
    let began = &samples[16].correlation;
    assert!(
        began.is_material_drop(),
        "three whole slow polls of generation"
    );
    assert_eq!(began.episode.unwrap().seconds, 2.0);
    assert!(!samples[17].correlation.is_material_drop());
    assert!(samples[18].correlation.is_material_drop(), "it continues");
    assert_eq!(samples[18].correlation.episode.unwrap().samples, 4);
    assert!(samples[18].correlation.repeat);
    assert!(!samples[20].correlation.is_material_drop(), "a new start");
}

#[test]
fn usual_values_belong_to_one_model_and_remote_or_idle_rates_teach_nothing() {
    let mut engine = CorrelationEngine::default();
    for second in 0..10 {
        engine.observe(&paging(second, 50.0, 0), defaults());
    }
    assert_eq!(engine.speed.level(), Some(50.0));
    // A rate kept from the last request, with nothing running, is not one.
    let mut retained = paging(10, 0.0, 0);
    retained.llm_requests.clear();
    retained.llm_active_requests = Some(0);
    let insight = engine.observe(&retained, defaults());
    assert_eq!(insight.direction, ThroughputDirection::Unknown);
    assert!(insight.summary.is_empty());
    assert_eq!(engine.speed.level(), Some(50.0));
    // Another model starts from nothing.
    let mut other = paging(11, 20.0, 0);
    other.llm_model = "another".into();
    let insight = engine.observe(&other, defaults());
    assert_eq!(insight.direction, ThroughputDirection::Unknown);
    assert_eq!(insight.delta_percent, None);
    assert_eq!(engine.speed.level(), None);
    for second in 12..20 {
        let mut sample = paging(second, 20.0, 0);
        sample.llm_model = "another".into();
        engine.observe(&sample, defaults());
    }
    assert_eq!(engine.speed.level(), Some(20.0));
}

#[test]
fn a_slowdown_colours_its_samples_on_the_charts_of_what_was_unusual() {
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let fill = |history: &mut VecDeque<ChartPoint>, tone: Tone| {
        history.clear();
        history.extend((0..6).map(|_| ChartPoint::new(Some(10), tone)));
    };
    let tones = |history: &VecDeque<ChartPoint>| -> Vec<bool> {
        history
            .iter()
            .map(|point| point.tone == Tone::Unusual)
            .collect()
    };
    let reset = |collector: &mut Collector| {
        fill(&mut collector.generation_history, Tone::Green);
        fill(&mut collector.swap_history, Tone::Yellow);
        fill(&mut collector.compression_history, Tone::Green);
        fill(&mut collector.disk_history, Tone::Cyan);
        fill(&mut collector.load_history, Tone::Green);
        fill(&mut collector.gpu_history, Tone::Green);
        fill(&mut collector.prefill_history, Tone::Green);
        // A sample with no reading has nothing to colour.
        collector.swap_history[4].value = None;
    };
    reset(&mut collector);
    let mut sample = slowed_by_paging();

    // Known at its third slow sample: the two before it are marked too, on
    // the generation chart and on the chart of what was unusual.
    sample.correlation.episode.as_mut().unwrap().samples = 3;
    collector.mark_unusual(&sample);
    assert_eq!(
        tones(&collector.generation_history),
        [false, false, false, true, true, true]
    );
    assert_eq!(
        tones(&collector.swap_history),
        [false, false, false, true, false, true]
    );
    for history in [
        &collector.compression_history,
        &collector.disk_history,
        &collector.load_history,
        &collector.gpu_history,
        &collector.prefill_history,
    ] {
        assert!(tones(history).iter().all(|unusual| !unusual));
    }

    // After that, one sample at a time; a sample back at the usual speed
    // inside the slowdown keeps its own colour.
    reset(&mut collector);
    sample.correlation.episode.as_mut().unwrap().samples = 4;
    sample.correlation.slow = false;
    sample.correlation.unusual = vec![
        CorrelationCause::Compression,
        CorrelationCause::MemoryPressure,
        CorrelationCause::Thermal,
        CorrelationCause::ConcurrentPrefill,
        CorrelationCause::DiskIo,
        // Shown per request, not per sample: nothing to colour.
    ];
    collector.mark_unusual(&sample);
    assert!(tones(&collector.generation_history).iter().all(|u| !u));
    for history in [
        &collector.compression_history,
        &collector.disk_history,
        &collector.load_history,
        &collector.gpu_history,
        &collector.prefill_history,
    ] {
        assert_eq!(tones(history), [false, false, false, false, false, true]);
    }

    // A stall colours its own sample and the chart it points at.
    reset(&mut collector);
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Stall,
        lead: "no new token for 2s · disk read 900.0 MiB/s".into(),
        unusual: vec![CorrelationCause::DiskIo],
        stall_seconds: Some(2.0),
        slow: true,
        ..CorrelationInsight::default()
    };
    collector.mark_unusual(&sample);
    assert!(tones(&collector.generation_history)[5]);
    assert!(tones(&collector.disk_history)[5]);
    assert!(!tones(&collector.generation_history)[4]);

    // Colour means impact: outside a slowdown an unusually slow sample and
    // an unusual reading are said in Diagnostics, and nothing is painted.
    reset(&mut collector);
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Flat,
        slow: true,
        unusual: vec![CorrelationCause::GpuIdle],
        notes: vec!["GPU 40% (usual 99%)".into()],
        usual_speed: Some((50.0, 40.0)),
        ..CorrelationInsight::default()
    };
    collector.mark_unusual(&sample);
    for history in [
        &collector.generation_history,
        &collector.gpu_history,
        &collector.swap_history,
    ] {
        assert!(tones(history).iter().all(|unusual| !unusual));
    }

    // A sample with nothing unusual in it touches nothing.
    reset(&mut collector);
    sample.correlation = CorrelationInsight::default();
    collector.mark_unusual(&sample);
    assert!(tones(&collector.generation_history).iter().all(|u| !u));
}

#[test]
fn a_slowdown_put_on_the_gpu_marks_its_power_too_and_others_do_not() {
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let reset = |collector: &mut Collector| {
        let points = || {
            (0..6)
                .map(|_| ChartPoint::new(Some(10), Tone::Blue))
                .collect()
        };
        collector.gpu_history = points();
        collector.gpu_power_history = points();
        // A sample whose clock was held stays red.
        collector.gpu_power_history[5].tone = Tone::Red;
    };
    let unusual = |history: &VecDeque<ChartPoint>| -> Vec<bool> {
        history.iter().map(|p| p.tone == Tone::Unusual).collect()
    };
    // Heat put on the GPU: its load and its power are marked over the span.
    reset(&mut collector);
    let mut sample = slowed_by_paging();
    sample.correlation.episode.as_mut().unwrap().samples = 3;
    sample.correlation.unusual = vec![CorrelationCause::Thermal];
    collector.mark_unusual(&sample);
    assert_eq!(
        unusual(&collector.gpu_history),
        [false, false, false, true, true, true]
    );
    assert_eq!(
        unusual(&collector.gpu_power_history),
        [false, false, false, true, true, false]
    );
    assert_eq!(collector.gpu_power_history[5].tone, Tone::Red);
    // Paging alone leaves both GPU charts as they were.
    reset(&mut collector);
    let mut sample = slowed_by_paging();
    sample.correlation.episode.as_mut().unwrap().samples = 3;
    collector.mark_unusual(&sample);
    assert!(unusual(&collector.gpu_history).iter().all(|u| !u));
    assert!(unusual(&collector.gpu_power_history).iter().all(|u| !u));
}

#[test]
fn outside_a_slowdown_a_sample_still_says_what_is_unusual_in_it() {
    let usual = |second: u64| {
        let mut sample = paging(second, 50.0, 0);
        sample.llm_waiting_requests = Some(0);
        sample.llm_count = 1;
        sample.llm_cpu = 95.0;
        sample
    };
    let mut engine = CorrelationEngine::default();
    let mut observe = |sample: Sample| engine.observe(&sample, defaults());
    for second in 0..10 {
        observe(usual(second));
    }

    // One slow sample is not a slowdown, and is unusually slow all the same.
    let mut slow = usual(10);
    slow.llm_generation_tps = Some(25.0);
    let lone = observe(slow);
    assert!(lone.slow && !lone.is_material_drop());
    assert_eq!(lone.usual_speed, Some((50.0, 40.0)));
    assert!(lone.unusual.is_empty() && lone.summary.is_empty());
    assert_eq!(lone.marked_samples(), 1);

    // A reading of the host far from its usual value is unusual while
    // generation runs at its usual speed, and says what is usual.
    let mut busy = usual(11);
    busy.llm_cpu = 380.0;
    busy.gpu_util = Some(40);
    let found = observe(busy);
    assert!(!found.slow && !found.is_material_drop());
    assert_eq!(
        found.unusual,
        vec![CorrelationCause::Cpu, CorrelationCause::GpuIdle]
    );
    assert_eq!(
        found.note(CorrelationCause::Cpu),
        Some("runtime CPU 380% (usual 95%)")
    );
    assert_eq!(
        found.note(CorrelationCause::GpuIdle),
        Some("GPU 40% (usual 99%)")
    );
    // Nothing for the Journal: that is for slowdowns.
    assert!(found.summary.is_empty() && found.event_key.is_none());

    // The workload is not watched: another request and a queue are what
    // was asked for, and only ever the reason for a slowdown.
    let mut asked = beside(usual(12), 9_000, true);
    asked.llm_waiting_requests = Some(2);
    assert!(observe(asked).unusual.is_empty());

    // A burst that came and went leaves the usual value where it was. One
    // that holds for thirty seconds at the usual speed is the usual value
    // from then on.
    for second in 13..=44 {
        let mut sample = usual(second);
        sample.llm_cpu = 380.0;
        let insight = observe(sample);
        assert_eq!(
            insight.unusual,
            if second <= 43 {
                vec![CorrelationCause::Cpu]
            } else {
                Vec::new()
            },
            "second {second}"
        );
    }

    // With nothing generating there is no speed to judge, and the usual
    // speed is still known.
    let mut idle = usual(45);
    idle.llm_generation_tps = None;
    idle.llm_generation_tps_live = false;
    idle.llm_active_requests = Some(0);
    idle.llm_requests.clear();
    let idle = observe(idle);
    assert_eq!(idle.direction, ThroughputDirection::Unknown);
    assert_eq!(idle.usual_speed, Some((50.0, 40.0)));
    assert!(!idle.slow && idle.unusual.is_empty());
}

/// Two answers at once: a lane each on one scale, named by the id's tail.
/// A request that starts after another ended takes its lane. The usual
/// speed is for both together, so it is said in words, with no line.
#[test]
fn requests_sharing_the_model_get_a_lane_each() {
    let mut app = test_app(0);
    let mut sample = paging(30, 50.0, 0);
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Flat,
        usual_speed: Some((50.0, 40.0)),
        ..CorrelationInsight::default()
    };
    app.collector.current = sample;
    let generation: VecDeque<ChartPoint> = (0..16)
        .map(|_| ChartPoint::new(Some(500), Tone::Green))
        .collect();
    let (a, b, c) = ("chatcmpl-aaaaaa", "chatcmpl-bbbbbb", "chatcmpl-cccccc");
    let speeds = |pairs: &[(&str, u64)]| -> Vec<(String, u64)> {
        pairs
            .iter()
            .map(|(id, speed)| ((*id).to_owned(), *speed))
            .collect()
    };
    app.collector.generation_requests = (0..16)
        .map(|second| match second {
            0..6 => speeds(&[(a, 500)]),
            6..12 => speeds(&[(a, 300), (b, 200)]),
            _ => speeds(&[(b, 250), (c, 250)]),
        })
        .collect();
    // The request history numbers them as they arrived: a #1, b #2, c #3.
    for id in [a, b, c] {
        app.collector
            .request_history
            .observe(&[domain::RequestUsage {
                provider: app.collector.current.llm_provider.clone(),
                model: app.collector.current.llm_model.clone(),
                id: id.into(),
                prompt: 1_000,
                ..Default::default()
            }]);
    }
    let overview = chart_buffer(
        &app,
        60,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    );
    let title = buffer_rows(&overview).join("\n");
    assert!(
        title.contains("total 50.0 tok/s")
            && !title.contains("per request")
            && !title.contains("#3 "),
        "{title}"
    );
    let tall = chart_buffer(
        &app,
        60,
        16,
        "generation",
        &generation,
        ChartMetric::Generation,
    );
    assert!(!buffer_rows(&tall).join("\n").contains("tok/s · live"));
    app.charts.expanded = true;
    let buffer = chart_buffer(
        &app,
        60,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    );
    let rows = buffer_rows(&buffer);
    let text = rows.join("\n");
    // Two lanes, each named by its latest request's number: c took a's.
    let named = |name: &str| {
        rows.iter()
            .enumerate()
            .skip(1)
            .find_map(|(idx, row)| row.contains(name).then_some(idx))
    };
    let (first, second) = (named("#3 "), named("#2 "));
    assert!(first.is_some() && second.is_some(), "{text}");
    assert!(first < second, "{text}");
    assert!(!text.contains("#1 ") && !text.contains("cccccc"), "{text}");
    // The footer gives the shared axis. Each active lane has its own rate.
    assert!(!text.contains("   60 "), "{text}");
    assert!(!text.contains('┄') && !text.contains('━'), "{text}");
    assert!(
        [4, 8].into_iter().all(|y| buffer[(58, y)].bg == GREEN),
        "{text}"
    );
    assert!(rows[0].contains("total 50.0 tok/s"), "{text}");
    assert_eq!(text.matches("25.0 ").count(), 2, "{text}");
    // A reused lane must not connect request #1 to #3.
    assert!(!text.contains('┓') && !text.contains('┗'), "{text}");
    assert!(
        rows[9].contains("0–60 tok/s per request · usual 50.0"),
        "{text}"
    );

    // A compact sparkline shows the sum, with no per-request scale.
    let compact = buffer_rows(&chart_buffer(
        &app,
        60,
        4,
        "generation",
        &generation,
        ChartMetric::Generation,
    ))
    .join("\n");
    assert!(
        !compact.contains("per request") && !compact.contains("0–60"),
        "{compact}"
    );

    // One request at a time in the window: the summed chart and its line.
    app.collector.generation_requests = (0..16).map(|_| speeds(&[(a, 500)])).collect();
    let buffer = chart_buffer(
        &app,
        60,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    );
    let text = buffer_rows(&buffer).join("\n");
    assert!(!text.contains("aaaaaa"), "{text}");
    assert!(text.contains("┄ usual 50.0"), "{text}");
}

/// Session lanes as the generation chart is handed them: each sample's
/// speeds keyed `session:A`, the plot `height` rows of a 40-column panel.
fn session_lanes(samples: &[&[(&str, u64)]], height: u16) -> Vec<String> {
    let history: VecDeque<ChartPoint> = samples
        .iter()
        .map(|_| ChartPoint::new(Some(500), Tone::Green))
        .collect();
    let speeds: VecDeque<Vec<(String, u64)>> = samples
        .iter()
        .map(|sample| {
            sample
                .iter()
                .map(|(letter, speed)| {
                    (
                        format!("{}{letter}", crate::lane_chart::CONVERSATION_KEY),
                        *speed,
                    )
                })
                .collect()
        })
        .collect();
    let screen = render_view(40, height, |frame| {
        assert!(crate::lane_chart::requests(
            frame,
            frame.area(),
            &history,
            &speeds,
            samples.len(),
            ChartMetric::Generation,
            &|key| {
                (
                    key.strip_prefix(crate::lane_chart::CONVERSATION_KEY)
                        .unwrap_or(key)
                        .to_owned(),
                    Color::White,
                )
            },
        ));
    });
    screen.lines().map(str::to_owned).collect()
}

/// The row each lane's letter is on.
fn lane_rows(rows: &[String]) -> Vec<(String, usize)> {
    rows.iter()
        .enumerate()
        .filter_map(|(row, text)| {
            let label = text.chars().take(6).collect::<String>();
            let label = label.trim();
            label
                .starts_with(char::is_alphabetic)
                .then(|| (label.to_owned(), row))
        })
        .collect()
}

#[test]
fn lane_rates_belong_only_to_the_latest_poll() {
    // Exactly one chart column per poll. B has stopped and A sped up.
    let mut samples: Vec<&[(&str, u64)]> = vec![&[("A", 140), ("B", 210)]; 34];
    samples[33] = &[("A", 325)];
    let rows = session_lanes(&samples, 8);
    assert!(rows[2].contains("32.5 "), "{rows:#?}");
    assert!(!rows.join("\n").contains("21.0"), "{rows:#?}");
    assert!(rows[7].ends_with('─'), "{rows:#?}");
    assert!(rows[4..7].iter().all(|row| row.ends_with(' ')), "{rows:#?}");
}

/// The owner's five-session screens: lanes of different heights, in an
/// order that changed with whichever session wrote first in the window.
#[test]
fn session_lanes_are_equal_in_height_and_in_the_order_of_their_letters() {
    // E wrote first, then C beside it, then A beside C: by arrival the
    // lanes would be E, C, A.
    let arrival: Vec<&[(&str, u64)]> = (0..18)
        .map(|second| -> &[(&str, u64)] {
            match second {
                0..6 => &[("E", 400)],
                6..12 => &[("E", 300), ("C", 200)],
                _ => &[("C", 250), ("A", 250)],
            }
        })
        .collect();
    let rows = session_lanes(&arrival, 7);
    // Seven rows, three lanes: two rows each, the spare row empty on top.
    assert_eq!(
        lane_rows(&rows),
        [("A".into(), 1), ("C".into(), 3), ("E".into(), 5)],
        "{rows:#?}"
    );
    assert!(rows[0].trim().is_empty(), "{rows:#?}");
    // The same sessions in another order of arrival: the same places.
    let reversed: Vec<&[(&str, u64)]> = (0..18)
        .map(|second| -> &[(&str, u64)] {
            match second {
                0..6 => &[("A", 400)],
                6..12 => &[("A", 300), ("C", 200)],
                _ => &[("C", 250), ("E", 250)],
            }
        })
        .collect();
    assert_eq!(
        lane_rows(&session_lanes(&reversed, 7)),
        lane_rows(&rows),
        "a session keeps its place while the same sessions are in the window"
    );
    // A session keeps one lane from one request to the next: A wrote, paused
    // and wrote again, and no other session takes its lane in between.
    let pausing: Vec<&[(&str, u64)]> = (0..18)
        .map(|second| -> &[(&str, u64)] {
            match second {
                0..6 => &[("A", 400), ("B", 100)],
                6..12 => &[("C", 300)],
                _ => &[("A", 250), ("C", 250)],
            }
        })
        .collect();
    assert_eq!(
        lane_rows(&session_lanes(&pausing, 6)),
        [("A".into(), 0), ("B".into(), 2), ("C".into(), 4)]
    );
}

#[test]
fn lanes_short_of_a_row_each_keep_the_sessions_that_wrote_most_recently() {
    // Five sessions in the window and three rows: A and B wrote first and
    // stopped; C, D and E are the ones writing now.
    let samples: Vec<&[(&str, u64)]> = (0..12)
        .map(|second| -> &[(&str, u64)] {
            match second {
                0..4 => &[("A", 300), ("B", 300)],
                4..8 => &[("B", 200), ("E", 200), ("C", 200)],
                _ => &[("E", 200), ("D", 200), ("C", 200)],
            }
        })
        .collect();
    let rows = session_lanes(&samples, 3);
    assert_eq!(
        lane_rows(&rows),
        [("C".into(), 0), ("D".into(), 1), ("E".into(), 2)],
        "{rows:#?}"
    );
    let history: VecDeque<ChartPoint> = (0..12)
        .map(|_| ChartPoint::new(Some(500), Tone::Green))
        .collect();
    let speeds: VecDeque<Vec<(String, u64)>> = samples
        .iter()
        .map(|sample| {
            sample
                .iter()
                .map(|(letter, speed)| (format!("conversation:{letter}"), *speed))
                .collect()
        })
        .collect();
    assert_eq!(
        crate::lane_chart::requests_hidden(&history, &speeds, 12, 3),
        2
    );
    assert_eq!(
        crate::lane_chart::requests_hidden(&history, &speeds, 12, 5),
        0
    );

    // The generation chart's bottom edge counts the lanes left out.
    let mut app = test_app(0);
    app.collector.current = paging(30, 50.0, 0);
    let ids = ["r-a", "r-b", "r-c", "r-d", "r-e"];
    app.collector.generation_requests = (0..12)
        .map(|_| ids.iter().map(|id| ((*id).to_owned(), 100)).collect())
        .collect();
    for id in ids {
        app.collector
            .request_history
            .observe(&[domain::RequestUsage {
                provider: app.collector.current.llm_provider.clone(),
                model: app.collector.current.llm_model.clone(),
                id: id.into(),
                prompt: 1_000,
                ..Default::default()
            }]);
    }
    app.charts.expanded = true;
    let buffer = chart_buffer(&app, 60, 5, "generation", &history, ChartMetric::Generation);
    let rows = buffer_rows(&buffer);
    let text = rows.join("\n");
    assert!(rows[4].contains("per request · +2 more"), "{text}");
    assert_eq!(
        rows.iter()
            .filter(|row| row.contains(" #") && row.starts_with('│'))
            .count(),
        3,
        "{text}"
    );
}

#[test]
fn a_healthy_generation_chart_draws_its_usual_speed_dashed_and_grey() {
    let mut app = test_app(0);
    let mut sample = paging(30, 50.0, 0);
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Flat,
        usual_speed: Some((50.0, 40.0)),
        ..CorrelationInsight::default()
    };
    app.collector.current = sample;
    // Sixteen samples at the usual speed, one of them unusually slow.
    let mut generation = history_with_drop(500, 500, Tone::Green);
    generation[12] = ChartPoint::new(Some(200), Tone::Unusual);
    let buffer = chart_buffer(
        &app,
        60,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    );
    let rows = buffer_rows(&buffer);
    let text = rows.join("\n");
    // Nothing is slow: the usual speed is a dashed grey line, labelled on
    // the axis, so a fall shows before it is called a slowdown. The solid
    // anomaly line is for a slowdown alone.
    assert!(!text.contains("━ usual"), "{text}");
    let usual = rows
        .iter()
        .position(|row| row.contains('┄'))
        .expect("the usual-speed line");
    let label = rows[usual].trim_start_matches('│').trim_start();
    assert!(label.starts_with("50 "), "{text}");
    assert!((1..59)
        .filter(|x| buffer[(*x, usual as u16)].symbol() == "┄")
        .all(|x| buffer[(x, usual as u16)].fg == crate::theme::DIM));
    // The line sits inside the axis, not on its top row.
    assert!(usual > 0, "{text}");
    // The border names the line. No reason is given: nothing slowed.
    assert!(rows[9].contains("┄ usual 50.0"), "{text}");
    assert!(!text.contains('▼'), "{text}");
    // The slow sample alone is in the anomaly colour.
    assert_eq!(buffer[(55, 6)].fg, UNUSUAL);
    assert_eq!(buffer[(55, 6)].symbol(), "▅");
    assert_eq!(buffer[(55, usual as u16)].symbol(), "┄");
    assert!((43..59).all(|x| buffer[(x, 8)].bg == if x == 55 { UNUSUAL } else { GREEN }));

    // A narrow panel keeps the unit and lets the usual value go.
    let narrow = buffer_rows(&chart_buffer(
        &app,
        18,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    ));
    assert!(
        narrow[0].contains("50.0/s") && narrow[9].contains("tok/s"),
        "{narrow:?}"
    );
    assert!(!narrow[9].contains("usual"), "{}", narrow[9]);

    // Before a usual speed is known there is nothing to say about it.
    app.collector.current.correlation = CorrelationInsight::default();
    let unknown = buffer_rows(&chart_buffer(
        &app,
        60,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    ));
    assert!(!unknown.join("\n").contains("usual"));
}

#[test]
fn dips_that_come_and_go_become_part_of_the_usual_range() {
    // Two slow polls and back, again and again: never three in a row, so
    // never a slowdown, and each dip is learned as something this runtime
    // does. Before long three in a row are ordinary too.
    let mut engine = CorrelationEngine::default();
    let mut second = 0;
    let mut observe = |engine: &mut CorrelationEngine, tps: f64| {
        second += 1;
        engine.observe(&paging(second, tps, 0), defaults())
    };
    for _ in 0..10 {
        observe(&mut engine, 50.0);
    }
    for _ in 0..12 {
        for tps in [25.0, 25.0, 50.0] {
            assert!(!observe(&mut engine, tps).is_material_drop());
        }
    }
    for _ in 0..4 {
        let insight = observe(&mut engine, 25.0);
        assert!(!insight.is_material_drop(), "{}", insight.summary);
    }
}

#[test]
fn a_stall_names_everything_the_host_was_doing_beside_it() {
    let mut stalled = beside(paging(3, 0.0, PAGING_ACTIVE_ENTER_RATE), 9_000, false);
    for request in &mut stalled.llm_requests {
        request.idle_for = Some(Duration::from_secs_f64(2.2));
    }
    stalled.gpu_util = Some(40);
    stalled.compress = defaults().compression_warn_rate;
    stalled.pressure = "YELLOW".into();
    stalled.disk = domain::DiskActivity {
        write: Some(64 * MIB),
        ..Default::default()
    };
    let insight = CorrelationEngine::default().observe(&stalled, defaults());
    assert_eq!(insight.cause, CorrelationCause::Stall);
    assert_eq!(
        insight.lead,
        format!(
            "no new token for 2s · GPU 40% · disk write 64.0 MiB/s · paging {} · compression {} · memory pressure · 2 requests running",
            rate(PAGING_ACTIVE_ENTER_RATE),
            rate(defaults().compression_warn_rate)
        )
    );
    // No usual speed is needed to see a stall, and none is learned from it.
    assert!(insight.episode.is_none());
}

#[test]
fn diagnostics_and_the_expanded_chart_say_what_a_slowdown_is_judged_against() {
    let mut sample = slowed_by_paging();
    sample.llm_observed_at = Some(SystemTime::now());
    sample.correlation.notes = vec![
        "paging 2.0 MiB/s (usual none)".into(),
        "GPU 40% (usual 99%)".into(),
    ];
    sample.correlation.unusual = vec![CorrelationCause::Paging, CorrelationCause::GpuIdle];
    sample.correlation.usual_speed = Some((50.0, 40.0));
    let lines = crate::report::diagnostic_lines(&sample, None);
    let at = |text: &str| lines.iter().position(|line| line == text);
    assert!(at("Usual generation speed 50.0 tok/s · slow below 40.0").is_some());
    assert!(
        at("Unusual: paging 2.0 MiB/s (usual none)") < at("Unusual: GPU 40% (usual 99%)"),
        "{lines:?}"
    );
    assert!(at("Unusual: GPU 40% (usual 99%)") < at("CONNECTION"));
    let mut report = Vec::new();
    crate::report::write_static(&mut report, &sample, 2, defaults(), Platform::MacOs).unwrap();
    let report = String::from_utf8(report).unwrap();
    assert!(
        report.contains("USUAL SPEED   50.0 tok/s · slow below 40.0"),
        "{report}"
    );

    // An expanded generation chart names the same two figures in its title.
    let mut app = test_app(0);
    app.collector.current = sample.clone();
    app.charts.expanded = true;
    let generation = history_with_drop(500, 250, Tone::Unusual);
    let top = buffer_rows(&chart_buffer(
        &app,
        140,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    ))
    .remove(0);
    assert!(top.contains("usual 50.0 · slow below 40.0"), "{top}");
    assert!(top.contains("slow 12s · low 25.0"), "{top}");
    // No other chart claims it, and neither does the Overview's compact one.
    let paging_chart = buffer_rows(&chart_buffer(
        &app,
        110,
        10,
        "paging / I/O",
        &generation,
        ChartMetric::Swap,
    ))
    .remove(0);
    assert!(!paging_chart.contains("usual"), "{paging_chart}");
    app.charts.expanded = false;
    let compact = buffer_rows(&chart_buffer(
        &app,
        110,
        10,
        "generation",
        &generation,
        ChartMetric::Generation,
    ))
    .remove(0);
    assert!(!compact.contains("usual"), "{compact}");

    // Outside a slowdown the figures stay, and a reading that is unusual
    // on its own is still listed, here and in the one-shot report.
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Flat,
        unusual: vec![CorrelationCause::GpuIdle],
        notes: vec!["GPU 40% (usual 99%)".into()],
        usual_speed: Some((50.0, 40.0)),
        ..CorrelationInsight::default()
    };
    let lines = crate::report::diagnostic_lines(&sample, None);
    assert!(lines
        .iter()
        .any(|line| line.starts_with("Usual generation speed")));
    assert!(lines.contains(&"Unusual: GPU 40% (usual 99%)".to_owned()));
    let mut report = Vec::new();
    crate::report::write_static(&mut report, &sample, 2, defaults(), Platform::MacOs).unwrap();
    let report = String::from_utf8(report).unwrap();
    assert!(
        report.contains("UNUSUAL       GPU 40% (usual 99%)"),
        "{report}"
    );
    assert!(!report.contains("SLOWDOWN"), "{report}");

    // With nothing unusual, nothing is listed.
    sample.correlation.unusual.clear();
    sample.correlation.notes.clear();
    let lines = crate::report::diagnostic_lines(&sample, None);
    assert!(!lines.iter().any(|line| line.starts_with("Unusual:")));
}

#[test]
fn speed_is_judged_against_earlier_samples_of_similar_work() {
    let mut engine = CorrelationEngine::default();
    let mut observe = |sample: Sample| engine.observe(&sample, defaults());
    let alone = |second: u64, tps: f64| paging(second, tps, 0);
    // A second pair of requests from second 20: what one pair alone runs
    // at judges nothing.
    let pair = |second: u64, tps: f64| {
        let mut sample = beside(paging(second, tps, 0), 60_000, false);
        if second >= 20 {
            sample.llm_requests[1].id = "another".into();
        }
        sample
    };
    let long = |second: u64, tps: f64| {
        let mut sample = paging(second, tps, 0);
        sample.llm_requests[0].prompt = 240_000;
        sample
    };
    for second in 0..10 {
        observe(alone(second, 50.0));
    }
    // Two requests writing at once, never seen before: there is nothing
    // like it to compare with, so it is learned rather than called slow
    // against a lone request's speed.
    let first = observe(pair(10, 30.0));
    assert!(!first.slow && !first.is_material_drop());
    assert_eq!(first.usual_speed, None);

    // Once two requests have run at that speed it is their usual speed,
    // and a lone request is still judged against lone ones.
    for second in 11..30 {
        observe(pair(second, 30.0));
    }
    let two = observe(pair(30, 30.0));
    assert!(!two.slow && two.unusual.is_empty(), "{}", two.summary);
    assert_eq!(two.usual_speed.unwrap().0, 30.0);
    assert_eq!(two.usual_for, "2 requests · 131.2k context");
    let one = observe(alone(31, 50.0));
    assert!(!one.slow);
    assert_eq!(one.usual_speed.unwrap().0, 50.0);
    assert_eq!(one.usual_for, "1 request · 69.5k context");

    // The same holds for a context several times longer: slower, and
    // usual for that context, while the shorter one keeps its own speed.
    for second in 32..50 {
        observe(long(second, 36.0));
    }
    let longer = observe(long(50, 36.0));
    assert!(!longer.slow, "{}", longer.summary);
    assert_eq!(longer.usual_speed.unwrap().0, 36.0);
    assert_eq!(longer.usual_for, "1 request · 242.5k context");
    let short = observe(alone(51, 36.0));
    assert!(short.slow, "36 tok/s is slow for the shorter context");
    assert_eq!(short.usual_speed.unwrap().0, 50.0);

    // Three slow samples of familiar work are a slowdown, and the request
    // count, already allowed for, is not given as its reason.
    // The first poll with a changed writer set spans a partial interval.
    let slowdown = (52..56)
        .map(|second| observe(pair(second, 12.0)))
        .last()
        .unwrap();
    assert!(slowdown.is_material_drop());
    assert_eq!(
        slowdown.cause,
        CorrelationCause::None,
        "{}",
        slowdown.summary
    );
    assert_eq!(
        slowdown.summary,
        "gen ↓60.0% (30.0→12.0 tok/s) · cause unknown"
    );
}

/// A 73-token reply at 130 tok/s takes about half a second: its only poll
/// divides its tokens over an interval it wrote for part of. On one server
/// that read 76 tok/s against a usual 131 and was marked unusual alone.
#[test]
fn a_request_that_starts_or_ends_between_polls_is_shown_not_judged() {
    let mut engine = CorrelationEngine::default();
    let request = |id: &str, second: u64, tps: f64| {
        let mut sample = paging(second, tps, 0);
        for running in &mut sample.llm_requests {
            running.id = id.into();
        }
        sample
    };
    let mut second = 0;
    // Short replies at about 130 tok/s, four polls each, teach the usual.
    for reply in 0..6 {
        for _ in 0..4 {
            let sample = request(&format!("r{reply}"), second, 130.0);
            engine.observe(&sample, defaults());
            second += 1;
        }
    }
    // The reply whose only poll is a partial interval.
    let short = engine.observe(&request("short", second, 76.0), defaults());
    assert!(!short.slow, "a partial interval is never slow");
    assert!(!short.is_material_drop());
    // The same speed over whole intervals of one request is unusual.
    let mut judged = Vec::new();
    for _ in 0..3 {
        second += 1;
        judged.push(engine.observe(&request("long", second, 76.0), defaults()));
    }
    assert!(!judged[0].slow, "its first poll is partial too");
    assert!(
        judged[1].slow && judged[2].slow,
        "whole intervals are judged"
    );
}

/// A prompt being read is the model's performance too: a slow prefill is
/// found by the same rule as a slow answer, against prefill's own usual
/// speed, and drawn on the prefill chart.
#[test]
fn a_slow_prefill_is_found_named_and_drawn_like_a_slow_answer() {
    let reading = |second: u64, tps: f64, swap: u64| {
        let mut sample = paging(second, 0.0, swap);
        sample.llm_status = "prefilling".into();
        sample.llm_generation_tps = None;
        sample.llm_generation_tps_live = false;
        sample.llm_prefill_tps = Some(tps);
        sample.llm_prefill_tps_live = true;
        for request in &mut sample.llm_requests {
            request.prompt = 30_000;
            request.cached = Some(0);
            request.output = None;
            request.output_tps = None;
            request.idle_for = None;
            // Read deep into the prompt: prefill is judged at the depth it
            // has reached, where every one of these polls stands.
            request.prefilled = Some(15_000 + second * 100);
        }
        sample
    };
    let swap = defaults().swap_warn_rate * 2;
    // Gradual prefill changes alone should not paint an unexplained warning.
    for (rate, traffic, warning) in [(370.0, 0, false), (370.0, swap, true), (250.0, 0, true)] {
        let mut run: Vec<_> = (0..40).map(|second| reading(second, 407.5, 0)).collect();
        run.extend((40..54).map(|second| reading(second, rate, traffic)));
        observe_all(&mut CorrelationEngine::default(), &mut run);
        let event = run[40..]
            .iter()
            .find(|sample| sample.correlation.is_material_drop());
        assert_eq!(event.is_some(), warning, "{rate} tok/s with swap {traffic}");
        if let Some(event) = event {
            if traffic > 0 {
                assert!(event
                    .correlation
                    .unusual
                    .contains(&CorrelationCause::Paging));
            } else {
                assert!(!crate::diagnosis::slowdown_next_step(event).contains("draft model"));
            }
        }
    }
    let mut samples: Vec<Sample> = (0..12).map(|second| reading(second, 180.0, 0)).collect();
    samples.extend((12..18).map(|second| reading(second, 70.0, swap)));
    let mut engine = CorrelationEngine::default();
    observe_all(&mut engine, &mut samples);

    let usual = &samples[11].correlation;
    assert_eq!(usual.phase, domain::Phase::Prefill);
    assert!(!usual.is_material_drop());
    assert_eq!(usual.usual_speed.map(|(speed, _)| speed), Some(180.0));
    assert!(
        !samples[13].correlation.is_material_drop(),
        "two slow polls"
    );
    let slow = &samples[14].correlation;
    assert!(slow.is_material_drop(), "three slow polls of prefill");
    assert_eq!(slow.phase, domain::Phase::Prefill);
    assert!(
        slow.summary
            .starts_with("prefill ↓61.1% (180.0→70.0 tok/s)"),
        "{}",
        slow.summary
    );
    assert!(
        slow.unusual.contains(&CorrelationCause::Paging),
        "{:?}",
        slow.summary
    );
    assert!(slow.concerns(ChartMetric::Prefill) && !slow.concerns(ChartMetric::Generation));
    // Generation has learned nothing from prompts being read.
    assert_eq!(engine.speed.level(), None);

    // It is drawn on the prefill chart, with paging beside it.
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    for _ in 0..4 {
        for history in [
            &mut collector.view.prefill_history,
            &mut collector.view.generation_history,
            &mut collector.view.swap_history,
        ] {
            push_history_with_tone(history, Some(700), Tone::Green, 60);
        }
    }
    collector.mark_unusual(&samples[14]);
    let marked = |history: &VecDeque<ChartPoint>| {
        history
            .iter()
            .filter(|point| point.tone == Tone::Unusual)
            .count()
    };
    assert_eq!(marked(&collector.prefill_history), 3);
    assert_eq!(marked(&collector.swap_history), 3);
    assert_eq!(marked(&collector.generation_history), 0);
    assert!(crate::drop_marks::tag(slow, 40).contains("with prefill drop"));

    // An answer being written beside a prompt keeps the finding on generation.
    let mut both = beside(paging(20, 50.0, 0), 30_000, true);
    both.llm_prefill_tps = Some(70.0);
    both.llm_prefill_tps_live = true;
    assert_eq!(
        engine.observe(&both, defaults()).phase,
        domain::Phase::Generation
    );
}

/// Speculative decoding earning less is a slowdown on a healthy machine: it
/// is named as the reason, with the machine said not to be the limit.
#[test]
fn a_slowdown_from_fewer_draft_tokens_accepted_says_so() {
    let with_drafts = |second: u64, tps: f64, acceptance: f64| {
        let mut sample = paging(second, tps, 0);
        sample.llm_draft_acceptance = Some(acceptance);
        sample
    };
    let mut samples: Vec<Sample> = (0..12).map(|s| with_drafts(s, 60.0, 0.8)).collect();
    samples.extend((12..16).map(|s| with_drafts(s, 30.0, 0.35)));
    observe_all(&mut CorrelationEngine::default(), &mut samples);
    let slow = &samples[15].correlation;
    assert!(slow.is_material_drop());
    assert_eq!(
        slow.cause,
        CorrelationCause::DraftAcceptance,
        "{}",
        slow.summary
    );
    assert!(
        slow.lead.contains("draft acceptance 35% (usual 80%)"),
        "{}",
        slow.lead
    );
    let mut sample = samples[15].clone();
    sample.llm_source = TelemetrySource::Live;
    assert!(crate::diagnosis::slowdown_next_step(&sample).contains("draft model"));
    assert_eq!(
        crate::drop_marks::chart_of(CorrelationCause::DraftAcceptance),
        None
    );

    // The generation chart's edge says what it is earning.
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.current.llm_draft_acceptance = Some(0.72);
    let history = app.collector.generation_history.clone();
    let screen = render_view(70, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "generation",
            &history,
            ChartMetric::Generation,
        )
    });
    assert!(screen.contains("draft 72%"), "{screen}");
}

#[test]
fn bursty_heavy_paging_rings_once() {
    let thresholds = Thresholds::from_config(&Config::default());
    let mut app = test_app(0);
    app.alarms = true;
    let mut previous: Option<Sample> = None;
    for (i, out) in [40u64, 20, 44, 12, 36, 28, 50, 8, 40, 20, 44, 12]
        .into_iter()
        .enumerate()
    {
        let mut sample = Sample {
            total_memory: 1 << 34,
            availability: Some(20),
            pressure: "GREEN".into(),
            vm_available: true,
            swap_available: true,
            rate_ready: true,
            swap_out: out * 1024 * 1024,
            updated: format!("12:00:{i:02}"),
            ..Sample::default()
        };
        crate::analysis::classify(&mut sample, previous.as_ref(), thresholds);
        let mut view = view_with_impact(&sample.impact, &sample.updated);
        view.current = sample.clone();
        app.track_critical_alert(&view);
        previous = Some(sample);
    }
    assert_eq!(app.alert_bells, 1);
}

#[test]
fn steady_paging_between_the_exit_and_enter_rates_stays_watch() {
    let thresholds = Thresholds::from_config(&Config::default());
    for (rate, expected) in [
        (5 * 1024 * 1024 / 2, "WATCH PAGING"),
        (4 * 1024 * 1024, "PAGING ACTIVE"),
    ] {
        let mut previous: Option<Sample> = None;
        let mut states = Vec::new();
        for _ in 0..4 {
            let mut sample = Sample {
                total_memory: 1 << 34,
                availability: Some(50),
                pressure: "GREEN".into(),
                vm_available: true,
                swap_available: true,
                rate_ready: true,
                swap_in: rate,
                ..Sample::default()
            };
            crate::analysis::classify(&mut sample, previous.as_ref(), thresholds);
            states.push(sample.impact.clone());
            previous = Some(sample);
        }
        assert!(states.iter().all(|state| state == expected), "{states:?}");
    }
}

#[test]
fn a_request_that_stalls_every_other_poll_is_one_journal_story() {
    let thresholds = Thresholds::from_config(&Config::default());
    let mut samples = Vec::new();
    let mut out = 100;
    for i in 0..20u64 {
        let idle = if i % 2 == 0 { 0.2 } else { 1.8 };
        if i % 2 == 0 {
            out += 1;
        }
        samples.push(Sample {
            llm_provider: "oMLX".into(),
            llm_model: "m".into(),
            llm_source: TelemetrySource::Live,
            llm_status: "generating".into(),
            llm_generation_tps: Some(0.5),
            llm_generation_tps_live: true,
            llm_active_requests: Some(1),
            llm_observed_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(i)),
            updated: format!("t{i}"),
            vm_available: true,
            swap_available: true,
            rate_ready: true,
            llm_requests: vec![RequestUsage {
                provider: "oMLX".into(),
                model: "m".into(),
                id: "slow".into(),
                prompt: 30_000,
                output: Some(out),
                idle_for: Some(Duration::from_secs_f64(idle)),
                ..RequestUsage::default()
            }],
            ..Sample::default()
        });
    }
    let result = crate::recording::replay(&mut samples, thresholds);
    let stalls = result
        .findings
        .iter()
        .filter(|(_, s, _)| s == "STALL")
        .count();
    let resumed = result
        .findings
        .iter()
        .filter(|(_, s, _)| s == "RESUMED")
        .count();
    assert_eq!(stalls, 1, "{:?}", result.findings);
    assert!(resumed <= 1, "{:?}", result.findings);
}

/// One answer from a drafting model, as the server's log has it: 49–61
/// tok/s, then 95–125, then 38–62, at 57k–58k of context with the GPU busy
/// throughout. Its text moved its speed, not the machine; the fast stretch
/// was learned as usual and the return called a 48% slowdown.
#[test]
fn one_answers_fast_stretch_is_not_a_usual_speed_to_fall_from() {
    let mut engine = CorrelationEngine::default();
    let speeds = [55.0; 4].into_iter().chain([115.0; 9]).chain([55.0; 10]);
    for (i, tps) in speeds.enumerate() {
        let insight = engine.observe(&paging(10 + i as u64, tps, 0), defaults());
        assert!(
            !insight.slow && !insight.is_material_drop(),
            "{i}: {}",
            insight.summary
        );
        // The usual speed is still shown once there is one.
        if i >= 10 {
            assert!(insight.usual_speed.is_some(), "{i}");
        }
    }
}

#[test]
fn a_quiet_writer_does_not_stall_a_batch_that_is_still_generating() {
    let mut sample = beside(paging(10, 90.2, 0), 9_000, false);
    sample.llm_requests[0].idle_for = Some(Duration::from_secs(3));
    for age in [Some(Duration::from_millis(50)), None] {
        sample.llm_requests[1].idle_for = age;
        let insight = CorrelationEngine::default().observe(&sample, defaults());
        assert_ne!(insight.cause, CorrelationCause::Stall);
    }
    sample.llm_requests[1].idle_for = Some(Duration::from_secs(2));
    let stalled = CorrelationEngine::default().observe(&sample, defaults());
    assert_eq!(stalled.stall_seconds, Some(2.0));
}

#[test]
fn another_writer_cannot_confirm_two_slow_polls_from_a_finished_request() {
    let mut engine = CorrelationEngine::default();
    for second in 0..12 {
        engine.observe(&paging(second, 50.0, 0), defaults());
    }
    for second in 12..17 {
        let mut sample = paging(second, 20.0, 0);
        if second >= 14 {
            sample.llm_requests[0].id = "new writer".into();
        }
        assert!(
            !engine.observe(&sample, defaults()).is_material_drop(),
            "second {second}"
        );
    }
    let mut sample = paging(17, 20.0, 0);
    sample.llm_requests[0].id = "new writer".into();
    assert!(engine.observe(&sample, defaults()).is_material_drop());
}

#[test]
fn retained_provider_readings_cannot_confirm_a_slowdown_or_consume_a_preemption_delta() {
    let mut engine = CorrelationEngine::default();
    for second in 0..12 {
        engine.observe(&paging(second, 50.0, 0), defaults());
    }
    let low = paging(12, 25.0, 0);
    for _ in 0..8 {
        assert!(!engine.observe(&low, defaults()).is_material_drop());
    }
    assert!(!engine
        .observe(&paging(13, 25.0, 0), defaults())
        .is_material_drop());
    let mut low = paging(14, 25.0, 0);
    low.llm_preemptions_total = Some(2);
    assert!(engine.observe(&low, defaults()).is_material_drop());
    let mut next = paging(15, 25.0, 0);
    next.llm_preemptions_total = Some(3);
    let first = engine.observe(&next, defaults());
    let held = engine.observe(&next, defaults());
    assert!(held.repeat);
    assert_eq!(held.lead, first.lead);
    assert_eq!(
        held.episode.unwrap().samples,
        first.episode.unwrap().samples
    );
}

#[test]
fn unavailable_disk_counters_cannot_teach_an_idle_disk_baseline() {
    let mut engine = CorrelationEngine::default();
    for second in 0..12 {
        engine.observe(&paging(second, 50.0, 0), defaults());
    }
    for second in 12..15 {
        let sample = with_disk(paging(second, 20.0, 0), 80 * MIB, 0);
        let insight = engine.observe(&sample, defaults());
        if second == 14 {
            assert!(insight.is_material_drop());
            assert_ne!(insight.cause, CorrelationCause::DiskIo);
        }
    }
}

#[test]
fn stale_request_idle_time_cannot_create_a_current_stall() {
    let mut stale = decoding(12, 0.0, 200, 5.0, 0);
    stale.llm_status = "stale".into();
    let insight = CorrelationEngine::default().observe(&stale, defaults());
    assert!(!insight.is_material_drop());
}

#[test]
fn stall_recovery_requires_the_same_writer_and_expires_after_thirty_sample_seconds() {
    let mut stalled = decoding(100, 0.0, 200, 2.0, 99);
    stalled.correlation = CorrelationEngine::default().observe(&stalled, defaults());
    assert_eq!(stalled.correlation.stall_seconds, Some(2.0));
    let mut recovery = decoding(101, 40.8, 240, 0.01, 99);
    recovery.updated = "23:50:45".into();
    recovery.ts = Some(101_000);
    let mut new_writer = recovery.clone();
    new_writer.llm_requests[0].id = "different".into();
    let mut stale = recovery.clone();
    stale.llm_status = "stale".into();
    for interrupted in [new_writer, stale] {
        let rows = journal_rows(&[stalled.clone(), interrupted], &["RESUMED", "ENDED"]);
        assert_eq!(
            rows,
            vec![(
                "ENDED".into(),
                "Stall ended after 2s · recovery unconfirmed".into()
            )]
        );
    }
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    collector.record_journal_events(Some(&stalled), &recovery);
    collector.record_journal_events(Some(&recovery), &recovery);
    let rows: Vec<_> = collector
        .signals
        .iter()
        .filter(|e| e.state == "RESUMED")
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].time, "23:50:45");
    let mut app = test_app(0);
    app.collector = collector.view();
    let message = "23:50:45 · No output for 2s · resumed at 40.8 tok/s";
    for (ms, visible) in [(101_000, true), (130_999, true), (131_000, false)] {
        app.collector.current = Sample {
            ts: Some(ms),
            ..recovery.clone()
        };
        for (w, h) in [(80, 24), (100, 28), (170, 42)] {
            let screen = render_app(&app, w, h);
            assert_eq!(screen.contains(message), visible, "{screen}");
        }
    }
}

/// With several sessions a request is in its prompt phase beside the
/// answers most of the time, so one beside is the usual count and never
/// "unusual": the owner's server read `Generation slowed · Nothing on the
/// machine explains it` with three sessions at work. A prompt beside the
/// answers shares the model with them whether or not it is usual.
#[test]
fn a_prompt_beside_the_answers_is_the_reason_even_where_one_is_usually_there() {
    // Twenty polls at the usual 50 tok/s with a prompt beside the answer
    // throughout, then six at 20 tok/s with the same one prompt beside.
    let shared = |second: u64, tps: f64| beside(paging(second, tps, 0), 30_000, true);
    let mut samples: Vec<Sample> = (0..20).map(|second| shared(second, 50.0)).collect();
    samples.extend((20..26).map(|second| shared(second, 20.0)));
    observe_all(&mut CorrelationEngine::default(), &mut samples);
    let slowed = &samples[25].correlation;
    assert!(slowed.is_material_drop(), "{}", slowed.summary);
    assert_eq!(slowed.cause, CorrelationCause::ConcurrentPrefill);
    assert_eq!(slowed.lead, "30.0k prefill beside generation");
    // Sharing the model: said calmly, never as a fault.
    assert!(slowed.is_sharing());
    assert_eq!(slowed.tone(), Tone::Cyan);
    assert!(crate::diagnosis::slowdown_next_step(&samples[25]).contains("expected"));

    // One request alone slowing the same way has no such reason, and is
    // still told as a slowdown with nothing else unusual.
    let mut alone: Vec<Sample> = (0..20).map(|second| paging(second, 50.0, 0)).collect();
    alone.extend((20..26).map(|second| paging(second, 20.0, 0)));
    observe_all(&mut CorrelationEngine::default(), &mut alone);
    let slowed = &alone[25].correlation;
    assert!(slowed.is_material_drop(), "{}", slowed.summary);
    assert_eq!(slowed.cause, CorrelationCause::None);
    assert!(!slowed.is_sharing());

    // A limit of the host beside the prompt is the reason, named first.
    let swap = defaults().swap_warn_rate * 2;
    let mut paged: Vec<Sample> = (0..20).map(|second| shared(second, 50.0)).collect();
    paged.extend((20..26).map(|second| beside(paging(second, 20.0, swap), 30_000, true)));
    observe_all(&mut CorrelationEngine::default(), &mut paged);
    let slowed = &paged[25].correlation;
    assert_eq!(slowed.cause, CorrelationCause::Paging);
    assert!(!slowed.is_sharing());
}

#[test]
fn a_slowdown_put_on_compression_tags_the_paging_panel_that_draws_it() {
    use crate::drop_marks::panel_of;
    assert_eq!(panel_of(Chart::Compression), Chart::Paging);
    assert_eq!(panel_of(Chart::FileIo), Chart::Paging);
    assert_eq!(panel_of(Chart::Memory), Chart::Memory);
    assert_eq!(panel_of(Chart::Paging), Chart::Paging);
}

/// A brief 1–2s compression spike that starts a slowdown and finishes before
/// the third slow sample confirms the episode is still attributed to
/// compression and painted yellow on both generation and compression bars.
#[test]
fn an_opening_compression_burst_is_attributed_and_highlighted_across_correlated_charts() {
    let thresholds = defaults();
    let mut engine = CorrelationEngine::default();
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let mut samples = Vec::new();
    for second in 0..25u64 {
        let slow = second >= 20;
        let tps = if slow {
            15.0
        } else {
            CAPTURED_SPEEDS[second as usize % 17]
        };
        let mut sample = decoding(second, tps, 1_000 + second * 40, 0.05, 99);
        sample.rate_ready = true;
        // Compression spikes above warning on ticks 20 and 21, then returns to 0
        // before tick 22 confirms the 3-sample slowdown.
        sample.compress = if (20..22).contains(&second) {
            100 * 1024 * 1024
        } else {
            0
        };
        sample.correlation = engine.observe(&sample, thresholds);
        collector
            .generation_history
            .push_back(ChartPoint::new(Some((tps * 10.0) as u64), Tone::Green));
        crate::history::push_split_history(
            &mut collector.compression_history,
            Some(sample.compress),
            Tone::Green,
            crate::domain::Split {
                lower: sample.compress,
                lower_tone: Tone::Green,
                upper_tone: Tone::Green,
                table: 0,
            },
            60,
        );
        collector.mark_unusual(&sample);
        samples.push(sample);
    }
    let confirmed = &samples[22].correlation;
    assert!(confirmed.is_material_drop(), "{}", confirmed.summary);
    assert_eq!(
        confirmed.cause,
        CorrelationCause::Compression,
        "{}",
        confirmed.summary
    );
    assert!(
        confirmed.unusual.contains(&CorrelationCause::Compression),
        "{:?}",
        confirmed.unusual
    );
    // Both generation and compression bars on the opening ticks (20, 21, 22)
    // are painted in the anomaly colour, including split bar tones.
    for index in 20..=22 {
        assert_eq!(collector.generation_history[index].tone, Tone::Unusual);
        assert_eq!(collector.compression_history[index].tone, Tone::Unusual);
        let split = collector.compression_history[index].split.unwrap();
        assert_eq!(split.lower_tone, Tone::Unusual);
        assert_eq!(split.upper_tone, Tone::Unusual);
    }
    // Earlier healthy ticks remain green.
    assert_eq!(collector.compression_history[19].tone, Tone::Green);
    // Following ticks keep compression as the earlier reason.
    assert_eq!(samples[24].correlation.cause, CorrelationCause::Compression);
    assert!(
        samples[24].correlation.lead.ends_with(" earlier"),
        "{}",
        samples[24].correlation.lead
    );
}

/// On 30+ row macOS terminals where compression has its own panel under paging,
/// a compression-attributed slowdown tags the compression panel itself rather
/// than the paging panel above it.
#[test]
fn standalone_compression_panel_receives_the_slowdown_tag() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.platform = Platform::MacOs;
    app.collector.current.correlation = CorrelationInsight {
        phase: Phase::Generation,
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Compression,
        lead: "compression 100.0 MiB/s (usual 0 B/s)".into(),
        delta_percent: Some(-35.0),
        episode: Some(DropEpisode {
            reference: 170.0,
            low: 110.0,
            seconds: 4.0,
            samples: 4,
        }),
        slow: true,
        unusual: vec![CorrelationCause::Compression],
        ..CorrelationInsight::default()
    };
    let screen = render_app(&app, 160, 42);
    assert!(app.charts.compression_split.get());
    let regions = app.charts.regions.borrow().clone();
    let paging = regions.iter().find(|(c, _)| *c == Chart::Paging).unwrap().1;
    let compression = regions
        .iter()
        .find(|(c, _)| *c == Chart::Compression)
        .unwrap()
        .1;
    let lines: Vec<&str> = screen.lines().collect();
    let slice = |rect: Rect| -> String {
        (rect.y..rect.bottom())
            .map(|y| {
                lines[y as usize]
                    .chars()
                    .skip(rect.x as usize)
                    .take(rect.width as usize)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let paging_text = slice(paging);
    let comp_text = slice(compression);
    assert!(
        comp_text.contains('▲'),
        "compression panel must carry slowdown marker:\n{comp_text}"
    );
    assert!(
        !paging_text.contains('▲'),
        "paging panel should not steal compression's marker:\n{paging_text}"
    );
}

/// Within resource-contention signals (tier 3), a much stronger surge wins
/// over an earlier array entry that barely crossed its threshold.
#[test]
fn evidence_strength_ranks_strong_compression_above_mild_disk_read() {
    let mut samples: Vec<Sample> = (0..12)
        .map(|second| {
            let mut s = paging(second, 80.0, 0);
            s.disk.read = Some(0);
            s.compress = 0;
            s
        })
        .collect();
    // Both Disk (barely above 16 MiB/s -> ~1.1x) and Compression (500 MiB/s
    // against 80 MiB/s warning -> ~6.25x) start with the drop.
    for second in 12..16 {
        let mut s = paging(second, 40.0, 0);
        s.disk.read = Some(18 * MIB);
        s.compress = 500 * MIB;
        samples.push(s);
    }
    observe_all(&mut CorrelationEngine::default(), &mut samples);
    let drop = &samples[14].correlation;
    assert!(drop.is_material_drop());
    assert_eq!(drop.cause, CorrelationCause::Compression);
    assert_eq!(
        drop.unusual,
        vec![CorrelationCause::Compression, CorrelationCause::DiskIo]
    );
    assert!(
        drop.evidence_strength
            .is_some_and(|strength| strength > 5.0),
        "expected strong evidence score, got {:?}",
        drop.evidence_strength
    );
}

/// A signal that was already elevated during fast samples before the drop
/// (`onset_aligned = false`) loses to a signal that spiked when speed dropped.
#[test]
fn onset_aligned_signal_beats_pre_existing_elevated_noise() {
    let mut samples: Vec<Sample> = (0..12)
        .map(|second| {
            let mut s = paging(second, 80.0, 0);
            s.disk.read = Some(0);
            s.compress = 0;
            s
        })
        .collect();
    // Disk jumps to 400 MiB/s while speed is STILL 80 tok/s (2 fast samples
    // held elevated before the drop).
    for second in 12..14 {
        let mut s = paging(second, 80.0, 0);
        s.disk.read = Some(400 * MIB);
        s.compress = 0;
        samples.push(s);
    }
    // Speed drops to 40 tok/s when compression kicks in at 120 MiB/s while
    // disk stays at 400 MiB/s. Compression aligned with onset, so it leads.
    for second in 14..18 {
        let mut s = paging(second, 40.0, 0);
        s.disk.read = Some(400 * MIB);
        s.compress = 120 * MIB;
        samples.push(s);
    }
    observe_all(&mut CorrelationEngine::default(), &mut samples);
    let drop = &samples[16].correlation;
    assert!(drop.is_material_drop());
    assert_eq!(drop.cause, CorrelationCause::Compression);
    assert_eq!(
        drop.unusual,
        vec![CorrelationCause::Compression, CorrelationCause::DiskIo]
    );
}

/// Aggregate-only engines that emit live tok/s without `llm_requests` or
/// `llm_active_requests` still learn their baseline, report progress, and
/// detect slowdowns.
#[test]
fn aggregate_only_engine_without_active_count_learns_and_detects_drops() {
    let mut engine = CorrelationEngine::default();
    let thresholds = defaults();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    let make = |second: u64, tps: f64| Sample {
        llm_provider: "Ollama".into(),
        llm_model: "qwen3:32b".into(),
        llm_status: "running".into(),
        llm_source: TelemetrySource::Live,
        llm_generation_tps: Some(tps),
        llm_generation_tps_live: true,
        llm_observed_at: Some(base + Duration::from_secs(second)),
        llm_active_requests: None,
        rate_ready: true,
        ..Sample::default()
    };
    let mut learned = CorrelationInsight::default();
    for second in 0..12 {
        learned = engine.observe(&make(second, 70.0), thresholds);
        if second == 3 {
            assert_eq!(learned.baseline_progress, Some((3, 8)));
        }
    }
    assert_eq!(learned.usual_speed.map(|(u, _)| u), Some(70.0));
    assert_eq!(learned.baseline_progress, None);
    let mut drop = CorrelationInsight::default();
    for second in 12..16 {
        drop = engine.observe(&make(second, 35.0), thresholds);
    }
    assert!(drop.is_material_drop());
}

#[test]
fn disk_signal_excludes_streamed_table_reads_and_compression_excludes_decompress() {
    let mut disk_sample = Sample {
        llm_provider: "Splash".into(),
        llm_model: "qwen4".into(),
        llm_source: TelemetrySource::Live,
        llm_generation_tps: Some(80.0),
        llm_generation_tps_live: true,
        compress: 0,
        decompress: 200 * MIB,
        disk: DiskActivity {
            read: Some(120 * MIB),
            write: Some(0),
            table: 115 * MIB,
            ..DiskActivity::default()
        },
        ..Sample::default()
    };
    let obs = CorrelationObservation::from_sample(&disk_sample);
    assert_eq!(obs.compression_rate, 0);
    assert_eq!(Signal::Disk.value(&obs), Some((5 * MIB) as f64));
    disk_sample.compress = 64 * MIB;
    let obs2 = CorrelationObservation::from_sample(&disk_sample);
    assert_eq!(obs2.compression_rate, 64 * MIB);
}

#[test]
fn apple_silicon_held_clock_triggers_thermal_signal_while_os_nominal() {
    let sample = Sample {
        llm_provider: "Splash".into(),
        llm_model: "qwen4".into(),
        llm_source: TelemetrySource::Live,
        llm_generation_tps: Some(50.0),
        llm_generation_tps_live: true,
        thermal_state: ThermalState {
            level: Some(ThermalLevel::Nominal),
            cpu_speed_limit: None,
        },
        soc: Some(crate::ioreport::SocReading {
            gpu_mw: Some(45_000),
            gpu: Some(crate::ioreport::Activity {
                busy: 98,
                mhz: Some(900),
                max_mhz: Some(1578),
            }),
            efficiency: None,
            performance: None,
        }),
        ..Sample::default()
    };
    let obs = CorrelationObservation::from_sample(&sample);
    assert_eq!(obs.clock_held, Some((900, 1578)));
    assert_eq!(Signal::Thermal.value(&obs), Some(2.0));
}

#[test]
fn sustained_hard_stress_neither_grows_unboundedly_nor_poisons_baseline_on_recovery() {
    let mut engine = CorrelationEngine::default();
    let thresholds = Thresholds::default();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let make = |sec: u64, tps: f64, pressure: &str| Sample {
        llm_generation_tps: Some(tps),
        llm_generation_tps_live: true,
        pressure: pressure.into(),
        llm_observed_at: Some(base + Duration::from_secs(sec)),
        ..Sample::default()
    };
    // Learn healthy normal pressure ("GREEN") and 100 tok/s.
    for sec in 0..12 {
        engine.observe(&make(sec, 100.0, "GREEN"), thresholds);
    }
    // Sustain critical pressure ("RED") for 120 seconds at steady speed: must not
    // normalize pressure into healthy baseline or accumulate 120 held items.
    for sec in 12..132 {
        engine.observe(&make(sec, 100.0, "RED"), thresholds);
    }
    // Recover to GREEN: recovery must NOT drain elevated pressure into usual!
    engine.observe(&make(132, 100.0, "GREEN"), thresholds);
    // Now drop speed alongside RED pressure: pressure must STILL be detected as unusual.
    let mut found = CorrelationInsight::default();
    for sec in 133..140 {
        found = engine.observe(&make(sec, 50.0, "RED"), thresholds);
    }
    assert_eq!(
        found.cause,
        CorrelationCause::MemoryPressure,
        "recovered baseline was poisoned: {:?}",
        found.summary
    );
}

#[test]
fn new_signals_power_drop_kv_pressure_host_overhead_and_cusum_drift_fire_cleanly() {
    let thresholds = Thresholds::default();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);

    // 1. PowerDrop: busy GPU power drops from 40 W to 24 W while speed slows.
    let mut engine = CorrelationEngine::default();
    let power_sample = |sec: u64, tps: f64, mw: u64| {
        let mut s = Sample {
            llm_generation_tps: Some(tps),
            llm_generation_tps_live: true,
            gpu_util: Some(95),
            llm_observed_at: Some(base + Duration::from_secs(sec)),
            ..Sample::default()
        };
        s.soc = Some(crate::ioreport::SocReading {
            gpu_mw: Some(mw),
            ..Default::default()
        });
        s
    };
    for sec in 0..12 {
        engine.observe(&power_sample(sec, 100.0, 40_000), thresholds);
    }
    let mut drop_found = CorrelationInsight::default();
    for sec in 12..18 {
        drop_found = engine.observe(&power_sample(sec, 65.0, 24_000), thresholds);
    }
    assert_eq!(
        drop_found.cause,
        CorrelationCause::GpuPowerDrop,
        "{:?}",
        drop_found.summary
    );
    assert!(
        drop_found.lead.contains("GPU power dropped"),
        "{}",
        drop_found.lead
    );

    // 2. KvPressure & HostOverhead extraction.
    let mut kv_obs = CorrelationObservation::default();
    kv_obs.kv_occupancy_ratio = Some(0.95);
    kv_obs.kv_compact_max_ms = Some(62.0);
    kv_obs.gpu_time_ratio = Some(0.45);
    kv_obs.generating = 1;
    assert_eq!(Signal::KvPressure.value(&kv_obs), Some(1.0));
    assert!((Signal::HostOverhead.value(&kv_obs).unwrap() - 0.55).abs() < 1e-6);
    kv_obs.generating = 0;
    assert_eq!(Signal::HostOverhead.value(&kv_obs), None);

    // 3. Page's CUSUM catches gradual 12% slowdown below the 20% sudden-drop threshold.
    let mut drift = crate::analysis::CusumDrift::default();
    let mut tripped = false;
    for _ in 0..10 {
        assert!(!drift.observe(99.0, 100.0, 2.0));
    }
    for _ in 0..10 {
        if drift.observe(88.0, 100.0, 2.0) {
            tripped = true;
            break;
        }
    }
    assert!(
        tripped,
        "CUSUM should detect sustained 12% drift: stat={}",
        drift.stat
    );
    drift.reset();
    assert_eq!(drift.stat, 0.0);

    // 4. Typed HostState covers critical vs non-critical states.
    let mut s = Sample {
        pressure: "RED".into(),
        impact: "LLM READY".into(),
        ..Sample::default()
    };
    assert_eq!(
        crate::diagnosis::HostState::from_sample(&s),
        crate::diagnosis::HostState::MemoryBottleneck
    );
    assert!(crate::diagnosis::HostState::from_sample(&s).is_critical());
    s.pressure = "GREEN".into();
    s.impact = "THERMAL LIMIT".into();
    assert_eq!(
        crate::diagnosis::HostState::from_sample(&s),
        crate::diagnosis::HostState::ThermalLimit
    );
    assert!(!crate::diagnosis::HostState::from_sample(&s).is_critical());
}

#[test]
fn prefill_bars_touch_between_measurements_but_leave_real_gaps() {
    let app = test_app(0);
    app.charts.overview_samples.set(Some(6));
    let history = [
        Some(3000),
        Some(3000),
        None,
        Some(0),
        Some(3000),
        Some(3000),
    ]
    .map(|v| ChartPoint::new(v, Tone::Blue))
    .into();
    let buffer = chart_buffer(&app, 44, 10, "prefill", &history, ChartMetric::Prefill);
    for x in 7..43 {
        let active = !(19..31).contains(&x);
        // The last row inside the panel is the shared time axis.
        assert_eq!(buffer[(x, 7)].bg == BLUE, active, "column {x}");
        assert_ne!(buffer[(x, 8)].bg, BLUE);
    }
}

#[test]
fn power_drop_scales_relatively_from_laptop_to_multi_gpu() {
    let thresholds = Thresholds::default();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let make = |sec: u64, tps: f64, mw: u64| {
        let mut s = Sample {
            llm_generation_tps: Some(tps),
            llm_generation_tps_live: true,
            gpu_util: Some(95),
            llm_observed_at: Some(base + Duration::from_secs(sec)),
            ..Sample::default()
        };
        s.soc = Some(crate::ioreport::SocReading {
            gpu_mw: Some(mw),
            ..Default::default()
        });
        s
    };
    // 1. 15 W laptop GPU dropping to 11 W (-27%): fires despite being < 8 W.
    // 2. 2,400 W 8-GPU node dropping to 1,800 W (-25%): fires above 1,000 W.
    for (usual_mw, drop_mw, expect_drop, label) in [
        (15_000, 11_000, true, "15W laptop"),
        (2_400_000, 1_800_000, true, "2400W multi-GPU"),
        (800_000, 790_000, false, "800W 1.25% jitter"),
    ] {
        let mut engine = CorrelationEngine::default();
        for sec in 0..12 {
            engine.observe(&make(sec, 100.0, usual_mw), thresholds);
        }
        let mut last = CorrelationInsight::default();
        for sec in 12..17 {
            last = engine.observe(&make(sec, 65.0, drop_mw), thresholds);
        }
        assert!(last.is_material_drop(), "{label}: {:?}", last.summary);
        assert_eq!(
            last.cause == CorrelationCause::GpuPowerDrop,
            expect_drop,
            "{label}: {:?}",
            last.summary
        );
    }
}

#[test]
fn cusum_drift_caps_resets_and_avoids_baseline_pollution() {
    let thresholds = Thresholds::default();
    // 1. Cap prevents unbounded stat accumulation over prolonged drift.
    let mut drift = crate::analysis::CusumDrift::default();
    for _ in 0..200 {
        drift.observe(85.0, 100.0, 2.0);
    }
    assert!(drift.stat <= 16.0 + f64::EPSILON, "stat={}", drift.stat);

    // 2. Fresh 10-sample baseline still detects sustained 12% drift without
    // letting drifting samples pull the baseline down first.
    let mut engine = CorrelationEngine::default();
    for sec in 0..11 {
        let mut s = paging(sec, 100.0, 0);
        s.llm_requests[0].id = if sec < 5 { "a" } else { "b" }.into();
        engine.observe(&s, thresholds);
    }
    let mut fired = false;
    for sec in 11..28 {
        let mut s = paging(sec, 88.0, 0);
        s.llm_requests[0].id = "b".into();
        if engine.observe(&s, thresholds).is_material_drop() {
            fired = true;
            break;
        }
    }
    assert!(fired, "sustained 12% drift must confirm on fresh baseline");

    // 3. After settling at 88 tok/s (30s unexplained), CUSUM must reset so a
    // single brief 8% dip afterward does not immediately fire.
    let mut settled = false;
    for sec in 28..70 {
        let mut s = paging(sec, 88.0, 0);
        s.llm_requests[0].id = "b".into();
        if engine
            .observe(&s, thresholds)
            .ended
            .is_some_and(|e| e.settled)
        {
            settled = true;
            break;
        }
    }
    assert!(settled, "unexplained drift should settle after 30s");
    // Feed one 8% dip (80.5 vs 88.0): must NOT immediately mark slow if CUSUM reset.
    let mut dip = paging(71, 80.5, 0);
    dip.llm_requests[0].id = "b".into();
    let after = engine.observe(&dip, thresholds);
    assert!(
        !after.slow && !after.is_material_drop(),
        "stale CUSUM fired immediately after settle: {}",
        after.summary
    );

    // 4. Switching to unlike work (4x deeper context) resets accumulated drift
    // and never carries partial CUSUM stat into the new workload.
    let mut engine = CorrelationEngine::default();
    for sec in 0..12 {
        let mut s = paging(sec, 100.0, 0);
        s.llm_requests[0].id = if sec < 6 { "a" } else { "b" }.into();
        s.llm_requests[0].prompt = 2_000;
        engine.observe(&s, thresholds);
    }
    for sec in 12..15 {
        let mut s = paging(sec, 88.0, 0);
        s.llm_requests[0].id = "b".into();
        s.llm_requests[0].prompt = 2_000;
        engine.observe(&s, thresholds);
    }
    // Now train a separate deep-context workload (20k tokens) at 60 tok/s, then
    // dip once to 55 tok/s (-8.3%): stale CUSUM from 2k work must not trip it.
    for sec in 16..28 {
        let mut s = paging(sec, 60.0, 0);
        s.llm_requests[0].id = if sec < 22 { "c" } else { "d" }.into();
        s.llm_requests[0].prompt = 20_000;
        engine.observe(&s, thresholds);
    }
    let mut deep_dip = paging(28, 55.0, 0);
    deep_dip.llm_requests[0].id = "d".into();
    deep_dip.llm_requests[0].prompt = 20_000;
    assert!(!engine.observe(&deep_dip, thresholds).slow);
}

#[test]
fn onset_step_up_ranks_ahead_of_flat_elevated_signal() {
    let mut samples: Vec<Sample> = (0..12)
        .map(|second| {
            let mut s = paging(second, 80.0, 0);
            s.disk.read = Some(0);
            s.compress = 0;
            s
        })
        .collect();
    // Both disk (400 MiB/s) and compression (100 MiB/s) are elevated for 2 fast
    // samples before the drop.
    for second in 12..14 {
        let mut s = paging(second, 80.0, 0);
        s.disk.read = Some(400 * MIB);
        s.compress = 100 * MIB;
        samples.push(s);
    }
    // At drop onset, disk stays flat at 400 MiB/s while compression steps up
    // sharply from 100 -> 300 MiB/s (exceeding the +50% step-up bar): compression
    // is onset-aligned and beats flat disk despite lower raw ratio vs floor.
    for second in 14..18 {
        let mut s = paging(second, 40.0, 0);
        s.disk.read = Some(400 * MIB);
        s.compress = 300 * MIB;
        samples.push(s);
    }
    observe_all(&mut CorrelationEngine::default(), &mut samples);
    let drop = &samples[16].correlation;
    assert!(drop.is_material_drop());
    assert_eq!(
        drop.cause,
        CorrelationCause::Compression,
        "{}",
        drop.summary
    );
}

#[test]
fn rolling_multi_user_request_churn_still_learns_detects_and_recovers() {
    let thresholds = defaults();
    let batch = |second: u64, ids: [&str; 3], tps: f64| {
        let mut s = paging(second, tps, 0);
        let template = s.llm_requests[0].clone();
        s.llm_requests = ids
            .into_iter()
            .map(|id| crate::domain::RequestUsage {
                id: id.into(),
                ..template.clone()
            })
            .collect();
        s.llm_active_requests = Some(3);
        s
    };
    let mut engine = CorrelationEngine::default();
    // Rolling 3-writer window where one request turns over every single poll
    // (`[r0,r1,r2] -> [r1,r2,r3] -> ...`): exact-set gating previously starved
    // baseline learning and slowdown confirmation completely.
    let ids = |i: usize| {
        [
            format!("r{i}"),
            format!("r{}", i + 1),
            format!("r{}", i + 2),
        ]
    };
    for sec in 0..12usize {
        let r = ids(sec);
        engine.observe(&batch(sec as u64, [&r[0], &r[1], &r[2]], 120.0), thresholds);
    }
    // Drop to 60 tok/s while requests keep rolling over every poll: must confirm
    // by sample 3.
    let mut confirmed = false;
    for sec in 12..16usize {
        let r = ids(sec);
        let insight = engine.observe(&batch(sec as u64, [&r[0], &r[1], &r[2]], 60.0), thresholds);
        if insight.is_material_drop() {
            confirmed = true;
        }
    }
    assert!(confirmed, "rolling multi-user batch must confirm slowdown");
    // Recover to 120 tok/s while requests keep rolling over: must close episode.
    let mut recovered = false;
    for sec in 16..20usize {
        let r = ids(sec);
        let insight = engine.observe(&batch(sec as u64, [&r[0], &r[1], &r[2]], 120.0), thresholds);
        if insight.ended.is_some_and(|e| !e.settled && !e.finished) {
            recovered = true;
        }
    }
    assert!(recovered, "rolling multi-user batch must confirm recovery");
}

/// A stale poll is a break in the observation series. Neither short run
/// alone can confirm drift. An uninterrupted 12% loss still must.
#[test]
fn drift_evidence_stops_at_a_stale_poll() {
    let mut engine = CorrelationEngine::default();
    for sec in 0..20 {
        engine.observe(&paging(sec, 100.0, 0), defaults());
    }
    for sec in 20..23 {
        let insight = engine.observe(&paging(sec, 88.0, 0), defaults());
        assert!(!insight.is_material_drop());
    }
    let mut stale = paging(23, 88.0, 0);
    stale.llm_status = "stale".into();
    engine.observe(&stale, defaults());
    // The first interval after a gap may be partial and is excluded.
    let first = (24..36).find(|&sec| {
        engine
            .observe(&paging(sec, 88.0, 0), defaults())
            .is_material_drop()
    });
    assert_eq!(first, Some(30));
}

/// Both modes already have a usual speed, but they measure different
/// work. Slow readings from one cannot confirm a drop in the other.
#[test]
fn drift_and_confirmation_do_not_cross_draft_reporting_boundaries() {
    for (speed, count) in [(60.0, 2), (88.0, 3)] {
        let mut engine = CorrelationEngine::default();
        for sec in 0..40 {
            let mut s = paging(sec, 100.0, 0);
            if sec >= 20 {
                s.llm_tokens_per_pass = Some(4.0);
            }
            engine.observe(&s, defaults());
        }
        for sec in 40..40 + count {
            let mut s = paging(sec, speed, 0);
            s.llm_tokens_per_pass = Some(4.0);
            assert!(!engine.observe(&s, defaults()).is_material_drop());
        }
        let first = (0..10).find(|&offset| {
            engine
                .observe(&paging(40 + count + offset, speed, 0), defaults())
                .is_material_drop()
        });
        assert_eq!(
            first,
            Some(if speed < 80.0 { 2 } else { 5 }),
            "speed {speed}"
        );
    }
}

/// Persistent paging was already present while speed was normal. A new
/// engine-reported recomputation is a stronger lead. A simultaneous new
/// burst of paging still has priority.
#[test]
fn a_new_preemption_beats_unchanged_paging_but_not_a_step_up() {
    for (rate, expected) in [
        (96, CorrelationCause::KvPreemption),
        (192, CorrelationCause::Paging),
    ] {
        let mut samples: Vec<_> = (0..20)
            .map(|sec| {
                let mut s = paging(
                    sec,
                    if sec >= 15 { 50.0 } else { 100.0 },
                    match sec {
                        0..=11 => 0,
                        12..=14 => 96 * MIB,
                        _ => rate * MIB,
                    },
                );
                s.llm_preemptions_total = Some(sec.saturating_sub(14));
                s
            })
            .collect();
        observe_all(&mut CorrelationEngine::default(), &mut samples);
        let drop = &samples[17].correlation;
        assert_eq!(drop.cause, expected, "{}", drop.summary);
        assert!(drop.unusual.contains(&CorrelationCause::Paging));
        assert!(drop.unusual.contains(&CorrelationCause::KvPreemption));
    }
}

/// Compare speed rules on the same fixed reference. This isolates the
/// detector from the live engine's moving baseline and episode handling.
/// Each rule needs three consecutive low readings. EWMA uses lambda=1/4
/// and a nominal three-sigma steady-state control limit.
fn fixed_delays(reference: &[f64], event: &[f64]) -> [Option<usize>; 3] {
    let mut usual = crate::anomaly::Usual::default();
    usual.relearn(reference.iter().copied());
    let (level, spread) = crate::stats::median_and_scaled_mad(usual.values()).unwrap();
    let mut cusum = crate::analysis::CusumDrift::default();
    let mut ewma = 0.0;
    let mut consecutive = [0; 3];
    let mut first = [None; 3];
    for (i, &speed) in event.iter().enumerate() {
        let sudden = usual
            .below(
                speed,
                crate::analysis::SLOW_SHARE,
                crate::analysis::SLOW_MIN_TPS,
            )
            .is_some();
        let drift = cusum.observe(speed, level, spread);
        let residual = (level / speed).ln() / (spread / level).clamp(0.05, 0.50);
        ewma = 0.75 * ewma + 0.25 * residual;
        let smoothed = ewma >= 3.0 / 7f64.sqrt() && speed <= level * 0.92;
        for (j, low) in [sudden, sudden || drift, sudden || smoothed]
            .into_iter()
            .enumerate()
        {
            consecutive[j] = if low { consecutive[j] + 1 } else { 0 };
            if consecutive[j] == 3 {
                first[j] = Some(i);
            }
        }
    }
    first
}

/// Small, deterministic sensitivity check. Rotate the same captured
/// fluctuation pattern through each onset. The rotations are dependent:
/// useful for comparing changes, not a population accuracy estimate.
/// cargo test detection_sensitivity -- --nocapture
#[test]
fn detection_sensitivity_across_noise_and_drop_duration() {
    for noisy in [false, true] {
        for (loss, duration) in [(0, 0), (30, 2), (12, 12), (30, 12), (50, 12)] {
            let mut delays: [Vec<usize>; 4] = Default::default();
            let mut paging_first = 0;
            let mut outside = 0;
            for shift in 0..CAPTURED_SPEEDS.len() {
                let mut engine = CorrelationEngine::default();
                let mut first = None;
                let mut active = false;
                let mut trace = [0.0; 60];
                for (t, point) in trace.iter_mut().enumerate() {
                    let raw = CAPTURED_SPEEDS[(shift + t) % CAPTURED_SPEEDS.len()];
                    let base = if noisy {
                        raw
                    } else {
                        100.0 + (raw - 45.0) / 10.0
                    };
                    let in_event = (34..34 + duration).contains(&t);
                    *point = if in_event {
                        base * (1.0 - f64::from(loss) / 100.0)
                    } else {
                        base
                    };
                    let sample = paging(t as u64, *point, if in_event { 96 * MIB } else { 0 });
                    let insight = engine.observe(&sample, defaults());
                    if insight.is_material_drop() && !active {
                        if in_event && first.is_none() {
                            first = Some(t - 34);
                            paging_first += usize::from(insight.cause == CorrelationCause::Paging);
                        } else if !in_event {
                            outside += 1;
                        }
                    }
                    active = insight.is_material_drop();
                }
                delays[0].extend(first);
                // With no event, test the whole remaining control interval.
                let end = if duration == 0 {
                    trace.len()
                } else {
                    34 + duration
                };
                let fixed = fixed_delays(&trace[..34], &trace[34..end]);
                for (results, delay) in delays[1..].iter_mut().zip(fixed) {
                    results.extend(delay);
                }
            }
            let hits = delays[0].len();
            let scores = delays.map(|mut d| {
                d.sort_unstable();
                (d.len(), d.get(d.len() / 2).copied())
            });
            eprintln!("noisy={noisy} loss={loss}% duration={duration} live/MAD/+CUSUM/+EWMA (hits,delay)={scores:?} paging={paging_first} outside={outside}");
            if duration < 3 {
                assert!(scores.iter().all(|&(hits, _)| hits == 0));
            } else if !noisy || loss == 50 {
                assert_eq!(hits, CAPTURED_SPEEDS.len());
            }
            assert_eq!(paging_first, hits);
            assert_eq!(outside, 0);
        }
    }
}
