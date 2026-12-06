// SPDX-License-Identifier: MIT
//! A request's decode speed, from what the runtime
//! reports at each poll.
//!
//! oMLX reports `tokens_per_second` as tokens over time since generation
//! began. That average hides a stall: with no new tokens it decays slowly
//! instead of reading zero. Tokens produced between two polls over the time
//! between them is the speed the operator sees.
//!
//! A monitor may attach mid-prefill. The first processed count includes any
//! work already done, so only an explicit cache reading establishes reuse.
use crate::domain::RequestUsage;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Default)]
pub(crate) struct DecodeTracker {
    /// Output tokens and when they were read, per generating request.
    decoded: HashMap<String, (u64, Instant)>,
}

impl DecodeTracker {
    /// Replace each generating request's average with its speed since the
    /// last poll. Returns
    /// the summed speed of the generating requests, when every one has one.
    pub(crate) fn apply(&mut self, requests: &mut [RequestUsage], now: Instant) -> Option<f64> {
        let mut decoded = HashMap::new();
        let mut total = Some(0.0);
        let mut generating = 0;
        for request in requests.iter_mut().filter(|r| !r.completed && !r.queued) {
            if request.prefilled.is_some() {
                continue;
            }
            let Some(tokens) = request.output else {
                continue;
            };
            generating += 1;
            if let Some((before, at)) = self.decoded.get(&request.id) {
                let seconds = now.saturating_duration_since(*at).as_secs_f64();
                if seconds >= 0.2 && tokens >= *before {
                    request.output_tps = Some((tokens - before) as f64 / seconds);
                }
            }
            // The first poll of a request keeps the runtime's own figure.
            total = total.zip(request.output_tps).map(|(sum, tps)| sum + tps);
            decoded.insert(request.id.clone(), (tokens, now));
        }
        self.decoded = decoded;
        total.filter(|_| generating > 0)
    }
}

#[cfg(test)]
#[path = "tests/decode_tracker.rs"]
mod tests;
