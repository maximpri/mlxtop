// SPDX-License-Identifier: MIT
use super::*;

fn at(second: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(second)
}

#[test]
fn letters_run_a_to_z_then_two_letters() {
    assert_eq!(letter(0), "A");
    assert_eq!(letter(25), "Z");
    assert_eq!(letter(26), "AA");
    assert_eq!(letter(27), "AB");
    assert_eq!(letter(26 + 26), "BA");
}

#[test]
fn two_interleaved_conversations_and_a_side_call_stay_apart() {
    // The owner's server on 2026-12-04 from 20:16, from oMLX's own log: two
    // agent sessions under way since 20:00 (the larger started first), and
    // a small side call among their requests.
    let mut tracker = Tracker::default();
    let large = tracker.join(62_500, at(0));
    let small = tracker.join(8_400, at(1));
    let prompts = [
        9_092, 9_960, 14_550, 63_947, 16_340, 22_446, 626, 64_673, 28_696, 67_172, 34_573, 40_684,
        45_657,
    ];
    let joined: Vec<u64> = prompts
        .iter()
        .enumerate()
        .map(|(index, prompt)| tracker.join(*prompt, at(10 + index as u64 * 5)))
        .collect();
    for index in [0, 1, 2, 4, 5, 8, 10, 11, 12] {
        assert_eq!(joined[index], small, "request {index}");
    }
    for index in [3, 7, 9] {
        assert_eq!(joined[index], large, "request {index}");
    }
    assert_eq!(tracker.lane(Some(large)), Lane::Own("A".into()));
    assert_eq!(tracker.lane(Some(small)), Lane::Own("B".into()));
    // The side call is its own session, drawn in `other`.
    assert!(joined[6] != large && joined[6] != small);
    assert_eq!(tracker.lane(Some(joined[6])), Lane::Other);
    let a = tracker.get(large).unwrap();
    assert_eq!((a.requests, a.last_prompt), (4, 67_172));
    let b = tracker.get(small).unwrap();
    assert_eq!((b.requests, b.last_prompt), (10, 45_657));
}

#[test]
fn a_session_idle_ten_minutes_is_over() {
    let mut tracker = Tracker::default();
    let first = tracker.join(10_000, at(0));
    tracker.touch(first, at(60));
    // Nine minutes after its last activity it continues.
    assert_eq!(tracker.join(11_000, at(60 + 9 * 60)), first);
    // Ten minutes after, the same growth starts a new session.
    let later = tracker.join(12_000, at(60 + 9 * 60 + 10 * 60));
    assert_ne!(later, first);
    assert_eq!(tracker.lane(Some(later)), Lane::Own("B".into()));
}

#[test]
fn a_shrinking_context_starts_a_new_session() {
    let mut tracker = Tracker::default();
    let first = tracker.join(40_000, at(0));
    // A client that compacted its context reads as a new conversation.
    let compacted = tracker.join(8_000, at(10));
    assert_ne!(compacted, first);
    // Growth continues whichever chain it extends: the largest that fits.
    assert_eq!(tracker.join(9_000, at(20)), compacted);
    assert_eq!(tracker.join(41_000, at(30)), first);
}

#[test]
fn a_conversation_grows_by_at_most_twice_its_prompt_and_sixteen_thousand_tokens() {
    // A turn adds an answer and a tool result: within the bound.
    assert!(continues(53_228, 54_564));
    assert!(continues(53_228, 53_228));
    // The largest step in two days of the owner's log that was a real turn.
    assert!(continues(68_584, 112_537));
    // A conversation that opened small takes its first tool result.
    assert!(continues(586, 9_092));
    assert!(continues(24, 3_927));
    // The bound itself: twice the prompt plus 16,000.
    assert!(continues(10_000, 36_000));
    assert!(!continues(10_000, 36_001));
    // Never a smaller prompt.
    assert!(!continues(53_228, 53_227));
    // The four requests the bound changed in those two days: each a new
    // conversation the unbounded rule filed under an old one.
    for (last, prompt) in [
        (815, 39_814),
        (1_139, 20_197),
        (1_385, 44_853),
        (53_228, 261_889),
    ] {
        assert!(!continues(last, prompt), "{last} → {prompt}");
    }
    assert!(!continues(u64::MAX, 1));
    assert!(continues(u64::MAX - 1, u64::MAX));
}

