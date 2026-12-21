// SPDX-License-Identifier: MIT
use super::*;
use crate::domain::{CorrelationInsight, DropEpisode, RequestUsage, ThroughputDirection};
use crate::test_support::run_lines as lines;
use std::time::{Duration, SystemTime};

fn at(second: u64) -> Option<SystemTime> {
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000 + second))
}

fn writing(second: u64, tps: f64) -> Sample {
    Sample {
        llm_observed_at: at(second),
        llm_generation_tps: Some(tps),
        llm_generation_tps_live: true,
        system_power_mw: Some(60_000),
        ..Sample::default()
    }
}

#[test]
fn a_session_counts_work_energy_and_the_speed_each_cause_cost() {
    let mut run = Run::default();
    for second in 0..10 {
        run.observe(&writing(second, 50.0));
    }
    // Four seconds at half the usual speed, with paging beside it.
    for second in 10..14 {
        let mut sample = writing(second, 25.0);
        sample.correlation = CorrelationInsight {
            direction: ThroughputDirection::Down,
            cause: CorrelationCause::Paging,
            episode: Some(DropEpisode {
                reference: 50.0,
                ..Default::default()
            }),
            ..CorrelationInsight::default()
        };
        run.observe(&sample);
    }
    // A stall costs its whole interval.
    let mut stalled = writing(14, 0.0);
    stalled.llm_generation_tps_live = false;
    stalled.correlation = CorrelationInsight {
        direction: ThroughputDirection::Down,
        cause: CorrelationCause::Stall,
        ..CorrelationInsight::default()
    };
    run.observe(&stalled);
    // A gap longer than polling is not counted.
    run.observe(&writing(100, 50.0));

    assert_eq!(run.generating, 14.0);
    assert_eq!(run.tokens, 9.0 * 50.0 + 4.0 * 25.0);
    assert_eq!(run.lost.get("paging"), Some(&2.0));
    assert_eq!(run.lost.get("generation stalled"), Some(&1.0));
    assert_eq!(run.joules, 14.0 * 60.0);
    let per_token = run.joules_per_token().unwrap();
    assert!((per_token - 840.0 / 550.0).abs() < 1e-9);

    let mut requests = History::default();
    let request = |id: &str, prompt, output, queued, prefilled: Option<u64>, second| RequestUsage {
        id: id.into(),
        prompt,
        output: Some(output),
        queued,
        prefilled,
        observed_at: at(second),
        ..RequestUsage::default()
    };
    requests.observe(&[request("a", 30_000, 0, true, None, 0)]);
    requests.observe(&[request("a", 30_000, 0, false, Some(1000), 2)]);
    requests.observe(&[request("a", 30_000, 10, false, None, 12)]);
    requests.observe(&[request("a", 30_000, 400, false, None, 22)]);
    let timing = requests
        .timing(&request("a", 0, 0, false, None, 0))
        .unwrap();
    assert_eq!(
        (timing.queued, timing.prefill, timing.decode),
        (2.0, 10.0, 10.0)
    );
    assert_eq!(timing.first_token(), 12.0);
    assert_eq!(
        crate::collector::timing_label(&timing),
        "waited 2s → prompt 10s → answer 10s"
    );

    let sample = Sample {
        llm_cache_efficiency: Some(91.0),
        ..Sample::default()
    };
    let text = lines(&run, &requests, &sample, Some(300.0)).join("\n");
    for expected in [
        "Watched 1m 40s · writing 14s",
        "Speed lost: 3s of work",
        "paging",
        "generation stalled",
        "Requests: 1 · time went to waiting 9% · prompt 45% · answer 45%",
        "first token: median 12s · slowest 12s",
        // Named as every panel names it, not by the runtime's id.
        "slowest: #1 · 40 tok/s · 30.0k prompt",
        "KV cache: 91% of prompt tokens served from cache since the runtime started · ≈5m 0s of prefill saved while watched",
        "Energy: 1.53 J per token written",
    ] {
        assert!(text.contains(expected), "missing {expected}\n{text}");
    }
    // The biggest cost comes first.
    assert!(text.find("paging").unwrap() < text.find("generation stalled").unwrap());

    // The two lines that are parts of a whole carry them as numbers, for
    // the bars the screen draws; their words are unchanged.
    let rows = rows(&run, &requests, &sample, Some(300.0));
    let bar = |start: &str| {
        rows.iter()
            .find(|row| row.text.starts_with(start))
            .and_then(|row| row.bar.clone())
            .unwrap()
    };
    let watched = bar("Watched");
    assert_eq!(watched.label, "watched 1m 40s");
    assert_eq!((watched.parts, watched.whole), ([0.0, 0.0, 14.0], 100.0));
    assert_eq!(watched.words, "writing 14s");
    let went = bar("Requests:");
    assert_eq!(went.label, "requests 1");
    assert_eq!((went.parts, went.whole), ([2.0, 10.0, 10.0], 22.0));
    assert_eq!(went.words, "waiting 9% · prompt 45% · answer 45%");
    assert_eq!(rows.iter().filter(|row| row.bar.is_some()).count(), 2);

    let quiet = lines(
        &Run::default(),
        &History::default(),
        &Sample::default(),
        None,
    );
    assert!(quiet
        .iter()
        .any(|line| line.contains("no slowdown or stall")));
}

