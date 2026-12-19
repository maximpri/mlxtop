use crate::test_support::*;
// SPDX-License-Identifier: MIT
use super::*;

fn busy_sample() -> Sample {
    Sample {
        impact: "GPU BUSY".into(),
        gpu_util: Some(99),
        pressure: "GREEN".into(),
        thermal: "no warning".into(),
        rate_ready: true,
        vm_available: true,
        swap_available: true,
        llm_source: TelemetrySource::Live,
        llm_generation_tps: Some(24.0),
        llm_generation_tps_live: true,
        llm_observed_at: Some(SystemTime::now()),
        ..Sample::default()
    }
}

#[test]
fn high_gpu_usage_is_evidence_not_a_slowdown_or_alarm() {
    let mut sample = busy_sample();
    sample.correlation.direction = ThroughputDirection::Flat;
    let finding = assess(&sample);
    assert!(!finding.actionable);
    assert_eq!(finding.title, "Healthy · no bottleneck");
    assert_eq!(finding.tone, Tone::Green);
    assert!(finding.evidence.contains("99%"));
    assert_eq!(finding.next, "", "nothing to say beyond Healthy");
    // The chart grades saturation red; the finding still reports no bottleneck.
    assert_eq!(ChartMetric::Gpu.tone(100, Thresholds::default()), Tone::Red);
    // Without normal OS pressure the verdict stays neutral.
    sample.pressure = "YELLOW".into();
    let finding = assess(&sample);
    assert_eq!(finding.title, "No bottleneck established");
    assert_eq!(finding.tone, Tone::Muted);
    // An idle runtime is waiting, not missing a reading.
    sample.pressure = "GREEN".into();
    sample.llm_generation_tps_live = false;
    sample.llm_status = "idle".into();
    assert_eq!(assess(&sample).next, "");
    // oMLX says `healthy` after its last request; with nothing active or
    // queued that is idle too, but only while the reading is fresh.
    sample.llm_status = "healthy".into();
    sample.llm_active_requests = Some(0);
    sample.llm_waiting_requests = Some(0);
    assert_eq!(assess(&sample).next, "");
    sample.llm_active_requests = Some(1);
    assert_eq!(assess(&sample).next, "Live generation rate unavailable.");
    sample.llm_active_requests = Some(0);
    sample.llm_status = "stale".into();
    assert_eq!(assess(&sample).next, "Live generation rate unavailable.");
    // oMLX's Splash engine busy with requests oMLX does not track.
    sample.llm_status = "healthy".into();
    sample.llm_status = "untracked".into();
    assert_eq!(
        assess(&sample).next,
        "GPU busy outside oMLX's request tracking (oMLX benchmark on Splash?) · no live rates."
    );
}

#[test]
fn measured_slowdown_keeps_rate_change_and_conditional_guidance() {
    let mut sample = busy_sample();
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Queueing,
        summary: "gen ↓20.0% (30.0→24.0 tok/s) · unusual: 2 waiting (usual 0)".into(),
        lead: "2 waiting (usual 0)".into(),
        ..CorrelationInsight::default()
    };
    let finding = assess(&sample);
    assert_eq!(finding.title, "Generation slowed");
    assert!(finding.evidence.contains("30.0→24.0 tok/s"));
    // A slowdown that has lasted says for how long.
    let mut lasting = sample.clone();
    lasting.correlation.episode = Some(crate::domain::DropEpisode {
        reference: 30.0,
        low: 22.0,
        seconds: 34.4,
        samples: 30,
    });
    assert_eq!(
        assess(&lasting).evidence,
        "gen ↓20.0% (30.0→24.0 tok/s) for 34s"
    );
    lasting.correlation.episode.as_mut().unwrap().seconds = 3.0;
    assert_eq!(assess(&lasting).evidence, "gen ↓20.0% (30.0→24.0 tok/s)");
    assert_eq!(finding.context, "WITH 2 waiting (usual 0)");
    assert!(
        finding.next.starts_with("Requests are waiting"),
        "{}",
        finding.next
    );
    sample.llm_status = "stale".into();
    assert!(!assess(&sample).actionable);
    assert_eq!(assess(&sample).next, "Live generation rate unavailable.");
}

