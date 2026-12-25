// SPDX-License-Identifier: MIT
use super::*;
use crate::domain::{CorrelationCause, RequestUsage, Sample, ThermalLevel, ThermalState};
use crate::request_history::{Entry, Timing};
use crate::run::Run;
use std::time::{Duration, SystemTime};

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

fn at(second: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + second)
}

/// A live sample taken at `second`, with nothing in it.
fn quiet(second: u64) -> Sample {
    Sample {
        llm_observed_at: Some(at(second)),
        pressure: "GREEN".into(),
        ..Sample::default()
    }
}

/// A second of answering at `speed`, reading `weights` bytes of weights
/// from disk.
fn answering(second: u64, speed: f64, weights: u64) -> Sample {
    let mut sample = quiet(second);
    sample.llm_generation_tps = Some(speed);
    sample.llm_generation_tps_live = true;
    sample.disk.read = Some(weights);
    sample.disk.weights = weights;
    sample
}

fn observe(run: &mut Run, samples: impl IntoIterator<Item = Sample>) {
    let history = History::default();
    for sample in samples {
        run.limits.observe(&sample, &history);
    }
}

fn limits_of(run: &Run, sample: &Sample, requests: &History) -> Vec<Limit> {
    let none = VecDeque::new();
    list(&Inputs {
        sample,
        run,
        requests,
        alone: &none,
        together: &none,
        room: Some(26 * GIB / 10),
    })
}

fn find<'a>(limits: &'a [Limit], id: &str) -> &'a Limit {
    limits
        .iter()
        .find(|limit| limit.id == id)
        .unwrap_or_else(|| panic!("no {id} in {limits:#?}"))
}

/// The owner's server: 213 answering seconds, 159 of them reading weights
/// from disk at 118 tok/s against 172 without.
fn owners_answers() -> Run {
    let mut run = Run::default();
    // The first sample only starts the clock.
    observe(&mut run, [quiet(0)]);
    observe(
        &mut run,
        (1..=159).map(|second| answering(second, 118.0, 36 * MIB)),
    );
    observe(
        &mut run,
        (160..=213).map(|second| answering(second, 172.0, 0)),
    );
    run
}

#[test]
fn weights_read_from_disk_are_costed_by_both_speeds() {
    let run = owners_answers();
    let mut sample = quiet(214);
    sample.total_memory = 36 * GIB;
    sample.llm_model_size = Some(423 * GIB / 10);
    sample.llm_model_memory = Some(27 * GIB);
    let limits = limits_of(&run, &sample, &History::default());
    let limit = find(&limits, "weights_from_disk");
    assert_eq!(
        limit.headline,
        "weights read from disk while answering, 31% slower in 75% of the time"
    );
    assert_eq!(
        limit.what,
        "While it answers, the runtime reads the model's weights from disk in 75% of the seconds, at a median 118 tok/s against 172 without (31% slower). The model's files are 42.3 GiB on 36.0 GiB of memory."
    );
    assert_eq!(limit.cost, "≈50s of answering lost in 3m 33s");
    let lost = limit.lost_s.unwrap();
    assert!(
        (lost - 159.0 * (1.0 - 118.0 / 172.0)).abs() < 0.01,
        "{lost}"
    );
    assert_eq!(
        limit.step,
        "Try a model or quantisation of about 29.6 GiB or less (27.0 GiB held now + 2.6 GiB left for models)."
    );
    assert_eq!(
        limit.measured,
        "from 213 answering seconds, by whether the runtime read weights from disk in each"
    );
    assert_eq!(
        overview_line(&limits).unwrap(),
        "Biggest limit this session: weights read from disk while answering, 31% slower in 75% of the time · b for all"
    );
}

#[test]
fn disk_cost_uses_only_matched_work_and_elapsed_time() {
    let mut run = Run::default();
    observe(&mut run, [quiet(0)]);
    // Two seconds per poll. The first 20 seconds with reads have controls.
    // The remaining 60 with four concurrent writers have no control.
    observe(&mut run, (1..=10).map(|i| answering(2 * i, 100.0, 0)));
    observe(&mut run, (11..=20).map(|i| answering(2 * i, 50.0, MIB)));
    observe(
        &mut run,
        (21..=50).map(|i| {
            let mut s = answering(2 * i, 20.0, MIB);
            s.llm_active_requests = Some(4);
            s
        }),
    );
    let limits = limits_of(&run, &quiet(101), &History::default());
    let limit = find(&limits, "weights_from_disk");
    assert_eq!(limit.lost_s, Some(10.0));
    assert!(limit.what.contains("20s of 1m 20s"), "{}", limit.what);
    assert!(
        limit.measured.contains("100 answering seconds"),
        "{}",
        limit.measured
    );
    assert!(!limit.headline.contains("80% of the time"));
}

#[test]
fn disk_time_is_estimated_per_comparable_workload() {
    let mut run = Run::default();
    observe(&mut run, [quiet(0)]);
    observe(
        &mut run,
        (1..=40).map(|i| {
            let fast = i <= 20;
            let reads = (i - 1) % 20 >= 10;
            let tps = match (fast, reads) {
                (true, false) => 200.,
                (true, true) => 180.,
                (false, false) => 50.,
                (false, true) => 25.,
            };
            let mut s = answering(i, tps, if reads { MIB } else { 0 });
            s.llm_active_requests = Some(if fast { 1 } else { 2 });
            s
        }),
    );
    let limits = limits_of(&run, &quiet(41), &History::default());
    // 10s × 10% + 10s × 50%. A ratio of pooled speeds yields 3.6s.
    assert_eq!(find(&limits, "weights_from_disk").lost_s, Some(6.0));
}

