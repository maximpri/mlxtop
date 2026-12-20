use crate::test_support::*;
// SPDX-License-Identifier: MIT
use super::*;

fn live_sample() -> Sample {
    Sample {
        llm_provider: "oMLX".into(),
        llm_model: "Qwen3.8-27B-oQ4e-mtp".into(),
        llm_status: "generating".into(),
        llm_source: TelemetrySource::Live,
        llm_observed_at: Some(SystemTime::now()),
        llm_prompt_tokens: Some(32_768),
        llm_output_tokens: Some(256),
        llm_count: 1,
        llm_cpu: 0.8,
        llm_rss: 16 * 1024_u64.pow(3),
        total_memory: 32 * 1024_u64.pow(3),
        gpu_in_use: Some(8 * 1024_u64.pow(3)),
        gpu_alloc: Some(16 * 1024_u64.pow(3)),
        thermal: "nominal".into(),
        thermal_state: ThermalState {
            level: Some(ThermalLevel::Nominal),
            cpu_speed_limit: None,
        },
        metal: MetalTelemetry {
            device_name: Some("Apple M4 Max".into()),
            gpu_cores: Some(32),
            resource_limit: Some(16 * 1024_u64.pow(3)),
            ..MetalTelemetry::default()
        },
        ..Sample::default()
    }
}

fn render(sample: &Sample, history: &request_history::History, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| draw(frame, frame.area(), sample, history))
        .unwrap();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

#[test]
fn dense_sysinfo_preserves_state_work_and_hardware_at_supported_sizes() {
    let sample = live_sample();
    let history = request_history::History::default();
    // The Overview strip: one row, no box. What runs and its state at the
    // left, quiet; the machine at the right where it fits.
    for width in [80, 180] {
        let screen = render(&sample, &history, width, 1);
        for label in [
            "Qwen3.8-27B-oQ4e-mtp",
            "● generating · live",
            "prompt 32.8k",
        ] {
            assert!(
                screen.contains(label),
                "missing {label} at {width}\n{screen}"
            );
        }
        // The request's counters outrank the machine's name for the room.
        assert_eq!(screen.contains("Apple M4 Max"), width >= 100, "{screen}");
        for noise in ["┌", "GENERATING", "0s old", "THERMAL", "RAM 32.0 GiB"] {
            assert!(!screen.contains(noise), "{noise} at {width}\n{screen}");
        }
        // What the runtime uses is on the verdict's row, beside the strip.
        assert!(!screen.contains("GPU mem"), "{screen}");
    }
    assert!(render(&sample, &history, 180, 1).contains("out 256"));
    let usage_text: String = usage(&sample, 120)
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(
        usage_text.starts_with("GPU mem ")
            && usage_text.ends_with("8.0 GiB / 16.0 GiB ██▌░░ · LLM 16.0 GiB · CPU 1%"),
        "{usage_text}"
    );
    // Least important fields drop first on a narrow row.
    let narrow: String = usage(&sample, 40)
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(
        narrow.contains("8.0 GiB / 16.0 GiB") && !narrow.contains("CPU"),
        "{narrow}"
    );
    for (width, height) in [(80, 5), (100, 5), (180, 5)] {
        let screen = render(&sample, &history, width, height);
        for label in [
            "Qwen3.8-27B-oQ4e-mtp",
            "generating",
            "live",
            "prompt 32.8k",
            "out 256",
            "Apple M4 Max",
        ] {
            assert!(
                screen.contains(label),
                "missing {label} at {width}x{height}\n{screen}"
            );
        }
        // No label for the card, no age on a fresh reading, no normal thermals.
        for noise in ["SYSINFO", "0s old", "THERMAL"] {
            assert!(
                !screen.contains(noise),
                "{noise} at {width}x{height}\n{screen}"
            );
        }
        if height >= 5 {
            for label in [
                "32 GPU cores",
                "CPU 0.8%",
                "LLM 16.0 GiB",
                "GPU mem 8.0 GiB / 16.0 GiB",
            ] {
                assert!(
                    screen.contains(label),
                    "missing {label} at {width}x{height}\n{screen}"
                );
            }
        }
        assert_eq!(
            screen.matches('╭').count(),
            1,
            "SYSINFO should use one rounded border\n{screen}"
        );
    }
}

