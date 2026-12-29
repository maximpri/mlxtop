// SPDX-License-Identifier: MIT
//! The Overview and its panels: what each draws and says.
use super::*;

#[test]
fn flat_panels_keep_units_and_explain_a_zoomed_gap() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    for (width, height) in [(80, 24), (100, 40), (180, 50)] {
        let screen = render_app(&app, width, height);
        assert!(screen.contains("Qwen3.8-27B-oQ4e-mtp"));
        assert!(screen.contains("Apple M4 Max"));
        assert!(
            !screen.contains("thermal no warning"),
            "normal thermals are not news"
        );
        assert!(
            !screen.contains("┌ throughput"),
            "no extra throughput panel"
        );
        assert!(!screen.contains("memory · system / process"));
        let regions = app.charts.regions.borrow().clone();
        for chart in [Chart::Generation, Chart::Prefill] {
            let area = regions.iter().find(|(key, _)| *key == chart).unwrap().1;
            let panel = render_view(area.width, area.height, |frame| {
                app.render_indicator_chart(
                    frame,
                    frame.area(),
                    if chart == Chart::Generation {
                        "generation"
                    } else {
                        "prefill"
                    },
                    if chart == Chart::Generation {
                        &app.collector.generation_history
                    } else {
                        &app.collector.prefill_history
                    },
                    if chart == Chart::Generation {
                        ChartMetric::Generation
                    } else {
                        ChartMetric::Prefill
                    },
                );
            });
            assert!(
                panel.contains("tok/s"),
                "missing rate units at {width} columns\n{panel}"
            );
        }
    }
    app.collector.generation_history = VecDeque::from([ChartPoint::new(Some(355), Tone::Cyan)]);
    app.collector
        .generation_history
        .extend(std::iter::repeat_n(ChartPoint::new(None, Tone::Muted), 20));
    app.charts.focused = Chart::Generation;
    for _ in 0..3 {
        app.charts.change_zoom(true);
    }
    let gap = render_view(60, 10, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "generation",
            &app.collector.generation_history,
            ChartMetric::Generation,
        )
    });
    assert!(gap.contains("No samples in this window"));
}

#[test]
fn memory_chart_colors_follow_pressure_even_with_high_cache_occupancy() {
    let mut app = test_app(0);
    for (resident, state, label, tone) in [
        (87, "GREEN", "normal", Tone::Green),
        (100, "GREEN", "normal", Tone::Green),
        (87, "YELLOW", "watch", Tone::Yellow),
        (7, "RED", "critical", Tone::Red),
        (87, "UNKNOWN", "unavailable", Tone::Muted),
    ] {
        app.collector.current.pressure = state.into();
        app.collector.current.pressure_tone = tone;
        app.collector.load_history.clear();
        push_history_with_tone(&mut app.collector.load_history, Some(resident), tone, 120);
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(51, 13)).unwrap();
        terminal
            .draw(|frame| {
                app.render_indicator_chart(
                    frame,
                    frame.area(),
                    "memory",
                    &app.collector.load_history,
                    ChartMetric::Memory,
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let headline: String = (0..51).map(|x| buffer[(x, 0)].symbol()).collect();
        let reading: String = (0..51).map(|x| buffer[(x, 1)].symbol()).collect();
        let footer: String = (0..51).map(|x| buffer[(x, 12)].symbol()).collect();
        // Pressure is the verdict in the reading slot; occupancy supports it.
        let pressure = format!("pressure {label}");
        assert!(headline.contains(&pressure), "{headline}");
        let at = headline.find(&pressure).unwrap();
        let column = headline[..at].chars().count() as u16;
        assert_eq!(buffer[(column, 0)].fg, tone.color());
        // Used and total, no "% resident" figure: it was removed as noise.
        assert!(
            !reading.contains(&format!("{resident}% resident")),
            "{reading}"
        );
        assert!(!footer.contains("Includes file cache"), "no filler footer");
        let sample_cells: Vec<_> = buffer
            .content
            .iter()
            .filter(|cell| cell.symbol() == "●")
            .collect();
        assert!(!sample_cells.is_empty());
        // The occupancy trace is graded by the captured pressure state.
        assert!(sample_cells.iter().all(|cell| cell.fg == tone.color()));
        let mut compact = Terminal::new(ratatui::backend::TestBackend::new(40, 4)).unwrap();
        compact
            .draw(|frame| {
                app.render_indicator_chart(
                    frame,
                    frame.area(),
                    "memory",
                    &app.collector.load_history,
                    ChartMetric::Memory,
                )
            })
            .unwrap();
        let top: String = (0..40)
            .map(|x| compact.backend().buffer()[(x, 0)].symbol())
            .collect();
        assert!(top.contains(&pressure), "{top}");
    }
}

#[test]
fn memory_history_preserves_pressure_changes_and_missing_samples() {
    let mut history = VecDeque::new();
    for (resident, tone) in [
        (Some(87), Tone::Green),
        (Some(87), Tone::Red),
        (None, Tone::Green),
        (Some(90), Tone::Green),
    ] {
        push_history_with_tone(&mut history, resident, tone, 120);
    }
    assert_eq!(
        history.iter().map(|point| point.tone).collect::<Vec<_>>(),
        [Tone::Green, Tone::Red, Tone::Muted, Tone::Green]
    );
    for resident in [0, 70, 85, 100] {
        assert_eq!(
            chart_transition_tone(
                ChartMetric::Memory,
                resident,
                Tone::Green,
                Tone::Green,
                defaults()
            ),
            Tone::Green
        );
        assert_eq!(
            chart_transition_tone(
                ChartMetric::Memory,
                resident,
                Tone::Green,
                Tone::Red,
                defaults()
            ),
            Tone::Red
        );
        assert_eq!(
            chart_transition_tone(
                ChartMetric::Memory,
                resident,
                Tone::Red,
                Tone::Muted,
                defaults()
            ),
            Tone::Muted
        );
    }
}

#[test]
fn paging_connectors_never_outrank_the_points_they_join() {
    let heavy = 900 * 1024 * 1024;
    let tone = |previous, current| {
        chart_transition_tone(ChartMetric::Swap, heavy, previous, current, defaults())
    };
    // A model load on a roomy machine: two green points, so no red edge.
    assert_eq!(tone(Tone::Green, Tone::Green), Tone::Green);
    // Real heavy paging keeps its red, whichever side it is on.
    assert_eq!(tone(Tone::Green, Tone::Red), Tone::Red);
    assert_eq!(tone(Tone::Red, Tone::Green), Tone::Red);
    assert_eq!(tone(Tone::Yellow, Tone::Green), Tone::Yellow);
    // Below the warning rate the value still grades a connector down.
    assert_eq!(
        chart_transition_tone(ChartMetric::Swap, 0, Tone::Red, Tone::Red, defaults()),
        Tone::Green
    );
}

#[test]
fn compact_resource_panels_use_capacity_bars_without_false_axes() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    for (metric, history, label) in [
        (
            ChartMetric::Memory,
            &app.collector.load_history,
            "17.2 / 36.0 GiB",
        ),
        (ChartMetric::Gpu, &app.collector.gpu_history, "95%"),
    ] {
        let screen = render_view(40, 3, |frame| {
            app.render_indicator_chart(frame, frame.area(), "metric", history, metric)
        });
        assert!(screen.contains(label), "{screen}");
        assert!(!screen.contains("100"));
        // The row under the gauge is a sparkline of the history, not a hint.
        assert!(!screen.contains("Enter: history"), "{screen}");
    }
    // Memory keeps its exact reading with the bar instead of a flat 3-row trace.
    let screen = render_view(40, 5, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "memory",
            &app.collector.load_history,
            ChartMetric::Memory,
        )
    });
    // One pool: RAM's reading, and the room under the GPU limit.
    for label in ["17.2 / 36.0 GiB", "GPU limit"] {
        assert!(screen.contains(label), "missing {label}\n{screen}");
    }
    assert!(!screen.contains("│GPU  "), "no second meter\n{screen}");
    assert!(!screen.contains("50%"), "no percentage axis\n{screen}");
    let screen = render_view(40, 4, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "paging / I/O",
            &app.collector.swap_history,
            ChartMetric::Swap,
        )
    });
    assert!(screen.contains("swap"));
    assert!(screen.contains("1.1/2.0 GiB 54%"));
    app.collector.cache_history.clear();
    let screen = render_view(45, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "cache",
            &app.collector.cache_history,
            ChartMetric::Cache,
        )
    });
    assert!(screen.contains("since start 61.9%"));
    assert!(screen.contains("No cache samples yet"));
    // Narrow panels keep the whole message rather than clipping "yet".
    let narrow = render_view(20, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "cache",
            &app.collector.cache_history,
            ChartMetric::Cache,
        )
    });
    assert!(narrow.contains("No cache samples"), "{narrow}");
    assert!(!narrow.contains("samples y"), "{narrow}");
}

#[test]
fn idle_charts_label_last_samples_separately_from_session_averages() {
    let mut app = test_app(0);
    // A changed cadence must not recalculate the age of retained samples.
    app.interval = Duration::from_secs(5);
    app.collector.current = Sample {
        llm_source: TelemetrySource::Live,
        llm_status: "idle".into(),
        llm_generation_tps: Some(35.7),
        llm_prefill_tps: Some(120.6),
        llm_cache_efficiency: Some(62.8),
        llm_prefix_hit_rate: Some(39.7),
        ..Sample::default()
    };
    for (metric, name, last, labels) in [
        (
            ChartMetric::Generation,
            "generation",
            Some(400),
            vec!["last 40.0 tok/s · 25s old", "tok/s"],
        ),
        (
            ChartMetric::Cache,
            "cache",
            Some(0),
            vec!["last 0% · 25s old", "since start 62.8%", "prefix 39.7%"],
        ),
        (
            ChartMetric::Prefill,
            "prefill",
            None,
            // The server's lifetime average is not this chart's reading.
            vec!["No prompt read since mlxtop started"],
        ),
    ] {
        let mut point = ChartPoint::new(last, Tone::Cyan);
        point.observed_at = SystemTime::now() - Duration::from_secs(25);
        let mut history = VecDeque::from([point]);
        history.extend(std::iter::repeat_n(ChartPoint::new(None, Tone::Muted), 25));
        let screen = render_view(90, 8, |frame| {
            app.render_indicator_chart(frame, frame.area(), name, &history, metric)
        });
        for label in labels {
            assert!(screen.contains(label), "missing {label}\n{screen}");
        }
        assert!(!screen.contains("avg PREFILL"), "{screen}");
        if metric == ChartMetric::Cache {
            // Compact KV cache draws the horizontal share gauge and event dot strip.
            assert!(
                screen.contains("0% cached") && screen.contains("hits") && screen.contains('●'),
                "{screen}"
            );
        } else {
            assert!(!screen.contains('●'), "{screen}");
            assert!(!screen.contains('━'), "{screen}");
        }
        if last.is_none() {
            assert!(!screen.contains("window avg"));
        }
    }
}

#[test]
fn the_prefill_chart_shows_how_far_the_prefill_has_got() {
    let mut app = test_app(0);
    app.collector.current = Sample {
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_prefill_tps: Some(4100.0),
        llm_prefill_tps_live: true,
        llm_prefill_tokens_done: Some(40960),
        llm_prefill_tokens_expected: Some(61455),
        ..Sample::default()
    };
    let history = VecDeque::from([ChartPoint::new(Some(41000), Tone::Cyan)]);
    let screen = render_view(90, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "prefill",
            &history,
            ChartMetric::Prefill,
        )
    });
    assert!(screen.contains("41.0k / 61.5k · 66%"), "{screen}");
    assert!(screen.contains("live 4100.0 tok/s"), "{screen}");
}

#[test]
fn native_last_prefill_labels_itself_last_instead_of_live() {
    let mut app = test_app(0);
    app.collector.current = Sample {
        llm_provider: "mlx-serve".into(),
        llm_prefill_tps: Some(2134.4),
        ..Sample::default()
    };
    let history = VecDeque::new();
    let screen = render_view(90, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "prefill",
            &history,
            ChartMetric::Prefill,
        )
    });
    assert!(
        screen.contains("last prefill 2134.4 tok/s"),
        "the held reading is labeled last, not live\n{screen}"
    );
    assert!(!screen.contains("live"), "{screen}");
}

#[test]
fn consolidated_dashboard_keeps_metrics_once_and_gpu_bands_visible() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    for (width, height) in [(80, 24), (100, 40), (180, 50)] {
        let screen = render_app(&app, width, height);
        for label in [
            "Qwen3.8-27B-oQ4e-mtp",
            "prompt load",
            "memory",
            "GPU",
            "swap",
            "cache",
            "queue",
            "32.8k▲",
        ] {
            assert!(
                screen.contains(label),
                "missing {label} at {width}×{height}\n{screen}"
            );
        }
        assert_eq!(screen.matches(" generation ").count(), 1);
        assert!(!screen.contains("cache / queue"));
        let regions = app.charts.regions.borrow();
        // Swap, file I/O and compression are one paging panel; unified requests sits below.
        let paging = regions
            .iter()
            .find(|(chart, _)| *chart == Chart::Paging)
            .unwrap()
            .1;
        let requests = regions
            .iter()
            .find(|(chart, _)| *chart == Chart::Prompt)
            .unwrap()
            .1;
        assert!(paging.bottom() <= requests.y);
        assert_eq!(requests.right(), paging.right());
        assert!(screen.contains("1 active"), "{screen}");
        assert!(screen.contains("0 queued"), "{screen}");
        assert!(!screen.contains("DIAGNOSIS"));
        assert!(!screen.contains("GPU / COMPUTE"));
        assert!(!screen.contains("0–100 log"));
    }
    for (value, tone) in [
        (74, Tone::Green),
        (75, Tone::Yellow),
        (89, Tone::Yellow),
        (90, Tone::Red),
        (100, Tone::Red),
    ] {
        assert_eq!(ChartMetric::Gpu.tone(value, defaults()), tone);
    }
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(90, 12)).unwrap();
    terminal
        .draw(|frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "GPU",
                &app.collector.gpu_history,
                ChartMetric::Gpu,
            )
        })
        .unwrap();
    let b = terminal.backend().buffer();
    let screen = buffer_text(b);
    for stat in ["low 60%", "avg 75%", "peak 95%"] {
        assert!(screen.contains(stat), "{screen}");
    }
    assert!((7..89).any(|x| gpu_sample(b, x).is_some_and(|(_, fg)| fg == RED)));
}

#[test]
#[ignore = "interactive fixture for terminal layout review"]
fn dashboard_terminal_preview() {
    let (mut app, _views) = test_app_with_sender(0);
    populate_dashboard_fixture(&mut app);
    let preview_state = env::var("MLXTOP_PREVIEW_STATE").unwrap_or_default();
    if preview_state == "nvidia" {
        app = nvidia_app(4);
    }
    if preview_state == "diagnostics" {
        app.diagnostics_open = true;
    }
    if preview_state == "critical" {
        app.collector.current.pressure = "RED".into();
        app.collector.current.pressure_tone = Tone::Red;
    }
    if preview_state == "alert" {
        app.collector.current.pressure = "RED".into();
        app.collector.current.pressure_tone = Tone::Red;
        app.alert = Some(ActiveAlert {
            state: "MEMORY BOTTLENECK".into(),
            summary: "Critical memory pressure · paging 18.0 MiB/s".into(),
            time: "16:30:52".into(),
        });
    }
    if preview_state == "single-idle" {
        populate_single_idle_fixture(&mut app);
    }
    if matches!(preview_state.as_str(), "idle" | "empty") {
        app.collector.current.llm_status = "idle".into();
        app.collector.current.llm_active_requests = Some(0);
        app.collector.current.llm_prompt_tokens = None;
        app.collector.current.llm_output_tokens = None;
        app.collector.current.llm_generation_tps_live = false;
        app.collector.current.llm_requests.clear();
        app.collector
            .operator_history
            .observe(&app.collector.current, 120);
        app.collector
            .generation_history
            .push_back(ChartPoint::new(None, Tone::Muted));
        app.collector
            .prefill_history
            .push_back(ChartPoint::new(None, Tone::Muted));
        if preview_state == "empty" {
            app.collector.request_history = request_history::History::default();
        }
    }
    app.collector.signals = [
        (
            "16:30:00",
            "LLM READY",
            "oMLX connected · Qwen3.8-27B-oQ4e-mtp loaded",
            Tone::Green,
        ),
        (
            "16:30:06",
            "PROMPT",
            "Request observed · 12,000 input tokens · cached 50%",
            Tone::Cyan,
        ),
        (
            "16:30:15",
            "MEMORY",
            "Process footprint increased to 18.4 GiB · pressure normal",
            Tone::Cyan,
        ),
        (
            "16:30:22",
            "PROMPT",
            "Request observed · 20,000 input tokens · cached 50%",
            Tone::Cyan,
        ),
        (
            "16:30:29",
            "QUEUE",
            "1 active request · 0 waiting",
            Tone::Cyan,
        ),
        (
            "16:30:33",
            "PROMPT",
            "Request observed · 32,768 input tokens · cached 50%",
            Tone::Cyan,
        ),
        (
            "16:30:38",
            "GPU",
            "GPU load reached 95% · throughput stable",
            Tone::Yellow,
        ),
        (
            "16:30:45",
            "MEMORY",
            "Process footprint stable at 19.0 GiB · no paging pressure",
            Tone::Green,
        ),
    ]
    .into_iter()
    .map(|(time, state, summary, tone)| SignalEvent {
        time: time.into(),
        recorded_at: SystemTime::now(),
        kind: EventKind::from_state(state),
        state: state.into(),
        summary: summary.into(),
        tone,
        preview: true,
        conversation: None,
        request: None,
    })
    .collect();
    if preview_state == "single-idle" {
        app.collector.signals.clear();
        for (state, summary) in [
            (
                "PROMPT",
                "Request observed · 2,947 input tokens · 346 output tokens",
            ),
            (
                "LLM READY",
                "Request finished · 35.7 tok/s average · ready for next request",
            ),
            ("GPU", "GPU load returned to 0% · idle"),
        ] {
            app.collector.signals.push_back(SignalEvent {
                time: "16:31:33".into(),
                recorded_at: SystemTime::now(),
                kind: EventKind::from_state(state),
                state: state.into(),
                summary: summary.into(),
                tone: Tone::Green,
                preview: true,
                conversation: None,
                request: None,
            });
        }
    }
    // Previews show local clocks like a sampled host, where `date` reports the zone.
    app.collector.current.utc_offset = Some(0);
    enable_raw_mode().unwrap();
    let _guard = TerminalGuard::new();
    let mut output = stdout();
    execute!(
        output,
        EnterAlternateScreen,
        EnableMouseCapture,
        crossterm::cursor::Hide
    )
    .unwrap();
    let mut terminal = Terminal::new(CrosstermBackend::new(output)).unwrap();
    run_app(&mut terminal, &mut app, &mut next_terminal_event).unwrap();
}

#[test]
fn paging_distinguishes_zero_traffic_from_missing_and_past_activity() {
    let mut app = test_app(0);
    app.charts.expanded = true;
    let draw = |history: &VecDeque<ChartPoint>| {
        render_view(90, 12, |frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "paging / I/O",
                history,
                ChartMetric::Swap,
            );
        })
    };
    let mut history = VecDeque::from([ChartPoint::new(Some(0), Tone::Green)]);
    let idle = draw(&history);
    // The idle paging panel keeps its baseline; no sentence repeats it.
    assert!(!idle.contains("No paging traffic in this window"));
    assert!(!idle.contains("1 B/s"));
    assert!(idle.contains("0 B/s"));
    // A measured zero marks the baseline in its grade; the empty guide is muted.
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(90, 12)).unwrap();
    terminal
        .draw(|frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "paging / I/O",
                &history,
                ChartMetric::Swap,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert!(
        buffer
            .content()
            .iter()
            .any(|cell| cell.symbol() == "▁" && cell.fg == GREEN),
        "retain measured zero"
    );
    history.push_front(ChartPoint::new(Some(4096), Tone::Green));
    let past_activity = draw(&history);
    assert!(!past_activity.contains("No paging traffic"));
    assert!(past_activity.contains("KiB/s"));
    history = VecDeque::from([ChartPoint::new(None, Tone::Muted)]);
    let missing = draw(&history);
    assert!(missing.contains("No samples yet"));
    assert!(!missing.contains("No paging traffic"));
    history.push_back(ChartPoint::new(Some(1), Tone::Green));
    assert!(!draw(&history).contains("No paging traffic"));
    // An old spike outside the visible range must not create an idle axis.
    history.extend(std::iter::repeat_n(
        ChartPoint::new(Some(0), Tone::Green),
        100,
    ));
    assert!(!draw(&history).contains("No paging traffic in this window"));
}

#[test]
fn compression_summary_keeps_footprint_and_ratio_visible() {
    let sample = Sample {
        vm_available: true,
        compressor: 512 * 1024 * 1024,
        compressed_logical: 4 * 1024 * 1024 * 1024,
        ..Sample::default()
    };
    assert_eq!(compressed_memory_label(&sample), "512.0 MiB · 8.0×");
}

#[test]
fn chart_colors_follow_load_thresholds() {
    assert_eq!(ChartMetric::Memory.tone(69, defaults()), Tone::Green);
    assert_eq!(ChartMetric::Memory.tone(70, defaults()), Tone::Yellow);
    assert_eq!(ChartMetric::Memory.tone(85, defaults()), Tone::Red);
    assert_eq!(ChartMetric::Swap.tone(0, defaults()), Tone::Green);
    assert_eq!(
        ChartMetric::Swap.tone(1024 * 1024, defaults()),
        Tone::Yellow
    );
    assert_eq!(
        ChartMetric::Swap.tone(16 * 1024 * 1024, defaults()),
        Tone::Red
    );
    assert_eq!(crate::history::swap_tone(32 * MIB, defaults()), Tone::Red);
    // A swap bar is its own rate: a trickle is green whatever state the
    // host is in (it was red under any critical paging state).
    assert_eq!(
        crate::history::swap_tone(600 * 1024, defaults()),
        Tone::Green
    );
}

#[test]
fn user_facing_load_labels_describe_conditions_not_colors() {
    let sample = Sample {
        pressure: "GREEN".into(),
        pressure_meaning: "normal".into(),
        ..Sample::default()
    };
    assert_eq!(pressure_state_label(&sample), "normal");

    let sample = Sample {
        pressure: "YELLOW".into(),
        pressure_meaning: "warning".into(),
        ..Sample::default()
    };
    assert_eq!(pressure_state_label(&sample), "watch");

    let sample = Sample {
        pressure: "RED".into(),
        pressure_meaning: "critical".into(),
        ..Sample::default()
    };
    assert_eq!(pressure_state_label(&sample), "critical");
}

#[test]
fn chart_stats_use_normalized_values_and_keep_the_window_label_honest() {
    let history = VecDeque::from([
        ChartPoint::new(Some(0), Tone::Green),
        ChartPoint::new(Some(16 * 1024 * 1024), Tone::Red),
        ChartPoint::new(None, Tone::Muted),
    ]);
    // Paging stats stay in raw bytes/s so they match the live label.
    assert_eq!(
        chart_stats(&history, ChartMetric::Swap),
        (Some(8 * 1024 * 1024), Some(16 * 1024 * 1024))
    );
    assert_eq!(
        chart_stat_label(ChartMetric::Swap, Some(57 * 1024 + 640)),
        "57.6 KiB/s"
    );
    assert_eq!(
        chart_window_label(history.len(), Duration::from_secs(60)),
        "window 3m"
    );
    assert_eq!(
        chart_window_label(119, Duration::from_secs(1)),
        "window 1m 59s"
    );
}

#[test]
fn overview_renders_the_first_glance_cards_at_reference_size() {
    let rendered = render_app(&test_app(0), 180, 50);
    for label in [
        "queue",
        "memory",
        " swap activity",
        "GPU",
        "cache",
        "generation",
        "prefill",
        "cache",
        "queue",
        "pause",
    ] {
        assert!(rendered.contains(label), "missing rendered label: {label}");
    }
    assert!(!rendered.contains("/ local LLM performance"));
    assert!(!rendered.contains("LLM READY  HEALTHY"));
}

#[test]
fn nvidia_overview_keeps_primary_values_and_every_card_reachable() {
    for count in [1, 2, 4, 8, 16] {
        for (width, height) in [(80, 24), (100, 32), (120, 40), (180, 50)] {
            let mut app = nvidia_app(count);
            assert_eq!(app.collector.current.health, Some(100));
            assert_eq!(llm_status_tone("generating"), Tone::Cyan);
            let screen = render_nvidia_overview(&app, width, height);
            for label in [
                "GPU devices",
                "UTILIZATION",
                "VRAM USED / TOTAL",
                "TEMP",
                "97%",
                "76°C",
                "21.6/24.0 GiB",
            ] {
                assert!(
                    screen.contains(label),
                    "missing {label} at {width}x{height}, {count} cards\n{screen}"
                );
            }
            assert!(screen.contains("queue"));
            assert!(!screen.contains("DIAGNOSIS"));
            assert!(screen.contains("42.5"));
            assert!(screen.contains("prompt load"));
            for _ in 1..count {
                app.handle_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE));
            }
            assert_eq!(app.gpu_selected, count - 1);
            let last = render_nvidia_overview(&app, width, height);
            assert!(
                last.contains(&format!("▸ {}", count - 1)),
                "last GPU inaccessible at {width}x{height}\n{last}"
            );
            assert_eq!(app.request_scroll, 0);
            if count > 1 {
                app.handle_key(KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE));
                assert_eq!(app.gpu_selected, count - 2);
            }
        }
    }
}

#[test]
fn tab_switches_views_and_arrows_stay_contextual() {
    let mut app = test_app(0);
    render_app(&app, 180, 50);
    // Throughput sits between requests and host resources.
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Prefill);
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Cache);
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Memory);
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Cache);
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Paging);
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Prefill);
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Prompt);
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.tab, 0);
    assert_eq!(app.charts.focused, Chart::Prefill);
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Generation);
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    for expected in [1, 2, 3, 4, 0] {
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.tab, expected);
        assert!(!app.charts.expanded);
    }
    for expected in [4, 3, 2, 1, 0] {
        app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(app.tab, expected);
    }
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.tab, 2);
    assert!(!app.top_filtering);
    assert_eq!(app.top_filter, "x");
}

#[test]
fn chart_controls_focus_zoom_and_expand_without_changing_sampling() {
    let mut app = test_app(0);
    render_app(&app, 180, 50);
    let original_interval = app.interval;
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Generation);
    app.handle_key(KeyEvent::new(KeyCode::Char('+'), KeyModifiers::NONE));
    assert_eq!(app.charts.zoom(Chart::Generation), 2);
    assert_eq!(app.charts.zoom(Chart::Prompt), 1);
    assert_eq!(app.interval, original_interval);
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Prefill);
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.charts.focused, Chart::Generation);
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let screen = render_app(&app, 80, 24);
    assert!(screen.contains("generation"));
    assert!(screen.contains("Enter restore"));
    assert!(!screen.contains("LLM OPERATIONS"));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.charts.expanded);
    assert!(!app.quit);
    assert_eq!(app.charts.zoom(Chart::Generation), 2);
    app.handle_key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE));
    assert_eq!(app.charts.zoom(Chart::Generation), 1);
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(app.tab, 1);
}

