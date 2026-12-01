# Chart specification

This is the shared contract for **all charts**, including compact, expanded,
macOS and Linux layouts. New charts and redesigns must follow it. See
[UX design rules](UX_DESIGN.md) for the surrounding interface.

## Panels and consolidation

Overview uses flat sibling panels with **one border per chart**, never a
bordered group around already bordered charts. Size panels by their importance
to monitoring local inference and memory pressure, rather than giving every
metric an equal rectangle. The runtime card is a dense full-width strip, not a
tall card.

| Row | Space allocation |
| --- | --- |
| Context | Runtime and hardware on one line, then the assessment and its evidence or next check. Discrete GPU devices keep their own table. |
| Requests | Prompt progress and history occupy two thirds. The remaining third shows queue counts and observed request timings. The queue history opens in that space when a request waits or the panel has focus. |
| Throughput | Generation, prefill and GPU each occupy one third. |
| Resources | Memory and prompt cache each occupy half the width and at most five rows including borders. Enter expands either into its detailed view. |
| Host activity | Swap, file I/O and macOS compression each have a rate and one line interpreting it. Enter opens history. |
| Recent events | Journal uses the remaining rows on larger terminals. Measured first-token latency can share this row. |

An empty state explains the absence of samples without fabricated bars or axes.
Request arrival, idle transitions, pressure and queue spikes must not rearrange
panels. Use the existing critical banner and semantic colors to emphasize pressure.
In Overview the banner replaces the assessment rows, keeping the runtime card's
model, state and data age visible during the incident.
NVIDIA identity and per-device readings retain a selectable table budget.

| Panel | Contents |
| --- | --- |
| runtime card | Provider, engine and model; status badge (spinner while working, prefill %); source age once 3 s old; on the bottom edge device, GPU cores, the chip's peak memory bandwidth (muted, first to drop), GPU memory meter (orange from 90%, red from 97%), runtime memory and CPU; thermal only when not normal |
| generation / prefill | Separate tok/s bar histories with independent axes; no outer throughput box |
| prompt load | One labeled bar per observed request, cache split when reported, queued requests hatched; prefill progress for a live request still prefilling; generated tokens under the sizes when the panel keeps four bar rows |
| memory | OS pressure, available RAM or room to the tighter shared GPU limit, and RAM used. The third line shows dedicated VRAM, a context estimate, or an app reading. |
| compression | Current churn and whether it has reached the warning rate. Expanded view includes the ratio and traffic history. |
| GPU | Utilization history, current load and load state. |
| paging / I/O | Current traffic, swap use and the relevance of file reads to memory pressure. |
| prompt cache | Share of prompt tokens reused, tokens reused while watching and current disk activity, where known. Expanded view shows tier details and history. |
| queue | Current active and waiting counts with up to four recent request timings. Show queue history when waiting is nonzero or Queue is focused. The expanded chart can show a roster above the history. |

Cache and Queue must remain separate, independently selectable panels; never
merge them under a shared card. Consolidate cache readings only with Cache.
Do not add summary cards repeating these charts. Reserve space for recent Journal events; show explicitly measured first-token
latency alongside them when width permits. There is no
dedicated Diagnostics card. The borderless assessment shares the static report’s
diagnosis, with full evidence in the `d` overlay; existing alarms remain visible.

On short terminals, show percentage capacity bars and exact readings rather
than misleading one-row traces with 0/100 axes, with a sparkline of recent
samples in a spare row. Rate panels too short for axes draw a sparkline. Queue
retains both counts and its request marks even when history cannot fit. Enter
expands a selected compact panel into history.
Swap's capacity bar stays visible independently of paging-rate availability.
Cache never substitutes an aggregate gauge for its interval history. When
interval data is absent, show an empty state and retain the since-start and prefix hit text. A visible history window containing only
gaps must explain the missing samples, even if older off-screen data exists.

## Required GPU regression checks

GPU utilization uses the configured warning and critical load thresholds through idle, prefill and generation. On normal-height panels the trace is stepped and its area has a neutral fill. Small panels show the current grade on their meter. The load label describes utilization. Slowdown attribution requires separate evidence from the correlation engine.

Any change to sampling, rendering or themes must preserve the threshold boundaries, missing readings and sustained 99% load. The CI suite exercises the collector with custom thresholds and renders real collected samples through Overview and the expanded chart in every theme. Changes to this behavior require an explicit product decision and corresponding updates to this specification and its regression tests.

## Chart forms

**Choose the form from the data, not the panel.**