#[test]
fn long_model_never_hides_unreachable_state_or_its_age() {
    let mut sample = live_sample();
    sample.llm_model = "a-very-long-model-name-".repeat(8);
    sample.llm_status = "stale".into();
    sample.llm_observed_at = Some(SystemTime::now() - Duration::from_secs(3_600));
    for height in [1, 5] {
        let screen = render(&sample, &request_history::History::default(), 80, height);
        for label in ["UNREACHABLE", "1h old"] {
            assert!(screen.contains(label), "missing {label}\n{screen}");
        }
        if height == 5 {
            assert!(screen.contains("prompt 32.8k"), "{screen}");
        }
        assert!(
            !screen.contains("live"),
            "an unreachable runtime is not live\n{screen}"
        );
        assert!(screen.contains('…'));
    }
}

#[test]
fn last_prompt_stays_scoped_to_runtime_and_unknown_os_values_stay_unknown() {
    let mut sample = live_sample();
    sample.llm_prompt_tokens = None;
    sample.llm_output_tokens = None;
    sample.llm_active_requests = Some(0);
    sample.llm_status = "idle".into();
    let mut history = request_history::History::default();
    let mut request = domain::RequestUsage {
        provider: "oMLX".into(),
        model: "previous-model".into(),
        id: "request-1".into(),
        prompt: 12_000,
        cached: None,
        output: Some(80),
        completed: true,
        queued: false,
        prefilled: None,
        idle_for: None,
        ttft_ms: None,
        output_tps: None,
        observed_at: Some(SystemTime::now() - Duration::from_secs(120)),
        tools: None,
        ..domain::RequestUsage::default()
    };
    history.observe(&[request.clone()]);
    assert!(!render(&sample, &history, 180, 5).contains("last prompt"));
    request.model = sample.llm_model.clone();
    history.observe(&[request]);
    let screen = render(&sample, &history, 80, 5);
    assert!(screen.contains("last prompt 12.0k"), "{screen}");
    assert!(screen.contains("2m old"), "{screen}");
    // Overview's strip leaves the latest request to the prompt load panel.
    let strip = render(&sample, &history, 80, 1);
    assert!(!strip.contains("last prompt"), "{strip}");
    assert!(strip.contains("Qwen3.8-27B-oQ4e-mtp"), "{strip}");
    sample.llm_provider = "Ollama".into();
    assert!(!render(&sample, &history, 180, 5).contains("last prompt"));

    let screen = render(&Sample::default(), &history, 100, 5);
    for label in ["RAM —", "CPU —", "LLM —"] {
        assert!(screen.contains(label), "missing {label}\n{screen}");
    }
    assert!(!screen.contains("CPU 0.0%"));
    assert!(!screen.contains("RAM 0 B"));
}

#[test]
fn strip_keeps_runtime_counters_only_when_they_differ_from_the_latest_request() {
    let sample = live_sample();
    let mut history = request_history::History::default();
    let mut request = domain::RequestUsage {
        provider: sample.llm_provider.clone(),
        model: sample.llm_model.clone(),
        id: "request-1".into(),
        prompt: 12_000,
        cached: None,
        output: Some(80),
        completed: false,
        queued: false,
        prefilled: None,
        idle_for: None,
        ttft_ms: None,
        output_tps: None,
        observed_at: Some(SystemTime::now()),
        tools: None,
        ..domain::RequestUsage::default()
    };
    history.observe(&[request.clone()]);
    // Concurrent slots: the runtime total is a different reading, so it stays.
    assert!(render(&sample, &history, 80, 1).contains("prompt 32.8k"));
    request.prompt = sample.llm_prompt_tokens.unwrap();
    history.observe(&[request]);
    let strip = render(&sample, &history, 80, 1);
    assert!(
        !strip.contains("PROMPT"),
        "prompt load already shows it\n{strip}"
    );
}