#[test]
fn a_slowdown_names_what_else_was_unusual() {
    let mut sample = busy_sample();
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::DiskIo,
        summary: "gen ↓34.3% (39.3→25.8 tok/s) · unusual: disk read 250 MiB/s".into(),
        lead: "disk read 250 MiB/s".into(),
        ..CorrelationInsight::default()
    };
    let finding = assess(&sample);
    assert_eq!(finding.title, "Generation slowed");
    assert_eq!(finding.context, "WITH disk read 250 MiB/s");
    // A real fault keeps its warning colour.
    assert_eq!(finding.tone, Tone::Yellow);
}

/// A prompt read beside an answer shares the model: expected, so the
/// verdict says what is happening in a neutral colour, not "slowed" in red,
/// and nothing to fix.
#[test]
fn sharing_the_model_is_said_calmly() {
    let mut sample = busy_sample();
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::ConcurrentPrefill,
        delta_percent: Some(-62.0),
        summary: "gen ↓62.0% (125.0→47.5 tok/s) · unusual: 35.6k prefill beside generation".into(),
        lead: "35.6k prefill beside generation".into(),
        ..CorrelationInsight::default()
    };
    assert!(sample.correlation.is_sharing());
    let finding = assess(&sample);
    assert_eq!(finding.title, "Sharing the model");
    assert_eq!(finding.tone, Tone::Cyan);
    assert!(!finding.actionable);
    assert!(
        finding
            .evidence
            .starts_with("an answer beside a new prompt · gen ↓62.0%"),
        "{}",
        finding.evidence
    );
    assert_eq!(finding.context, "WITH 35.6k prefill beside generation");
    assert!(
        finding
            .next
            .starts_with("A prompt is being read beside this answer"),
        "{}",
        finding.next
    );
}

#[test]
fn missing_live_rates_do_not_hide_critical_memory_pressure() {
    let mut sample = Sample {
        pressure: "RED".into(),
        impact: "DATA LIMITED".into(),
        ..Sample::default()
    };
    let finding = assess(&sample);
    assert_eq!(finding.title, "Memory bottleneck");
    assert_eq!(finding.tone, Tone::Red);
    assert!(finding.actionable);
    sample.pressure = "UNKNOWN".into();
    sample.rate_ready = true;
    assert_eq!(assess(&sample).title, "System counters incomplete");
}

#[test]
fn compression_and_queue_findings_name_their_evidence() {
    let compression = Sample {
        impact: "COMPRESSION ACTIVE".into(),
        impact_tone: Tone::Yellow,
        compress: 64 * MIB,
        decompress: 16 * MIB,
        ..busy_sample()
    };
    let finding = assess(&compression);
    assert_eq!(finding.title, "Compression active");
    assert_eq!(finding.evidence, "Compression 80.0 MiB/s · paging 0 B/s");
    assert_eq!(finding.next, "Check whether paging also rises.");
    assert_eq!(finding.tone, Tone::Yellow);

    let queued = Sample {
        impact: "LLM READY".into(),
        gpu_util: Some(10),
        llm_waiting_requests: Some(3),
        llm_active_requests: Some(1),
        ..busy_sample()
    };
    let finding = assess(&queued);
    // Requests in the runtime's queue are it sharing its slots, not a
    // fault: no step is asked for until a first token waits ten seconds.
    assert_eq!(finding.title, "3 requests queued");
    assert!(finding.context.starts_with("1 active · "));
    assert_eq!(finding.next, "");
    assert!(!finding.actionable);
    assert_eq!(finding.tone, Tone::Muted);

    // A stale or old reading must not produce a queue diagnosis.
    let mut stale = queued.clone();
    stale.llm_status = "stale".into();
    let finding = assess(&stale);
    assert_eq!(finding.next, "Live generation rate unavailable.");
    assert!(!finding.actionable);
}

