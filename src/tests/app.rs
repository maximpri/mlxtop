use crate::test_support::*;
// SPDX-License-Identifier: MIT
// Process-level behavior: diagnostics, configuration, CLI, static report,
// the interactive loop, keyboard/mouse navigation and classification.
use super::*;
use crate::tests::{
    populate_dashboard_fixture, render_app, render_view, test_app, test_app_with_sender,
};
use ratatui::backend::TestBackend;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn press(app: &mut App, codes: &[KeyCode]) {
    for code in codes {
        app.handle_key(key(*code));
    }
}

// --- diagnostics, configuration and CLI -----------------------------------

#[test]
fn diagnostics_log_escapes_newlines_and_rotates_at_the_size_limit() {
    let dir = TempDir::new("diagnostics");
    let path = dir.0.join("nested/mlxtop.log");
    let diagnostics = Diagnostics::open(path.clone(), 120).expect("log opens");
    diagnostics.log("INFO", "first", "line one\nline two\rend");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("level=INFO event=first line one\\nline two\\nend"));
    assert!(text.starts_with("ts_ms="));
    assert_eq!(text.lines().count(), 1);

    diagnostics.log("INFO", "second", &"x".repeat(200));
    diagnostics.log("WARN", "after_rotation", "fresh");
    let rotated = fs::read_to_string(path.with_extension("log.1")).unwrap();
    assert!(rotated.contains("event=second"));
    let current = fs::read_to_string(&path).unwrap();
    assert!(current.contains("event=after_rotation") && !current.contains("event=second"));

    // When the rotated name cannot be used the log is truncated in place.
    let blocked = dir.0.join("blocked.log");
    fs::create_dir_all(blocked.with_extension("log.1").join("occupied")).unwrap();
    let diagnostics = Diagnostics::open(blocked.clone(), 10).unwrap();
    diagnostics.log("INFO", "one", &"y".repeat(50));
    diagnostics.log("INFO", "two", "small");
    let text = fs::read_to_string(&blocked).unwrap();
    assert!(text.contains("event=two") && !text.contains("event=one"));

    assert!(Diagnostics::open(dir.0.join("blocked.log.1"), 10).is_none());
}

#[test]
fn diagnostics_path_prefers_override_then_platform_locations() {
    let home = Some(PathBuf::from("/home/u"));
    assert_eq!(
        diagnostics_path_from(
            Some(" /tmp/x.log ".into()),
            None,
            home.clone(),
            Platform::Linux
        ),
        Some(PathBuf::from("/tmp/x.log"))
    );
    assert_eq!(
        diagnostics_path_from(
            Some("  ".into()),
            Some("/state".into()),
            home.clone(),
            Platform::Linux
        ),
        Some(PathBuf::from("/state/mlxtop/mlxtop.log"))
    );
    assert_eq!(
        diagnostics_path_from(None, Some(" ".into()), home.clone(), Platform::Linux),
        Some(PathBuf::from("/home/u/.local/state/mlxtop/mlxtop.log"))
    );
    assert_eq!(
        diagnostics_path_from(None, None, None, Platform::Linux),
        Some(PathBuf::from("mlxtop.log"))
    );
    assert_eq!(
        diagnostics_path_from(None, Some("/state".into()), home.clone(), Platform::MacOs),
        Some(PathBuf::from("/home/u/Library/Logs/mlxtop/mlxtop.log"))
    );
    // Windows: %LOCALAPPDATA%, then the profile's AppData\Local.
    assert_eq!(
        diagnostics_path_from(
            None,
            Some("/appdata".into()),
            home.clone(),
            Platform::Windows
        ),
        Some(PathBuf::from("/appdata").join("mlxtop").join("mlxtop.log"))
    );
    assert_eq!(
        diagnostics_path_from(None, Some(" ".into()), home, Platform::Windows),
        Some(PathBuf::from("/home/u/AppData/Local/mlxtop/mlxtop.log"))
    );
    assert_eq!(
        diagnostics_path_from(None, None, None, Platform::MacOs),
        Some(PathBuf::from("mlxtop.log"))
    );
    assert!(diagnostics_path().is_some());
    assert_eq!(
        diagnostics_default_hint(Platform::Linux),
        "~/.local/state/mlxtop/mlxtop.log"
    );
    assert_eq!(
        diagnostics_default_hint(Platform::MacOs),
        "~/Library/Logs/mlxtop/mlxtop.log"
    );
}

#[test]
fn process_diagnostics_record_session_events_and_panics() {
    // The process-wide log is shared by every test; this test owns it.
    let dir = TempDir::new("process-log");
    let path = dir.0.join("mlxtop.log");
    let diagnostics = install_diagnostics(path.clone()).expect("installed");
    assert_eq!(diagnostics.path, path);
    assert!(install_diagnostics(dir.0.join("ignored.log")).is_some());
    assert!(
        !dir.0.join("ignored.log").exists(),
        "the first log stays active"
    );
    diagnostics_log("INFO", "custom_event", "detail=1");

    install_panic_hook();
    let result = panic::catch_unwind(|| panic!("hooked failure"));
    assert!(result.is_err());
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("event=session_start version="));
    assert!(text.contains("event=custom_event detail=1"));
    assert!(text.contains("event=panic message=hooked_failure location=src/tests/app.rs:"));
    assert!(init_diagnostics().is_some(), "an existing log is reused");
}

#[test]
fn panic_payloads_keep_messages_and_label_other_values() {
    assert_eq!(panic_payload(&"static"), "static");
    assert_eq!(panic_payload(&String::from("owned")), "owned");
    assert_eq!(panic_payload(&42_u8), "non-string panic payload");
}

