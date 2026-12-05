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