#[test]
fn a_one_off_at_full_context_does_not_take_over_the_largest_session() {
    // The owner's server on 2026-12-05, from oMLX's own log: an agent
    // session at 53.2k, two small sessions, then one test prompt at the
    // model's whole context, after which the agent went on.
    let mut tracker = Tracker::default();
    let agent = tracker.join(51_088, at(0));
    assert_eq!(tracker.join(52_981, at(20)), agent);
    let small = tracker.join(11_254, at(30));
    let other = tracker.join(11_113, at(40));
    assert!(agent != small && small != other);
    assert_eq!(tracker.join(53_228, at(50)), agent);
    // Five times the agent's context is no turn of its conversation.
    let test = tracker.join(261_889, at(60));
    assert!(![agent, small, other].contains(&test));
    assert_eq!(tracker.lane(Some(test)), Lane::Own("D".into()));
    // So the agent's next requests still join it (unbounded, the test
    // prompt became its last one, and these were filed under `small`).
    assert_eq!(tracker.join(54_564, at(260)), agent);
    assert_eq!(tracker.join(55_145, at(280)), agent);
    assert_eq!(tracker.lane(Some(agent)), Lane::Own("A".into()));
    let agent = tracker.get(agent).unwrap();
    assert_eq!((agent.requests, agent.last_prompt), (5, 55_145));
    let test = tracker.get(test).unwrap();
    assert_eq!((test.requests, test.last_prompt), (1, 261_889));
    // The small sessions kept theirs.
    assert_eq!(tracker.get(small).unwrap().last_prompt, 11_254);
    assert_eq!(tracker.get(other).unwrap().last_prompt, 11_113);
}

#[test]
fn a_large_request_after_side_calls_is_a_conversation_of_its_own() {
    // A chain of small calls (titles, probes) has a letter after its second
    // request; a 39.8k prompt is not its third.
    let mut tracker = Tracker::default();
    let calls = tracker.join(768, at(0));
    assert_eq!(tracker.join(815, at(5)), calls);
    assert_eq!(tracker.lane(Some(calls)), Lane::Own("A".into()));
    let conversation = tracker.join(39_814, at(10));
    assert_ne!(conversation, calls);
    assert_eq!(tracker.lane(Some(conversation)), Lane::Own("B".into()));
    // Within the allowance, a small chain's next request still joins it.
    assert_eq!(tracker.join(3_927, at(15)), calls);
}

#[test]
fn a_small_side_call_gets_a_lane_with_its_second_request() {
    let mut tracker = Tracker::default();
    let small = tracker.join(626, at(0));
    assert_eq!(tracker.lane(Some(small)), Lane::Other);
    assert_eq!(tracker.lane(None), Lane::Other);
    // A large first request has a lane at once, and takes the first letter
    // free: the side call never used one.
    let big = tracker.join(30_000, at(1));
    assert_eq!(tracker.lane(Some(big)), Lane::Own("A".into()));
    assert_eq!(tracker.join(700, at(2)), small);
    assert_eq!(tracker.lane(Some(small)), Lane::Own("B".into()));
}

fn timing(queued: f64, prefill: f64, decode: f64) -> crate::request_history::Timing {
    crate::request_history::Timing {
        queued,
        prefill,
        decode,
        ..Default::default()
    }
}