#[test]
fn mouse_targets_visible_charts_and_resize_replaces_hit_regions() {
    let mut app = test_app(0);
    render_app(&app, 180, 50);
    let area = app
        .charts
        .regions
        .borrow()
        .iter()
        .find(|(chart, _)| *chart == Chart::Paging)
        .unwrap()
        .1;
    let mouse = |kind| MouseEvent {
        kind,
        column: area.x + 1,
        row: area.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left)));
    assert_eq!(app.charts.focused, Chart::Paging);
    for _ in 0..10 {
        app.handle_mouse(mouse(MouseEventKind::ScrollUp));
    }
    assert_eq!(app.charts.zoom(Chart::Paging), 8);
    assert_eq!(app.charts.zoom(Chart::Gpu), 8);
    for _ in 0..10 {
        app.handle_mouse(mouse(MouseEventKind::ScrollDown));
    }
    assert_eq!(app.charts.zoom(Chart::Paging), 1);
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right)));
    assert!(app.charts.expanded);
    app.help = true;
    app.handle_mouse(mouse(MouseEventKind::ScrollUp));
    assert_eq!(app.charts.zoom(Chart::Paging), 1);
    app.help = false;
    app.charts.expanded = false;
    render_app(&app, 80, 24);
    assert!(app
        .charts
        .regions
        .borrow()
        .iter()
        .all(|(_, area)| area.right() <= 80 && area.bottom() <= 24));
    render_app(&app, 60, 20);
    assert!(app.charts.regions.borrow().is_empty());
}

#[test]
fn overview_uses_semantic_state_labels_instead_of_color_names() {
    let mut app = test_app(0);
    app.collector.current.pressure = "GREEN".into();
    app.collector.current.pressure_meaning = "normal".into();
    app.collector.current.pressure_tone = Tone::Green;
    app.collector.current.availability = Some(50);
    let rendered = render_app(&app, 180, 50);

    assert!(rendered.contains("pressure normal"));
    assert!(!rendered.contains("GREEN"));
    assert!(!rendered.contains("YELLOW"));
    assert!(!rendered.contains("RED"));
}

#[test]
fn overview_renders_gpu_range_and_load_trace() {
    let mut app = test_app(0);
    app.collector.gpu_history = VecDeque::from([
        ChartPoint::new(Some(10), Tone::Green),
        ChartPoint::new(Some(100), Tone::Red),
    ]);
    let rendered = render_app(&app, 180, 50);

    assert!(
        rendered.contains("low 10%") && rendered.contains("peak 100%"),
        "{rendered}"
    );
    assert!(rendered
        .chars()
        .any(|ch| ('\u{2801}'..='\u{28ff}').contains(&ch)));
}

#[test]
fn overview_omits_process_memory_chart_even_when_available() {
    let mut app = test_app(0);
    app.collector.current.process_memory = Some(process_memory::Reading {
        pid: 37966,
        started: 1,
        resident: 16 * 1024 * MIB,
        footprint: 17 * 1024 * MIB,
        peak: 29 * 1024 * MIB,
        disk_read: Some(0),
        disk_written: Some(0),
        at: Instant::now(),
    });
    let screen = render_app(&app, 180, 50);
    assert!(!screen.contains("process memory"));
    assert!(!screen.contains("OS footprint"));
}

#[test]
fn requests_dashboard_renders_counts_history_and_empty_state() {
    let mut app = test_app(0);
    app.collector.current.llm_provider = "oMLX".into();
    app.collector.current.llm_model = "test-model".into();
    let empty = render_app(&app, 80, 24);
    assert!(empty.contains("No requests yet"), "{empty}");
    assert!(!empty.contains("0–1 tokens"));
    assert!(
        app.charts
            .regions
            .borrow()
            .iter()
            .find(|(chart, _)| *chart == Chart::Prompt)
            .unwrap()
            .1
            .height
            == 7,
        "the empty panel keeps its height"
    );
    for (i, prompt) in [12000, 20000, 32768].into_iter().enumerate() {
        app.collector
            .request_history
            .observe(&[domain::RequestUsage {
                provider: "oMLX".into(),
                model: "test-model".into(),
                id: format!("req-{i}"),
                prompt,
                cached: Some(prompt / 2),
                output: Some(40),
                completed: true,
                queued: false,
                prefilled: None,
                idle_for: None,
                ttft_ms: None,
                output_tps: None,
                observed_at: Some(SystemTime::now()),
                tools: None,
                ..domain::RequestUsage::default()
            }]);
    }
    for (width, height) in [(80, 24), (100, 40), (180, 50)] {
        let screen = render_app(&app, width, height);
        for label in ["prompt load", "32,768 tokens", "cached 50%", "out 40"] {
            assert!(screen.contains(label), "{screen}");
        }
        app.charts.expanded = true;
        let screen = render_app(&app, width, height);
        app.charts.expanded = false;
        for label in ["32,768", "cache", "12.0k", "20.0k", "32.8k▲"] {
            assert!(
                screen.contains(label),
                "missing {label} at {width}x{height}\n{screen}"
            );
        }
        assert!(screen.contains("vs previous"), "{width}x{height}\n{screen}");
    }
    app.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    assert_eq!(app.request_scroll, 2);
    let older = render_app(&app, 80, 24);
    assert!(older.contains("12,000"));
    assert!(!older.contains("20,000"));
    app.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
    assert_eq!(app.request_scroll, 0);
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.tab, 1);
    assert_eq!(app.charts.focused, Chart::Prompt);
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(app.tab, 1);
    app.handle_key(KeyEvent::new(KeyCode::Char('6'), KeyModifiers::NONE));
    assert_eq!(app.tab, 1);
    assert!(!render_app(&app, 100, 40).contains("4 REQ"));
}

#[test]
fn overview_keeps_the_grid_fixed_as_requests_arrive() {
    for (width, height, request_rows, rates_rows) in [
        (80, 24, 7, 5),
        (100, 40, 9, 9),
        (170, 42, 10, 10),
        (180, 50, 12, 12),
    ] {
        let mut app = test_app(0);
        render_app(&app, width, height);
        let empty_regions = app.charts.regions.borrow().clone();
        let region = |chart| empty_regions.iter().find(|(id, _)| *id == chart).unwrap().1;
        assert_eq!(region(Chart::Prompt).height, request_rows);
        assert_eq!(
            region(Chart::Generation).height,
            rates_rows,
            "throughput scales with the terminal at {width}x{height}"
        );
        assert_eq!(region(Chart::Generation).y, region(Chart::Prefill).y);
        assert_eq!(
            region(Chart::Generation).height,
            region(Chart::Prefill).height
        );
        assert!(region(Chart::Generation).right() <= region(Chart::Prefill).x);
        assert!(region(Chart::Generation).bottom() <= region(Chart::Prompt).y);
        assert_eq!(
            region(Chart::Prompt).width,
            region(Chart::Paging).right() - region(Chart::Memory).x
        );
        // Paging, with compression under it where the column has the rows,
        // ends the host row with memory.
        let column_bottom = empty_regions
            .iter()
            .find(|(id, _)| *id == Chart::Compression)
            .map_or(region(Chart::Paging), |(_, area)| *area)
            .bottom();
        assert_eq!(column_bottom, region(Chart::Memory).bottom());
        assert_eq!(region(Chart::Memory).y, region(Chart::Cache).y);
        // One column grid: every row's edges line up.
        assert_eq!(
            region(Chart::Memory).right(),
            region(Chart::Generation).right()
        );
        assert_eq!(region(Chart::Paging).right(), region(Chart::Prompt).right());
        assert_eq!(region(Chart::Paging).x, region(Chart::Gpu).x);
        for chart in [Chart::Memory, Chart::Cache, Chart::Paging] {
            assert_eq!(region(chart).y, region(Chart::Memory).y);
            assert!(region(chart).bottom() <= region(Chart::Generation).y);
        }
        for chart in [Chart::Memory, Chart::Cache] {
            assert!(region(chart).height >= 6);
        }
        // Paging, and compression under it, end with memory.
        assert_eq!(
            empty_regions
                .iter()
                .find(|(id, _)| *id == Chart::Compression)
                .map_or(region(Chart::Paging), |(_, area)| *area)
                .bottom(),
            region(Chart::Memory).bottom()
        );
        assert_eq!(region(Chart::Generation).y, region(Chart::Gpu).y);
        if width >= 96 {
            assert!(region(Chart::Generation).width > region(Chart::Prefill).width);
        } else {
            assert!(
                region(Chart::Generation)
                    .width
                    .abs_diff(region(Chart::Prefill).width)
                    <= 1
            );
        }
        if height >= 40 {
            assert!(region(Chart::Memory).height >= 11);
            // The rates row never drops below its compact floor.
            assert!(region(Chart::Prefill).height >= 4);
        }
        // No border should move when the engine starts work on the same host.
        populate_dashboard_fixture(&mut app);
        app.collector.current.metal = Default::default();
        render_app(&app, width, height);
        let live = app.charts.regions.borrow().clone();
        let live_region = |chart| live.iter().find(|(id, _)| *id == chart).unwrap().1;
        for chart in [
            Chart::Memory,
            Chart::Prompt,
            Chart::Generation,
            Chart::Prefill,
        ] {
            assert_eq!(live_region(chart), region(chart), "{width}x{height}");
        }
        for chart in [Chart::Generation, Chart::Prefill, Chart::Gpu] {
            if chart != Chart::Gpu {
                assert_eq!(
                    live_region(chart).bottom(),
                    region(chart).bottom(),
                    "{width}x{height}"
                );
            }
            assert!(live_region(chart).height >= 3);
        }
        if height >= 40 {
            assert_eq!(
                live_region(Chart::Generation).height,
                live_region(Chart::Prompt).height
            );
        }
        assert_eq!(
            live.iter()
                .map(|(chart, area)| (*chart, area.x, area.width))
                .collect::<Vec<_>>(),
            empty_regions
                .iter()
                .map(|(chart, area)| (*chart, area.x, area.width))
                .collect::<Vec<_>>(),
            "request arrival must not rearrange the dashboard at {width}x{height}"
        );
        app.collector.current.pressure = "RED".into();
        app.collector.current.swap_in = 32 * MIB;
        app.collector.current.llm_waiting_requests = Some(12);
        render_app(&app, width, height);
        assert_eq!(
            *app.charts.regions.borrow(),
            live,
            "transient counters must not move the charts at {width}x{height}"
        );
    }
}

#[test]
fn overview_uses_a_compact_operational_strip_on_medium_terminals() {
    let rendered = render_app(&test_app(0), 100, 40);
    for label in ["queue", "generation", "GPU", "memory", "swap"] {
        assert!(rendered.contains(label), "missing compact label: {label}");
    }
    assert!(!rendered.contains("Terminal too small"));
}

#[test]
fn overview_remains_useful_at_a_classic_eighty_column_size() {
    let rendered = render_app(&test_app(0), 80, 24);
    for label in ["generation", "GPU", "memory", "paging"] {
        assert!(rendered.contains(label), "missing 80-column label: {label}");
    }
    assert!(!rendered.contains("This dashboard needs"));
}

#[test]
fn process_table_adapts_to_medium_terminals() {
    let rendered = render_app(&test_app(1), 100, 40);
    for label in ["processes", "selected process", "PAGEIN/s", "OS STATE"] {
        assert!(rendered.contains(label), "missing process label: {label}");
    }
    assert!(!rendered.contains("MEM%"));
}

#[test]
fn process_view_remains_scannable_at_eighty_columns() {
    let rendered = render_app(&test_app(1), 80, 24);
    for label in [
        "selected process",
        "No local LLM processes",
        "processes",
        "PROCESS",
    ] {
        assert!(
            rendered.contains(label),
            "missing narrow process label: {label}"
        );
    }
    assert!(!rendered.contains("This dashboard needs"));
    assert!(
        !rendered.contains("CPU 0.0%"),
        "no processes must not invent a CPU measurement"
    );
    assert!(!rendered.contains("-0.0"));
}

#[test]
fn llm_top_sort_cycles_in_a_predictable_order() {
    assert_eq!(TopSort::Rss.next(), TopSort::Cpu);
    assert_eq!(TopSort::Cpu.next(), TopSort::Pid);
    assert_eq!(TopSort::Pid.next(), TopSort::Name);
    assert_eq!(TopSort::Name.next(), TopSort::Rss);
}

#[test]
fn throughput_axes_follow_visible_workload_and_zoom() {
    let history = VecDeque::from([
        ChartPoint::new(Some(20_000), Tone::Cyan),
        ChartPoint::new(Some(350), Tone::Green),
        ChartPoint::new(Some(355), Tone::Yellow),
        ChartPoint::new(Some(360), Tone::Red),
    ]);
    // Rate axes start at zero; the top follows the visible peak and zoom.
    for metric in [ChartMetric::Generation, ChartMetric::Prefill] {
        let wide = chart_scale(&history, metric, 4);
        let zoomed = chart_scale(&history, metric, 3);
        assert_eq!((wide.0, zoomed.0), (0, 0));
        assert!(wide.1 >= 20_000);
        assert!(zoomed.1 >= 360 && zoomed.1 <= 450, "{zoomed:?}");
        assert_eq!(chart_display_value(metric, 0, zoomed), 0);
        assert_eq!(chart_display_value(metric, zoomed.1, zoomed), 100);
    }
    assert_eq!(chart_stat_label(ChartMetric::Generation, Some(355)), "35.5");
    let zoomed = chart_scale(&history, ChartMetric::Generation, 3);
    let columns = chart_columns_for_plot(&history, 3, ChartMetric::Generation, 10, zoomed);
    assert_eq!(
        columns.iter().map(|point| point.tone).collect::<Vec<_>>(),
        [Tone::Green, Tone::Yellow, Tone::Red]
    );
}

#[test]
fn inactive_rate_chart_identifies_the_other_active_phase() {
    let prefilling = Sample {
        llm_status: "prefilling".into(),
        ..Sample::default()
    };
    assert_eq!(
        chart_inactive_rate_label(ChartMetric::Generation, &prefilling),
        "prefill active"
    );
    assert_eq!(
        chart_inactive_rate_label(ChartMetric::Prefill, &prefilling),
        "active"
    );

    let generating = Sample {
        llm_status: "generating".into(),
        ..Sample::default()
    };
    assert_eq!(
        chart_inactive_rate_label(ChartMetric::Prefill, &generating),
        "decode active"
    );
}

#[test]
fn stepped_chart_uses_thin_trace_bars() {
    assert_eq!(trace_point(0, 4), Some((3, '━')));
    assert_eq!(trace_point(1, 4), Some((3, '━')));
    assert_eq!(trace_point(50, 4), Some((1, '━')));
    assert_eq!(trace_point(7, 9), Some((7, '━')));
    assert_eq!(trace_point(100, 4), Some((0, '━')));
    assert_eq!(trace_point(100, 0), None);
}

// Each measured point ends in the right dot column. Connecting strokes
// use the left column only, even on a jump through all three grades.
fn gpu_sample(b: &ratatui::buffer::Buffer, x: u16) -> Option<(u16, ratatui::style::Color)> {
    (1..b.area.height - 1).find_map(|y| {
        let cell = &b[(x, y)];
        let dots = ratatui::symbols::braille::BRAILLE
            .iter()
            .position(|c| cell.symbol().starts_with(*c))?;
        (0..4)
            .find(|r| dots & (2 << (2 * r)) != 0)
            .map(|r| (4 * (y - 1) + r, cell.fg))
    })
}