#[test]
fn slowdown_findings_recommend_a_check_for_each_cause() {
    for (cause, next) in [
        (CorrelationCause::Paging, "The model no longer fits in RAM"),
        (
            CorrelationCause::Compression,
            "macOS is compressing memory to make room",
        ),
        (CorrelationCause::MemoryPressure, "Memory is under pressure"),
        (
            CorrelationCause::ModelMemory,
            "The model's memory is near its ceiling",
        ),
        (
            CorrelationCause::MetalMemory,
            "The model's memory is near its ceiling",
        ),
        (
            CorrelationCause::Thermal,
            "macOS is limiting speed for heat",
        ),
        (CorrelationCause::Queueing, "are waiting: each answer slows"),
        (CorrelationCause::Cpu, "The runtime is busy on the CPU"),
        (
            CorrelationCause::GpuIdle,
            "The GPU is waiting on the runtime",
        ),
        (CorrelationCause::None, "Nothing on the machine explains it"),
    ] {
        let mut sample = busy_sample();
        sample.impact = "LLM READY".into();
        sample.swap_in = 4 * MIB;
        sample.compress = 64 * MIB;
        sample.correlation = CorrelationInsight {
            direction: ThroughputDirection::Down,
            cause,
            summary: "gen ↓30.0% (30.0→21.0 tok/s) · unusual: x".into(),
            lead: if cause == CorrelationCause::None {
                String::new()
            } else {
                "x".into()
            },
            ..CorrelationInsight::default()
        };
        let finding = assess(&sample);
        assert_eq!(finding.title, "Generation slowed");
        assert_eq!(finding.evidence, "gen ↓30.0% (30.0→21.0 tok/s)");
        assert!(finding.next.contains(next), "{cause:?}: {}", finding.next);
        assert!(finding.actionable);
        if cause == CorrelationCause::None {
            assert_eq!(finding.context, "Nothing else unusual");
        } else {
            assert_eq!(finding.context, "WITH x", "{cause:?}");
        }
    }
}

#[test]
fn gpu_issue_leads_with_its_own_title_evidence_and_action() {
    let mut sample = busy_sample();
    sample.impact = "CPU OFFLOAD".into();
    sample.gpu_issue = Some(crate::gpu_findings::GpuIssue::Offload {
        offloaded: 4 * 1024 * 1024 * 1024,
        size: 8 * 1024 * 1024 * 1024,
    });
    let finding = assess(&sample);
    assert!(finding.actionable);
    assert_eq!(finding.tone, Tone::Yellow);
    assert_eq!(finding.title, "Model partly on CPU");
    assert!(finding.evidence.starts_with("50% of model on CPU"));
    assert_eq!(
        finding.next,
        "Use a smaller quantization or context to fit VRAM."
    );
}

