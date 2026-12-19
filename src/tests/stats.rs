// SPDX-License-Identifier: MIT
use super::{median, median_and_scaled_mad, percentile};

#[test]
fn median_handles_odd_even_empty_and_non_finite() {
    assert_eq!(median([]), None);
    assert_eq!(median([f64::NAN, f64::INFINITY]), None);
    assert_eq!(median([3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median([4.0, 1.0, 3.0, 2.0]), Some(2.5));
    assert_eq!(median([10.0, f64::NAN, 2.0, 4.0]), Some(4.0));
}

#[test]
fn percentile_interpolates_linearly() {
    assert_eq!(percentile([], 0.5), None);
    assert_eq!(percentile([10.0, 20.0, 30.0, 40.0], 0.0), Some(10.0));
    assert_eq!(percentile([10.0, 20.0, 30.0, 40.0], 0.5), Some(25.0));
    assert_eq!(percentile([10.0, 20.0, 30.0, 40.0], 0.95), Some(38.5));
    assert_eq!(percentile([10.0, 20.0, 30.0, 40.0], 1.0), Some(40.0));
}

#[test]
fn median_and_mad_match_expected_scale() {
    let (level, spread) = median_and_scaled_mad([10.0, 10.0, 10.0, 11.0, 9.0]).unwrap();
    assert_eq!(level, 10.0);
    assert_eq!(spread, 0.0);
    let (level2, spread2) = median_and_scaled_mad([1.0, 2.0, 3.0, 4.0, 5.0]).unwrap();
    assert_eq!(level2, 3.0);
    assert!((spread2 - 1.4826).abs() < 1e-6);
}