#[test]
fn gpu_half_load_is_centred_at_even_and_odd_heights() {
    let app = test_app(0);
    let history = VecDeque::from(vec![ChartPoint::new(Some(50), Tone::Cyan); 40]);
    for height in 6..12 {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(40, height)).unwrap();
        terminal
            .draw(|frame| {
                app.render_indicator_chart(frame, frame.area(), "GPU", &history, ChartMetric::Gpu)
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(
            gpu_sample(buffer, 38),
            Some(((height - 2) * 2 - 1, GREEN)),
            "{}",
            buffer_text(buffer)
        );
        assert!(buffer_text(buffer).contains("50%"));
    }
}

#[test]
fn stepped_chart_connectors_follow_the_level_being_crossed() {
    let blank = || {
        vec![
            vec![
                TraceCell {
                    glyph: ' ',
                    tone: Tone::Muted,
                };
                3
            ];
            7
        ]
    };
    // Compression is graded by its rate: a connector from a warning down to
    // a quiet sample is orange above the warning rate and green below it.
    let mut cells = blank();
    trace_connector(
        &mut cells,
        1,
        0,
        6,
        TraceStyle {
            metric: ChartMetric::Compression,
            previous_tone: Tone::Yellow,
            tone: Tone::Green,
            thresholds: Thresholds {
                compression_warn_rate: 50,
                ..defaults()
            },
            scale: (0, 100),
        },
    );
    assert_eq!(cells[0][1].glyph, '┓');
    assert_eq!(cells[1][1].glyph, '┃');
    assert_eq!(cells[1][1].tone, Tone::Yellow);
    assert_eq!(cells[5][1].tone, Tone::Green);
    assert_eq!(cells[6][1].glyph, '┗');
    assert_eq!(cells[6][1].tone, Tone::Green);

    // A GPU step is graded by the height of each cell: a rise from idle to
    // saturated passes green, orange, then red, whatever colour its ends.
    let mut cells = blank();
    trace_connector(
        &mut cells,
        2,
        6,
        0,
        TraceStyle {
            metric: ChartMetric::Gpu,
            previous_tone: Tone::Green,
            tone: Tone::Red,
            thresholds: defaults(),
            scale: (0, 100),
        },
    );
    let tones: Vec<Tone> = (0..7).map(|row| cells[row][2].tone).collect();
    for (row, tone) in tones.iter().enumerate().take(6).skip(1) {
        let height = chart_row_value(row, 7);
        assert_eq!(
            *tone,
            ChartMetric::Gpu.tone(height, defaults()),
            "row {row}"
        );
    }
    // The corners keep their samples' grades: red on top, green below.
    assert_eq!(tones[0], Tone::Red, "{tones:?}");
    assert_eq!(tones[1], Tone::Yellow, "{tones:?}");
    assert_eq!(tones[6], Tone::Green, "{tones:?}");

    // A step into a slowdown's mark keeps the mark's colour all the way.
    let mut cells = blank();
    trace_connector(
        &mut cells,
        2,
        6,
        0,
        TraceStyle {
            metric: ChartMetric::Gpu,
            previous_tone: Tone::Blue,
            tone: Tone::Unusual,
            thresholds: defaults(),
            scale: (0, 100),
        },
    );
    assert_eq!(cells[0][2].glyph, '┏');
    for (row, cell) in cells.iter().enumerate().take(6).skip(1) {
        assert_eq!(cell[2].tone, Tone::Unusual, "row {row}");
    }
    assert_eq!(cells[6][2].glyph, '┛');
}

#[test]
fn chart_columns_keep_samples_in_a_scrolling_ring_buffer() {
    let history = VecDeque::from([
        ChartPoint::new(Some(10), Tone::Green),
        ChartPoint::new(Some(20), Tone::Yellow),
    ]);
    let columns = chart_columns(&history, 6);
    assert_eq!(
        columns.iter().map(|point| point.value).collect::<Vec<_>>(),
        vec![None, None, None, None, Some(10), Some(20)]
    );
    assert_eq!(columns[4].tone, Tone::Green);
    assert_eq!(columns[5].tone, Tone::Yellow);
}

#[test]
fn chart_columns_keep_gaps_disconnected_when_scrolled() {
    let history = VecDeque::from([
        ChartPoint::new(Some(10), Tone::Green),
        ChartPoint::new(None, Tone::Muted),
        ChartPoint::new(Some(30), Tone::Green),
    ]);
    let columns = chart_columns(&history, 4);
    assert_eq!(
        columns.iter().map(|point| point.value).collect::<Vec<_>>(),
        vec![None, Some(10), None, Some(30)]
    );
    assert!(columns[2].break_before);
    assert!(!columns[3].break_before);
}

#[test]
fn chart_columns_render_all_missing_data_without_dividing_by_zero() {
    let history = VecDeque::from([
        ChartPoint::new(None, Tone::Muted),
        ChartPoint::new(None, Tone::Muted),
        ChartPoint::new(None, Tone::Muted),
        ChartPoint::new(None, Tone::Muted),
        ChartPoint::new(None, Tone::Muted),
    ]);
    let columns = chart_columns(&history, 3);
    assert_eq!(columns.len(), 3);
    assert!(columns.iter().all(|point| point.value.is_none()));
}

#[test]
fn bar_chart_keeps_each_sample_tone_independent() {
    let history = VecDeque::from([
        ChartPoint::new(Some(69), ChartMetric::Memory.tone(69, defaults())),
        ChartPoint::new(Some(85), ChartMetric::Memory.tone(85, defaults())),
    ]);
    assert_eq!(history[0].tone, Tone::Green);
    assert_eq!(history[1].tone, Tone::Red);
}

#[test]
fn chart_smoothing_uses_dynamic_visual_resolution() {
    let history = VecDeque::from([
        ChartPoint::new(Some(100), Tone::Red),
        ChartPoint::new(Some(99), Tone::Red),
        ChartPoint::new(Some(98), Tone::Red),
        ChartPoint::new(Some(80), Tone::Yellow),
    ]);
    assert_eq!(
        chart_plot_values(&history, ChartMetric::Gpu, 10),
        vec![Some(100), Some(100), Some(100), Some(80)]
    );
    assert_eq!(
        chart_plot_values(&history, ChartMetric::Gpu, 20),
        vec![Some(100), Some(100), Some(98), Some(80)]
    );

    let generation_history = VecDeque::from([
        ChartPoint::new(Some(300), Tone::Cyan),
        ChartPoint::new(Some(299), Tone::Cyan),
        ChartPoint::new(Some(250), Tone::Cyan),
    ]);
    assert_eq!(
        chart_plot_values(&generation_history, ChartMetric::Generation, 10),
        vec![Some(300), Some(300), Some(250)]
    );

    let burst_history = VecDeque::from([
        ChartPoint::new(Some(0), Tone::Green),
        ChartPoint::new(Some(100), Tone::Red),
        ChartPoint::new(Some(0), Tone::Green),
        ChartPoint::new(Some(100), Tone::Red),
    ]);
    assert_eq!(
        chart_plot_values(&burst_history, ChartMetric::Gpu, 10),
        vec![Some(0), Some(100), Some(0), Some(100)]
    );
}

#[test]
fn chart_smoothing_resets_after_missing_data() {
    let history = VecDeque::from([
        ChartPoint::new(Some(100), Tone::Red),
        ChartPoint::new(None, Tone::Muted),
        ChartPoint::new(Some(99), Tone::Red),
    ]);

    assert_eq!(
        chart_plot_values(&history, ChartMetric::Gpu, 10),
        vec![Some(100), None, Some(99)]
    );
}

#[test]
fn file_paging_counts_against_the_system_only_while_memory_is_tight() {
    let mib = 1024 * 1024;
    let roomy = Sample {
        rate_ready: true,
        total_memory: 36 * 1024 * mib,
        availability: Some(40),
        pressure: "GREEN".into(),
        vm_available: true,
        swap_available: true,
        thermal: "no warning".into(),
        llm_count: 1,
        // A model loading from SSD with swap off: page-ins, no swap.
        page_in: 900 * mib,
        page_out: mib,
        ..Sample::default()
    };
    assert!(!roomy.memory_tight());
    assert_eq!(roomy.paging_churn(), 0);
    let mut sample = roomy.clone();
    classify(&mut sample, None, defaults());
    assert_eq!(
        sample.impact, "LLM READY",
        "a model load is not degradation"
    );

    // Little memory free while macOS still says normal pressure: the same
    // page-ins are pages evicted and read straight back.
    let mut full = Sample {
        availability: Some(TIGHT_FREE_PERCENT),
        ..roomy.clone()
    };
    assert!(full.memory_tight());
    assert_eq!(full.paging_in(), 900 * mib);
    assert_eq!(full.paging_churn(), 901 * mib);
    // One second of it is a burst, not yet heavy paging; three in a row are.
    let mut previous: Option<Sample> = None;
    use crate::config::FILE_THRASH_SAMPLES;
    for second in 1..=FILE_THRASH_SAMPLES {
        let mut next = full.clone();
        classify(&mut next, previous.as_ref(), defaults());
        assert_eq!(next.file_thrash_samples, second);
        if second < FILE_THRASH_SAMPLES {
            assert_ne!(next.impact, "HEAVY PAGING", "second {second} is a burst");
        }
        previous = Some(next);
    }
    full = previous.unwrap();
    assert_eq!(full.impact, "HEAVY PAGING");
    assert_eq!(full.impact_tone, Tone::Red);
    assert!(signal_summary(&full).starts_with("page-in 900.0 MiB/s"));
    // A calm second ends the run: the next burst starts counting again.
    let mut calm = Sample {
        page_in: 0,
        ..full.clone()
    };
    classify(&mut calm, Some(&full), defaults());
    assert_eq!(calm.file_thrash_samples, 0);
    let mut again = full.clone();
    classify(&mut again, Some(&calm), defaults());
    assert_ne!(again.impact, "HEAVY PAGING");

    // The owner's server: 10% free with pressure normal and light file
    // paging is a model filling RAM, not tight memory.
    let serving = Sample {
        availability: Some(TIGHT_FREE_PERCENT),
        page_in: 800 * 1024,
        page_out: 80 * 1024,
        ..roomy.clone()
    };
    assert!(!serving.memory_tight());

    // Lighter file paging under pressure is active paging, not yet heavy.
    let mut pressured = Sample {
        pressure: "YELLOW".into(),
        page_in: 8 * mib,
        page_out: 0,
        ..roomy.clone()
    };
    classify(&mut pressured, None, defaults());
    assert_eq!(pressured.impact, "MEMORY STRESS");
    pressured.pressure = "GREEN".into();
    pressured.availability = Some(5);
    classify(&mut pressured, None, defaults());
    assert_eq!(pressured.impact, "PAGING ACTIVE");

    // Swap counts whatever the memory state, as before.
    let mut swapping = Sample {
        swap_in: 8 * mib,
        page_in: 0,
        page_out: 0,
        ..roomy
    };
    classify(&mut swapping, None, defaults());
    assert_eq!(swapping.impact, "PAGING ACTIVE");
}

#[test]
fn rate_charts_skip_aggregate_and_log_fallbacks() {
    let sample = Sample {
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_generation_tps: Some(23.5),
        llm_prefill_tps: Some(14.1),
        ..Sample::default()
    };
    assert_eq!(chart_rate_value(&sample, ChartMetric::Generation), None);
    assert_eq!(chart_rate_value(&sample, ChartMetric::Prefill), None);

    let active = Sample {
        llm_source: TelemetrySource::Live,
        llm_generation_tps: Some(23.5),
        llm_generation_tps_live: true,
        ..Sample::default()
    };
    assert_eq!(
        chart_rate_value(&active, ChartMetric::Generation),
        Some(235)
    );

    let log_sample = Sample {
        llm_source: TelemetrySource::Log,
        llm_generation_tps: Some(23.5),
        ..Sample::default()
    };
    assert_eq!(chart_rate_value(&log_sample, ChartMetric::Generation), None);
}

#[test]
fn cache_chart_uses_interval_counter_deltas() {
    let first = LlmTelemetry {
        total_prompt_tokens: Some(100),
        total_cached_tokens: Some(20),
        ..LlmTelemetry::default()
    };
    let second = LlmTelemetry {
        total_prompt_tokens: Some(150),
        total_cached_tokens: Some(50),
        ..LlmTelemetry::default()
    };
    let mut previous = None;

    assert_eq!(
        cache_interval_efficiency(&mut previous, Some(&first), false),
        None
    );
    assert_eq!(
        cache_interval_efficiency(&mut previous, Some(&second), false),
        Some(60.0)
    );
    assert_eq!(
        cache_interval_efficiency(&mut previous, Some(&second), false),
        None
    );
}

#[test]
fn cache_counter_resets_and_stale_intervals_leave_gaps() {
    let telemetry = |provider: &str, prompt, cached| LlmTelemetry {
        provider: Some(provider.into()),
        total_prompt_tokens: Some(prompt),
        total_cached_tokens: Some(cached),
        ..LlmTelemetry::default()
    };
    let mut previous = None;
    for (provider, prompt, cached, stale, expected) in [
        ("oMLX", 100, 50, false, None),
        ("oMLX", 200, 50, false, Some(0.0)), // a genuine cache miss
        ("oMLX", 300, 20, false, None),      // cached counter reset
        ("oMLX", 100, 10, false, None),      // server restart
        ("oMLX", 200, 160, false, None),     // inconsistent counters
        ("oMLX", 300, 210, true, None),
        ("oMLX", 400, 260, false, None), // re-establish after a stale period
        ("other", 500, 310, false, None),
        ("other", 600, 360, false, Some(50.0)),
    ] {
        assert_eq!(
            cache_interval_efficiency(
                &mut previous,
                Some(&telemetry(provider, prompt, cached)),
                stale
            ),
            expected,
        );
    }
}

#[test]
fn log_rates_are_labeled_as_last_results() {
    let sample = Sample {
        llm_source: TelemetrySource::Log,
        llm_generation_tps: Some(28.5),
        ..Sample::default()
    };

    assert_eq!(llm_generation_rate_label(&sample), "last gen 28.5 tok/s");
}

#[test]
fn configured_linux_memory_thresholds_move_the_pressure_band() {
    let config: Config =
        serde_json::from_str(r#"{"memory_critical_load":95}"#).expect("valid json should parse");
    let thresholds = Thresholds::from_config(&config);

    /* 85% is critical with the built-in default and only a warning once
     * the user raises the critical level to 95. */
    assert_eq!(linux_pressure_state(85, None, defaults()).1, Tone::Red);
    assert_eq!(linux_pressure_state(85, None, thresholds).1, Tone::Yellow);
    assert_eq!(linux_pressure_state(95, None, thresholds).1, Tone::Red);
    assert_eq!(linux_pressure_state(69, None, thresholds).1, Tone::Green);
}

#[test]
fn configured_swap_rates_change_the_classified_impact() {
    let template = Sample {
        rate_ready: true,
        total_memory: 32 * 1024 * 1024 * 1024,
        availability: Some(50),
        pressure: "GREEN".into(),
        vm_available: true,
        swap_available: true,
        thermal: "no warning".into(),
        llm_count: 1,
        swap_in: 16 * MIB,
        swap_out: 16 * MIB,
        ..Sample::default()
    };

    let mut sample = template.clone();
    classify(&mut sample, None, defaults());
    assert_eq!(sample.impact, "SWAP THRASHING");

    let config: Config =
        serde_json::from_str(r#"{"swap_warn_rate":67108864,"swap_critical_rate":134217728}"#)
            .expect("valid json should parse");
    let mut sample = template;
    classify(&mut sample, None, Thresholds::from_config(&config));
    assert_ne!(sample.impact, "SWAP THRASHING");
    assert_eq!(sample.impact, "PAGING ACTIVE");
}

#[test]
fn configured_compression_rate_changes_the_classified_impact() {
    let template = Sample {
        rate_ready: true,
        total_memory: 32 * 1024 * 1024 * 1024,
        availability: Some(50),
        pressure: "GREEN".into(),
        vm_available: true,
        swap_available: true,
        thermal: "no warning".into(),
        llm_count: 1,
        compress: COMPRESSION_WARN_RATE,
        ..Sample::default()
    };

    // Compression is heavy, and the state, once it has stayed at the
    // warning rate for three seconds.
    let heavy = |thresholds: Thresholds| {
        let mut spike = crate::compressed_memory::Tracker::default();
        for second in 0..3 {
            spike.follow(
                1_800_000_000_000 + second * 1_000,
                COMPRESSION_WARN_RATE,
                0,
                thresholds,
            );
        }
        spike.heavy_now()
    };
    let mut sample = template.clone();
    sample.compression_heavy = heavy(defaults());
    classify(&mut sample, None, defaults());
    assert_eq!(sample.impact, "COMPRESSION ACTIVE");
    // A second of it is a blip, not a state.
    let mut blip = template.clone();
    classify(&mut blip, None, defaults());
    assert_eq!(blip.impact, "LLM READY");

    let config: Config = serde_json::from_str(r#"{"compression_warn_rate":268435456}"#)
        .expect("valid json should parse");
    let configured = Thresholds::from_config(&config);
    let mut sample = template;
    sample.compression_heavy = heavy(configured);
    classify(&mut sample, None, configured);
    assert_eq!(sample.impact, "LLM READY");
}

#[test]
fn overview_time_series_share_window_and_zoom_while_request_bars_stay_independent() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    for (width, height) in [(80, 24), (100, 40), (170, 42), (240, 60)] {
        for zoom in [1, 2, 4, 8] {
            app.charts.focused = Chart::Generation;
            app.charts.reset_zoom();
            while app.charts.zoom(Chart::Generation) < zoom {
                app.charts.change_zoom(true);
            }
            render_app(&app, width, height);
            let shared = app
                .charts
                .overview_samples
                .get()
                .unwrap()
                .div_ceil(usize::from(zoom));
            for (chart, area) in app.charts.regions.borrow().iter() {
                let gutter = match chart {
                    Chart::Generation | Chart::Prefill => 8,
                    Chart::Paging => 14,
                    Chart::Memory | Chart::Gpu | Chart::Cache => 7,
                    Chart::Queue => {
                        area.width
                            - operator_charts::queue_plot_width(
                                &app.collector.operator_history,
                                area.width,
                            )
                    }
                    _ => continue,
                };
                assert_eq!(
                    app.charts
                        .visible_samples(*chart, usize::from(area.width - gutter)),
                    shared,
                    "{chart:?} at {width}x{height}"
                );
                assert_eq!(app.charts.zoom(*chart), zoom);
            }
            assert_eq!(app.charts.zoom(Chart::Prompt), 1);
            assert_eq!(app.interval, Duration::from_secs(1));
        }
    }
}

#[test]
fn cache_never_replaces_missing_interval_samples_with_cumulative_gauge() {
    let mut app = test_app(0);
    app.collector.current.llm_cache_efficiency = Some(62.7);
    app.collector.current.llm_prefix_hit_rate = Some(40.5);
    for missing in [0, 4, 80] {
        let mut history = VecDeque::from([ChartPoint::new(Some(0), Tone::Cyan)]);
        history.extend(std::iter::repeat_n(
            ChartPoint::new(None, Tone::Muted),
            missing,
        ));
        let text = render_view(45, 10, |frame| {
            app.render_indicator_chart(frame, frame.area(), "cache", &history, ChartMetric::Cache)
        });
        assert!(text.contains("since start 62.7% · prefix 40.5%"), "{text}");
        assert!(
            !text.contains('█'),
            "aggregate must never become a gauge: {text}"
        );
        // The last measured interval stays marked last while it is in view;
        // past the window the reading is unknown and the panel says why.
        let reading = match missing {
            0 => "hit 0%",
            4 => "last 0%",
            _ => "hit —",
        };
        assert!(text.contains(reading), "{text}");
        if missing == 80 {
            assert!(text.contains("No prompts read in this window"), "{text}");
        }
    }
}

#[test]
fn server_rate_averages_are_secondary_details_in_expanded_charts() {
    let mut app = test_app(0);
    app.collector.current.llm_generation_tps = Some(35.7);
    app.collector.current.llm_source = TelemetrySource::Live;
    app.collector.current.llm_status = "idle".into();
    let history = VecDeque::from([
        ChartPoint::new(Some(247), Tone::Cyan),
        ChartPoint::new(None, Tone::Muted),
    ]);
    for expanded in [false, true] {
        app.charts.expanded = expanded;
        let text = render_view(90, 10, |frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "generation",
                &history,
                ChartMetric::Generation,
            )
        });
        assert!(text.contains("last 24.7 tok/s"), "{text}");
        assert_eq!(
            text.contains("server avg gen 35.7 tok/s"),
            expanded,
            "{text}"
        );
    }
}

#[test]
fn overview_review_fixtures_keep_readouts_visible_at_supported_sizes() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    for state in ["live", "idle", "missing"] {
        if state == "idle" {
            populate_single_idle_fixture(&mut app);
        }
        if state == "missing" {
            app = test_app(0);
        }
        for (width, height) in [(80, 24), (170, 42), (240, 60)] {
            let mut terminal =
                Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let screen = (0..height)
                .map(|y| {
                    (0..width)
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            for label in [
                "memory",
                "generation",
                "prefill",
                "GPU",
                "cache",
                "queue",
                "? help · q quit",
            ] {
                assert!(
                    screen.contains(label),
                    "missing {label} at {width}x{height}: {screen}"
                );
            }
            assert!(!screen.contains("process memory"));
            if let Ok(directory) = std::env::var("MLXTOP_REVIEW_DIR") {
                std::fs::create_dir_all(&directory).unwrap();
                let cells: Vec<_> = buffer.content.iter().map(|cell| serde_json::json!({
                    "text": cell.symbol(), "fg": cell.fg.to_string(), "bg": cell.bg.to_string(),
                    "bold": cell.modifier.contains(Modifier::BOLD),
                })).collect();
                let json = serde_json::json!({"width": width, "height": height, "cells": cells});
                std::fs::write(
                    format!("{directory}/{state}-{width}x{height}.json"),
                    json.to_string(),
                )
                .unwrap();
                std::fs::write(format!("{directory}/{state}-{width}x{height}.txt"), screen)
                    .unwrap();
            }
        }
    }
}

#[test]
fn host_row_groups_memory_cache_paging_and_compression_above_requests() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let screen = render_app(&app, 120, 40);
    for label in [
        "pressure normal",
        // A narrow panel wraps the kinds; it never drops their sizes.
        "wired 3.2",
        "cache 3.3 GiB",
        // The GPU limit is nearer than what RAM has left.
        "9.0 GiB for models · GPU limit",
    ] {
        assert!(screen.contains(label), "missing {label}\n{screen}");
    }
    // The compressor's size is in the memory legend; a share of RAM says nothing new.
    assert!(!screen.contains("of RAM"), "{screen}");
    let regions = app.charts.regions.borrow().clone();
    let region = |chart| regions.iter().find(|(id, _)| *id == chart).map(|r| r.1);
    let memory = region(Chart::Memory).unwrap();
    let cache = region(Chart::Cache).unwrap();
    let paging = region(Chart::Paging).unwrap();
    assert_eq!((memory.y, cache.y), (paging.y, paging.y));
    assert!(memory.right() <= cache.x && cache.right() <= paging.x);
    let requests = region(Chart::Prompt).unwrap();
    // Paging, then compression in a chart of its own under it, ends the
    // host's third column; unified requests spans the full width below.
    let compression = region(Chart::Compression).unwrap();
    assert!(screen.contains(" compression "), "{screen}");
    assert_eq!(compression.y, paging.bottom());
    assert_eq!(compression.bottom(), memory.bottom());
    assert!(memory.bottom() <= requests.y);
    assert_eq!(requests.right(), paging.right());
    // Expanding compression keeps its own history and readings, the ratio among them.
    app.charts.focused = Chart::Compression;
    app.charts.expanded = true;
    let expanded = render_app(&app, 120, 40);
    assert!(expanded.contains("4.6 GiB stored in 1.6 GiB · 2.9× ratio"));
    assert!(
        expanded.contains("compressing 3.0 MiB/s · decompressing 1.5 MiB/s"),
        "{expanded}"
    );
    app.charts.expanded = false;

    // Linux exposes no compressor counters: paging fills the third column.
    app.collector.platform = Platform::Linux;
    render_app(&app, 120, 40);
    let regions = app.charts.regions.borrow().clone();
    assert!(!render_app(&app, 120, 40).contains("│compression"));
    let find = |chart| regions.iter().find(|(c, _)| *c == chart).unwrap().1;
    assert_eq!(find(Chart::Memory).y, find(Chart::Cache).y);
    assert!(find(Chart::Paging).bottom() <= find(Chart::Prompt).y);
}

#[test]
fn chart_colors_agree_with_the_assessment_at_every_threshold() {
    use crate::history::{compression_tone, swap_tone};
    let t = defaults();
    let host = Sample {
        rate_ready: true,
        vm_available: true,
        swap_available: true,
        total_memory: 32 * 1024 * MIB,
        availability: Some(50),
        pressure: "GREEN".into(),
        pressure_meaning: "normal".into(),
        gpu_util: Some(0),
        ..Sample::default()
    };
    let classified = |edit: &dyn Fn(&mut Sample), previous: Option<&Sample>| {
        let mut sample = host.clone();
        edit(&mut sample);
        crate::analysis::classify(&mut sample, previous, t);
        sample
    };
    // Paging: the chart's color never outranks the finding, and red appears
    // exactly with a critical paging finding.
    for (swap_in, swap_out, chart, impact) in [
        (0, 0, Tone::Green, "IDLE"),
        (512 * 1024, 0, Tone::Green, "IDLE"),
        (MIB, 0, Tone::Yellow, "WATCH PAGING"),
        (4 * MIB, 0, Tone::Yellow, "PAGING ACTIVE"),
        (15 * MIB, 0, Tone::Yellow, "PAGING ACTIVE"),
        (20 * MIB, 0, Tone::Red, "PAGING ACTIVE"),
        (16 * MIB, 16 * MIB, Tone::Red, "SWAP THRASHING"),
        (0, 32 * MIB, Tone::Red, "HEAVY PAGING"),
        (40 * MIB, 0, Tone::Red, "PAGE-IN RECOVERY"),
    ] {
        let sample = classified(
            &|s| {
                s.swap_in = swap_in;
                s.swap_out = swap_out;
            },
            None,
        );
        assert_eq!(sample.impact, impact, "{swap_in}/{swap_out}");
        let tone = swap_tone(swap_in + swap_out, t);
        assert_eq!(tone, chart, "{swap_in}/{swap_out}");
        if impact != "IDLE" {
            assert_eq!(
                tone, sample.impact_tone,
                "chart and finding agree for {impact}"
            );
        }
    }
    // Compression: heavy from the third second at the warning rate, and
    // the chart keeps the finding's enter/exit hysteresis from there. A
    // second at the rate is a blip: neither a finding nor a graded bar.
    let mut previous: Option<Sample> = None;
    let mut spike = crate::compressed_memory::Tracker::default();
    for (second, (rate, active)) in [
        (63 * MIB, false),
        (64 * MIB, false),
        (64 * MIB, false),
        (64 * MIB, true),
        (40 * MIB, true),
        (32 * MIB, true),
        (31 * MIB, false),
        (40 * MIB, false),
        (64 * MIB, true),
    ]
    .into_iter()
    .enumerate()
    {
        spike.follow(1_800_000_000_000 + second as u64 * 1_000, rate, 0, t);
        let heavy = spike.heavy_now();
        let sample = classified(
            &|s| {
                s.compress = rate;
                s.compression_heavy = heavy;
            },
            previous.as_ref(),
        );
        let tone = compression_tone(0, heavy, t);
        assert_eq!(
            sample.impact == "COMPRESSION ACTIVE",
            active,
            "second {second}"
        );
        assert_eq!(
            tone == Tone::Yellow,
            active,
            "chart follows the finding at second {second}"
        );
        previous = Some(sample);
    }
    // Pages read back at the warning rate, none compressed: blue.
    assert_eq!(compression_tone(64 * MIB, false, t), Tone::Blue);
    assert_eq!(compression_tone(63 * MIB, false, t), Tone::Green);
    // GPU utilization uses its configured bands.
    for (load, tone) in [
        (74, Tone::Green),
        (75, Tone::Yellow),
        (89, Tone::Yellow),
        (90, Tone::Red),
    ] {
        assert_eq!(ChartMetric::Gpu.tone(load, t), tone);
    }
}

#[test]
fn throughput_and_cache_charts_grade_against_their_thresholds() {
    // Generation follows the assessment: a 30% drop is red whatever its cause.
    let mut insight = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Queueing,
        delta_percent: Some(-15.0),
        ..CorrelationInsight::default()
    };
    assert_eq!(insight.tone(), Tone::Yellow);
    insight.delta_percent = Some(-30.0);
    assert_eq!(insight.tone(), Tone::Red);

    // Cache reuse: green from 50%, yellow from 20%, red below.
    for (value, tone) in [
        (100, Tone::Green),
        (50, Tone::Green),
        (49, Tone::Yellow),
        (20, Tone::Yellow),
        (19, Tone::Red),
    ] {
        assert_eq!(ChartMetric::Cache.tone(value, defaults()), tone, "{value}");
    }
}

#[test]
fn memory_and_load_are_lines_and_rates_are_bars() {
    assert_eq!(chart_form(ChartMetric::Memory), ChartForm::Line);
    assert_eq!(chart_form(ChartMetric::Gpu), ChartForm::Line);
    assert_eq!(chart_form(ChartMetric::GpuPower), ChartForm::Line);
    assert_eq!(chart_form(ChartMetric::Generation), ChartForm::Bars);
    // Prefill arrives in bursts between answers, so standing bars read cleanly
    // without disconnected floating dashes or vertical step risers.
    for metric in [
        ChartMetric::Prefill,
        ChartMetric::Compression,
        ChartMetric::Swap,
        ChartMetric::Cache,
    ] {
        assert_eq!(chart_form(metric), ChartForm::Bars);
    }
}

#[test]
fn token_rate_bars_keep_phase_colours_and_gaps_at_every_zoom() {
    let metric = ChartMetric::Generation;
    let color = CYAN;
    let mut history = VecDeque::new();
    for value in [
        Some(300),
        Some(300),
        None,
        Some(0),
        None,
        Some(200),
        None,
        Some(400),
        Some(400),
    ] {
        crate::history::push_history(&mut history, value, metric, 60, defaults());
    }
    for zoom in [1, 4] {
        let buffer = render_zoomed_chart(metric, &history, 80, zoom);
        let mut marks = Vec::new();
        for x in 1..79 {
            let mut mark = None;
            for y in 1..11 {
                let cell = &buffer[(x, y)];
                if cell.bg == color || (cell.fg == color && "▁▂▃▄▅▆▇█".contains(cell.symbol()))
                {
                    mark.get_or_insert(y);
                } else {
                    assert!(
                        mark.is_none(),
                        "bar must reach baseline at {zoom}× column {x}"
                    );
                }
            }
            marks.push(mark);
        }
        let runs: Vec<_> = marks
            .split(Option::is_none)
            .filter(|run| !run.is_empty())
            .collect();
        assert_eq!(runs.len(), 4, "{marks:?}");
        assert!(runs[0][0] > runs[3][0]);
        assert!(runs[2][0] > runs[0][0]);
        assert_eq!(runs[1][0], Some(10), "a measured zero sits on the axis");
        assert_eq!(marks.last().copied(), Some(runs[3][0]));
    }

    // Prefill bursts render as grounded blue vertical bars, with absent samples empty.
    let mut prefill = VecDeque::new();
    for value in [Some(300), None, Some(0), None, Some(400)] {
        crate::history::push_history(&mut prefill, value, ChartMetric::Prefill, 60, defaults());
    }
    let buffer = render_zoomed_chart(ChartMetric::Prefill, &prefill, 80, 1);
    let mut active_cols = Vec::new();
    for x in 1..79 {
        let has_bar = (1..11).any(|y| {
            let cell = &buffer[(x, y)];
            cell.bg == BLUE || (cell.fg == BLUE && !matches!(cell.symbol(), "─" | "┄" | " "))
        });
        if has_bar {
            active_cols.push(x);
        }
    }
    assert_eq!(
        active_cols.len(),
        2,
        "only positive prefill bursts rise from the baseline: {active_cols:?}"
    );
}

#[test]
fn bars_keep_a_gap_between_samples_when_there_is_room_and_show_raw_heights() {
    // At 1× each sample has one column; zoomed in, a column between samples
    // stays empty so each bar reads on its own. Solid cells are green backgrounds.
    let history = VecDeque::from(vec![ChartPoint::new(Some(40), Tone::Green); 8]);
    let buffer = render_zoomed_chart(ChartMetric::Cache, &history, 90, 4);
    let row = (0..12)
        .map(|y| {
            (0..90)
                .map(|x| buffer[(x, y)].bg == GREEN)
                .collect::<Vec<_>>()
        })
        .find(|row| row.iter().any(|filled| *filled))
        .expect("bars drawn");
    let runs = row
        .split(|filled| !filled)
        .filter(|run| !run.is_empty())
        .count();
    assert_eq!(runs, 8, "one solid run per sample: {row:?}");
    let unzoomed = render_chart(ChartMetric::Cache, &history, 90);
    let solid = (0..90).filter(|x| (0..12).any(|y| unzoomed[(*x, y)].bg == GREEN));
    assert_eq!(solid.count(), 8, "one column per sample, adjacent");

    // Two close shares a line would hold level at the same height stay distinct.
    let history = VecDeque::from(vec![
        ChartPoint::new(Some(40), Tone::Green),
        ChartPoint::new(Some(43), Tone::Green),
    ]);
    let buffer = render_chart(ChartMetric::Cache, &history, 40);
    // Height in eighths: full (filled) cells plus the block that tops them.
    let eighths: Vec<usize> = (0..40)
        .map(|x| {
            (0..12)
                .map(|y| {
                    let cell = &buffer[(x, y)];
                    if cell.bg == GREEN {
                        8
                    } else if cell.fg == GREEN {
                        "▁▂▃▄▅▆▇"
                            .chars()
                            .position(|glyph| cell.symbol().starts_with(glyph))
                            .map_or(0, |index| index + 1)
                    } else {
                        // The muted baseline is the axis, not a bar.
                        0
                    }
                })
                .sum()
        })
        .filter(|height| *height > 0)
        .collect();
    assert_eq!(eighths.len(), 2);
    assert!(eighths[1] > eighths[0], "{eighths:?}");
}

#[test]
fn a_saturated_gpu_grades_its_history_and_latest_reading() {
    let mut app = test_app(0);
    app.collector.current.llm_status = "generating".into();
    app.collector.current.gpu_util = Some(99);
    app.collector.gpu_history = VecDeque::from(vec![ChartPoint::new(Some(99), Tone::Red); 40]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
    terminal
        .draw(|frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "GPU",
                &app.collector.gpu_history,
                ChartMetric::Gpu,
            )
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let colour_of = |text: &str| {
        let rows = buffer_rows(buffer);
        let (y, row) = rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.contains(text))
            .unwrap_or_else(|| panic!("{text} on screen:\n{}", rows.join("\n")));
        let x = row[..row.find(text).unwrap()].chars().count();
        buffer[(x as u16, y as u16)].fg
    };
    assert!(buffer_rows(buffer)[0].contains("GPU load"));
    assert_eq!(colour_of("99%"), crate::theme::RED);
    assert_eq!(gpu_sample(buffer, 57).unwrap().1, RED);
}

#[test]
fn gpu_load_keeps_opposite_grades_on_distinct_levels_even_after_settings_change() {
    let mut app = test_app(0);
    for (warn, critical) in [(75, 90), (58, 59), (1, 2), (99, 100), (50, 50), (0, 0)] {
        app.thresholds.gpu_warn_load = warn;
        app.thresholds.gpu_critical_load = critical;
        let history = (0..=100)
            .map(|v| ChartPoint::new(Some(v), if v == 70 { Tone::Unusual } else { Tone::Cyan }))
            .collect();
        for h in [5, 6, 11, 24] {
            let mut term = Terminal::new(ratatui::backend::TestBackend::new(109, h)).unwrap();
            term.draw(|f| {
                app.render_indicator_chart(f, f.area(), "GPU", &history, ChartMetric::Gpu)
            })
            .unwrap();
            let b = term.backend().buffer();
            let mut prev = None;
            for v in 0..=100 {
                let (level, fg) = gpu_sample(b, 7 + v)
                    .unwrap_or_else(|| panic!("missing {v}% at {h} rows\n{}", buffer_text(b)));
                assert_eq!(
                    fg,
                    ChartMetric::Gpu.tone(v.into(), app.thresholds).color(),
                    "{v}% at {h} rows"
                );
                if let Some((y, colour)) = prev {
                    assert!(
                        level < y || (level == y && fg == colour),
                        "{v}% at {h} rows, {warn}/{critical}"
                    );
                }
                prev = Some((level, fg));
            }
        }
    }
}

#[test]
fn gpu_load_reproduces_both_dips_and_breaks_at_a_missing_poll() {
    let history = [
        Some(100),
        Some(74),
        Some(100),
        Some(75),
        Some(100),
        None,
        Some(22),
    ]
    .into_iter()
    .map(|v| ChartPoint::new(v, Tone::Cyan))
    .collect();
    let b = render_chart(ChartMetric::Gpu, &history, 50);
    let (low, colour) = gpu_sample(&b, 43).unwrap();
    let (higher, other) = gpu_sample(&b, 45).unwrap();
    assert!(low > higher);
    assert_eq!((colour, other), (GREEN, YELLOW));
    assert_eq!(gpu_sample(&b, 46).unwrap().1, RED);
    // The high section of the step back up is red, its middle is amber.
    assert_eq!(b[(46, 1)].fg, RED);
    assert_eq!(b[(46, 2)].fg, YELLOW);
    assert_eq!(
        b[(45, 2)].fg,
        b[(46, 2)].fg,
        "same band in either direction"
    );
    assert_eq!(gpu_sample(&b, 47), None);
    assert_eq!(gpu_sample(&b, 48).unwrap().1, GREEN);
    assert_eq!((1..11).filter(|y| b[(48, *y)].fg == GREEN).count(), 1);
}

