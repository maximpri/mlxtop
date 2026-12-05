// SPDX-License-Identifier: MIT
use super::*;
use std::time::Duration;

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000 + seconds)
}

#[test]
fn a_state_that_goes_back_within_half_a_minute_is_a_flip_flop() {
    let mut turns = Turns::default();
    let out = turns.turn(HOST, "LLM READY", "COMPRESSION ACTIVE", at(0));
    assert_eq!(out, Turned::default(), "a first change is news");
    turns.told(HOST, at(0));
    // Back a second later: it undid the change, and names its row.
    let back = turns.turn(HOST, "COMPRESSION ACTIVE", "LLM READY", at(1));
    assert_eq!(
        back,
        Turned {
            reversal: true,
            undone: Some(at(0)),
        }
    );
    // And out again: still the same flip-flopping.
    let again = turns.turn(HOST, "LLM READY", "COMPRESSION ACTIVE", at(3));
    assert!(again.reversal);
    assert_eq!(again.undone, None, "the return had no row of its own");
}

#[test]
fn a_state_that_holds_is_not_a_flip_flop() {
    let mut turns = Turns::default();
    turns.turn(PAGING, PAGING_OFF, PAGING_ON, at(0));
    // It cleared after more than half a minute: both are news.
    let cleared = turns.turn(PAGING, PAGING_ON, PAGING_OFF, at(31));
    assert!(!cleared.reversal);
    // Exactly half a minute still counts as flip-flopping.
    let mut edge = Turns::default();
    edge.turn(PAGING, PAGING_OFF, PAGING_ON, at(0));
    assert!(edge.turn(PAGING, PAGING_ON, PAGING_OFF, at(30)).reversal);
}

#[test]
fn getting_worse_is_not_going_back() {
    let mut turns = Turns::default();
    turns.turn(HOST, "LLM READY", "THERMAL LIMIT", at(0));
    // Another state, not the one it left: an escalation, told.
    let worse = turns.turn(HOST, "THERMAL LIMIT", "MEMORY STRESS", at(5));
    assert!(!worse.reversal);
    // Back to the thermal limit: that undid the escalation alone.
    turns.told(HOST, at(5));
    let back = turns.turn(HOST, "MEMORY STRESS", "THERMAL LIMIT", at(9));
    assert_eq!(
        back,
        Turned {
            reversal: true,
            undone: Some(at(5)),
        }
    );
}

#[test]
fn any_healthy_host_state_is_a_return_to_a_healthy_host() {
    // While requests run the host moves between ready and GPU busy; a
    // short spell of compression that ends in either has gone back.
    let mut turns = Turns::default();
    turns.turn(HOST, "LLM READY", "GPU BUSY", at(0));
    let out = turns.turn(HOST, "GPU BUSY", "COMPRESSION ACTIVE", at(2));
    assert!(!out.reversal);
    let back = turns.turn(HOST, "COMPRESSION ACTIVE", "LLM READY", at(4));
    assert!(back.reversal);
    // Among healthy states only the very state it left is a return: busy
    // and ready again is a flip-flop, ready then idle is the model leaving.
    let mut healthy = Turns::default();
    healthy.turn(HOST, "LLM READY", "GPU BUSY", at(0));
    assert!(healthy.turn(HOST, "GPU BUSY", "LLM READY", at(2)).reversal);
    let mut leaving = Turns::default();
    leaving.turn(HOST, "GPU BUSY", "LLM READY", at(0));
    assert!(!leaving.turn(HOST, "LLM READY", "IDLE", at(2)).reversal);
    // Other tracks compare their states exactly.
    let mut status = Turns::default();
    status.turn(STATUS, "idle", "untracked", at(0));
    assert!(!status.turn(STATUS, "untracked", "error", at(1)).reversal);
}

#[test]
fn a_state_the_flip_flopping_ends_in_is_told_once_it_has_held() {
    let mut turns = Turns::default();
    turns.turn(HOST, "LLM READY", "COMPRESSION ACTIVE", at(0));
    turns.turn(HOST, "COMPRESSION ACTIVE", "LLM READY", at(2));
    turns.turn(HOST, "LLM READY", "COMPRESSION ACTIVE", at(4));
    turns.told(HOST, at(4));
    // Not yet: it could still go back.
    assert!(turns.held(at(20)).is_empty());
    // Held longer than half a minute, away from where it began: told.
    assert_eq!(
        turns.held(at(35)),
        [Stuck {
            track: HOST,
            state: "COMPRESSION ACTIVE".into(),
            row: Some(at(4)),
        }]
    );
    // Once.
    assert!(turns.held(at(40)).is_empty());

    // Flip-flopping that ends where it began leaves nothing to tell.
    let mut calm = Turns::default();
    calm.turn(PAGING, PAGING_OFF, PAGING_ON, at(0));
    calm.turn(PAGING, PAGING_ON, PAGING_OFF, at(3));
    assert!(calm.held(at(60)).is_empty());
    // Nor does a change that simply held: its row showed from the start.
    let mut plain = Turns::default();
    plain.turn(PAGING, PAGING_OFF, PAGING_ON, at(0));
    assert!(plain.held(at(60)).is_empty());
}

#[test]
fn rows_are_matched_to_their_track_and_state() {
    assert_eq!(
        track_of("LLM", "status idle → untracked · oMLX"),
        Some(STATUS)
    );
    assert_eq!(track_of("LLM", "detected oMLX · m"), None);
    assert_eq!(track_of("GPU", "GPU load eased · 40% busy"), Some(GPU));
    assert_eq!(track_of("GPU BUSY", "GPU 100% busy"), Some(HOST));
    assert_eq!(
        track_of("COMPRESSION ACTIVE", "compression 80.0 MiB/s"),
        Some(HOST)
    );
    assert_eq!(
        track_of("PAGING", "cleared · no current paging traffic"),
        Some(PAGING)
    );
    assert_eq!(track_of("DONE", "status"), None);
    assert_eq!(track_of("SLOWDOWN", "gen ↓40%"), None);

    assert!(tells(HOST, "COMPRESSION ACTIVE", "", "COMPRESSION ACTIVE"));
    assert!(tells(HOST, "LLM READY", "", "GPU BUSY"));
    assert!(!tells(HOST, "LLM READY", "", "COMPRESSION ACTIVE"));
    assert!(tells(
        PAGING,
        "PAGING",
        "cleared · no current paging traffic",
        PAGING_OFF
    ));
    assert!(tells(
        PAGING,
        "PAGING",
        "light · in 4.0 KiB/s · out 0 B/s",
        PAGING_ON
    ));
    assert!(!tells(
        PAGING,
        "PAGING",
        "light · in 4.0 KiB/s · out 0 B/s",
        PAGING_OFF
    ));
    assert!(tells(STATUS, "LLM", "status idle → error · oMLX", "error"));
    assert!(!tells(STATUS, "LLM", "status idle → error · oMLX", "idle"));
    assert!(tells(
        GPU,
        "GPU",
        "GPU load saturated · 97% busy",
        "saturated"
    ));
    assert!(tells(GPU, "GPU", "GPU load eased · 40% busy", "calm"));
    assert!(!tells(GPU, "GPU", "GPU load eased · 80% busy", "saturated"));
}
