// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn history_follows_uuid_through_reorder_removal_and_replacement() {
    let mut cards = gpu::parse("0, GPU-A, A, 91, 50, 100, 70\n1, GPU-B, B, 12, 20, 100, 40\n");
    let mut h = History::default();
    h.observe(&cards, 3);
    cards.swap(0, 1);
    cards[0].utilization = Some(0);
    cards[0].temperature = None;
    h.observe(&cards, 3);
    h.observe(&cards[1..], 3);
    assert_eq!(
        h.values(&cards[0], Metric::Load, 3),
        [Some(12), Some(0), None]
    );
    assert_eq!(
        h.values(&cards[0], Metric::Temperature, 3),
        [Some(40), None, None]
    );
    assert_eq!(h.values(&cards[1], Metric::Memory, 3), [Some(50); 3]);
    cards[0].uuid = "GPU-new".into();
    h.observe(&cards, 3);
    assert_eq!(
        h.values(&cards[0], Metric::Load, 4),
        [None, None, None, Some(0)]
    );
    assert_eq!(
        h.values(&cards[1], Metric::Load, 4),
        [None, Some(91), Some(91), Some(91)]
    );
}