#[test]
fn meters_fill_in_eighths_and_the_wide_process_table_shows_one_per_share() {
    let meter_text = |pct: f64, cells: usize| -> String {
        crate::theme::stipple_meter(pct, cells, crate::theme::GREEN)
            .into_iter()
            .map(|span| span.content.into_owned())
            .collect()
    };
    assert_eq!(meter_text(0.0, 3), "░░░");
    assert_eq!(meter_text(100.0, 3), "███");
    assert_eq!(meter_text(50.0, 3), "█▌░");
    assert_eq!(meter_text(4.0, 3), "▏░░", "a small share still shows");
    assert_eq!(meter_text(250.0, 2), "██");

    let mut app = test_app(1);
    app.collector.current.llm_processes = vec![LlmProcess {
        pid: 42,
        name: "omlx-server".into(),
        command: "/usr/local/bin/omlx-server --port 8080".into(),
        rss: 14 << 30,
        cpu: 3.0,
        memory_percent: Some(40.0),
        state: "S".into(),
        pageins: None,
        pagein_rate: None,
        footprint: None,
        gpu_time_ns: None,
        gpu_percent: None,
    }];
    let rendered = render_app(&app, 180, 40);
    assert!(rendered.contains("MEM%"), "{rendered}");
    // 40% of three cells is 9.6 eighths: one full cell, a quarter, and stipple track.
    assert!(rendered.contains("█▎░ 40.0%"), "{rendered}");
    // No footprint from the OS: no column of dashes.
    assert!(!rendered.contains("FOOTPRINT"), "{rendered}");
    assert!(!rendered.contains("GPU%"), "{rendered}");
    // A runtime's resident size leaves its GPU memory out; the footprint
    // has it, without repeating a one-process total.
    app.collector.current.llm_processes[0].footprint = Some(23 << 30);
    for width in [180, 100] {
        let rendered = render_app(&app, width, 40);
        assert!(
            rendered.contains("FOOTPRINT") && rendered.contains("23.0 GiB"),
            "{rendered}"
        );
        assert!(
            !rendered.contains("footprint 23.0 GiB · RSS 14.0 GiB")
                && rendered.contains("14.0 GiB"),
            "{rendered}"
        );
    }
    // Per-process Metal GPU% appears as a column on wide tables and inside
    // the selected-process detail line on narrower tables.
    app.collector.current.llm_processes[0].gpu_percent = Some(84.2);
    let wide = render_app(&app, 180, 40);
    assert!(wide.contains("GPU%") && wide.contains("84.2%"), "{wide}");
    let narrow = render_app(&app, 100, 40);
    assert!(
        !narrow.contains("GPU%") && narrow.contains("GPU 84.2%"),
        "{narrow}"
    );
    // Latency range bars still appear when llm_details is None (e.g. proxy ITL).
    app.collector.current.llm_details = None;
    app.collector.current.llm_latency = Some(domain::Latency {
        first_token: Some((120.0, Some(450.0))),
        inter_token: Some((12.0, Some(38.0))),
    });
    let with_lat = render_app(&app, 180, 40);
    assert!(
        with_lat.contains("first token") && with_lat.contains("inter-token"),
        "{with_lat}"
    );
}

#[test]
fn paging_scales_to_its_warning_rate_so_a_trickle_stays_small() {
    // 124 KiB/s of steady page-ins: well under the 1 MiB/s warning rate.
    let history = VecDeque::from(vec![ChartPoint::new(Some(124 * 1024), Tone::Green); 40]);
    let buffer = render_chart(ChartMetric::Swap, &history, 60);
    let column = 57;
    let bar = (0..12)
        .filter(|y| {
            let cell = &buffer[(column, *y)];
            // The write lane's measured zero is a baseline sliver, not bar.
            cell.bg == GREEN || (cell.fg == GREEN && !matches!(cell.symbol(), "─" | " " | "▁"))
        })
        .count();
    assert!(bar <= 2, "a trickle is a short bar, not a slab: {bar} rows");
    // Each lane tops out at no less than the warning rate.
    let top: String = (0..14).map(|x| buffer[(x, 1)].symbol()).collect();
    assert!(top.contains("1.0 MiB/s"), "{top}");
}

#[test]
fn short_rate_panels_draw_a_sparkline_instead_of_a_hint() {
    let history: VecDeque<_> = (0..30)
        .map(|i| ChartPoint::new((i % 3 != 0).then_some(300 + i as u64 * 5), Tone::Green))
        .collect();
    let app = test_app(0);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(40, 4)).unwrap();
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
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
    assert!(!text.contains("Enter: history"), "{text}");
    // Bars in the sample's grade, with gaps where nothing was generating.
    let columns: Vec<bool> = (1..39)
        .map(|x| (1..3).any(|y| buffer[(x, y)].bg == GREEN))
        .collect();
    assert!(
        columns.iter().filter(|filled| **filled).count() >= 15,
        "{columns:?}"
    );
    assert!(
        columns.windows(2).any(|pair| pair[0] != pair[1]),
        "idle samples stay empty"
    );
}

#[test]
fn memory_shows_headroom_against_the_gpu_limit_and_what_ram_has_left() {
    let gib = 1024 * MIB;
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    // A model loads halfway: wired jumps, cache is squeezed; pressure turns yellow.
    app.collector.load_history = (0..40)
        .map(|i| ChartPoint::new(Some(90), if i < 20 { Tone::Green } else { Tone::Yellow }))
        .collect();
    app.collector.composition_history = (0..40)
        .map(|i| {
            Some(if i < 20 {
                [4 * gib, 12 * gib, 2 * gib, 14 * gib, 4 * gib]
            } else {
                [20 * gib, 6 * gib, 2 * gib, 4 * gib, 4 * gib]
            })
        })
        .collect();
    // GPU memory follows the load: 4 GiB, then 20, against a 32 GiB limit.
    app.collector.gpu_memory_history = (0..40)
        .map(|i| Some(if i < 20 { 4 * gib } else { 20 * gib }))
        .collect();
    {
        let sample = &mut app.collector.current;
        sample.total_memory = 36 * gib;
        sample.wired = 20 * gib;
        sample.anonymous = 6 * gib;
        sample.compressor = 2 * gib;
        sample.file_backed = 4 * gib;
        sample.metal.resource_limit = Some(32 * gib);
        // No Metal count: the meter reads wired memory, which bounds it.
        sample.gpu_in_use = None;
        sample.pressure_tone = Tone::Yellow;
    }
    let draw = |app: &App, width: u16, height: u16| {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                app.render_indicator_chart(
                    frame,
                    frame.area(),
                    "memory",
                    &app.collector.load_history,
                    ChartMetric::Memory,
                )
            })
            .unwrap();
        terminal.backend().buffer().clone()
    };
    let render = |app: &App| {
        let buffer = draw(app, 60, 20);
        let text: String = (0..20)
            .map(|y| (0..60).map(|x| buffer[(x, y)].symbol()).collect::<String>() + "\n")
            .collect();
        (buffer, text)
    };
    let (buffer, text) = render(&app);
    for label in [
        // One pool: all of RAM in one bar, and what is left of it.
        "│RAM ",
        "28.0 / 36.0 GiB",
        "8.0 GiB for models before swapping",
        // The legend is the breakdown directly under the RAM bar.
        "▪wired 20.0 GiB ▪app 6.0 GiB ▪comp 2.0 GiB ▪cache 4.0 GiB",
        // What is left over time, on its own scale.
        " 20.0 GiB ",
    ] {
        assert!(text.contains(label), "missing {label}\n{text}");
    }
    // Memory is unified: the GPU is a part of the RAM bar, never a meter
    // or a chart of its own.
    assert!(!text.contains("│GPU "), "{text}");
    assert!(!text.contains("32.0 GiB \n"), "{text}");
    assert!(!text.contains("resident"), "{text}");
    // The chart's scale is a plain size: "left" is the reading's word, so
    // a second "… left" beside it would read as a second reading.
    assert!(!text.contains("    left "), "{text}");
    // The GPU's share of its limit is the header's; the panel says what
    // is left.
    assert!(!text.contains("GPU at "), "{text}");
    // The pressure line leaves the panel background unchanged.
    let edge = |x: u16| (3..19).find(|y| buffer[(x, *y)].symbol() == "━").unwrap();
    assert!(edge(57) > edge(30) + 2, "{text}");
    assert_eq!(buffer[(30, edge(30))].fg, GREEN);
    assert_eq!(buffer[(57, edge(57))].fg, YELLOW);
    for x in [30, 57] {
        for y in edge(x)..=18 {
            assert_eq!(
                buffer[(x, y)].bg,
                crate::theme::PANEL,
                "background at {x},{y}"
            );
        }
    }

    // With Metal's count and the model's size, wired RAM splits into the
    // model, the rest of what the GPU holds, and wired RAM that is not its.
    app.collector.current.gpu_in_use = Some(19 * gib);
    app.collector.current.llm_model_memory = Some(16 * gib);
    let (buffer, text) = render(&app);
    for label in [
        // One edge row: the most detailed split whose sizes fit, the GPU's
        // part with the rest of wired RAM beside it.
        "▪model 16.0 GiB ▪KV cache & other 3.0 GiB",
        "▪wired 1.0 GiB ▪app 6.0 GiB ▪comp 2.0 GiB ▪cache 4.0 GiB",
        "28.0 / 36.0 GiB",
    ] {
        assert!(text.contains(label), "missing {label}\n{text}");
    }
    let fill = crate::memory_headroom::gpu_fill();
    let wired_cells = (0..60).filter(|x| buffer[(*x, 1)].bg == fill).count();
    assert!(
        wired_cells > 10,
        "the model's part of the bar: {wired_cells}"
    );
    // The same RAM, so the bar's parts are the pool's: nothing counted twice.
    assert!(text.matches("before swapping").count() == 1, "{text}");
    // RAM is the cap; the GPU limit would let the model grow further, at
    // the cost of the other apps.
    assert!(text.contains("GPU limit allows 13.0 GiB"), "{text}");

    // The GPU limit nearer than what RAM has left: that is the headroom.
    app.collector.current.wired = 31 * gib;
    app.collector.current.gpu_in_use = Some(30 * gib);
    app.collector.current.anonymous = gib;
    app.collector.current.compressor = 0;
    app.collector.current.file_backed = 3 * gib;
    let (buffer, text) = render(&app);
    assert!(text.contains("2.0 GiB for models · GPU limit"), "{text}");
    // The limit is the cap: no second line.
    assert!(!text.contains("allows"), "{text}");
    assert_eq!(buffer[(6, 1)].bg, YELLOW, "94% of the limit");
    // Past the limit says so, in red.
    app.collector.current.wired = 33 * gib;
    app.collector.current.gpu_in_use = Some(33 * gib);
    let (buffer, text) = render(&app);
    assert!(text.contains("over GPU limit by 1.0 GiB"), "{text}");
    assert_eq!(buffer[(6, 1)].bg, RED);
    // A count above wired RAM is not a part of it: the kinds stay whole.
    app.collector.current.wired = 20 * gib;
    app.collector.current.gpu_in_use = Some(24 * gib);
    app.collector.current.llm_model_memory = None;
    let (_, text) = render(&app);
    assert!(
        text.contains("▪ wired 20.0") && !text.contains("other wired"),
        "{text}"
    );
    app.collector.current.gpu_in_use = None;
    app.collector.current.anonymous = 6 * gib;
    app.collector.current.compressor = 2 * gib;
    app.collector.current.file_backed = 4 * gib;

    // Cards with memory of their own are a second pool: VRAM and RAM each
    // get a meter, what is left, and a chart. Nothing of VRAM is in RAM.
    let pools = |app: &App, memory: crate::gpu::Memory| {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(60, 20)).unwrap();
        terminal
            .draw(|frame| {
                let columns = |width: usize| {
                    app.composition_columns(40, width)
                        .into_iter()
                        .zip(app.gpu_memory_columns(40, width))
                        .map(|(sizes, gpu)| {
                            sizes.map(|sizes| crate::memory_headroom::Column {
                                sizes,
                                gpu,
                                tone: Tone::Green,
                            })
                        })
                        .collect()
                };
                crate::memory_headroom::draw_for(
                    frame,
                    frame.area(),
                    &app.collector.current,
                    memory,
                    columns,
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let text: String = (0..20)
            .map(|y| (0..60).map(|x| buffer[(x, y)].symbol()).collect::<String>() + "\n")
            .collect();
        text
    };
    let text = pools(
        &app,
        crate::gpu::Memory::Dedicated {
            used: 20 * gib,
            total: 24 * gib,
        },
    );
    for label in [
        "VRAM ",
        "20.0 / 24.0 GiB",
        "4.0 GiB left",
        "RAM ",
        "28.0 / 36.0 GiB",
        "8.0 GiB for models before swapping",
        // What the card has left over time, the model's pool, on its own
        // plain scale.
        "25.0 GiB  ",
    ] {
        assert!(text.contains(label), "missing {label}\n{text}");
    }
    assert!(
        !text.contains("GPU limit") && !text.contains("other wired"),
        "{text}"
    );
    // A GPU that shares RAM and gives no count of its part (DGX Spark):
    // one pool, and a line saying there is no VRAM to look for.
    app.collector.current.gpus = crate::gpu::parse("0, GPU-s, NVIDIA GB10, 42, [N/A], [N/A], 51\n");
    app.collector.current.metal.resource_limit = None;
    app.collector.current.mlx.recommended_working_set = None;
    let text = pools(&app, crate::gpu::memory(&app.collector.current.gpus));
    assert!(
        text.contains("28.0 / 36.0 GiB") && text.contains("8.0 GiB for models before swapping")
    );
    assert!(!text.contains("VRAM"), "{text}");
    app.collector.current.gpus.clear();

    // No GPU limit known: RAM alone. A short panel keeps the meters only.
    app.collector.current.metal.resource_limit = None;
    app.collector.current.mlx.recommended_working_set = None;
    let buffer = draw(&app, 40, 4);
    let text: String = (0..4)
        .map(|y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>() + "\n")
        .collect();
    assert!(text.contains("RAM") && !text.contains("GPU"), "{text}");

    // Without composition counters, the occupancy line also stays unfilled.
    app.collector.current.vm_available = false;
    app.collector.composition_history = std::iter::repeat_n(None, 40).collect();
    let buffer = draw(&app, 60, 20);
    assert!((0..20).any(|y| buffer[(57, y)].symbol() == "━"));
    assert!((1..19).all(|y| buffer[(57, y)].bg == crate::theme::PANEL));
}

#[test]
fn rate_headlines_match_their_charts_and_name_a_summed_rate() {
    // Two requests decode while the prefill that came before them is over:
    // the screenshot that read "AVG PREFILL 209.0" above a 71.7 bar.
    let mut app = test_app(0);
    let request = |id: &str| domain::RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt: 50_705,
        cached: None,
        output: Some(15),
        output_tps: Some(21.8),
        completed: false,
        queued: false,
        prefilled: None,
        idle_for: None,
        ttft_ms: None,
        observed_at: Some(SystemTime::now()),
        tools: None,
        ..domain::RequestUsage::default()
    };
    app.collector.current = Sample {
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_generation_tps: Some(43.6),
        llm_generation_tps_live: true,
        llm_prefill_tps: Some(209.0),
        llm_requests: vec![request("a"), request("b")],
        ..Sample::default()
    };
    let generation = VecDeque::from([ChartPoint::new(Some(436), Tone::Green)]);
    let text = render_view(60, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "generation",
            &generation,
            ChartMetric::Generation,
        )
    });
    assert!(text.contains("live 43.6 tok/s"), "{text}");
    assert!(text.contains("total of 2 requests"), "{text}");

    // Aggregate-only engines (vLLM, SGLang, TensorFold, TGI, etc.) do not list
    // individual requests, but still report active_requests: keep labelling
    // their multi-request generation speed as a total.
    app.collector.current.llm_requests.clear();
    app.collector.current.llm_active_requests = Some(4);
    let aggregate = render_view(60, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "generation",
            &generation,
            ChartMetric::Generation,
        )
    });
    assert!(aggregate.contains("total of 4 requests"), "{aggregate}");

    let mut last = ChartPoint::new(Some(717), Tone::Green);
    last.observed_at = SystemTime::now() - Duration::from_secs(1);
    let prefill = VecDeque::from([last, ChartPoint::new(None, Tone::Muted)]);
    let text = render_view(60, 8, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "prefill",
            &prefill,
            ChartMetric::Prefill,
        )
    });
    // The headline is the plotted sample. The server's lifetime average is
    // a different figure; it lives in diagnostics, not beside the chart.
    assert!(text.contains("last 71.7 tok/s · 1s old"), "{text}");
    assert!(!text.contains("server avg"), "{text}");
    assert!(!text.contains("avg PREFILL"), "{text}");
}

#[test]
fn disk_activity_is_storage_rates_and_cache_blocks_since_the_last_sample() {
    let at = Instant::now();
    let reading = |read: u64, written: u64, seconds: u64, started: u64| process_memory::Reading {
        pid: 7,
        started,
        resident: 1,
        footprint: 1,
        peak: 1,
        disk_read: Some(read),
        disk_written: Some(written),
        at: at + Duration::from_secs(seconds),
    };
    let cache = |loads, saves, evictions| domain::SsdCache {
        used: 1,
        capacity: 2,
        loads,
        saves,
        evictions,
        ..Default::default()
    };
    let first = reading(0, 0, 0, 1);
    let next = reading(800 * MIB, 4 * MIB, 2, 1);
    let activity = crate::collector::disk_activity(
        Some(&next),
        Some(&first),
        Some(cache(12, 3, 1)),
        Some(cache(2, 3, 0)),
    );
    assert_eq!(
        activity,
        domain::DiskActivity {
            read: Some(400 * MIB),
            write: Some(2 * MIB),
            loads: 10,
            saves: 0,
            evictions: 1,
            weights: 0,
            table: 0,
            table_unmoved_ms: 0,
        }
    );
    assert_eq!(activity.rate(), Some(402 * MIB));
    // A restarted runtime (new start time, counters reset) reads as nothing.
    let restarted = crate::collector::disk_activity(
        Some(&reading(0, 0, 3, 2)),
        Some(&next),
        Some(cache(0, 0, 0)),
        Some(cache(12, 3, 1)),
    );
    assert_eq!(restarted, domain::DiskActivity::default());
    assert_eq!(restarted.rate(), None);
    assert_eq!(process_memory::disk_rates(&first, Some(&first)), None);
    assert_eq!(process_memory::disk_rates(&first, None), None);
}

#[test]
fn the_cache_panel_charts_hits_and_adds_ssd_lanes_while_the_disk_is_busy() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    // Without disk readings the panel keeps each interval's reuse.
    assert_eq!(app.cache_panel().0, "KV cache");
    app.collector.current.ssd_cache = Some(domain::SsdCache {
        used: 120 * 1024 * MIB,
        capacity: 120 * 1024 * MIB,
        ..Default::default()
    });
    app.collector.current.disk = domain::DiskActivity {
        read: Some(850 * MIB),
        write: Some(2 * MIB),
        loads: 38,
        ..Default::default()
    };
    // 1.2M prompt tokens this session, 1.08M served from the cache, measured
    // prefill at 200 tok/s: the cache saved 1h 30m of prefill.
    app.collector.current.llm_total_prompt_tokens = Some(1_200_000);
    app.collector.current.llm_total_cached_tokens = Some(1_080_000);
    // Of those, mlxtop watched 360k being served from cache.
    app.collector.current.llm_watched_cached_tokens = Some(360_000);
    app.collector.prefill_history.clear();
    for _ in 0..5 {
        push_history_with_tone(
            &mut app.collector.prefill_history,
            Some(2000),
            Tone::Green,
            60,
        );
    }
    app.collector.current.llm_requests = vec![RequestUsage {
        prompt: 29_000,
        cached: Some(26_000),
        ..RequestUsage::default()
    }];
    for second in 0..30 {
        push_history_with_tone(
            &mut app.collector.disk_history,
            Some(if second % 10 == 0 { 850 * MIB } else { 0 }),
            Tone::Cyan,
            60,
        );
    }
    let (name, history, metric) = app.cache_panel();
    let cache_history = history.clone();
    let history = &cache_history;
    let tall = render_view(70, 14, |frame| {
        app.render_indicator_chart(frame, frame.area(), name, history, metric)
    });
    // The hit rate over time is the body; the disk's read and write lanes
    // sit under it while it moved in the window; what the cache saved and
    // what the SSD is doing are on the bottom edge.
    for label in [
        " KV cache ",
        "hit 64%",
        "100%",
        "read ",
        "write · none",
        "≈30m 0s saved · loading prefixes from SSD · 120.0 GiB on SSD",
    ] {
        assert!(tall.contains(label), "missing {label}\n{tall}");
    }
    assert!(
        !tall.contains("model I/O") && !tall.contains("session"),
        "{tall}"
    );
    // The disk quiet in the window: no lanes, the hit rate has the rows.
    let busy = app.collector.disk_history.clone();
    app.collector
        .disk_history
        .iter_mut()
        .for_each(|point| point.value = Some(0));
    let calm = render_view(70, 14, |frame| {
        app.render_indicator_chart(frame, frame.area(), name, history, metric)
    });
    app.collector.disk_history = busy;
    assert!(!calm.contains("read ") && calm.contains("SSD"), "{calm}");
    // The Overview and the enlarged view both use it.
    let screen = render_app(&app, 180, 50);
    assert!(screen.contains("KV cache"), "{screen}");
    app.charts.focused = Chart::Cache;
    app.charts.expanded = true;
    assert!(render_app(&app, 120, 40).contains("KV cache"));
}

#[test]
fn cache_impact_reads_activity_speed_and_shares() {
    use crate::cache_impact::{activity, prefill_speed, runtime_totals};
    let mut sample = Sample::default();
    let none = VecDeque::new();
    assert_eq!(prefill_speed(&none, &sample), None);
    sample.llm_prefill_tps = Some(150.0);
    assert_eq!(prefill_speed(&none, &sample), Some(150.0));
    sample.llm_cache_efficiency = Some(62.0);
    sample.llm_total_prompt_tokens = Some(1000);
    sample.llm_total_cached_tokens = Some(600);
    assert_eq!(runtime_totals(&sample), Some((1000, 600)));
    // The SSD tier's own counts split the hits into memory and disk.
    sample.ssd_cache = Some(domain::SsdCache {
        capacity: 1,
        hit_tokens: Some(600),
        disk_hit_tokens: Some(1),
        ..Default::default()
    });
    assert_eq!(
        crate::cache_impact::tiers(&sample),
        Some(crate::cache_impact::Tiers {
            prompt: 1000,
            memory: 599,
            disk: 1
        })
    );
    // The SSD tier counting more lookups than the session's hits does not
    // widen the bar: its two tiers add up to the title's rate.
    let mut overcounted = sample.clone();
    overcounted.ssd_cache = Some(domain::SsdCache {
        capacity: 1,
        hit_tokens: Some(640),
        disk_hit_tokens: Some(20),
        ..Default::default()
    });
    let split = crate::cache_impact::tiers(&overcounted).unwrap();
    assert_eq!(split.memory + split.disk, 600, "60% of 1000, as the title");
    assert_eq!(
        crate::cache_impact::tiers_label(crate::cache_impact::tiers(&sample).unwrap()),
        "RAM 60% · SSD <1%"
    );
    sample.ssd_cache = None;
    sample.llm_total_cached_tokens = Some(2000);
    assert_eq!(
        runtime_totals(&sample),
        None,
        "more cached than sent is not believed"
    );
    sample.llm_requests = vec![
        RequestUsage {
            prompt: 100,
            cached: Some(40),
            ..RequestUsage::default()
        },
        RequestUsage {
            prompt: 0,
            cached: Some(0),
            ..RequestUsage::default()
        },
    ];
    assert_eq!(activity(&sample), None);
    for (disk, state) in [
        (
            domain::DiskActivity {
                evictions: 1,
                ..Default::default()
            },
            "evicting old prefixes",
        ),
        (
            domain::DiskActivity {
                loads: 1,
                saves: 1,
                ..Default::default()
            },
            "loading and saving prefixes",
        ),
        (
            domain::DiskActivity {
                saves: 1,
                ..Default::default()
            },
            "saving prefixes to SSD",
        ),
        (
            domain::DiskActivity {
                read: Some(0),
                write: Some(0),
                ..Default::default()
            },
            "disk idle",
        ),
        (
            domain::DiskActivity {
                read: Some(400 * MIB),
                write: Some(0),
                ..Default::default()
            },
            "disk busy",
        ),
        (
            domain::DiskActivity {
                read: Some(MIB),
                write: Some(0),
                ..Default::default()
            },
            "light disk traffic",
        ),
    ] {
        sample.disk = disk;
        assert_eq!(activity(&sample).map(|(s, _)| s), Some(state));
    }
}

#[test]
fn decode_time_reads_are_weights_and_the_disk_panel_shows_their_cost() {
    use crate::collector::weight_reads;
    let mut sample = Sample {
        llm_generation_tps: Some(18.0),
        disk: domain::DiskActivity {
            read: Some(900 * MIB),
            write: Some(0),
            ..Default::default()
        },
        ..Sample::default()
    };
    assert_eq!(
        weight_reads(&sample),
        900 * MIB,
        "reads while decoding are weights"
    );
    sample.disk.loads = 3;
    assert_eq!(weight_reads(&sample), 0, "a prompt-cache load is the cache");
    sample.disk.loads = 0;
    sample.llm_prefill_tokens_expected = Some(4000);
    assert_eq!(weight_reads(&sample), 0, "prefill reads its cache");
    sample.llm_prefill_tokens_expected = None;
    sample.disk.read = Some(MIB);
    assert_eq!(weight_reads(&sample), 0, "a trickle is not streaming");
    sample.disk.read = Some(900 * MIB);
    sample.llm_generation_tps = None;
    assert_eq!(weight_reads(&sample), 0, "no decode, no weights");

    let mut reads = VecDeque::new();
    assert_eq!(crate::cache_impact::weights(&reads), None);
    // A few reads that coincided with decoding are not a streamed model.
    for (speed, from_disk) in [(42.0, false), (40.0, false), (18.0, true), (44.0, false)] {
        reads.push_back(domain::DecodeRead {
            speed,
            from_disk,
            from_table: false,
        });
    }
    assert_eq!(crate::cache_impact::weights(&reads), None);
    for (speed, from_disk) in [(42.0, false), (40.0, false), (18.0, true), (44.0, false)]
        .into_iter()
        .cycle()
        .take(16)
    {
        reads.push_back(domain::DecodeRead {
            speed,
            from_disk,
            from_table: false,
        });
    }
    assert_eq!(
        crate::cache_impact::weights(&reads),
        Some((0.25, Some(18.0), Some(42.0)))
    );

    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.decode_reads = reads;
    app.collector.current.disk = domain::DiskActivity {
        read: Some(900 * MIB),
        write: Some(0),
        weights: 900 * MIB,
        ..Default::default()
    };
    for second in 0..20 {
        push_history_with_tone(
            &mut app.collector.disk_history,
            Some(if second % 2 == 0 { 900 * MIB } else { 0 }),
            Tone::Blue,
            60,
        );
    }
    let (name, history, metric) = app.cache_panel();
    let history = history.clone();
    let screen = render_view(80, 10, |frame| {
        app.render_indicator_chart(frame, frame.area(), name, &history, metric)
    });
    // Weights read while decoding lead the KV cache panel: they cost every
    // token.
    for label in [
        " KV cache ",
        "weights",
        "25% of decode from disk · 18 vs 42 tok/s",
    ] {
        assert!(screen.contains(label), "missing {label}\n{screen}");
    }
    let narrow = render_view(30, 10, |frame| {
        app.render_indicator_chart(frame, frame.area(), name, &history, metric)
    });
    assert!(narrow.contains("weights"), "{narrow}");
}

