# How well does mlxtop detect a slowdown?

**Keep the current median and CUSUM rules. Improve the comparison before
changing the threshold.** A sustained 12% loss was visible in every steady
trial and invisible in every noisy trial. Smoothing helped larger losses
arrive a little earlier. The biggest correctable errors were carrying evidence
between incompatible readings and describing an indirect signal too strongly.

## Reproduce the experiment

Run the following from the repository root.

```sh
cargo test --locked detection_sensitivity -- --nocapture
cargo test --locked detection
cargo run --locked -- replay src/tests/fixtures/splash_five_sessions_2026-12-07.rec
cargo run --locked -- replay src/tests/fixtures/splash_launch_demo_2026-12-07.rec
```

The [test](../src/tests/main_detection.rs) runs the live correlation engine
on 170 synthetic traces. Each lasts 60 polls at 1 Hz. The noisy input repeats
[17 captured rates](../src/tests/main.rs) from one speculative oMLX request
(27.6–65.1 tok/s). The steady input uses `100 + (rate − 45) / 10`. Each
condition rotates that pattern by all 17 offsets. A single writer changes
identity at second 4. At second 34, the test multiplies speed by the stated
factor and adds 96 MiB/s of paging for the duration of the event.

Each cell gives **events detected out of 17 / delay in polls**. Delay is the
upper median among hits, measured from the first affected poll to the first
confirmed warning. A delay of two means that the third affected poll warned.

| Input | Injected loss for 12 polls | Live engine | Fixed MAD | Fixed MAD + CUSUM | Fixed MAD + EWMA |
| --- | ---: | ---: | ---: | ---: | ---: |
| Steady | 12% | 17 / 5 | 0 / — | 17 / 5 | 17 / 4 |
| Steady | 30% | 17 / 2 | 17 / 2 | 17 / 2 | 17 / 2 |
| Steady | 50% | 17 / 2 | 17 / 2 | 17 / 2 | 17 / 2 |
| Noisy | 12% | 0 / — | 0 / — | 0 / — | 0 / — |
| Noisy | 30% | 16 / 8 | 0 / — | 17 / 8 | 17 / 7 |
| Noisy | 50% | 17 / 4 | 0 / — | 17 / 4 | 17 / 3 |

Two extra controls per input, no event and a two-poll 30% blip, produced
no warnings. The live engine had no warning onsets outside an event and
ranked paging first on all 84 detected events. Paging was the only injected
signal, so this last result tests wiring rather than competing explanations.

