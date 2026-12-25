// SPDX-License-Identifier: MIT
//! Slowdown episode state machine (with multi-cause preservation) and Page's
//! one-sided CUSUM gradual-drift detector extracted from `analysis.rs`.
use super::{CorrelationObservation, Work};
use crate::domain::CorrelationCause;
use std::collections::VecDeque;
use std::time::SystemTime;

/// A slowdown from its first slow sample. The speed it fell from is fixed
/// here, and nothing is learned while it lasts: a slowdown that is still
/// going on must not become the usual speed by going on.
pub(super) struct Episode {
    pub(super) reference: f64,
    pub(super) began: Option<SystemTime>,
    pub(super) samples: u32,
    pub(super) low: f64,
    /// Its latest slow speeds: their middle is the speed it is reported at.
    pub(super) lows: VecDeque<(f64, Work)>,
    /// Samples back at the usual speed, in a row.
    pub(super) back: Vec<CorrelationObservation>,
    /// Reasons already journaled for this slowdown.
    pub(super) reported: Vec<CorrelationCause>,
    /// Told as part of an earlier slowdown: its end is not journaled either.
    pub(super) silent: bool,
    /// Its samples since something else was last unusual.
    pub(super) quiet: Vec<CorrelationObservation>,
    /// Primary and secondary attributed causes seen in this episode, ranked
    /// best-first. When the primary cause clears while speed remains low, any
    /// still-present secondary takes over cleanly before falling back to
    /// `"<primary> earlier"`.
    pub(super) causes: Vec<(CorrelationCause, String)>,
    /// Told as below earlier runs' usual. Once it ends, earlier
    /// runs are not judged against again until the next one.
    pub(super) earlier: bool,
}

impl Episode {
    pub(super) fn primary_reason(&self) -> Option<&(CorrelationCause, String)> {
        self.causes.first()
    }

    /// Preserve the current ranked causes (primary + up to 3 secondaries).
    pub(super) fn record_causes(
        &mut self,
        active: impl Iterator<Item = (CorrelationCause, String)>,
    ) {
        let mut next: Vec<(CorrelationCause, String)> = Vec::new();
        for (cause, text) in active {
            if !next.iter().any(|(seen, _)| *seen == cause) {
                next.push((cause, text));
                if next.len() >= 4 {
                    break;
                }
            }
        }
        if !next.is_empty() {
            self.causes = next;
        }
    }
}

/// One-sided Page's CUSUM detector on standardized log-speed residuals.
///
/// Sudden drops (>= 20%) trip `Usual::below` directly in 3 samples. Gradual
/// drift (e.g., 10–18% thermal soak or slow KV leak over dozens of seconds)
/// falls below `SLOW_SHARE` and would otherwise be absorbed into `Speeds`.
/// Accumulating standardized negative log-residuals catches sustained drift
/// without tripping on ordinary per-token noise.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CusumDrift {
    pub(crate) stat: f64,
}

impl CusumDrift {
    /// Reference slack (`k`) in standard deviations: ignores small random dips.
    const ALLOWANCE_K: f64 = 0.5;
    /// Decision threshold (`h`) in standard deviations before declaring drift.
    const THRESHOLD_H: f64 = 8.0;
    /// Upper cap so prolonged drift cannot keep `stat` inflated indefinitely.
    const MAX_STAT: f64 = Self::THRESHOLD_H * 2.0;
    /// Minimum relative slowdown (8%) required before a drift reading counts.
    const MIN_DRIFT_SHARE: f64 = 0.08;

    /// Update CUSUM with one live speed sample against `(expected, spread)`.
    /// Returns `true` when sustained downward drift has crossed the threshold.
    pub(crate) fn observe(&mut self, observed: f64, expected: f64, spread: f64) -> bool {
        if !observed.is_finite() || !expected.is_finite() || observed <= 0.0 || expected <= 0.0 {
            return false;
        }
        // Floor relative dispersion at 5% so ultra-steady baselines don't trip
        // on 1–2% rounding jitter.
        let sigma = (spread / expected).clamp(0.05, 0.50);
        let z = (observed / expected).ln() / sigma;
        self.stat = (self.stat + (-z - Self::ALLOWANCE_K)).clamp(0.0, Self::MAX_STAT);
        self.stat >= Self::THRESHOLD_H && observed <= expected * (1.0 - Self::MIN_DRIFT_SHARE)
    }

    /// Whether CUSUM has accumulated meaningful negative drift on a sample
    /// already >= `MIN_DRIFT_SHARE` below expected, so the sample should be
    /// held back from learning into the baseline until drift resolves or fires.
    pub(crate) fn is_drifting(&self, observed: f64, expected: f64) -> bool {
        self.stat >= Self::THRESHOLD_H / 2.0
            && observed.is_finite()
            && expected.is_finite()
            && expected > 0.0
            && observed <= expected * (1.0 - Self::MIN_DRIFT_SHARE)
    }

    pub(crate) fn reset(&mut self) {
        self.stat = 0.0;
    }
}