#[test]
fn an_ngram_tables_reads_are_not_weights_and_have_a_lane_of_their_own() {
    use crate::collector::{table_read, weight_reads};
    let table_reads = |sample: &Sample, previous: Option<&Sample>| table_read(sample, previous).0;
    // Qwen4-35B-A3B on Splash, its table streamed from SSD: 80 MiB/s read
    // while decoding, of which Splash counted 30 MiB as the table's.
    let engram = |read_bytes: Option<u64>| {
        Some(crate::model_variant::Engram {
            tensor: crate::model_variant::ENGRAM_TENSOR.into(),
            bytes: Some(21_760_487_424),
            cache_bytes: Some(352_845_824),
            read_bytes,
            ..Default::default()
        })
    };
    let mut previous = Sample {
        ts: Some(10_000),
        ..Sample::default()
    };
    previous.model.engram = engram(Some(2_000 * MIB));
    let mut sample = Sample {
        ts: Some(12_000),
        llm_generation_tps: Some(60.0),
        disk: domain::DiskActivity {
            read: Some(80 * MIB),
            write: Some(0),
            ..Default::default()
        },
        ..Sample::default()
    };
    sample.model.engram = engram(Some(2_060 * MIB));
    sample.disk.table = table_reads(&sample, Some(&previous));
    assert_eq!(sample.disk.table, 30 * MIB);
    assert_eq!(weight_reads(&sample), 50 * MIB, "the rest is weights");
    // Each row read costs the SSD a 16 KiB page: Splash read 161k rows as
    // 1.8 GB, though it asked for 22 MB. 4,000 rows in 2 s are 31 MiB/s.
    sample.model.engram.as_mut().unwrap().reads = Some(14_000);
    previous.model.engram.as_mut().unwrap().reads = Some(10_000);
    sample.disk.table = table_reads(&sample, Some(&previous));
    assert_eq!(sample.disk.table, 4_000 * 16 * 1024 / 2);
    assert_eq!(weight_reads(&sample), 80 * MIB - 4_000 * 16 * 1024 / 2);
    // Never more than the runtime read.
    sample.model.engram.as_mut().unwrap().reads = Some(30_000);
    sample.disk.table = table_reads(&sample, Some(&previous));
    assert_eq!((sample.disk.table, weight_reads(&sample)), (80 * MIB, 0));
    sample.model.engram.as_mut().unwrap().reads = None;
    // A count not polled again since, decoding from rest: what decode read
    // is the table's.
    sample.model.engram = engram(Some(2_000 * MIB));
    sample.disk.table = table_reads(&sample, Some(&previous));
    assert_eq!((sample.disk.table, weight_reads(&sample)), (80 * MIB, 0));
    // Mid-answer, it reads at the rate it last did: weights streamed beside
    // it still show.
    let mut decoding = previous.clone();
    decoding.llm_generation_tps = Some(60.0);
    decoding.disk = domain::DiskActivity {
        read: Some(80 * MIB),
        table: 30 * MIB,
        ..Default::default()
    };
    let (table, unmoved) = crate::collector::table_read(&sample, Some(&decoding));
    sample.disk.table = table;
    assert_eq!(
        (sample.disk.table, weight_reads(&sample)),
        (30 * MIB, 50 * MIB)
    );
    assert_eq!(unmoved, 2_000);
    // A second count in a row that stayed is one that did: decode read
    // weights.
    decoding.disk.table_unmoved_ms = unmoved;
    let (table, _) = crate::collector::table_read(&sample, Some(&decoding));
    sample.disk.table = table;
    assert_eq!((sample.disk.table, weight_reads(&sample)), (0, 80 * MIB));
    // When it moves again, its rows count over all the time since it last
    // did: 60 MiB in 4 s.
    sample.model.engram = engram(Some(2_060 * MIB));
    decoding.model.engram = engram(Some(2_000 * MIB));
    decoding.disk.table_unmoved_ms = 2_000;
    let (table, unmoved) = crate::collector::table_read(&sample, Some(&decoding));
    assert_eq!((table, unmoved), (15 * MIB, 0));
    // All but a trickle the table's: no weights from disk.
    sample.model.engram = engram(Some(2_150 * MIB));
    sample.disk.table = table_reads(&sample, Some(&previous));
    assert_eq!(weight_reads(&sample), 0);
    // A table without a count of its own: what decode reads is the table.
    sample.model.engram = engram(None);
    sample.disk.table = table_reads(&sample, Some(&previous));
    assert_eq!((sample.disk.table, weight_reads(&sample)), (80 * MIB, 0));
    assert_eq!(
        crate::cache_impact::activity(&sample).map(|(state, _)| state),
        Some("reading its n-gram table")
    );
    // A model without one: decode reads are weights, as before.
    sample.model.engram = None;
    sample.disk.table = table_reads(&sample, Some(&previous));
    assert_eq!((sample.disk.table, weight_reads(&sample)), (0, 80 * MIB));

    // The runtime disk chart: the table's reads in their own lane.
    let mut history = VecDeque::new();
    for second in 0..20_u64 {
        push_history_with_tone(&mut history, Some(40 * MIB), Tone::Cyan, 60);
        history.back_mut().unwrap().split = Some(domain::Split {
            lower: 40 * MIB,
            lower_tone: Tone::Cyan,
            upper_tone: Tone::Cyan,
            table: if second % 2 == 0 { 30 * MIB } else { 40 * MIB },
        });
    }
    let screen = render_view(60, 6, |frame| {
        crate::lane_chart::draw(frame, frame.area(), &history, 20, 14, MIB)
    });
    for label in ["n-gram table", "read", "write · none"] {
        assert!(screen.contains(label), "missing {label}\n{screen}");
    }
    // Without table reads, the two lanes as before.
    for point in &mut history {
        point.split.as_mut().unwrap().table = 0;
    }
    let screen = render_view(60, 6, |frame| {
        crate::lane_chart::draw(frame, frame.area(), &history, 20, 14, MIB)
    });
    assert!(!screen.contains("n-gram"), "{screen}");
}

#[test]
fn u_opens_the_session_summary_and_any_key_closes_it() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE));
    assert!(app.summary_open);
    let screen = render_app(&app, 120, 40);
    assert!(screen.contains("Session summary"), "{screen}");
    assert!(screen.contains("Speed lost: none"), "{screen}");
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert!(!app.summary_open && !app.quit);
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
    assert!(app.quit);
    app.help = true;
    assert!(render_app(&app, 120, 40).contains("u               session summary"));
}

#[test]
fn the_paging_edge_says_what_paging_means_not_its_rate_again() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let edge_of = |app: &App, metric: ChartMetric| {
        let history = app.collector.swap_history.clone();
        let screen = render_view(60, 8, |frame| {
            app.render_indicator_chart(frame, frame.area(), "swap", &history, metric)
        });
        screen.lines().last().unwrap_or_default().to_owned()
    };
    let edge = |app: &App| edge_of(app, ChartMetric::FileIo);
    let sample = &mut app.collector.current;
    sample.rate_ready = true;
    sample.paging_unavailable = false;
    (
        sample.swap_in,
        sample.swap_out,
        sample.page_in,
        sample.page_out,
    ) = (0, 0, 0, 0);
    assert!(edge(&app).contains("no file paging"));
    assert!(edge_of(&app, ChartMetric::Swap).contains("no swapping"));
    app.collector.current.page_in = 140 * 1024;
    app.collector.current.pressure = "GREEN".into();
    app.collector.current.availability = Some(40);
    assert!(edge(&app).contains("reading files · memory not tight"));
    app.collector.current.pressure = "YELLOW".into();
    assert!(edge(&app).contains("reading files back: memory is tight"));
    // Swap has its own panel and words: file paging never reads as swapping.
    assert!(edge_of(&app, ChartMetric::Swap).contains("no swapping"));
    app.collector.current.swap_out = 64 * 1024;
    assert!(edge_of(&app, ChartMetric::Swap).contains("light swapping"));
    app.collector.current.swap_out = MIB;
    assert!(edge_of(&app, ChartMetric::Swap).contains("swapping: memory is short"));
    assert!(
        !edge(&app).contains("page-in"),
        "no rate repeated on the edge"
    );
    app.collector.current.paging_unavailable = true;
    assert!(edge(&app).contains("file paging unavailable"));
    assert!(edge_of(&app, ChartMetric::Swap).contains("swap traffic unavailable"));
}

#[test]
fn the_enlarged_memory_view_gives_each_kinds_size() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let history = app.collector.load_history.clone();
    let render = |height| {
        render_view(90, height, |frame| {
            app.render_indicator_chart(frame, frame.area(), "memory", &history, ChartMetric::Memory)
        })
    };
    let tall = render(20);
    // The legend is the breakdown: each kind with its size and unit.
    assert!(
        tall.contains("wired 3.2 GiB") && tall.contains("app 12.4 GiB"),
        "{tall}"
    );
    assert!(tall.contains("cache 3.3 GiB"), "{tall}");
    // Narrower, the kinds wrap onto two rows inside: sizes whole, never cut.
    let narrow = render_view(40, 20, |frame| {
        app.render_indicator_chart(frame, frame.area(), "memory", &history, ChartMetric::Memory)
    });
    assert!(
        narrow.contains("▪ wired 3.2 GiB  ▪ app 12.4 GiB")
            && narrow.contains("▪ comp 1.6 GiB  ▪ cache 3.3 GiB"),
        "{narrow}"
    );
    assert!(
        !render(10).contains("wired 3.2 ·"),
        "the Overview panel keeps to its meters"
    );
}

#[test]
fn one_moment_sits_at_the_same_place_on_every_chart() {
    // A slowdown three samples long, ten seconds ago, marked on generation
    // and memory: its marks must line up, or a cause cannot be read across
    // the charts. Memory's axis labels are wider than the others', and the
    // window once ignored that, so memory showed fewer seconds.
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let sizes = crate::memory_composition::segments(&app.collector.current);
    let now = SystemTime::now();
    let point = |value, tone| ChartPoint {
        value: Some(value),
        tone,
        observed_at: now,
        slowdown: None,
        split: None,
    };
    let collector = &mut app.collector;
    collector.generation_history.clear();
    collector.load_history.clear();
    collector.composition_history.clear();
    for index in 0..400 {
        let tone = if (387..390).contains(&index) {
            Tone::Unusual
        } else {
            Tone::Green
        };
        let speed_tone = if tone == Tone::Unusual {
            tone
        } else {
            Tone::Cyan
        };
        collector
            .generation_history
            .push_back(point(500, speed_tone));
        collector.load_history.push_back(point(57, tone));
        collector.composition_history.push_back(sizes);
    }
    for (width, height) in [(120, 40), (160, 48), (211, 55)] {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let regions = app.charts.regions.borrow().clone();
        // Where the marked samples fall across each chart's plotted span.
        let place = |chart: Chart| {
            let area = regions.iter().find(|(key, _)| *key == chart).unwrap().1;
            let painted = |x: u16, y: u16, color| {
                let cell = &buffer[(x, y)];
                (cell.fg == color && "━▁▂▃▄▅▆▇█".contains(cell.symbol())) || cell.bg == color
            };
            let (mut first, mut last) = (u16::MAX, 0);
            let (mut marked_first, mut marked_last) = (u16::MAX, 0);
            for y in area.top() + 1..area.bottom() - 1 {
                for x in area.left() + 1..area.right() - 1 {
                    let marked = painted(x, y, UNUSUAL);
                    // Memory plots what is left in each sample's grade.
                    let plotted = painted(
                        x,
                        y,
                        if chart == Chart::Generation {
                            CYAN
                        } else {
                            GREEN
                        },
                    );
                    if marked || plotted {
                        first = first.min(x);
                        last = last.max(x);
                    }
                    if marked {
                        marked_first = marked_first.min(x);
                        marked_last = marked_last.max(x);
                    }
                }
            }
            assert!(
                marked_first <= marked_last,
                "{chart:?} has no marks at {width}x{height}"
            );
            let span = f64::from(last - first + 1);
            (
                f64::from(marked_first - first) / span,
                f64::from(marked_last + 1 - first) / span,
            )
        };
        let generation = place(Chart::Generation);
        let memory = place(Chart::Memory);
        for (a, b) in [(generation.0, memory.0), (generation.1, memory.1)] {
            assert!(
                (a - b).abs() < 0.03,
                "at {width}x{height} generation marks {generation:?}, memory {memory:?}"
            );
        }
    }
}

#[test]
fn a_stopped_sampler_is_shown_on_every_view() {
    for tab in 0..4 {
        let mut app = test_app(tab);
        populate_dashboard_fixture(&mut app);
        app.sampler_disconnected = true;
        for (width, height) in [(120, 40), (80, 24)] {
            let rendered = render_app(&app, width, height);
            assert!(
                rendered.contains("STOPPED"),
                "tab {tab} at {width}x{height}:\n{rendered}"
            );
            if tab == 0 {
                assert!(rendered.contains("Sampling stopped"));
                assert!(!rendered.contains("Healthy"));
            }
        }
    }
}

#[test]
fn a_late_sample_is_named_and_a_live_one_is_quiet() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let rendered = render_app(&app, 120, 40);
    assert!(!rendered.contains("NO SAMPLE") && !rendered.contains("STOPPED"));
    app.last_view_at = Instant::now() - Duration::from_secs(12);
    assert!(render_app(&app, 120, 40).contains("NO SAMPLE 12s"));
    app.paused = true;
    assert!(
        !render_app(&app, 120, 40).contains("NO SAMPLE"),
        "a paused sampler is not silent"
    );
}

#[test]
fn the_overview_headline_names_a_slowdown_while_paging_is_active() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.current.impact = "PAGING ACTIVE".into();
    app.collector.current.impact_tone = Tone::Yellow;
    app.collector.current.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Paging,
        summary: "gen ↓50.0% (50.0→25.0 tok/s) · paging 6.0 MiB/s".into(),
        lead: "paging 6.0 MiB/s (usual 0.5 MiB/s)".into(),
        ..CorrelationInsight::default()
    };
    let rendered = render_app(&app, 80, 24);
    assert!(rendered.contains("Generation slowed"), "{rendered}");
}

#[test]
fn offline_startup_shows_host_charts_and_setup_until_connected() {
    let (mut app, views) = test_app_with_sender(0);
    let mut view = app.collector.clone();
    view.current.rate_ready = true;
    view.current.impact = "IDLE".into();
    view.current.pressure = "GREEN".into();
    views.send(view.clone()).unwrap();
    app.tick();
    for (w, h) in [(72, 24), (90, 26), (166, 42)] {
        let screen = render_app(&app, w, h);
        for label in [
            "Host monitoring only",
            "d diagnostics",
            "5 settings",
            "memory",
            if h >= 30 { "swap activity" } else { "paging" },
            "GPU load",
            "b limits",
        ] {
            assert!(screen.contains(label), "{label}: {screen}");
        }
        for empty in [
            "Healthy · no bottleneck",
            "No cache samples",
            "No requests yet",
            "No rate samples",
            "prompt load",
        ] {
            assert!(!screen.contains(empty), "{empty}: {screen}");
        }
    }
    assert!(app.panels().is_default());
    app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
    assert!(render_app(&app, 80, 24).contains("Start a runtime"));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    view.current.llm_provider = "Ollama".into();
    view.current.llm_status = "idle".into();
    views.send(view).unwrap();
    app.tick();
    let screen = render_app(&app, 90, 26);
    assert!(
        screen.contains("generation") && screen.contains("b limits"),
        "{screen}"
    );
    assert!(!screen.contains("Host monitoring only"));
    app.collector.runtime_seen = true;
    app.collector.current.llm_provider = "none".into();
    let screen = render_app(&app, 90, 26);
    assert!(
        screen.contains("generation") && screen.contains("Host monitoring only"),
        "{screen}"
    );
}

#[test]
fn with_no_runtime_the_header_says_so_once() {
    let mut app = test_app(0);
    app.collector.current.llm_provider = "none".into();
    app.collector.current.llm_model = "not detected".into();
    let rendered = render_app(&app, 120, 40);
    assert!(rendered.contains("No LLM runtime detected"), "{rendered}");
    assert!(!rendered.contains("none · not detected"));
}

#[test]
fn a_terminal_too_small_for_the_dashboard_still_shows_the_verdict() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    for (width, height) in [(80, 23), (60, 15)] {
        let rendered = render_app(&app, width, height);
        assert!(
            rendered.contains("Healthy · no bottleneck"),
            "{width}x{height}:\n{rendered}"
        );
        assert!(rendered.contains("72"), "the notice says the size needed");
    }
    // Keys whose effect cannot be seen do nothing while the notice shows.
    let history = app.collector.load_history.len();
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(app.tab, 0);
    assert_eq!(app.collector.load_history.len(), history);
    app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
    assert!(app.quit);
}

#[test]
fn the_oldest_journal_event_is_reachable_with_wrapped_rows() {
    let mut app = test_app(2);
    for index in 0..60 {
        app.collector.signals.push_back(crate::domain::SignalEvent {
            time: format!("12:{:02}:00", index % 60),
            recorded_at: SystemTime::now(),
            kind: crate::domain::EventKind::from_state("SLOWDOWN"),
            state: "SLOWDOWN".into(),
            summary: format!(
                "event {index:02} · gen ↓50% (50.0→25.0 tok/s) · paging 6.0 MiB/s → The model no longer fits in RAM; reduce context or load a smaller quant"
            ),
            tone: Tone::Unusual,
            preview: true,
            conversation: None,
            request: None,
        });
    }
    render_app(&app, 80, 24);
    app.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    let rendered = render_app(&app, 80, 24);
    assert!(rendered.contains("event 00"), "{rendered}");
    // Up moves at once after scrolling past the end.
    for _ in 0..50 {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    let before = app.journal_scroll;
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.journal_scroll, before - 1);
}

#[test]
fn a_short_compression_panel_keeps_a_trickle_small() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let draw = |app: &App| {
        render_view(75, 4, |frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "compression",
                &app.collector.compression_history,
                ChartMetric::Compression,
            )
        })
    };
    // 16 KiB/s against a warning rate of tens of MiB/s: a baseline, not bars.
    app.collector.compression_history.clear();
    for _ in 0..60 {
        push_history_with_tone(
            &mut app.collector.compression_history,
            Some(16_000),
            Tone::Green,
            120,
        );
    }
    let trickle = draw(&app);
    assert!(
        !trickle.contains('▇') && !trickle.contains('█'),
        "{trickle}"
    );
    assert!(trickle.contains('▂'), "the trickle still shows: {trickle}");
    // A trickle that comes and goes stays one line on the baseline: zero is
    // the thinnest sliver there, not a dash through the middle of the row.
    app.collector.compression_history.clear();
    for index in 0..60 {
        push_history_with_tone(
            &mut app.collector.compression_history,
            Some(if index % 2 == 0 { 16_000 } else { 0 }),
            Tone::Green,
            120,
        );
    }
    let flicker = draw(&app);
    assert!(flicker.contains("▂▁▂▁▂▁"), "{flicker}");
    assert!(
        !flicker.lines().nth(2).unwrap_or_default().contains('─'),
        "{flicker}"
    );
}

#[test]
fn what_the_acceptance_run_found_stays_fixed() {
    // The KV bar's two shares add up to the title's rate as printed: 88.6%
    // and 1.5% under "KV hit 90%" read 88 and 2, not 89 and 2.
    let tiers = |memory, disk| crate::cache_impact::Tiers {
        prompt: 10_000,
        memory,
        disk,
    };
    let row = crate::cache_impact::tiers_label;
    assert!(
        row(tiers(8_860, 150)).contains("RAM 88% · SSD 2%"),
        "{}",
        row(tiers(8_860, 150))
    );
    assert!(
        row(tiers(8_960, 50)).contains("RAM 90% · SSD <1%"),
        "{}",
        row(tiers(8_960, 50))
    );

    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    // An expanded memory chart's title carries no share "resident" over a
    // panel that gives RAM by kind, and no doubled space.
    app.charts.expanded = true;
    let load = app.collector.load_history.clone();
    let screen = render_view(120, 20, |frame| {
        app.render_indicator_chart(frame, frame.area(), "memory", &load, ChartMetric::Memory)
    });
    let title = screen.lines().next().unwrap_or_default();
    assert!(title.contains(" memory · "), "{title}");
    assert!(!title.contains("avg") && !title.contains("peak"), "{title}");
    app.charts.expanded = false;

    // A narrow KV panel keeps its name and its reading.
    for _ in 0..30 {
        push_history_with_tone(&mut app.collector.disk_history, Some(0), Tone::Green, 60);
    }
    let (name, history, metric) = app.cache_panel();
    assert_eq!(name, "KV cache");
    let history = history.clone();
    let narrow = render_view(26, 8, |frame| {
        app.render_indicator_chart(frame, frame.area(), name, &history, metric)
    });
    let title = narrow.lines().next().unwrap_or_default();
    assert!(title.starts_with("╭ KV cache "), "{title}");

    // The file I/O footer is a whole wording that fits, never a cut word.
    {
        let sample = &mut app.collector.current;
        sample.rate_ready = true;
        sample.paging_unavailable = false;
        sample.swap_in = 0;
        sample.swap_out = 0;
        sample.page_in = 4096;
    }
    let swap = app.collector.swap_history.clone();
    let footer = |width| {
        render_view(width, 8, |frame| {
            app.render_indicator_chart(frame, frame.area(), "file I/O", &swap, ChartMetric::FileIo)
        })
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned()
    };
    assert_eq!(
        footer(26).trim_matches(|c| matches!(c, '╰' | '╯' | '─' | ' ')),
        "memory not tight",
        "{}",
        footer(26)
    );
    assert!(
        footer(60).contains("reading files · memory not tight"),
        "{}",
        footer(60)
    );
    assert_eq!(crate::ui::whole_fields("a · bb · ccc", 6), "a · bb");
    assert_eq!(crate::ui::whole_fields("abcdef", 3), "abcdef");

    // A window with nothing plotted carries no unit on its edge.
    let mut history = VecDeque::from([ChartPoint::new(Some(400), Tone::Green)]);
    history.extend(std::iter::repeat_n(ChartPoint::new(None, Tone::Muted), 200));
    let screen = render_view(40, 6, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "generation",
            &history,
            ChartMetric::Generation,
        )
    });
    assert!(screen.contains("No samples in this window"), "{screen}");
    assert!(
        !screen.lines().last().unwrap_or_default().contains("tok/s"),
        "{screen}"
    );
    // A panel narrower than that sentence says it shorter, never cut.
    let screen = render_view(26, 6, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "prefill",
            &history,
            ChartMetric::Prefill,
        )
    });
    assert!(
        screen.contains("No samples in window") && !screen.contains("windo│"),
        "{screen}"
    );
}

/// A sample as the live app had it, from one `event=sample` line of the
/// diagnostic log: the sample, how many requests wrote, and how many were
/// in the prompt phase.
pub(super) fn log_sample(line: &str) -> (Sample, usize, u64) {
    use std::collections::HashMap;
    let f: HashMap<&str, &str> = line
        .split_whitespace()
        .filter_map(|kv| kv.split_once('='))
        .collect();
    let num = |k: &str| f.get(k).and_then(|v| v.parse::<f64>().ok());
    let int = |k: &str| f.get(k).and_then(|v| v.parse::<u64>().ok());
    let ts = int("ts_ms").unwrap_or(0);
    let at = std::time::UNIX_EPOCH + Duration::from_millis(ts);
    let writers: Vec<String> = match f.get("writers") {
        Some(&"-") | None => Vec::new(),
        // The log writes a comma as `?`.
        Some(list) => list.split([',', '?']).map(str::to_owned).collect(),
    };
    let context = int("context").unwrap_or(0);
    let mut sample = Sample {
        llm_status: f.get("status").unwrap_or(&"").to_string(),
        llm_provider: f.get("provider").unwrap_or(&"").to_string(),
        llm_model: f.get("model").unwrap_or(&"").to_string(),
        llm_generation_tps_live: f.get("gen_live") == Some(&"true"),
        llm_generation_tps: num("gen_tps"),
        llm_prefill_tps_live: f.get("prefill_live") == Some(&"true"),
        llm_prefill_tps: num("prefill_tps"),
        llm_active_requests: int("active"),
        llm_waiting_requests: int("waiting"),
        gpu_util: int("gpu").map(|v| v as u8),
        availability: int("vm_availability").map(|v| v as u8),
        swap_in: int("paging_in").unwrap_or(0),
        swap_out: int("paging_out").unwrap_or(0),
        compress: int("compress").unwrap_or(0),
        decompress: int("decompress").unwrap_or(0),
        pressure: f.get("pressure").unwrap_or(&"GREEN").to_string(),
        llm_observed_at: Some(at),
        llm_requests: writers
            .iter()
            .map(|id| RequestUsage {
                provider: "oMLX".into(),
                model: String::new(),
                id: id.clone(),
                prompt: context,
                cached: None,
                output: Some(0),
                output_tps: None,
                completed: false,
                queued: false,
                prefilled: None,
                ttft_ms: None,
                idle_for: None,
                observed_at: Some(at),
                tools: None,
                ..RequestUsage::default()
            })
            .collect(),
        ..Sample::default()
    };
    // The requests in the server that are not writing are in the prompt
    // phase: the log counts them (`active`) without listing them.
    let in_prompt = int("active")
        .unwrap_or(0)
        .saturating_sub(writers.len() as u64);
    for index in 0..in_prompt {
        sample.llm_requests.push(RequestUsage {
            provider: "oMLX".into(),
            id: format!("prompt-{index}"),
            prefilled: Some(0),
            observed_at: Some(at),
            ..RequestUsage::default()
        });
    }
    // The runtime's disk work, as the live app reads it.
    sample.disk.read = int("disk_read");
    sample.disk.write = int("disk_write");
    sample.disk.loads = int("ssd_loads").unwrap_or(0);
    sample.disk.saves = int("ssd_saves").unwrap_or(0);
    let count = writers.len();
    (sample, count, in_prompt)
}

/// The launch demo's take on 2026-12-07, as the live 3.6.2-rc.1 logged it:
/// two sessions answering, a 30k prompt read beside them for 39 s, its
/// answer written alone, then an idle engine whose decode counters still
/// held that answer's last tokens. The drop while the prompt was read is
/// the prompt sharing the GPU: calm, never a red "GPU is waiting on the
/// runtime" from the GPU readings taken once nothing ran.
#[test]
fn the_demo_takes_slowdown_is_the_prompt_beside_the_answers_not_an_idle_gpu() {
    let text = include_str!("fixtures/splash_demo_take_2026-12-07.samples");
    // The live run judged against the usual speed earlier runs kept (124
    // tok/s for one answer beside a prompt, per verify pass), which the log
    // cannot carry. Thirty seconds of that usual work, made from the take's
    // own one-answer line, answers one after another, stand in for it.
    let template = text
        .lines()
        .find(|line| line.starts_with("ts_ms=1796627142380 "))
        .unwrap();
    let usual: Vec<String> = (0..30u64)
        .map(|second| {
            let ts = 1_796_627_110_000 + second * 1_000;
            template
                .replace("ts_ms=1796627142380", &format!("ts_ms={ts}"))
                .replace("gen_tps=32.884", "gen_tps=124.000")
                .replace("writers=1629", &format!("writers=u{}", second / 8))
        })
        .collect();
    // The drop, the answer written alone and the idle engine after it.
    let take = text.lines().filter(|line| {
        line.split_whitespace()
            .next()
            .and_then(|field| field.strip_prefix("ts_ms="))
            .and_then(|ts| ts.parse::<u64>().ok())
            .is_some_and(|ts| ts >= 1_796_627_142_000)
    });
    let mut engine = crate::analysis::CorrelationEngine::default();
    let mut previous: Option<Sample> = None;
    let mut drops = Vec::new();
    let mut idle_seen = false;
    for line in usual.iter().map(String::as_str).chain(take) {
        let (mut sample, _, _) = log_sample(line);
        crate::collector::steady_gpu_reading(&mut sample, previous.as_ref());
        let insight = engine.observe(&sample, defaults());
        idle_seen |= sample.llm_active_requests == Some(0);
        if insight.is_material_drop() {
            // Once the engine has been idle, the next request is new work.
            assert!(!idle_seen, "{line}\n{}", insight.summary);
            drops.push(insight);
        }
        previous = Some(sample);
    }
    assert!(drops.len() >= 5, "the drop is found: {}", drops.len());
    for insight in &drops {
        // The prompt read beside the answers, said calmly: never the GPU.
        assert_eq!(
            insight.cause,
            CorrelationCause::ConcurrentPrefill,
            "{}",
            insight.summary
        );
        assert!(insight.is_sharing(), "{}", insight.summary);
        assert!(!insight.summary.contains("GPU"), "{}", insight.summary);
    }
}

