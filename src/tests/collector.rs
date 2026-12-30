use crate::test_support::*;
// SPDX-License-Identifier: MIT
// Collector, sampler and oMLX client behavior driven through the host seam.
use super::*;
use crate::runtime_diagnostics::ProbeIssue;

fn collector(host: FakeHost, platform: Platform, home: Option<PathBuf>) -> Collector {
    Collector::with_host(60, offline_config(), Box::new(host), platform, home)
}

fn journal(collector: &Collector) -> Vec<(String, String)> {
    collector
        .signals
        .iter()
        .map(|event| (event.state.clone(), event.summary.clone()))
        .collect()
}

#[test]
fn macos_collector_reads_hardware_memory_paging_and_processes() {
    let host = macos_host();
    let home = TempDir::new("macos-home");
    home.write(
        ".omlx-coding/logs/server.log",
        "noise\nINFO Chat completion: model=qwen-coder, 120 tokens in 3.00s (60.0 tok/s), prompt: 500, cached: 0\n",
    );
    let mut collector = collector(host.clone(), Platform::MacOs, Some(home.0.clone()));
    assert_eq!(collector.total_memory, 36 * 1024 * MIB);
    assert_eq!(collector.page_size, 16_384);
    assert_eq!(collector.metal.device_name.as_deref(), Some("Apple M3 Max"));
    assert_eq!(collector.metal.gpu_cores, Some(40));
    assert_eq!(collector.metal.architecture.as_deref(), Some("arm64"));
    assert_eq!(collector.metal.resource_limit, Some(28_000 * MIB));

    let first = collector.sample();
    assert_eq!(first.updated, "12:00:01");
    assert_eq!(first.pressure, "GREEN");
    assert_eq!(first.pressure_meaning, "normal");
    assert_eq!(first.availability, Some(63));
    assert_eq!(
        first.resident_memory,
        Some(36 * 1024 * MIB - 12_000 * 16_384)
    );
    assert_eq!(first.wired, 50_000 * 16_384);
    assert_eq!(first.compressor, 10_000 * 16_384);
    assert_eq!(first.compressed_logical, 40_000 * 16_384);
    assert_eq!((first.swap_total, first.swap_used), (2048 * MIB, 512 * MIB));
    assert!(first.swap_available && first.vm_available);
    assert!(!first.rate_ready, "the first sample has no rate baseline");
    assert_eq!((first.swap_in, first.swap_out), (0, 0));
    assert_eq!(first.gpu_util, Some(93));
    assert_eq!(first.gpu_in_use, Some(2 * 1024 * MIB));
    // The memory panel's GPU history holds what its meter read.
    assert_eq!(
        collector.gpu_memory_history.back().copied().flatten(),
        Some(2 * 1024 * MIB)
    );
    // Every sample has its place in the draft trend, measured or not.
    assert_eq!(collector.draft_history.len(), 1);
    assert_eq!(first.metal.renderer_util, Some(91));
    assert_eq!(first.metal.tiler_util, Some(12));
    assert_eq!(first.thermal_state.level, Some(ThermalLevel::Nominal));
    assert_eq!(first.thermal, "nominal");
    assert_eq!(first.llm_count, 1);
    assert_eq!(first.llm_pid, 101);
    assert_eq!(first.llm_top, "omlx-server");
    // The live API is offline, so the completion log is the only source.
    assert_eq!(first.llm_provider, "oMLX");
    assert_eq!(first.llm_source, TelemetrySource::Log);
    assert_eq!(first.llm_status, "last result");
    assert_eq!(first.llm_model, "qwen-coder");
    assert_eq!(first.llm_generation_tps, Some(60.0));
    assert!(!first.llm_generation_tps_live);
    assert_eq!(first.llm_output_tokens, Some(120));
    assert_eq!(first.llm_prompt_tokens, Some(500));
    assert!(first.llm_observed_at.is_some());
    let events = journal(&collector);
    assert_eq!(events[0].0, "SYSTEM");
    assert!(events[0].1.starts_with("journal started"));
    assert!(events
        .iter()
        .any(|(state, summary)| state == "LLM" && summary.contains("detected oMLX")));

    let second = collector.sample();
    assert_eq!(second.updated, "12:00:02");
    assert_eq!(second.pressure, "YELLOW");
    assert!(second.rate_ready);
    assert!(second.swap_in > 0 && second.swap_out > second.swap_in);
    assert!(second.compress > 0 && second.decompress > 0 && second.reactivated > 0);
    assert_eq!(collector.generation_history.len(), 2);
    assert_eq!(collector.load_history.len(), 2);
    assert_eq!(
        collector.swap_history.back().and_then(|point| point.value),
        Some(second.swap_in + second.swap_out)
    );
    assert_eq!(collector.swap_history.front().unwrap().value, None);
    assert_eq!(collector.gpu_history.back().unwrap().value, Some(93));
    let events = journal(&collector);
    assert!(events
        .iter()
        .any(|(state, summary)| state == "PRESSURE" && summary.contains("memory state")));
    assert!(events
        .iter()
        .any(|(state, summary)| state == "PAGING" && summary.starts_with("active")));
    let calls = host.calls();
    assert!(calls.contains(&"/usr/bin/notifyutil -g com.apple.system.thermalpressurelevel".into()));
    // Apple Silicon's pmset reports no CPU limit: with the level read, it
    // is not run.
    assert!(!calls.iter().any(|call| call.starts_with("/usr/bin/pmset")));
    assert!(!calls.iter().any(|call| call.starts_with("read /proc")));
}

#[test]
fn a_sample_carries_when_it_was_taken_and_its_recording_format() {
    let mut collector = collector(macos_host(), Platform::MacOs, None);
    let before = epoch_millis(SystemTime::now()).unwrap();
    let sample = collector.sample();
    let after = epoch_millis(SystemTime::now()).unwrap();
    // The time of day repeats every day; the epoch time does not.
    assert_eq!(sample.updated, "12:00:01");
    let ts = sample.ts.expect("a sample knows when it was taken");
    assert!(
        (before..=after).contains(&ts),
        "{before} <= {ts} <= {after}"
    );
    assert_eq!(sample.schema, SAMPLE_SCHEMA);
    assert!(sample_log_details(&sample, 3).contains(&format!(" ts={ts} ")));
    let before_epoch = SystemTime::UNIX_EPOCH
        .checked_sub(Duration::from_secs(1))
        .unwrap();
    assert_eq!(epoch_millis(before_epoch), None);
}

#[test]
fn the_sample_log_line_keeps_its_fields_and_adds_new_ones_at_the_end() {
    let sample = Sample {
        pressure: "YELLOW".into(),
        thermal: "limited 60%".into(),
        system_power_mw: Some(61_250),
        llm_draft_acceptance: Some(0.78),
        ts: Some(1_794_719_479_668),
        ..Sample::default()
    };
    let line = sample_log_details(&sample, 12);
    // Scripts read fields by name after `event=sample`: the earlier ones
    // keep their order and the new ones follow them.
    let keys: Vec<&str> = line
        .split(' ')
        .filter_map(|field| field.split_once('='))
        .map(|(key, _)| key)
        .collect();
    assert_eq!(
        keys,
        [
            "duration_ms",
            "status",
            "provider",
            "model",
            "source",
            "gen_live",
            "gen_tps",
            "prefill_live",
            "prefill_tps",
            "cache",
            "active",
            "waiting",
            "gpu",
            "renderer",
            "tiler",
            "ram_resident_percent",
            "vm_availability",
            "paging_in",
            "paging_out",
            "compress",
            "decompress",
            "generating",
            "context",
            "writers",
            "disk_read",
            "disk_write",
            "disk_weights",
            "ssd_loads",
            "ssd_saves",
            "pressure",
            "thermal",
            "power_mw",
            "draft",
            "ts",
            "gpu_mw",
            "gpu_mhz",
            "gpu_active",
        ]
    );
    assert!(line.starts_with("duration_ms=12 status=offline "), "{line}");
    assert!(
        line.ends_with(
            " pressure=YELLOW thermal=limited_60% power_mw=61250 draft=0.780 ts=1794719479668 gpu_mw=na gpu_mhz=na gpu_active=na"
        ),
        "{line}"
    );
    // What was not read is na, never zero or a made-up word.
    let unread = sample_log_details(&Sample::default(), 0);
    assert!(
        unread.ends_with(
            " pressure=na thermal=na power_mw=na draft=na ts=na gpu_mw=na gpu_mhz=na gpu_active=na"
        ),
        "{unread}"
    );
}

#[test]
fn linux_collector_reads_proc_nvidia_and_thermal_zones() {
    let host = linux_host();
    let mut collector = collector(host.clone(), Platform::Linux, None);
    assert_eq!(collector.total_memory, 16_000_000 * 1024);
    assert_eq!(collector.page_size, 4096);
    assert_eq!(collector.metal.architecture.as_deref(), Some("x86_64"));

    let first = collector.sample();
    assert_eq!(first.availability, Some(25));
    assert_eq!(first.pressure, "YELLOW", "75% unavailable memory warns");
    assert_eq!(first.pressure_meaning, "warning");
    assert_eq!(first.resident_memory, Some(14_000_000 * 1024));
    assert_eq!(first.anonymous, 7_000_000 * 1024);
    // Cached + Buffers, not also the file LRU lists that count the same
    // pages; cache and free add up to MemAvailable.
    assert_eq!(first.file_backed, 3_100_000 * 1024);
    let sizes = crate::memory_composition::segments(&first).unwrap();
    assert_eq!(crate::memory_headroom::left(sizes), 4_000_000 * 1024);
    assert_eq!(
        (first.swap_total, first.swap_used),
        (4_000_000 * 1024, 1_000_000 * 1024)
    );
    if cfg!(any(target_os = "linux", target_os = "windows")) {
        assert_eq!(first.gpus.len(), 1);
        assert_eq!(first.gpus[0].uuid, "GPU-aaaa");
        assert_eq!(first.gpu_util, Some(64));
    } else {
        assert!(first.gpus.is_empty(), "NVIDIA collection is off on macOS");
        assert_eq!(first.gpu_util, None);
        assert!(!host
            .calls()
            .iter()
            .any(|call| call.starts_with("nvidia-smi")));
    }
    assert_eq!(first.gpu_in_use, None, "VRAM stays per card");
    assert_eq!(first.thermal, "72°C measured");
    assert_eq!(first.llm_provider, "Ollama");
    assert_eq!(first.llm_status, "running");
    assert_eq!(first.llm_model, "ollama");
    assert_eq!(first.llm_source, TelemetrySource::None);

    let second = collector.sample();
    assert!(second.rate_ready);
    assert_eq!(second.compress, 0, "Linux has no compressor counters");
    assert!(second.swap_in > 0 && second.swap_out > second.swap_in);
    if cfg!(any(target_os = "linux", target_os = "windows")) {
        assert_eq!(second.gpus[0].temperature, Some(61));
    } else {
        assert!(second.gpus.is_empty());
    }
}

#[test]
fn windows_collector_reads_memory_processes_and_nvidia_without_inventing_paging() {
    let host = windows_host();
    let mut collector = collector(host.clone(), Platform::Windows, None);
    assert_eq!(collector.total_memory, 32 * 1024 * MIB);
    assert_eq!(collector.page_size, 4096);
    assert!(collector.metal.architecture.is_some());

    let first = collector.sample();
    assert_eq!(first.availability, Some(25));
    assert_eq!(first.pressure, "YELLOW", "75% in use warns");
    assert_eq!(first.resident_memory, Some(24 * 1024 * MIB));
    assert_eq!(
        (first.swap_total, first.swap_used),
        (16 * 1024 * MIB, 2 * 1024 * MIB)
    );
    assert_eq!(first.llm_provider, "Ollama");
    assert_eq!(first.llm_count, 1);
    assert_eq!(first.llm_pid, 4012);
    assert_eq!(first.llm_rss, 9 * 1024 * MIB);
    assert_eq!(first.largest_consumer.as_deref(), Some("ollama.exe"));
    // mlxtop does not count itself as a memory consumer.
    assert_eq!(collector.current.llm_processes.len(), 1);
    assert!(!host.calls().iter().any(|call| call.contains("/bin/date")));
    assert_ne!(first.updated, "waiting");

    let second = collector.sample();
    assert!(second.rate_ready);
    assert!(second.paging_unavailable);
    assert_eq!(first.process_memory_growth, None);
    assert_eq!(second.process_memory_growth, Some(0));
    assert!(second.process_memory.is_none() && second.disk.read.is_none());
    assert!(!second.paging_measured());
    assert_eq!(second.swap_in, 0);
    let mut report = Vec::new();
    crate::report::write_static(
        &mut report,
        &second,
        1,
        Thresholds::default(),
        Platform::Windows,
    )
    .unwrap();
    let report = String::from_utf8(report).unwrap();
    assert!(report.contains("in — · out —"), "{report}");
    assert!(report.contains("working set growth"), "{report}");
    if cfg!(any(target_os = "linux", target_os = "windows")) {
        assert_eq!(second.gpus[0].name, "NVIDIA GeForce RTX 4080");
        assert_eq!(second.thermal, "83°C measured");
        // 97% VRAM outranks the thermal slowdown on the same card.
        assert_eq!(second.impact, "VRAM FULL");
    } else {
        assert!(second.gpus.is_empty());
        assert_eq!(second.thermal, "unavailable");
    }
}

#[test]
fn missing_host_telemetry_stays_unavailable_instead_of_zero() {
    for platform in [Platform::Linux, Platform::MacOs, Platform::Windows] {
        let mut collector = collector(FakeHost::default(), platform, None);
        let sample = collector.sample();
        if platform != Platform::Windows {
            assert_eq!(sample.updated, "??:??:??");
        }
        assert_eq!(sample.pressure, "UNKNOWN");
        assert_eq!(sample.availability, None);
        assert_eq!(sample.resident_memory, None);
        assert_eq!(sample.gpu_util, None);
        assert!(sample.gpus.is_empty());
        assert_eq!(sample.thermal, "unavailable");
        assert_eq!(sample.llm_count, 0);
        assert_eq!(sample.llm_provider, "none");
        assert_eq!(sample.llm_status, "offline");
        assert_eq!(sample.llm_model, "not detected");
        assert_eq!(sample.llm_source, TelemetrySource::None);
        assert!(!sample.swap_available || platform == Platform::MacOs);
        assert_eq!(collector.load_history.back().unwrap().value, None);
        assert_eq!(collector.gpu_history.back().unwrap().tone, Tone::Muted);
    }
    let collector = collector(FakeHost::default(), Platform::MacOs, None);
    assert_eq!(collector.page_size, 16_384, "macOS default page size");
    assert_eq!(collector.metal.resource_limit, None);
    let collector = collector_linux_without_proc();
    assert_eq!(collector.page_size, 4096, "Linux default page size");
    assert_eq!(collector.total_memory, 0);
}

fn collector_linux_without_proc() -> Collector {
    collector(FakeHost::default(), Platform::Linux, None)
}

#[test]
fn linux_memory_falls_back_to_meminfo_total_and_escalates_on_stalls() {
    let host = FakeHost::default()
        .file("/proc/meminfo", "MemTotal: 1000 kB\nMemAvailable: 900 kB\n")
        .file(
            "/proc/pressure/memory",
            "full avg10=7.50 avg60=0.00 avg300=0.00 total=1\n",
        );
    let mut sample = Sample::default();
    sample_linux_memory(&host, &mut sample, 4096, 0, defaults_thresholds());
    assert_eq!(sample.total_memory, 1000 * 1024);
    assert_eq!(sample.availability, Some(90));
    assert_eq!(sample.resident_memory, None, "MemFree is missing");
    assert_eq!(sample.pressure, "RED");
    assert_eq!(sample.pressure_meaning, "critical");

    let host = FakeHost::default().file("/proc/meminfo", "MemAvailable: 900 kB\n");
    let mut sample = Sample::default();
    sample_linux_memory(&host, &mut sample, 4096, 0, defaults_thresholds());
    assert_eq!(sample.total_memory, 0);
    assert_eq!(sample.availability, None);
    assert_eq!(sample.pressure, "UNKNOWN");
    assert!(sample.swap_available, "meminfo was readable");
}

