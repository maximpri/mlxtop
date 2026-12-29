// SPDX-License-Identifier: MIT
use super::Metrics;

#[test]
fn parses_plain_and_escaped_labels_and_rejects_malformed_series() {
    let text = r#"
# HELP demo_total Demo counter
demo_total{model="qwen3",env="local"} 12
demo_total{model="qwen\"3",env="remote"} 8
bad_dup{a="1",a="2"} 3
bad_unclosed{a="1" 4
"#;
    let m = Metrics::parse(text);
    assert_eq!(m.sum("demo_total"), Some(20.0));
    assert_eq!(m.count("demo_total"), Some(20));
    assert_eq!(m.sum("bad_dup"), None);
    assert_eq!(m.sum("bad_unclosed"), None);
}

#[test]
fn histogram_percentiles_interpolate_cumulative_and_delta_buckets() {
    let first = Metrics::parse(
        r#"
req_ttft_seconds_bucket{le="0.1"} 5
req_ttft_seconds_bucket{le="0.5"} 10
req_ttft_seconds_bucket{le="1.0"} 10
req_ttft_seconds_bucket{le="+Inf"} 10
"#,
    );
    let (p50, p95) = first
        .histogram_percentiles(None, "req_ttft_seconds", 1.0)
        .unwrap();
    assert!((p50 - 0.1).abs() < 1e-6, "p50={p50}");
    assert!((p95.unwrap() - 0.46).abs() < 1e-6, "p95={p95:?}");

    // Second scrape adds 10 slower observations (all between 0.5 and 1.0 s).
    let second = Metrics::parse(
        r#"
req_ttft_seconds_bucket{le="0.1"} 5
req_ttft_seconds_bucket{le="0.5"} 10
req_ttft_seconds_bucket{le="1.0"} 20
req_ttft_seconds_bucket{le="+Inf"} 20
"#,
    );
    let (dp50, dp95) = second
        .histogram_percentiles(Some(&first), "req_ttft_seconds", 5.0)
        .unwrap();
    assert!((dp50 - 0.75).abs() < 1e-6, "dp50={dp50}");
    assert!((dp95.unwrap() - 0.975).abs() < 1e-6, "dp95={dp95:?}");

    // Below min_observations returns None.
    assert_eq!(
        first.histogram_percentiles(None, "req_ttft_seconds", 50.0),
        None
    );

    // Counter reset falls back to cumulative safely.
    let reset = Metrics::parse(
        r#"
req_ttft_seconds_bucket{le="0.1"} 2
req_ttft_seconds_bucket{le="0.5"} 4
req_ttft_seconds_bucket{le="+Inf"} 4
"#,
    );
    let (rp50, _) = reset
        .histogram_percentiles(Some(&second), "req_ttft_seconds", 1.0)
        .unwrap();
    assert!((rp50 - 0.1).abs() < 1e-6);
}

#[test]
fn histogram_percentiles_sum_across_multiple_label_series() {
    let m = Metrics::parse(
        r#"
h_bucket{engine="0",le="0.2"} 2
h_bucket{engine="0",le="1.0"} 5
h_bucket{engine="0",le="+Inf"} 5
h_bucket{engine="1",le="0.2"} 3
h_bucket{engine="1",le="1.0"} 5
h_bucket{engine="1",le="+Inf"} 5
"#,
    );
    let (p50, p95) = m.histogram_percentiles(None, "h", 1.0).unwrap();
    assert!((p50 - 0.2).abs() < 1e-6, "p50={p50}");
    assert!((p95.unwrap() - 0.92).abs() < 1e-6, "p95={p95:?}");
}

#[test]
fn serving_histograms_keep_cumulative_tails_and_separate_poll_means() {
    let snapshot = |small, large, total, sum| {
        Metrics::parse(&format!(
        "s_bucket{{le=\"0.5\"}} {small}\ns_bucket{{le=\"2\"}} {large}\ns_bucket{{le=\"+Inf\"}} {total}\ns_count {total}\ns_sum {sum}"
    ))
    };
    let before = snapshot(50, 95, 99, 75);
    let after = snapshot(50, 95, 100, 84);
    let h = after.serving_histogram(Some(&before), "s").unwrap();
    assert_eq!(h.observations, 100);
    assert_eq!(h.percentiles, [Some(0.5), Some(2.0), None]);
    assert_eq!(h.upper_bound, Some(2.0));
    assert_eq!(h.interval_mean, Some(9.0));
    for prev in [None, Some(&after)] {
        assert!(before
            .serving_histogram(prev, "s")
            .unwrap()
            .interval_mean
            .is_none());
    }
    for malformed in [
        snapshot(1, 0, 2, 1),
        snapshot(1, 3, 2, 1),
        snapshot(0, 0, 0, 0),
    ] {
        assert!(malformed.serving_histogram(None, "s").is_none());
    }
}