#[test]
fn advice_carries_the_readings_that_make_it_worth_acting_on() {
    let gib = 1024 * 1024 * 1024;
    let mut sample = busy_sample();
    sample.vm_available = true;
    sample.total_memory = 36 * gib;
    sample.wired = 31 * gib;
    sample.anonymous = 2 * gib;
    sample.compressor = gib;
    sample.file_backed = gib;
    sample.metal.resource_limit = Some(32 * gib);
    sample.system_power_mw = Some(92_000);
    sample.llm_waiting_requests = Some(3);
    let next = |sample: &mut Sample, cause| {
        sample.correlation.cause = cause;
        slowdown_next_step(sample)
    };
    assert!(next(&mut sample, CorrelationCause::Paging).contains("(2.0 GiB before swapping)"));
    assert!(next(&mut sample, CorrelationCause::MetalMemory)
        .contains("Wired memory is 31.0 GiB of the 32.0 GiB GPU limit"));
    assert!(next(&mut sample, CorrelationCause::Thermal).contains("at 92 W"));
    assert!(next(&mut sample, CorrelationCause::Queueing).starts_with("3 requests are waiting"));
    sample.llm_waiting_requests = Some(1);
    assert!(next(&mut sample, CorrelationCause::Queueing).starts_with("A request is waiting"));
    // Without the readings, the advice still stands on its own.
    sample.wired = 4 * gib;
    sample.system_power_mw = None;
    assert!(next(&mut sample, CorrelationCause::ModelMemory).starts_with("The model's memory"));
    assert!(!next(&mut sample, CorrelationCause::Thermal).contains(" W"));
    sample.correlation.lead = "disk read 900.0 MiB/s".into();
    sample.correlation.unusual = vec![CorrelationCause::DiskIo];
    assert!(next(&mut sample, CorrelationCause::Stall).contains("coincided with the pause"));
    // Disk work at the rate it ran while the model was fast is not blamed.
    sample.correlation.lead =
        "no new token for 2s · GPU idle · as when it ran fast: disk write 38.0 MiB/s".into();
    sample.correlation.unusual.clear();
    assert!(next(&mut sample, CorrelationCause::Stall)
        .starts_with("Token output paused while the GPU was idle"));
    sample.correlation.lead = "paging 90.0 MiB/s".into();
    sample.correlation.unusual = vec![CorrelationCause::Paging];
    assert!(next(&mut sample, CorrelationCause::Stall)
        .contains("Check the runtime log if the pause repeats"));
}

#[test]
fn verdict_holds_between_samples_and_while_paused() {
    let mut sample = busy_sample();
    sample.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Queueing,
        summary: "gen ↓20.0% (30.0→24.0 tok/s) · unusual: 2 waiting (usual 0)".into(),
        lead: "2 waiting (usual 0)".into(),
        ..CorrelationInsight::default()
    };
    // Drawn 30 s after it was taken (a long interval, or paused): still slow.
    sample.llm_observed_at = Some(SystemTime::now() - Duration::from_secs(30));
    assert_eq!(assess(&sample).title, "Generation slowed");
    // Marked stale when taken: not a current slowdown.
    sample.llm_status = "stale".into();
    assert_ne!(assess(&sample).title, "Generation slowed");
}

#[test]
fn a_measured_slowdown_outranks_a_non_critical_host_state() {
    let slowed = |impact: &str, cause: CorrelationCause| {
        let mut sample = busy_sample();
        sample.impact = impact.into();
        sample.impact_tone = Tone::Yellow;
        sample.correlation = CorrelationInsight {
            direction: ThroughputDirection::Down,
            cause,
            summary: "gen ↓66.9% (45.1→14.9 tok/s) · unusual: compression 94.5 MiB/s".into(),
            lead: "compression 94.5 MiB/s (usual 2.0 MiB/s)".into(),
            ..CorrelationInsight::default()
        };
        sample
    };
    for impact in [
        "COMPRESSION ACTIVE",
        "PAGING ACTIVE",
        "WATCH PAGING",
        "MEMORY STRESS",
        "THERMAL LIMIT",
    ] {
        let finding = assess(&slowed(impact, CorrelationCause::Compression));
        assert_eq!(finding.title, "Generation slowed", "{impact}");
        assert!(finding.evidence.contains("45.1→14.9"), "{impact}");
        let stalled = assess(&slowed(impact, CorrelationCause::Stall));
        assert_eq!(stalled.title, "Generation stalled", "{impact}");
    }
    // A critical state keeps the headline; the banner says it too.
    let finding = assess(&slowed("HEAVY PAGING", CorrelationCause::Paging));
    assert_eq!(finding.title, "Heavy paging");
    // With no slowdown, a host state reads as before.
    let mut host_only = slowed("COMPRESSION ACTIVE", CorrelationCause::Compression);
    host_only.correlation = CorrelationInsight::default();
    assert_eq!(assess(&host_only).title, "Compression active");
}