#[test]
fn config_files_load_fall_back_and_report_parse_errors() {
    let dir = TempDir::new("config");
    assert_eq!(
        load_config_from(&dir.0.join("missing.json")),
        Config::default()
    );
    let valid = dir.write("valid.json", r#"{"interval": 5, "omx": {"port": 9000}}"#);
    let config = load_config_from(&valid);
    assert_eq!(config.interval, Some(5));
    assert_eq!(config.omx.unwrap().port, Some(9000));
    let invalid = dir.write("invalid.json", r#"{"interval": "fast"}"#);
    assert_eq!(load_config_from(&invalid), Config::default());
    assert_eq!(
        config_path_in(Some(PathBuf::from("/home/u"))),
        PathBuf::from("/home/u/.config/mlxtop/config.json")
    );
    assert_eq!(config_path_in(None), PathBuf::from("config.json"));
    assert!(config_path().ends_with("config.json"));
    let _ = load_config();
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn command_line_options_override_config_and_validate_ranges() {
    let config = Config {
        interval: Some(5),
        history: Some(600),
        ..Config::default()
    };
    let run = |interval, history, once| CliAction::Run {
        interval,
        history,
        once,
        json: false,
        record: None,
    };
    assert_eq!(parse_args(&[], &config).unwrap(), run(5, 600, false));
    // A recording is a file; replay reads one back.
    assert_eq!(
        parse_args(&args(&["--record", "/tmp/s.jsonl"]), &config).unwrap(),
        CliAction::Run {
            interval: 5,
            history: 600,
            once: false,
            json: false,
            record: Some("/tmp/s.jsonl".into()),
        }
    );
    assert!(parse_args(&args(&["--record"]), &config).is_err());
    assert_eq!(
        parse_args(&args(&["replay", "s.jsonl"]), &config).unwrap(),
        CliAction::Replay {
            inspect: false,
            path: "s.jsonl".into(),
            baselines: None,
        }
    );
    // A replay can judge against usual speeds kept across sessions.
    assert_eq!(
        parse_args(
            &args(&["replay", "s.jsonl", "--baselines", "kept.json"]),
            &config
        )
        .unwrap(),
        CliAction::Replay {
            inspect: false,
            path: "s.jsonl".into(),
            baselines: Some("kept.json".into()),
        }
    );
    assert_eq!(
        parse_args(&args(&["replay", "s.jsonl", "--baselines"]), &config)
            .unwrap_err()
            .to_string(),
        "--baselines needs the file usual speeds are kept in"
    );
    assert!(parse_args(&args(&["replay"]), &config).is_err());
    assert!(parse_args(&args(&["replay", "a", "--x"]), &config).is_err());
    assert!(matches!(
        parse_args(&args(&["replay", "--help"]), &config).unwrap(),
        CliAction::Print(_)
    ));
    assert_eq!(
        parse_args(&args(&["2", "-n", "40", "--once"]), &config).unwrap(),
        run(2, 40, true)
    );
    assert_eq!(
        parse_args(
            &args(&["--interval", "9", "--history", "50", "-1"]),
            &config
        )
        .unwrap(),
        run(9, 50, true)
    );
    assert_eq!(
        parse_args(&args(&["-i", "3"]), &Config::default()).unwrap(),
        run(3, HISTORY_DEFAULT, false)
    );
    // Out-of-range file values fall back to defaults instead of failing.
    let rejected = Config {
        interval: Some(0),
        history: Some(5),
        ..Config::default()
    };
    assert_eq!(
        parse_args(&[], &rejected).unwrap(),
        run(INTERVAL_DEFAULT, HISTORY_DEFAULT, false)
    );
    assert_eq!(
        parse_args(&args(&["-V"]), &config).unwrap(),
        CliAction::Print(format!("mlxtop {VERSION}"))
    );
    let CliAction::Print(help) = parse_args(&args(&["--help"]), &config).unwrap() else {
        panic!("help prints");
    };
    assert!(help.starts_with("Usage: mlxtop [refresh-seconds] [options]"));
    assert!(help.contains(diagnostics_default_hint(Platform::current())));
    assert!(help.contains("{/} interval"));
    for (input, error) in [
        (&["-i"][..], "missing interval"),
        (&["--history"][..], "missing history"),
        (
            &["-i", "61"][..],
            "interval must be between 1 and 60 seconds",
        ),
        (&["-n", "19"][..], "history must be between 20 and 3600"),
        (&["--bogus"][..], "unknown option: --bogus"),
        (&["1", "2"][..], "unknown option: 2"),
    ] {
        assert_eq!(
            parse_args(&args(input), &Config::default())
                .unwrap_err()
                .to_string(),
            error
        );
    }
    assert!(parse_args(&args(&["fast"]), &Config::default()).is_err());
    assert!(help_text(Platform::MacOs).contains("~/Library/Logs/mlxtop/mlxtop.log"));
}

#[test]
fn json_and_the_stream_sample_at_the_dashboards_interval_and_check_the_schema() {
    let config = Config {
        interval: Some(5),
        history: Some(600),
        ..Config::default()
    };
    // --json is the static report as JSON: it implies --once.
    for input in [
        &["--json"][..],
        &["--once", "--json"],
        &["-1", "--json", "--schema", "1"],
    ] {
        assert_eq!(
            parse_args(&args(input), &config).unwrap(),
            CliAction::Run {
                interval: 5,
                history: 600,
                once: true,
                json: true,
                record: None,
            },
            "{input:?}"
        );
    }
    // The stream samples at the dashboard's interval: the config's, unless
    // one is given.
    let stream = |interval, record: Option<&str>| CliAction::Stream {
        interval,
        history: 600,
        record: record.map(Into::into),
    };
    assert_eq!(
        parse_args(&args(&["stream"]), &config).unwrap(),
        stream(5, None)
    );
    assert_eq!(
        parse_args(
            &args(&["stream", "-i", "2", "--schema", "1", "--json"]),
            &config
        )
        .unwrap(),
        stream(2, None)
    );
    assert_eq!(
        parse_args(&args(&["stream", "--record", "s.jsonl"]), &config).unwrap(),
        stream(5, Some("s.jsonl"))
    );
    assert!(matches!(
        parse_args(&args(&["stream", "--help"]), &config).unwrap(),
        CliAction::Print(_)
    ));
    for (input, error) in [
        (
            &["stream", "--once"][..],
            "stream cannot be combined with --once",
        ),
        (
            &["stream", "-i", "0"][..],
            "interval must be between 1 and 60 seconds",
        ),
        (
            &["stream", "--schema", "2"][..],
            "unsupported JSON schema 2: this mlxtop writes schema 1",
        ),
        (
            &["--json", "--schema", "7"][..],
            "unsupported JSON schema 7: this mlxtop writes schema 1",
        ),
        (
            &["--schema", "1"][..],
            "--schema goes with --json or stream",
        ),
        (
            &["--once", "--schema", "x"][..],
            "schema must be a whole number (got \"x\")",
        ),
        (&["stream", "--schema"][..], "missing schema"),
        (
            &["doctor", "--json"][..],
            "doctor cannot be combined with --json",
        ),
        (&["--once", "stream"][..], "unknown option: stream"),
    ] {
        assert_eq!(
            parse_args(&args(input), &config).unwrap_err().to_string(),
            error,
            "{input:?}"
        );
    }
    let help = help_text(Platform::MacOs);
    for words in [
        "mlxtop stream [--interval N] [--schema 1]",
        "--json            static report as one line of JSON (schema 1, experimental)",
        "--schema N",
    ] {
        assert!(help.contains(words), "help lacks {words}");
    }
}

// --- static report ----------------------------------------------------------

fn report(sample: &Sample, platform: Platform) -> String {
    let mut out = Vec::new();
    write_static(&mut out, sample, 2, Thresholds::default(), platform).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn static_report_paging_includes_file_paging_and_whether_it_counts() {
    let mib = 1024 * 1024;
    let mut sample = Sample {
        swap_available: true,
        swap_total: 0,
        page_in: 900 * mib,
        page_out: mib,
        availability: Some(40),
        pressure: "GREEN".into(),
        ..Sample::default()
    };
    let paging = |sample: &Sample| {
        report(sample, Platform::MacOs)
            .lines()
            .find(|line| line.starts_with("PAGING"))
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        paging(&sample),
        "PAGING       SWAP 0 B · not allocated · in 900.0 MiB/s · out 1.0 MiB/s · \
         file in 900.0 MiB/s · out 1.0 MiB/s · memory not tight"
    );
    sample.availability = Some(8);
    assert!(paging(&sample).ends_with("memory tight"));
    sample.page_in = 0;
    sample.page_out = 0;
    assert_eq!(
        paging(&sample),
        "PAGING       SWAP 0 B · not allocated · in 0 B/s · out 0 B/s"
    );
}

#[test]
fn static_report_names_the_hosted_engine_instead_of_mlx_readings() {
    let sample = Sample {
        llm_provider: "oMLX".into(),
        llm_engine: Some("Splash".into()),
        llm_status: "untracked".into(),
        llm_model: "Qwen3.8-27B-oQ4e-mtp".into(),
        ..Sample::default()
    };
    let text = report(&sample, Platform::MacOs);
    assert!(
        text.contains("LLM          oMLX · Splash · untracked · "),
        "{text}"
    );
    assert!(text.contains("ENGINE       Splash under oMLX · engine status is private to oMLX"));
    assert!(!text.contains("MLX          version"));
}

#[test]
fn static_report_lists_memory_paging_runtime_and_diagnosis() {
    let mut sample = Sample {
        impact: "LLM READY".into(),
        grade: "HEALTHY".into(),
        pressure: "GREEN".into(),
        total_memory: 32 * 1024 * MIB,
        resident_memory: Some(16 * 1024 * MIB),
        swap_available: true,
        swap_total: 4 * 1024 * MIB,
        swap_used: 1024 * MIB,
        swap_in: 2048,
        thermal: "no warning".into(),
        llm_count: 1,
        llm_provider: "oMLX".into(),
        llm_status: "ready".into(),
        llm_source: TelemetrySource::Live,
        llm_model: "qwen".into(),
        llm_active_requests: Some(1),
        llm_prompt_tokens: Some(1200),
        llm_output_tokens: Some(30),
        llm_requests: vec![domain::RequestUsage {
            provider: "oMLX".into(),
            model: "qwen".into(),
            id: "req-1".into(),
            prompt: 1200,
            cached: Some(600),
            output: Some(30),
            output_tps: Some(20.0),
            completed: true,
            queued: false,
            prefilled: None,
            idle_for: None,
            ttft_ms: Some(150),
            observed_at: None,
            tools: None,
            ..domain::RequestUsage::default()
        }],
        process_memory: Some(process_memory::Reading {
            pid: 42,
            started: 1,
            resident: 2 * 1024 * MIB,
            footprint: 3 * 1024 * MIB,
            peak: 4 * 1024 * MIB,
            disk_read: Some(0),
            disk_written: Some(0),
            at: Instant::now(),
        }),
        process_memory_growth: Some(1024),
        metal: MetalTelemetry {
            device_name: Some("Apple M3".into()),
            gpu_cores: Some(10),
            renderer_util: Some(40),
            ..MetalTelemetry::default()
        },
        gpu_util: Some(45),
        correlation: CorrelationInsight {
            summary: "GEN 20.0 tok/s".into(),
            details: "no factor".into(),
            ..CorrelationInsight::default()
        },
        ..Sample::default()
    };
    sample.mlx.version = Some("0.29".into());
    sample.llm_details = Some("remote API · context capacity 8192 tokens".into());
    let text = report(&sample, Platform::MacOs);
    assert!(text.starts_with("mlxtop · static report (2s sample)\n\n"));
    assert!(text.contains("SIGNAL       LLM READY · HEALTHY"));
    assert!(text.contains("MEMORY       16.0 GiB resident / 32.0 GiB total"));
    assert!(text.contains("PAGING       1.0 GiB / 4.0 GiB · 25% used · in 2.0 KiB/s · out 0 B/s"));
    // The chip's peak bandwidth follows its cores.
    assert!(text.contains("METAL        Apple M3 · 10 cores · 100 GB/s · GPU 45% · renderer 40%"));
    assert!(text.contains("LLM          oMLX · ready"));
    assert!(text.contains("PROVIDER     remote API · context capacity 8192 tokens"));
    assert!(text.contains("active 1"));
    assert!(text.contains("TOKENS       prompt 1.2k · out 30"));
    assert!(text.contains("REQUEST      "));
    assert!(text.contains("PROCESS OS   pid 42 · footprint 3.0 GiB · lifetime peak 4.0 GiB"));
    assert!(text.contains("growth +1.0 KiB/s"));
    assert!(text.contains("MLX          version 0.29"));
    assert!(text.contains("SLOWDOWN      GEN 20.0 tok/s"));
    assert!(text.contains("UNUSUAL       no factor"));
    assert!(text.contains("DIAGNOSIS    "));

    let linux = report(&sample, Platform::Linux);
    assert!(linux.contains("GPU          no NVIDIA or AMD counters"));
    assert!(!linux.contains("METAL"));
}

#[test]
fn the_static_report_carries_the_prefill_progress() {
    let sample = Sample {
        llm_generation_tps: Some(105.0),
        llm_generation_tps_live: true,
        llm_prefill_tps: Some(4100.0),
        llm_prefill_tps_live: true,
        llm_prefill_tokens_done: Some(40960),
        llm_prefill_tokens_expected: Some(61455),
        ..Sample::default()
    };
    let text = report(&sample, Platform::MacOs);
    assert!(
        text.contains("prefill 4100.0 tok/s · 41.0k / 61.5k · 66%"),
        "{text}"
    );
    // An idle prefill gauge is not progress.
    let idle = Sample {
        llm_prefill_tokens_done: Some(0),
        llm_prefill_tokens_expected: Some(0),
        ..Sample::default()
    };
    assert!(
        report(&idle, Platform::MacOs).contains("SERVING      gen — · prefill — · active —"),
        "progress needs a target, and an idle gauge has none"
    );
}

#[test]
fn static_report_marks_missing_swap_and_unknown_hardware() {
    let empty = report(&Sample::default(), Platform::MacOs);
    assert!(empty.contains("PAGING       —"));
    assert!(empty.contains("METAL        unavailable · — cores · GPU — "));
    // An unknown chip has no bandwidth to show, not a zero.
    assert!(!empty.contains("GB/s"));
    assert!(empty.contains("MEMORY       — resident"));
    assert!(empty.contains("MLX          version — · active —"));
    assert!(!empty.contains("SLOWDOWN  "));
    assert!(!empty.contains("PROCESS OS"));
    let unallocated = Sample {
        swap_available: true,
        ..Sample::default()
    };
    assert!(report(&unallocated, Platform::Linux).contains("PAGING       SWAP 0 B · not allocated"));
    if cfg!(any(target_os = "linux", target_os = "windows")) {
        let nvidia = Sample {
            gpus: gpu::parse("0, GPU-1, RTX, 50, 1000, 2000, 60\n"),
            ..Sample::default()
        };
        assert!(report(&nvidia, Platform::Linux).contains("RTX"));
    }
}

#[test]
fn static_report_propagates_write_failures() {
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("closed"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let error = write_static(
        &mut Broken,
        &Sample::default(),
        1,
        Thresholds::default(),
        Platform::Linux,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "closed");
}

#[test]
fn once_mode_samples_twice_and_reports_measured_rates() {
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(linux_host()),
        Platform::Linux,
        None,
    );
    let mut out = Vec::new();
    run_once(&mut collector, Duration::ZERO, false, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("mlxtop · static report (0s sample)"));
    assert!(text.contains("PRESSURE     "));
    assert!(text.contains("PAGING       976.6 MiB / 3.8 GiB · 25% used · in "));
    assert!(
        !text.contains("in 0 B/s"),
        "the second sample measures paging"
    );
    assert!(text.contains("RUNTIME      thermal 72°C measured · LLM 1"));
}

#[test]
fn terminal_bell_writes_bel_and_flushes() {
    let mut out = Vec::new();
    write_terminal_bell(&mut out);
    assert_eq!(out, b"\x07");
    let mut guard = TerminalGuard::new();
    assert!(guard.active);
    guard.disarm();
    assert!(!guard.active);
}

// --- interactive loop -------------------------------------------------------

#[test]
fn interactive_loop_draws_dispatches_input_and_stops_on_quit() {
    let (mut app, views) = test_app_with_sender(0);
    let mut view = empty_view();
    view.current.updated = "09:30:00".into();
    views.send(view).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let mut script = VecDeque::from([
        None,
        Some(Event::Resize(100, 30)),
        Some(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        })),
        Some(Event::Key(key(KeyCode::Char('2')))),
        Some(Event::Key(key(KeyCode::Char('q')))),
    ]);
    let mut timeouts = Vec::new();
    run_app(&mut terminal, &mut app, &mut |timeout| {
        timeouts.push(timeout);
        Ok(script
            .pop_front()
            .expect("loop stops before the script ends"))
    })
    .unwrap();
    assert!(app.quit);
    assert_eq!(app.tab, 1);
    assert_eq!(app.collector.current.updated, "09:30:00");
    assert_eq!(timeouts.len(), 5);
    assert!(timeouts
        .iter()
        .all(|timeout| *timeout == Duration::from_millis(100)));
    let screen = format!("{:?}", terminal.backend().buffer());
    assert!(screen.contains("Processes"));
}

#[test]
fn interactive_loop_returns_input_errors() {
    let mut app = test_app(0);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let error = run_app(&mut terminal, &mut app, &mut |_| {
        Err(io::Error::other("tty closed"))
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "tty closed");
    assert!(!app.quit);
}

#[test]
fn terminal_events_time_out_without_input() {
    // Without a terminal the poll either times out or reports an error; it
    // must never block past the timeout.
    let started = Instant::now();
    let _ = next_terminal_event(Duration::from_millis(1));
    assert!(started.elapsed() < Duration::from_secs(5));
}

// --- keyboard and mouse -------------------------------------------------------

#[test]
fn help_overlay_swallows_keys_until_dismissed() {
    let mut app = test_app(0);
    press(&mut app, &[KeyCode::Char('?')]);
    assert!(app.help);
    // Other keys wait until help closes; q quits, as help says it does
    // (`q_quits_while_help_is_open`).
    press(&mut app, &[KeyCode::Char('2'), KeyCode::Char('r')]);
    assert!(app.help && !app.quit && app.tab == 0 && !app.reset_prompt);
    press(&mut app, &[KeyCode::Esc]);
    assert!(!app.help);
    press(&mut app, &[KeyCode::Char('h')]);
    press(&mut app, &[KeyCode::Char('h')]);
    assert!(!app.help);
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Char('q'),
        KeyModifiers::NONE,
        KeyEventKind::Release,
    ));
    assert!(!app.quit, "key releases are ignored");
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.quit);
}

