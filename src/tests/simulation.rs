// SPDX-License-Identifier: MIT
use super::*;
#[test]
fn demo() {
    for n in ["0", "17", "two"] {
        assert!(parse(&mut vec!["--simulate-nvidia".into(), n.into()]).is_err())
    }
    let mut a = vec!["--simulate-nvidia".into(), "4".into(), "--once".into()];
    assert_eq!(parse(&mut a).unwrap(), Some(4));
    assert_eq!(a, ["--once"]);
    let s = sample(4, 12);
    assert_eq!(s.gpus.len(), 4);
    assert!(s.has_discrete_gpus());
    assert_ne!(s.gpus[0].utilization, s.gpus[1].utilization);
    assert_eq!(
        crate::advisor::HardwareBudget::from_sample(&s).budget_bytes,
        192 << 30
    );
    assert_eq!(sample(1, 43).llm_active_requests, Some(0));
}