#[test]
fn a_connected_omlx_without_a_key_says_what_is_missing() {
    let mut sample = busy_sample();
    sample.impact = "LLM READY".into();
    sample.llm_generation_tps_live = false;
    sample.llm_status = "healthy".into();
    sample.llm_active_requests = None;
    sample.runtime.provider = Some("oMLX".into());
    assert_eq!(assess(&sample).next, "Live generation rate unavailable.");
    sample
        .runtime
        .probes
        .push(crate::runtime_diagnostics::Probe {
            path: "/admin/api/login".into(),
            issue: Some(crate::runtime_diagnostics::ProbeIssue::CredentialsMissing),
        });
    assert_eq!(
        assess(&sample).next,
        "No live rates: oMLX admin key not set · 5 for Settings"
    );
    // A key that was sent and refused is named too, for any runtime.
    sample.runtime.probes.clear();
    sample.runtime.provider = Some("llama.cpp".into());
    sample.runtime.credentials_present = true;
    sample
        .runtime
        .probes
        .push(crate::runtime_diagnostics::Probe {
            path: "/metrics".into(),
            issue: Some(crate::runtime_diagnostics::ProbeIssue::Http(401)),
        });
    assert_eq!(
        assess(&sample).next,
        "No live rates: llama.cpp refused the API key · 5 for Settings"
    );
    sample.runtime.credentials_present = false;
    assert_eq!(
        assess(&sample).next,
        "No live rates: llama.cpp asks for an API key · 5 for Settings"
    );
}

// The wired-limit trigger, in a file of its own.
#[path = "diagnosis_wired_limit.rs"]
mod wired_limit;

/// A healthy verdict with `title`, as the Overview gives it for a sample.
fn healthy(title: &str, tone: Tone) -> Finding {
    Finding {
        verdict: Verdict::Healthy,
        title: title.into(),
        evidence: String::new(),
        context: String::new(),
        next: String::new(),
        actionable: false,
        tone,
    }
}

/// The healthy titles a wobbling reading moves between hold: another takes
/// the place of the one shown only once the samples have given it for five
/// seconds; a title given for a second or two between them never shows.
#[test]
fn a_healthy_title_holds_until_another_has_lasted_five_seconds() {
    let start = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    let at = |second: u64| start + std::time::Duration::from_secs(second);
    let sample = Sample::default();
    let mut hold = TitleHold::default();
    let shown = |hold: &TitleHold, title: &str, tone: Tone| {
        let mut finding = healthy(title, tone);
        hold.apply(&mut finding);
        (finding.title, finding.tone)
    };
    let checking = "Generation below usual · checking";
    // Healthy, then a reading that flips every two seconds.
    hold.observe(&healthy(HEALTHY_TITLE, Tone::Green), &sample, at(0));
    for second in 1..12 {
        let title = if second % 4 < 2 {
            checking
        } else {
            HEALTHY_TITLE
        };
        let tone = if title == checking {
            Tone::Muted
        } else {
            Tone::Green
        };
        hold.observe(&healthy(title, tone), &sample, at(second));
        assert_eq!(
            shown(&hold, title, tone),
            (HEALTHY_TITLE.to_owned(), Tone::Green),
            "second {second}"
        );
    }
    // Below usual for five seconds in a row is said.
    for second in 12..=17 {
        hold.observe(&healthy(checking, Tone::Muted), &sample, at(second));
    }
    assert_eq!(
        shown(&hold, checking, Tone::Muted),
        (checking.to_owned(), Tone::Muted)
    );
    // Any other title shows at once, and the next healthy one with it.
    let mut reading = healthy("Reading prompt · ≥1s observed", Tone::Cyan);
    hold.observe(&reading, &sample, at(18));
    hold.apply(&mut reading);
    assert_eq!(reading.title, "Reading prompt · ≥1s observed");
    hold.observe(&healthy(HEALTHY_TITLE, Tone::Green), &sample, at(19));
    assert_eq!(
        shown(&hold, HEALTHY_TITLE, Tone::Green),
        (HEALTHY_TITLE.to_owned(), Tone::Green)
    );
}