#[test]
fn ctrl_c_quits_while_help_is_open() {
    let mut app = test_app(0);
    press(&mut app, &[KeyCode::Char('?')]);
    assert!(app.help);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.quit);
}

/// Help lists `q / Ctrl-C quit`: q quits from it as from any view.
#[test]
fn q_quits_while_help_is_open() {
    let mut app = test_app(0);
    press(&mut app, &[KeyCode::Char('?')]);
    assert!(app.help);
    press(&mut app, &[KeyCode::Char('q')]);
    assert!(app.quit);
}

/// Caps Lock or Shift: Q quits as q does, on every view and overlay, but
/// is a letter where text is typed.
#[test]
fn capital_q_quits_except_where_text_is_typed() {
    let shifted = KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT);
    for opened in [
        vec![],
        vec![KeyCode::Char('?')],
        vec![KeyCode::Char('d')],
        vec![KeyCode::Char('u')],
        vec![KeyCode::Char('2')],
        vec![KeyCode::Char('3')],
        vec![KeyCode::Char('4')],
        vec![KeyCode::Char('5')],
        vec![KeyCode::Enter],
    ] {
        let mut app = test_app(0);
        press(&mut app, &opened);
        app.handle_key(shifted);
        assert!(app.quit, "after {opened:?}");
    }
    // Esc's prompt takes Q as its answer too.
    let mut app = test_app(0);
    press(&mut app, &[KeyCode::Esc]);
    app.handle_key(shifted);
    assert!(app.quit);
    // The process filter is typed: Q is a letter of it.
    let mut app = test_app(1);
    press(&mut app, &[KeyCode::Char('/')]);
    assert!(app.top_filtering);
    app.handle_key(shifted);
    assert!(!app.quit);
    assert_eq!(app.top_filter, "Q");
}

