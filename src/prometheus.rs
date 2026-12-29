// SPDX-License-Identifier: MIT
//! Single-pass Prometheus text exposition parser with counter deltas and
//! linear-interpolated histogram quantiles.
use std::collections::BTreeMap;

#[derive(Default, Clone, Debug)]
pub(crate) struct Metrics {
    // Canonical label maps retain every series, including engine/rank identity.
    pub(crate) values: BTreeMap<String, BTreeMap<BTreeMap<String, String>, f64>>,
}

/// Unescape a Prometheus label value (excluding surrounding quotes).
/// Plain labels with no backslash skip JSON decoding altogether.
fn unescape_label(quoted: &str) -> Option<String> {
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    if !inner.contains('\\') {
        return Some(inner.to_owned());
    }
    serde_json::from_str::<String>(quoted).ok()
}

impl Metrics {
    pub(crate) fn parse(text: &str) -> Self {
        let mut result = Self::default();
        for line in text.lines().map(str::trim).filter(|s| !s.starts_with('#')) {
            let Some(end) = line.find(['{', ' ', '\t']) else {
                continue;
            };
            let name = &line[..end];
            let mut tail = &line[end..];
            let mut labels = BTreeMap::new();
            let mut valid = true;
            if tail.starts_with('{') {
                let mut closed = false;
                tail = &tail[1..];
                loop {
                    tail = tail.trim_start();
                    if let Some(rest) = tail.strip_prefix('}') {
                        tail = rest;
                        closed = true;
                        break;
                    }
                    let Some((key, rest)) = tail.split_once('=') else {
                        break;
                    };
                    let rest = rest.trim_start();
                    if !rest.starts_with('"') {
                        break;
                    }
                    let mut end = 1;
                    let mut escaped = false;
                    for ch in rest[1..].chars() {
                        end += ch.len_utf8();
                        if ch == '"' && !escaped {
                            break;
                        }
                        escaped = ch == '\\' && !escaped;
                    }
                    let Some(value) = unescape_label(&rest[..end]) else {
                        break;
                    };
                    if labels.insert(key.trim().to_owned(), value).is_some() {
                        valid = false;
                    }
                    tail = rest[end..].trim_start();
                    if let Some(rest) = tail.strip_prefix(',') {
                        tail = rest;
                    } else if !tail.starts_with('}') {
                        break;
                    }
                }
                valid &= closed && tail.starts_with(char::is_whitespace);
            }
            let value = tail
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<f64>().ok());
            // A malformed series invalidates this metric; never return a partial sum.
            let value = value
                .filter(|v| valid && v.is_finite() && *v >= 0.0)
                .unwrap_or(f64::NAN);
            let series = result.values.entry(name.to_owned()).or_default();
            if series.insert(labels.clone(), value).is_some() {
                series.insert(labels, f64::NAN);
            }
        }
        result
    }

    pub(crate) fn sum(&self, name: &str) -> Option<f64> {
        let sum: f64 = self.values.get(name)?.values().sum();
        sum.is_finite().then_some(sum)
    }

    pub(crate) fn has_prefix(&self, prefix: &str) -> bool {
        self.values.keys().any(|name| name.starts_with(prefix))
    }

    pub(crate) fn count(&self, name: &str) -> Option<u64> {
        self.sum(name)
            .filter(|v| v.fract() == 0.0 && *v < u64::MAX as f64)
            .map(|v| v as u64)
    }

    pub(crate) fn max_fraction(&self, name: &str) -> Option<f64> {
        self.values
            .get(name)?
            .values()
            .try_fold(0.0_f64, |max, value| {
                (value.is_finite() && (0.0..=1.0).contains(value)).then_some(max.max(*value))
            })
    }

    pub(crate) fn delta(&self, previous: &Self, name: &str) -> Option<f64> {
        self.delta_by(previous, name, |_| true)
    }

    /// How much the series of `name` that `keep` selects grew since
    /// `previous`: `None` when one of them fell (a restart), the set of
    /// series changed, or none is selected.
    pub(crate) fn delta_by(
        &self,
        previous: &Self,
        name: &str,
        keep: impl Fn(&BTreeMap<String, String>) -> bool,
    ) -> Option<f64> {
        let current: Vec<_> = self
            .values
            .get(name)?
            .iter()
            .filter(|(labels, _)| keep(labels))
            .collect();
        let old: BTreeMap<_, _> = previous
            .values
            .get(name)?
            .iter()
            .filter(|(labels, _)| keep(labels))
            .collect();
        if current.is_empty() || current.len() != old.len() {
            return None;
        }
        current.into_iter().try_fold(0.0, |sum, (key, value)| {
            let delta = value - *old.get(key)?;
            (delta.is_finite() && delta >= 0.0).then_some(sum + delta)
        })
    }

    /// The sum of the series of `name` that `keep` selects; `None` when it
    /// selects none.
    pub(crate) fn sum_by(
        &self,
        name: &str,
        keep: impl Fn(&BTreeMap<String, String>) -> bool,
    ) -> Option<f64> {
        let selected: Vec<f64> = self
            .values
            .get(name)?
            .iter()
            .filter(|(labels, _)| keep(labels))
            .map(|(_, value)| *value)
            .collect();
        let sum: f64 = selected.iter().sum();
        (!selected.is_empty() && sum.is_finite()).then_some(sum)
    }

    /// The mean of what a histogram observed since `previous`: the growth of
    /// its `_sum` over the growth of its `_count`. `None` when it observed
    /// nothing or was reset.
    pub(crate) fn mean_since(&self, previous: &Self, histogram: &str) -> Option<f64> {
        let count = self.delta(previous, &format!("{histogram}_count"))?;
        let sum = self.delta(previous, &format!("{histogram}_sum"))?;
        (count >= 1.0)
            .then_some(sum / count)
            .filter(|mean| mean.is_finite())
    }

    /// The one value every series of `name` reports: a constant each rank
    /// of the server repeats.
    pub(crate) fn constant(&self, name: &str) -> Option<f64> {
        let mut values = self.values.get(name)?.values();
        let first = *values.next()?;
        (first.is_finite() && values.all(|value| *value == first)).then_some(first)
    }

    /// Sum cumulative histogram buckets by numeric `le` bound, excluding `+Inf`
    /// from the finite list while returning it separately as the total count.
    fn histogram_buckets(&self, base_name: &str) -> Option<(Vec<(f64, f64)>, f64)> {
        let name = format!("{base_name}_bucket");
        let series = self.values.get(&name)?;
        let mut by_le: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
        let mut total = 0.0_f64;
        let mut saw_inf = false;
        for (labels, value) in series {
            if !value.is_finite() || *value < 0.0 {
                return None;
            }
            let le_raw = labels.get("le")?;
            if le_raw == "+Inf" || le_raw.eq_ignore_ascii_case("inf") {
                total += *value;
                saw_inf = true;
                continue;
            }
            let le = le_raw.parse::<f64>().ok()?;
            if !le.is_finite() || le < 0.0 {
                return None;
            }
            // Canonicalize -0.0 to 0.0 for map keying.
            let key = if le == 0.0 { 0.0_f64 } else { le }.to_bits();
            let entry = by_le.entry(key).or_insert((le, 0.0));
            entry.1 += *value;
        }
        if !saw_inf || by_le.is_empty() {
            return None;
        }
        let mut buckets: Vec<(f64, f64)> = by_le.into_values().collect();
        buckets.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some((buckets, total))
    }

    /// Only compare a poll mean with *cumulative* quantiles. Never silently
    /// switch the tails to a one-request window or invent a finite p99.
    pub(crate) fn serving_histogram(
        &self,
        previous: Option<&Self>,
        name: &str,
    ) -> Option<crate::domain::ServingHistogram> {
        let interval_mean = previous.and_then(|old| self.mean_since(old, name));
        let Some((buckets, total)) = self.histogram_buckets(name) else {
            // A summary with a count and sum but no finite bucket still
            // supports a mean. A missing distribution is not a zero tail.
            let observations = self.count(&format!("{name}_count")).filter(|n| *n > 0)?;
            return Some(crate::domain::ServingHistogram {
                metric: name.into(),
                observations,
                percentiles: [None; 3],
                upper_bound: None,
                interval_mean: Some(interval_mean?),
            });
        };
        let &(upper_bound, within) = buckets.last()?;
        if !total.is_finite()
            || total < 1.0
            || within > total
            || buckets.windows(2).any(|pair| pair[0].1 > pair[1].1)
        {
            return None;
        }
        let percentiles = [0.5, 0.95, 0.99].map(|q| {
            if q * total > within {
                None
            } else {
                quantile_from_buckets(&buckets, total, q)
            }
        });
        Some(crate::domain::ServingHistogram {
            metric: name.into(),
            observations: total as u64,
            percentiles,
            upper_bound: Some(upper_bound),
            interval_mean,
        })
    }

    /// Estimate `(p50, Some(p95))` from Prometheus `*_bucket{le="..."}` series.
    ///
    /// Prefers the delta since `previous` when counters grew by at least
    /// `min_observations`; otherwise falls back to cumulative counts when
    /// `total >= min_observations` (e.g., on first scrape or right after reset).
    pub(crate) fn histogram_percentiles(
        &self,
        previous: Option<&Self>,
        base_name: &str,
        min_observations: f64,
    ) -> Option<(f64, Option<f64>)> {
        let (curr, curr_total) = self.histogram_buckets(base_name)?;
        let (buckets, total) = if let Some((prev, prev_total)) =
            previous.and_then(|p| p.histogram_buckets(base_name))
        {
            if let Some((delta, delta_total)) = delta_buckets(&curr, curr_total, &prev, prev_total)
            {
                if delta_total >= min_observations {
                    (delta, delta_total)
                } else {
                    (curr, curr_total)
                }
            } else {
                (curr, curr_total)
            }
        } else {
            (curr, curr_total)
        };
        if total < min_observations {
            return None;
        }
        let p50 = quantile_from_buckets(&buckets, total, 0.50)?;
        let p95 = quantile_from_buckets(&buckets, total, 0.95);
        Some((p50, p95))
    }
}