#[test]
fn weights_that_cost_no_speed_or_are_rare_or_barely_watched_are_no_limit() {
    let sample = quiet(500);
    // As fast with the reads as without.
    let mut even = Run::default();
    observe(&mut even, [quiet(0)]);
    observe(&mut even, (1..=60).map(|s| answering(s, 168.0, 36 * MIB)));
    observe(&mut even, (61..=120).map(|s| answering(s, 172.0, 0)));
    assert!(limits_of(&even, &sample, &History::default()).is_empty());
    // In fewer than a tenth of the answering seconds.
    let mut rare = Run::default();
    observe(&mut rare, [quiet(0)]);
    observe(&mut rare, (1..=10).map(|s| answering(s, 118.0, 36 * MIB)));
    observe(&mut rare, (11..=200).map(|s| answering(s, 172.0, 0)));
    assert!(limits_of(&rare, &sample, &History::default()).is_empty());
    // Under thirty answering seconds watched.
    let mut brief = Run::default();
    observe(&mut brief, [quiet(0)]);
    observe(&mut brief, (1..=12).map(|s| answering(s, 118.0, 36 * MIB)));
    observe(&mut brief, (13..=24).map(|s| answering(s, 172.0, 0)));
    assert!(limits_of(&brief, &sample, &History::default()).is_empty());
    // A speed that is not live (the runtime's last reading, while idle) is
    // not an answering second.
    let mut stale = Run::default();
    observe(&mut stale, [quiet(0)]);
    observe(
        &mut stale,
        (1..=100).map(|s| {
            let mut sample = answering(s, 93.7, 0);
            sample.llm_generation_tps_live = false;
            sample
        }),
    );
    assert_eq!(stale.limits.in_memory.seconds, 0.0);
}

#[test]
fn weights_read_in_every_answering_second_are_told_without_a_cost() {
    let mut run = Run::default();
    observe(&mut run, [quiet(0)]);
    observe(&mut run, (1..=60).map(|s| answering(s, 118.0, 36 * MIB)));
    let limits = limits_of(&run, &quiet(61), &History::default());
    let limit = find(&limits, "weights_from_disk");
    assert_eq!(limit.lost_s, None);
    assert!(limit.cost.is_empty());
    assert!(
        limit
            .what
            .contains("in 100% of the seconds; too few seconds went without it to compare"),
        "{}",
        limit.what
    );
}

#[test]
fn a_model_larger_than_memory_is_said_before_anything_is_measured() {
    let mut sample = quiet(0);
    sample.total_memory = 36 * GIB;
    sample.llm_model_size = Some(423 * GIB / 10);
    let limits = limits_of(&Run::default(), &sample, &History::default());
    let limit = find(&limits, "weights_from_disk");
    assert_eq!(limit.title, "The model does not fit in memory");
    assert_eq!(
        limit.what,
        "The model's files are 42.3 GiB on 36.0 GiB of memory. Watch for disk reads while it answers."
    );
    assert_eq!(limit.lost_s, None);
    assert_eq!(
        limit.measured,
        "from the model's files and this machine's memory"
    );
    // A model that fits says nothing.
    sample.llm_model_size = Some(20 * GIB);
    assert!(limits_of(&Run::default(), &sample, &History::default()).is_empty());
    // Qwen4-35B-A3B's 43.3 GiB of files hold a 20.3 GiB n-gram table the
    // runtime reads from disk by design: 23 GiB of model fits in 36.
    sample.llm_model_size = Some(433 * GIB / 10);
    sample.model.engram = Some(crate::model_variant::Engram {
        bytes: Some(21_760_487_424),
        ..Default::default()
    });
    assert!(limits_of(&Run::default(), &sample, &History::default()).is_empty());
    // All the weights a runtime says it holds, streaming none (Splash's
    // target weights), win over the files.
    sample.model.engram = None;
    sample.model.resident_weights_bytes = Some(23 * GIB);
    assert!(limits_of(&Run::default(), &sample, &History::default()).is_empty());
    // Said as the weights it holds, not its files.
    sample.model.resident_weights_bytes = Some(40 * GIB);
    let limits = limits_of(&Run::default(), &sample, &History::default());
    let held = find(&limits, "weights_from_disk");
    assert_eq!(
        held.headline,
        "the model's weights are larger than this machine's memory"
    );
    assert!(held
        .what
        .starts_with("The runtime holds 40.0 GiB of weights on 36.0 GiB of memory."));
    assert_eq!(
        held.measured,
        "from the weights the runtime holds and this machine's memory"
    );
    sample.model.resident_weights_bytes = None;
    // Memory after loading (oMLX's actual size) or the whole file
    // (llama.cpp's size) is no such measure: the files speak.
    sample.model.loaded_bytes = Some(23 * GIB);
    assert_eq!(
        find(&limits_of(&Run::default(), &sample, &History::default()), "weights_from_disk").what,
        "The model's files are 43.3 GiB on 36.0 GiB of memory. Watch for disk reads while it answers."
    );
    sample.model.loaded_bytes = None;
    sample.model.engram = Some(crate::model_variant::Engram {
        bytes: Some(21_760_487_424),
        ..Default::default()
    });
    // On a smaller machine the rest still does not fit, and is said so.
    sample.total_memory = 16 * GIB;
    let limits = limits_of(&Run::default(), &sample, &History::default());
    assert!(
        find(&limits, "weights_from_disk")
            .what
            .starts_with("The model's files are 43.3 GiB, 23.0 GiB without the 20.3 GiB n-gram table it reads from disk by design, on 16.0 GiB of memory."),
        "{:?}",
        limits
    );
}

#[test]
fn a_recurrent_model_that_read_a_prompt_again_points_at_what_the_client_changed() {
    let mut run = Run::default();
    run.request_findings = crate::request_findings::tests::every_finding();
    let mut sample = quiet(0);
    sample.model.fixed_state_bytes = Some(20_709_376);
    sample.model.recurrent = Some(true);
    let step = |run: &Run, sample: &Sample| {
        find(&limits_of(run, sample, &History::default()), "lost_cache")
            .step
            .clone()
    };
    assert_eq!(
        step(&run, &sample),
        "The model's recurrent state can't roll back to a changed prefix, so the engine read the prompt again: keep the client's template and earlier turns unchanged between requests."
    );
    // A model without recurrent state lost its cache to memory.
    sample.model.fixed_state_bytes = Some(0);
    sample.model.recurrent = Some(false);
    assert!(step(&run, &sample).starts_with("Their cached context was pushed out"));
    // A sliding-window model on mlx-lm keeps its windows as state: no
    // recurrent state, the old advice.
    let model = crate::model_facts::MlxModel {
        layout: Some(crate::model_facts::Layout {
            full_layers: 2,
            sliding_layers: 2,
            sliding_window: Some(128),
            kv_heads: Some(2),
            head_dim: Some(64),
            gdn: None,
        }),
        activation_bytes: Some(2),
        dtype: Some("bf16".into()),
        ..Default::default()
    };
    sample.model = crate::model_facts::mlx_facts(
        &model,
        crate::model_facts::Engine::MlxLm,
        Some(&crate::model_facts::KvFormat::Activations),
    );
    assert!(sample
        .model
        .fixed_state_bytes
        .is_some_and(|bytes| bytes > 0));
    assert!(step(&run, &sample).starts_with("Their cached context was pushed out"));
    // A plain model on Splash: its staging and draft window are state, its
    // GGUF has no SSM layers.
    sample.model = crate::model_facts::ModelFacts {
        fixed_state_bytes: Some(20_709_376),
        recurrent: Some(false),
        ..Default::default()
    };
    assert!(step(&run, &sample).starts_with("Their cached context was pushed out"));
    sample.model.recurrent = None;
    assert!(step(&run, &sample).starts_with("Their cached context was pushed out"));
}