/// With a Ukrainian layout active the D key types в: it still opens
/// Diagnostics, and the other letter shortcuts act by key position. Typed
/// text keeps the letters.
#[test]
fn shortcuts_work_on_a_cyrillic_keyboard_layout() {
    let mut app = test_app(0);
    press(&mut app, &[KeyCode::Char('в')]);
    assert!(app.diagnostics_open);
    press(&mut app, &[KeyCode::Char('в')]);
    assert!(!app.diagnostics_open);
    press(&mut app, &[KeyCode::Char('г')]);
    assert!(app.summary_open);

    let mut app = test_app(0);
    press(&mut app, &[KeyCode::Char('о')]);
    assert_eq!(app.tab, 2, "j opens the Journal");

    let mut app = test_app(0);
    app.handle_key(KeyEvent::new(KeyCode::Char('Й'), KeyModifiers::SHIFT));
    assert!(app.quit, "Shift and Caps Lock quit as Q does");

    let mut app = test_app(1);
    press(
        &mut app,
        &[KeyCode::Char('/'), KeyCode::Char('й'), KeyCode::Char('в')],
    );
    assert!(app.top_filtering);
    assert_eq!(app.top_filter, "йв");
    assert!(!app.quit);
}

fn process(pid: u32, name: &str, rss: u64, cpu: f64) -> LlmProcess {
    LlmProcess {
        pid,
        name: name.into(),
        command: format!("/usr/bin/{name} --serve"),
        rss,
        cpu,
        memory_percent: None,
        state: "S".into(),
        pageins: None,
        pagein_rate: None,
        footprint: None,
        gpu_time_ns: None,
        gpu_percent: None,
    }
}

#[test]
fn process_view_keys_select_sort_and_filter() {
    let mut app = test_app(1);
    app.collector.current.llm_processes = vec![
        process(30, "beta", 300, 1.0),
        process(10, "Alpha", 100, 9.0),
        process(20, "gamma", 200, 5.0),
    ];
    let names = |app: &App| {
        app.filtered_llm_processes()
            .into_iter()
            .map(|process| process.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&app), ["beta", "gamma", "Alpha"], "RSS first");
    press(&mut app, &[KeyCode::End]);
    assert_eq!(app.top_selected, 2);
    press(&mut app, &[KeyCode::Up, KeyCode::PageUp]);
    assert_eq!(app.top_selected, 0);
    press(&mut app, &[KeyCode::Down, KeyCode::PageDown]);
    assert_eq!(app.top_selected, 11);
    press(&mut app, &[KeyCode::Home]);
    assert_eq!(app.top_selected, 0);
    press(&mut app, &[KeyCode::Char('s')]);
    assert_eq!(app.top_sort, TopSort::Cpu);
    assert_eq!(names(&app), ["Alpha", "gamma", "beta"]);
    press(&mut app, &[KeyCode::Char('s')]);
    assert_eq!(names(&app), ["Alpha", "gamma", "beta"], "PID order");
    assert_eq!(app.top_sort.label(), "PID");
    press(&mut app, &[KeyCode::Char('s')]);
    assert_eq!(app.top_sort.label(), "NAME");
    assert_eq!(names(&app), ["Alpha", "beta", "gamma"]);
    let sorted = render_app(&app, 120, 32);
    assert!(sorted.contains("NAME"));

    press(&mut app, &[KeyCode::Char('/')]);
    assert!(app.top_filtering);
    let typing = render_app(&app, 120, 32);
    assert!(typing.contains("Enter/Esc finish"), "{typing}");
    press(
        &mut app,
        &[
            KeyCode::Char('g'),
            KeyCode::Char('x'),
            KeyCode::Backspace,
            KeyCode::F(1),
        ],
    );
    app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT));
    assert_eq!(app.top_filter, "g");
    assert_eq!(names(&app), ["gamma"]);
    press(&mut app, &[KeyCode::Enter]);
    assert!(!app.top_filtering);
    press(
        &mut app,
        &[KeyCode::Char('f'), KeyCode::Esc, KeyCode::Char('c')],
    );
    assert!(app.top_filter.is_empty());
    assert_eq!(names(&app).len(), 3);
    // Tab leaves an in-progress filter and switches views.
    press(&mut app, &[KeyCode::Char('f'), KeyCode::Tab]);
    assert!(!app.top_filtering);
    assert_eq!(app.tab, 2);
    press(&mut app, &[KeyCode::BackTab]);
    assert_eq!(app.tab, 1);
}

