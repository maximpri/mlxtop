// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn a_poll_that_never_returns_is_a_lost_terminal() {
    // A run whose SSH session dropped: one poll, never over.
    let mut watch = PollWatch::default();
    let ticks = (0..STUCK_TICKS + 1)
        .position(|_| watch.tick(true, 7))
        .map(|tick| tick as u32);
    // The first tick only notes the poll; then STUCK_TICKS more.
    assert_eq!(ticks, Some(STUCK_TICKS));
}

#[test]
fn a_live_loop_blocked_writing_or_resumed_is_not_lost() {
    let mut watch = PollWatch::default();
    // Polls come and go every 100 ms: never stuck.
    for polls in 0..1_000 {
        assert!(!watch.tick(polls % 2 == 0, polls));
    }
    // Blocked writing a frame (Ctrl-S), so not in a poll: never stuck.
    for _ in 0..1_000 {
        assert!(!watch.tick(false, 1_000));
    }
    // A poll that ends just short of the limit resets the count.
    for _ in 0..STUCK_TICKS {
        assert!(!watch.tick(true, 1_001));
    }
    assert!(!watch.tick(true, 1_002));
    assert!(!watch.tick(true, 1_002));
}