| Data | Form | Panels |
| --- | --- | --- |
| A level that persists between samples | Area: a graded line over one neutral fill (`AREA_FILL`); the line carries the grade | GPU busy; memory without composition counters |
| A composition that changes over time | Stacked columns at eighth-cell precision, softened kind colours, free empty at the top, the pressure grade as a `▀` ribbon on the bottom row | memory |
| A bursty per-sample rate or ratio | Bars from zero, one per sample, raw values; a measured zero is a coloured baseline tick, a missing sample an empty column | generation, prefill, compression, paging, cache interval |
| One value per request | Bars with eighth-block tops, ordinal spacing | prompt load, first token |
| A few discrete items | Marks: `●` running, `○` waiting, `+` overflow | compact queue |
| A share of capacity | Meter of horizontal eighth blocks on a dim track | swap, GPU memory, process MEM% |

Full cells are background fills, never `█` glyphs: many terminals draw block
glyphs with a gap between rows, which stripes bars. Fills are solid; do not
use `▓`/`░` textures to tell series apart, except the hatching that marks a
queued request. Saturated colours are for small marks and lines; large areas
use the neutral fill or softened colours, so no panel outshouts the rest.

## Units and automatic ranges

**Only percentage charts use a 0–100 axis. Every numeric chart automatically
fits its visible observations and labels the axis in the measured unit.**

| Measurement | Axis |
| --- | --- |
| Generation and prefill | tok/s; independent ranges with readable rounded ticks and headroom |
| Prompt size | tokens; zero-based automatic ceiling, size label on every visible bar |
| Paging / I/O, compression | B/s, KiB/s or MiB/s; automatic ceiling, never below the warning rate, never a normalized 0–100 score |
| Queue | requests; zero-based automatic ceiling shared by active and waiting |
| First-token latency | measured milliseconds; zero-based automatic ceiling |
| System memory, GPU utilization, cache percentage | 0–100%, explicitly identified as percentages |

Use the visible history after horizontal zoom/scroll to compute numeric ranges.
An old off-screen spike must not flatten the current trace. Generation around
35 tok/s should get an axis near that workload, not a hard-coded 100 tok/s
ceiling. A different provider/model starts a new throughput history. Handle
empty, zero, constant, very small and very large observations without division
by zero, clipping a valid visible peak or inventing observations.

Paging and compression floor their axis at the warning rate and draw it as a
dotted orange reference line with its label, so traffic below the warning rate
stays visibly small and the threshold is always on screen.

Rescaling changes screen coordinates, never recorded values, sample order,
timestamps or captured colors. Numeric display ceilings are not context,
hardware or service limits. Changing horizontal zoom recalculates the numeric
vertical range; zooming does not change the sampling interval.

## Color contract

All charts use the same semantic palette. **Green, orange and red encode
defined value bands or reported memory-pressure states; a series' identity
color must never replace its measured severity.** Match the current reading, trace and related gauge to the same rule.

| Band | Meaning |
| --- | --- |
| Green | Within the metric's normal/favorable band |
| Orange | Elevated load or a measured condition to inspect |
| Red | Highest defined load band or a measured critical condition |
| Muted | Missing/unavailable data; never a healthy zero |

The current configured defaults are:

| Metric | Green | Orange | Red |
| --- | --- | --- | --- |
| PRESSURE label and memory ribbon (or trace) | normal pressure | warning pressure | critical pressure |
| GPU utilization | below 75% | 75% to below 90% (`busy`) | 90% or more (`saturated`) |
| Paging rate (swap, plus file paging while memory is tight) | below 1 MiB/s | 1 MiB/s to below 16 MiB/s | 16 MiB/s or more, or a critical paging finding (swap thrashing, heavy paging, page-in recovery) |
| Compression traffic | below 64 MiB/s, or below 32 MiB/s once active | 64 MiB/s or more; stays orange down to 32 MiB/s | none: no critical threshold is defined |
| Cache reuse (interval and prompt CACHED share) | 50% or more | 20% to below 50% | below 20% |
| GPU wired-limit marker | — | wired memory over the limit, with `wired over GPU limit` in the legend | — |

Generation and prefill speeds have no threshold and no grade: their samples
are green. Yellow marks impact on any time chart and is used for nothing
else: on the generation chart, the samples of a slowdown or stall; on another
chart, the samples whose reading was unusual beside it. A reading that is
unusual while the model keeps its speed keeps its ordinary colour. The generation chart's
reference line is the usual speed, with its value on the axis: a grey dashed
line (`┄`) while the speed is healthy, one solid yellow line (`━`) during a
slowdown. Until a usual speed is known the chart keeps the grey midline every
chart has. While more than one request generated at once in the window, the
chart draws a lane per request instead, all on one scale and each named by
its latest request id's last six characters; a request that starts after
another ended takes its lane. Lanes draw no reference line: the usual speed
is for all requests together. If the lanes would not each get a row, the
summed chart is drawn. The GPU's load word on the bottom edge (`busy`,
`saturated`) takes the load's grade, as its line and reading do. Prompt CACHED shares below 4,096 tokens stay
neutral cyan.