#[test]
fn journal_keys_scroll_newest_first_and_cycle_filters() {
    let mut app = test_app(2);
    for index in 0..30 {
        let kind = if index % 2 == 0 {
            EventKind::Paging
        } else {
            EventKind::Gpu
        };
        app.collector.signals.push_back(SignalEvent {
            time: format!("10:00:{index:02}"),
            recorded_at: SystemTime::now(),
            kind,
            state: if kind == EventKind::Paging {
                "PAGING"
            } else {
                "GPU"
            }
            .into(),
            summary: format!("event {index}"),
            tone: Tone::Yellow,
            preview: true,
            conversation: None,
            request: None,
        });
    }
    press(&mut app, &[KeyCode::Down, KeyCode::PageDown]);
    assert_eq!(app.journal_scroll, 11);
    press(&mut app, &[KeyCode::Up, KeyCode::PageUp]);
    assert_eq!(app.journal_scroll, 0);
    press(&mut app, &[KeyCode::End]);
    assert_eq!(app.journal_scroll, 29);
    let oldest = render_app(&app, 120, 30);
    assert!(oldest.contains("│  event 0"));
    assert!(
        !oldest.contains("│  event 29"),
        "only the header names the latest"
    );
    press(&mut app, &[KeyCode::Home]);
    let newest = render_app(&app, 120, 30);
    assert!(newest.contains("journal"));
    assert!(newest.contains("latest") && newest.contains("of 30 events"));
    assert!(!newest.contains("◆ journal"));
    assert!(
        !newest.contains("SCOPE"),
        "no description of the journal itself"
    );
    assert!(newest.contains("journal  ALL · 1–"));
    assert!(newest.contains("of 30"));

    let mut seen = Vec::new();
    for _ in 0..7 {
        press(&mut app, &[KeyCode::Char('f')]);
        seen.push(app.journal_filter.label());
    }
    assert_eq!(
        seen,
        ["LLM", "PRESSURE", "PAGING", "GPU", "THERMAL", "SYSTEM", "ALL"]
    );
    let mut back = Vec::new();
    for _ in 0..7 {
        press(&mut app, &[KeyCode::Char('[')]);
        back.push(app.journal_filter.label());
    }
    assert_eq!(
        back,
        ["SYSTEM", "THERMAL", "GPU", "PAGING", "PRESSURE", "LLM", "ALL"]
    );
    press(
        &mut app,
        &[KeyCode::Char(']'), KeyCode::Char(']'), KeyCode::Char(']')],
    );
    assert_eq!(app.journal_filter, JournalFilter::Paging);
    let paging = render_app(&app, 120, 30);
    assert!(paging.contains("journal  PAGING · 15 of 30 events"));
    assert!(paging.contains("│  event 28") && !paging.contains("event 29"));
    press(&mut app, &[KeyCode::Char(']')]);
    assert_eq!(app.filtered_journal_events().len(), 15, "GPU events");
    press(&mut app, &[KeyCode::Char(']')]);
    let thermal = render_app(&app, 120, 30);
    assert!(thermal.contains("No events yet."));
    assert!(thermal.contains("journal  THERMAL · 0 of 30 events"));
    assert!(
        !thermal.contains("age —"),
        "no placeholder age without an event"
    );
    // Unhandled journal keys fall through to global navigation.
    press(&mut app, &[KeyCode::Char('1')]);
    assert_eq!(app.tab, 0);
}

#[test]
fn global_keys_pause_resize_interval_switch_tabs_and_reset() {
    let (commands, command_receiver) = mpsc::channel();
    let (_views_sender, views) = mpsc::channel();
    let mut app = test_app(1);
    app.sampler = Sampler {
        commands,
        views,
        latest_view: Default::default(),
        handle: None,
        progress: Default::default(),
    };
    press(&mut app, &[KeyCode::Char('p')]);
    assert!(app.paused);
    let paused = render_app(&app, 120, 32);
    assert!(paused.contains("PAUSED"), "{paused}");
    press(&mut app, &[KeyCode::Char(' ')]);
    assert!(!app.paused);
    press(
        &mut app,
        &[KeyCode::Char('}'), KeyCode::Char('}'), KeyCode::Char('{')],
    );
    assert_eq!(app.interval, Duration::from_secs(2));
    for _ in 0..70 {
        press(&mut app, &[KeyCode::Char('}')]);
    }
    assert_eq!(app.interval, Duration::from_secs(60), "interval is capped");
    for _ in 0..70 {
        press(&mut app, &[KeyCode::Char('{')]);
    }
    assert_eq!(app.interval, Duration::from_secs(1), "and floored");
    let sent: Vec<_> = command_receiver.try_iter().collect();
    assert!(matches!(sent[0], SamplerCommand::SetPaused(true)));
    assert!(matches!(sent[1], SamplerCommand::SetPaused(false)));
    assert!(matches!(sent[2], SamplerCommand::SetInterval(d) if d == Duration::from_secs(2)));

    press(&mut app, &[KeyCode::Char('j')]);
    assert_eq!(app.tab, 2);
    press(&mut app, &[KeyCode::Char('o')]);
    assert_eq!(app.tab, 0);
    press(&mut app, &[KeyCode::Char('3')]);
    assert_eq!(app.tab, 2);
    press(&mut app, &[KeyCode::Char('t')]);
    assert_eq!(app.tab, 1);
    press(&mut app, &[KeyCode::Right]);
    assert_eq!(app.tab, 2);
    press(&mut app, &[KeyCode::Left]);
    assert_eq!(app.tab, 1);
    press(&mut app, &[KeyCode::Char('x')]);
    assert_eq!(app.tab, 1, "unbound keys do nothing");

    app.journal_filter = JournalFilter::Gpu;
    app.alert = Some(ActiveAlert {
        state: "HEAVY PAGING".into(),
        summary: "swap".into(),
        time: "now".into(),
    });
    // r asks first; nothing is cleared until y answers it.
    press(&mut app, &[KeyCode::Char('r')]);
    assert!(app.reset_prompt && app.alert.is_some());
    assert_eq!(app.journal_filter, JournalFilter::Gpu);
    press(&mut app, &[KeyCode::Char('y')]);
    assert!(!app.reset_prompt);
    assert!(app.alert.is_none());
    assert_eq!(app.journal_filter, JournalFilter::All);
    assert!(matches!(
        command_receiver.try_iter().last(),
        Some(SamplerCommand::Reset)
    ));
    press(&mut app, &[KeyCode::Char('a')]);
    press(&mut app, &[KeyCode::Esc]);
    assert!(
        app.quit_prompt && !app.quit,
        "Esc asks before discarding history"
    );
    press(&mut app, &[KeyCode::Char('y')]);
    assert!(app.quit);
}

#[test]
fn esc_asks_before_quitting_and_any_other_key_stays() {
    let mut app = test_app(0);
    press(&mut app, &[KeyCode::Esc]);
    assert!(app.quit_prompt && !app.quit);
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen = format!("{:?}", terminal.backend().buffer());
    assert!(screen.contains("quit mlxtop?"), "the prompt is drawn");
    // Esc again, or any other key, cancels and is not acted on.
    press(&mut app, &[KeyCode::Esc]);
    assert!(!app.quit_prompt && !app.quit);
    press(&mut app, &[KeyCode::Esc, KeyCode::Char('2')]);
    assert!(
        !app.quit && app.tab == 0,
        "the cancelling key does nothing else"
    );
    for confirm in [KeyCode::Char('q'), KeyCode::Char('y'), KeyCode::Enter] {
        let mut app = test_app(0);
        press(&mut app, &[KeyCode::Esc, confirm]);
        assert!(app.quit, "{confirm:?} confirms");
    }
    // q alone still quits straight away, as in htop.
    let mut app = test_app(2);
    press(&mut app, &[KeyCode::Char('q')]);
    assert!(app.quit);
}

#[test]
fn overview_keys_scroll_requests_zoom_and_cycle_expanded_charts() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    render_app(&app, 160, 48);
    let last = app.collector.request_history.len().saturating_sub(1);
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(app.charts.focused, Chart::Prompt);
    assert_eq!(app.request_scroll, 1.min(last));
    app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert_eq!(app.request_scroll, 0);
    press(&mut app, &[KeyCode::PageDown]);
    assert_eq!(app.request_scroll, 10.min(last));
    press(&mut app, &[KeyCode::PageUp]);
    assert_eq!(app.request_scroll, 0);
    press(&mut app, &[KeyCode::End]);
    assert_eq!(app.request_scroll, last);
    press(&mut app, &[KeyCode::Home]);
    assert_eq!(app.request_scroll, 0);

    press(&mut app, &[KeyCode::Char('+'), KeyCode::Char('=')]);
    assert_eq!(app.charts.zoom(Chart::Prompt), 4);
    press(&mut app, &[KeyCode::Char('-')]);
    assert_eq!(app.charts.zoom(Chart::Prompt), 2);
    press(&mut app, &[KeyCode::Char('0')]);
    assert_eq!(app.charts.zoom(Chart::Prompt), 1);

    press(&mut app, &[KeyCode::Enter]);
    assert!(app.charts.expanded);
    let mut visited = vec![app.charts.focused];
    for _ in 0..12 {
        press(&mut app, &[KeyCode::Right]);
        let screen = render_app(&app, 160, 48);
        assert!(!screen.is_empty());
        visited.push(app.charts.focused);
    }
    for chart in [
        Chart::Prompt,
        Chart::Generation,
        Chart::Prefill,
        Chart::Cache,
        Chart::Memory,
        Chart::Paging,
    ] {
        assert!(visited.contains(&chart), "{chart:?} is reachable");
    }
    press(&mut app, &[KeyCode::Up]);
    press(&mut app, &[KeyCode::Esc]);
    assert!(!app.charts.expanded && !app.quit);
    press(&mut app, &[KeyCode::Char('[')]);
    assert_eq!(app.gpu_selected, 0);
    press(&mut app, &[KeyCode::Char('q')]);
    assert!(app.quit, "other keys fall through to global handling");
}

