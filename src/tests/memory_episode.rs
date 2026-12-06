// SPDX-License-Identifier: MIT
use super::*;
use crate::collector::Collector;
use crate::domain::{RequestUsage, SignalEvent, TelemetrySource};
use crate::host::Platform;
use crate::test_support::{offline_config, FakeHost};
use std::time::Instant;

const GIB: u64 = 1 << 30;
const BASE_MS: u64 = 1_800_000_000_000;

/// Tenths of a gibibyte, in bytes.
fn gib(tenths: u64) -> u64 {
    tenths * GIB / 10
}

fn at(second: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(BASE_MS + second * 1_000)
}

/// The owner's Mac Studio (36 GiB, a 32 GiB GPU limit) a second after
/// `second` seconds: pressure normal, nothing moving, the GPU at 26.6 GiB.
fn mac(second: u64) -> Sample {
    let mut sample = Sample {
        ts: Some(BASE_MS + second * 1_000),
        updated: format!("02:{:02}:{:02}", 48 + second / 60, second % 60),
        rate_ready: true,
        vm_available: true,
        swap_available: true,
        total_memory: 36 * GIB,
        availability: Some(15),
        pressure: "GREEN".into(),
        pressure_meaning: "normal".into(),
        pressure_tone: Tone::Green,
        swap_total: GIB,
        swap_used: 163 * MIB,
        wired: gib(266) + gib(19),
        gpu_in_use: Some(gib(266)),
        anonymous: gib(14),
        compressor: gib(23),
        file_backed: gib(18),
        llm_provider: "oMLX".into(),
        llm_model: "Qwen4-35B-A3B-UD-Q4_K_M".into(),
        llm_status: "prefilling".into(),
        llm_source: TelemetrySource::Live,
        llm_observed_at: Some(at(second)),
        llm_count: 2,
        llm_active_requests: Some(1),
        llm_waiting_requests: Some(0),
        llm_prefill_tps: Some(1233.5),
        llm_prefill_tps_live: true,
        llm_requests: vec![RequestUsage {
            provider: "oMLX".into(),
            model: "Qwen4-35B-A3B-UD-Q4_K_M".into(),
            id: "max-prompt".into(),
            prompt: 261_889,
            // Read all the while, so it is not waiting for a first token.
            prefilled: Some((600 * second).min(261_889)),
            observed_at: Some(at(second)),
            ..RequestUsage::default()
        }],
        ..Sample::default()
    };
    // A Mac wherever the tests run: `apple_gpu()` is what makes the
    // sample's GPU memory shared rather than unknown, and a fixture named
    // for a Mac has to be one on Linux too, or the story loses its GPU
    // clause there and only.
    sample.metal.gpu_cores = Some(32);
    sample.metal.resource_limit = Some(32 * GIB);
    sample
}

/// The same machine with the OS's pressure level raised to warning: the
/// GPU at 27.8 GiB, 2.1 GiB of free memory and file cache left.
fn pressed(second: u64) -> Sample {
    Sample {
        pressure: "YELLOW".into(),
        pressure_meaning: "warning".into(),
        pressure_tone: Tone::Yellow,
        availability: Some(6),
        wired: gib(278) + gib(19),
        gpu_in_use: Some(gib(278)),
        compressor: gib(28),
        file_backed: gib(14),
        ..mac(second)
    }
}

#[test]
fn an_episode_is_told_when_it_begins_and_when_memory_has_been_normal_for_half_a_minute() {
    let thresholds = Thresholds::default();
    let mut episodes = Episodes::default();
    // Four quiet minutes while the GPU's memory grows.
    for second in 1..=240 {
        let mut sample = mac(second);
        sample.gpu_in_use = Some(gib(266) + (gib(278) - gib(266)) * (second - 1) / 240);
        assert_eq!(
            episodes.observe(&sample, at(second), thresholds, None),
            None
        );
        assert!(!episodes.active());
    }
    // The OS raises its level: the row says what is measured then.
    let began = episodes
        .observe(&pressed(241), at(241), thresholds, None)
        .expect("told as it begins");
    assert_eq!(
        began.summary,
        "pressure watch · 2.1 GiB left for models · GPU memory 27.8 GiB, +1.2 GiB in 4m · \
         while a 261.9k prompt is read"
    );
    assert_eq!(began.tone, Tone::Yellow);
    assert!(episodes.active());
    // While it lasts nothing more is told; what moves is counted.
    for (second, compress, swap) in [
        (242, 865 * MIB, 0),
        (243, 400 * MIB, 0),
        (244, 0, 629_146),
        (245, 0, 0),
    ] {
        let mut sample = pressed(second);
        sample.compress = compress;
        sample.swap_out = swap;
        assert_eq!(
            episodes.observe(&sample, at(second), thresholds, None),
            None
        );
    }
    // The last compression spike's processes go on the closing row.
    episodes.spike(Some("no single process".into()));
    episodes.spike(Some(
        "splash grew 553.8 MiB, 324.0 MiB of it compressed".into(),
    ));
    // Normal again, but not yet for half a minute: still one story.
    for second in 246..275 {
        assert_eq!(
            episodes.observe(&mac(second), at(second), thresholds, None),
            None
        );
        assert!(episodes.active());
    }
    let ended = episodes
        .observe(&mac(275), at(275), thresholds, None)
        .expect("told once it has been normal for half a minute");
    assert_eq!(
        ended.summary,
        "normal again after 4s · compressed 1.2 GiB · swap peak 614.4 KiB/s · splash grew \
         553.8 MiB, 324.0 MiB of it compressed"
    );
    assert_eq!(ended.tone, Tone::Green);
    assert!(!episodes.active());
    assert_eq!(episodes.observe(&mac(276), at(276), thresholds, None), None);
}