/// A finished request that ended at `end`: it waited, read its prompt and
/// answered for those seconds.
fn finished(number: u64, end: u64, waited: f64, prefill: f64, decode: f64) -> Entry {
    Entry {
        number,
        usage: RequestUsage {
            provider: "oMLX".into(),
            model: "m".into(),
            id: format!("r{number}"),
            prompt: 40_000,
            output: Some(300),
            ..RequestUsage::default()
        },
        last_seen: at(end),
        output_speed: None,
        timing: Timing {
            queued: 0.0,
            stalled: waited,
            prefill,
            decode,
        },
        from_arrival: false,
        finished_at: Some(at(end)),
        conversation: None,
        still: 0.0,
        alone: None,
    }
}

/// The owner's evening: ten requests that ran five at a time and waited
/// 40 s each, and six that ran two at a time and waited almost nothing.
fn owners_requests() -> History {
    let mut history = History::default();
    let mut number = 0;
    // Two rounds of five at once: 40 s waiting, 4 s of prompt, 8 s of answer.
    for round in 0..2u64 {
        for _ in 0..5 {
            number += 1;
            history
                .entries
                .push_back(finished(number, 100 + round * 100, 40.0, 4.0, 8.0));
        }
    }
    // Three rounds of two at once: 0.4 s waiting, 1.2 s of prompt.
    for round in 0..3u64 {
        for _ in 0..2 {
            number += 1;
            history
                .entries
                .push_back(finished(number, 400 + round * 100, 0.4, 1.2, 8.0));
        }
    }
    history
}

#[test]
fn waiting_for_a_first_token_is_costed_and_set_against_the_crowd() {
    let history = owners_requests();
    let waits = waits(&history, &[]);
    assert_eq!(waits.len(), 16);
    assert_eq!(waits.iter().filter(|wait| wait.beside == 5).count(), 10);
    assert_eq!(waits.iter().filter(|wait| wait.beside == 2).count(), 6);
    let limits = limits_of(&Run::default(), &quiet(900), &history);
    let limit = find(&limits, "first_token_wait");
    // 402.4 s waited of 577.6 s.
    assert_eq!(
        limit.what,
        "Requests waited for the model for 70% of their time: a first token took a median 44s (worst 44s) over 16 requests. With 5 requests in the server it took a median 44s; with 2, 1.6s."
    );
    assert_eq!(limit.cost, "6m 42s across requests");
    assert!((limit.lost_s.unwrap() - 402.4).abs() < 0.01);
    assert_eq!(
        limit.step,
        "Try fewer simultaneous requests and compare first-token times."
    );
    assert_eq!(
        limit.headline,
        "requests waited for a first token, a median 44s"
    );
    assert_eq!(
        limit.measured,
        "across 16 finished requests. Overlapping waits count separately. Includes queue time, stalled prompts and estimated extra time reading prompts together."
    );
}

#[test]
fn what_the_machine_did_while_requests_waited_is_said_as_seen() {
    let history = owners_requests();
    // A request in the runtime's queue, with nothing read or written: the
    // GPU idle, the runtime reading 36 MiB/s from disk.
    let queued = RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "waiting".into(),
        prompt: 40_000,
        queued: true,
        ..RequestUsage::default()
    };
    let mut watching = history.clone();
    watching.observe(std::slice::from_ref(&queued));
    let mut run = Run::default();
    for second in 0..=40 {
        let mut sample = quiet(1_000 + second);
        sample.llm_requests = vec![queued.clone()];
        sample.gpu_util = Some(0);
        sample.llm_generation_tps_live = true;
        sample.llm_generation_tps = Some(0.0);
        sample.disk.read = Some(36 * MIB);
        run.limits.observe(&sample, &watching);
    }
    assert_eq!(run.limits.waiting, 40.0);
    assert_eq!(run.limits.waiting_idle, 40.0);
    let limits = limits_of(&run, &quiet(1_100), &history);
    let limit = find(&limits, "first_token_wait");
    assert!(
        limit.what.ends_with(
            " In 100% of the waiting nothing was read or written: the GPU was idle and the runtime read a median 36.0 MiB/s from disk."
        ),
        "{}",
        limit.what
    );
    assert_eq!(
        limit.step,
        "Try fewer simultaneous requests and compare first-token times. Check disk latency during the wait."
    );
    // An answer being written meanwhile is not idle waiting.
    let mut busy = Run::default();
    for second in 0..=40 {
        let mut sample = answering(1_000 + second, 100.0, 0);
        sample.llm_requests = vec![queued.clone()];
        busy.limits.observe(&sample, &watching);
    }
    assert_eq!(busy.limits.waiting, 40.0);
    assert_eq!(busy.limits.waiting_idle, 0.0);
}

#[test]
fn overlapping_request_seconds_do_not_set_the_work_scale() {
    let mut history = History::default();
    for number in 1..=5 {
        history
            .entries
            .push_back(finished(number, 60, 7.0, 1.0, 2.0));
    }
    let limits = limits_of(&owners_answers(), &quiet(300), &history);
    assert_eq!(limits[0].wait_share, Some(0.7));
    assert_eq!(limits[0].lost_s, Some(35.0));
    assert!(limits[1].lost_s.unwrap() > 35.0);
    let line = overview_line(&limits).unwrap();
    assert!(line.starts_with("This session:"));
    assert!(fit_line(&line, 60).unwrap().ends_with("b for all"));
}