#[test]
fn expanded_charts_render_each_metric_with_its_own_title() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    app.charts.expanded = true;
    for (chart, text) in [
        (Chart::Prompt, "PROMPT"),
        (Chart::Generation, "GENERATION"),
        (Chart::Prefill, "PREFILL"),
        (Chart::Cache, "CACHE"),
        (Chart::Gpu, "GPU"),
        (Chart::Memory, "MEMORY"),
        (Chart::Paging, "SWAP"),
        (Chart::FileIo, "FILE I/O"),
        (Chart::Queue, "QUEUE"),
        (Chart::Latency, "FIRST TOKEN"),
    ] {
        app.charts.focused = chart;
        let screen = render_app(&app, 140, 40).to_uppercase();
        assert!(screen.contains(text), "{chart:?} shows {text}");
    }
}

#[test]
fn mouse_focus_expand_and_zoom_follow_the_chart_under_the_pointer() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    render_app(&app, 160, 48);
    let (chart, area) = app
        .charts
        .regions
        .borrow()
        .iter()
        .copied()
        .find(|(chart, _)| *chart != Chart::Prompt)
        .unwrap();
    let mouse = |kind| MouseEvent {
        kind,
        column: area.x + 1,
        row: area.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right)));
    assert_eq!(app.charts.focused, chart);
    assert!(app.charts.expanded);
    app.handle_mouse(mouse(MouseEventKind::ScrollUp));
    assert_eq!(app.charts.zoom(chart), 2);
    app.handle_mouse(mouse(MouseEventKind::ScrollDown));
    assert_eq!(app.charts.zoom(chart), 1);
    app.handle_mouse(mouse(MouseEventKind::Moved));
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right)));
    assert!(!app.charts.expanded);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        app.charts.focused, chart,
        "clicks outside charts are ignored"
    );
    app.tab = 1;
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right)));
    assert!(!app.charts.expanded, "only the overview has charts");
}

#[test]
fn double_click_enlarges_and_restores_a_chart() {
    let mut app = test_app(0);
    populate_dashboard_fixture(&mut app);
    render_app(&app, 160, 48);
    let regions = app.charts.regions.borrow().clone();
    let (chart, area) = regions
        .iter()
        .copied()
        .find(|(chart, _)| *chart != Chart::Prompt)
        .unwrap();
    let (other, other_area) = regions
        .iter()
        .copied()
        .find(|(c, _)| *c != chart && *c != Chart::Prompt)
        .unwrap();
    let click = |app: &mut App, area: Rect| {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x + 1,
            row: area.y + 1,
            modifiers: KeyModifiers::NONE,
        })
    };
    click(&mut app, area);
    assert!(!app.charts.expanded, "one click only selects");
    click(&mut app, other_area);
    assert_eq!(app.charts.focused, other);
    assert!(
        !app.charts.expanded,
        "clicks on two charts are not a double click"
    );
    click(&mut app, area);
    click(&mut app, area);
    assert!(app.charts.expanded && app.charts.focused == chart);
    render_app(&app, 160, 48);
    let expanded = app
        .charts
        .regions
        .borrow()
        .iter()
        .find(|(c, _)| *c == chart)
        .unwrap()
        .1;
    click(&mut app, expanded);
    click(&mut app, expanded);
    assert!(!app.charts.expanded, "a second double click restores it");
    click(&mut app, area);
    assert!(!app.charts.expanded, "a third click starts a new pair");
}

#[test]
fn help_and_controls_describe_the_active_view() {
    for (tab, text) in [
        (0, "PgUp / PgDn     move by ten requests"),
        (1, "s               cycle RSS / CPU / PID / name sort"),
        (2, "f / [ / ]       cycle event filters"),
    ] {
        let mut app = test_app(tab);
        app.help = true;
        let screen = render_app(&app, 140, 40);
        assert!(screen.contains("help"));
        assert!(screen.contains(text), "tab {tab}: {text}");
    }
    let journal = render_app(&test_app(2), 140, 40);
    assert!(journal.contains("filter"));
    assert!(journal.contains("Journal"));
    let mut small = test_app(0);
    small.help = true;
    assert!(render_app(&small, 80, 24).contains("help"));
}

#[test]
fn tiny_terminals_get_the_digest_and_narrow_alerts_are_skipped() {
    // No refusal: the verdict and what the host has, and on the last row
    // the keys and the size the charts need.
    let screen = render_app(&test_app(0), 60, 20);
    assert!(!screen.contains("needs at least"), "{screen}");
    assert!(screen.contains("Collecting system baseline"), "{screen}");
    assert!(
        screen.contains("q quit · Space pause · charts from 72×22"),
        "{screen}"
    );
    let mut app = test_app(0);
    app.alert = Some(ActiveAlert {
        state: "MEMORY BOTTLENECK".into(),
        summary: "critical".into(),
        time: "now".into(),
    });
    let narrow = render_view(19, 5, |frame| app.draw_alert_banner(frame, frame.area()));
    assert!(!narrow.contains("MEMORY BOTTLENECK"));
    let flat = render_view(40, 1, |frame| {
        app.draw_alert_banner(frame, Rect::new(0, 0, 40, 0))
    });
    assert!(!flat.contains("MEMORY"));
    app.alert = None;
    let none = render_view(40, 3, |frame| app.draw_alert_banner(frame, frame.area()));
    assert!(!none.contains('⚠'));
}

// --- labels, classification and correlation --------------------------------

#[test]
fn enum_labels_and_tones_are_stable() {
    assert_eq!(TelemetrySource::Report.label(), "reported usage");
    assert_eq!(TopSort::Name.next(), TopSort::Rss);
    for (cause, label, tone) in [
        (CorrelationCause::None, "nothing else unusual", Tone::Muted),
        (CorrelationCause::Paging, "paging", Tone::Red),
        (
            CorrelationCause::Compression,
            "compression churn",
            Tone::Yellow,
        ),
        (
            CorrelationCause::MemoryPressure,
            "memory pressure",
            Tone::Red,
        ),
        (CorrelationCause::Thermal, "thermal limiting", Tone::Red),
        (
            CorrelationCause::MetalMemory,
            "Metal memory pressure",
            Tone::Yellow,
        ),
        (CorrelationCause::Queueing, "queueing", Tone::Yellow),
        (CorrelationCause::Cpu, "runtime CPU", Tone::Yellow),
        (CorrelationCause::GpuIdle, "GPU underused", Tone::Yellow),
        (
            CorrelationCause::ModelMemory,
            "model memory growth",
            Tone::Yellow,
        ),
    ] {
        assert_eq!(cause.label(), label);
        assert_eq!(cause.tone(), tone);
    }
    let insight = |direction, cause| CorrelationInsight {
        direction,
        cause,
        ..CorrelationInsight::default()
    };
    assert_eq!(
        insight(ThroughputDirection::Flat, CorrelationCause::Paging).tone(),
        Tone::Red
    );
    assert_eq!(
        insight(ThroughputDirection::Down, CorrelationCause::Queueing).tone(),
        Tone::Yellow
    );
    for (filter, kind) in [
        (JournalFilter::All, EventKind::Queue),
        (JournalFilter::Llm, EventKind::Queue),
        (JournalFilter::Pressure, EventKind::Pressure),
        (JournalFilter::Gpu, EventKind::Gpu),
        (JournalFilter::Thermal, EventKind::Thermal),
        (JournalFilter::System, EventKind::System),
    ] {
        assert!(filter.matches(kind));
    }
    assert!(!JournalFilter::System.matches(EventKind::Llm));
    for status in ["error", "unknown-state"] {
        assert_ne!(llm_status_tone(status), Tone::Green);
    }
    assert_eq!(llm_status_tone("error"), Tone::Red);
}