#[test]
fn heavy_compression_or_swap_at_its_warning_rate_begins_one_with_pressure_normal() {
    let thresholds = Thresholds::default();
    // A second of compression is a blip: no episode.
    let mut blip = mac(1);
    blip.compress = 110 * MIB;
    let mut episodes = Episodes::default();
    assert_eq!(episodes.observe(&blip, at(1), thresholds, None), None);
    // Heavy compression, as the spike tracker calls it: the rate leads.
    let mut heavy = mac(2);
    heavy.compress = 120 * MIB;
    heavy.compression_heavy = true;
    heavy.llm_requests.clear();
    // It is known to be heavy three seconds in: the story is dated and
    // counted from where the spike began.
    let spike = Some((at(1), 300 * MIB));
    let row = episodes
        .observe(&heavy, at(4), thresholds, spike)
        .expect("told");
    assert_eq!(
        row.summary,
        "heavy compression 120.0 MiB/s · 3.8 GiB left for models"
    );
    assert_eq!(row.tone, Tone::Yellow);
    for second in 5..34 {
        assert_eq!(
            episodes.observe(&mac(second), at(second), thresholds, None),
            None
        );
    }
    assert_eq!(
        episodes
            .observe(&mac(34), at(34), thresholds, None)
            .map(|row| row.summary)
            .as_deref(),
        Some("normal again after 3s · compressed 300.0 MiB")
    );

    // Swap at its warning rate; a trickle under it begins nothing.
    let mut episodes = Episodes::default();
    let mut trickle = mac(1);
    trickle.swap_out = 629_146;
    assert_eq!(episodes.observe(&trickle, at(1), thresholds, None), None);
    let mut swapping = mac(2);
    swapping.swap_in = MIB;
    swapping.swap_out = MIB;
    swapping.llm_requests.clear();
    let row = episodes
        .observe(&swapping, at(2), thresholds, None)
        .expect("told");
    assert!(
        row.summary.starts_with("swapping 2.0 MiB/s · "),
        "{}",
        row.summary
    );

    // Critical pressure is told in red, and past the GPU limit says so.
    let mut episodes = Episodes::default();
    let mut critical = pressed(1);
    critical.pressure = "RED".into();
    critical.gpu_in_use = Some(33 * GIB);
    critical.llm_requests.clear();
    let row = episodes
        .observe(&critical, at(1), thresholds, None)
        .expect("told");
    assert_eq!(row.summary, "pressure critical · over GPU limit by 1.0 GiB");
    assert_eq!(row.tone, Tone::Red);
}

#[test]
fn growth_is_named_only_when_it_is_half_a_gibibyte_and_the_runtimes_where_no_gpu_reports() {
    let thresholds = Thresholds::default();
    // GPU memory that grew 300 MiB: not worth naming.
    let mut episodes = Episodes::default();
    episodes.observe(&mac(1), at(1), thresholds, None);
    let mut later = pressed(60);
    later.gpu_in_use = Some(gib(266) + 300 * MIB);
    later.wired = gib(266) + 300 * MIB + gib(19);
    later.llm_requests.clear();
    let row = episodes
        .observe(&later, at(60), thresholds, None)
        .expect("told");
    assert!(!row.summary.contains("GPU memory"), "{}", row.summary);

    // No GPU memory reading: the runtime's own memory, where it grew.
    let mut episodes = Episodes::default();
    let mut first = mac(1);
    first.gpu_in_use = None;
    first.llm_rss = 20 * GIB;
    episodes.observe(&first, at(1), thresholds, None);
    let mut later = pressed(46);
    later.gpu_in_use = None;
    later.llm_rss = 21 * GIB;
    later.llm_requests.clear();
    let row = episodes
        .observe(&later, at(46), thresholds, None)
        .expect("told");
    assert!(
        row.summary
            .ends_with("runtime memory 21.0 GiB, +1.0 GiB in 45s"),
        "{}",
        row.summary
    );
}