The three fixed variants use the same 34 pre-event readings, reset their
accumulators at the boundary and require three consecutive low readings.
They isolate the decision rule. The live engine learns continuously and
handles partial intervals, so compare the fixed columns to one another.
The EWMA variant uses the same standardized log loss as CUSUM, weight 0.25,
a nominal steady-state limit of `3 × sqrt(0.25 / 1.75)` and the same 8%
instantaneous loss floor. [NIST describes the EWMA limit](https://www.itl.nist.gov/div898/handbook/pmc/section3/pmc324.htm).
These rules have **not** been calibrated to equal false-alarm rates.

The two saved Splash runs contained 51 and 52 generation readings and 5 and
7 prefill readings, respectively. Neither produced a speed or stall warning.
The five-session run logged a first-token wait at 03:35:22. This is a
latency problem a speed detector alone would miss. The recordings are smoke
tests without ground-truth bottleneck labels. The rotations are dependent
and cannot establish fleet accuracy, recall or a universal speedup.

## Why these rules

1. **Match the work.** [Sarathi-Serve](https://www.usenix.org/conference/osdi24/presentation/agrawal)
   demonstrates how prompt work competes with decoding. [Speculative decoding](https://proceedings.mlr.press/v202/leviathan23a.html)
   can produce several tokens from one verification step. The
   [work model](../src/work_model.rs) separates phases, groups writers
   (1, 2, 3, 4+), matches context within a factor of two or both unknown,
   and normalizes depth and tokens per verification pass when available.
   A dip in draft yield alone can otherwise look like a slower machine.
2. **Detect abrupt drops.** Use up to 300 comparable rates drawn from a
   3,000-sample history. With at least eight values, let m be the median
   and s be 1.4826 times the median absolute deviation (MAD). A sudden loss
   must reach `max(3.5s, 0.20m, 2 tok/s)`. The absolute and fractional floors
   prevent zero spread from making rounding noise actionable. The 3.5
   multiplier is a [robust outlier screen](https://itl.nist.gov/div898/handbook/eda/section3/eda35h.htm).
   It gives no guarantee for correlated samples.
3. **Detect gradual drops.** For eligible positive speeds v below the sudden
   loss threshold, the [one-sided CUSUM](../src/episode.rs) updates
   `C = clamp(C + ln(m/v) / clamp(s/m, 0.05, 0.50) − 0.5, 0, 16)`.
   A reading qualifies at C ≥ 8 with v ≤ 0.92m. Opening a gradual prefill
   warning requires corroboration. [NIST's CUSUM guidance](https://www.itl.nist.gov/div898/handbook/pmc/section3/pmc323.htm)
   motivates accumulating small changes. The numerical settings are local
   design choices. Three qualifying readings open an episode and three
   back at normal speed close it. Stalls have a separate timer.
4. **Rank explanations.** The [16 signals](../src/signals.rs) use physical
   thresholds and recent normal-speed observations. The [engine](../src/analysis.rs)
   retains brief events from the confirmation window. It considers new
   thermal, pressure and paging events first, then a new preemption count,
   then other host and KV clues, shared prefill, contention and GPU idleness.
   A signal already elevated on two recent fast samples loses onset priority
   unless it steps up. Within a tier, timing, normalized excess and stable
   order break ties. Strength is a ranking score. It is neither a probability
   nor a correlation coefficient. Missing evidence can leave the cause unknown.

## Failure cases that changed the implementation

| Controlled case | Earlier result | Current result |
| --- | --- | --- |
| Three 88 tok/s samples after 100, stale reading at second 23, then 88 again | Warned at 27 | Warns at 30 after fresh evidence. The reference survives. |
| Two slow verify-pass polls, then a per-token reading at 60% of its usual | First per-token reading confirmed | Third comparable reading confirms |
| 96 MiB/s paging while fast, then a counted recomputation at half speed | Paging first | Preemption first, paging still visible. A jump to 192 MiB/s still puts paging first. |
| 96% KV occupancy or 62 ms compaction with an unchanged counter | Claimed recomputation | Reports KV pressure |
| Power falls from 40 W to 24 W with high GPU use and no heat reading | Claimed thermal limiting | Reports a power drop and suggests checking clocks, limits and temperature |

## What to evaluate next

- **Tune on held-out runs.** Split by machine, runtime and model. Label
  intervention windows for paging, batch changes, prompt overlap, throttling
  and mixed causes. Include smooth ramps, idle transitions, reporting gaps
  and benign draft changes. Report false episodes per active hour, onset delay
  (median and p95), recovery delay, missed episodes and top-one/top-three cause
  accuracy with unknowns separate. [Tatbul et al.](https://proceedings.neurips.cc/paper/2018/hash/8f468c873a32bb0619eaeb2050ba45d1-Abstract.html)
  explain why event overlap and duplicate detections matter. Compare EWMA
  and CUSUM at equal false-alarm budgets before changing defaults.
- **Separate persistent regime changes from incidents.** Test
  [ADWIN](https://epubs.siam.org/doi/10.1137/1.9781611972771.42) on bounded
  residuals as a challenger to the 30-second unexplained settlement rule.
  [Bayesian online changepoint detection](https://arxiv.org/abs/0710.3742)
  is an offline comparison if enough data exists to fit a run-length prior.
  A shift by itself cannot tell a legitimate model change from a persistent fault.
- **Check alternatives to the leading explanation.** A Pearson matrix over
  raw levels confounds demand, batch size and autocorrelation. Compare
  leading and lagging changes on matched work and use fast intervals as
  negative controls. [PCMCI+](https://arxiv.org/abs/2003.03685) is a useful
  offline reference for lagged dependencies with explicit assumptions.
  Short recordings, unobserved scheduler decisions and shared host loads
  limit causal conclusions. Confirm with a controlled intervention where possible.