fn measured(pressure: &str) -> Sample {
    Sample {
        total_memory: 16 * 1024 * MIB,
        availability: Some(50),
        pressure: pressure.into(),
        vm_available: true,
        swap_available: true,
        rate_ready: true,
        thermal: "no warning".into(),
        largest_consumer: Some("Xcode".into()),
        ..Sample::default()
    }
}

fn classified(mut sample: Sample) -> Sample {
    classify(&mut sample, None, Thresholds::default());
    sample
}

#[test]
fn classification_ranks_memory_paging_and_thermal_conditions() {
    let critical = classified(measured("RED"));
    assert_eq!(
        (
            critical.impact.as_str(),
            critical.grade.as_str(),
            critical.health
        ),
        ("MEMORY BOTTLENECK", "CRITICAL", Some(10))
    );
    assert!(signal_summary(&critical).starts_with("native pressure critical"));

    let thrash = classified(Sample {
        swap_in: 32 * MIB,
        swap_out: 32 * MIB,
        ..measured("GREEN")
    });
    assert_eq!(thrash.impact, "SWAP THRASHING");
    assert_eq!(signal_summary(&thrash), "in 32.0 MiB/s / out 32.0 MiB/s");

    let heavy = classified(Sample {
        swap_out: 40 * MIB,
        ..measured("GREEN")
    });
    assert_eq!(heavy.impact, "HEAVY PAGING");
    assert!(signal_summary(&heavy).starts_with("swap 40.0 MiB/s / growth"));

    let recovery = classified(Sample {
        swap_in: 40 * MIB,
        swap_growth: -1,
        ..measured("GREEN")
    });
    assert_eq!(recovery.impact, "PAGE-IN RECOVERY");
    assert_eq!(recovery.grade, "RECOVERING");
    assert!(signal_summary(&recovery).starts_with("page-in 40.0 MiB/s"));

    let stress = classified(measured("YELLOW"));
    assert_eq!(stress.impact, "MEMORY STRESS");

    // macOS holding the machine back for heat: a pressure level from Heavy
    // up, or (Intel) a CPU speed limit.
    for thermal in [
        ThermalState {
            level: Some(ThermalLevel::Heavy),
            cpu_speed_limit: None,
        },
        ThermalState {
            level: Some(ThermalLevel::Nominal),
            cpu_speed_limit: Some(70),
        },
    ] {
        let hot = classified(Sample {
            thermal: thermal.label(),
            thermal_state: thermal,
            ..measured("GREEN")
        });
        assert_eq!(hot.impact, "THERMAL LIMIT", "{thermal:?}");
    }
    // Nominal, Moderate ("slightly elevated"), no limit, or nothing read:
    // not a limit on its own, and words alone are not a reading.
    for thermal in [
        ThermalState {
            level: Some(ThermalLevel::Nominal),
            cpu_speed_limit: Some(100),
        },
        ThermalState {
            level: Some(ThermalLevel::Moderate),
            cpu_speed_limit: None,
        },
        ThermalState::default(),
    ] {
        let cool = classified(Sample {
            thermal: "limited 70%".into(),
            thermal_state: thermal,
            ..measured("GREEN")
        });
        assert_eq!(cool.impact, "IDLE", "{thermal:?}");
    }

    let idle = classified(measured("GREEN"));
    assert_eq!((idle.impact.as_str(), idle.health), ("IDLE", Some(100)));
    assert_eq!(signal_summary(&idle), "none");

    let limited = classified(Sample {
        availability: None,
        ..measured("GREEN")
    });
    assert_eq!(limited.impact, "DATA LIMITED");
}

#[test]
fn gpu_and_llm_summaries_prefer_correlation_and_rates() {
    let mut busy = Sample {
        impact: "GPU BUSY".into(),
        gpu_util: Some(91),
        ..Sample::default()
    };
    // The server's lifetime average says nothing about this load.
    assert_eq!(signal_summary(&busy), "GPU 91% busy");
    busy.llm_generation_tps = Some(61.0);
    busy.llm_generation_tps_live = true;
    assert_eq!(signal_summary(&busy), "GPU 91% busy · gen 61.0 tok/s");
    busy.correlation.summary = "gen ↓20% · GPU".into();
    assert_eq!(signal_summary(&busy), "gen ↓20% · GPU");
    let ready = Sample {
        impact: "LLM READY".into(),
        llm_count: 2,
        ..Sample::default()
    };
    assert!(signal_summary(&ready).starts_with("2 processes · "));
}

#[test]
fn command_runner_times_out_and_reports_spawn_failures() {
    let started = Instant::now();
    assert_eq!(command_text("sleep", &["5"]), None);
    let elapsed = started.elapsed();
    assert!(elapsed >= COMMAND_TIMEOUT && elapsed < Duration::from_secs(4));
    assert_eq!(command_text("/nonexistent/mlxtop-command", &[]), None);
}

#[test]
fn small_formatters_cover_every_unit() {
    assert_eq!(compact_tokens(2_500_000), "2.5M");
    assert_eq!(parse_unit("2T"), 2 * 1024_u64.pow(4));
    assert_eq!(parse_unit("7"), 7);
    assert_eq!(optional_bytes(None), "—");
    assert_eq!(optional_bytes(Some(2048)), "2.0 KiB");
    assert_eq!(signed_rate(1024), "+1.0 KiB/s");
    assert_eq!(signed_rate(-1024), "-1.0 KiB/s");
    assert_eq!(signed_rate(0), "0 B/s");
    assert_eq!(
        signed_rate_bytes(u64::MAX, 0, Duration::from_nanos(1)),
        i64::MAX
    );
    assert_eq!(
        signed_rate_bytes(0, u64::MAX, Duration::from_nanos(1)),
        i64::MIN
    );
    assert_eq!(find_number("Limit = 42", "Limit"), Some(42));
    assert_eq!(find_number("Limit 42", "Limit"), None);
    let sample = Sample {
        vm_available: true,
        compressor: 1024,
        ..Sample::default()
    };
    assert_eq!(compressed_memory_label(&sample), "1.0 KiB");
    let mut history = VecDeque::new();
    for value in 0..5 {
        push_history_with_tone(&mut history, Some(value), Tone::Green, 3);
    }
    assert_eq!(
        history.iter().map(|point| point.value).collect::<Vec<_>>(),
        [Some(2), Some(3), Some(4)]
    );
    assert!(
        merge_mlx_telemetry(&MlxTelemetry::default(), &MlxTelemetry::default())
            .version
            .is_none()
    );
    assert!(mlx_metadata_is_empty(&MlxTelemetry::default()));
    assert!(!mlx_metadata_is_empty(&MlxTelemetry {
        process_footprint: Some(1),
        ..MlxTelemetry::default()
    }));
}

#[test]
fn update_takes_only_rc_or_help() {
    let parse = |input: &[&str]| parse_args(&args(input), &Config::default());
    assert_eq!(parse(&["update"]).unwrap(), CliAction::Update { rc: false });
    assert_eq!(
        parse(&["update", "--rc"]).unwrap(),
        CliAction::Update { rc: true }
    );
    let CliAction::Print(help) = parse(&["update", "--help"]).unwrap() else {
        panic!("update --help prints");
    };
    assert!(help.contains("mlxtop update [--rc]"));
    for input in [
        &["update", "--once"][..],
        &["update", "--rc", "--rc"],
        &["update", "-i", "2"],
    ] {
        assert_eq!(
            parse(input).unwrap_err().to_string(),
            format!("unknown option for update: {}", input[1])
        );
    }
    // Only the first argument names a command.
    assert!(parse(&["--rc"]).is_err());
    assert!(parse(&["-1", "update"]).is_err());
}