Chart colors agree with the assessment where both grade the same signal:
"Paging active" turns red from the paging chart's critical rate, and compression keeps the finding's
enter/exit hysteresis. GPU saturation is red on the chart while the assessment
still reports no bottleneck unless a slowdown is measured. Journal paging events
use the paging band: traffic below the warning rate is logged as `light`, in
green. The compact paging label uses the finding's words: `Light paging`,
`Watch paging` (from 1 MiB/s), `Paging active` (from 4 MiB/s).

The memory summary leads with headroom. The detailed view shows RAM composition and its history when available, or a resident occupancy trace when composition counters are missing. GPU memory on a dedicated card has its own pool.

On macOS, paging counts file page-ins and page-outs as well as swap, because
a Mac without swap drops file-backed pages (model weights included) and reads
them back from disk. File paging counts against the system (chart grade,
Journal, assessment) only while memory is tight: warning or critical pressure,
or 10% free or less. Otherwise it is drawn green and labeled
`Disk reads · memory not tight`. Under tight memory, page-ins at twice
`swap_critical_rate` are heavy paging. A bar connector never takes a grade
above the samples it joins. Native macOS
pressure is authoritative. Linux derives pressure from unavailable memory
(`100 - MemAvailable%`) using configured 70/85 defaults, with full PSI stalls
of 1%/5% escalating to watch/critical. Occupancy is never a pressure threshold.

Use resolved configuration thresholds, not duplicated constants in renderers.
GPU bands mean utilization/load: `busy` is orange and `saturated` red.
Utilization alone does not establish a bottleneck, so it never sounds an alarm
or becomes a finding without a measured slowdown. GPU Journal events use load terms
such as saturated, eased and idle; they must not call utilization critical or
report recovery from missing readings. Recovery colors follow measured load. Thresholds stay in the original
units when an axis changes. A history sample keeps its captured color when a
new sample arrives, the axis rescales, or the viewport changes.

The swap capacity bar uses cyan and labels used/total plus percentage. Occupied
swap alone does not imply paging traffic or an alarm; keep paging severity
attached to the separate B/s trace. Distinguish unavailable, no allocated swap
and measured zero usage.

Series without a defined health threshold must not invent one from their
display range: a fast token rate, large prompt or large footprint is not by
itself a fault. Use labeled identity/measurement colors for those series:
chart titles use their identity color (cyan; GPU blue). Throughput and cache
use the graded bands above. Queue identifies
active (cyan) and waiting series with stroke swatches, and marks exact equality
with white `═`. The waiting series is orange only while the visible window
contains waiting requests; an empty wait queue stays muted. Overlapping
connectors use muted continuous strokes and proper junctions.
Unequal values rounded to one row use muted `≈`. Prompt bars distinguish reported cached tokens
(green) from live/retained uncached tokens (cyan/blue); size changes stay
numeric. A partial cell that would hold both segments stays unsplit in the
request color, so equal cache ratios never change color with rounding. Defining a new severity band requires recording its metric-specific
meaning and thresholds here, with boundary tests.

Keep numeric readings, units, state labels and legends readable without color.
Colors on chart titles or selected borders identify the chart/focus, not load.
Text uses text colors: a legend's swatch carries the series color, its words
stay in the text color. System memory labels its physical occupancy as
resident, with bytes/total. macOS uses total RAM minus free and speculative pages;
Linux uses MemTotal minus MemFree. Neither includes swapped-out bytes.
Missing counters yield a gap, never 0% or 100%. Resident occupancy does not
establish memory pressure. The PRESSURE label remains authoritative, including critical pressure at low
occupancy and normal pressure at high occupancy. GPU, paging and measured
throughput warnings retain their captured severity colors.

## Navigation

Tab/Shift-Tab always switch views; 1/2/3 open a view directly. Arrows and mouse
clicks select charts in Overview; Up and Down pick the panel in the adjacent
row that overlaps most, then the nearest edge, so a short panel is never
skipped for a taller one below it. Enter enlarges a chart; Esc restores it.
Keep these roles distinct. A one-row header holds the brand, views, a heartbeat
spinner that advances with every sample, the refresh interval and the shared
chart window; a bottom bar holds contextual controls and a persistent
help/quit hint.
Only add complete hint fields that fit. The footer names the focused chart and
its zoom, while expanded views expose detailed window statistics.