/// Replays a server's `event=sample` log through the correlation engine:
/// MLXTOP_REPLAY_LOG=path cargo test replay_server_log -- --ignored --nocapture
#[test]
#[ignore]
fn replay_server_log() {
    use std::collections::HashMap;
    let Ok(path) = std::env::var("MLXTOP_REPLAY_LOG") else {
        return;
    };
    let text = std::fs::read_to_string(path).unwrap();
    let mut engine = crate::analysis::CorrelationEngine::default();
    let (mut generating, mut slow, mut episodes, mut in_drop) = (0, 0, 0, false);
    let mut causes: HashMap<String, usize> = HashMap::new();
    let mut leads: HashMap<String, usize> = HashMap::new();
    let mut gpu_zero_generating = 0;
    let mut previous: Option<Sample> = None;
    // Each slowdown by its reason and whether a request was in the prompt
    // phase beside the answers when it began (and how many wrote).
    let mut began: HashMap<(String, bool, bool), usize> = HashMap::new();
    for line in text.lines() {
        let (mut sample, writers, in_prompt) = log_sample(line);
        let ts = sample
            .llm_observed_at
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        if sample.llm_generation_tps_live && sample.llm_generation_tps.is_some_and(|t| t > 0.0) {
            generating += 1;
            if sample.gpu_util == Some(0) {
                gpu_zero_generating += 1;
            }
        }
        // As the collector concludes a sample: unless told not to.
        if std::env::var_os("MLXTOP_REPLAY_RAW_GPU").is_none() {
            crate::collector::steady_gpu_reading(&mut sample, previous.as_ref());
        }
        let insight = engine.observe(&sample, defaults());
        previous = Some(sample.clone());
        let dropping = insight.is_material_drop();
        if dropping {
            slow += 1;
            *causes.entry(insight.cause.label().to_string()).or_default() += 1;
            *leads
                .entry(insight.lead.split(" (").next().unwrap_or("").to_string())
                .or_default() += 1;
        }
        if dropping && !in_drop {
            episodes += 1;
            // MLXTOP_REPLAY_EPISODES=1 lists each slowdown as it begins.
            if std::env::var_os("MLXTOP_REPLAY_EPISODES").is_some() {
                println!(
                    "  ts {ts} · {} writing, {in_prompt} in prompt · {}",
                    writers, insight.summary
                );
            }
            *began
                .entry((
                    insight.cause.label().to_string(),
                    in_prompt > 0,
                    writers > 1,
                ))
                .or_default() += 1;
        }
        in_drop = dropping;
    }
    let mut began: Vec<_> = began.into_iter().collect();
    began.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    println!("slowdowns by (reason, a prompt beside the answers, several writing):");
    for ((cause, prompt, several), count) in &began {
        println!("  {count:>4}  {cause} · prompt beside: {prompt} · several writing: {several}");
    }
    println!("samples {} · generating {generating} · in a slowdown {slow} ({:.1}%) · episodes {episodes}", text.lines().count(), 100.0 * slow as f64 / generating.max(1) as f64);
    println!("generating with GPU 0%: {gpu_zero_generating}");
    let mut causes: Vec<_> = causes.into_iter().collect();
    causes.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    println!("causes: {causes:?}");
    let mut leads: Vec<_> = leads.into_iter().collect();
    leads.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    println!("leads: {:?}", &leads[..leads.len().min(12)]);
}

/// Relative luminance of an sRGB colour, for contrast ratios.
fn luminance(color: Color) -> Option<f64> {
    let Color::Rgb(r, g, b) = color else {
        return None;
    };
    let linear = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    Some(0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b))
}

#[test]
fn every_theme_keeps_text_readable_on_its_panels() {
    use crate::theme::Theme;
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let mut dark_faint = None;
    for theme in Theme::CHOICES[1..]
        .iter()
        .map(|name| Theme::parse(name).unwrap())
    {
        app.theme = theme;
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(180, 50)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let (mut text, mut faint) = (0, Vec::new());
        for cell in buffer.content() {
            let symbol = cell.symbol();
            // Text only: block glyphs are bars, not words.
            if !symbol.chars().any(char::is_alphanumeric) {
                continue;
            }
            if theme == Theme::Terminal {
                // The terminal's own colours: never a fixed background, and
                // text in its own colour unless it is a grade, so it reads
                // on a blue or a white terminal as well as a black one.
                assert!(
                    !matches!(cell.bg, Color::Rgb(..)),
                    "{theme:?} {:?}",
                    cell.bg
                );
                assert!(
                    matches!(
                        cell.fg,
                        Color::Reset
                            | Color::Green
                            | Color::Yellow
                            | Color::Red
                            | Color::LightMagenta
                            | Color::Black
                    ),
                    "text {symbol:?} in {:?}",
                    cell.fg
                );
                continue;
            }
            let (Some(fg), Some(bg)) = (luminance(cell.fg), luminance(cell.bg)) else {
                continue;
            };
            text += 1;
            let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
            if ratio < 3.0 {
                faint.push((symbol.to_owned(), cell.fg, cell.bg, ratio));
            }
        }
        // Dark's only faint text is its axis labels, dim by design: no theme
        // adds more, and the contrast theme has none at all.
        let examples = &faint[..faint.len().min(4)];
        match theme {
            Theme::Terminal => {}
            Theme::Dark => dark_faint = Some(faint.len()),
            Theme::Contrast => assert!(faint.is_empty(), "{theme:?}: {examples:?}"),
            _ => assert!(
                Some(faint.len()) <= dark_faint && text > 500,
                "{theme:?}: {} of {text} under 3:1, {examples:?}",
                faint.len()
            ),
        }
    }
}

#[test]
fn themes_recolour_the_palette_and_dark_leaves_it_alone() {
    use crate::theme::{Theme, GREEN, PANEL, RED};
    assert_eq!(Theme::Dark.color(GREEN, false), GREEN);
    assert_ne!(Theme::Light.color(PANEL, true), PANEL);
    assert_eq!(Theme::Terminal.color(PANEL, true), Color::Reset);
    assert_eq!(Theme::Terminal.color(RED, false), Color::Red);
    // A colour mixed at run time still gets a light-theme lightness.
    let mixed = Theme::Light.color(Color::Rgb(40, 50, 70), true);
    assert!(luminance(mixed).unwrap() > 0.5, "{mixed:?}");
    assert_eq!(Theme::parse("High-Contrast"), Some(Theme::Contrast));
    assert_eq!(Theme::parse("sepia"), None);
}

#[test]
fn paging_is_one_panel_whose_title_says_what_memory_is_doing_now_and_compression_its_own() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.current.pressure = "GREEN".into();
    let fill = |history: &mut VecDeque<ChartPoint>, value, tone| {
        history.clear();
        for _ in 0..40 {
            crate::history::push_split_history(
                history,
                Some(value),
                tone,
                crate::domain::Split {
                    lower: value,
                    lower_tone: tone,
                    upper_tone: tone,
                    table: 0,
                },
                300,
            );
        }
    };
    let region = |app: &App, chart| {
        app.charts
            .regions
            .borrow()
            .iter()
            .find(|(id, _)| *id == chart)
            .unwrap()
            .1
    };
    // Where a lane's name is: its first row inside the paging panel.
    let lane = |screen: &str, paging: Rect, name: &str| {
        screen
            .lines()
            .enumerate()
            .skip(usize::from(paging.y + 1))
            .take(usize::from(paging.height.saturating_sub(1)))
            .find_map(|(y, line)| {
                let slice: String = line
                    .chars()
                    .skip(usize::from(paging.x))
                    .take(usize::from(paging.width))
                    .collect();
                slice
                    .trim_start_matches('│')
                    .trim_start()
                    .starts_with(name)
                    .then_some(y)
            })
            .unwrap_or_else(|| panic!("no {name} lane\n{screen}"))
    };
    // No swapping, and file reads while memory is not tight (blue): the
    // title says memory is not tight, file reads get no lane, and quiet
    // swap keeps two rows with what it holds on its baseline.
    fill(&mut app.collector.swap_history, 0, Tone::Green);
    fill(&mut app.collector.file_history, 400 * 1024, Tone::Blue);
    // A trickle of compression: the lane is busy, nothing is heavy.
    fill(&mut app.collector.compression_history, 4 * MIB, Tone::Green);
    let screen = render_app(&app, 180, 54);
    let paging = region(&app, Chart::Paging);
    assert!(screen.contains("memory not tight"), "{screen}");
    assert!(!screen.contains("file I/O"), "{screen}");
    assert!(!screen.contains(" file paging"), "{screen}");
    // Compression is a chart of its own under paging, not a lane in it.
    let compression = region(&app, Chart::Compression);
    assert_eq!(compression.y, paging.bottom(), "{screen}");
    assert!(screen.contains(" compression "), "{screen}");
    assert!(screen.contains("1.1 GiB in swap"), "{screen}");
    assert!(screen.contains("Idle · 0 B/s"), "{screen}");
    assert!(!screen.contains("│held "), "{screen}");
    assert!(paging.height > 6, "{screen}");
    fill(&mut app.collector.swap_history, 2 * MIB, Tone::Yellow);
    let screen = render_app(&app, 180, 54);
    assert!(screen.contains("swapping 2.0 MiB/s"), "{screen}");
    assert!(screen.contains("1.1 GiB in swap"), "{screen}");
    fill(&mut app.collector.swap_history, 0, Tone::Green);
    // File paging that counts, with no swapping: the title says so, with
    // its rate, and a lane of its own opens below swap, so a red HEAVY
    // PAGING always has its samples on the chart.
    fill(&mut app.collector.file_history, 8 * MIB, Tone::Yellow);
    let screen = render_app(&app, 180, 54);
    assert!(screen.contains("file paging 8.0 MiB/s"), "{screen}");
    assert_eq!(
        lane(&screen, paging, "file paging") - lane(&screen, paging, "swap"),
        2,
        "quiet swap keeps two rows\n{screen}"
    );
    // Swapping too: the title names the worst, with its rate, and swap's
    // lane opens.
    fill(&mut app.collector.swap_history, 2 * MIB, Tone::Yellow);
    let screen = render_app(&app, 180, 54);
    assert!(screen.contains("swapping 2.0 MiB/s"), "{screen}");
    assert!(
        lane(&screen, paging, "file paging") - lane(&screen, paging, "swap") > 2,
        "{screen}"
    );
    // Under the OS's own warning the title leads with the level.
    app.collector.current.pressure = "YELLOW".into();
    let screen = render_app(&app, 180, 54);
    assert!(
        screen.contains("pressure watch · swapping 2.0 MiB/s"),
        "{screen}"
    );
    // A trickle of swap is not memory running short: with pressure normal
    // the title has nothing to say of it; under pressure it is named,
    // since the pressure is why, and never as "memory is short".
    fill(&mut app.collector.swap_history, 600 * 1024, Tone::Green);
    fill(&mut app.collector.file_history, 0, Tone::Blue);
    let screen = render_app(&app, 180, 54);
    assert!(
        screen.contains("pressure watch · swapping 600.0 KiB/s"),
        "{screen}"
    );
    assert!(!screen.contains("memory is short"), "{screen}");
    app.collector.current.pressure = "RED".into();
    let screen = render_app(&app, 180, 54);
    assert!(
        screen.contains("pressure critical · swapping 600.0 KiB/s"),
        "{screen}"
    );
    app.collector.current.pressure = "GREEN".into();
    let screen = render_app(&app, 180, 54);
    assert!(screen.contains("memory not tight"), "{screen}");
    // What the lanes drew more than ten seconds ago is their history, not
    // the title's: an old swap storm leaves `memory not tight`.
    fill(&mut app.collector.swap_history, 20 * MIB, Tone::Red);
    for point in app.collector.swap_history.iter_mut() {
        point.observed_at -= Duration::from_secs(60);
    }
    crate::history::push_history_with_tone(
        &mut app.collector.swap_history,
        Some(0),
        Tone::Green,
        300,
    );
    let screen = render_app(&app, 180, 54);
    assert!(screen.contains("memory not tight"), "{screen}");
}

#[test]
fn a_prefill_without_a_tokenized_length_keeps_the_request_visible_without_a_false_delta() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let mut pending = app
        .collector
        .request_history
        .entries
        .back()
        .unwrap()
        .usage
        .clone();
    pending.id = "new-prompt".into();
    pending.prompt = 0;
    pending.prefilled = Some(0);
    pending.completed = false;
    pending.queued = false;
    pending.cached = None;
    pending.output = None;
    app.collector.current.llm_requests = vec![pending.clone()];
    app.collector.request_history.observe(&[pending]);
    let rendered = render_app(&app, 160, 48);
    assert!(
        rendered.contains("Awaiting prompt size · live"),
        "{rendered}"
    );
    assert!(!rendered.contains("−100.0%") && !rendered.contains("0 tokens · LIVE"));
}

#[test]
fn overview_shows_the_observed_prompt_wait() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.request_history = Default::default();
    let mut sample = app.collector.current.clone();
    sample.llm_status = "prefilling".into();
    sample.llm_active_requests = Some(1);
    sample.llm_waiting_requests = Some(0);
    sample.llm_generation_tps_live = false;
    let mut request = sample
        .llm_requests
        .first()
        .cloned()
        .unwrap_or_else(|| RequestUsage {
            provider: sample.llm_provider.clone(),
            model: sample.llm_model.clone(),
            ..RequestUsage::default()
        });
    request.id = "watched".into();
    request.prompt = 40_781;
    request.prefilled = Some(40_192);
    request.completed = false;
    request.queued = false;
    request.output = None;
    let poll = |sample: &Sample, request: &RequestUsage, second| {
        let mut sample = sample.clone();
        let mut request = request.clone();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(second);
        request.observed_at = Some(at);
        sample.llm_observed_at = Some(at);
        sample.llm_requests = vec![request];
        sample
    };
    let start = poll(&sample, &request, 100);
    let mut later = poll(&sample, &request, 107);
    later.llm_prefill_tps = Some(377.3);
    later.llm_prefill_tps_live = true;
    later.correlation.phase = domain::Phase::Prefill;
    later.correlation.usual_speed = Some((422.1, 300.0));
    let history = &mut app.collector.request_history;
    history.observe_sample(None, &start);
    history.observe_sample(Some(&start), &later);
    history.observe_sample(Some(&later), &later);
    let stale = Sample {
        llm_status: "stale".into(),
        ..poll(&sample, &request, 109)
    };
    history.observe_sample(Some(&later), &stale);
    let old = poll(&sample, &request, 106);
    history.observe_sample(Some(&later), &old);
    assert_eq!(history.timing(&request).unwrap().prefill, 7.0);
    let mut stale_completion = stale.clone();
    stale_completion.llm_requests[0].completed = true;
    let mut interrupted = history.clone();
    interrupted.observe_sample(Some(&later), &stale_completion);
    assert_eq!(interrupted.timing(&request).unwrap().prefill, 7.0);

    app.collector.current = later.clone();
    for (w, h) in [(80, 24), (100, 28), (170, 42)] {
        let screen = render_app(&app, w, h);
        assert!(screen.contains("Reading prompt · ≥7s observed"), "{screen}");
        assert!(
            screen.contains("589 prompt tokens left · Prefill 377.3 tok/s"),
            "{screen}"
        );
    }

    let mut writer = request.clone();
    writer.id = "writer".into();
    writer.prefilled = None;
    writer.output = Some(20);
    app.collector.current.llm_generation_tps_live = true;
    app.collector.current.llm_requests.push(writer);
    let mixed = render_app(&app, 100, 28);
    assert!(
        mixed.contains("Reading prompt + generating · ≥7s observed"),
        "{mixed}"
    );
    assert!(!mixed.contains("Healthy · no bottleneck"), "{mixed}");
}

/// A closed paging panel says what the window it would chart held, not the
/// last poll: file reads that come and go every second do not flip its
/// words, and how they came and went is the small history beside them.
#[test]
fn a_closed_paging_panel_keeps_its_words_while_traffic_comes_and_goes() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let sample = &mut app.collector.current;
    sample.rate_ready = true;
    sample.paging_unavailable = false;
    sample.pressure = "GREEN".into();
    sample.availability = Some(40);
    let row = |app: &App, history: &VecDeque<ChartPoint>| {
        let screen = render_view(60, 3, |frame| {
            app.render_indicator_chart(
                frame,
                frame.area(),
                "file I/O",
                history,
                ChartMetric::FileIo,
            )
        });
        screen.lines().nth(1).unwrap_or_default().to_owned()
    };
    let mut history: VecDeque<ChartPoint> = (0..20)
        .map(|i| ChartPoint::new(Some(if i % 2 == 0 { 0 } else { 300 * 1024 }), Tone::Cyan))
        .collect();
    for _ in 0..2 {
        // The last poll read nothing, then something: the words stay.
        let words = row(&app, &history);
        assert!(words.contains("file paging · memory not tight"), "{words}");
        let last = history.back().unwrap().value;
        history.push_back(ChartPoint::new(
            Some(if last == Some(0) { 300 * 1024 } else { 0 }),
            Tone::Cyan,
        ));
    }
    let quiet: VecDeque<ChartPoint> = (0..20)
        .map(|_| ChartPoint::new(Some(0), Tone::Cyan))
        .collect();
    assert!(row(&app, &quiet).contains("no file paging"));
}

/// An app whose Apple GPU reports `busy`% at `mw` and `mhz` for a few
/// samples, its power red where `SocReading::held_clock` says so.
fn apple_gpu_app(busy: u8, mw: u64, mhz: Option<u32>) -> App {
    use crate::ioreport::{Activity, SocReading};
    let mut app = test_app(0);
    let soc = SocReading {
        gpu_mw: Some(mw),
        gpu: Some(Activity {
            busy,
            mhz,
            max_mhz: Some(1_578),
        }),
        ..SocReading::default()
    };
    app.collector.current.gpu_util = Some(busy);
    app.collector.current.soc = Some(soc);
    let held = soc.held_clock().is_some();
    app.collector.gpu_history = (0..8)
        .map(|_| ChartPoint::new(Some(u64::from(busy)), Tone::Blue))
        .collect();
    app.collector.gpu_power_history = (0..8)
        .map(|_| ChartPoint::new(Some(mw), if held { Tone::Red } else { Tone::Blue }))
        .collect();
    app
}

/// The GPU chart alone, drawn on a `width` × 12 terminal.
fn gpu_chart(app: &App, width: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, 12)).unwrap();
    terminal
        .draw(|frame| app.draw_gpu_chart(frame, frame.area()))
        .unwrap();
    terminal.backend().buffer().clone()
}

fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
    let width = usize::from(buffer.area.width);
    buffer
        .content
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>() + "\n")
        .collect()
}

/// The GPU column drawn alone on a `width` × `height` terminal.
fn gpu_column(app: &App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| app.draw_gpu_chart(frame, frame.area()))
        .unwrap();
    terminal.backend().buffer().clone()
}

#[test]
fn the_gpu_column_stacks_its_load_over_what_it_draws() {
    let app = apple_gpu_app(100, 44_000, Some(1_577));
    let buffer = gpu_chart(&app, 60);
    let text = buffer_text(&buffer);
    // Two standard charts: the load on 0–100%, and the power on its own
    // watts axis (0–50 W for 44 W), its reading in the title.
    assert!(text.contains(" GPU "), "{text}");
    assert!(text.contains(" GPU power"), "{text}");
    assert!(text.contains("100%"), "{text}");
    assert!(text.contains("44 W"), "{text}");
    assert!(text.contains("50 W"), "{text}");
    // No dots, no key, no clock: the power is a chart of its own.
    assert!(!text.contains('•') && !text.contains("busy ·"), "{text}");
    assert!(!text.contains("clock"), "{text}");
    assert!((1..6).all(|y| (1..58).all(|x| buffer[(x, y)].bg != RED)));
    // The load keeps its grade: a saturated GPU is red on its own chart.
    assert_eq!(ChartMetric::Gpu.tone(100, defaults()), Tone::Red);
    // The header gives no watts.
    let rendered = render_app(&app, 180, 50);
    let top: String = rendered.lines().take(3).collect();
    assert!(!top.contains("44 W"), "{top}");
    // A column too short for two charts keeps the load chart alone.
    let short = buffer_text(&gpu_column(&app, 60, 7));
    assert!(
        short.contains(" GPU ") && !short.contains("GPU power"),
        "{short}"
    );
}

#[test]
fn a_busy_gpu_below_its_top_clock_is_held_back_in_red() {
    let app = apple_gpu_app(97, 30_000, Some(1_204));
    let buffer = gpu_chart(&app, 70);
    let text = buffer_text(&buffer);
    assert!(text.contains("clock held 1204/1578 MHz"), "{text}");
    assert!(
        buffer
            .content
            .iter()
            .any(|cell| cell.symbol() == "c" && cell.fg == RED),
        "the held clock in red\n{text}"
    );
    assert!(
        buffer
            .content
            .chunks(70)
            .skip(7)
            .take(4)
            .flatten()
            .any(|cell| cell.fg == RED
                && matches!(cell.symbol().chars().next(), Some('\u{2801}'..='\u{28ff}'))),
        "the power trace turns red where the clock was held\n{text}"
    );
    // A light load at a low clock is the GPU saving power, not held back.
    let light = apple_gpu_app(40, 3_000, Some(700));
    let text = buffer_text(&gpu_chart(&light, 70));
    assert!(!text.contains("clock held"), "{text}");
    assert!(text.contains("5 W"), "{text}");
    // At its top clock a busy GPU is not held.
    let top = apple_gpu_app(97, 30_000, Some(1_577));
    assert!(!buffer_text(&gpu_chart(&top, 70)).contains("clock held"));
}

#[test]
fn without_a_power_reading_the_gpu_column_is_one_chart() {
    let app = test_app(0);
    let rendered = render_app(&app, 180, 50);
    assert!(rendered.contains(" GPU "), "{rendered}");
    assert!(!rendered.contains("GPU power"), "{rendered}");
    assert!(!rendered.contains("clock held"), "{rendered}");
}

#[test]
fn power_scales_round_up_to_a_plain_number_of_watts() {
    use crate::chart_scale::power_ceiling_mw;
    assert_eq!(power_ceiling_mw(80), 5_000);
    assert_eq!(power_ceiling_mw(5_000), 5_000);
    assert_eq!(power_ceiling_mw(8_500), 10_000);
    assert_eq!(power_ceiling_mw(28_500), 30_000);
    assert_eq!(power_ceiling_mw(44_000), 50_000);
    assert_eq!(power_ceiling_mw(120_000), 150_000);
    assert_eq!(power_ceiling_mw(600_000), 1_000_000);
}

#[test]
fn a_finished_requests_time_counts_the_poll_it_ended_in() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let mut sample = app.collector.current.clone();
    sample.llm_status = "generating".into();
    sample.llm_waiting_requests = Some(0);
    let request = RequestUsage {
        provider: sample.llm_provider.clone(),
        model: sample.llm_model.clone(),
        id: "answering".into(),
        prompt: 1_200,
        output: Some(241),
        ..RequestUsage::default()
    };
    let poll = |listed: bool, second| {
        let mut sample = sample.clone();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(second);
        let mut request = request.clone();
        request.observed_at = Some(at);
        sample.llm_observed_at = Some(at);
        sample.llm_active_requests = Some(u64::from(listed));
        sample.llm_requests = if listed { vec![request] } else { Vec::new() };
        sample
    };
    let mut history = crate::request_history::History::default();
    let polls = [
        poll(true, 100),
        poll(true, 101),
        poll(true, 102),
        poll(false, 103),
    ];
    history.observe_sample(None, &polls[0]);
    for pair in polls.windows(2) {
        history.observe_sample(Some(&pair[0]), &pair[1]);
    }
    // Seen in three polls, a second apart, and gone by the fourth: three
    // seconds, as the queue's bar counts it, not the two between sightings.
    assert_eq!(history.timing(&request).unwrap().decode, 3.0);
    // It is not counted again while it stays gone.
    history.observe_sample(Some(&polls[3]), &poll(false, 104));
    assert_eq!(history.timing(&request).unwrap().decode, 3.0);
}

#[test]
fn the_kv_cache_and_the_runtimes_disk_are_charts_of_their_own() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    // Without the runtime's disk traffic the hit chart keeps the column.
    app.collector.disk_history.clear();
    render_app(&app, 170, 42);
    assert!(!app
        .charts
        .regions
        .borrow()
        .iter()
        .any(|(chart, _)| *chart == Chart::RuntimeDisk));
    // With it, a runtime disk chart sits under the hit chart, five rows or
    // more each at 42 rows, and the hit chart keeps no disk lanes.
    app.collector.disk_history = (0..30)
        .map(|second| {
            let mut point =
                ChartPoint::new(Some(if second % 3 == 0 { 40 * MIB } else { 0 }), Tone::Cyan);
            point.split = Some(crate::domain::Split {
                lower: point.value.unwrap_or(0),
                lower_tone: Tone::Cyan,
                upper_tone: Tone::Cyan,
                table: 0,
            });
            point
        })
        .collect();
    app.collector.current.disk.read = Some(40 * MIB);
    app.collector.current.disk.write = Some(0);
    let screen = render_app(&app, 170, 42);
    let regions = app.charts.regions.borrow().clone();
    let region = |chart| regions.iter().find(|(id, _)| *id == chart).unwrap().1;
    let (cache, disk) = (region(Chart::Cache), region(Chart::RuntimeDisk));
    assert_eq!(cache.x, disk.x, "{screen}");
    assert_eq!(cache.bottom(), disk.y, "{screen}");
    assert!(cache.height >= 5 && disk.height >= 5, "{screen}");
    assert_eq!(disk.bottom(), region(Chart::Memory).bottom(), "{screen}");
    assert!(screen.contains(" runtime disk"), "{screen}");
    assert!(screen.contains("read 40.0 MiB/s"), "{screen}");
    // A narrow disk card must not repeat the cache title directly above it.
    let compact = chart_buffer(
        &app,
        26,
        5,
        "runtime disk",
        &app.collector.disk_history,
        ChartMetric::Disk,
    );
    let title = &buffer_rows(&compact)[0];
    assert!(
        title.contains(" disk ") && title.contains("40.0 MiB/s"),
        "{title}"
    );
    assert!(!title.contains("KV cache"), "{title}");
    let cache_rows: Vec<String> = screen
        .lines()
        .skip(usize::from(cache.y))
        .take(usize::from(cache.height))
        .map(|line| {
            line.chars()
                .skip(usize::from(cache.x))
                .take(usize::from(cache.width))
                .collect()
        })
        .collect();
    assert!(
        !cache_rows
            .iter()
            .any(|row| row.contains("read") || row.contains("write")),
        "{screen}"
    );
}