#[test]
fn doctor_arguments_configuration_and_exit_conditions_are_explicit() {
    use crate::config::load_doctor_config;
    use crate::report::{diagnostic_lines, write_doctor};
    assert!(matches!(
        parse_args(&args(&["doctor", "-i", "2"]), &Config::default()).unwrap(),
        CliAction::Doctor { interval: 2, .. }
    ));
    assert!(parse_args(&args(&["doctor", "--once"]), &Config::default()).is_err());
    assert!(matches!(
        parse_args(&args(&["doctor", "--help"]), &Config::default()).unwrap(),
        CliAction::Print(_)
    ));
    let dir = TempDir::new("doctor-config");
    assert_eq!(
        load_doctor_config(&dir.0.join("missing")).unwrap(),
        Config::default()
    );
    for text in [
        "invalid",
        r#"{"interval":0}"#,
        r#"{"history":9999}"#,
        r#"{"omx":{"port":0}}"#,
    ] {
        let path = dir.write("config.json", text);
        assert!(load_doctor_config(&path).is_err());
    }
    assert!(load_doctor_config(&dir.0).is_err());
    assert_eq!(
        load_doctor_config(&dir.write("config.json", r#"{"interval":2}"#))
            .unwrap()
            .interval,
        Some(2)
    );
    let mut sample = Sample {
        total_memory: 1024,
        vm_available: true,
        resident_memory: Some(512),
        pressure: "RED".into(),
        rate_ready: true,
        ..Sample::default()
    };
    let mut text = Vec::new();
    assert!(
        write_doctor(&mut text, &sample).unwrap(),
        "pressure is a measurement, not a doctor failure"
    );
    let text = String::from_utf8(text).unwrap();
    for line in diagnostic_lines(&sample, None) {
        assert!(text.contains(&line));
    }
    sample.runtime.provider = Some("Ollama".into());
    sample.runtime.begin();
    sample.runtime.finish(false);
    assert!(!write_doctor(&mut Vec::new(), &sample).unwrap());
    sample.runtime.finish(true);
    assert!(write_doctor(&mut Vec::new(), &sample).unwrap());
    sample.vm_available = false;
    assert!(!write_doctor(&mut Vec::new(), &sample).unwrap());
}

#[test]
fn the_static_report_says_plainly_when_no_runtime_was_found() {
    let sample = Sample {
        llm_provider: "none".into(),
        llm_status: "offline".into(),
        llm_model: "not detected".into(),
        ..Sample::default()
    };
    let mut out = Vec::new();
    write_static(&mut out, &sample, 2, Thresholds::default(), Platform::MacOs).unwrap();
    let text = String::from_utf8(out).unwrap();
    let line = text.lines().find(|line| line.starts_with("LLM ")).unwrap();
    assert_eq!(line.trim_end(), "LLM          none detected");
    assert!(!text.contains("·  ·"));
}

#[test]
fn command_line_errors_name_the_word_at_fault() {
    let error = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        match parse_args(&args, &Config::default()) {
            Err(error) => error.to_string(),
            Ok(_) => String::from("accepted"),
        }
    };
    assert_eq!(
        error(&["dcotor"]),
        "unknown command: dcotor; see mlxtop --help"
    );
    assert_eq!(
        error(&["-i", "abc"]),
        "interval must be a whole number of seconds (got \"abc\")"
    );
    assert_eq!(
        error(&["-n", "x"]),
        "history must be a whole number of samples (got \"x\")"
    );
    assert_eq!(
        error(&["update", "--rc", "extra"]),
        "unknown option for update: extra"
    );
    assert_eq!(
        error(&["doctor", "--record", "f.jsonl"]),
        "doctor cannot be combined with --record"
    );
}

#[test]
fn plain_text_output_drops_control_characters() {
    use std::io::Write as _;
    let mut out = crate::report::PlainText(Vec::new());
    writeln!(out, "LLM a\x1b[31mb · \x1b]0;title\x07model\u{9b}x").unwrap();
    let text = String::from_utf8(out.0).unwrap();
    assert!(!text.bytes().any(|b| b < 0x20 && b != b'\n'), "{text:?}");
    assert!(text.contains("a[31mb · ]0;titlemodelx\n"), "{text:?}");
}

#[test]
fn help_text_names_every_view_and_the_runtime_variables() {
    let help = crate::cli::help_text(Platform::MacOs);
    for word in [
        "2 processes",
        "3 journal",
        "4 advisor",
        "5 settings",
        "p pause",
        "r reset",
        "MLXTOP_PROVIDER",
    ] {
        assert!(help.contains(word), "help lacks {word}");
    }
    assert!(!help.contains("2 top"));
}

#[test]
fn mouse_capture_defaults_on_for_resizing_and_m_toggles_live() {
    let (_commands, views) = mpsc::channel();
    let (cmd_tx, _cmd_rx) = mpsc::channel();
    let mut app = App::with_sampler(
        1,
        60,
        Config::default(),
        Sampler {
            commands: cmd_tx,
            views,
            latest_view: Default::default(),
            handle: None,
            progress: Default::default(),
        },
    );
    assert!(app.mouse_capture);
    assert_eq!(app.mouse_capture_update(), None);

    // Hand drags to the terminal for selection, then back to the charts.
    press(&mut app, &[KeyCode::Char('m')]);
    assert!(!app.mouse_capture);
    assert_eq!(app.mouse_capture_update(), Some(false));
    press(&mut app, &[KeyCode::Char('m')]);
    assert!(app.mouse_capture);
    assert_eq!(app.mouse_capture_update(), Some(true));
    assert_eq!(app.mouse_capture_update(), None);

    // Works inside Diagnostics, Limits, Summary, and Help without closing them.
    app.diagnostics_open = true;
    press(&mut app, &[KeyCode::Char('m')]);
    assert!(app.diagnostics_open);
    assert!(!app.mouse_capture);
    assert_eq!(app.mouse_capture_update(), Some(false));
    app.diagnostics_open = false;

    app.limits_open = true;
    press(&mut app, &[KeyCode::Char('m')]);
    assert!(app.limits_open);
    assert!(app.mouse_capture);
    app.limits_open = false;

    app.summary_open = true;
    press(&mut app, &[KeyCode::Char('m')]);
    assert!(app.summary_open);
    assert!(!app.mouse_capture);
    app.summary_open = false;

    app.help = true;
    press(&mut app, &[KeyCode::Char('m')]);
    assert!(app.help);
    assert!(app.mouse_capture);
    assert_eq!(app.mouse_capture_update(), Some(true));
    app.help = false;

    // Settings `mouse` key applies live too.
    let cfg = Config {
        mouse: Some(false),
        ..Default::default()
    };
    app.apply_setting("mouse", &cfg);
    assert!(!app.mouse_capture);
    assert_eq!(app.mouse_capture_update(), Some(false));
    app.apply_setting("mouse", &Config::default());
    assert!(app.mouse_capture);
    assert_eq!(app.mouse_capture_update(), Some(true));
}

#[test]
fn interactive_loop_skips_idle_frames_and_paints_the_next_sample() {
    let (mut app, views) = test_app_with_sender(0);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut polls = 0;
    run_app(&mut terminal, &mut app, &mut |_| {
        polls += 1;
        if polls == 5 {
            views.send(empty_view()).unwrap();
        }
        Ok((polls == 10).then(|| Event::Key(key(KeyCode::Char('q')))))
    })
    .unwrap();
    // Initial draw, the new sample and the quit key.
    assert_eq!(terminal.get_frame().count(), 3);
}

#[test]
fn interactive_loop_keeps_spinner_frames_and_clears_progress() {
    let (mut app, _views) = test_app_with_sender(0);
    let progress = app.sampler.progress.clone();
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut polls = 0;
    run_app(&mut terminal, &mut app, &mut |_| {
        polls += 1;
        if polls == 1 {
            progress.swap(Some((
                "loading".into(),
                Instant::now() - Duration::from_secs(1),
            )));
        }
        if polls == 3 {
            progress.swap(None);
        }
        Ok((polls == 6).then(|| Event::Key(key(KeyCode::Char('q')))))
    })
    .unwrap();
    // Initial draw, two spinner frames, its removal and the quit key.
    assert_eq!(terminal.get_frame().count(), 5);
}