#[test]
fn energy_counts_the_gpus_own_power_where_the_machine_reports_none() {
    use crate::gpu::{Device, Limits, Vendor};
    let card = |uuid: &str, milliwatts: Option<u64>| Device {
        index: 0,
        uuid: uuid.into(),
        vendor: Vendor::Nvidia,
        name: "NVIDIA RTX 4090".into(),
        utilization: Some(97),
        used: Some(1 << 30),
        total: Some(24 << 30),
        temperature: Some(70),
        throttle_reasons: None,
        unified: false,
        limits: Limits {
            power_mw: milliwatts,
            ..Limits::default()
        },
    };
    let on_cards = |gpus: Vec<Device>, system: Option<u64>| {
        let mut run = Run::default();
        for second in 0..10 {
            let mut sample = writing(second, 50.0);
            sample.system_power_mw = system;
            sample.gpus = gpus.clone();
            run.observe(&sample);
        }
        run
    };
    // Linux and Windows: the cards' own power, every card's.
    let cards = vec![card("GPU-a", Some(180_000)), card("GPU-b", Some(20_000))];
    let run = on_cards(cards.clone(), None);
    assert_eq!(run.joules, 9.0 * 200.0);
    assert!(run.gpu_power);
    assert_eq!(run.joules_per_token(), Some(1800.0 / 450.0));
    let sample = Sample {
        gpus: cards.clone(),
        ..Sample::default()
    };
    let text = lines(&run, &History::default(), &sample, None).join("\n");
    assert!(
        text.contains("Energy: 4.00 J per token written · 0.5 Wh while working · GPU power only"),
        "{text}"
    );
    // An APU's reading covers its CPU cores too.
    let mut apu = card("AMD-apu", Some(86_000));
    apu.vendor = Vendor::Amd;
    apu.unified = true;
    let apu_run = on_cards(vec![apu.clone()], None);
    let text = lines(
        &apu_run,
        &History::default(),
        &Sample {
            gpus: vec![apu],
            ..Sample::default()
        },
        None,
    )
    .join("\n");
    assert!(text.contains("· APU power only"), "{text}");
    // The whole machine, where the OS reports it, wins.
    let run = on_cards(cards, Some(60_000));
    assert_eq!(run.joules, 9.0 * 60.0);
    assert!(!run.gpu_power);
    let text = lines(&run, &History::default(), &Sample::default(), None).join("\n");
    assert!(
        text.contains("Wh while working\n") || text.ends_with("Wh while working"),
        "{text}"
    );
    // One card without a reading: unknown, not the other card's share.
    let run = on_cards(
        vec![card("GPU-a", Some(180_000)), card("GPU-b", None)],
        None,
    );
    assert_eq!(run.joules, 0.0);
    assert_eq!(run.joules_per_token(), None);
}

// Peak memory per model load, in a file of its own.
#[path = "run_loads.rs"]
mod loads;