#[test]
fn the_header_colours_a_reading_that_is_unusual() {
    let line_text = |line: &Line| -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    };
    let colour_of = |line: &Line, text: &str| {
        line.spans
            .iter()
            .find(|span| span.content.contains(text))
            .and_then(|span| span.style.fg)
    };
    let mut sample = live_sample();
    sample.llm_cpu = 380.0;
    sample.thermal_state.level = Some(ThermalLevel::Heavy);
    sample.thermal = sample.thermal_state.label();
    // Ordinarily: a quiet CPU figure, and thermal in its warning colour.
    let (usage_line, machine_line) = (usage(&sample, 160), machine(&sample, 160));
    assert!(line_text(&usage_line).contains("CPU 380%"));
    assert_eq!(colour_of(&usage_line, "380%"), Some(Color::White));
    assert_eq!(colour_of(&machine_line, "thermal heavy"), Some(YELLOW));

    // Beside a slowdown they were unusual for: the anomaly colour, and the
    // CPU says what is usual.
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Thermal,
        unusual: vec![CorrelationCause::Thermal, CorrelationCause::Cpu],
        notes: vec![
            "thermal pressure heavy".into(),
            "runtime CPU 380% (usual 95%)".into(),
        ],
        ..CorrelationInsight::default()
    };
    let (usage_line, machine_line) = (usage(&sample, 160), machine(&sample, 160));
    assert!(
        line_text(&usage_line).contains("· CPU 380% (usual 95%)"),
        "{}",
        line_text(&usage_line)
    );
    assert_eq!(
        colour_of(&usage_line, "CPU 380% (usual 95%)"),
        Some(Tone::Unusual.color())
    );
    assert_eq!(
        colour_of(&machine_line, "thermal heavy"),
        Some(Tone::Unusual.color())
    );

    // Colour means impact: with no slowdown the same unusual readings keep
    // their ordinary colours.
    sample.correlation.direction = ThroughputDirection::Flat;
    assert_eq!(colour_of(&usage(&sample, 160), "380%"), Some(Color::White));
    assert_eq!(
        colour_of(&machine(&sample, 160), "thermal heavy"),
        Some(YELLOW)
    );
}

#[test]
fn gpu_memory_reads_against_the_limit_and_thermal_and_power_always_show() {
    let mut sample = live_sample();
    let history = request_history::History::default();
    // Without a limit there is nothing to compare with: the driver's current
    // allocation grows with use and is not one.
    sample.metal.resource_limit = None;
    let screen = render(&sample, &history, 160, 6);
    assert!(screen.contains("GPU mem 8.0 GiB"), "{screen}");
    assert!(!screen.contains("8.0 GiB / 16.0 GiB"), "{screen}");
    // With one, the header agrees with the memory legend's GPU limit.
    sample.metal.resource_limit = Some(32 * 1024_u64.pow(3));
    sample.system_power_mw = Some(61_400);
    let screen = render(&sample, &history, 160, 6);
    assert!(screen.contains("8.0 GiB / 32.0 GiB"), "{screen}");
    assert!(screen.contains("thermal ok · 61 W"), "{screen}");
    // A level that could not be read is unknown, not ok.
    sample.thermal_state = ThermalState::default();
    sample.thermal = sample.thermal_state.label();
    assert!(render(&sample, &history, 160, 6).contains("thermal — · 61 W"));
    sample.system_power_mw = None;
    assert!(!render(&sample, &history, 160, 6).contains("thermal"));
    // A raised level is news.
    sample.thermal_state.level = Some(ThermalLevel::Heavy);
    sample.thermal = sample.thermal_state.label();
    sample.system_power_mw = Some(90_000);
    assert!(render(&sample, &history, 160, 6).contains("thermal heavy · 90 W"));
    // An Intel Mac at full CPU speed with no level read: ok, not news.
    sample.thermal_state = ThermalState {
        level: None,
        cpu_speed_limit: Some(100),
    };
    sample.thermal = sample.thermal_state.label();
    let screen = render(&sample, &history, 160, 6);
    assert!(screen.contains("thermal ok · 90 W"), "{screen}");
    assert!(!screen.contains("no limit"), "{screen}");
}

#[test]
fn with_no_runtime_the_header_says_so_once() {
    let sample = Sample::default();
    let screen = render(&sample, &request_history::History::default(), 120, 3);
    assert!(screen.contains("No LLM runtime detected"), "{screen}");
    assert!(!screen.contains("not detected · not detected"), "{screen}");
}