/// Once a usual speed is known for some work, the host is healthy: it does
/// not go back to learning the usual speed when a sample has none.
#[test]
fn learning_the_usual_speed_is_not_said_again_once_one_is_known() {
    let start = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    let mut hold = TitleHold::default();
    // The first sample, before the runtime's first live rate, is healthy;
    // learning begins with that rate, at once.
    hold.observe(
        &healthy(HEALTHY_TITLE, Tone::Green),
        &Sample::default(),
        start,
    );
    let mut learning = healthy(LEARNING_TITLE, Tone::Green);
    hold.observe(&learning, &Sample::default(), start);
    hold.apply(&mut learning);
    assert_eq!(learning.title, LEARNING_TITLE, "nothing known yet");
    let mut known = Sample::default();
    known.correlation.usual_speed = Some((61.4, 12.0));
    hold.observe(&healthy(HEALTHY_TITLE, Tone::Green), &known, start);
    for second in 1..20 {
        let at = start + std::time::Duration::from_secs(second);
        hold.observe(
            &healthy(LEARNING_TITLE, Tone::Green),
            &Sample::default(),
            at,
        );
        let mut finding = healthy(LEARNING_TITLE, Tone::Green);
        hold.apply(&mut finding);
        assert_eq!(finding.title, HEALTHY_TITLE, "second {second}");
    }
}

#[test]
fn assess_run_shows_baseline_progress_and_actual_vs_usual_percentage() {
    let mut sample = busy_sample();
    sample.impact = "LLM READY".into();
    sample.pressure = "GREEN".into();
    sample.llm_generation_tps = Some(79.5);
    sample.llm_generation_tps_live = true;
    sample.correlation.direction = ThroughputDirection::Unknown;
    sample.correlation.usual_speed = None;
    sample.correlation.baseline_progress = Some((3, 8));
    let learning = assess_run(&sample, &crate::efficiency::Record::default());
    assert_eq!(learning.title, LEARNING_TITLE);
    assert_eq!(learning.next, "Learning baseline (3/8 samples)");

    sample.correlation.direction = ThroughputDirection::Flat;
    sample.correlation.usual_speed = Some((82.8, 66.2));
    sample.correlation.baseline_progress = None;
    let steady = assess_run(&sample, &crate::efficiency::Record::default());
    assert_eq!(steady.next, "Generation 79.5 tok/s · 96% of 82.8 usual");

    // Static report prints baseline progress and evidence strength.
    sample.correlation.summary =
        "gen ↓40.0% (80.0→48.0 tok/s) · unusual: compression 400.0 MiB/s".into();
    sample.correlation.details = "compression churn · compression 400.0 MiB/s".into();
    sample.correlation.evidence_strength = Some(5.0);
    let mut buf = Vec::new();
    crate::report::write_static(
        &mut buf,
        &sample,
        1,
        crate::config::Thresholds::default(),
        crate::host::Platform::MacOs,
    )
    .unwrap();
    let report = String::from_utf8(buf).unwrap();
    assert!(report.contains("5.0× over threshold"), "{report}");

    sample.correlation.summary.clear();
    sample.correlation.details.clear();
    sample.correlation.usual_speed = None;
    sample.correlation.baseline_progress = Some((4, 8));
    let mut buf = Vec::new();
    crate::report::write_static(
        &mut buf,
        &sample,
        1,
        crate::config::Thresholds::default(),
        crate::host::Platform::MacOs,
    )
    .unwrap();
    let report = String::from_utf8(buf).unwrap();
    assert!(
        report.contains("BASELINE      learning 4/8 samples"),
        "{report}"
    );
}