#[test]
fn a_stretch_lays_its_parts_back_from_its_end_waiting_then_prompt_then_answer() {
    // 60 s waiting, 120 s prompt, 180 s answer, ending at 1,000 s: on a
    // 60-column, ten-minute timeline each column is ten seconds.
    let stretch = Stretch::ending(Some(1), "r", at(1_000), timing(60.0, 120.0, 180.0), false);
    assert_eq!(stretch.start, at(640));
    assert_eq!(stretch.end(), at(1_000));
    let columns = timeline(&[&stretch], at(1_000), 60);
    // 400 s to 640 s: nothing; then 6 columns waiting, 12 prompt, 18 answer.
    assert!(columns[..24].iter().all(Option::is_none), "{columns:?}");
    assert!(
        columns[24..30].iter().all(|c| *c == Some(Doing::Waiting)),
        "{columns:?}"
    );
    assert!(
        columns[30..42].iter().all(|c| *c == Some(Doing::Prompt)),
        "{columns:?}"
    );
    assert!(
        columns[42..].iter().all(|c| *c == Some(Doing::Answer)),
        "{columns:?}"
    );
}

#[test]
fn a_request_too_short_for_a_column_still_shows_in_the_one_it_ended_in() {
    // Half a second of answer, ending 300 s before now: the column it ran
    // in, 290–300 s into the window, is 29 of 60.
    let stretch = Stretch::ending(Some(1), "r", at(700), timing(0.0, 0.1, 0.5), false);
    let columns = timeline(&[&stretch], at(1_000), 60);
    assert_eq!(
        columns.iter().filter(|c| c.is_some()).count(),
        1,
        "{columns:?}"
    );
    assert_eq!(columns[29], Some(Doing::Answer));
    // One that ended before the window shows nowhere.
    let old = Stretch::ending(Some(1), "r", at(300), timing(0.0, 0.0, 5.0), false);
    assert!(timeline(&[&old], at(1_000), 60).iter().all(Option::is_none));
}

#[test]
fn a_running_request_ends_now_on_the_timeline() {
    let mut history = crate::request_history::History::default();
    let usage = crate::domain::RequestUsage {
        provider: "oMLX".into(),
        model: "m".into(),
        id: "live".into(),
        prompt: 9_000,
        output: Some(10),
        observed_at: Some(at(990)),
        ..crate::domain::RequestUsage::default()
    };
    history.observe(std::slice::from_ref(&usage));
    let stretches = history.stretches(at(1_000), |request| request.id == "live");
    assert_eq!(stretches.len(), 1);
    assert!(stretches[0].running);
    assert_eq!(stretches[0].end(), at(1_000));
    // Not running, it ends when it was last seen; past the window, it is gone.
    let ended = history.stretches(at(1_000), |_| false);
    assert_eq!(ended[0].end(), at(990));
    assert!(history.stretches(at(2_000), |_| false).is_empty());
}

#[test]
fn each_letter_keeps_one_colour_none_of_them_a_grade() {
    use crate::theme::{BLUE, CYAN, GREEN, RED, UNUSUAL, YELLOW};
    // By letter order, round the palette: the same letter, the same colour.
    assert_eq!(color("A"), COLORS[0]);
    assert_eq!(color("B"), COLORS[1]);
    assert_eq!(color("E"), COLORS[0]);
    assert_eq!(color("AA"), color(&letter(26)));
    assert_eq!(color(&letter(26)), COLORS[26 % COLORS.len()]);
    assert_ne!(color("A"), color("B"));
    for colour in COLORS {
        assert!(![GREEN, YELLOW, RED, UNUSUAL, CYAN, BLUE].contains(&colour));
    }
}

#[test]
fn letters_name_requests_only_once_there_are_two_sessions() {
    let mut tracker = Tracker::default();
    let a = tracker.join(40_000, at(0));
    assert!(!tracker.several());
    assert_eq!(tracker.named(Some(a)), None);
    let b = tracker.join(8_000, at(1));
    assert!(tracker.several());
    assert_eq!(tracker.named(Some(a)), Some("A"));
    assert_eq!(tracker.named(Some(b)), Some("B"));
    // A side call has no letter of its own.
    let side = tracker.join(600, at(2));
    assert_eq!(tracker.named(Some(side)), None);
}

#[test]
fn the_median_is_the_middle_value() {
    assert_eq!(median(&[]), None);
    assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
}