#[test]
fn short_or_few_waits_are_no_limit() {
    // Sixteen requests that barely waited.
    let mut history = History::default();
    for number in 1..=16 {
        history
            .entries
            .push_back(finished(number, number * 20, 0.2, 1.0, 10.0));
    }
    assert!(limits_of(&Run::default(), &quiet(900), &history).is_empty());
    // Four requests, however long they waited.
    let mut few = History::default();
    for number in 1..=4 {
        few.entries
            .push_back(finished(number, number * 100, 40.0, 4.0, 8.0));
    }
    assert!(limits_of(&Run::default(), &quiet(900), &few).is_empty());
    // A request still in the server is not counted yet.
    let mut running = owners_requests();
    let listed: Vec<RequestUsage> = running
        .entries
        .iter()
        .map(|entry| entry.usage.clone())
        .collect();
    running.entries.truncate(16);
    assert!(waits(&running, &listed).is_empty());
}

/// A second of the owner's 261.9k-token prompt at `pressure`, with the
/// GPU holding `gpu` bytes and `compress` bytes a second compressed.
fn reading(second: u64, pressure: &str, gpu: u64, compress: u64) -> Sample {
    let mut sample = quiet(second);
    sample.pressure = pressure.into();
    sample.gpu_in_use = Some(gpu);
    sample.compress = compress;
    sample.llm_requests = vec![RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "max".into(),
        prompt: 261_889,
        prefilled: Some(200_000),
        ..RequestUsage::default()
    }];
    sample
}

#[test]
fn a_memory_episode_says_how_long_what_moved_what_grew_and_what_was_read() {
    let mut run = Run::default();
    // Four minutes of the prompt being read, GPU memory at 26.6 GiB.
    observe(
        &mut run,
        (0..=240).map(|s| reading(s, "GREEN", 266 * GIB / 10, 0)),
    );
    // Pressure warning for 1m 45s: 1.6 GiB compressed in its first ten
    // seconds, GPU memory at 27.8 GiB.
    observe(
        &mut run,
        (241..=345).map(|s| {
            let compress = if s <= 250 { 16 * GIB / 100 } else { 0 };
            reading(s, "YELLOW", 278 * GIB / 10, compress)
        }),
    );
    // Still open: told already.
    let limits = limits_of(&run, &quiet(346), &History::default());
    let limit = find(&limits, "memory_pressure");
    assert_eq!(
        limit.what,
        "Memory pressure was above normal for 1m 45s: 1.6 GiB was compressed. A 261.9k-token prompt was in the server. GPU memory grew 1.2 GiB to 27.8 GiB before it."
    );
    assert_eq!(limit.headline, "memory pressure for 1m 45s");
    assert_eq!(limit.lost_s, None);
    assert_eq!(
        limit.step,
        "2.6 GiB is left for models now: a smaller context or a smaller model keeps the OS from compressing and swapping."
    );
    // Half a minute of normal pressure closes it; a second one is counted
    // beside it, and the seconds a slowdown put on memory are its cost.
    observe(&mut run, (346..=400).map(quiet));
    assert_eq!(run.limits.episodes.len(), 1);
    observe(
        &mut run,
        (401..=420).map(|s| reading(s, "RED", 278 * GIB / 10, 0)),
    );
    run.lost
        .insert(CorrelationCause::MemoryPressure.label(), 12.0);
    run.lost.insert(CorrelationCause::Paging.label(), 8.0);
    let limits = limits_of(&run, &quiet(421), &History::default());
    let limit = find(&limits, "memory_pressure");
    assert!(
        limit.what.starts_with(
            "Memory pressure was above normal for 2m 5s in 2 episodes (the longest 1m 45s), reaching critical: 1.6 GiB was compressed."
        ),
        "{}",
        limit.what
    );
    assert_eq!(limit.cost, "≈20s of work lost");
    assert_eq!(limit.lost_s, Some(20.0));
    // Under ten seconds of pressure is no limit.
    let mut blip = Run::default();
    observe(
        &mut blip,
        (0..=6).map(|s| reading(s, "YELLOW", 27 * GIB, 0)),
    );
    assert!(limits_of(&blip, &quiet(7), &History::default()).is_empty());
}

#[test]
fn prompts_that_lost_their_cache_cost_their_reading_time() {
    let mut run = Run::default();
    run.request_findings = crate::request_findings::tests::every_finding();
    let evidence = run.request_findings.evidence();
    assert!(evidence.full_read_seconds >= CACHE_LOST);
    let limits = limits_of(&run, &quiet(0), &History::default());
    let limit = find(&limits, "lost_cache");
    assert_eq!(limit.lost_s, Some(evidence.full_read_seconds));
    assert!(
        limit.what.contains("read in full right after cached ones"),
        "{}",
        limit.what
    );
    assert!(limit.cost.ends_with("of prompt reading"), "{}", limit.cost);
    assert!(limit
        .step
        .starts_with("Their cached context was pushed out"));
    // Nothing lost, nothing said.
    assert!(limits_of(&Run::default(), &quiet(0), &History::default()).is_empty());
}

#[test]
fn heat_and_a_held_clock_are_told_with_how_long() {
    let mut run = Run::default();
    observe(&mut run, [quiet(0)]);
    observe(
        &mut run,
        (1..=130).map(|s| {
            let mut sample = quiet(s);
            sample.thermal_state = ThermalState {
                level: Some(ThermalLevel::Heavy),
                cpu_speed_limit: None,
            };
            if s <= 40 {
                sample.soc = Some(crate::ioreport::SocReading {
                    gpu: Some(crate::ioreport::Activity {
                        busy: 97,
                        mhz: Some(if s == 20 { 1_204 } else { 1_300 }),
                        max_mhz: Some(1_578),
                    }),
                    ..Default::default()
                });
            }
            sample
        }),
    );
    run.lost.insert(CorrelationCause::Thermal.label(), 31.0);
    let limits = limits_of(&run, &quiet(131), &History::default());
    let limit = find(&limits, "heat");
    assert_eq!(
        limit.what,
        "The OS held the machine back for heat for 2m 10s. The GPU's clock was held below its top speed for 40s while busy (as low as 1204 of 1578 MHz)."
    );
    assert_eq!(limit.cost, "≈31s of work lost");
    assert_eq!(limit.step, "Improve the airflow around the machine.");
    // A moderate level, which macOS calls slightly elevated, is not heat.
    let mut warm = Run::default();
    observe(
        &mut warm,
        (0..=60).map(|s| {
            let mut sample = quiet(s);
            sample.thermal_state.level = Some(ThermalLevel::Moderate);
            sample
        }),
    );
    assert!(limits_of(&warm, &quiet(61), &History::default()).is_empty());
}