#[test]
fn apple_gpu_details_keep_power_under_load_and_restore_the_table() {
    let mut app = apple_gpu_app(100, 44_000, Some(1_577));
    populate_dashboard_fixture(&mut app);
    app.collector.current.soc = apple_gpu_app(100, 44_000, Some(1_577))
        .collector
        .current
        .soc;
    let screen = render_app(&app, 170, 42);
    for label in ["GPU devices", "POWER", "44 W", "CLOCK", "1577/"] {
        assert!(screen.contains(label), "{screen}");
    }
    assert!(!screen.contains("GPU power"));
    app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    let workload = render_app(&app, 170, 42);
    assert!(
        workload.contains("GPU load") && workload.contains("Cache reuse"),
        "{workload}"
    );
    app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
    let expanded = render_app(&app, 170, 42);
    assert!(expanded.contains("GPU power"), "{expanded}");
    let [load, power] = app.charts.geometry.get().gpu.unwrap();
    assert_eq!(load.bottom(), power.y);
    assert!(load.height >= 4 && power.height >= 4);
    app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    let restored = render_app(&app, 170, 42);
    assert!(restored.contains("GPU devices") && !app.charts.expanded);
    assert_eq!(restored.lines().nth(6), screen.lines().nth(6));
}

#[test]
fn the_memory_panel_says_how_much_models_can_use_before_swapping() {
    // The owner's Mac Studio: 36 GiB, the GPU at 25.8 of a 32.0 GiB limit,
    // other wired 1.6, app 2.6, compressed 2.2, file cache 2.3, free 1.5.
    let gib = |tenths: u64| tenths * (1 << 30) / 10;
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let sample = &mut app.collector.current;
    sample.total_memory = gib(360);
    sample.wired = gib(258) + gib(16);
    sample.gpu_in_use = Some(gib(258));
    sample.anonymous = gib(26);
    sample.compressor = gib(22);
    sample.file_backed = gib(23);
    sample.metal.resource_limit = Some(gib(320));
    let screen = render_app(&app, 180, 42);
    if let Ok(path) = std::env::var("MLXTOP_RENDER_OUT") {
        std::fs::write(path, &screen).unwrap();
    }
    // RAM is the cap: free plus cache, said as what it means.
    assert!(
        screen.contains("3.8 GiB for models before swapping"),
        "{screen}"
    );
    // The limit would let the model grow further, at other apps' cost.
    assert!(screen.contains("GPU limit allows 6.2 GiB"), "{screen}");
    assert!(!screen.contains("GiB left"), "{screen}");
    // Without a known limit, free plus cache alone, and no second line.
    app.collector.current.metal.resource_limit = None;
    app.collector.current.mlx.recommended_working_set = None;
    let screen = render_app(&app, 180, 42);
    assert!(
        screen.contains("3.8 GiB for models before swapping"),
        "{screen}"
    );
    assert!(!screen.contains("GPU limit allows"), "{screen}");
    // The Journal, the report and the assessment use the same figure.
    app.collector.current.metal.resource_limit = Some(gib(320));
    assert!(app
        .collector
        .current
        .memory_use_label()
        .ends_with("· 3.8 GiB before swapping"));
}

/// Two agent sessions working at once, as the owner runs them, and a side
/// call: the Overview's queue panel draws a lane for each session, through
/// the collector as a live server would feed it.
#[test]
fn the_overview_queue_draws_a_lane_for_each_client_session() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.request_history = Default::default();
    app.collector.operator_history = Default::default();
    let mut base = app.collector.current.clone();
    base.llm_status = "generating".into();
    base.llm_waiting_requests = Some(0);
    let request = |id: &str, prompt: u64, prefilling: bool| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prompt,
        output: (!prefilling).then_some(120),
        prefilled: prefilling.then_some(prompt / 2),
        ..RequestUsage::default()
    };
    // Session A's turns grow from 62.5k; B's from 8.4k; t1 is a side call.
    let mut steps: Vec<Vec<RequestUsage>> = Vec::new();
    steps.extend((0..8).map(|_| vec![request("a1", 62_500, false)]));
    steps.extend((0..2).map(|_| vec![request("a1", 62_500, false), request("b1", 8_400, true)]));
    steps.extend((0..10).map(|_| vec![request("b1", 8_400, false)]));
    steps.extend((0..3).map(|_| vec![request("b1", 8_400, false), request("t1", 626, false)]));
    steps.extend((0..2).map(|_| vec![request("a2", 63_947, true), request("b1", 8_400, false)]));
    steps.extend((0..12).map(|_| vec![request("a2", 63_947, false), request("b2", 9_092, false)]));
    // B's answer is done: its client's turn, while A keeps answering.
    steps.extend((0..6).map(|_| vec![request("a2", 63_947, false)]));
    let mut collector = crate::collector::Collector::with_host(
        600,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let start = SystemTime::now() - Duration::from_secs(steps.len() as u64);
    let mut previous: Option<Sample> = None;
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
    // The fixture's machine readings, with the requests as the collector
    // saw them.
    app.collector.request_history = collector.view.request_history.clone();
    app.collector.operator_history = collector.view.operator_history.clone();
    app.collector.current = previous.unwrap();
    let screen = render_app(&app, 180, 42);
    if let Some(path) = std::env::var_os("MLXTOP_RENDER_OUT") {
        std::fs::write(path, &screen).unwrap();
    }
    // Unified requests card: live request on the left, queue sparkline, recent turns on the right.
    assert!(screen.contains("╭ requests "), "{screen}");
    assert!(screen.contains("● GEN"), "{screen}");
    assert!(screen.contains("queue"), "{screen}");
    assert!(screen.contains("vs previous"), "{screen}");
    // Standalone sessions/queue card footer names requests · queue when selected.
    app.charts.focused = Chart::Queue;
    let screen = render_app(&app, 180, 42);
    let footer = screen.lines().last().unwrap();
    assert!(footer.contains(" requests · queue "), "{footer}");
    assert!(screen.contains("queue"), "{screen}");
}

/// The owner's server on 2026-12-05, through the collector: their agent
/// session A, two small sessions B and C, a side call, then one test prompt
/// at the model's whole context (261.9k tokens), after which A went on. In
/// rc.20 the test prompt was filed under A, so A read `261.9k` and its own
/// next requests were filed under B.
#[test]
fn a_one_off_prompt_at_full_context_does_not_take_over_a_session() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.request_history = Default::default();
    app.collector.operator_history = Default::default();
    let mut base = app.collector.current.clone();
    base.llm_status = "generating".into();
    base.llm_waiting_requests = Some(0);
    let answering = |id: &str, prompt: u64| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prompt,
        output: Some(120),
        output_tps: Some(110.0),
        ..RequestUsage::default()
    };
    let reading = |id: &str, prompt: u64, read: u64| RequestUsage {
        output: None,
        output_tps: None,
        prefilled: Some(read),
        ..answering(id, prompt)
    };
    let mut steps: Vec<Vec<RequestUsage>> = Vec::new();
    let turn = |steps: &mut Vec<Vec<RequestUsage>>, id: &str, prompt: u64, seconds: usize| {
        steps.extend((0..2).map(|n| vec![reading(id, prompt, prompt / 2 * (n + 1))]));
        steps.extend((0..seconds).map(|_| vec![answering(id, prompt)]));
        steps.extend((0..3).map(|_| Vec::new()));
    };
    turn(&mut steps, "a1", 49_200, 8);
    turn(&mut steps, "a2", 50_600, 8);
    turn(&mut steps, "b1", 11_300, 5);
    turn(&mut steps, "a3", 51_100, 8);
    turn(&mut steps, "a4", 53_000, 8);
    turn(&mut steps, "c1", 11_100, 4);
    turn(&mut steps, "a5", 53_200, 8);
    turn(&mut steps, "t1", 700, 1);
    // The test prompt: a minute of reading, tokens moving all the while.
    steps.extend((1..=60).map(|n| vec![reading("d1", 261_900, 261_900 / 60 * n)]));
    steps.extend((0..5).map(|_| vec![answering("d1", 261_900)]));
    steps.extend((0..3).map(|_| Vec::new()));
    turn(&mut steps, "a6", 54_600, 6);
    steps.extend((0..2).map(|n| vec![reading("a7", 55_100, 27_000 * (n + 1))]));
    steps.extend((0..6).map(|_| vec![answering("a7", 55_100)]));
    let mut collector = crate::collector::Collector::with_host(
        600,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let start = SystemTime::now() - Duration::from_secs(steps.len() as u64);
    let mut previous: Option<Sample> = None;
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
    app.collector.current = previous.unwrap();
    app.charts.focused = Chart::Queue;
    let screen = render_app(&app, 166, 42);
    if let Some(path) = std::env::var_os("MLXTOP_SESSIONS_OVERVIEW_OUT") {
        std::fs::write(path, &screen).unwrap();
    }
    // Unified requests card: live answering request on the left, recent turns
    // on the right comparing 55.1k against 54.6k (not the 261.9k one-off).
    assert!(screen.contains("╭ requests "), "{screen}");
    assert!(screen.contains("● GEN"), "{screen}");
    assert!(screen.contains("110.0 tok/s"), "{screen}");
    assert!(screen.contains("queue"), "{screen}");
    assert!(screen.contains("vs previous"), "{screen}");
    assert!(screen.contains("Δ +500 (+0.9%)"), "{screen}");
    assert!(screen
        .lines()
        .last()
        .unwrap()
        .contains(" requests · queue "));
}

/// Two agent sessions answering at once, as the collector would see them,
/// with each answer's own speed: every panel names a request by its
/// session's letter, in its colour.
fn two_sessions_answering() -> App {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.request_history = Default::default();
    app.collector.operator_history = Default::default();
    let mut base = app.collector.current.clone();
    base.llm_status = "generating".into();
    base.llm_waiting_requests = Some(0);
    base.llm_generation_tps_live = true;
    let request = |id: &str, prompt: u64, tps: f64| RequestUsage {
        provider: base.llm_provider.clone(),
        model: base.llm_model.clone(),
        id: id.into(),
        prompt,
        output: Some(120),
        output_tps: Some(tps),
        ..RequestUsage::default()
    };
    let mut steps: Vec<Vec<RequestUsage>> = Vec::new();
    steps.extend((0..6).map(|_| vec![request("a1", 62_500, 120.0)]));
    steps.extend((0..6).map(|_| vec![request("b1", 8_400, 120.0)]));
    steps.extend((0..12).map(|_| vec![request("a2", 63_947, 92.0), request("b2", 9_092, 85.0)]));
    let mut collector = crate::collector::Collector::with_host(
        600,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let start = SystemTime::now() - Duration::from_secs(steps.len() as u64);
    let mut previous: Option<Sample> = None;
    let mut speeds = VecDeque::new();
    for (second, requests) in steps.into_iter().enumerate() {
        let mut sample = base.clone();
        let at = start + Duration::from_secs(second as u64);
        sample.llm_observed_at = Some(at);
        sample.llm_active_requests = Some(requests.len() as u64);
        speeds.push_back(
            requests
                .iter()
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
    app.collector.generation_requests = speeds;
    let mut current = previous.unwrap();
    current.llm_generation_tps = Some(177.0);
    app.collector.current = current;
    app
}

#[test]
fn every_panel_names_a_request_by_its_sessions_letter() {
    let app = two_sessions_answering();
    let history = &app.collector.request_history;
    let newest = history.entries.back().unwrap();
    // Unified plain `#N` request numbering everywhere — no guessed A/B letters.
    assert_eq!(history.entry_name(newest), format!("#{}", newest.number));
    let screen = render_app(&app, 180, 42);
    if let Some(path) = std::env::var_os("MLXTOP_RENDER_OUT") {
        std::fs::write(path, &screen).unwrap();
    }
    // Unified requests card: the headline uses plain `#N` and live rows show both requests.
    assert!(
        screen.contains(&format!("#{} · 9,092 tokens", newest.number)),
        "{screen}"
    );
    assert!(
        screen.contains("63.9k") && screen.contains("9.1k"),
        "{screen}"
    );
    // The header keeps machine facts cleanly at top right.
    let header: String = screen.lines().take(3).collect();
    assert!(!header.contains("prompt 6"), "{header}");
    for fact in ["Apple M4 Max", "32 GPU cores", "410 GB/s", "thermal ok"] {
        assert!(header.contains(fact), "missing {fact}: {header}");
    }
    assert!(screen.contains("● GEN"), "{screen}");
    // Generation: plain `#N` lanes beside the total.
    assert!(screen.contains("#3") && screen.contains("#4"), "{screen}");
}

#[test]
fn one_session_keeps_plain_request_numbers() {
    let mut history = crate::request_history::History::default();
    let at = SystemTime::now();
    let request = |id: &str, prompt| RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt,
        output: Some(10),
        observed_at: Some(at),
        ..RequestUsage::default()
    };
    history.observe(&[request("a1", 40_000)]);
    history.observe(&[request("a2", 41_000)]);
    assert!(!history.conversations.several());
    let newest = history.entries.back().unwrap();
    assert_eq!(history.entry_name(newest), format!("#{}", newest.number));
}

#[test]
fn sharing_the_model_paints_no_chart_and_tags_no_panel() {
    let mut collector = crate::collector::Collector::with_host(
        600,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    for _ in 0..6 {
        push_history_with_tone(
            &mut collector.view.generation_history,
            Some(475),
            Tone::Cyan,
            600,
        );
    }
    let mut sample = Sample {
        correlation: CorrelationInsight {
            direction: ThroughputDirection::Down,
            cause: CorrelationCause::ConcurrentPrefill,
            delta_percent: Some(-62.0),
            lead: "9.1k prefill beside generation".into(),
            phase: crate::domain::Phase::Generation,
            slow: true,
            ..CorrelationInsight::default()
        },
        ..Sample::default()
    };
    let tones = |collector: &crate::collector::Collector| -> Vec<Tone> {
        collector
            .view
            .generation_history
            .iter()
            .map(|point| point.tone)
            .collect()
    };
    let before = tones(&collector);
    collector.mark_unusual(&sample);
    assert_eq!(before, tones(&collector));
    assert!(crate::drop_marks::linked(&sample.correlation).is_none());
    // The same drop from paging is a fault: painted.
    sample.correlation.cause = CorrelationCause::Paging;
    sample.correlation.lead = "paging 80 MiB/s".into();
    collector.mark_unusual(&sample);
    assert!(tones(&collector).contains(&Tone::Unusual));
}

/// Each KV cache interval that read prompts is a full bar: the hit share in
/// green under the computed share. A follow-up that missed its cache is a
/// full red bar; a new conversation's first prompt, which has nothing to
/// hit, a full bar in the computed colour.
#[test]
fn a_cache_miss_is_a_full_bar_red_only_for_follow_ups() {
    let mut history = VecDeque::new();
    for (reuse, opening) in [(0, false), (60, false), (0, true), (100, false)] {
        let (tone, split) = crate::collector::cache_interval(Some(reuse), opening, defaults());
        for _ in 0..10 {
            crate::history::push_split_history(&mut history, Some(reuse), tone, split, 300);
        }
    }
    let buffer = render_chart(ChartMetric::Cache, &history, 60);
    // The plot's last 40 columns hold the four intervals, ten each; read
    // each one's middle column from the bottom up.
    let rows: Vec<u16> = (1..11).collect();
    // A full cell of a bar is its colour as the background.
    let filled = |x: u16, y: u16| {
        let cell = &buffer[(x, y)];
        (cell.bg != crate::theme::PANEL && cell.bg != ratatui::style::Color::Reset)
            .then_some(cell.bg)
    };
    let plot_right = (0..59)
        .rev()
        .find(|x| rows.iter().any(|y| filled(*x, *y).is_some()))
        .expect("bars");
    let column = |interval: u16| plot_right - 39 + interval * 10 + 4;
    let colours = |x: u16| {
        rows.iter()
            .rev()
            .filter_map(|y| filled(x, *y))
            .collect::<Vec<_>>()
    };
    let full = colours(column(3)).len();
    assert!(full >= 6, "a full bar: {full} rows");
    let missed = colours(column(0));
    assert_eq!(missed.len(), full);
    assert!(missed.iter().all(|fg| *fg == RED), "{missed:?}");
    let part = colours(column(1));
    assert_eq!(part.len(), full);
    assert_eq!(part[0], GREEN);
    assert_eq!(*part.last().unwrap(), crate::theme::BLUE, "{part:?}");
    let opening = colours(column(2));
    assert_eq!(opening.len(), full);
    assert!(
        opening.iter().all(|fg| *fg == crate::theme::BLUE),
        "{opening:?}"
    );
    assert!(colours(column(3)).iter().all(|fg| *fg == GREEN));
}

/// Compact KV cache panels (Overview above runtime disk, `inner.height <= 6`)
/// draw a horizontal cached-vs-computed share gauge over a time-aligned `hits`
/// event strip instead of tall vertical green barcodes, and expand to the full
/// 0–100% plot when expanded.
#[test]
fn compact_kv_cache_draws_horizontal_share_gauge_and_event_strip() {
    let mut app = test_app(0);
    app.collector.current.llm_cache_efficiency = Some(99.0);
    app.collector.current.llm_prefix_hit_rate = Some(99.0);

    // Healthy sporadic 99–100% hits separated by idle ticks (no misses).
    let mut healthy = VecDeque::new();
    for i in 0..30 {
        let reuse = (i % 3 == 0).then_some(if i % 6 == 0 { 100 } else { 98 });
        let (tone, split) = crate::collector::cache_interval(reuse, false, defaults());
        crate::history::push_split_history(&mut healthy, reuse, tone, split, 300);
    }
    let compact = render_view(54, 5, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "KV cache",
            &healthy,
            ChartMetric::Cache,
        )
    });
    assert!(compact.contains("99% cached"), "{compact}");
    assert!(compact.contains("hits"), "{compact}");
    assert!(compact.contains('●'), "{compact}");
    assert!(
        !compact.contains("50%"),
        "compact gauge replaces 0–100% vertical barcode axis:\n{compact}"
    );

    // 4-row interior adds the quiet cached/computed legend row.
    let medium = render_view(54, 6, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "KV cache",
            &healthy,
            ChartMetric::Cache,
        )
    });
    assert!(
        medium.contains("cached") && medium.contains("computed"),
        "{medium}"
    );
    assert!(medium.contains("10 hits"), "{medium}");

    // Follow-up miss vs cold opening prompt vs partial hit vs unusual slowdown.
    let mut mixed = VecDeque::new();
    for (reuse, opening, unusual) in [
        (Some(0), false, false),
        (Some(0), true, false),
        (Some(60), false, false),
        (Some(45), false, false),
        (Some(30), false, true),
    ] {
        let (mut tone, split) = crate::collector::cache_interval(reuse, opening, defaults());
        if unusual {
            tone = Tone::Unusual;
        }
        crate::history::push_split_history(&mut mixed, reuse, tone, split, 300);
    }
    let mixed_view = render_view(54, 6, |frame| {
        app.render_indicator_chart(frame, frame.area(), "KV cache", &mixed, ChartMetric::Cache)
    });
    assert!(mixed_view.contains("missed"), "{mixed_view}");
    assert!(mixed_view.contains('◐'), "{mixed_view}");
    assert!(mixed_view.contains('●'), "{mixed_view}");

    // Cold opening prompt alone (0% cached) stays blue, never red.
    let mut cold = VecDeque::new();
    let (tone, split) = crate::collector::cache_interval(Some(0), true, defaults());
    crate::history::push_split_history(&mut cold, Some(0), tone, split, 300);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(50, 6)).unwrap();
    terminal
        .draw(|frame| {
            app.render_indicator_chart(frame, frame.area(), "KV cache", &cold, ChartMetric::Cache)
        })
        .unwrap();
    let buf = terminal.backend().buffer();
    let bar_colors: Vec<_> = (1..49)
        .filter(|x| buf[(*x, 1)].symbol() == "█")
        .map(|x| buf[(x, 1)].fg)
        .collect();
    assert!(!bar_colors.is_empty());
    assert!(
        bar_colors.iter().all(|c| *c == crate::theme::BLUE),
        "cold opening prompt must use computed blue, got {bar_colors:?}"
    );
    let cold_text = render_view(50, 6, |frame| {
        app.render_indicator_chart(frame, frame.area(), "KV cache", &cold, ChartMetric::Cache)
    });
    assert!(cold_text.contains("1 new / 1"), "{cold_text}");

    // Follow-up miss alone (0% cached) renders in red.
    let mut missed = VecDeque::new();
    let (tone, split) = crate::collector::cache_interval(Some(0), false, defaults());
    crate::history::push_split_history(&mut missed, Some(0), tone, split, 300);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(50, 5)).unwrap();
    terminal
        .draw(|frame| {
            app.render_indicator_chart(frame, frame.area(), "KV cache", &missed, ChartMetric::Cache)
        })
        .unwrap();
    let buf = terminal.backend().buffer();
    let miss_colors: Vec<_> = (1..49)
        .filter(|x| buf[(*x, 1)].symbol() == "█")
        .map(|x| buf[(x, 1)].fg)
        .collect();
    assert!(!miss_colors.is_empty());
    assert!(miss_colors.iter().all(|c| *c == RED), "{miss_colors:?}");

    // Warning-band follow-up (yellow) and partial opening prompt render cleanly.
    let mut warn = VecDeque::new();
    let (tone, split) = crate::collector::cache_interval(Some(50), false, defaults());
    crate::history::push_split_history(&mut warn, Some(50), tone, split, 300);
    let (tone, split) = crate::collector::cache_interval(Some(40), true, defaults());
    crate::history::push_split_history(&mut warn, Some(40), tone, split, 300);
    let warn_view = render_view(50, 6, |frame| {
        app.render_indicator_chart(frame, frame.area(), "KV cache", &warn, ChartMetric::Cache)
    });
    assert!(warn_view.contains("45% cached"), "{warn_view}");
    assert!(warn_view.contains('◐'), "{warn_view}");

    // Ultra-compact (height 3, inner 1) and narrow (width 16) keep the gauge readable.
    let tiny = render_view(16, 3, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "KV cache",
            &healthy,
            ChartMetric::Cache,
        )
    });
    assert!(tiny.contains("99%"), "{tiny}");

    // Expanded view (`Enter`) shows the full 0–100% history plot even at compact height.
    app.charts.expanded = true;
    let expanded = render_view(54, 6, |frame| {
        app.render_indicator_chart(
            frame,
            frame.area(),
            "KV cache",
            &healthy,
            ChartMetric::Cache,
        )
    });
    assert!(
        expanded.contains("100%") && expanded.contains("0%"),
        "{expanded}"
    );
}

/// A sample that takes long (finding the runtime's port, a slow server)
/// shows what it is doing and for how long, with a spinner, instead of a
/// heartbeat that stands still.
#[test]
fn a_long_sample_step_is_shown_in_the_header() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let header = |app: &App, width| {
        render_app(app, width, 40)
            .lines()
            .next()
            .unwrap()
            .to_owned()
    };
    // A step younger than 300 ms: the heartbeat only.
    let step = |started| Some(("trying port 8080, 2 of 3".to_owned(), started));
    app.sampler.progress.swap(step(Instant::now()));
    assert!(!header(&app, 140).contains("trying port"));
    app.sampler
        .progress
        .swap(step(Instant::now() - Duration::from_millis(1250)));
    let line = header(&app, 140);
    // 1.2s, or a little more when rendering is slow on a busy machine.
    assert!(
        (2..=9).any(|tenth| line.contains(&format!("trying port 8080, 2 of 3 1.{tenth}s"))),
        "{line}"
    );
    // Where the name does not fit, the seconds still turn.
    let narrow = header(&app, 80);
    assert!(
        !narrow.contains("trying port") && narrow.contains("s "),
        "{narrow}"
    );
    // A sample past the stale limit says what holds it.
    app.last_view_at = Instant::now() - Duration::from_secs(12);
    let line = header(&app, 140);
    assert!(
        line.contains("NO SAMPLE 12s · trying port 8080, 2 of 3"),
        "{line}"
    );
}

/// The Processes view charts the runtime's footprint where the table
/// leaves the rows, and then no longer says its growth as a number; a
/// short terminal keeps the line as it was.
#[test]
fn processes_charts_the_runtimes_footprint_where_there_is_room() {
    let mut app = test_app(1);
    app.collector.current.llm_processes = vec![LlmProcess {
        pid: 25532,
        name: "splash".into(),
        command: "/opt/homebrew/bin/splash serve-native".into(),
        rss: 2 << 30,
        cpu: 3.0,
        memory_percent: Some(5.0),
        state: "S".into(),
        pageins: None,
        pagein_rate: None,
        footprint: Some(28_050 * MIB),
        gpu_time_ns: None,
        gpu_percent: None,
    }];
    app.collector.current.process_memory = Some(process_memory::Reading {
        pid: 25532,
        started: 1,
        resident: 2 * 1024 * MIB,
        footprint: 28_050 * MIB,
        peak: 28_100 * MIB,
        disk_read: Some(0),
        disk_written: Some(0),
        at: Instant::now(),
    });
    app.collector.current.process_memory_growth = Some(-36 * MIB as i64);
    // One reading is no trend: the line as it was.
    app.collector.footprint_history = [Some(28_050 * MIB)].into_iter().collect();
    let single = render_app(&app, 170, 52);
    assert!(
        single.contains("growth -36.0 MiB/s") && !single.contains("footprint  PID"),
        "{single}"
    );

    app.collector.footprint_history = (0..60)
        .map(|at| Some((27_850 + at * 200 / 59) * MIB))
        .collect();
    let tall = render_app(&app, 170, 52);
    assert!(tall.contains("footprint  PID 25532"), "{tall}");
    // Both ends of the axis, the reading, and the peak named under its line.
    for expected in ["27.5 GiB", "27.1 GiB", "27.4 GiB  ", "┄ peak 27.4 GiB"] {
        assert!(tall.contains(expected), "missing {expected:?}\n{tall}");
    }
    assert!(
        !tall.contains("OS footprint") && tall.matches("peak 27.4 GiB").count() == 1,
        "{tall}"
    );
    assert!(!tall.contains("growth"), "{tall}");
    // The panels still stack in order, the selected process last.
    let row = |text: &str| tall.lines().position(|line| line.contains(text)).unwrap();
    assert!(
        row("processes  ") < row("footprint  PID")
            && row("footprint  PID") < row("selected process")
    );

    // Twenty-four rows with the engine's line and four processes leave
    // none for it: the line as it was.
    app.collector.current.llm_details = Some("4 cancelled of 2667 requests".into());
    let first = app.collector.current.llm_processes[0].clone();
    for pid in 1..4 {
        app.collector.current.llm_processes.push(LlmProcess {
            pid,
            rss: 1 << 20,
            footprint: None,
            ..first.clone()
        });
    }
    app.collector.current.llm_provider = "Splash".into();
    app.collector.current.llm_extras.aborts_total = Some(4);
    let short = render_app(&app, 100, 24);
    assert!(
        short.contains("4 cancelled of 2667 requests") && !short.contains("4 aborted"),
        "{short}"
    );
    app.collector.current.llm_extras.aborts_total = Some(5);
    assert!(render_app(&app, 100, 24).contains("5 aborted"));
    assert!(!short.contains("footprint  PID"), "{short}");
    assert!(
        short.contains("OS footprint 27.4 GiB · peak 27.4 GiB · growth -36.0 MiB/s"),
        "{short}"
    );
}

