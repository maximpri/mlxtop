// SPDX-License-Identifier: MIT
use super::*;
use crate::domain::{RequestUsage, TelemetrySource};
use std::time::Duration;

/// What one request looked like at one poll.
#[derive(Clone, Copy)]
enum Seen {
    /// In the runtime's queue.
    Queued,
    /// In the prompt phase with this many of its tokens read.
    Prompt(u64),
    /// Writing its answer, this many tokens so far.
    Answer(u64),
}

fn at(second: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000 + second)
}

fn request(id: &str, prompt: u64, seen: Seen, second: u64) -> RequestUsage {
    RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: id.into(),
        prompt,
        queued: matches!(seen, Seen::Queued),
        prefilled: match seen {
            Seen::Prompt(read) => Some(read),
            _ => None,
        },
        output: match seen {
            Seen::Answer(out) => Some(out),
            _ => None,
        },
        observed_at: Some(at(second)),
        ..RequestUsage::default()
    }
}

/// A live sample at `second` listing `requests`.
fn poll(second: u64, requests: Vec<RequestUsage>) -> Sample {
    Sample {
        llm_provider: "oMLX".into(),
        llm_model: "m".into(),
        llm_source: TelemetrySource::Live,
        llm_status: "prefilling".into(),
        llm_active_requests: Some(requests.len() as u64),
        llm_waiting_requests: Some(0),
        llm_observed_at: Some(at(second)),
        llm_requests: requests,
        ..Sample::default()
    }
}

/// Feeds one request's sightings, a second apart, then a poll without it.
fn watch(history: &mut History, id: &str, prompt: u64, seen: &[Seen]) -> Timing {
    let mut previous: Option<Sample> = None;
    for (second, state) in seen.iter().enumerate() {
        let sample = poll(
            second as u64,
            vec![request(id, prompt, *state, second as u64)],
        );
        history.observe_sample(previous.as_ref(), &sample);
        previous = Some(sample);
    }
    let gone = poll(seen.len() as u64, Vec::new());
    history.observe_sample(previous.as_ref(), &gone);
    history
        .timing(&request(id, prompt, Seen::Answer(0), 0))
        .unwrap()
}

#[test]
fn a_prompt_phase_with_nothing_read_for_five_seconds_is_waiting() {
    // As five sessions on one server look: the count of tokens read sits at
    // zero for a minute, jumps to the whole prompt in one poll, then the
    // answer is written.
    let mut seen = vec![Seen::Prompt(0); 61];
    seen.push(Seen::Prompt(60_000));
    seen.extend((1..=5).map(|second| Seen::Answer(second * 100)));
    let mut history = History::default();
    let timing = watch(&mut history, "a", 61_000, &seen);
    // Sixty seconds between the sightings at zero were waiting; the poll in
    // which the count moved was reading; the rest was the answer.
    assert_eq!(timing.stalled, 60.0);
    assert_eq!(timing.queued, 0.0);
    assert_eq!(timing.prefill, 2.0);
    assert_eq!(timing.decode, 5.0);
    assert_eq!(timing.waited(), 60.0);
    assert_eq!(timing.first_token(), 62.0);
    assert_eq!(timing.total(), 67.0);
    // The Journal's time column says so.
    assert_eq!(
        crate::collector::timing_label(&timing),
        "waited 1m 0s → prompt 2s → answer 5s"
    );
}

#[test]
fn the_wait_is_counted_from_its_start_once_it_has_lasted_five_seconds() {
    let mut history = History::default();
    let mut previous: Option<Sample> = None;
    let mut waited = Vec::new();
    for second in 0..=7u64 {
        let sample = poll(second, vec![request("a", 0, Seen::Prompt(0), second)]);
        history.observe_sample(previous.as_ref(), &sample);
        previous = Some(sample);
        let entry = history.entries.back().unwrap();
        waited.push((entry.timing.stalled, entry.timing.prefill, entry.stalled()));
    }
    // Four seconds in it still counts as reading; at five all five seconds
    // become waiting, and each second after adds to it.
    assert_eq!(waited[4], (0.0, 4.0, false));
    assert_eq!(waited[5], (5.0, 0.0, true));
    assert_eq!(waited[7], (7.0, 0.0, true));
    // A prompt whose size is not known yet waits the same way.
    assert_eq!(history.entries.back().unwrap().usage.prompt, 0);
    assert!(history.entries.back().unwrap().waiting());
}

#[test]
fn a_prompt_that_is_being_read_is_not_waiting() {
    // A long prompt read at 1,000 tokens a second for a minute: its count
    // moves every poll.
    let seen: Vec<Seen> = (0..60).map(|second| Seen::Prompt(second * 1_000)).collect();
    let mut history = History::default();
    let timing = watch(&mut history, "a", 60_000, &seen);
    assert_eq!(timing.stalled, 0.0);
    assert_eq!(timing.prefill, 60.0);
    // A count that pauses for under five seconds is still reading.
    let mut seen = vec![Seen::Prompt(0), Seen::Prompt(2_000)];
    seen.extend([Seen::Prompt(2_000); 4]);
    seen.push(Seen::Prompt(4_000));
    seen.push(Seen::Answer(10));
    let timing = watch(&mut History::default(), "b", 4_000, &seen);
    assert_eq!(timing.stalled, 0.0);
    assert_eq!(timing.prefill, 7.0);
}