#[test]
fn sharing_is_a_trade_told_last_and_never_the_biggest_limit() {
    let alone: VecDeque<f64> = std::iter::repeat_n(121.0, 20).collect();
    let together: VecDeque<f64> = std::iter::repeat_n(177.0, 20).collect();
    let run = owners_answers();
    let sample = quiet(300);
    let history = owners_requests();
    let limits = list(&Inputs {
        sample: &sample,
        run: &run,
        requests: &history,
        alone: &alone,
        together: &together,
        room: None,
    });
    // By cost: 402 s waited, then 50 s of answering lost, then the trade.
    let ids: Vec<&str> = limits.iter().map(|limit| limit.id).collect();
    assert_eq!(ids, ["first_token_wait", "weights_from_disk", "sharing"]);
    let sharing = limits.last().unwrap();
    assert!(sharing.informational && sharing.lost_s.is_none());
    assert_eq!(
        sharing.what,
        "With two or more answers at once the server writes a median 177 tok/s, against 121 with one: more in all, less for each."
    );
    assert_eq!(biggest(&limits).unwrap().id, "first_token_wait");
    // Alone, the trade is listed and nothing is called the biggest limit.
    let only = list(&Inputs {
        sample: &sample,
        run: &Run::default(),
        requests: &History::default(),
        alone: &alone,
        together: &together,
        room: None,
    });
    assert_eq!(only.len(), 1);
    assert_eq!(overview_line(&only), None);
    // Under twenty seconds of either, nothing.
    let short: VecDeque<f64> = std::iter::repeat_n(177.0, 19).collect();
    assert!(list(&Inputs {
        sample: &sample,
        run: &Run::default(),
        requests: &History::default(),
        alone: &alone,
        together: &short,
        room: None,
    })
    .is_empty());
}

#[test]
fn findings_without_a_measured_cost_follow_those_with_one() {
    // Memory pressure with no slowdown put on it, and weights costing 50 s.
    let mut run = owners_answers();
    observe(
        &mut run,
        (214..=260).map(|s| reading(s, "YELLOW", 27 * GIB, 0)),
    );
    let limits = limits_of(&run, &quiet(261), &History::default());
    let ids: Vec<&str> = limits.iter().map(|limit| limit.id).collect();
    assert_eq!(ids, ["weights_from_disk", "memory_pressure"]);
}

#[test]
fn the_list_as_text_gives_each_finding_its_cost_what_and_step() {
    let run = owners_answers();
    let limits = limits_of(&run, &quiet(300), &History::default());
    let lines = text_lines(&limits);
    assert_eq!(
        lines,
        [
            "  1. Weights are read from disk while it answers · ≈50s of answering lost in 3m 33s",
            "     While it answers, the runtime reads the model's weights from disk in 75% of the seconds, at a median 118 tok/s against 172 without (31% slower).",
            // What the model holds is not known here, so no size is named.
            "     → Try a smaller model or quantisation and compare generation speed.",
        ]
    );
}

#[test]
fn the_overviews_line_drops_its_numbers_before_its_key() {
    let line = "Biggest limit this session: weights read from disk while answering, 31% slower in 75% of the time · b for all";
    assert_eq!(fit_line(line, 120).as_deref(), Some(line));
    assert_eq!(
        fit_line(line, 100).as_deref(),
        Some("Biggest limit this session: weights read from disk while answering · b for all")
    );
    assert_eq!(
        fit_line(line, 70).as_deref(),
        Some("Biggest limit: weights read from disk while answering · b for all")
    );
    // Too narrow for any of them, or another text: the caller cuts it.
    assert_eq!(fit_line(line, 40), None);
    assert_eq!(fit_line("Generation 100.0 tok/s", 120), None);
}

#[test]
fn a_gap_in_the_samples_is_not_counted() {
    let mut run = Run::default();
    observe(&mut run, [quiet(0), answering(1, 118.0, MIB)]);
    // A minute unwatched (a pause), then one more second.
    observe(&mut run, [answering(61, 118.0, MIB)]);
    observe(&mut run, [answering(62, 118.0, MIB)]);
    assert_eq!(run.limits.from_disk.seconds, 2.0);
}

/// The owner's server as it was measured by hand on 2026-12-04, in one
/// session: the model's answers with and without weights from disk; five
/// agent sessions whose requests waited a median 44 s for a first token,
/// and two that did not; the machine idle but for the runtime's disk in
/// two thirds of that waiting; one 261.9k-token prompt that took memory
/// pressure to warning for 1m 45s; and what answers side by side wrote.
struct Owner {
    run: Run,
    requests: History,
    sample: Sample,
    alone: VecDeque<f64>,
    together: VecDeque<f64>,
}

fn owners_server() -> Owner {
    let mut run = owners_answers();
    // Requests: four rounds of five at once and three of two.
    let mut requests = History::default();
    let mut number = 0;
    for round in 0..4u64 {
        for first_token in [36.0, 44.0, 44.0, 52.0, 112.0] {
            number += 1;
            requests.entries.push_back(finished(
                number,
                1_000 + round * 200,
                first_token - 4.0,
                4.0,
                5.0,
            ));
        }
    }
    for round in 0..3u64 {
        for _ in 0..2 {
            number += 1;
            requests
                .entries
                .push_back(finished(number, 2_000 + round * 100, 0.4, 1.2, 8.0));
        }
    }
    // A hundred seconds with a request waiting: in 67 nothing was read or
    // written (the GPU idle, the runtime reading 36.1 MiB/s); in 33 another
    // request's prompt was being read.
    let queued = RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "waiting".into(),
        prompt: 40_000,
        queued: true,
        ..RequestUsage::default()
    };
    let read = RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "reading".into(),
        prompt: 40_000,
        prefilled: Some(10_000),
        ..RequestUsage::default()
    };
    let mut watching = requests.clone();
    watching.observe(&[queued.clone(), read.clone()]);
    for second in 300..=400u64 {
        let mut sample = quiet(second);
        sample.gpu_util = Some(0);
        sample.disk.read = Some(361 * MIB / 10);
        sample.llm_requests = if second <= 367 {
            vec![queued.clone()]
        } else {
            vec![queued.clone(), read.clone()]
        };
        run.limits.observe(&sample, &watching);
    }
    // The 261.9k-token prompt: four minutes of it with GPU memory at
    // 26.6 GiB, then pressure warning for 1m 45s at 27.8 GiB, 1.6 GiB
    // compressed in its first ten seconds, then normal again.
    observe(
        &mut run,
        (401..=640).map(|s| reading(s, "GREEN", 266 * GIB / 10, 0)),
    );
    observe(
        &mut run,
        (641..=745).map(|s| {
            let compress = if s <= 650 { 16 * GIB / 100 } else { 0 };
            reading(s, "YELLOW", 278 * GIB / 10, compress)
        }),
    );
    observe(&mut run, (746..=800).map(quiet));
    let mut sample = quiet(801);
    sample.total_memory = 36 * GIB;
    sample.llm_model_size = Some(423 * GIB / 10);
    sample.llm_model_memory = Some(27 * GIB);
    Owner {
        run,
        requests,
        sample,
        alone: std::iter::repeat_n(121.0, 60).collect(),
        together: std::iter::repeat_n(177.0, 40).collect(),
    }
}