## History, labels and review

- Overview time-series panels share the same trailing sample window and zoom.
  Size the window to fit the narrowest plot, then widen the same samples across
  larger plots without dropping spikes or averaging observations. Missing data
  stays disconnected. Relative horizontal positions refer to the same sample.
  Label the common window once, in the top bar, e.g. `window 34s` (sampling
  cadence times sample slots), not in each chart title. This is a rolling span,
  not elapsed runtime; it remains fixed while the chart scrolls.
  Expanded charts use the available width for a longer history. Prompt/latency
  bars remain ordinal, with independent zoom; sampling cadence is unchanged.
- Selected prompt history identifies its provider/model when it differs from
  the runtime card, so retained requests cannot be mistaken for the current model.
- Prompt bars reserve enough width for every size label at every zoom level.
  Use fixed slots sized for the labels, right-aligning the newest request even
  when there is only one. Center each label beneath its bar; adding requests
  must not stretch sparse histories across the plot. Zoom widens the slots and
  reduces the visible request window. Horizontal spacing denotes request order,
  not time.
  `12.0k` means 12,000 tokens, not KB. The selected request retains its exact
  count, cache information and selection marker, plus its observation
  timestamp and age once it is no longer live.
  On narrow panels, prioritize the exact count, state and cache reading in the
  headline; output count and request speed use existing metadata rows. Keep the
  clock and comparisons when they fit; expansion reveals full metadata. The
  clock uses the host's local zone, like Journal, and is labeled UTC only when
  the local offset is unavailable. A live request speed equal to the generation
  headline is not repeated; a differing per-request speed is.
  Never sacrifice a reading or bar label to fit optional fields.
- Only measured live rates enter throughput traces. Session averages and
  retained results use `AVG`/`LAST` labels and never become live samples.
- oMLX prefill progress initializes `speed` to zero before a chunk rate exists;
  treat that placeholder as missing, retaining the separately labeled average.
- Distinguish Cache's interval reading and last interval age from aggregate
  reuse `since start` (and `prefix` hit rate), and both from the selected
  request's `CACHED` share in prompt load. An expanded chart's title labels its statistics `avg` and `peak` over the visible window; provider averages use
  `SERVER AVG` in expanded views; keep Overview focused on LIVE and LAST. Explain trailing gaps with the last sample
  and age, and mark isolated observations with a visible dot. Counter resets,
  stale intervals and inconsistent cache deltas leave gaps, never false zeros.
- Round area lines to the nearest terminal row; bars use eighth-cell tops.
  Short Queue panels without at least three plot rows show exact counts and
  request marks; they must not draw one request on a two-request tick.
- Preserve unknown counters as missing and keep provider/process boundaries
  disconnected. Scale and freshness must remain visible in expanded views.
- Review actual terminal output at 80×24, a medium size and a wide size,
  including live, idle, missing-data, zero, overflow and history-zoom cases.
- Test color boundaries, captured-color retention, real-unit axes, visible
  range scaling and the absence of duplicate panels when changing charts.

## Source semantics

- Apple [vm_stat source](https://github.com/apple-oss-distributions/system_cmds/blob/main/vm_stat/vm_stat.c)
  prints free pages excluding speculative pages, so both must be subtracted
  from total physical RAM to obtain the occupied/resident count.
- Apple's [memory_pressure source](https://github.com/apple-oss-distributions/system_cmds/blob/main/memory_pressure/memory_pressure.c)
  reads memorystatus level. XNU's [AVAILABLE_NON_COMPRESSED_MEMORY](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/vm/vm_page.h)
  includes active and inactive pages. Its inverse is not physical RAM usage.
- An all-zero paging window keeps measured zero samples and gaps, says
  No paging traffic in this window, and suppresses the artificial nonzero
  ceiling and middle tick. Real historical traffic retains its automatic axis.
- Percentage ticks include `%`. LAST SAMPLE identifies a polled observation;
  SERVER AVG identifies provider counters which may predate this monitor.
  Cache `since start` identifies aggregate reuse, distinct from interval samples.

- Prompt output speed belongs to the selected provider/model/request ID. Read
  oMLX generation speed or distributed per-request decode_tps, never prefill
  or aggregate throughput. LIVE marks active measurements; AVG requires a
  completed request with measured speed; LAST retains the last sampled rate
  and its age. Missing/invalid timing never becomes zero or another request's
  rate. A completion without timing must not promote a retained sample to AVG.
  Keep prompt panel allocation unchanged and preserve size labels on its bars.