#[test]
fn an_episode_stands_in_for_its_details_but_not_for_a_row_in_red() {
    for state in [
        "PRESSURE",
        "PAGING",
        "COMPRESSION",
        "MEMORY STRESS",
        "PAGING ACTIVE",
        "WATCH PAGING",
    ] {
        assert!(belongs(state, Tone::Yellow, false), "{state}");
        assert!(belongs(state, Tone::Green, false), "{state}");
        // Told in red, a state is news of its own.
        assert!(!belongs(state, Tone::Red, true), "{state}");
    }
    // A healthy host state is the episode's only as the return from a
    // memory state: the GPU going busy while pressure lasts is its own row.
    for state in ["LLM READY", "IDLE", "GPU BUSY"] {
        assert!(belongs(state, Tone::Green, true), "{state}");
        assert!(!belongs(state, Tone::Green, false), "{state}");
    }
    assert!(memory_state("MEMORY STRESS") && memory_state("HEAVY PAGING"));
    assert!(!memory_state("LLM READY") && !memory_state("THERMAL LIMIT"));
    for state in [
        "MEMORY BOTTLENECK",
        "SWAP THRASHING",
        "HEAVY PAGING",
        "MEMORY",
        "DONE",
        "SLOWDOWN",
        "FIRST TOKEN",
        "THERMAL",
    ] {
        assert!(!belongs(state, Tone::Yellow, true), "{state}");
    }
    // A row kept out is remembered, so nothing puts it back.
    let mut episodes = Episodes::default();
    assert!(!episodes.hidden(at(1)));
    episodes.hide(at(1));
    assert!(episodes.hidden(at(1)) && !episodes.hidden(at(2)));
}

/// The owner's server on 2026-12-05 while one 261.9k-token prompt was read,
/// as mlxtop's log has it: the sample of each second.
fn owners_event(second: u64) -> Sample {
    match second {
        // 02:48:30–02:52:30: pressure normal, free memory falling as the
        // GPU's grows, a second of compression now and then, no swap.
        1..=240 => {
            let mut sample = mac(second);
            let grown = (gib(278) - gib(266)) * (second - 1) / 240;
            sample.gpu_in_use = Some(gib(266) + grown);
            sample.wired = gib(266) + grown + gib(19);
            sample.compress = match second {
                90 => 40 * MIB,
                150 => 110 * MIB,
                200 => 91 * MIB,
                215 => 87 * MIB,
                216 => 59 * MIB,
                _ => 0,
            };
            sample
        }
        // 02:52:45: free memory at 6%, pressure warning, 1.6 GiB
        // compressed in ten seconds.
        241..=250 => {
            let mut sample = pressed(second);
            sample.compress = match second {
                241 => 865,
                242 => 400,
                243 => 200,
                244 => 100,
                245 => 60,
                246 => 20,
                247 => 10,
                _ => 0,
            } * MIB;
            sample
        }
        // 02:53:00–02:54:15: pressure warning, a trickle of swap.
        251..=346 => {
            let mut sample = pressed(second);
            sample.swap_out = match second {
                255..=260 => 104_858,
                298..=300 => 629_146,
                _ => 0,
            };
            sample
        }
        // 02:54:30 on: normal again.
        _ => {
            let mut sample = mac(second);
            sample.gpu_in_use = Some(gib(266));
            sample
        }
    }
}

fn row(event: &SignalEvent) -> String {
    format!("{} {}", event.state, event.summary)
}