#[test]
fn a_prompt_that_stalls_part_way_waits_from_there() {
    // Read to 95%, then nothing for twenty seconds, then the rest.
    let mut seen = vec![Seen::Prompt(0), Seen::Prompt(20_000), Seen::Prompt(41_800)];
    seen.extend([Seen::Prompt(41_800); 20]);
    seen.push(Seen::Prompt(43_900));
    seen.push(Seen::Answer(5));
    let timing = watch(&mut History::default(), "a", 43_900, &seen);
    assert_eq!(timing.stalled, 20.0);
    assert_eq!(timing.prefill, 4.0);
    assert_eq!(timing.decode, 1.0);
}

#[test]
fn a_request_that_ends_while_stalled_was_waiting_to_the_end() {
    let seen = vec![Seen::Prompt(0); 10];
    let timing = watch(&mut History::default(), "a", 9_000, &seen);
    // Nine seconds between sightings and the poll it ended in.
    assert_eq!(timing.stalled, 10.0);
    assert_eq!(timing.prefill, 0.0);
}

#[test]
fn a_lone_prompt_with_a_live_prefill_speed_is_being_read_whatever_its_count_says() {
    // A runtime that moves its counter a chunk at a time: the same count
    // for eight polls while it reports the speed it is reading at.
    let mut history = History::default();
    let mut previous: Option<Sample> = None;
    for second in 0..=8u64 {
        let mut sample = poll(
            second,
            vec![request("a", 30_000, Seen::Prompt(2_048), second)],
        );
        sample.llm_prefill_tps = Some(220.0);
        sample.llm_prefill_tps_live = true;
        history.observe_sample(previous.as_ref(), &sample);
        previous = Some(sample);
    }
    let entry = history.entries.back().unwrap();
    assert!(!entry.stalled());
    assert_eq!((entry.timing.stalled, entry.timing.prefill), (0.0, 8.0));
    // Beside another prompt the live speed may be the other's: the one
    // whose count does not move is waiting.
    let mut history = History::default();
    let mut previous: Option<Sample> = None;
    for second in 0..=8u64 {
        let mut sample = poll(
            second,
            vec![
                request("a", 30_000, Seen::Prompt(2_048), second),
                request("b", 30_000, Seen::Prompt(second * 1_000), second),
            ],
        );
        sample.llm_prefill_tps_live = true;
        history.observe_sample(previous.as_ref(), &sample);
        previous = Some(sample);
    }
    assert!(history.entries[0].stalled());
    assert!(!history.entries[1].stalled());
}

#[test]
fn the_queue_and_a_stalled_prompt_are_both_waiting() {
    let mut seen = vec![Seen::Queued; 3];
    seen.extend([Seen::Prompt(0); 7]);
    seen.push(Seen::Prompt(9_000));
    seen.push(Seen::Answer(4));
    let timing = watch(&mut History::default(), "a", 9_000, &seen);
    assert_eq!((timing.queued, timing.stalled), (3.0, 6.0));
    assert_eq!(timing.waited(), 9.0);
    // The first second in the prompt phase follows the queue; the count
    // then stood still for six, which were waiting too.
    assert_eq!(timing.prefill, 2.0);
}

#[test]
fn waits_before_a_request_are_its_own_sessions_once_it_has_five() {
    let mut history = History::default();
    let add = |history: &mut History, n: u64, prompt: u64, waited: f64| {
        let usage = RequestUsage {
            provider: "oMLX".into(),
            model: "m".into(),
            id: format!("r{n}"),
            prompt,
            output: Some(10),
            observed_at: Some(at(n * 10)),
            ..RequestUsage::default()
        };
        history.observe(std::slice::from_ref(&usage));
        let timing = &mut history.entries.back_mut().unwrap().timing;
        timing.stalled = waited;
        timing.decode = 3.0;
        usage
    };
    // Session A waits about forty seconds a turn; B does not wait.
    let mut last = None;
    for step in 0..6u64 {
        add(&mut history, step * 2, 60_000 + step * 1_000, 40.0);
        last = Some(add(&mut history, step * 2 + 1, 10_000 + step * 1_000, 0.0));
    }
    let b = last.unwrap();
    let waits = history.conversation_waits(&[], &b);
    assert_eq!(waits, vec![0.0; 5]);
}

#[test]
fn reasoning_first_visible_and_finish_reason_persist_across_subsequent_polls() {
    let mut history = History::default();
    let initial = RequestUsage {
        provider: "mlx-lm".into(),
        model: "qwen-think".into(),
        id: "proxy-1-1".into(),
        prompt: 1_000,
        output: Some(40),
        ttft_ms: Some(120),
        first_visible_token_ms: Some(640),
        observed_at: Some(at(1)),
        ..RequestUsage::default()
    };
    history.observe(&[initial]);
    let finished = RequestUsage {
        provider: "mlx-lm".into(),
        model: "qwen-think".into(),
        id: "proxy-1-1".into(),
        prompt: 1_000,
        output: Some(120),
        completed: true,
        reasoning_tokens: Some(90),
        finish_reason: Some("length".into()),
        observed_at: Some(at(3)),
        ..RequestUsage::default()
    };
    history.observe(&[finished]);
    let entry = &history.entries[0].usage;
    assert_eq!(entry.first_visible_token_ms, Some(640));
    assert_eq!(entry.reasoning_tokens, Some(90));
    assert_eq!(entry.finish_reason.as_deref(), Some("length"));
    assert_eq!(entry.ttft_ms, Some(120));
}