fn defaults_thresholds() -> Thresholds {
    Thresholds::default()
}

#[test]
fn linux_thermal_ignores_unreadable_and_non_positive_zones() {
    let host = FakeHost::default()
        .dir("/sys/class/thermal", &["/z/a", "/z/b", "/z/c", "/z/d"])
        .file("/z/a/temp", "-5000\n")
        .file("/z/b/temp", "garbage\n")
        .file("/z/c/temp", "45999\n");
    assert_eq!(linux_thermal_celsius(&host, None), Some(45));
    assert_eq!(linux_thermal_celsius(&host, Some(80)), Some(80));
    assert_eq!(linux_thermal_celsius(&FakeHost::default(), None), None);
}

#[test]
fn macos_pressure_levels_map_to_states_and_unknown_levels_are_ignored() {
    for (level, state, meaning) in [
        ("1", "GREEN", "normal"),
        ("2", "YELLOW", "warning"),
        ("4", "RED", "critical"),
        ("9", "UNKNOWN", "unavailable"),
    ] {
        let host = FakeHost::default().command(
            "/usr/sbin/sysctl -n kern.memorystatus_vm_pressure_level",
            level,
        );
        let mut sample = Sample::default();
        sample_macos_memory(&host, &mut sample, 16_384);
        assert_eq!(
            (sample.pressure.as_str(), sample.pressure_meaning.as_str()),
            (state, meaning)
        );
        assert!(!sample.vm_available && !sample.swap_available);
    }
    let host = FakeHost::default().command("/usr/bin/memory_pressure -Q", "no percentage here\n");
    let mut sample = Sample::default();
    sample_macos_memory(&host, &mut sample, 16_384);
    assert_eq!(sample.availability, None);
}

#[test]
fn sampling_clears_rate_histories_when_the_model_changes() {
    let home = TempDir::new("model-switch");
    let log = home.write(
        ".omlx-coding/logs/server.log",
        "Chat completion: model=first, 10 tokens in 2.00s (10.0 tok/s)\n",
    );
    let mut collector = collector(macos_host(), Platform::MacOs, Some(home.0.clone()));
    collector.sample();
    collector.sample();
    assert_eq!(collector.generation_history.len(), 2);
    fs::write(
        &log,
        "Chat completion: model=second, 10 tokens in 2.00s (10.0 tok/s)\n",
    )
    .unwrap();
    let sample = collector.sample();
    assert_eq!(sample.llm_model, "second");
    assert_eq!(
        collector.generation_history.len(),
        1,
        "a new model starts a new throughput series"
    );
    assert!(journal(&collector)
        .iter()
        .any(|(_, summary)| summary.contains("detected oMLX · second")));
}

#[test]
fn reset_discards_baselines_history_and_journal() {
    let mut collector = collector(linux_host(), Platform::Linux, None);
    collector.sample();
    collector.sample();
    assert!(collector.run.started.is_some());
    collector.reset();
    assert!(collector.previous.is_none());
    assert!(collector.generation_history.is_empty() && collector.signals.is_empty());
    assert_eq!(collector.current.updated, "waiting");
    let view = collector.view();
    assert!(view.load_history.is_empty());
    assert!(view.run.started.is_none(), "the session starts over");
    // What the view is drawn for is the machine's, not the session's.
    assert_eq!(view.platform, Platform::Linux);
    let sample = collector.sample();
    assert!(!sample.rate_ready, "reset must drop the rate baseline");
    assert!(journal(&collector)[0].1.starts_with("journal started"));
}

/// A slowdown put on a prompt read beside the answer is the model being
/// shared: its SLOWDOWN tag takes the calm colour the header's "Sharing the
/// model" has. One with an unexpected cause keeps the warning colour.
#[test]
fn a_slowdown_from_sharing_the_model_is_tagged_calmly_in_the_journal() {
    let tag = |cause: CorrelationCause, lead: &str| {
        let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
        let previous = Sample {
            updated: "10:00:00".into(),
            llm_provider: "Splash".into(),
            llm_status: "generating".into(),
            llm_source: TelemetrySource::Live,
            ..Sample::default()
        };
        let current = Sample {
            updated: "10:00:01".into(),
            llm_status: "prefilling + generating".into(),
            correlation: CorrelationInsight {
                direction: ThroughputDirection::Down,
                cause,
                summary: "gen ↓57.5% (67.4→28.6 tok/s)".into(),
                lead: lead.into(),
                event_key: Some(CorrelationKey {
                    direction: ThroughputDirection::Down,
                    cause,
                }),
                delta_percent: Some(-57.5),
                ..CorrelationInsight::default()
            },
            ..previous.clone()
        };
        collector.record_journal_events(Some(&previous), &current);
        collector
            .signals
            .iter()
            .find(|event| event.state == "SLOWDOWN")
            .map(|event| event.tone)
            .expect("a SLOWDOWN row")
    };
    let sharing = tag(
        CorrelationCause::ConcurrentPrefill,
        "30.1k prefill beside generation",
    );
    assert_eq!(sharing, Tone::Cyan);
    let unexpected = tag(CorrelationCause::Thermal, "thermal limit");
    assert_ne!(unexpected, Tone::Cyan);
    assert!(matches!(unexpected, Tone::Yellow | Tone::Red));
}

#[test]
fn journal_records_llm_queue_gpu_thermal_and_throughput_transitions() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    let previous = Sample {
        updated: "10:00:00".into(),
        llm_provider: "oMLX".into(),
        llm_model: "a".into(),
        llm_status: "idle".into(),
        llm_source: TelemetrySource::Log,
        thermal: "no warning".into(),
        gpu_util: Some(10),
        swap_in: 5,
        ..Sample::default()
    };
    let current = Sample {
        updated: "10:00:01".into(),
        llm_provider: "oMLX".into(),
        llm_model: "b".into(),
        llm_status: "generating".into(),
        llm_source: TelemetrySource::Live,
        llm_active_requests: Some(2),
        llm_waiting_requests: Some(3),
        llm_generation_tps: Some(42.0),
        thermal: "limited 80%".into(),
        gpu_util: Some(95),
        impact: "GPU BOUND".into(),
        correlation: CorrelationInsight {
            direction: ThroughputDirection::Down,
            cause: CorrelationCause::Thermal,
            summary: "throughput fell".into(),
            details: "thermal".into(),
            lead: "thermal limit".into(),
            stall_seconds: None,
            event_key: Some(CorrelationKey {
                direction: ThroughputDirection::Down,
                cause: CorrelationCause::Thermal,
            }),
            delta_percent: Some(-20.0),
            ..CorrelationInsight::default()
        },
        ..Sample::default()
    };
    collector.record_journal_events(Some(&previous), &current);
    let events = journal(&collector);
    let has = |state: &str, text: &str| {
        events
            .iter()
            .any(|(s, summary)| s == state && summary.contains(text))
    };
    assert!(has("GPU BOUND", ""));
    assert!(has("LLM", "detected oMLX · b"));
    assert!(has("LLM", "status idle → generating"));
    assert!(has("LLM", "telemetry source · completion log → live API"));
    assert!(has("LLM", "request started · 2 active"));
    assert!(has("QUEUE", "3 request(s) waiting"));
    // What happened, what else was unusual, and what to do, in one row.
    assert!(has(
        "SLOWDOWN",
        "throughput fell · thermal limit → macOS is limiting speed for heat"
    ));
    assert!(has("PAGING", "cleared"));
    assert!(has("THERMAL", "limited 80%"));
    assert!(collector
        .signals
        .iter()
        .filter(|event| event.state == "QUEUE")
        .all(|event| event.kind == EventKind::Queue && event.tone == Tone::Yellow));

    // And back: idle, cleared queue and a measured temperature are quiet.
    collector.signals.clear();
    let recovered = Sample {
        thermal: "41°C measured".into(),
        llm_active_requests: Some(0),
        llm_waiting_requests: Some(0),
        llm_source: TelemetrySource::Log,
        ..current.clone()
    };
    collector.record_journal_events(Some(&current), &recovered);
    let events = journal(&collector);
    assert!(events
        .iter()
        .any(|(_, s)| s == "request completed · serving is idle"));
    assert!(events.iter().any(|(_, s)| s == "queue cleared"));
    assert!(!events.iter().any(|(state, _)| state == "THERMAL"));
    assert!(collector
        .signals
        .iter()
        .any(|event| event.summary.contains("live API → completion log")
            && event.tone == Tone::Yellow));
}

#[test]
fn journal_is_bounded_by_the_history_limit() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    let mut previous = Sample::default();
    for index in 0..100 {
        let next = Sample {
            llm_status: format!("status-{index}"),
            ..Sample::default()
        };
        collector.record_journal_events(Some(&previous), &next);
        previous = next;
    }
    assert_eq!(
        collector.signals.len(),
        60,
        "the journal follows a 60-sample history"
    );
    collector.history_limit = 5;
    collector.record_journal_events(Some(&previous), &Sample::default());
    assert_eq!(
        collector.signals.len(),
        40,
        "but always keeps at least 40 events"
    );
    assert_eq!(
        collector.signals.back().unwrap().summary,
        "status status-99 → offline · not detected"
    );
}

fn recv_view(sampler: &Sampler) -> CollectorView {
    sampler
        .views
        .recv_timeout(Duration::from_secs(10))
        .expect("sampler view")
}

#[test]
fn sampler_thread_follows_pause_interval_reset_and_stop_commands() {
    let sampler = Sampler::start(Duration::from_secs(3600), || {
        collector(linux_host(), Platform::Linux, None)
    });
    let first = recv_view(&sampler);
    assert_eq!(first.current.updated, "08:00:00");
    assert_eq!(first.load_history.len(), 1);

    // A short interval produces the next sample without user input.
    sampler.send(SamplerCommand::SetInterval(Duration::from_millis(10)));
    let second = recv_view(&sampler);
    assert!(second.current.rate_ready);
    assert_eq!(second.load_history.len(), 2);

    sampler.send(SamplerCommand::SetInterval(Duration::from_secs(3600)));
    sampler.send(SamplerCommand::SetPaused(true));
    while sampler
        .views
        .recv_timeout(Duration::from_millis(300))
        .is_ok()
    {}
    assert!(
        sampler
            .views
            .recv_timeout(Duration::from_millis(300))
            .is_err(),
        "a paused sampler sends nothing"
    );
    sampler.send(SamplerCommand::SetPaused(false));
    let resumed = recv_view(&sampler);
    assert!(resumed.load_history.len() >= 3);

    sampler.send(SamplerCommand::Reset);
    let reset = recv_view(&sampler);
    assert_eq!(reset.load_history.len(), 1, "reset clears history");
    assert!(!reset.current.rate_ready);
    sampler.send(SamplerCommand::Stop);
    assert!(sampler.views.recv_timeout(Duration::from_secs(10)).is_err());
    drop(sampler);
}

#[test]
fn sampler_stops_when_either_channel_closes() {
    let mut sampler = Sampler::start(Duration::from_millis(5), || {
        collector(linux_host(), Platform::Linux, None)
    });
    recv_view(&sampler);
    let (_sender, replacement) = mpsc::channel();
    drop(std::mem::replace(&mut sampler.views, replacement));
    let handle = sampler.handle.take().unwrap();
    handle
        .join()
        .expect("sampler exits once nobody reads views");

    let mut sampler = Sampler::start(Duration::from_secs(3600), || {
        collector(linux_host(), Platform::Linux, None)
    });
    recv_view(&sampler);
    let (replacement, _receiver) = mpsc::channel();
    drop(std::mem::replace(&mut sampler.commands, replacement));
    let handle = sampler.handle.take().unwrap();
    handle
        .join()
        .expect("sampler exits once the command channel closes");
}