#[test]
fn the_chips_bandwidth_sits_beside_it_and_is_the_first_field_to_go() {
    let text = |line: &Line| -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    };
    let mut sample = live_sample();
    // With room: after the chip and its cores, once, in the muted text colour.
    let wide = machine(&sample, 160);
    let all = text(&wide);
    assert!(
        all.starts_with("Apple M4 Max · 32 GPU cores · 410 GB/s · thermal ok"),
        "{all}"
    );
    assert_eq!(all.matches("GB/s").count(), 1, "{all}");
    let figure = wide.spans.iter().find(|span| span.content == "410 GB/s");
    assert_eq!(figure.and_then(|span| span.style.fg), Some(MUTED));
    // One cell short of everything: a normal thermal reading goes first, then
    // the bandwidth.
    let short = machine(&sample, wide.width() - 1);
    assert_eq!(text(&short), all.replace(" · thermal ok", ""));
    let shorter = machine(&sample, short.width() - 1);
    assert_eq!(text(&shorter), "Apple M4 Max · 32 GPU cores");
    // The Overview strip at 80 columns has no room for it; the GPU memory
    // is on the verdict row.
    let strip = render(&sample, &request_history::History::default(), 80, 1);
    assert!(!strip.contains("GB/s"), "{strip}");
    assert!(text(&usage(&sample, 80)).contains("8.0 GiB / 16.0 GiB"));
    // Too narrow for the chip's own name: no figure without the chip it is
    // for, and a normal thermal reading alone is not worth the room.
    assert_eq!(text(&machine(&sample, 12)), "");
    // A bin mlxtop cannot tell shows nothing.
    sample.metal.gpu_cores = None;
    assert!(!text(&machine(&sample, 160)).contains("GB/s"));
}

#[test]
fn the_header_leaves_the_apple_gpu_s_power_and_clock_to_its_chart() {
    use crate::ioreport::{Activity, SocReading};
    let mut sample = live_sample();
    let history = request_history::History::default();
    sample.system_power_mw = Some(61_400);
    sample.soc = Some(SocReading {
        gpu_mw: Some(21_400),
        gpu: Some(Activity {
            busy: 97,
            mhz: Some(1_578),
            max_mhz: Some(1_578),
        }),
        ..SocReading::default()
    });
    let screen = render(&sample, &history, 160, 6);
    assert!(screen.contains("61 W"), "{screen}");
    assert!(!screen.contains("GPU 21 W"), "{screen}");
    assert!(!screen.contains("1578 MHz"), "{screen}");
}

#[test]
fn graded_temperature_uses_the_hottest_sensor_in_either_unit() {
    let mut sample = live_sample();
    sample.cpu_celsius = Some(54);
    sample.gpu_celsius = Some(68);
    assert_eq!(thermal_note(&sample).unwrap(), "CPU 54°C · GPU 68°C ▰▰▰▱▱");
    sample.temperature_unit = crate::temperature::Unit::Fahrenheit;
    assert_eq!(
        thermal_note(&sample).unwrap(),
        "CPU 129°F · GPU 154°F ▰▰▰▱▱"
    );
    assert!(machine(&sample, 12).to_string().contains("154°F"));
    let diagnostics = crate::report::diagnostic_lines(&sample, None).join("\n");
    assert_eq!(diagnostics.matches("CPU 129°F").count(), 1);
    sample.thermal_state.level = Some(ThermalLevel::Heavy);
    sample.thermal = sample.thermal_state.label();
    assert!(thermal_note(&sample).unwrap().starts_with("thermal heavy"));
    let mut pc = Sample {
        thermal: "85°C measured".into(),
        temperature_unit: sample.temperature_unit,
        ..Default::default()
    };
    assert_eq!(thermal_note(&pc).unwrap(), "Host 185°F ▰▰▰▰▰");
    pc.gpus = crate::gpu::parse("0, GPU-a, NVIDIA RTX 4090, 95, 1024, 24564, 85");
    assert_eq!(thermal_note(&pc).unwrap(), "GPU 185°F ▰▰▰▰▰");
    assert!(
        crate::gpu_dashboard::static_lines(&pc.gpus, Default::default(), pc.temperature_unit)[0]
            .contains("185°F")
    );
}

#[test]
fn header_aligns_independent_temperature_and_cpu_usage_meters() {
    let mut sample = live_sample();
    sample.cpu_celsius = Some(44);
    sample.gpu_celsius = Some(60);
    sample.cpu_capacity = std::num::NonZeroUsize::new(16);
    sample.llm_cpu = 400.0;
    let top = machine(&sample, 80).to_string();
    let bottom = usage(&sample, 80).to_string();
    assert!(top.ends_with("GPU 60°C ███░░ · CPU 44°C █░░░░"), "{top}");
    assert!(bottom.ends_with("CPU 400% █▎░░░"), "{bottom}");
    sample.llm_cpu = 0.0;
    assert!(usage(&sample, 80).to_string().ends_with("CPU   0% ░░░░░"));
    for width in 0..90 {
        assert!(machine(&sample, width).width() <= width);
        assert!(usage(&sample, width).width() <= width);
    }
}