#[test]
fn canvas_primitives_render_borderless_panels_stippled_meters_and_hero_digits() {
    use crate::chart_render::big_digits;
    use crate::theme::{
        centered_box, draw_canvas_panel, has_panel_border, heading_span, panel_footer_row,
        stipple_meter, DIM, GREEN,
    };

    // Every digit, decimal point and fallback space renders three uniform rows.
    let all = big_digits("0123456789. ");
    assert_eq!(all[0].chars().count(), all[1].chars().count());
    assert_eq!(all[1].chars().count(), all[2].chars().count());
    assert!(all[2].contains('▄'));

    // Stippled meters handle zero width, empty, partial and full values.
    assert!(stipple_meter(50.0, 0, GREEN).is_empty());
    let empty = stipple_meter(0.0, 4, GREEN);
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].content, "░░░░");
    assert_eq!(empty[0].style.fg, Some(DIM));
    let half = stipple_meter(50.0, 4, GREEN);
    assert_eq!(half[0].content, "██");
    assert_eq!(half[1].content, "░░");
    let partial = stipple_meter(40.0, 3, GREEN);
    assert_eq!(partial[0].content, "█▎");
    assert_eq!(partial[1].content, "░");
    let full = stipple_meter(100.0, 3, GREEN);
    assert_eq!(full.len(), 1);
    assert_eq!(full[0].content, "███");

    // Centered box clamps to the parent area.
    assert_eq!(
        centered_box(40, 10, Rect::new(0, 0, 100, 30)),
        Rect::new(30, 10, 40, 10)
    );
    assert_eq!(
        centered_box(200, 50, Rect::new(2, 3, 40, 12)),
        Rect::new(2, 3, 40, 12)
    );

    // Panel geometry: rounded borders when height >= 5, space-saving borderless when <= 4.
    assert!(!has_panel_border(Rect::new(0, 0, 20, 4)));
    assert!(has_panel_border(Rect::new(0, 0, 20, 5)));
    assert!(!has_panel_border(Rect::new(0, 0, 7, 5)));
    assert_eq!(panel_footer_row(Rect::new(0, 0, 20, 2), 20), None);
    assert_eq!(panel_footer_row(Rect::new(0, 0, 20, 5), 20), Some(4));
    assert_eq!(panel_footer_row(Rect::new(0, 15, 20, 5), 20), Some(19));

    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(30, 10)).unwrap();
    terminal
        .draw(|frame| {
            assert!(
                draw_canvas_panel(frame, Rect::default(), Line::default(), None, None).is_empty()
            );
            assert!(draw_canvas_panel(
                frame,
                Rect::new(0, 0, 2, 4),
                Line::from(heading_span("x")),
                None,
                None,
            )
            .is_empty());
            assert!(draw_canvas_panel(
                frame,
                Rect::new(0, 0, 20, 1),
                Line::from(heading_span("tiny")),
                Some(Line::from("reading")),
                None,
            )
            .is_empty());
            let body = draw_canvas_panel(
                frame,
                Rect::new(0, 2, 24, 6),
                Line::from(heading_span("memory")),
                Some(Line::from("pressure normal  ")),
                Some(Line::from("footer")),
            );
            assert_eq!(body, Rect::new(1, 3, 22, 4));
        })
        .unwrap();
}

#[test]
fn queue_strip_under_sessions_renders_rounded_borders() {
    let mut app = two_sessions_answering();
    let screen = render_app(&app, 166, 42);
    assert!(
        screen.contains("╭ requests ") && screen.contains("queue"),
        "expected unified bordered requests card with queue\n{screen}"
    );
    // When prompt_load is hidden, standalone live requests + bordered queue renders.
    app.settings
        .doc
        .insert("panels".into(), serde_json::json!({"prompt_load": false}));
    let standalone = render_app(&app, 166, 42);
    assert!(
        standalone.contains("╭ queue "),
        "expected bordered queue card when standalone\n{standalone}"
    );
}

#[test]
fn enhanced_local_terminal_renders_panel_icons_bar_gradients_and_diagnostics_info() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.terminal_caps = crate::terminal_caps::TerminalCaps::from_env(|key| match key {
        "TERM_PROGRAM" => Some("ghostty".into()),
        _ => None,
    });
    assert!(app.terminal_caps.enhanced());
    let screen = render_app(&app, 140, 38);
    assert!(screen.contains("◆ memory"), "{screen}");
    assert!(screen.contains("◇ GPU"), "{screen}");
    assert!(screen.contains("▸ generation"), "{screen}");
    app.diagnostics_open = true;
    let diag = render_app(&app, 120, 32);
    assert!(
        diag.contains("Terminal: Ghostty · local · enhanced (Kitty graphics)"),
        "{diag}"
    );
}

#[test]
fn floating_modals_cast_drop_shadows_without_overlapping_the_key_bar() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.help = true;
    let screen = render_app(&app, 120, 36);
    assert!(
        screen.contains('░'),
        "expected drop shadow on floating help modal\n{screen}"
    );
    let key_bar = screen.lines().last().unwrap_or("");
    assert!(
        key_bar.contains("q quit"),
        "drop shadow must not overlap key bar: {key_bar}"
    );
}

#[test]
fn overflowing_panels_render_consistent_vertical_scrollbars() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    // Diagnostics overlay with overflowing lines renders border scrollbar thumb.
    app.diagnostics_open = true;
    let diag = render_app(&app, 80, 24);
    assert!(diag.contains('┃'), "expected Diagnostics scrollbar\n{diag}");
    app.diagnostics_open = false;

    // Settings tab at compact full-tab height renders native Table scrollbar thumb.
    app.tab = 4;
    let settings = render_app(&app, 100, 22);
    assert!(
        settings.contains('┃'),
        "expected Settings scrollbar\n{settings}"
    );
}

#[test]
fn advisor_what_fits_table_highlights_the_selected_quant_and_kv_cell() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.tab = 3;
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 38)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let screen = buffer_text(&buffer);
    assert!(screen.contains("what fits"), "{screen}");
    let mut has_row_highlight = false;
    let mut has_cell_highlight = false;
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            let bg = buffer[(x, y)].bg;
            if bg == SELECTED_ROW {
                has_row_highlight = true;
            }
            if bg == EDGE {
                has_cell_highlight = true;
            }
        }
    }
    assert!(
        has_row_highlight && has_cell_highlight,
        "expected Table row and active KV cell highlights\n{screen}"
    );
}

#[test]
fn cache_keeps_a_small_computed_share_and_one_marker_per_poll_when_zoomed() {
    let mut history = VecDeque::new();
    let (tone, split) = crate::collector::cache_interval(Some(95), false, defaults());
    crate::history::push_split_history(&mut history, Some(95), tone, split, 300);
    let buffer = render_chart(ChartMetric::Cache, &history, 60);
    let top = &buffer[(58, 1)];
    assert_eq!(
        (top.symbol(), top.fg, top.bg),
        ("▄", GREEN, crate::theme::BLUE)
    );
    assert_eq!(buffer[(58, 10)].bg, GREEN);
    let app = test_app(0);
    app.charts.overview_samples.set(Some(4));
    let screen = buffer_rows(&chart_buffer(
        &app,
        50,
        5,
        "KV cache",
        &history,
        ChartMetric::Cache,
    ))
    .join("\n");
    assert_eq!(screen.matches('●').count(), 1, "{screen}");
    assert!(screen.contains("avg 95% cached"), "{screen}");
}

#[test]
fn selected_request_shows_thinking_and_a_reported_token_limit() {
    let mut app = test_app(0);
    let request = domain::RequestUsage {
        id: "proxy-1".into(),
        provider: "mlx-lm".into(),
        model: "local".into(),
        prompt: 960,
        output: Some(200),
        reasoning_tokens: Some(150),
        first_visible_token_ms: Some(840),
        finish_reason: Some("length".into()),
        completed: true,
        observed_at: Some(SystemTime::now()),
        ..Default::default()
    };
    app.collector
        .current
        .llm_provider
        .clone_from(&request.provider);
    app.collector.current.llm_model.clone_from(&request.model);
    app.collector.request_history.observe(&[request]);
    for (width, height) in [(170, 52), (100, 30)] {
        let screen = render_app(&app, width, height);
        assert!(screen.contains("token limit"), "{screen}");
        assert!(screen.contains("75% thinking"), "{screen}");
    }
    app.charts.focused = Chart::Prompt;
    app.charts.expanded = true;
    let screen = render_app(&app, 170, 52);
    assert!(screen.contains("visible 840 ms"), "{screen}");
}

#[test]
fn engine_readings_and_energy_reach_processes_diagnostics_and_summary() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    let sample = &mut app.collector.current;
    sample.llm_details = Some("server online".into());
    sample.llm_extras.kv_occupancy_ratio = Some(0.625);
    sample.llm_extras.decode_batch_width = Some(3.0);
    sample.llm_extras.errors_total = Some(2);
    sample.llm_extras.rejections_total = Some(4);
    sample.llm_generation_tps = Some(50.0);
    sample.llm_generation_tps_live = true;
    sample.system_power_mw = Some(25_000);
    let mut work = sample.clone();
    work.llm_observed_at = Some(SystemTime::UNIX_EPOCH);
    app.collector.run.observe(&work);
    work.llm_observed_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1));
    app.collector.run.observe(&work);
    let digest = render_app(&app, 65, 20);
    assert!(
        digest.contains("0.50 J/tok") && digest.contains("KV occupancy 62.5%"),
        "{digest}"
    );
    for (tab, diagnostics, summary) in [(1, false, false), (0, true, false), (0, false, true)] {
        app.tab = tab;
        app.diagnostics_open = diagnostics;
        app.summary_open = summary;
        let screen = render_app(&app, 170, 52);
        for label in [
            "KV occupancy 62.5%",
            "batch 3",
            "2 errors",
            "4 refused",
            if summary {
                "0.50 J per token"
            } else {
                "0.50 J/tok"
            },
        ] {
            assert!(screen.contains(label), "missing {label}: {screen}");
        }
        if !summary {
            assert!(screen.contains("server online"), "{screen}");
        }
    }
}

#[test]
fn overview_disk_header_keeps_the_rate_whole_before_adding_the_weights_key() {
    let mut app = test_app(0);
    let history = VecDeque::from([ChartPoint::new(Some(0), Tone::Muted)]);
    app.collector.current.disk.read = Some(0);
    app.collector.current.disk.write = Some(0);
    let idle = buffer_rows(&chart_buffer(
        &app,
        50,
        6,
        "runtime disk",
        &history,
        ChartMetric::Disk,
    ))
    .join("\n");
    assert!(
        idle.contains("Idle") && !idle.contains(" · none") && !idle.contains("disk idle"),
        "{idle}"
    );
    app.collector.current.disk.write = Some(17 * MIB);
    let writing = buffer_rows(&chart_buffer(
        &app,
        50,
        6,
        "runtime disk",
        &history,
        ChartMetric::Disk,
    ));
    assert!(writing[0].contains("write 17.0 MiB/s"), "{writing:?}");
    app.collector.current.disk.write = None;
    for read in [17 * MIB, 1023 * MIB, 2 * 1024 * MIB] {
        app.collector.current.disk.read = Some(read);
        let history = VecDeque::from([ChartPoint::new(Some(read), Tone::Blue)]);
        for width in 26..=66 {
            let buffer = chart_buffer(&app, width, 5, "runtime disk", &history, ChartMetric::Disk);
            let header = &buffer_rows(&buffer)[0];
            assert!(header.contains(&rate(read)), "{width} {header}");
            if width >= 56 {
                assert!(header.contains("weights"), "{header}");
            }
        }
    }
}

#[test]
fn overview_prefill_resting_between_bursts_names_the_phase_and_last_rate() {
    let mut app = test_app(0);
    app.collector.current.llm_status = "generating".into();
    app.collector.current.llm_prefill_tps = Some(0.0);
    app.collector.current.llm_prefill_tps_live = true;
    let history = VecDeque::from([
        ChartPoint::new(Some(8200), Tone::Blue),
        ChartPoint::new(Some(0), Tone::Blue),
    ]);
    for width in [26, 42, 52] {
        let buffer = chart_buffer(&app, width, 10, "prefill", &history, ChartMetric::Prefill);
        let rows = buffer_rows(&buffer);
        assert!(rows[0].contains("decoding"), "{}", rows[0]);
        assert!(rows.last().unwrap().contains("820.0 tok/s"), "{rows:?}");
        assert_eq!(buffer[(width - 2, 8)].symbol(), "─");
    }
}

#[test]
fn swap_spike_stays_in_history_without_claiming_current_pressure() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.collector.current.pressure = "GREEN".into();
    app.collector.current.swap_used = 1434 * MIB;
    app.collector.file_history.clear();
    app.collector.compression_history.clear();
    app.collector.swap_history.clear();
    let burst = 132 * MIB / 10;
    let push = |app: &mut App, value| {
        crate::history::push_history_with_tone(
            &mut app.collector.swap_history,
            value,
            Tone::Yellow,
            300,
        )
    };
    let bars = |app: &App| {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(48, 4)).unwrap();
        terminal
            .draw(|frame| {
                app.draw_sparkline(
                    frame,
                    frame.area(),
                    &app.collector.swap_history,
                    ChartMetric::Swap,
                )
            })
            .unwrap();
        terminal.backend().buffer().clone()
    };
    push(&mut app, Some(burst));
    assert!(!render_app(&app, 166, 42).contains("swapping 13.2 MiB/s"));
    assert_eq!(bars(&app)[(47, 3)].bg, BLUE);
    push(&mut app, Some(0));
    let idle = render_app(&app, 166, 42);
    for text in [
        "swap activity",
        "Idle · 0 B/s",
        "1.4 GiB in swap",
        "peak",
        "13.2 MiB/s",
    ] {
        assert!(idle.contains(text), "missing {text}\n{idle}");
    }
    assert!(!idle.contains("swapping 13.2 MiB/s"));
    push(&mut app, None);
    assert!(!render_app(&app, 166, 42).contains("Idle · 0 B/s"));
    push(&mut app, Some(burst));
    push(&mut app, Some(burst));
    assert_eq!(bars(&app)[(47, 3)].bg, YELLOW);
    let busy = render_app(&app, 166, 42);
    assert!(busy.contains("swapping 13.2 MiB/s"), "{busy}");
}

#[test]
fn gpu_power_pairs_watts_with_real_gpu_temperature() {
    let mut app = apple_gpu_app(85, 44_000, Some(1577));
    app.collector.current.cpu_celsius = Some(93);
    let render = |app: &App, width, height| {
        let mut term = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        term.draw(|frame| app.draw_gpu_power_chart(frame, frame.area()))
            .unwrap();
        buffer_text(term.backend().buffer())
    };
    assert!(!render(&app, 60, 8).contains('°'));
    app.collector.current.gpu_celsius = Some(68);
    app.collector.gpu_temperature_seen = true;
    app.collector.gpu_temperature_history = (0..8)
        .map(|_| ChartPoint::new(Some(68), Tone::Green))
        .collect();
    let text = render(&app, 60, 8);
    let (left, right): (Vec<String>, Vec<String>) = text
        .lines()
        .map(|line| {
            (
                line.chars().take(30).collect(),
                line.chars().skip(30).collect(),
            )
        })
        .unzip();
    let (left, right) = (left.join("\n"), right.join("\n"));
    for fact in ["GPU power", "44 W", "50 W"] {
        assert!(left.contains(fact), "{text}");
    }
    for fact in ["GPU temperature", "68°C", "100°C", " 0°C"] {
        assert!(right.contains(fact), "{text}");
    }
    assert!(!left.contains('°') && !right.contains(" W"), "{text}");
    assert_eq!(app.charts.at(48, 3), Some(Chart::GpuPower));
    assert_eq!(app.charts.at(8, 3), Some(Chart::GpuPower));
    assert!(!render(&app, 31, 6).contains('°'));
    let short = render(&app, 38, 4);
    assert!(short.contains("44 W") && short.contains("68°C"), "{short}");
    app.collector.gpu_temperature_history[4] = ChartPoint::new(None, Tone::Muted);
    let gaps = render(&app, 60, 6);
    assert!(
        gaps.lines().any(|row| {
            let dots: String = row
                .chars()
                .map(|ch| {
                    if ('\u{2801}'..='\u{28ff}').contains(&ch) {
                        '*'
                    } else {
                        ch
                    }
                })
                .collect();
            dots.contains("**** ***")
        }),
        "{gaps}"
    );
    app.collector.gpu_temperature_history[7] = ChartPoint::new(None, Tone::Muted);
    let stopped = render(&app, 60, 8);
    assert!(
        stopped.contains("44 W") && !stopped.contains("68°C"),
        "{stopped}"
    );
    app.collector.gpu_temperature_history[7] = ChartPoint::new(Some(68), Tone::Green);
    app.collector.current.temperature_unit = crate::temperature::Unit::Fahrenheit;
    app.charts.focused = Chart::GpuPower;
    app.charts.expanded = true;
    let text = render(&app, 80, 24);
    let title = text.lines().next().unwrap();
    assert!(text.contains("32°F") && text.contains("212°F"), "{text}");
    for guide in ["167°F", "185°F"] {
        assert!(
            text.lines()
                .any(|row| row.contains(guide) && row.contains("┄┄┄")),
            "{text}"
        );
    }
    for fact in ["GPU temperature", "154°F", "44 W"] {
        assert!(title.contains(fact), "{text}");
    }
    assert!(!text.contains("°C"));
}

#[test]
fn a_manually_reduced_request_strip_keeps_history_and_live_counts() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.charts
        .arrangement
        .set(crate::overview_layout::Arrangement {
            rows: Some([17., 11., 3., 6.]),
            ..Default::default()
        });
    app.collector.current.llm_status = "idle".into();
    app.collector.current.llm_active_requests = Some(0);
    app.collector.current.llm_requests.clear();
    app.collector.operator_history = Default::default();
    app.collector.request_history = Default::default();
    for i in 0..8 {
        app.collector
            .request_history
            .observe(&[domain::RequestUsage {
                id: format!("r{i}"),
                prompt: 232,
                cached: Some(225),
                output: Some(160),
                completed: true,
                output_tps: Some(59.5),
                ..Default::default()
            }]);
    }
    let height = |app: &App| {
        app.charts
            .regions
            .borrow()
            .iter()
            .find(|(chart, _)| *chart == Chart::Prompt)
            .unwrap()
            .1
            .height
    };
    for width in [80, 100, 166] {
        let screen = render_app(&app, width, 42);
        assert_eq!(height(&app), 3, "{screen}");
        for word in ["232 prompt", "160 out", "97% cached", "59.5 tok/s"] {
            assert!(screen.contains(word), "{screen}");
        }
        for noise in [
            "No active requests",
            "requests shown",
            "vs previous",
            "0 queued",
        ] {
            assert!(!screen.contains(noise), "{screen}");
        }
    }
    app.charts.focused = Chart::Prompt;
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(render_app(&app, 166, 42).contains("232▲"));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    app.request_scroll = 1;
    assert!(render_app(&app, 166, 42).contains("Selected #7"));
    assert_eq!(height(&app), 3);
    app.request_scroll = 0;
    app.collector
        .request_history
        .observe(&[domain::RequestUsage {
            id: "empty".into(),
            prompt: 182,
            output: Some(0),
            output_tps: Some(0.0),
            completed: true,
            ..Default::default()
        }]);
    let idle = render_app(&app, 166, 42);
    let last = idle
        .lines()
        .find(|line| line.contains("182 prompt"))
        .unwrap();
    assert!(
        last.contains("no output") && !last.contains("tok/s"),
        "{last}"
    );
    app.collector.current.llm_waiting_requests = Some(2);
    assert!(render_app(&app, 166, 42).contains("2 queued"));
    assert_eq!(height(&app), 3);
    app.collector.current.llm_waiting_requests = Some(0);
    app.collector.current.llm_active_requests = Some(1);
    assert!(render_app(&app, 166, 42).contains("1 active"));
    assert_eq!(height(&app), 3);
}

#[test]
fn small_temperature_moves_do_not_change_grade_or_jump_a_row() {
    let mut app = apple_gpu_app(85, 44_000, Some(1577));
    app.collector.gpu_temperature_seen = true;
    app.collector.gpu_temperature_history = [59, 61]
        .into_iter()
        .map(|v| ChartPoint::new(Some(v), Thresholds::default().gpu_temp_tone(v)))
        .collect();
    let mut term = Terminal::new(ratatui::backend::TestBackend::new(64, 6)).unwrap();
    term.draw(|f| app.draw_gpu_power_chart(f, f.area()))
        .unwrap();
    let buffer = term.backend().buffer();
    let text = buffer_text(buffer);
    assert!(text.contains("75°C") && text.contains("85°C"), "{text}");
    assert!(text.contains("low 59°C · peak 61°C"), "{text}");
    let first = gpu_sample(buffer, 61).unwrap();
    assert_eq!(first.1, GREEN);
    assert_eq!(gpu_sample(buffer, 62), Some(first));
    for c in [75, 85] {
        assert_eq!(
            Thresholds::default().gpu_temp_tone(c),
            Thresholds::default().cpu_grade(c).1
        );
    }
}

#[test]
fn gpu_temperature_uses_a_gauge_and_survives_an_idle_window() {
    let mut app = apple_gpu_app(0, 0, Some(1577));
    let render = |app: &App| {
        let mut term = Terminal::new(ratatui::backend::TestBackend::new(70, 6)).unwrap();
        term.draw(|f| app.draw_gpu_power_chart(f, f.area()))
            .unwrap();
        buffer_text(term.backend().buffer())
    };
    app.collector.gpu_temperature_seen = true;
    app.collector.gpu_temperature_history = [74, 75, 75, 74]
        .into_iter()
        .map(|c| ChartPoint::new(Some(c), Thresholds::default().gpu_temp_tone(c)))
        .collect();
    let line = render(&app);
    assert!(line.contains("◆") && !line.contains(['▲', '▼']), "{line}");
    app.collector
        .gpu_temperature_history
        .extend((0..100).map(|_| ChartPoint::new(None, Tone::Muted)));
    let idle = render(&app);
    assert!(
        idle.contains("GPU temperature") && idle.contains("No reading"),
        "{idle}"
    );
    assert!(!idle.contains("74°C") && !idle.contains("━"), "{idle}");
    app.collector
        .gpu_temperature_history
        .push_back(ChartPoint::new(Some(68), Tone::Green));
    let resumed = render(&app);
    assert!(
        resumed.contains("68°C") && !resumed.contains("No reading"),
        "{resumed}"
    );
}

#[test]
fn gpu_temperature_without_watts_regrades_the_marker_reading_and_history() {
    let mut app = test_app(0);
    app.collector.gpu_temperature_seen = true;
    app.collector.gpu_temperature_history = [71, 71, 71]
        .into_iter()
        .map(|v| ChartPoint::new(Some(v), Tone::Green))
        .collect();
    let before = gpu_column(&app, 50, 12);
    let text = buffer_text(&before);
    assert!(
        text.contains("GPU temperature") && text.contains("71°C") && !text.contains("GPU power"),
        "{text}"
    );
    app.thresholds.gpu_temp_warm_c = 70.0;
    app.thresholds.gpu_temp_hot_c = 72.0;
    app.collector.current.temperature_unit = crate::temperature::Unit::Fahrenheit;
    let after = gpu_column(&app, 50, 24);
    let text = buffer_text(&after);
    assert!(
        text.contains("158°F") && text.contains("161.6°F") && text.contains("160°F"),
        "{text}"
    );
    assert!(after
        .content
        .iter()
        .any(|c| c.symbol() == "◆" && c.fg == YELLOW));
    assert_eq!(
        after
            .content
            .iter()
            .filter(|c| c
                .symbol()
                .chars()
                .any(|ch| ('\u{2801}'..='\u{28ff}').contains(&ch))
                && c.fg == YELLOW)
            .count(),
        3
    );
}

#[test]
fn yellow_speed_bars_keep_their_explanation_during_sharing_and_after_recovery() {
    let mut collector = crate::collector::Collector::with_host(
        60,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let mut app = test_app(0);
    let mut drop = slowed_by_paging();
    drop.correlation.episode.as_mut().unwrap().samples = 3;
    for (metric, phase, name) in [
        (
            ChartMetric::Generation,
            crate::domain::Phase::Generation,
            "generation",
        ),
        (
            ChartMetric::Prefill,
            crate::domain::Phase::Prefill,
            "prefill",
        ),
    ] {
        drop.correlation.phase = phase;
        collector.view.generation_history = history_with_drop(500, 250, Tone::Cyan);
        collector.view.prefill_history = history_with_drop(500, 250, Tone::Blue);
        collector.mark_unusual(&drop);
        let history = if metric == ChartMetric::Generation {
            &mut collector.view.generation_history
        } else {
            &mut collector.view.prefill_history
        };
        history.push_back(ChartPoint::new(Some(480), Tone::Cyan));
        app.collector.current = drop.clone();
        app.collector.current.correlation.cause = CorrelationCause::ConcurrentPrefill;
        app.collector.current.correlation.lead = "sharing the model".into();
        app.collector.current.llm_draft_acceptance = Some(0.43);
        app.charts.overview_samples.set(Some(4));
        let buffer = chart_buffer(&app, 54, 10, name, history, metric);
        let edge = &buffer_rows(&buffer)[9];
        assert!(edge.contains("■ earlier slowdown · paging"), "{edge}");
        assert!(!edge.contains("sharing") && !edge.contains('▼'));
        if metric == ChartMetric::Generation {
            assert!(edge.contains("draft 43%"), "{edge}");
        }
        app.collector.current.correlation = CorrelationInsight::default();
        let compact = chart_buffer(&app, 22, 5, name, history, metric);
        assert!(buffer_rows(&compact)[4].contains("■ slowdown"));
        let swatch = edge.chars().position(|c| c == '■').unwrap() as u16;
        assert_eq!(buffer[(swatch, 9)].fg, crate::theme::UNUSUAL);
        history.iter_mut().rev().nth(1).unwrap().slowdown = Some(CorrelationCause::Thermal);
        let mixed = chart_buffer(&app, 54, 10, name, history, metric);
        assert!(buffer_rows(&mixed)[9].contains("slowdowns · latest · thermal limiting"));
        app.charts.overview_samples.set(Some(1));
        let clear = chart_buffer(&app, 54, 10, name, history, metric);
        assert!(!buffer_rows(&clear).join("\n").contains("slowdown"));
    }
}