#[test]
fn the_owners_server_reads_as_it_was_measured() {
    let owner = owners_server();
    let limits = list(&Inputs {
        sample: &owner.sample,
        run: &owner.run,
        requests: &owner.requests,
        alone: &owner.alone,
        together: &owner.together,
        room: Some(26 * GIB / 10),
    });
    let ids: Vec<&str> = limits.iter().map(|limit| limit.id).collect();
    assert_eq!(
        ids,
        [
            "first_token_wait",
            "weights_from_disk",
            "memory_pressure",
            "sharing"
        ]
    );
    assert_eq!(
        limits[0].what,
        "Requests waited for the model for 82% of their time: a first token took a median 44s (worst 1m 52s) over 26 requests. With 5 requests in the server it took a median 44s; with 2, 1.6s. In 67% of the waiting nothing was read or written: the GPU was idle and the runtime read a median 36.1 MiB/s from disk."
    );
    assert_eq!(limits[0].cost, "17m 54s across requests");
    assert_eq!(
        limits[1].what,
        "While it answers, the runtime reads the model's weights from disk in 75% of the seconds, at a median 118 tok/s against 172 without (31% slower). The model's files are 42.3 GiB on 36.0 GiB of memory."
    );
    assert_eq!(
        limits[2].what,
        "Memory pressure was above normal for 1m 45s: 1.6 GiB was compressed. A 261.9k-token prompt was in the server. GPU memory grew 1.2 GiB to 27.8 GiB before it."
    );
    assert_eq!(
        overview_line(&limits).unwrap(),
        "This session: requests waited for a first token, a median 44s · b for all"
    );
    if let Some(path) = std::env::var_os("MLXTOP_RENDER_FULL") {
        let mut text = Vec::new();
        crate::report::write_limits(&mut text, &limits).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

mod on_screen {
    use super::*;
    use crate::diagnosis::{assess_overview, Verdict};
    use crate::tests::{populate_dashboard_fixture, render_app, test_app};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    /// An idle, healthy server whose session measured the owner's answers.
    fn idle_app() -> crate::app::App {
        let mut app = test_app(0);
        populate_dashboard_fixture(&mut app);
        let sample = &mut app.collector.current;
        sample.correlation = Default::default();
        sample.llm_requests.clear();
        sample.llm_status = "idle".into();
        sample.llm_generation_tps_live = false;
        sample.llm_prefill_tps_live = false;
        sample.pressure = "GREEN".into();
        sample.pressure_meaning = "normal".into();
        app.collector.request_history = Default::default();
        app.collector.run = owners_answers();
        app
    }

    #[test]
    fn a_calm_verdict_names_the_biggest_limit_and_the_key() {
        let app = idle_app();
        let finding = assess_overview(&app.collector);
        assert_eq!(finding.verdict, Verdict::Healthy, "{}", finding.title);
        assert_eq!(
            finding.next,
            "Biggest limit this session: weights read from disk while answering, 31% slower in 75% of the time · b for all"
        );
        let screen = render_app(&app, 166, 42);
        assert!(
            screen.contains("Biggest limit this session: weights read from disk while answering, 31% slower in 75% of the time · b for all"),
            "{screen}"
        );
        // A warning keeps its own advice.
        let mut pressed = idle_app();
        pressed.collector.current.pressure = "RED".into();
        pressed.collector.current.pressure_meaning = "critical".into();
        let finding = assess_overview(&pressed.collector);
        assert_ne!(finding.verdict, Verdict::Healthy);
        assert!(!finding.next.contains("Biggest limit"), "{}", finding.next);
        // With nothing measured, the line is what it was.
        let mut fresh = idle_app();
        fresh.collector.run = Default::default();
        assert!(!assess_overview(&fresh.collector)
            .next
            .contains("Biggest limit"));
    }

    /// The overlay as it would read on the owner's server.
    #[test]
    fn the_overlay_lists_the_owners_server_in_full() {
        let owner = owners_server();
        let mut app = idle_app();
        app.collector.run = owner.run;
        app.collector.request_history = owner.requests;
        app.collector.operator_history.alone = owner.alone;
        app.collector.operator_history.together = owner.together;
        app.collector.current.llm_model_size = owner.sample.llm_model_size;
        app.limits_open = true;
        let screen = render_app(&app, 166, 42);
        if let Some(path) = std::env::var_os("MLXTOP_RENDER_OVERLAY") {
            std::fs::write(path, &screen).unwrap();
        }
        for text in [
            "1. Requests waited for a first token · 17m 54s across requests",
            "2. Weights are read from disk while it answers · ≈50s of answering lost in 3m 33s",
            "3. Memory ran short",
            "4. Answers share the model",
        ] {
            assert!(screen.contains(text), "missing {text:?}\n{screen}");
        }
        // The Overview under it names the first.
        app.limits_open = false;
        let screen = render_app(&app, 166, 42);
        if let Some(path) = std::env::var_os("MLXTOP_RENDER_OUT") {
            std::fs::write(path, &screen).unwrap();
        }
        assert!(
            screen.contains(
                "This session: requests waited for a first token, a median 44s · b for all"
            ),
            "{screen}"
        );
    }

    #[test]
    fn b_opens_the_ranked_list_and_any_other_key_closes_it() {
        let mut app = idle_app();
        app.collector.request_history = owners_requests();
        app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        assert!(app.limits_open);
        let screen = render_app(&app, 166, 42);
        for text in [
            "what limits this server",
            "1. Requests waited for a first token · 6m 42s across requests",
            "Requests waited for the model for 70% of their time",
            "→ Try fewer simultaneous requests and compare first-token times.",
            "2. Weights are read from disk while it answers · ≈50s of answering lost in 3m 33s",
            "measured from 213 answering seconds",
            "Esc close",
        ] {
            assert!(screen.contains(text), "missing {text:?}\n{screen}");
        }
        assert!(!screen.contains("Home/End jump"));
        // The first finding is above the second.
        assert!(screen.find("1. Requests wait").unwrap() < screen.find("2. Weights").unwrap());
        // There is no scroll offset to accumulate when all the text fits.
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.limits_scroll, 0);
        render_app(&app, 72, 24);
        // The arrows scroll, and do not close it.
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert!(app.limits_open && app.limits_scroll == 1);
        app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.limits_scroll, 0);
        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(!app.limits_open && !app.quit);
        // With nothing measured it says so.
        let mut fresh = idle_app();
        fresh.collector.run = Default::default();
        fresh.limits_open = true;
        let screen = render_app(&fresh, 166, 42);
        assert!(screen.contains("No limits measured yet."), "{screen}");
        // A slowdown the Journal holds is said before any finding is ranked
        // (2026-12-06: `b` said nothing limited the server beside a 65% drop).
        fresh
            .collector
            .run
            .lost
            .insert("prefill beside generation", 9.4);
        let screen = render_app(&fresh, 166, 42);
        assert!(!screen.contains("No limits measured yet."), "{screen}");
        assert!(
            screen.contains("Slowdowns cost 9s of work so far, most of it to prefill beside"),
            "{screen}"
        );
        // The help names the key.
        fresh.limits_open = false;
        fresh.help = true;
        assert!(render_app(&fresh, 120, 40).contains("b  what limits this server"));
    }

    #[test]
    fn narrow_limits_keep_costs_and_scroll_back_from_the_end() {
        let mut app = idle_app();
        app.collector.request_history = owners_requests();
        app.limits_open = true;
        let screen = render_app(&app, 72, 24);
        assert!(screen.contains("6m 42s across requests"), "{screen}");
        assert!(screen.contains("70% of request time"), "{screen}");
        assert!(screen.contains("Home/End jump"), "{screen}");
        assert!(screen.contains("┃"), "{screen}");
        for _ in 0..10 {
            app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        }
        let end = render_app(&app, 72, 24);
        assert!(end.contains("≈50s of answering lost in 3m 33s"), "{end}");
        app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_ne!(render_app(&app, 72, 24), end);
        app.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(render_app(&app, 72, 24), end);
        app.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        assert_eq!(render_app(&app, 72, 24), screen);
    }

    #[test]
    fn the_session_summary_and_the_report_carry_the_same_list() {
        let app = idle_app();
        let lines = app.summary_lines();
        assert_eq!(lines[1], "What limits this server (b for the full list):");
        assert_eq!(
            lines[2],
            "  1. Weights are read from disk while it answers · ≈50s of answering lost in 3m 33s"
        );
        let mut report = Vec::new();
        crate::report::write_limits(&mut report, &crate::limits::of(&app.collector)).unwrap();
        let report = String::from_utf8(report).unwrap();
        assert!(
            report.starts_with("\nWHAT LIMITS THIS SERVER\n  1. Weights are read from disk"),
            "{report}"
        );
        // An empty list writes nothing.
        let mut nothing = Vec::new();
        crate::report::write_limits(&mut nothing, &[]).unwrap();
        assert!(nothing.is_empty());
    }

    #[test]
    fn the_stream_carries_the_findings_and_one_pass_has_none() {
        let app = idle_app();
        let sample = app.collector.current.clone();
        // A collector whose session measured what the app's has.
        let mut collector = crate::export::tests::watching(Default::default());
        collector.run = owners_answers();
        collector.request_history = owners_requests();
        collector.current = sample.clone();
        let streamed =
            serde_json::to_value(crate::export::run_snapshot(&collector, &sample, 1)).unwrap();
        let limits = streamed["limits"].as_array().unwrap();
        assert_eq!(limits.len(), 2);
        assert_eq!(limits[0]["id"], "first_token_wait");
        assert_eq!(limits[0]["source"], "estimate");
        assert_eq!(limits[0]["lost_s"], 402.4);
        assert_eq!(limits[0]["informational"], false);
        assert_eq!(limits[1]["id"], "weights_from_disk");
        assert_eq!(
            limits[1]["step"],
            crate::limits::of(&collector)[1].step.as_str()
        );
        // `--once --json` watches no session.
        let once = serde_json::to_value(crate::export::snapshot(
            &sample,
            crate::host::Platform::MacOs,
            1,
        ))
        .unwrap();
        assert!(once["limits"].is_null());
    }

    #[test]
    fn unallocated_run_lost_slowdowns_graduate_into_ranked_limits() {
        let mut run = Run::default();
        run.lost.insert(CorrelationCause::Stall.label(), 18.0);
        run.lost.insert(CorrelationCause::DiskIo.label(), 6.0);
        // Sharing (`prefill beside generation`) is excluded from slowdown fault limits.
        run.lost
            .insert(CorrelationCause::ConcurrentPrefill.label(), 20.0);
        let limits = limits_of(&run, &quiet(10), &History::default());
        let limit = find(&limits, "slowdowns");
        assert_eq!(limit.lost_s, Some(24.0));
        assert_eq!(limit.title, "Throughput slowed (generation stalled)");
        assert!(
            limit.what.contains("generation stalled 18s")
                && limit.what.contains("runtime disk I/O 6s"),
            "{}",
            limit.what
        );
        // Memory causes are not double-counted once `memory_pressure` claims them.
        run.lost.insert(CorrelationCause::Compression.label(), 15.0);
        observe(
            &mut run,
            (0..=15).map(|s| reading(s, "YELLOW", 27 * GIB, 0)),
        );
        let limits = limits_of(&run, &quiet(16), &History::default());
        assert_eq!(find(&limits, "memory_pressure").lost_s, Some(15.0));
        assert_eq!(find(&limits, "slowdowns").lost_s, Some(24.0));
    }

    #[test]
    fn discrete_gpu_vram_growth_is_tracked_in_memory_pressure_episodes() {
        let mut run = Run::default();
        let discrete = |second: u64, pressure: &str, vram: u64| {
            let mut s = quiet(second);
            s.pressure = pressure.into();
            s.gpu_in_use = None;
            s.gpus = vec![crate::gpu::Device {
                index: 0,
                uuid: "gpu-0".into(),
                vendor: crate::gpu::Vendor::Nvidia,
                name: "RTX 4090".into(),
                utilization: Some(90),
                used: Some(vram),
                total: Some(24 * GIB),
                temperature: Some(65),
                throttle_reasons: None,
                unified: false,
                limits: crate::gpu::Limits::default(),
            }];
            s
        };
        observe(&mut run, (0..=10).map(|s| discrete(s, "GREEN", 16 * GIB)));
        observe(&mut run, (11..=25).map(|s| discrete(s, "YELLOW", 20 * GIB)));
        let limits = limits_of(&run, &quiet(26), &History::default());
        let limit = find(&limits, "memory_pressure");
        assert!(
            limit.what.contains("GPU memory grew 4.0 GiB to 20.0 GiB"),
            "{}",
            limit.what
        );
    }

    #[test]
    fn sample_observed_at_uses_wall_ts_when_llm_observed_at_is_absent() {
        let mut run = Run::default();
        let history = History::default();
        for second in 0..=15_u64 {
            let mut s = quiet(second);
            s.llm_observed_at = None;
            s.ts = Some((1_000 + second) * 1_000);
            s.pressure = "YELLOW".into();
            run.limits.observe(&s, &history);
        }
        let limits = limits_of(&run, &quiet(20), &history);
        let limit = find(&limits, "memory_pressure");
        assert!(limit.what.contains("15s"), "{}", limit.what);
    }

    #[test]
    fn discrete_gpu_thermal_throttle_and_held_clock_appear_in_heat_limits() {
        let mut run = Run::default();
        let make_gpu = |second: u64, util: u8, reasons: Option<u64>, mhz: u32| {
            let mut s = quiet(second);
            s.gpus = vec![crate::gpu::Device {
                index: 0,
                uuid: "gpu-0".into(),
                vendor: crate::gpu::Vendor::Nvidia,
                name: "RTX 4090".into(),
                utilization: Some(util),
                used: Some(18 * GIB),
                total: Some(24 * GIB),
                temperature: Some(85),
                throttle_reasons: reasons,
                unified: false,
                limits: crate::gpu::Limits {
                    clock_mhz: Some(mhz),
                    clock_max_mhz: Some(2_520),
                    ..Default::default()
                },
            }];
            s
        };
        observe(&mut run, [make_gpu(0, 95, Some(0), 2_520)]);
        // 15s busy with thermal throttle (0x40) and clock held at 1,200/2,520 MHz.
        observe(
            &mut run,
            (1..=15).map(|s| make_gpu(s, 95, Some(0x40), 1_200)),
        );
        // Idle card with thermal bit must not count.
        observe(&mut run, (16..=30).map(|s| make_gpu(s, 5, Some(0x40), 800)));
        let limits = limits_of(&run, &quiet(31), &History::default());
        let limit = find(&limits, "heat");
        assert!(
            limit
                .what
                .contains("A GPU slowed its clocks for heat for 15s.")
                && limit.what.contains("1200 of 2520 MHz"),
            "{}",
            limit.what
        );
        assert_eq!(limit.headline, "a GPU slowed its clocks for heat for 15s");
        assert_eq!(limit.step, "Improve GPU cooling and airflow.");
    }

    #[test]
    fn memory_limits_track_heavy_compression_and_swap_under_green_pressure() {
        let mut run = Run::default();
        observe(&mut run, [quiet(0)]);
        observe(
            &mut run,
            (1..=15).map(|s| {
                let mut sample = quiet(s);
                sample.rate_ready = true;
                sample.pressure = "GREEN".into();
                sample.swap_out = sample.chart_thresholds.swap_warn_rate * 2;
                sample
            }),
        );
        let limits = limits_of(&run, &quiet(16), &History::default());
        let limit = find(&limits, "memory_pressure");
        assert!(
            limit
                .what
                .starts_with("Memory swapped or compressed heavily for 15s"),
            "{}",
            limit.what
        );
        assert_eq!(limit.headline, "memory compression/swapping for 15s");
    }

    #[test]
    fn weights_from_disk_compares_within_matching_context_bands() {
        let with_context = |second: u64, speed: f64, weights: u64, prompt: u64| {
            let mut s = answering(second, speed, weights);
            s.llm_requests = vec![RequestUsage {
                provider: "oMLX".into(),
                model: "m".into(),
                id: "r1".into(),
                prompt,
                output: Some(100),
                ..RequestUsage::default()
            }];
            s
        };
        // Case 1: 4k context fits in RAM at 150 tok/s; 128k context runs at
        // 80 tok/s with disk reads vs 82 tok/s without (only 2.4% slower).
        // Uncontrolled median comparison would falsely claim ~47% disk penalty.
        let mut run = Run::default();
        observe(&mut run, [quiet(0)]);
        observe(&mut run, (1..=30).map(|s| with_context(s, 150.0, 0, 4_000)));
        observe(
            &mut run,
            (31..=50).map(|s| with_context(s, 80.0, 36 * MIB, 128_000)),
        );
        observe(
            &mut run,
            (51..=65).map(|s| with_context(s, 82.0, 0, 128_000)),
        );
        assert!(
            limits_of(&run, &quiet(66), &History::default()).is_empty(),
            "matched 128k comparison is only 2.4% slower, not a disk limit"
        );

        // Case 2: Disjoint contexts (4k always in-memory, 128k always from-disk):
        // reports uncosted disk-weight share without fabricating a cross-context penalty.
        let mut disjoint = Run::default();
        observe(&mut disjoint, [quiet(0)]);
        observe(
            &mut disjoint,
            (1..=25).map(|s| with_context(s, 150.0, 0, 4_000)),
        );
        observe(
            &mut disjoint,
            (26..=55).map(|s| with_context(s, 80.0, 36 * MIB, 128_000)),
        );
        let limits = limits_of(&disjoint, &quiet(56), &History::default());
        let limit = find(&limits, "weights_from_disk");
        assert_eq!(limit.lost_s, None);
        assert!(
            limit
                .what
                .contains("too few comparable seconds went without it to compare speeds"),
            "{}",
            limit.what
        );
    }
}
