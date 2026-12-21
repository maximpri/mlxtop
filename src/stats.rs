// SPDX-License-Identifier: MIT
//! Shared linear-time statistical helpers (median, MAD, linear-interpolated
//! percentile) replacing duplicated sort-based helpers across analytics modules.

/// Return the median of `values` using `select_nth_unstable_by` (O(N) average).
/// For even lengths returns the mean of the two middle values.
/// Filters out non-finite values; returns `None` when none remain.
pub(crate) fn median(values: impl IntoIterator<Item = f64>) -> Option<f64> {
    let mut finite: Vec<f64> = values.into_iter().filter(|v| v.is_finite()).collect();
    median_in_place(&mut finite)
}

/// In-place median on a slice known to contain only finite values.
pub(crate) fn median_in_place(values: &mut [f64]) -> Option<f64> {
    let len = values.len();
    if len == 0 {
        return None;
    }
    let mid = len / 2;
    let (_, &mut upper, _) = values.select_nth_unstable_by(mid, f64::total_cmp);
    if len.is_multiple_of(2) {
        let lower = values[..mid]
            .iter()
            .copied()
            .reduce(f64::max)
            .unwrap_or(upper);
        Some((lower + upper) / 2.0)
    } else {
        Some(upper)
    }
}

/// Linear-interpolated `q` quantile (0.0..=1.0) of finite `values`.
pub(crate) fn percentile(values: impl IntoIterator<Item = f64>, q: f64) -> Option<f64> {
    let mut finite: Vec<f64> = values.into_iter().filter(|v| v.is_finite()).collect();
    let last = finite.len().checked_sub(1)?;
    finite.sort_by(f64::total_cmp);
    let at = last as f64 * q.clamp(0.0, 1.0);
    let (low, high) = (at.floor() as usize, at.ceil() as usize);
    Some(finite[low] + (finite[high] - finite[low]) * (at - low as f64))
}

/// Median and scaled median absolute deviation (`1.4826 * MAD`) in a single
/// scratch buffer, avoiding the double allocation + double full sort of the
/// previous `Usual::range` path.
pub(crate) fn median_and_scaled_mad(values: impl IntoIterator<Item = f64>) -> Option<(f64, f64)> {
    let mut buf: Vec<f64> = values.into_iter().filter(|v| v.is_finite()).collect();
    let level = median_in_place(&mut buf)?;
    for value in &mut buf {
        *value = (*value - level).abs();
    }
    let mad = median_in_place(&mut buf).unwrap_or(0.0);
    Some((level, mad * 1.4826))
}

#[cfg(test)]
#[path = "tests/stats.rs"]
mod tests;