#[test]
fn the_owners_long_prompt_is_one_memory_story_and_swap_was_never_its_first_sign() {
    let mut collector = Collector::with_host(
        600,
        offline_config(),
        Box::new(FakeHost::default()),
        Platform::MacOs,
        None,
    );
    let mut app = crate::tests::test_app(0);
    // The Overview as the owner's terminal had it, at one moment.
    let mut screen = |collector: &Collector, name: &str| {
        app.collector = collector.view();
        let screen = crate::tests::render_app(&app, 166, 42);
        if let Some(dir) = std::env::var_os("MLXTOP_PAGING_RENDER_DIR") {
            let path = std::path::Path::new(&dir).join(format!("paging_{name}_166x42.txt"));
            std::fs::write(path, &screen).unwrap();
        }
        screen
    };
    let lane = |collector: &Collector, second: usize| {
        let history = &collector.compression_history;
        history[second - 1].tone
    };
    let run = |collector: &mut Collector, seconds: std::ops::RangeInclusive<u64>| {
        for second in seconds {
            collector.conclude(owners_event(second), Instant::now());
        }
    };

    // The build-up: a second of compression at a time, up to 110 MiB/s.
    run(&mut collector, 1..=215);
    let build_up = screen(&collector, "1_build_up");
    assert!(build_up.contains(" memory not tight  ┐"), "{build_up}");
    assert!(!build_up.contains("heavy compression"), "{build_up}");
    run(&mut collector, 216..=240);
    // Blips are the lane's own colour, change no state and write nothing.
    assert!(collector
        .compression_history
        .iter()
        .all(|point| point.tone == Tone::Green));
    assert!(
        collector.signals.iter().all(|event| !matches!(
            event.state.as_str(),
            "COMPRESSION" | "COMPRESSION ACTIVE" | "MEMORY" | "PRESSURE" | "PAGING"
        )),
        "{:?}",
        collector.signals.iter().map(row).collect::<Vec<_>>()
    );

    // The peak: the OS raises its level and the compressor works.
    run(&mut collector, 241..=241);
    let first = screen(&collector, "2a_peak_first_second");
    assert!(
        first.contains(" pressure watch · compressing 865.0 MiB/s  ┐"),
        "{first}"
    );
    // One second of it is not yet heavy; the second takes it past a
    // gibibyte, and the bar already drawn takes the colour too.
    assert_eq!(lane(&collector, 241), Tone::Green);
    run(&mut collector, 242..=243);
    assert_eq!(lane(&collector, 241), Tone::Yellow);
    assert_eq!(lane(&collector, 243), Tone::Yellow);
    assert_eq!(collector.current.impact, "MEMORY STRESS");
    let peak = screen(&collector, "2_peak");
    assert!(
        peak.contains(" pressure watch · compressing 865.0 MiB/s  ┐"),
        "{peak}"
    );
    let memory: Vec<String> = collector
        .signals
        .iter()
        .filter(|event| event.state == "MEMORY")
        .map(row)
        .collect();
    assert_eq!(
        memory,
        ["MEMORY pressure watch · 2.1 GiB left for models · GPU memory 27.8 GiB, +1.2 GiB in 4m · \
          while a 261.9k prompt is read"]
    );

    // A trickle of swap under pressure: named for what it is, at its rate,
    // its bar the lane's own colour, and never "memory is short".
    run(&mut collector, 244..=300);
    let trickle = screen(&collector, "3_swap_trickle");
    assert!(
        trickle.contains(" pressure watch · swapping 614.4 KiB/s  ┐"),
        "{trickle}"
    );
    assert!(!trickle.contains("memory is short"), "{trickle}");
    assert!(collector
        .swap_history
        .iter()
        .all(|point| matches!(point.tone, Tone::Green | Tone::Muted)));

    // A minute after the OS's level is back to normal.
    run(&mut collector, 301..=407);
    let after = screen(&collector, "4_a_minute_after");
    assert!(after.contains(" memory not tight  ┐"), "{after}");
    assert!(!after.contains("swapping 614.4"), "{after}");

    // The Journal: one row when it began and one when it was over, and the
    // preview holds none of the rows the same event wrote one by one.
    let memory: Vec<String> = collector
        .signals
        .iter()
        .filter(|event| event.state == "MEMORY")
        .map(row)
        .collect();
    assert_eq!(memory.len(), 2, "{memory:?}");
    assert_eq!(
        memory[1],
        "MEMORY normal again after 1m 45s · compressed 1.6 GiB · swap peak 614.4 KiB/s"
    );
    let details = [
        "PRESSURE",
        "PAGING",
        "COMPRESSION",
        "MEMORY STRESS",
        "LLM READY",
    ];
    let shown: Vec<String> = collector
        .signals
        .iter()
        .filter(|event| event.preview && details.contains(&event.state.as_str()))
        .map(row)
        .collect();
    assert!(shown.is_empty(), "{shown:?}");
    assert!(collector
        .signals
        .iter()
        .filter(|event| event.state == "MEMORY")
        .all(|event| event.preview));
    // They are still in the full Journal, the compressor's spike among them.
    let kept: Vec<String> = collector
        .signals
        .iter()
        .filter(|event| !event.preview)
        .map(row)
        .collect();
    assert!(
        kept.iter().any(|row| row == "PRESSURE memory state watch"),
        "{kept:?}"
    );
    assert!(
        kept.iter()
            .any(|row| row == "COMPRESSION compressed 1.6 GiB in 6s"),
        "{kept:?}"
    );
    assert!(after.contains("MEMORY"), "{after}");
    assert!(
        after.contains("normal again after 1m 45s · compressed 1.6 GiB"),
        "{after}"
    );
    // The preview's edge counts what it left to the full Journal as what
    // it is: details, not requests.
    assert!(after.contains(" more in full journal "), "{after}");
    assert!(!after.contains("requests in full journal"), "{after}");
}