#[test]
fn sampler_panic_is_contained_and_reported_as_a_disconnect() {
    let host = linux_host().panic_on("/bin/date +%H:%M:%S %z");
    let sampler = Sampler::start(Duration::from_secs(1), move || {
        collector(host, Platform::Linux, None)
    });
    assert!(matches!(
        sampler.views.recv_timeout(Duration::from_secs(10)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    let mut app = test_app_with(sampler);
    app.tick();
    assert!(app.sampler_disconnected);
    app.tick();
    assert!(
        app.sampler_disconnected,
        "the disconnect is reported once and kept"
    );
}

fn test_app_with(sampler: Sampler) -> App {
    App::with_sampler(1, 60, Config::default(), sampler)
}

#[test]
fn app_applies_new_views_and_keeps_the_selected_gpu_by_uuid() {
    let (commands, _command_receiver) = mpsc::channel();
    let (view_sender, views) = mpsc::channel();
    let sampler = Sampler {
        commands,
        views,
        latest_view: Default::default(),
        handle: None,
        progress: Default::default(),
    };
    let mut app = App::with_sampler(
        3,
        120,
        Config {
            gpu_warn_load: Some(10),
            ..Config::default()
        },
        sampler,
    );
    assert_eq!(app.interval, Duration::from_secs(3));
    assert_eq!(app.thresholds.gpu_warn_load, 10);
    assert_eq!(app.tab, 0);
    let device = |index: u32, uuid: &str| gpu::Device {
        index,
        uuid: uuid.into(),
        vendor: gpu::Vendor::Nvidia,
        name: "card".into(),
        utilization: Some(1),
        used: None,
        total: None,
        temperature: None,
        throttle_reasons: None,
        unified: false,
        limits: Default::default(),
    };
    let mut view = empty_view();
    view.current.gpus = vec![device(0, "GPU-a"), device(1, "GPU-b")];
    view_sender.send(view.clone()).unwrap();
    app.tick();
    app.gpu_selected = 1;
    view.current.gpus = vec![device(0, "GPU-b"), device(1, "GPU-c"), device(2, "GPU-a")];
    view_sender.send(view.clone()).unwrap();
    app.tick();
    assert_eq!(app.gpu_selected, 0, "selection follows the UUID");
    app.gpu_selected = 2;
    view.current.gpus = vec![device(0, "GPU-z")];
    view_sender.send(view).unwrap();
    app.tick();
    assert_eq!(app.gpu_selected, 0, "an unknown selection is clamped");
    drop(view_sender);
    app.tick();
    assert!(app.sampler_disconnected);
}

#[test]
fn app_new_spawns_a_live_sampler_on_this_host() {
    let mut app = App::new(1, 20, offline_config());
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.collector.current.updated == "waiting" && Instant::now() < deadline {
        app.tick();
        thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(app.collector.current.updated, "waiting");
    assert!(app.collector.current.total_memory > 0);
    assert_eq!(app.collector.signals.front().unwrap().state, "SYSTEM");
}

// --- oMLX client ----------------------------------------------------------

fn omlx_client(port: u16, home: Option<PathBuf>) -> LlmTelemetryClient {
    let config = Config {
        omx: Some(OmxConfig {
            host: Some("127.0.0.1".into()),
            port: Some(port),
        }),
        ..Config::default()
    };
    LlmTelemetryClient::from_config(&config, home)
}

const HEALTH: &str = r#"{"status":"healthy","default_model":"qwen","engine_pool":{"current_model_memory":1000,"final_ceiling":2000}}"#;
const STATS: &str = r#"{"avg_generation_tps":31.5,"avg_prefill_tps":900.0,"cache_efficiency":50.0,"total_prompt_tokens":100,"total_cached_tokens":50}"#;

#[test]
fn configured_omlx_failure_is_not_mistaken_for_no_runtime() {
    let (port, server) = serve(vec![reply("GET /health ", 503, "{}")]);
    let mut client = omlx_client(port, None);
    assert!(client.poll(None).is_none());
    let report = client.report();
    assert_eq!(report.provider.as_deref(), Some("oMLX"));
    assert_eq!(report.selection, "oMLX endpoint config");
    assert!(report.failed());
    server.join().unwrap();
}

#[test]
fn omlx_preloading_pinned_models_reads_as_loading_not_down() {
    let loading = r#"{"status":"loading","default_model":"qwen","engine_pool":{"model_count":2,"loaded_count":1,"current_model_memory":1000,"final_ceiling":2000}}"#;
    let (port, server) = serve(vec![reply("GET /health ", 503, loading)]);
    let mut client = omlx_client(port, None);
    let telemetry = client.poll_once().expect("a loading server still reports");
    server.join().unwrap();
    assert_eq!(telemetry.status.as_deref(), Some("loading"));
    assert_eq!(telemetry.model.as_deref(), Some("qwen"));
    assert_eq!(telemetry.model_memory, Some(1000));
}

#[test]
fn omlx_client_logs_in_polls_stats_and_caches_metadata() {
    let home = TempDir::new("omlx-auth");
    home.write(
        ".config/omlx-coding/server.env",
        "export API_KEY=\"secret-key\"\nPORT=1\n",
    );
    let (port, server) = serve(vec![
        reply("GET /health ", 200, HEALTH),
        Exchange {
            request: "POST /admin/api/login ",
            status: 200,
            headers: "Set-Cookie: session=abc; Path=/; HttpOnly\r\n",
            body: "{}".into(),
        },
        reply("GET /admin/api/stats?scope=session ", 200, STATS),
        reply(
            "GET /admin/api/device-info ",
            200,
            r#"{"device_name":"Apple M4","memory_size":68719476736}"#,
        ),
        reply("GET /admin/api/global-settings ", 404, "{}"),
        reply(
            "GET /admin/api/settings ",
            200,
            r#"{"mlx_version":"0.29.1"}"#,
        ),
    ]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    let telemetry = client.poll(None).expect("live telemetry");
    let requests = server.join().unwrap();
    assert!(requests[1].contains(r#""api_key":"secret-key""#));
    assert!(requests[1]
        .to_ascii_lowercase()
        .contains("content-length: "));
    assert!(requests[2]
        .to_ascii_lowercase()
        .contains("cookie: session=abc\r\n"));
    assert_eq!(telemetry.source, TelemetrySource::Live);
    assert_eq!(telemetry.provider.as_deref(), Some("oMLX"));
    assert_eq!(telemetry.model.as_deref(), Some("qwen"));
    assert_eq!(telemetry.generation_tps, Some(31.5));
    assert_eq!(telemetry.prefill_tps, Some(900.0));
    assert_eq!(telemetry.model_memory, Some(1000));
    assert_eq!(telemetry.mlx.device_name.as_deref(), Some("Apple M4"));
    assert_eq!(telemetry.mlx.memory_size, Some(64 * 1024 * MIB));
    assert!(telemetry.observed_at.is_some());
    assert_eq!(client.session_cookie.as_deref(), Some("session=abc"));
    assert_eq!(client.last_stats_available, Some(true));

    // Within the poll interval the cached reading is reused without I/O.
    let cached = client.poll(None).expect("cached telemetry");
    assert_eq!(cached.model.as_deref(), Some("qwen"));
}

#[test]
fn omlx_client_retries_an_expired_session_once() {
    let home = TempDir::new("omlx-expired");
    home.write(".config/omlx-coding/server.env", "API_KEY=k\n");
    let (port, server) = serve(vec![
        reply("GET /health ", 200, HEALTH),
        reply("GET /admin/api/stats?scope=session ", 401, "{}"),
        Exchange {
            request: "POST /admin/api/login ",
            status: 200,
            headers: "set-cookie: session=new\r\n",
            body: "{}".into(),
        },
        reply("GET /admin/api/stats?scope=session ", 200, STATS),
    ]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    client.session_cookie = Some("session=old".into());
    client.next_metadata_poll = Instant::now() + Duration::from_secs(3600);
    let telemetry = client.poll_once().expect("telemetry after re-login");
    let requests = server.join().unwrap();
    assert!(requests[1]
        .to_ascii_lowercase()
        .contains("cookie: session=old"));
    assert!(requests[3]
        .to_ascii_lowercase()
        .contains("cookie: session=new"));
    assert_eq!(telemetry.generation_tps, Some(31.5));
}

#[test]
fn omlx_client_without_credentials_still_reports_health() {
    let (port, server) = serve(vec![
        reply("GET /health ", 200, HEALTH),
        reply("GET /admin/api/stats?scope=session ", 401, "{}"),
    ]);
    let mut client = omlx_client(port, None);
    client.next_metadata_poll = Instant::now() + Duration::from_secs(3600);
    let telemetry = client.poll_once().expect("health-only telemetry");
    let requests = server.join().unwrap();
    assert!(!requests[1].contains("Cookie") && !requests[1].contains("Authorization"));
    assert_eq!(telemetry.model.as_deref(), Some("qwen"));
    assert_eq!(telemetry.generation_tps, None, "stats need a session");
    assert_eq!(client.last_stats_available, Some(false));
    let login = client
        .runtime
        .probes
        .iter()
        .find(|probe| probe.path == "/admin/api/login")
        .unwrap();
    assert_eq!(login.issue, Some(ProbeIssue::CredentialsMissing));
    assert!(
        !client
            .runtime
            .probes
            .iter()
            .any(|probe| probe.path.starts_with("/admin/api/stats")),
        "the missing key explains the statistics"
    );

    // Within a minute the refusal stands: nothing is asked again.
    let (port, server) = serve(vec![reply("GET /health ", 200, HEALTH)]);
    client.port = port;
    client.poll_once().expect("health-only telemetry");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn omlx_without_authentication_serves_statistics_without_a_login() {
    // oMLX's "Disable all authentication" on a loopback bind, no key set.
    let (port, server) = serve(vec![
        reply("GET /health ", 200, HEALTH),
        reply("GET /admin/api/stats?scope=session ", 200, STATS),
        reply("GET /health ", 200, HEALTH),
        reply("GET /admin/api/stats?scope=session ", 200, STATS),
    ]);
    let mut client = omlx_client(port, None);
    client.next_metadata_poll = Instant::now() + Duration::from_secs(3600);
    let telemetry = client.poll_once().expect("live telemetry");
    assert_eq!(telemetry.generation_tps, Some(31.5));
    assert_eq!(telemetry.prefill_tps, Some(900.0));
    assert!(client
        .runtime
        .probes
        .iter()
        .all(|probe| probe.issue.is_none()));
    client.poll_once().expect("live telemetry again");
    let requests = server.join().unwrap();
    assert!(requests
        .iter()
        .all(|request| !request.contains("/admin/api/login")));
    assert!(client.session_cookie.is_none());
}

#[test]
fn a_key_omlx_does_not_have_falls_back_to_statistics_without_a_login() {
    let home = TempDir::new("omlx-no-server-key");
    home.write(".config/omlx-coding/server.env", "API_KEY=unneeded\n");
    let no_key = r#"{"detail":"No API key configured. Please set up an API key first."}"#;
    let (port, server) = serve(vec![
        reply("GET /health ", 200, HEALTH),
        reply("POST /admin/api/login ", 400, no_key),
        reply("GET /admin/api/stats?scope=session ", 200, STATS),
    ]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    client.next_metadata_poll = Instant::now() + Duration::from_secs(3600);
    let telemetry = client.poll_once().expect("live telemetry");
    let requests = server.join().unwrap();
    assert!(!requests[2].contains("Cookie") && !requests[2].contains("Authorization"));
    assert_eq!(telemetry.generation_tps, Some(31.5));
    assert!(client
        .runtime
        .probes
        .iter()
        .all(|probe| probe.issue.is_none()));

    // When the statistics need a login after all, doctor names the reason
    // and the login is not repeated within the minute.
    let (port, server) = serve(vec![
        reply("GET /health ", 200, HEALTH),
        reply("POST /admin/api/login ", 400, no_key),
        reply("GET /admin/api/stats?scope=session ", 401, "{}"),
        reply("GET /health ", 200, HEALTH),
    ]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    client.next_metadata_poll = Instant::now() + Duration::from_secs(3600);
    client.poll_once().expect("health-only telemetry");
    let login = |client: &LlmTelemetryClient| {
        client
            .runtime
            .probes
            .iter()
            .find(|probe| probe.path == "/admin/api/login")
            .and_then(|probe| probe.issue.clone())
    };
    assert_eq!(login(&client), Some(ProbeIssue::NoServerKey));
    client.runtime.begin();
    client.poll_once().expect("health-only telemetry");
    assert_eq!(login(&client), Some(ProbeIssue::NoServerKey));
    assert_eq!(server.join().unwrap().len(), 4);
    assert!(ProbeIssue::NoServerKey
        .to_string()
        .contains("Disable all authentication"));
}

#[test]
fn an_omlx_lockout_is_not_asked_again_within_the_minute() {
    let home = TempDir::new("omlx-lockout");
    home.write(".config/omlx-coding/server.env", "API_KEY=k\n");
    let (port, server) = serve(vec![reply("POST /admin/api/login ", 429, "{}")]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    client.login();
    client.login();
    assert_eq!(server.join().unwrap().len(), 1);
    assert!(client.session_cookie.is_none());
}

#[test]
fn omlx_client_rejects_failed_or_unrecognized_health() {
    for (status, body) in [
        (503, HEALTH),
        (200, "not json"),
        (200, r#"{"status":"ok"}"#),
    ] {
        let (port, server) = serve(vec![reply("GET /health ", status, body)]);
        let mut client = omlx_client(port, None);
        client.last_stats_available = Some(true);
        assert!(client.poll_once().is_none(), "{status} {body}");
        assert_eq!(client.last_stats_available, None);
        server.join().unwrap();
    }
}

#[test]
fn omlx_client_backs_off_while_the_server_is_unavailable() {
    // Windows may time out connecting to a closed loopback port. A 503
    // reliably exercises the fast failure path on every platform.
    let (port, server) = serve((0..13).map(|_| reply("GET /health ", 503, "")).collect());
    let mut client = omlx_client(port, None);
    assert!(client.poll(None).is_none());
    assert_eq!(client.retry_backoff, Duration::from_secs(2));
    client.next_poll = Instant::now();
    assert!(client.poll(None).is_none());
    assert_eq!(client.retry_backoff, Duration::from_secs(4));
    for _ in 0..10 {
        client.next_poll = Instant::now();
        client.poll(None);
    }
    assert_eq!(
        client.retry_backoff,
        Duration::from_secs(4),
        "a fast failure is retried within seconds"
    );
    // A cached success survives a failed poll.
    client.cached = Some(LlmTelemetry {
        model: Some("kept".into()),
        ..LlmTelemetry::default()
    });
    client.next_poll = Instant::now();
    assert_eq!(client.poll(None).unwrap().model.as_deref(), Some("kept"));
    server.join().unwrap();
}

#[test]
fn omlx_client_waits_longer_for_a_runtime_that_accepts_and_never_answers() {
    // The operating system completes the handshake for a server that
    // listens but never accepts: a hung runtime. It times out when read,
    // on every platform, and is asked again later than a refused one.
    let hung = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = omlx_client(hung.local_addr().unwrap().port(), None);
    client.retry_backoff = Duration::from_secs(16);
    assert!(client.poll(None).is_none());
    assert_eq!(client.retry_backoff, Duration::from_secs(30));
    drop(hung);
}

#[test]
fn omlx_login_requires_a_loopback_host_and_a_key() {
    let home = TempDir::new("omlx-remote");
    home.write(".config/omlx-coding/server.env", "API_KEY=k\n");
    let mut client = omlx_client(1, Some(home.0.clone()));
    client.host = "192.0.2.10".into();
    client.login();
    assert!(client.session_cookie.is_none(), "keys never leave the host");
    assert!(client.fetch_json("/admin/api/stats").is_none());

    // Loopback with a key, but the login endpoint refuses.
    let (port, server) = serve(vec![reply("POST /admin/api/login ", 403, "{}")]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    client.login();
    server.join().unwrap();
    assert!(client.session_cookie.is_none());

    assert_eq!(read_omlx_api_key(None), None);
    let empty = TempDir::new("omlx-empty-key");
    empty.write(".config/omlx-coding/server.env", "API_KEY=\"\"\n");
    assert_eq!(read_omlx_api_key(Some(&empty.0)), None);
}

#[test]
fn omlx_fetch_rejects_non_success_and_malformed_bodies() {
    let (port, server) = serve(vec![
        reply("GET /a ", 500, "{}"),
        reply("GET /b ", 200, "not json"),
        reply("GET /c ", 401, "{}"),
    ]);
    let mut client = omlx_client(port, None);
    client.session_cookie = Some("s=1".into());
    assert!(client.fetch_json("/a").is_none());
    assert!(client.fetch_json("/b").is_none());
    assert!(client.fetch_json("/c").is_none(), "no key to log in again");
    assert!(client.session_cookie.is_none());
    server.join().unwrap();

    let home = TempDir::new("omlx-retry-fail");
    home.write(".config/omlx-coding/server.env", "API_KEY=k\n");
    let (port, server) = serve(vec![
        reply("GET /d ", 401, "{}"),
        Exchange {
            request: "POST /admin/api/login ",
            status: 200,
            headers: "Set-Cookie: s=2\r\n",
            body: "{}".into(),
        },
        reply("GET /d ", 500, "{}"),
    ]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    client.session_cookie = Some("s=1".into());
    assert!(client.fetch_json("/d").is_none());
    server.join().unwrap();
}

#[test]
fn http_request_rejects_oversized_and_malformed_responses() {
    use std::net::TcpListener;
    let respond = |payload: Vec<u8>| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = [0; 1024];
            let _ = stream.read(&mut bytes);
            let _ = stream.write_all(&payload);
        });
        let agent = crate::http_client::pooled_agent();
        let response = crate::http_client::http_request_with(
            &agent,
            ("127.0.0.1", port),
            "GET",
            "/",
            &[],
            None,
            crate::http_client::PollContext::default(),
        );
        server.join().unwrap();
        response
    };
    let mut huge = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    huge.resize(huge.len() + MAX_HTTP_RESPONSE_BYTES + 10, b'x');
    assert!(respond(huge).is_err());
    assert!(respond(b"HTTP/1.1 200 OK\r\nno blank line".to_vec()).is_err());
    assert!(respond(b"HTTP/1.1 abc OK\r\n\r\n".to_vec()).is_err());
    assert!(respond(b"HTTP/1.1 204 No Content\r\nbad header\r\n\r\n".to_vec()).is_err());
    let response = respond(b"HTTP/1.1 204 No Content\r\nX-Test: yes\r\n\r\n".to_vec())
        .expect("valid response");
    assert_eq!(response.status, 204);
    assert_eq!(response.header("x-test"), Some("yes"));
    assert_eq!(response.header("missing"), None);
    let agent = crate::http_client::pooled_agent();
    assert!(crate::http_client::http_request_with(
        &agent,
        ("host.invalid.", 1),
        "GET",
        "/",
        &[],
        None,
        crate::http_client::PollContext::default(),
    )
    .is_err());
}

#[test]
fn omlx_endpoint_discovery_reads_server_env_and_honors_config() {
    let home = TempDir::new("omlx-endpoint");
    home.write(
        ".config/omlx-coding/server.env",
        "HOST=\"10.0.0.5\"\nPORT=9001\n",
    );
    assert_eq!(
        read_omlx_endpoint(&Config::default(), Some(&home.0)),
        ("10.0.0.5".to_string(), 9001)
    );
    let configured = Config {
        omx: Some(OmxConfig {
            host: Some("127.0.0.1".into()),
            port: Some(8000),
        }),
        ..Config::default()
    };
    assert_eq!(
        read_omlx_endpoint(&configured, Some(&home.0)),
        ("127.0.0.1".to_string(), 8000)
    );
    assert_eq!(
        read_omlx_endpoint(&Config::default(), None),
        (DEFAULT_OMLX_HOST.to_string(), DEFAULT_OMLX_PORT)
    );
}

#[test]
fn a_stock_omlx_is_found_from_its_own_settings_and_port_variable() {
    assert_eq!(DEFAULT_OMLX_PORT, 8000, "oMLX's own default");
    let home = TempDir::new("omlx-settings");
    home.write(
        ".omlx/settings.json",
        r#"{"server":{"host":"0.0.0.0","port":8123}}"#,
    );
    let found = discover_omlx_endpoint(Some(&home.0), None, None);
    assert_eq!(found.port, Some(8123));
    assert_eq!(
        found.host, None,
        "a wildcard bind is not an address to call"
    );
    assert_eq!(
        discover_omlx_endpoint(Some(&home.0), None, Some("8200")).port,
        Some(8200),
        "OMLX_PORT overrides the settings file"
    );
    let base = TempDir::new("omlx-base");
    base.write(
        "settings.json",
        r#"{"server":{"host":"10.0.0.7","port":8300}}"#,
    );
    let moved = discover_omlx_endpoint(Some(&home.0), Some(&base.0), Some("bad"));
    assert_eq!(moved.port, Some(8300));
    assert_eq!(moved.host.as_deref(), Some("10.0.0.7"));
    home.write(
        ".config/omlx-coding/server.env",
        "PORT=8080
",
    );
    assert_eq!(
        discover_omlx_endpoint(Some(&home.0), None, Some("8200")).port,
        Some(8080),
        "a server.env written for oMLX wins"
    );
    assert_eq!(
        parse_omlx_settings("not json"),
        DiscoveredEndpoint::default()
    );
    assert_eq!(
        parse_omlx_settings(r#"{"server":{"port":70000}}"#).port,
        None
    );
    assert_eq!(
        discover_omlx_endpoint(None, None, None),
        DiscoveredEndpoint::default()
    );
}

#[test]
fn completion_logs_pick_the_newest_parsable_result() {
    assert_eq!(read_llm_stats(None).model, None);
    let home = TempDir::new("omlx-logs");
    assert_eq!(read_llm_stats(Some(&home.0)).model, None, "no logs yet");
    home.write(
        ".omlx-coding/logs/launchd.stdout.log",
        "Responses API: model=older, 5 tokens in 1.0s (5.0 tok/s)\n",
    );
    thread::sleep(Duration::from_millis(20));
    home.write(
        ".omlx-coding/logs/server.log",
        "Chat completion: model=newer, 7 tokens in 1.0s (7.0 tok/s), prompt: 3, cached: 0\nunrelated\n",
    );
    home.write(".omlx-coding/logs/launchd.stderr.log", "no completions\n");
    let stats = read_llm_stats(Some(&home.0));
    assert_eq!(stats.model.as_deref(), Some("newer"));
    assert_eq!(stats.prompt_tokens, Some(3));
    let older = read_latest_completion(&home.0.join(".omlx-coding/logs/launchd.stdout.log"))
        .expect("older completion");
    assert_eq!(older.model.as_deref(), Some("older"));
    assert_eq!(older.prompt_tokens, None);
    assert!(read_latest_completion(&home.0.join("missing.log")).is_none());
}

#[test]
fn omlx_serving_through_splash_hides_mlx_readings_and_flags_untracked_work() {
    use crate::collector::apply_hosted_splash;
    let omlx = |status: &str, active: Option<u64>, gpu: Option<u8>| {
        let mut sample = Sample {
            llm_provider: "oMLX".into(),
            llm_status: status.into(),
            llm_active_requests: active,
            llm_waiting_requests: Some(0),
            gpu_util: gpu,
            ..Sample::default()
        };
        sample.mlx.version = Some("0.31.4".into());
        sample.mlx.active_memory = Some(1 << 30);
        sample.mlx.peak_memory = Some(2 << 30);
        sample.mlx.process_footprint = Some(3 << 30);
        sample.mlx.resource_limit = Some(32 << 30);
        sample.mlx.device_name = Some("Apple M4 Max".into());
        sample
    };

    // The model lives in Splash: oMLX's MLX runtime readings go, device facts stay.
    let mut sample = omlx("idle", Some(0), Some(5));
    apply_hosted_splash(&mut sample, Thresholds::default());
    assert_eq!(sample.llm_engine.as_deref(), Some("Splash"));
    assert_eq!(sample.mlx.version, None);
    assert_eq!(sample.mlx.active_memory, None);
    assert_eq!(sample.mlx.peak_memory, None);
    assert_eq!(sample.mlx.process_footprint, None);
    assert_eq!(sample.mlx.resource_limit, Some(32 << 30));
    assert_eq!(sample.mlx.device_name.as_deref(), Some("Apple M4 Max"));
    assert_eq!(sample.llm_status, "idle");

    // A saturated GPU with nothing tracked is work oMLX cannot see (its
    // benchmark talks to Splash directly), not an idle server.
    for status in ["idle", "healthy", "ready"] {
        let mut sample = omlx(status, Some(0), Some(97));
        apply_hosted_splash(&mut sample, Thresholds::default());
        assert_eq!(sample.llm_status, "untracked", "{status}");
    }
    // Tracked work, a quiet GPU or a missing reading keep oMLX's own status.
    for (status, active, gpu) in [
        ("generating", Some(1), Some(97)),
        ("healthy", Some(1), Some(97)),
        ("idle", Some(0), Some(74)),
        ("idle", Some(0), None),
    ] {
        let mut sample = omlx(status, active, gpu);
        apply_hosted_splash(&mut sample, Thresholds::default());
        assert_eq!(sample.llm_status, status, "{status} {active:?} {gpu:?}");
    }
    let mut queued = omlx("idle", Some(0), Some(97));
    queued.llm_waiting_requests = Some(2);
    apply_hosted_splash(&mut queued, Thresholds::default());
    assert_eq!(queued.llm_status, "idle");

    // Only oMLX hosts Splash this way.
    let mut other = omlx("idle", Some(0), Some(97));
    other.llm_provider = "Ollama".into();
    apply_hosted_splash(&mut other, Thresholds::default());
    assert_eq!(other.llm_engine, None);
    assert_eq!(other.mlx.version.as_deref(), Some("0.31.4"));
}

#[test]
fn a_saved_config_changes_thresholds_and_the_endpoint_only_when_omx_changes() {
    let mut collector = collector(macos_host(), Platform::MacOs, None);
    let original = collector.llm_client.port;
    let mut config = offline_config();
    config.omx.clone_from(&collector.omx);
    config.gpu_warn_load = Some(50);
    collector.apply_config(&config);
    assert_eq!(collector.thresholds.gpu_warn_load, 50);
    assert_eq!(
        collector.llm_client.port, original,
        "same omx keeps the client"
    );
    config.omx = Some(OmxConfig {
        host: Some("127.0.0.1".into()),
        port: Some(original.wrapping_add(1).max(1)),
    });
    collector.apply_config(&config);
    assert_eq!(collector.llm_client.port, original.wrapping_add(1).max(1));
}

fn gpu_sample(load: u8) -> Sample {
    Sample {
        gpu_util: Some(load),
        ..Sample::default()
    }
}

/// Feed GPU loads one sample at a time and return the GPU journal rows.
fn gpu_rows(collector: &mut Collector, loads: &[u8]) -> Vec<String> {
    let mut previous = gpu_sample(loads[0]);
    collector.record_journal_events(None, &previous);
    for &load in &loads[1..] {
        let next = gpu_sample(load);
        collector.record_journal_events(Some(&previous), &next);
        previous = next;
    }
    collector
        .signals
        .iter()
        .filter(|event| event.kind == EventKind::Gpu)
        .map(|event| event.summary.clone())
        .collect()
}

#[test]
fn gpu_journal_ignores_wobble_around_the_busy_and_saturated_lines() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    // The reported journal: 84, 79, 81, 77 logged four rows. Saturation
    // wobbling 99 ↔ 94 is normal processing too.
    let rows = gpu_rows(
        &mut collector,
        &[20, 84, 79, 81, 77, 84, 95, 99, 94, 99, 94, 96],
    );
    assert_eq!(
        rows,
        [
            "busy burst started · 84% busy",
            "GPU load saturated · 95% busy"
        ]
    );
}

#[test]
fn gpu_journal_logs_a_real_drop_once() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    let rows = gpu_rows(&mut collector, &[20, 99, 85, 75, 65, 60, 0]);
    assert_eq!(
        rows,
        [
            "GPU load saturated · 99% busy",
            "GPU load eased · 75% busy",
            "GPU load eased · 65% busy",
        ]
    );
}

#[test]
fn gpu_journal_latch_starts_over_after_reset() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    gpu_rows(&mut collector, &[20, 95]);
    collector.reset();
    // A fresh session at 95% is the baseline, not a new burst.
    assert!(gpu_rows(&mut collector, &[95, 96]).is_empty());
}

#[test]
fn gpu_busy_impact_is_a_gpu_event_and_replaces_the_busy_burst_row() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    let previous = Sample {
        impact: "HEALTHY".into(),
        ..gpu_sample(20)
    };
    collector.record_journal_events(None, &previous);
    let busy = Sample {
        impact: "GPU BUSY".into(),
        ..gpu_sample(84)
    };
    collector.record_journal_events(Some(&previous), &busy);
    let gpu: Vec<_> = collector
        .signals
        .iter()
        .filter(|event| event.kind == EventKind::Gpu)
        .map(|event| event.state.clone())
        .collect();
    assert_eq!(gpu, ["GPU BUSY"]);
}

#[test]
fn journal_toggles_drop_routine_events_but_keep_system_and_critical() {
    let config = Config {
        journal: Some(JournalConfig {
            gpu: Some(false),
            llm: Some(false),
            memory: Some(false),
            paging: Some(false),
            ..JournalConfig::default()
        }),
        ..offline_config()
    };
    let mut collector = Collector::with_host(
        60,
        config,
        Box::new(FakeHost::default()),
        Platform::Linux,
        None,
    );
    let previous = Sample {
        impact: "HEALTHY".into(),
        llm_status: "idle".into(),
        ..gpu_sample(20)
    };
    collector.record_journal_events(None, &previous);
    let next = Sample {
        impact: "HEAVY PAGING".into(),
        llm_status: "generating".into(),
        pressure: "YELLOW".into(),
        swap_out: 64 * MIB,
        ..gpu_sample(95)
    };
    collector.record_journal_events(Some(&previous), &next);
    let states: Vec<_> = journal(&collector).into_iter().map(|(s, _)| s).collect();
    assert_eq!(states, ["SYSTEM", "HEAVY PAGING"]);

    // Settings turns GPU rows back on without a restart.
    collector.apply_config(&offline_config());
    collector.record_journal_events(Some(&next), &gpu_sample(30));
    assert!(collector
        .signals
        .iter()
        .any(|event| event.summary == "GPU load eased · 30% busy"));
}

#[test]
fn telemetry_online_is_logged_once_while_the_rate_flickers() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    let serving = |tps: Option<f64>| Sample {
        llm_provider: "mlx-serve".into(),
        llm_source: TelemetrySource::Live,
        llm_generation_tps: tps,
        ..Sample::default()
    };
    let mut previous = serving(None);
    collector.record_journal_events(None, &previous);
    for tps in [Some(0.0), None, Some(0.0), None, Some(0.0)] {
        let next = serving(tps);
        collector.record_journal_events(Some(&previous), &next);
        previous = next;
    }
    let online = |collector: &Collector| {
        collector
            .signals
            .iter()
            .filter(|event| event.summary.contains("telemetry online"))
            .count()
    };
    assert_eq!(online(&collector), 1);

    // A different provider is news again.
    let other = Sample {
        llm_provider: "oMLX".into(),
        ..serving(Some(10.0))
    };
    collector.record_journal_events(Some(&serving(None)), &other);
    assert_eq!(online(&collector), 2);
}

#[test]
fn journal_toggles_keep_findings_and_critical_pressure() {
    let config = Config {
        journal: Some(JournalConfig {
            gpu: Some(false),
            memory: Some(false),
            paging: Some(false),
            ..JournalConfig::default()
        }),
        ..offline_config()
    };
    let mut collector = Collector::with_host(
        60,
        config,
        Box::new(FakeHost::default()),
        Platform::Linux,
        None,
    );
    let mut previous = Sample {
        impact: "HEALTHY".into(),
        pressure: "YELLOW".into(),
        ..Sample::default()
    };
    collector.record_journal_events(None, &previous);
    for (impact, pressure) in [
        ("GPU THROTTLED", "YELLOW"),
        ("PAGING ACTIVE", "YELLOW"),
        ("GPU BUSY", "YELLOW"),
        // Counters missing: no MEMORY BOTTLENECK, only the pressure row.
        ("DATA LIMITED", "RED"),
    ] {
        let next = Sample {
            impact: impact.into(),
            pressure: pressure.into(),
            ..Sample::default()
        };
        collector.record_journal_events(Some(&previous), &next);
        previous = next;
    }
    let states: Vec<_> = journal(&collector).into_iter().map(|(s, _)| s).collect();
    assert_eq!(
        states,
        [
            "SYSTEM",
            "GPU THROTTLED",
            "PAGING ACTIVE",
            "DATA LIMITED",
            "PRESSURE"
        ]
    );
}

#[test]
fn telemetry_online_is_logged_again_after_the_server_returns() {
    let mut collector = collector(FakeHost::default(), Platform::Linux, None);
    let serving = |source, tps: Option<f64>| Sample {
        llm_provider: "mlx-serve".into(),
        llm_source: source,
        llm_generation_tps: tps,
        ..Sample::default()
    };
    let steps = [
        serving(TelemetrySource::Live, None),
        serving(TelemetrySource::Live, Some(0.0)),
        serving(TelemetrySource::None, None),
        serving(TelemetrySource::Live, Some(0.0)),
    ];
    collector.record_journal_events(None, &steps[0]);
    for pair in steps.windows(2) {
        collector.record_journal_events(Some(&pair[0]), &pair[1]);
    }
    let online = collector
        .signals
        .iter()
        .filter(|event| event.summary.contains("telemetry online"))
        .count();
    assert_eq!(online, 2);
}

#[test]
fn saturation_survives_gpu_busy_impact_deduplication() {
    let mut c = collector(FakeHost::default(), Platform::Linux, None);
    let before = Sample {
        impact: "LLM READY".into(),
        ..gpu_sample(20)
    };
    let after = Sample {
        impact: "GPU BUSY".into(),
        ..gpu_sample(99)
    };
    c.record_journal_events(None, &before);
    c.record_journal_events(Some(&before), &after);
    c.record_journal_events(Some(&after), &after);
    // One row carries both: the busy state and that it began saturated.
    let gpu_rows: Vec<_> = c
        .signals
        .iter()
        .filter(|e| e.state.starts_with("GPU"))
        .collect();
    assert_eq!(gpu_rows.len(), 1, "{:?}", journal(&c));
    assert!(
        gpu_rows[0].summary.ends_with(" · saturated"),
        "{:?}",
        journal(&c)
    );
}

#[test]
fn cached_tokens_count_from_when_mlxtop_started_watching() {
    let mut start = None;
    assert_eq!(crate::collector::watched(&mut start, "oMLX", 80_000_000), 0);
    assert_eq!(
        crate::collector::watched(&mut start, "oMLX", 80_030_000),
        30_000
    );
    // A restarted runtime counts again from its new total.
    assert_eq!(crate::collector::watched(&mut start, "oMLX", 5_000), 0);
    assert_eq!(crate::collector::watched(&mut start, "oMLX", 6_000), 1_000);
    // So does another runtime.
    assert_eq!(crate::collector::watched(&mut start, "vLLM", 9_000), 0);
}

#[test]
fn slow_readings_are_taken_every_few_polls_and_vm_stat_once_per_poll() {
    let host = macos_host();
    let mut collector = collector(host.clone(), Platform::MacOs, None);
    let before = host.calls().len();
    let first = collector.sample();
    let second = collector.sample();
    let calls: Vec<String> = host.calls().into_iter().skip(before).collect();
    let count = |prefix: &str| calls.iter().filter(|call| call.starts_with(prefix)).count();
    assert_eq!(count("/usr/bin/vm_stat"), 2, "one per poll: {calls:?}");
    assert_eq!(
        count("/usr/bin/notifyutil"),
        1,
        "thermal is read every few seconds"
    );
    assert_eq!(
        count("/usr/sbin/ioreg -r -d 1 -w 0 -c AppleSmartBattery"),
        1
    );
    // Between readings, the last one stands.
    assert_eq!(second.thermal, first.thermal);
    assert_eq!(second.thermal_state, first.thermal_state);
    assert_eq!(second.thermal_state.level, Some(ThermalLevel::Nominal));
    assert_eq!(second.system_power_mw, first.system_power_mw);
    // Five seconds on, they are read again.
    collector.slow_read_at = collector
        .slow_read_at
        .map(|at| at - std::time::Duration::from_secs(6));
    collector.sample();
    let again = host
        .calls()
        .into_iter()
        .skip(before)
        .filter(|c| c.starts_with("/usr/bin/notifyutil"))
        .count();
    assert_eq!(again, 2);
}

#[test]
fn a_completion_log_tail_that_starts_inside_a_character_is_still_read() {
    let home = TempDir::new("omlx-log-tail");
    // 256 KiB + 2 bytes: the tail starts one byte into a three-byte `→`.
    let mut text = String::from("x→");
    text.push_str(&"y".repeat(256 * 1024 - 2));
    text.push_str(
        "\nChat completion: model=qwen, 7 tokens in 1.0s (7.0 tok/s), prompt: 3, cached: 0\n",
    );
    home.write(".omlx-coding/logs/server.log", &text);
    let stats = read_latest_completion(&home.0.join(".omlx-coding/logs/server.log"))
        .expect("the tail must be decoded lossily");
    assert_eq!(stats.model.as_deref(), Some("qwen"));
}

fn scripted_macos_host(vm_stats: &[String], ps: &[&str]) -> FakeHost {
    let mut host = FakeHost::default()
        .command("/usr/sbin/sysctl -n hw.memsize", "38654705664\n")
        .command("/usr/sbin/sysctl -n hw.machine", "arm64\n")
        .command("/usr/sbin/sysctl -n iogpu.wired_limit_mb", "28000\n")
        .command("/usr/sbin/sysctl -n hw.pagesize", "16384\n")
        .command("/usr/sbin/ioreg -r -d 1 -w 0 -c IOAccelerator", IOREG_GPU)
        .command(
            "/usr/sbin/sysctl -n kern.memorystatus_vm_pressure_level",
            "1\n",
        )
        .command(
            "/usr/bin/memory_pressure -Q",
            "System-wide memory free percentage: 63%\n",
        )
        .command(
            "/usr/sbin/sysctl -n vm.swapusage",
            "total = 2048.00M  used = 512.00M  free = 1536.00M  (encrypted)\n",
        )
        .command(
            "/usr/bin/pmset -g therm",
            "Note: No thermal warning level has been recorded\n",
        )
        .command("/bin/date +%H:%M:%S %z", "12:00:01 -0500\n");
    for vm in vm_stats {
        host = host.command("/usr/bin/vm_stat", vm);
    }
    for listing in ps {
        host = host.command(
            "/bin/ps -axo pid=,rss=,%cpu=,%mem=,state=,pagein=,args=",
            listing,
        );
    }
    host
}

fn scripted_vm_stat(pageins: u64) -> String {
    format!(
        "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
Pages free:                               10000.\n\
Pages speculative:                         2000.\n\
Pages wired down:                         50000.\n\
Pages occupied by compressor:             10000.\n\
Pages stored in compressor:               40000.\n\
Anonymous pages:                         300000.\n\
File-backed pages:                       100000.\n\
Pages reactivated:                       700000.\n\
Compressions:                          90000000.\n\
Decompressions:                        40000000.\n\
Pageins:                               {pageins}.\n\
Pageouts:                                300000.\n\
Swapins:                                5000000.\n\
Swapouts:                               6000000.\n"
    )
}

#[test]
fn a_failed_counter_read_never_becomes_a_rate_baseline() {
    let host = scripted_macos_host(
        &[
            scripted_vm_stat(50_000_000),
            String::new(),
            scripted_vm_stat(50_000_010),
            scripted_vm_stat(50_000_020),
        ],
        &[MACOS_PS],
    );
    let mut collector = collector(host, Platform::MacOs, None);
    let samples: Vec<Sample> = (0..4)
        .map(|_| {
            thread::sleep(Duration::from_millis(20));
            collector.sample()
        })
        .collect();
    assert!(!samples[1].rate_ready, "an unread counter has no rate");
    assert!(
        !samples[2].rate_ready,
        "the next good read starts a new baseline"
    );
    assert_eq!(samples[2].swap_in, 0);
    assert!(samples[3].rate_ready);
    assert_eq!(samples[3].swap_in, 0, "swap-ins did not change");
    for sample in &samples {
        assert_ne!(sample.impact, "SWAP THRASHING");
    }
    assert!(!journal(&collector)
        .iter()
        .any(|(state, _)| state == "PAGING" || state == "SWAP THRASHING"));
}

#[test]
fn a_failed_linux_counter_read_never_becomes_a_rate_baseline() {
    let mut collector = collector(linux_host(), Platform::Linux, None);
    collector.sample();
    collector.host = Box::new(FakeHost::default());
    let sample = collector.sample();
    assert!(!sample.rate_ready);
    assert!(collector.previous.is_none());
}

#[test]
fn a_failed_process_listing_keeps_the_runtime_and_its_history() {
    let host = scripted_macos_host(&[scripted_vm_stat(1)], &[MACOS_PS, "", MACOS_PS, MACOS_PS]);
    let mut collector = collector(host, Platform::MacOs, None);
    let samples: Vec<Sample> = (0..4).map(|_| collector.sample()).collect();
    let first = &samples[0];
    assert!(first.llm_count > 0, "the fixture lists a runtime");
    for sample in &samples {
        assert_eq!(sample.llm_count, first.llm_count);
        assert_eq!(sample.llm_provider, first.llm_provider);
    }
    assert_eq!(collector.generation_history.len(), 4);
    let detected = journal(&collector)
        .iter()
        .filter(|(_, summary)| summary.starts_with("detected"))
        .count();
    assert!(detected <= 1, "{:?}", journal(&collector));
}

#[test]
fn repeated_failed_process_listings_stop_reusing_the_last_one() {
    let host = scripted_macos_host(&[scripted_vm_stat(1)], &[MACOS_PS, "", "", "", "", ""]);
    let mut collector = collector(host, Platform::MacOs, None);
    let samples: Vec<Sample> = (0..5).map(|_| collector.sample()).collect();
    assert!(samples[3].llm_count > 0);
    assert_eq!(samples[4].llm_count, 0);
}

#[test]
fn an_idle_sample_naming_another_model_does_not_restart_the_rate_charts() {
    let live = |model: &str, live: bool| Sample {
        llm_provider: "oMLX".into(),
        llm_model: model.into(),
        llm_source: TelemetrySource::Live,
        llm_generation_tps: Some(40.0),
        llm_generation_tps_live: live,
        ..Sample::default()
    };
    assert_eq!(
        crate::collector::rate_identity(&live("coder", true)),
        Some(("oMLX".into(), "coder".into()))
    );
    // Idle: oMLX keeps its last rate and names the first listed model.
    assert_eq!(crate::collector::rate_identity(&live("chat", false)), None);
    // A rate read from a log has no live flag but still names its model.
    let logged = Sample {
        llm_source: TelemetrySource::Log,
        ..live("second", false)
    };
    assert_eq!(
        crate::collector::rate_identity(&logged),
        Some(("oMLX".into(), "second".into()))
    );
}

#[test]
fn host_state_flaps_write_one_journal_row_each_way() {
    let mut collector = collector(linux_host(), Platform::Linux, None);
    let mut previous: Option<Sample> = None;
    for i in 0..16 {
        let sample = Sample {
            impact: if i % 2 == 0 {
                "HEAVY PAGING"
            } else {
                "MEMORY STRESS"
            }
            .into(),
            rate_ready: true,
            vm_available: true,
            ..Sample::default()
        };
        collector.record_journal_events(previous.as_ref(), &sample);
        previous = Some(sample);
    }
    let rows: Vec<String> = journal(&collector)
        .into_iter()
        .map(|(state, _)| state)
        .filter(|state| state == "HEAVY PAGING" || state == "MEMORY STRESS")
        .collect();
    assert!(rows.len() <= 4, "{rows:?}");
}

#[test]
fn a_stock_omlx_login_uses_the_key_in_its_own_settings() {
    let home = TempDir::new("omlx-stock-key");
    home.write(
        ".omlx/settings.json",
        r#"{"server":{"port":8123},"auth":{"api_key":"from-settings"}}"#,
    );
    let key = |provider: Option<&str>, omlx: Option<&str>, base: Option<&Path>| {
        omlx_api_key_from(
            provider.map(str::to_owned),
            None,
            omlx.map(str::to_owned),
            Some(&home.0),
            base,
        )
    };
    // The key set in mlxtop's Settings outranks what oMLX keeps for itself,
    // and gives way only to mlxtop's own variable.
    let configured = |provider: Option<&str>, set: &str| {
        omlx_api_key_from(
            provider.map(str::to_owned),
            Some(set.to_owned()),
            Some("from-omlx-env".into()),
            Some(&home.0),
            None,
        )
    };
    assert_eq!(
        configured(None, "from-config").as_deref(),
        Some("from-config")
    );
    assert_eq!(
        configured(Some("from-mlxtop"), "from-config").as_deref(),
        Some("from-mlxtop")
    );
    assert_eq!(configured(None, "  ").as_deref(), Some("from-omlx-env"));
    assert_eq!(key(None, None, None).as_deref(), Some("from-settings"));
    assert_eq!(
        key(None, Some("from-omlx-env"), None).as_deref(),
        Some("from-omlx-env")
    );
    assert_eq!(
        key(Some("from-mlxtop"), Some("x"), None).as_deref(),
        Some("from-mlxtop")
    );
    assert_eq!(
        key(Some("  "), None, None).as_deref(),
        Some("from-settings")
    );
    home.write(".config/omlx-coding/server.env", "API_KEY=from-env\n");
    assert_eq!(key(None, None, None).as_deref(), Some("from-env"));

    let other = TempDir::new("omlx-base-path");
    other.write(".omlx/settings.json", r#"{"auth":{"api_key":null}}"#);
    assert_eq!(read_omlx_settings_api_key(&other.0.join(".omlx")), None);
    other.write("base/settings.json", r#"{"auth":{"api_key":"from-base"}}"#);
    let bare = TempDir::new("omlx-no-wrapper");
    assert_eq!(
        omlx_api_key_from(None, None, None, Some(&bare.0), Some(&other.0.join("base"))).as_deref(),
        Some("from-base")
    );
    assert_eq!(
        omlx_api_key_from(None, None, None, Some(&bare.0), None),
        None
    );
}

#[test]
fn omlx_key_is_not_sent_without_a_detected_or_selected_runtime() {
    let home = TempDir::new("omlx-gate");
    home.write(".config/omlx-coding/server.env", "API_KEY=secret\n");
    let mut client = omlx_client(1, Some(home.0.clone()));
    client.login_allowed = false;
    client.login();
    assert!(client.session_cookie.is_none());
    assert!(client
        .runtime
        .probes
        .iter()
        .any(|probe| probe.issue == Some(crate::runtime_diagnostics::ProbeIssue::NotDetected)));
}

#[test]
fn a_refused_omlx_login_is_retried_once_a_minute_not_every_poll() {
    let home = TempDir::new("omlx-refused");
    home.write(".config/omlx-coding/server.env", "API_KEY=wrong\n");
    let (port, server) = serve(vec![reply("POST /admin/api/login ", 401, "{}")]);
    let mut client = omlx_client(port, Some(home.0.clone()));
    client.login();
    assert_eq!(server.join().unwrap().len(), 1);
    // The next attempt within a minute sends nothing.
    client.login();
    assert!(client.session_cookie.is_none());
}

#[test]
fn omlx_server_env_reads_exported_host_and_port() {
    let found = parse_omlx_server_env("export PORT=9000\nexport HOST='10.0.0.2'\n");
    assert_eq!(found.port, Some(9000));
    assert_eq!(found.host.as_deref(), Some("10.0.0.2"));
}

fn one_connection(
    reply: impl FnOnce(std::net::TcpStream) + Send + 'static,
) -> (u16, thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        reply(stream);
    });
    (port, handle)
}

#[test]
fn slow_responses_time_out_as_a_whole() {
    use std::io::Write as _;
    let (port, server) = one_connection(|mut stream| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n");
        for _ in 0..40 {
            if stream.write_all(b"x").is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
    let started = Instant::now();
    let agent = crate::http_client::pooled_agent();
    let reply = crate::http_client::http_request_with(
        &agent,
        ("127.0.0.1", port),
        "GET",
        "/health",
        &[],
        None,
        crate::http_client::PollContext::default(),
    );
    assert!(matches!(
        reply,
        Err(crate::runtime_diagnostics::ProbeIssue::Timeout)
    ));
    assert!(
        started.elapsed() < Duration::from_millis(2600),
        "{:?}",
        started.elapsed()
    );
    server.join().unwrap();
}

#[test]
fn a_complete_reply_on_a_kept_open_connection_is_read() {
    use std::io::{Read as _, Write as _};
    let (port, server) = one_connection(|mut stream| {
        let mut request = [0_u8; 512];
        let _ = stream.read(&mut request);
        let body = r#"{"default_model":"q"}"#;
        let _ = stream.write_all(
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(),
        );
        thread::sleep(Duration::from_millis(50));
        let _ = stream.write_all(body.as_bytes());
        // Keep the connection open well past the reply.
        thread::sleep(Duration::from_millis(1500));
    });
    let started = Instant::now();
    let agent = crate::http_client::pooled_agent();
    let reply = crate::http_client::http_request_with(
        &agent,
        ("localhost", port),
        "GET",
        "/health",
        &[],
        None,
        crate::http_client::PollContext::default(),
    )
    .expect("localhost reaches an IPv4-only server, and the reply ends at its length");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, r#"{"default_model":"q"}"#);
    assert!(started.elapsed() < Duration::from_millis(1000));
    server.join().unwrap();
}

#[test]
fn sampler_keeps_its_cadence_and_quit_does_not_wait_for_a_sample() {
    let host = linux_host();
    let sampler = Sampler::start(Duration::from_millis(200), move || {
        collector(host, Platform::Linux, None)
    });
    let first = sampler.views.recv_timeout(Duration::from_secs(10)).unwrap();
    let mut last = first;
    for _ in 0..5 {
        last = sampler.views.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    let _ = last;
    let started = Instant::now();
    drop(sampler);
    assert!(started.elapsed() < Duration::from_millis(500));
}

#[test]
fn an_unread_view_channel_holds_one_snapshot() {
    let host = linux_host();
    let sampler = Sampler::start(Duration::from_millis(5), move || {
        collector(host, Platform::Linux, None)
    });
    thread::sleep(Duration::from_millis(300));
    // Pause before counting: a sampler still writing every 5 ms can add a
    // snapshot while the queue is being read, which a slow runner counts.
    sampler.send(SamplerCommand::SetPaused(true));
    thread::sleep(Duration::from_millis(200));
    let waiting = sampler.views.try_iter().count();
    assert!(waiting <= 1, "{waiting} snapshots queued");
}

#[test]
fn sampler_try_recv_latest_prefers_newer_parked_frame_over_stale_queued_one() {
    let (commands, _receiver) = mpsc::channel();
    let (sender, views) = mpsc::sync_channel(1);
    let sampler = Sampler {
        commands,
        views,
        latest_view: Default::default(),
        handle: None,
        progress: Default::default(),
    };
    let mut stale = empty_view();
    stale.current.sequence = 1;
    sender.send(stale).unwrap();
    let mut newer = empty_view();
    newer.current.sequence = 2;
    *sampler.latest_view.lock().unwrap() = Some(newer);
    assert_eq!(sampler.try_recv_latest().unwrap().current.sequence, 2);
    assert!(matches!(
        sampler.try_recv_latest(),
        Err(mpsc::TryRecvError::Empty)
    ));
}

#[test]
fn a_saved_history_length_reaches_the_running_sampler() {
    let sampler = Sampler::start(Duration::from_millis(20), || {
        collector(linux_host(), Platform::Linux, None)
    });
    let mut view = recv_view(&sampler);
    while view.load_history.len() < 3 {
        view = recv_view(&sampler);
    }
    sampler.send(SamplerCommand::SetHistory(1));
    // The next views are trimmed to the new length.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let view = recv_view(&sampler);
        if view.load_history.len() == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "history was never trimmed");
    }
}

#[test]
fn a_zero_gpu_reading_while_generating_on_unified_memory_is_not_taken() {
    let generating = |gpu| Sample {
        llm_generation_tps_live: true,
        llm_generation_tps: Some(90.0),
        gpu_util: Some(gpu),
        ..Sample::default()
    };
    let previous = generating(99);
    // Apple's counter between its updates: the last real reading stands.
    let mut sample = generating(0);
    steady_gpu_reading(&mut sample, Some(&previous));
    assert_eq!(sample.gpu_util, Some(99));
    // With none before it, the reading is unread, never idle.
    let mut sample = generating(0);
    steady_gpu_reading(&mut sample, None);
    assert_eq!(sample.gpu_util, None);
    // A real reading, or a GPU with nothing generating, is taken as read.
    let mut sample = generating(40);
    steady_gpu_reading(&mut sample, Some(&previous));
    assert_eq!(sample.gpu_util, Some(40));
    let mut idle = Sample {
        gpu_util: Some(0),
        ..Sample::default()
    };
    steady_gpu_reading(&mut idle, Some(&previous));
    assert_eq!(idle.gpu_util, Some(0));
}

/// The load bands describe utilization in every runtime phase.
#[test]
fn gpu_history_preserves_configured_load_bands_in_every_phase() {
    let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
    collector.thresholds.gpu_warn_load = 65;
    collector.thresholds.gpu_critical_load = 85;
    for status in ["prefilling", "generating", "untracked", "idle"] {
        for (load, tone) in [
            (None, Tone::Muted),
            (Some(64), Tone::Green),
            (Some(65), Tone::Yellow),
            (Some(85), Tone::Red),
            (Some(99), Tone::Red),
        ] {
            collector.conclude(
                Sample {
                    llm_provider: "oMLX".into(),
                    llm_status: status.into(),
                    gpu_util: load,
                    ..Sample::default()
                },
                Instant::now(),
            );
            let point = collector.view.gpu_history.back().unwrap();
            assert_eq!(
                (point.value, point.tone),
                (load.map(u64::from), tone),
                "{status}"
            );
        }
    }
}

/// mlxtop started after a request's prefill: no poll saw its cached prefix.
/// oMLX adds its prompt and cached tokens to its totals as it ends, and
/// prompt load's bar takes the count from them.
#[test]
fn a_request_joined_after_its_prefill_takes_its_cached_count_from_the_totals() {
    let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
    let request = crate::domain::RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "joined".into(),
        prompt: 56_533,
        output: Some(100),
        output_tps: Some(55.0),
        ..Default::default()
    };
    let poll = |requests: Vec<crate::domain::RequestUsage>, totals: (u64, u64)| Sample {
        llm_provider: "oMLX".into(),
        llm_model: "m".into(),
        llm_source: TelemetrySource::Live,
        llm_status: if requests.is_empty() {
            "idle"
        } else {
            "generating"
        }
        .into(),
        llm_requests: requests,
        llm_total_prompt_tokens: Some(totals.0),
        llm_total_cached_tokens: Some(totals.1),
        updated: format!("20:26:{:02}", totals.0 % 60),
        ..Sample::default()
    };
    collector.conclude(poll(vec![request.clone()], (1_000, 500)), Instant::now());
    collector.conclude(poll(vec![request.clone()], (1_000, 500)), Instant::now());
    let entry = |collector: &Collector| collector.view.request_history.entries[0].usage.cached;
    assert_eq!(entry(&collector), None);
    collector.conclude(poll(Vec::new(), (57_533, 51_800)), Instant::now());
    assert_eq!(entry(&collector), Some(51_300));
}

/// oMLX's prefill row gives only the part of a prompt its cache did not
/// hold as the prompt's size; the answer's row gives the whole prompt. The
/// totals as it ends are matched to the whole prompt, so a request that hit
/// the cache gets its count (it used to stay unknown, grey).
#[test]
fn a_cached_prompt_first_seen_reading_its_new_part_takes_its_count_from_the_totals() {
    let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
    let reading = crate::domain::RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "hit".into(),
        prompt: 400,
        prefilled: Some(0),
        ..Default::default()
    };
    let answering = crate::domain::RequestUsage {
        prompt: 3_400,
        prefilled: None,
        output: Some(20),
        output_tps: Some(70.0),
        ..reading.clone()
    };
    let poll =
        |requests: Vec<crate::domain::RequestUsage>, totals: (u64, u64), second: u64| Sample {
            llm_provider: "oMLX".into(),
            llm_model: "m".into(),
            llm_source: TelemetrySource::Live,
            llm_status: if requests.is_empty() {
                "idle"
            } else {
                "generating"
            }
            .into(),
            llm_requests: requests,
            llm_total_prompt_tokens: Some(totals.0),
            llm_total_cached_tokens: Some(totals.1),
            updated: format!("20:26:{second:02}"),
            ..Sample::default()
        };
    collector.conclude(poll(vec![reading], (1_000, 0), 1), Instant::now());
    collector.conclude(poll(vec![answering.clone()], (1_000, 0), 2), Instant::now());
    collector.conclude(poll(vec![answering], (1_000, 0), 3), Instant::now());
    collector.conclude(poll(Vec::new(), (4_400, 3_000), 4), Instant::now());
    let entry = &collector.view.request_history.entries[0].usage;
    assert_eq!((entry.prompt, entry.cached), (3_400, Some(3_000)));
}

#[test]
fn sustained_gpu_load_keeps_its_trace_and_graded_number_in_every_theme() {
    use crate::chart_navigation::Chart;
    use crate::theme::{Theme, RED};
    use ratatui::{backend::TestBackend, Terminal};

    let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
    for _ in 0..12 {
        collector.conclude(
            Sample {
                llm_status: "prefilling".into(),
                gpu_util: Some(99),
                ..Sample::default()
            },
            Instant::now(),
        );
    }
    let mut app = crate::tests::test_app(0);
    app.collector = collector.view.clone();
    app.charts.focused = Chart::Gpu;
    for expanded in [false, true] {
        app.charts.expanded = expanded;
        for theme in [
            Theme::Dark,
            Theme::Light,
            Theme::Contrast,
            Theme::Colorblind,
            Theme::Terminal,
        ] {
            app.theme = theme;
            let mut terminal = Terminal::new(TestBackend::new(160, 48)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let regions = app.charts.regions.borrow();
            let (_, area) = regions
                .iter()
                .find(|(chart, _)| *chart == Chart::Gpu)
                .unwrap();
            let x = area.right() - 2;
            let buffer = terminal.backend().buffer();
            assert!((area.top() + 1..area.bottom() - 1)
                .any(|y| buffer[(x, y)].fg == theme.color(RED, false)));
            assert!((area.left()..area.right()).any(|x| {
                let c = &buffer[(x, area.top())];
                c.symbol() == "%" && c.fg == theme.color(RED, false)
            }));
        }
    }
}

/// Each sample keeps the speed of every request writing its answer, one to
/// one with the summed speed, for the generation chart's request lanes.
#[test]
fn each_generating_request_keeps_its_own_speed_beside_the_sum() {
    let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
    let request = |id: &str, tps: Option<f64>| crate::domain::RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt: 1_000,
        output: Some(100),
        output_tps: tps,
        ..Default::default()
    };
    let poll = |requests: Vec<crate::domain::RequestUsage>, second: u64| Sample {
        llm_provider: "oMLX".into(),
        llm_model: "m".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "generating".into(),
        llm_generation_tps: Some(50.0),
        llm_generation_tps_live: true,
        llm_requests: requests,
        updated: format!("20:26:{second:02}"),
        ..Sample::default()
    };
    collector.conclude(
        poll(vec![request("a", Some(30.0)), request("b", Some(20.0))], 1),
        Instant::now(),
    );
    // A missing rate leaves a gap for that writer alone.
    collector.conclude(
        poll(vec![request("a", None), request("b", Some(20.0))], 2),
        Instant::now(),
    );
    // A request still reading its prompt is not writing an answer.
    let mut reading = request("c", Some(9.0));
    reading.prefilled = Some(10);
    collector.conclude(
        poll(vec![request("a", Some(31.0)), reading], 3),
        Instant::now(),
    );
    let speeds: Vec<_> = collector.view.generation_requests.iter().cloned().collect();
    assert_eq!(
        speeds,
        vec![
            vec![("a".to_owned(), 300), ("b".to_owned(), 200)],
            vec![("b".to_owned(), 200)],
            vec![("a".to_owned(), 310)],
        ]
    );
    assert_eq!(
        collector.view.generation_requests.len(),
        collector.view.generation_history.len()
    );
}

#[test]
fn the_apple_gpu_s_power_and_clock_come_from_two_polls_of_its_counters() {
    use crate::ioreport::{ClockTables, Snapshot, States};
    let start = std::time::Instant::now();
    let gpu = |busy: u64| States {
        states: vec![("OFF".into(), 0), ("P1".into(), 0), ("P2".into(), busy)],
    };
    let snapshot = |seconds: u64, energy: u64, busy: u64| Snapshot {
        at: start + Duration::from_secs(seconds),
        gpu_energy_nj: Some(energy),
        gpu: Some(gpu(busy)),
        efficiency: Vec::new(),
        performance: Vec::new(),
        tables: ClockTables {
            gpu: vec![338, 1578],
            ..ClockTables::default()
        },
    };
    let host = macos_host()
        .soc(snapshot(0, 0, 0))
        .soc(snapshot(2, 17_000_000_000, 48_000_000));
    let mut collector = collector(host, Platform::MacOs, None);
    // The first poll has nothing to compare with.
    assert_eq!(collector.sample().soc, None);
    let sample = collector.sample();
    let soc = sample.soc.expect("the second poll compares");
    assert_eq!(soc.gpu_mw, Some(8_500));
    assert_eq!(soc.gpu_clock(), Some((1578, Some(1578))));
    let line = sample_log_details(&sample, 0);
    assert!(
        line.ends_with(" gpu_mw=8500 gpu_mhz=1578 gpu_active=100"),
        "{line}"
    );
    // The GPU's load is its busy share over the poll, not ioreg's
    // moment's reading (which swings 0 → 100% within a second).
    assert_eq!(sample.gpu_util, Some(100));
    // The GPU chart's power line gets a point each poll, empty before the
    // first comparison; at its top clock the GPU is not held back.
    let power = &collector.view.gpu_power_history;
    assert_eq!(collector.view.gpu_temperature_history.len(), power.len());
    assert!(collector
        .view
        .gpu_temperature_history
        .iter()
        .all(|p| p.value.is_none()));
    assert_eq!(
        power.iter().map(|point| point.value).collect::<Vec<_>>(),
        [None, Some(8_500)]
    );
    assert_eq!(power.back().unwrap().tone, Tone::Blue);
}

/// Replays a recording (`--record`) through the collector and checks the
/// Overview's title over it: a healthy title holds five seconds before
/// another healthy title takes its place, and once a usual speed is known
/// the host is not said to be learning it again. KEPT, optional, is the
/// usual speeds the run was judged against.
/// MLXTOP_TAKE=take.jsonl MLXTOP_KEPT=baselines.json cargo test replay_verdict_titles -- --ignored --nocapture
#[test]
#[ignore = "needs a recording: MLXTOP_TAKE"]
fn replay_verdict_titles() {
    let take = std::env::var("MLXTOP_TAKE").expect("MLXTOP_TAKE");
    let (samples, _) =
        crate::recording::read_counted(std::io::BufReader::new(std::fs::File::open(take).unwrap()))
            .unwrap();
    let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
    if let Some(kept) = std::env::var("MLXTOP_KEPT")
        .ok()
        .filter(|kept| !kept.is_empty())
    {
        collector.correlation = crate::analysis::CorrelationEngine::with_baselines(
            crate::baseline_store::Baselines::read_only(std::path::Path::new(&kept)).unwrap(),
        );
    }
    let healthy = |title: &str| {
        title == "Healthy · no bottleneck"
            || title == "Host healthy · learning usual speed"
            || title.ends_with(" below usual · checking")
    };
    let (mut usual_known, mut switches, mut unheld_switches) = (false, 0, 0);
    let mut last: Option<(String, String)> = None;
    for sample in samples {
        collector.conclude(sample, Instant::now());
        let view = collector.view();
        usual_known |= view.current.correlation.usual_speed.is_some();
        let held = crate::diagnosis::assess_overview(&view).title;
        let unheld = crate::diagnosis::assess_overview_unheld(&view).title;
        eprintln!("{} {held:<45} {unheld}", view.current.updated);
        if usual_known {
            assert_ne!(
                held, "Host healthy · learning usual speed",
                "{}",
                view.current.updated
            );
        }
        if let Some((held_before, unheld_before)) = &last {
            if healthy(held_before) && healthy(&held) && *held_before != held {
                switches += 1;
            }
            if healthy(unheld_before) && healthy(&unheld) && *unheld_before != unheld {
                unheld_switches += 1;
            }
        }
        last = Some((held, unheld));
    }
    eprintln!("healthy title switches: {switches} held, {unheld_switches} unheld");
    assert!(switches <= unheld_switches);
}

#[test]
fn a_llama_servers_gguf_is_its_own_never_a_server_beside_it() {
    let chat = "llama-server -m /models/Qwen3-8B-Q4_K_M.gguf --port 8080";
    let embed = "llama-server --embedding -m /models/nomic-embed-v2.gguf --port 8081";
    let path = |path: &str| Some(PathBuf::from(path));
    // The absolute path /props gives is the polled server's.
    assert_eq!(
        crate::collector::llama_weights_file(path("/models/Qwen3-8B-Q4_K_M.gguf"), &[embed, chat]),
        path("/models/Qwen3-8B-Q4_K_M.gguf")
    );
    // A relative one is the process file of its name.
    assert_eq!(
        crate::collector::llama_weights_file(
            path("../models/Qwen3-8B-Q4_K_M.gguf"),
            &[embed, chat]
        ),
        path("/models/Qwen3-8B-Q4_K_M.gguf")
    );
    // No path: the only server's file, and none when two run.
    assert_eq!(
        crate::collector::llama_weights_file(None, &[chat]),
        path("/models/Qwen3-8B-Q4_K_M.gguf")
    );
    assert_eq!(
        crate::collector::llama_weights_file(None, &[embed, chat]),
        None
    );
    assert_eq!(
        crate::collector::llama_weights_file(path("other.gguf"), &[embed, chat]),
        None
    );
}

/// The GPU's wired limit can be changed while mlxtop runs (by hand, or by a
/// runtime as it loads and unloads a model): it is read again every ten
/// samples, so the memory panel's room and scale follow it.
#[test]
fn a_gpu_wired_limit_changed_while_running_is_read_again() {
    let mib = 1024 * 1024;
    // Startup reads 28000 MB; the next reads say the limit was reset (0),
    // then set to 16 GiB.
    let host = scripted_macos_host(&[scripted_vm_stat(1)], &[MACOS_PS])
        .command("/usr/sbin/sysctl -n iogpu.wired_limit_mb", "0\n")
        .command("/usr/sbin/sysctl -n iogpu.wired_limit_mb", "16384\n");
    let mut collector = collector(host, Platform::MacOs, None);
    let limits: Vec<Option<u64>> = (0..21)
        .map(|_| collector.sample().metal.resource_limit)
        .collect();
    assert_eq!(limits[0], Some(28000 * mib), "{limits:?}");
    // Nine samples keep what startup read; the tenth reads it again.
    assert_eq!(limits[8], Some(28000 * mib), "{limits:?}");
    assert_eq!(limits[9], None, "a reset limit is no limit: {limits:?}");
    assert_eq!(limits[19], Some(16384 * mib), "{limits:?}");
}

// --- the KV cache chart grades a reading as a whole --------------------------

/// Splash counts what a request restores from the cache once, when it
/// starts, and what it computes over the seconds after, a chunk at a time:
/// graded poll by poll, a request 98% cached was one good interval and a
/// run of misses. The polls below are as its server gave them.
#[test]
fn a_request_read_over_several_polls_is_graded_as_one_reading() {
    let mut stretch = ReadingStretch::default();
    let a = || vec!["3390".to_owned()];
    // The restore, then the rest computed 2,048 tokens at a time, with
    // polls between in which nothing is counted.
    let polls = [
        Some((20_686, 18_528)),
        None,
        Some((2_048, 0)),
        Some((2_048, 0)),
        Some((0, 0)),
        Some((2_048, 0)),
        Some((4_096, 0)),
        None,
        // Its last tokens, counted as it starts to answer.
        Some((2_121, 0)),
    ];
    let shares: Vec<Option<f64>> = polls
        .into_iter()
        .map(|tokens| stretch.observe(tokens, a()))
        .collect();
    let read: Vec<f64> = shares.iter().flatten().copied().collect();
    assert_eq!(shares.iter().filter(|share| share.is_none()).count(), 3);
    assert!((read[0] - 89.6).abs() < 0.1, "{read:?}");
    // Never a miss: the share falls to what the request as a whole had.
    assert!(read.windows(2).all(|pair| pair[1] < pair[0]), "{read:?}");
    assert!((read.last().unwrap() - 56.1).abs() < 0.1, "{read:?}");
    assert_eq!(stretch.share(), read.last().copied());
    // It answers: nothing is read, and nothing is drawn.
    assert_eq!(stretch.observe(None, a()), None);
    assert_eq!(stretch.share(), None);
    // It is gone, and the next poll's tokens are a reading of their own.
    assert_eq!(stretch.observe(None, Vec::new()), None);
    assert_eq!(stretch.observe(Some((1_000, 1_000)), a()), Some(100.0));
}

/// A prompt that misses is a miss for as long as it is read, also right
/// after one that hit and beside one still being read.
#[test]
fn a_request_that_starts_is_graded_on_its_own() {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    let mut stretch = ReadingStretch::default();
    assert_eq!(
        stretch.observe(Some((100_000, 100_000)), ids(&["a"])),
        Some(100.0)
    );
    // `b` starts in the very next poll, with nothing in the cache.
    assert_eq!(stretch.observe(Some((4_000, 0)), ids(&["b"])), Some(0.0));
    assert_eq!(stretch.observe(Some((4_000, 0)), ids(&["b"])), Some(0.0));
    // `c` joins while `b` reads, and finds its prompt cached.
    let joined = stretch
        .observe(Some((54_000, 50_000)), ids(&["b", "c"]))
        .unwrap();
    assert!((joined - 92.6).abs() < 0.1, "{joined}");
    // `b` ends; `c` reads on in the same stretch.
    let on = stretch.observe(Some((1_000, 0)), ids(&["c"])).unwrap();
    assert!((on - 90.9).abs() < 0.1, "{on}");
}

/// The prompts a stretch's tokens belong to are those being read, and
/// where the runtime counts them as the request already answers (a short
/// prompt, a long one's last chunk), the requests that began the stretch:
/// a new conversation's first prompt is not graded as a missed follow-up.
#[test]
fn tokens_counted_as_a_request_answers_are_still_its_prompt() {
    let request = |id: &str, prefilled: Option<u64>| crate::domain::RequestUsage {
        id: id.into(),
        prompt: 805,
        prefilled,
        ..Default::default()
    };
    let ids = |requests: &[crate::domain::RequestUsage]| {
        requests.iter().map(|r| r.id.clone()).collect::<Vec<_>>()
    };
    let names = |readers: Vec<&crate::domain::RequestUsage>| {
        readers.iter().map(|r| r.id.clone()).collect::<Vec<_>>()
    };
    let mut stretch = ReadingStretch::default();
    // An 805-token prompt, first seen as it answers: its tokens are its own.
    let answering = [request("a", None)];
    stretch.observe(Some((805, 0)), ids(&answering));
    assert_eq!(names(stretch.readers(&answering)), ["a"]);
    // `b` starts and reads beside it: the prompt in hand is `b`'s.
    let beside = [request("a", None), request("b", Some(2_048))];
    stretch.observe(Some((2_048, 0)), ids(&beside));
    assert_eq!(names(stretch.readers(&beside)), ["b"]);
    // `b`'s last tokens come as it answers too: still `b`'s, not `a`'s.
    let both = [request("a", None), request("b", None)];
    stretch.observe(Some((500, 0)), ids(&both));
    assert_eq!(names(stretch.readers(&both)), ["b"]);
    // A request still queued reads nothing.
    let mut queued = request("c", None);
    queued.queued = true;
    stretch.observe(None, Vec::new());
    assert!(stretch.readers(&[queued]).is_empty());
    // No request list: nobody to name.
    stretch.observe(Some((1_000, 0)), Vec::new());
    assert!(stretch.readers(&[]).is_empty());
}

/// A short prompt is counted in the poll its request first appears in,
/// already answering. The request history meets the request in that same
/// poll, after the bar is drawn; the bar must still come out as a new
/// conversation's (not graded), and a follow-up's miss as a miss. As on
/// the server: three one-off calls of about 800 tokens, nothing cached.
#[test]
fn a_prompt_counted_in_the_poll_its_request_appears_is_graded_as_its_conversations() {
    let mut collector = collector(FakeHost::default(), Platform::MacOs, None);
    let request = |id: &str, prompt: u64| crate::domain::RequestUsage {
        provider: "Splash".into(),
        model: "m".into(),
        id: id.into(),
        prompt,
        output: Some(20),
        ..Default::default()
    };
    let mut second = 0;
    let mut poll = |collector: &mut Collector,
                    requests: Vec<crate::domain::RequestUsage>,
                    tokens: Option<(u64, u64)>| {
        second += 1;
        collector.reading_stretch.observe(
            tokens,
            requests.iter().map(|request| request.id.clone()).collect(),
        );
        collector.conclude(
            Sample {
                llm_provider: "Splash".into(),
                llm_model: "m".into(),
                llm_source: TelemetrySource::Live,
                llm_status: if requests.is_empty() {
                    "idle"
                } else {
                    "generating"
                }
                .into(),
                llm_requests: requests,
                updated: format!("21:06:{second:02}"),
                ..Sample::default()
            },
            Instant::now(),
        );
        let point = collector.view.cache_history.back().unwrap();
        (
            point.value,
            point.tone,
            point.split.map(|split| split.upper_tone),
        )
    };
    // Two one-off calls, each seen first with its prompt already counted.
    for (id, prompt) in [("1", 824), ("2", 789)] {
        assert_eq!(
            poll(&mut collector, vec![request(id, prompt)], Some((prompt, 0))),
            (Some(0), Tone::Cyan, Some(Tone::Blue)),
            "request {id}"
        );
        assert_eq!(poll(&mut collector, Vec::new(), None).0, None);
    }
    // A follow-up of the second (its prompt grown) that finds nothing
    // cached is a miss, also when counted in its first poll.
    assert_eq!(
        poll(&mut collector, vec![request("3", 1_400)], Some((1_400, 0))),
        (Some(0), Tone::Red, Some(Tone::Red))
    );
}

/// A runtime that lists no requests gives nothing to tell two prompts
/// apart: each interval is graded on its own, as it always was.
#[test]
fn without_a_request_list_each_interval_is_its_own() {
    let mut stretch = ReadingStretch::default();
    assert_eq!(
        stretch.observe(Some((1_000, 1_000)), Vec::new()),
        Some(100.0)
    );
    assert_eq!(stretch.observe(Some((1_000, 0)), Vec::new()), Some(0.0));
    assert_eq!(stretch.observe(Some((1_000, 500)), Vec::new()), Some(50.0));
}

#[test]
fn linux_file_io_needs_two_valid_intervals_and_excludes_swap() {
    let host = FakeHost::default()
        .command("getconf PAGESIZE", "4096\n")
        .file("/proc/vmstat", "pswpin 1\npswpout 2\n")
        .file(
            "/proc/vmstat",
            "pswpin 2\npswpout 3\npgpgin 100\npgpgout 200\n",
        )
        .file(
            "/proc/vmstat",
            "pswpin 3\npswpout 5\npgpgin 112\npgpgout 208\n",
        )
        .file("/proc/vmstat", "pswpin 4\npswpout 6\npgpgin 5\npgpgout 6\n");
    let mut collector = collector(host.clone(), Platform::Linux, None);
    assert!(!collector.sample().linux_file_paging);
    assert!(!collector.sample().linux_file_paging);
    let measured = collector.sample();
    assert!(measured.linux_file_paging);
    assert!(measured.page_in > 0);
    assert_eq!(measured.page_out, 0);
    assert!(!collector.sample().linux_file_paging);
    assert_eq!(
        host.calls()
            .iter()
            .filter(|cmd| *cmd == "getconf PAGESIZE")
            .count(),
        1
    );
}

#[test]
fn one_prompt_uses_chunk_time_between_progress_updates() {
    let mut c = collector(FakeHost::default(), Platform::MacOs, None);
    let poll = |s: u64, done, rate: Option<f64>| {
        let observed = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(s));
        Sample {
            updated: format!("00:00:{s:02}"),
            llm_source: TelemetrySource::Live,
            llm_provider: "Splash".into(),
            llm_model: "m".into(),
            llm_status: "prefilling".into(),
            llm_active_requests: Some(1),
            llm_observed_at: observed,
            llm_prefill_tps: rate,
            llm_prefill_tps_live: rate.is_some(),
            llm_requests: vec![crate::domain::RequestUsage {
                id: "long".into(),
                provider: "Splash".into(),
                model: "m".into(),
                prompt: 104_246,
                prefilled: Some(done),
                observed_at: observed,
                ..Default::default()
            }],
            ..Default::default()
        }
    };
    // An unchanged counter before Splash publishes its first timed chunk
    // cannot establish a zero rate, even if older prompts have history.
    let mut cold = collector(FakeHost::default(), Platform::MacOs, None);
    cold.conclude(poll(1, 18_144, None), Instant::now());
    cold.conclude(poll(2, 18_144, None), Instant::now());
    let mut cold_app = crate::tests::test_app(0);
    cold_app.collector = cold.view.clone();
    let cold_view = crate::tests::render_app(&cold_app, 166, 42);
    assert!(
        !cold_view.contains("0.0 tok/s") && cold_view.contains("measuring"),
        "{cold_view}"
    );
    assert_eq!(cold.view.prefill_history.back().unwrap().value, None);
    // Splash publishes a whole chunk every few polls. Its measured GPU
    // time gives a rate both on the update and between updates.
    c.conclude(poll(1, 20_480, None), Instant::now());
    for second in 2..=8 {
        let done = if second < 7 { 22_528 } else { 24_576 };
        let tps = if second < 7 { 409.6 } else { 396.0 };
        c.conclude(poll(second, done, Some(tps)), Instant::now());
        let value = (tps * 10.0) as u64;
        assert_eq!(c.view.prefill_history.back().unwrap().value, Some(value));
        assert_eq!(
            c.view
                .request_history
                .prefill_requests
                .back()
                .unwrap()
                .as_slice(),
            &[("long".to_owned(), value)]
        );
    }
    let mut app = crate::tests::test_app(0);
    app.collector = c.view.clone();
    let card = crate::tests::render_view(166, 8, |f| app.draw_unified_requests_chart(f, f.area()));
    assert!(
        card.contains("79,670 remaining") && card.contains("ETA") && !card.contains("0.0 tok/s"),
        "{card}"
    );
    let chart = crate::tests::render_view(43, 10, |f| {
        app.render_indicator_chart(
            f,
            f.area(),
            "prefill",
            &app.collector.prefill_history,
            ChartMetric::Prefill,
        )
    });
    assert!(chart.contains("live 396.0 tok/s"), "{chart}");
    // A user-sized three-row card keeps progress visible, even when
    // another request starts waiting.
    let mut layout = app.charts.arrangement.get();
    layout.rows = Some([17., 11., 3., 6.]);
    app.charts.arrangement.set(layout);
    let overview = crate::tests::render_app(&app, 166, 42);
    let strip = overview
        .lines()
        .skip_while(|row| !row.contains("requests & queue"))
        .take(3)
        .collect::<Vec<_>>()
        .join("\n");
    for piece in ["#1", "23%", "24,576 / 104,246", "left", "╰"] {
        assert!(strip.contains(piece), "missing {piece} in {strip}");
    }
    assert!(!strip.contains("0 queued"));
    app.collector.current.llm_waiting_requests = Some(1);
    let queued = crate::tests::render_app(&app, 166, 42);
    assert!(
        queued.contains("1 queued") && queued.contains("24,576 / 104,246"),
        "{queued}"
    );
    let old = poll(8, 24_576, Some(396.0));
    let lanes = |sample: Sample| {
        let mut reader = collector(FakeHost::default(), Platform::MacOs, None);
        reader.conclude(old.clone(), Instant::now());
        reader.conclude(sample, Instant::now());
        reader
            .view
            .request_history
            .prefill_requests
            .pop_back()
            .unwrap()
    };
    // Do not borrow another reader's rate or override an actual stop.
    let mut next = poll(9, 24_576, Some(0.0));
    assert_eq!(lanes(next.clone()), [("long".into(), 0)]);
    next.llm_prefill_tps = Some(396.0);
    next.llm_active_requests = Some(2);
    assert!(lanes(next.clone()).is_empty());
    next.llm_status = "stale".into();
    assert!(lanes(next.clone()).is_empty());
    // Runtimes without a live reading can still measure the counter.
    assert_eq!(lanes(poll(9, 24_776, None)), [("long".into(), 2000)]);
}

#[test]
fn parallel_prompts_have_independent_rates_and_remaining_times() {
    let mut c = collector(FakeHost::default(), Platform::MacOs, None);
    let reading = |id: &str, done| crate::domain::RequestUsage {
        provider: "Splash".into(),
        model: "m".into(),
        id: id.into(),
        prompt: 23_353,
        prefilled: Some(done),
        ..Default::default()
    };
    let poll = |second, a, b| Sample {
        updated: format!("00:00:{second:02}"),
        llm_provider: "Splash".into(),
        llm_model: "m".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_active_requests: Some(2),
        llm_prefill_tps_live: true,
        llm_prefill_tps: Some(342.1),
        llm_observed_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(second)),
        llm_requests: [reading("a", a), reading("b", b)]
            .into_iter()
            .map(|mut r| {
                r.observed_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(second));
                r
            })
            .collect(),
        ..Default::default()
    };
    let first = poll(1, 20_000, 22_584);
    let rates = |sample| {
        let mut reader = collector(FakeHost::default(), Platform::MacOs, None);
        reader.conclude(first.clone(), Instant::now());
        reader.conclude(sample, Instant::now());
        reader
            .view
            .request_history
            .prefill_requests
            .pop_back()
            .unwrap()
    };
    let mut next = poll(3, 20_600, 22_784);
    next.llm_requests[0].cached = Some(20_400);
    next.llm_requests[1].prefilled = Some(400);
    assert_eq!(rates(next.clone()), vec![("a".to_owned(), 1000)]);
    next.llm_requests[0].queued = true;
    assert!(rates(next).is_empty());
    assert!(rates(first.clone()).is_empty());
    c.conclude(first, Instant::now());
    let mut app = crate::tests::test_app(0);
    app.collector = c.view.clone();
    let before =
        crate::tests::render_view(166, 8, |f| app.draw_unified_requests_chart(f, f.area()));
    assert!(
        !before.contains("ETA") && !before.contains("s left"),
        "{before}"
    );
    c.conclude(poll(3, 20_600, 22_784), Instant::now());
    app.collector = c.view.clone();
    let screen =
        crate::tests::render_view(166, 8, |f| app.draw_unified_requests_chart(f, f.area()));
    assert_eq!(screen.matches("2 active").count(), 1, "{screen}");
    assert!(
        screen.contains("569 remaining") && screen.contains("100.0 tok/s"),
        "{screen}"
    );
    for width in [100, 166] {
        let card =
            crate::tests::render_view(width, 8, |f| app.draw_unified_requests_chart(f, f.area()));
        assert_eq!(card.matches("97%").count(), 1, "{card}");
        assert!(
            card.lines().nth(2).unwrap().contains("569 remaining"),
            "{card}"
        );
        assert_ne!(
            card.contains("recent 2"),
            card.contains("2 requests shown"),
            "{card}"
        );
    }
    let overview = crate::tests::render_view(43, 10, |f| {
        app.render_indicator_chart(
            f,
            f.area(),
            "prefill",
            &app.collector.prefill_history,
            ChartMetric::Prefill,
        )
    });
    assert!(
        overview.contains("engine 342.1 tok/s") && !overview.contains("#1"),
        "{overview}"
    );
    app.charts.expanded = true;
    let chart = crate::tests::render_view(43, 10, |f| {
        app.render_indicator_chart(
            f,
            f.area(),
            "prefill",
            &app.collector.prefill_history,
            ChartMetric::Prefill,
        )
    });
    for word in ["#1", "#2", "300.0", "100.0", "engine 342.1 tok/s"] {
        assert!(chart.contains(word), "{chart}");
    }
    // Individual estimates use different intervals. They cannot stand in
    // for a missing engine reading on the Overview chart.
    let mut missing = poll(4, 20_900, 22_884);
    missing.llm_prefill_tps = None;
    missing.llm_prefill_tps_live = false;
    let mut partial = collector(FakeHost::default(), Platform::MacOs, None);
    partial.conclude(poll(3, 20_600, 22_784), Instant::now());
    partial.conclude(missing, Instant::now());
    assert_eq!(partial.view.prefill_history.back().unwrap().value, None);
    assert_eq!(
        partial
            .view
            .request_history
            .prefill_requests
            .back()
            .unwrap()
            .len(),
        2
    );
    app.collector = partial.view;
    let chart = crate::tests::render_view(43, 10, |f| {
        app.render_indicator_chart(
            f,
            f.area(),
            "prefill",
            &app.collector.prefill_history,
            ChartMetric::Prefill,
        )
    });
    for word in ["measuring", "300.0", "100.0"] {
        assert!(chart.contains(word), "{chart}");
    }
    app.collector = c.view.clone();
    // The engine reports a timed rate every poll, while each request
    // advances only at its own chunk boundary.
    let mut chunks = collector(FakeHost::default(), Platform::MacOs, None);
    let mut tick = |second, a, b| {
        chunks.conclude(poll(second, a, b), Instant::now());
        assert_eq!(
            chunks.view.prefill_history.back().unwrap().value,
            Some(3421)
        );
        chunks
            .view
            .request_history
            .prefill_requests
            .back()
            .unwrap()
            .clone()
    };
    assert!(tick(1, 0, 0).is_empty());
    assert!(tick(2, 0, 0).is_empty());
    assert_eq!(tick(3, 600, 0), [("a".into(), 3000)]);
    let expected = [("a".to_owned(), 3000), ("b".to_owned(), 1000)];
    assert_eq!(tick(4, 600, 300), expected);
    assert_eq!(tick(5, 600, 300), expected);
    assert_eq!(tick(6, 1500, 300), expected);
    assert_eq!(tick(9, 1500, 300), [("a".into(), 3000)]);
    assert!(tick(11, 1500, 300).is_empty());
    assert!(tick(12, 0, 0).is_empty());
    assert!(tick(13, 0, 0).is_empty());
    for second in [4, 5] {
        let mut generated = poll(second, 0, 0);
        generated.llm_status = "generating".into();
        for (index, r) in generated.llm_requests.iter_mut().enumerate() {
            r.prefilled = None;
            let speed = 20 + index as u64;
            r.output = Some(speed * (second - 3));
            r.output_tps = Some(speed as f64);
        }
        c.conclude(generated, Instant::now());
    }
    app.collector = c.view.clone();
    let wide = crate::tests::render_view(166, 8, |f| app.draw_unified_requests_chart(f, f.area()));
    assert_eq!(wide.matches("21.0 tok/s").count(), 1, "{wide}");
    assert!(
        wide.contains("answer 1s") && !wide.contains("out 42"),
        "{wide}"
    );
    let narrow =
        crate::tests::render_view(100, 8, |f| app.draw_unified_requests_chart(f, f.area()));
    assert_eq!(narrow.matches("21.0 tok/s").count(), 1, "{narrow}");
    assert!(narrow.contains("answer 1s"), "{narrow}");
    let short = crate::tests::render_view(100, 6, |f| app.draw_unified_requests_chart(f, f.area()));
    assert!(
        short.contains("42 out") && short.contains("answer 1s") && !short.contains("out 42"),
        "{short}"
    );
}

#[test]
fn the_gpu_temperature_panel_survives_sensor_sleep_and_history_rollover() {
    let mut collector = collector(macos_host(), Platform::MacOs, None);
    collector.history_limit = 2;
    assert!(!collector.view.gpu_temperature_seen);
    for c in [Some(76), None, None, None] {
        collector.conclude(
            Sample {
                gpu_celsius: c,
                ..Sample::default()
            },
            Instant::now(),
        );
        assert!(collector.view.gpu_temperature_seen);
    }
    assert!(collector
        .view
        .gpu_temperature_history
        .iter()
        .all(|p| p.value.is_none()));
    collector.conclude(
        Sample {
            gpu_celsius: Some(52),
            ..Sample::default()
        },
        Instant::now(),
    );
    assert_eq!(
        collector.view.gpu_temperature_history.back().unwrap().value,
        Some(52)
    );
}

#[test]
fn an_idle_gpu_with_a_sensor_has_a_panel_from_the_first_poll() {
    for present in [false, true] {
        let mut host = macos_host();
        host.temperatures = crate::host::AppleTemperatures {
            cpu: Some(40),
            gpu: None,
            gpu_sensor: present,
        };
        let mut collector = collector(host, Platform::MacOs, None);
        let sample = collector.sample();
        assert_eq!(sample.cpu_celsius, Some(40));
        assert_eq!(sample.hottest_gpu_celsius(), None);
        assert_eq!(collector.view.gpu_temperature_seen, present);
        assert_eq!(
            collector.view.gpu_temperature_history.back().unwrap().value,
            None
        );
        collector.reset();
        assert_eq!(collector.view.gpu_temperature_seen, present);
    }
}

#[test]
fn direct_apple_readings_avoid_repeated_registry_commands() {
    let mut host = macos_host();
    host.gpu_stats = Some(crate::host::AppleGpu {
        utilization: 81,
        allocated: 300 * MIB,
        in_use: 128 * MIB,
        renderer: Some(79),
        tiler: Some(17),
    });
    host.gpu_times = Some([(101, 500_000)].into());
    host.power_mw = Some(15_500);
    host.ane_active = Some(false);
    let mut c = collector(host.clone(), Platform::MacOs, None);
    for _ in 0..2 {
        let sample = c.sample();
        assert_eq!(sample.gpu_util, Some(81));
        assert_eq!(sample.gpu_alloc, Some(300 * MIB));
        assert_eq!(sample.gpu_in_use, Some(128 * MIB));
        assert_eq!(sample.metal.renderer_util, Some(79));
        assert_eq!(sample.metal.tiler_util, Some(17));
        assert_eq!(sample.metal.device_name.as_deref(), Some("Apple M3 Max"));
        assert_eq!(sample.llm_processes[0].gpu_time_ns, Some(500_000));
        assert_eq!(sample.system_power_mw, Some(15_500));
        assert_eq!(sample.ane_active, Some(false));
    }
    // Hardware discovery still runs once. All dynamic counters came from the host.
    let reads: Vec<_> = host
        .calls()
        .into_iter()
        .filter(|s| s.starts_with("/usr/sbin/ioreg"))
        .collect();
    assert_eq!(reads, ["/usr/sbin/ioreg -r -d 1 -w 0 -c IOAccelerator"]);
}

const MAC_SHORT: &str = "/bin/ps -axo pid=,rss=,%cpu=,%mem=,state=,pagein=,lstart=,ucomm=";
const MAC_ARGS: &str = "/bin/ps -axo pid=,args=";

#[test]
fn mac_processes_poll_metrics_even_when_reusing_detection() {
    let now = Instant::now();
    let host = FakeHost::default()
        .command(MAC_SHORT, "7 200 0 0.1 S 42 Wed Dec 30 00:00:01 2026 Python\n8 600 5 0.2 S 0 earlier My App\n9 1 0 0 R 0 now ps")
        .command(MAC_SHORT, "7 500 85 0.4 R 46 Wed Dec 30 00:00:01 2026 Python\n10 1 0 0 R 0 later ps")
        .command(MAC_ARGS, "7 /usr/bin/python3 -m mlx_lm.server\n8 /Applications/My App.app/Contents/MacOS/My App --sample")
        .command(MAC_ARGS, "7 /usr/bin/python3 script.py");
    let mut cache = crate::processes::MacProcessCache::default();
    let (first, names) = cache.read(&host, now).unwrap();
    assert_eq!(names[&8], "My App");
    assert_eq!(first.provider.as_deref(), Some("mlx-lm"));
    let (next, names) = cache.read(&host, now + Duration::from_secs(1)).unwrap();
    assert_eq!(names.len(), 1);
    let runtime = next.top_llm.unwrap();
    assert_eq!(runtime.command, "/usr/bin/python3 -m mlx_lm.server");
    assert_eq!(
        (runtime.rss, runtime.cpu, runtime.pageins),
        (500 * 1024, 85.0, Some(46))
    );
    assert_eq!(runtime.memory_percent, Some(0.4));
    assert_eq!(runtime.state, "R");
    assert_eq!(host.calls(), [MAC_SHORT, MAC_ARGS, MAC_SHORT]);
    // Same short name and PID, but a different command at the next refresh.
    let (later, _) = cache.read(&host, now + Duration::from_secs(10)).unwrap();
    assert_eq!(later.llm_count, 0);
}

#[test]
fn mac_processes_detect_new_processes_exec_and_pid_reuse_without_waiting() {
    let now = Instant::now();
    let host = FakeHost::default()
        .command(MAC_SHORT, "1 200 0 0 S 0 earlier launchd")
        .command(MAC_ARGS, "1 /sbin/launchd")
        .command(
            MAC_SHORT,
            "1 200 0 0 S 0 earlier launchd\n7 100 0 0 S 0 first python",
        )
        .command("/bin/ps -p 7 -o args=", "python -m mlx_lm.server")
        .command(MAC_SHORT, "7 200 0 0 S 0 second python")
        .command("/bin/ps -p 7 -o args=", "python script.py")
        .command(
            MAC_SHORT,
            "7 200 0 0 S 0 second splash\n8 200 0 0 S 0 third exited",
        )
        .command("/bin/ps -p 7 -o args=", "/engine/splash");
    let mut cache = crate::processes::MacProcessCache::default();
    for (i, provider) in [None, Some("mlx-lm"), None, Some("Splash")]
        .into_iter()
        .enumerate()
    {
        let (snapshot, names) = cache
            .read(&host, now + Duration::from_secs(i as u64))
            .unwrap();
        assert_eq!(snapshot.provider.as_deref(), provider);
        assert!(!names.contains_key(&8));
    }
    assert_eq!(
        host.calls()
            .iter()
            .filter(|c| c.as_str() == MAC_ARGS)
            .count(),
        1
    );
}

#[test]
fn mac_processes_fall_back_on_failed_or_malformed_listings() {
    let now = Instant::now();
    for host in [
        FakeHost::default().command(MAC_SHORT, "bad data"),
        FakeHost::default().command(MAC_SHORT, "1 200 0 0 S 0 earlier launchd"),
        FakeHost::default()
            .command(MAC_SHORT, "1 200 0 0 S 0 earlier launchd")
            .command(MAC_ARGS, "bad data"),
    ] {
        let mut cache = crate::processes::MacProcessCache::default();
        assert!(cache.read(&host, now).is_none());
    }
}

#[test]
fn mac_process_churn_uses_one_bulk_lookup_and_recovers_after_failure() {
    let now = Instant::now();
    let listing =
        "2 20 0 0 R 0 a python\n3 20 0 0 R 0 b node\n4 20 0 0 R 0 c python\n5 20 0 0 R 0 d splash";
    let host = FakeHost::default()
        .command(MAC_SHORT, "1 10 0 0 S 0 earlier launchd")
        .command(MAC_ARGS, "1 /sbin/launchd")
        .command(MAC_SHORT, listing)
        .command(MAC_ARGS, "")
        .command(MAC_ARGS, "2 python\n3 node\n4 python\n5 /engine/splash");
    let mut cache = crate::processes::MacProcessCache::default();
    assert_eq!(cache.read(&host, now).unwrap().0.llm_count, 0);
    assert!(cache.read(&host, now + Duration::from_secs(1)).is_none());
    let (view, names) = cache.read(&host, now + Duration::from_secs(2)).unwrap();
    assert_eq!(view.provider.as_deref(), Some("Splash"));
    assert_eq!(names.len(), 4);
    assert_eq!(
        host.calls(),
        [MAC_SHORT, MAC_ARGS, MAC_SHORT, MAC_ARGS, MAC_SHORT, MAC_ARGS]
    );
}
