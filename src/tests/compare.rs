// SPDX-License-Identifier: MIT
use super::*;
#[test]
fn rank_only_reliable_trials() {
    assert_eq!(plan("16384x4/Q4_0").unwrap(), "16384x4/q4_0");
    assert_eq!(plan("16384x0/K"), None);
    let mut rows = Vec::new();
    for i in 0..4 {
        for (ms, p) in [(200, "a"), (120, "b")] {
            rows.push(ResultRow {
                key: 4,
                session: i,
                suite: 0,
                plan: p.into(),
                bucket: None,
                ms,
                ok: true,
            });
        }
    }
    assert_eq!(evaluate(&rows, 4, None).winner.as_deref(), Some("b"));
    rows[1].ok = false;
    assert!(evaluate(&rows, 4, None).winner.is_none());
    for r in &mut rows {
        r.ok = true;
        r.bucket = Some(10);
    }
    assert!(evaluate(&rows, 4, Some(512)).winner.is_none());
    assert_eq!(evaluate(&rows, 4, Some(1300)).winner.as_deref(), Some("b"));
}

#[test]
fn recording_shapes_bound_parallel_load() {
    let work = shapes(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/tests/fixtures/splash_five_sessions_2026-12-07.rec"
    ))
    .unwrap();
    assert_eq!(work.len(), 4);
    assert!(work
        .iter()
        .all(|batch| batch.len() <= 4 && batch.iter().all(|n| *n <= 8192)));
    assert_eq!(work.last().unwrap().len(), 4);
}