fn delta_buckets(
    curr: &[(f64, f64)],
    curr_total: f64,
    prev: &[(f64, f64)],
    prev_total: f64,
) -> Option<(Vec<(f64, f64)>, f64)> {
    if curr.len() != prev.len() || curr_total < prev_total {
        return None;
    }
    let mut out = Vec::with_capacity(curr.len());
    for (&(le_c, val_c), &(le_p, val_p)) in curr.iter().zip(prev.iter()) {
        if le_c != le_p || val_c < val_p {
            return None;
        }
        out.push((le_c, val_c - val_p));
    }
    Some((out, curr_total - prev_total))
}

/// Prometheus `histogram_quantile` linear interpolation across cumulative buckets.
fn quantile_from_buckets(buckets: &[(f64, f64)], total: f64, q: f64) -> Option<f64> {
    if buckets.is_empty() || !total.is_finite() || total <= 0.0 || !(0.0..=1.0).contains(&q) {
        return None;
    }
    let rank = q * total;
    let mut prev_le = 0.0_f64;
    let mut prev_count = 0.0_f64;
    for &(le, count) in buckets {
        if count + f64::EPSILON < prev_count {
            return None;
        }
        if count >= rank {
            let span = count - prev_count;
            if span <= 0.0 {
                return Some(le);
            }
            let frac = ((rank - prev_count) / span).clamp(0.0, 1.0);
            return Some(prev_le + (le - prev_le) * frac);
        }
        prev_le = le;
        prev_count = count;
    }
    // Observations exceeded the highest finite bucket bound.
    buckets.last().map(|&(le, _)| le)
}

#[cfg(test)]
#[path = "tests/prometheus.rs"]
mod tests;