/// The session summary draws a line that is parts of a whole as a bar, in
/// the sessions panel's marks and colours; a narrow one keeps the words.
#[test]
fn the_summary_draws_time_splits_as_bars_where_they_fit() {
    use crate::theme::{BLUE, CYAN, YELLOW};
    let row = Row {
        text: "Requests: 3 · time went to waiting 10% · prompt 60% · answer 30%".into(),
        bar: Some(Bar {
            label: "requests 3".into(),
            parts: [2.0, 12.0, 6.0],
            whole: 20.0,
            words: "waiting 10% · prompt 60% · answer 30%".into(),
        }),
    };
    let line = crate::view_chrome::summary_line(row.clone(), 14, 100);
    let text: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    // Thirty-six cells at most: a tenth, six tenths, three tenths.
    assert_eq!(
        text,
        format!(
            "requests 3    {}{}{}   waiting 10% · prompt 60% · answer 30%",
            "·".repeat(4),
            "▂".repeat(21),
            "▄".repeat(11)
        )
    );
    let colors: Vec<_> = line.spans[1..4].iter().map(|span| span.style.fg).collect();
    assert_eq!(colors, [Some(YELLOW), Some(BLUE), Some(CYAN)]);
    // What was neither reading nor writing is an empty track.
    let idle = Row {
        text: "Watched 25s · writing 4s · reading prompts 6s".into(),
        bar: Some(Bar {
            label: "watched 25s".into(),
            parts: [0.0, 6.0, 4.0],
            whole: 25.0,
            words: "reading prompts 6s · writing 4s".into(),
        }),
    };
    let line = crate::view_chrome::summary_line(idle.clone(), 14, 72);
    let text: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(
        text,
        format!(
            "watched 25s   {}{}{}   reading prompts 6s · writing 4s",
            "▂".repeat(6),
            "▄".repeat(4),
            "░".repeat(14)
        )
    );
    assert_eq!(line.spans[3].style.fg, Some(crate::theme::DIM));
    // Too narrow for a bar worth reading: the words, as printed on exit.
    let narrow = crate::view_chrome::summary_line(row.clone(), 14, 60);
    assert_eq!(narrow.spans.len(), 1);
    assert_eq!(narrow.spans[0].content, row.text);
    // The bars share a label column that holds the longest label: a
    // session past a minute keeps its bar, and both bars start together.
    let long = Row {
        bar: Some(Bar {
            label: "watched 1h 12m".into(),
            ..idle.bar.clone().unwrap()
        }),
        ..idle
    };
    let rows = [long.clone(), row.clone(), Row::from("Energy".to_owned())];
    let label = crate::view_chrome::summary_label(&rows);
    assert_eq!(label, 17);
    assert_eq!(
        crate::view_chrome::summary_label(std::slice::from_ref(&row)),
        14
    );
    let starts: Vec<usize> = [long, row]
        .into_iter()
        .map(|row| {
            let line = crate::view_chrome::summary_line(row, label, 100);
            assert!(line.spans.len() > 1, "{line:?}");
            line.spans[0].content.chars().count()
        })
        .collect();
    assert_eq!(starts, [17, 17]);
}

#[test]
fn apple_gpu_energy_is_used_when_system_power_is_missing() {
    let mut run = Run::default();
    let mut sample = writing(1, 50.0);
    sample.system_power_mw = None;
    sample.soc = Some(crate::ioreport::SocReading {
        gpu_mw: Some(30_000),
        ..Default::default()
    });
    run.observe(&writing(0, 50.0));
    run.observe(&sample);
    assert_eq!(run.joules_per_token(), Some(0.6));
    assert_eq!(run.energy_scope(), "gpu");
    let text = lines(&run, &History::default(), &sample, None).join("\n");
    assert!(text.contains("GPU power only"), "{text}");

    let mut next = writing(2, 50.0);
    next.soc = sample.soc;
    run.observe(&next);
    assert_eq!(run.joules, 90.0);
    assert_eq!(run.joules_per_token(), Some(0.9));
    assert_eq!(run.energy_scope(), "mixed");
}

#[test]
fn energy_only_counts_local_tokens_with_a_power_reading() {
    let mut run = Run::default();
    run.observe(&writing(0, 50.0));
    let mut remote = writing(1, 50.0);
    remote.llm_remote = true;
    run.observe(&remote);
    assert_eq!(run.joules, 0.0);
    let mut missing = writing(2, 50.0);
    missing.system_power_mw = None;
    run.observe(&missing);
    run.observe(&writing(3, 50.0));
    assert_eq!(run.tokens, 150.0);
    assert_eq!(run.joules, 60.0);
    assert_eq!(run.joules_per_token(), Some(1.2));
}
