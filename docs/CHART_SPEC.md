# Chart specification

This is the shared contract for **all charts**, including compact, expanded,
macOS, Linux and Windows layouts. New charts and redesigns must follow it. See
[UX design rules](UX_DESIGN.md) for the surrounding interface.

## Shared rendering engine

Use `src/chart_render.rs` and its submodules for every chart, including
compact rows, expanded views, Inspector, replay and simulated data.
Collectors supply available readings, units and device identity. A panel
chooses the metric, labels and available rectangle. It may repeat a lane
for each visible GPU. The rendering engine owns the visual rules.

- `plot` draws time series and discrete counts. Use `Series::Metric` for
  a known metric. Keep its form at every height, even in a single row.
- `timeline` aligns samples, zoom buckets, cursor positions, elapsed time
  and visible-window statistics. A wider panel stretches each bucket.
- `meter` draws capacities, stacked shares, phases and percentile ranges.
- Add a rendering test with identical inputs across layouts for any new
  form. Run `python3 scripts/uat.py --full` to check simulated dashboards.

## Panels and consolidation

Overview uses sibling panels with **thin rounded borders (`╭─╮│╰─╯`)** on a
flat canvas — never nested boxes — and skips borders only on compact panels
(`height <= 4`) where dropping them saves scarce vertical rows. Floating modals
(Diagnostics, Limits, Session summary, Help, and confirmation prompts) use thin
rounded borders over a subtly raised surface. Size panels by their importance
to monitoring local inference and memory pressure, rather than giving every
metric an equal rectangle. The runtime strip is a dense full-width row, not a
tall card.

With the default layout and no detected engine, hide the empty cache,
request and throughput panels and give their space to memory, paging and GPU
charts. Restore all panels when an engine appears and keep them through
subsequent disconnects. Apply this only to the displayed layout.

| Row | Space allocation |
| --- | --- |
| Context | A one-row top bar (views and the heartbeat), a one-row runtime strip, a two-row borderless assessment (one line, plus one for an action, a missing reading or the biggest limit), with live generation speed, active requests and queue state when healthy and space permits |
| Devices | Keep the combined device table directly below the assessment. Include a per-device load trace from 150 usable columns and show changes in allocated VRAM when both polls identify the same card. |
| Grid | The host and throughput rows share three columns. At 96 columns or more the default shares are 54:37:42 (40.6%, 27.8% and 31.6%). Narrower terminals use thirds. Each column keeps at least 20 cells. |
| Host | Place memory, KV cache and disk activity immediately below GPU devices. Swap activity or Windows commit can take the disk slot under pressure. On Apple silicon, account for GPU use within unified RAM. Preserve the stacked disk, paging and compression panels when the available readings or saved splits call for them. |
| Throughput | Generation and prefill share the remaining width. With a device table, show latency in the third column when space and readings permit. Without the table, small screens can show the GPU in that column. |
| Requests | Keep the same height from the first frame, even with no work. From 76 columns, show one combined panel. At a manually selected height of three rows, show the selected request in a bordered strip. Below 76 columns keep separate prompt and queue panels. |
| GPU column | Skip the GPU column when the combined device table is visible. Without the table, at 144 columns and 21 combined chart rows, stack load, power and temperature along the right edge when GPU and a throughput panel are enabled and at least one sensor is available. Use one fifth of the width, clamped to 32–44 columns. The header and Journal retain their full width. |
| Recent events | About 16% of the full chart height, at least four rows including borders by default; omitted on compact terminals |

In the limits panel, a cyan meter shows wait time as a percentage of total
request time. When there are at least two work estimates, amber bars compare each with
the largest estimate.
Label each scale in words. Wrap the cost below its title when space runs out.
Show the scrollbar and scroll shortcuts only when the report extends below
the panel.

Drag a border or use Ctrl/Alt+arrows to adjust the layout. Only visible
borders respond. The `layout` setting saves row heights, grid widths and
independent splits as shares. Stacked pairs include KV cache and runtime
disk, paging and compression, and GPU load and power. Use a short handle on a free border stroke so captions remain readable. Row minima are 6/4/3/3
and each stacked chart keeps at least four rows. The requests divider leaves
at least 28 columns for live requests and 36 for history. Compact terminals
keep their own row heights and allow column resizing.

Use the saved row shares from startup. Activity, history selection and
zoom never move the row boundaries. Reserve the device table first.
At 166×42 one visible GPU leaves 33 rows, with ten for resources, nine
each for throughput and requests, and five for the Journal. At 35 or
more available rows, keep at least eleven rows for the host. Press `L`
to restore defaults. Keep saved shares associated with their original
panels across upgrades.

**Below the dashboard's size** (72 columns; 22 rows, or 24 with the cards'
table) no chart is drawn and nothing is refused: the **digest** is one
column, most important first, as many lines as there are rows, each cut at
whole fields (a session's context before its state, every session's speed in
the speeds line together): the verdict and, where a row is left, its advice;
`gen live 126.5 tok/s · A 48 · C 78 · prefill last 1250.2 tok/s`; a line per
session (`A 93.7k answering 48 tok/s`, `C 43.9k reading prompt 95% · 54s`,
`E 34.2k idle 4s`; `+N more` short of rows, `5 sessions · 1 reading
· 2 answering` with one row); `memory 3.8 GiB for models before swapping ·
pressure normal`; `GPU 87% · 36 W · KV cache 96% · memory not tight`; from 14
rows three-row histories of generation and GPU load (side by side from 60
columns), then the newest Journal rows; on the last row the keys that act
(`q quit · Space pause · charts from 72×22 · ? help`) and, where it fits,
what runs. Under 30×6 the verdict alone. 22 rows is where each compact row
still has its floor (host six, prompt load seven, throughput four), so an
80×24 terminal under a tmux status line keeps its charts.
Compact
terminals retain seven request rows and exact readings when history cannot fit.
The compact assessment and NVIDIA device table consume the Journal preview budget; the full
Journal remains available with `3`. Measured latency may take 30% of a wide
Journal row. It must not replace Journal.

An empty state explains the absence of samples without fabricated bars or axes.
Request arrival, idle transitions, pressure and request spikes must not rearrange
panels. Use the existing critical banner and semantic colors to emphasize pressure.
In Overview the banner replaces the assessment rows, keeping the runtime strip's
model, state and data age visible during the incident.
NVIDIA identity and per-device readings retain a selectable table budget.
On a detected card `g` opens aligned load and memory plots plus optional
power and temperature plots. Put the selected card's readings and largest
compute allocations above the plots when space allows. Track cards by
UUID. Do not merge PID memory across cards or infer missing host readings.

| Panel | Contents |
| --- | --- |
| runtime strip and assessment | The strip: provider, engine and model; state with a dot in its colour (spinner while working; a filled badge only when unreachable); source age once 3 s old; one request's prompt, output and context only while exactly one is in the server; at the right the device, GPU cores, the chip's peak memory bandwidth (muted), CPU or host temperature in the selected unit (1–5 segments with default steps at 45, 60, 75 and 85°C) or OS thermal state and the machine's watts (a normal thermal state first to drop, then the bandwidth). The assessment's first row: icon and verdict, evidence when something is wrong, and at the right the runtime's memory (`LLM`) and CPU (100% per core, five-cell meter against available logical processors, by default amber at 75% and red at 90% of capacity); its second row: the step, a missing reading, or under a healthy verdict the biggest limit (`Biggest limit this session: … · b for all`) |
| generation / prefill | Show `measuring` while a live reader awaits a usable rate. Repeated Splash progress counters before the first timed chunk leave a gap. Preserve explicit zeroes. For concurrent Splash prompts, keep the measured engine rate in the title. Measure each request across its own progress updates and label the estimates. Drop an estimate after five seconds without progress, a missing request, a stale poll or a counter reset. Generation uses cyan bars and prefill uses blue bars, both rising from zero. Each has its own tok/s axis. Between prompt bursts a measured zero leaves the axis clear. While decoding, the title names that phase and the footer gives the last positive prefill rate in view. With nothing in the window while a prompt is in hand, generation says `no answer yet · first token in about 30s` (the prefill's time left; `no answer yet · a prompt is being read` without one; its own idle words while another request answers) and prefill `a 261.9k prompt is being read · the runtime reports no speed for it`; a prompt that waits for the model `is waiting to be read` |
| prompt load | One labeled bar per observed request, cache split when reported, queued requests hatched (▒). During prefill stack cached tokens in green, newly processed tokens in cyan and unread tokens in light shading (░). Preserve these proportions when clipping a large prompt. Show request numbers above columns when room permits. Show each request's generation speed under the sizes when the panel keeps two bar rows and at least half of the finished requests shown have one (a row of mostly blanks gives its row to the bars; a running request counts neither way), generated tokens under that when it keeps four bar rows (three beside the Overview totals). The scale covers the prompts shown up to three times their median, rounded up: a larger prompt is drawn to the top with one `↑` cut out of the middle of its top cells and its own size under it, and the title adds `· ↑ above scale` to the range, so one huge prompt does not flatten the rest; only two, or a quarter of the prompts shown, are cut: more set the scale themselves. Beside the Overview totals or from 96 inside columns the change against the previous request shares the output's (or prefill progress's) row, the output first; narrower, each has its row; the width alone decides. `cached unknown this request` only where the runtime lists running requests with their cached counts, never where a count is known only once a request has ended (settled from the runtime's totals). The rows are named at the plot's left edge (`prompt`, `tok/s`, `out`; a row with nothing in it has no name): a plot with room for five slots keeps a seven-column gutter clear for them (and each speed is the number alone), a narrower one names them only while its bars leave the room (each speed then carries its unit, `24.5/s`). Two or more requests whose prompt size is not known yet are one count at the right (`+3 awaiting size`, `▲` while the selected request is among them), not a slot each; one keeps its slot (`…`) |
| memory | `pressure` in the reading slot; one RAM bar of the GPU's part, wired, app, compressed and cache with used/total; under it the room models have before macOS pages or swaps (free plus file cache: `3.8 GiB for models before swapping`; or the room under the GPU limit where that is less: `2.0 GiB for models · GPU limit`; `over GPU limit by 1.0 GiB` in red past it), where RAM is the cap and a limit is known a muted `GPU limit allows 6.2 GiB` (growth past free and cache costs other apps compression and swap), and how much more context that room holds (`≈95k more tokens of context`, muted, the first row to drop); then that room over time on its own plain scale (`5.0 GiB` at the top, `0` at the bottom), a shaded area with an edge coloured by memory pressure; the parts with their sizes, each with its unit (`GPU 26.1 GiB`), on the bottom edge (two inside rows, or names alone, when narrow). The GPU's share of its limit is the header's |
| compression lane | In the paging panel (macOS): compress plus decompress traffic as bars with a scale covering the warning rate; orange only while compression is heavy (`compression_warn_rate` for 3 s, or 1 GiB in one spike; it stays heavy down to `compression_warn_exit`), never red; blue where pages were read back at the warning rate with no heavy compression: decompression alone is not a shortage; the lane's own green otherwise, blips included |
| GPU load | Show utilization on 0–100% with graded bars and a percentage. When the readings vary, show low, average and peak in the title or on the column’s lower edge as space permits. Device limits and slowdown tags take priority. |
| GPU power | Plot GPU watts on a zero-based axis with a round ceiling at or above the visible peak, at least 5 W. Show the newest reading in the title and the cards’ cap on the bottom edge. Use solid bars in compact, wide and expanded panels. A held Apple clock turns the samples red and adds the clock speed to the edge. |
| GPU temperature | Use graded bars for the hottest GPU. The scale spans 0–100°C (32–212°F) and extends to the next 10°C when needed. Keep the warm and hot limits visible. With compact or expanded panels, show a thermometer above the trace beside power from 36 columns, or across the full width without power. AppleSMC sensor detection or the first observed reading reserves the panel. A dash means a missing sample and `No reading` means an empty window. Power and temperature share a time window, zoom and expansion. |
| swap activity / paging | The swap-only panel shows the current state, recent traffic bars and a muted occupancy footer. The combined panel adds file paging when memory is tight and compression on short macOS layouts. Compression and file paging use recent ten-second peaks. Swap uses the latest poll. OS pressure takes priority. The processes a compressor spike moved, from two `top` readings (before and after it), go on the panel's bottom edge while the spike moves and for 30 s after: `Safari, Notes squeezed for splash`, `splash grew 553.8 MiB, 324.0 MiB of it compressed` (the process that grew is the one squeezed), or `WindowServer read back 140.0 MiB` in blue; nothing when none moved 16 MiB and a fifth of the spike, or with no readings to compare |
| cache | Compact Overview panels (`inner.height <= 6`, not expanded): a horizontal share gauge labelled `avg` showing the unweighted mean of measured interval percentages in the visible window (green cached share against blue computed, or amber/red when follow-up prompts missed their cache) over a time-aligned `hits` strip with one mark per measured poll (`●` green hit, `◐` partial, `●` blue cold open, `●` red follow-up miss; blank when idle) and an optional legend row when height permits. Expanded (`Enter`) or tall (`inner.height >= 7`) panels draw interval hit % as full bars to 100%: hit share in green under computed share in blue, orange or red only where follow-up prompts missed their cache (first prompts of new conversations are not graded). Bottom edge: with an SSD tier, the hits' tiers, the prefill time saved, the SSD's activity and size, the most that fits; else reuse since start and prefix hit. With no sample in the window while a prompt is in hand: `a 261.9k prompt is being read · its cache hit is counted when it ends` (fewer words when narrow: `reading a 261.9k prompt · hit counted when it ends`, `a 261.9k prompt is being read`), never `No prompts read in this window` |
| runtime disk | The title shortens to `disk` on narrow cards. Under the KV cache chart while the runtime reports its disk traffic (or weights read while decoding) anywhere in the history and each chart keeps five rows: a `weights` row first while decoding reads weights from disk (`23% · 124 vs 166 tok/s`), then read and write lanes with their scale; the read rate in the title or the write rate when only writing. Show `Idle` once when both rates are zero. Use the bottom edge for specific disk activity. Without room for both, the KV cache chart draws the weights row and lanes itself |
| unified requests | A three-row card shows the selected request, a relative prompt-size trend or live progress, and first-token timing as space allows. On the open card keep current counts and first-token timing in the heading, the longest wait and concurrency comparison in the footer. Skip unknown totals and use spare rows below the live list for recent totals when they fit. A steady active count with no wait only needs a queue status. Otherwise stack active and queued counts over time from zero, preserving amber for queued work in a mixed cell. Use reported queue counts where available. A stalled prefill can be active and waiting for its first token. Label that wait separately from the runtime queue. |
| sessions (queue) | While the runtime lists its requests, **sessions** with the **queue** under it: the queue strip is the panel's last three rows, its title carrying `N active · M waiting` and one row of bars holding the window's shape, so the queue reading never leaves the screen. Above them, every inferred client session with a request in the last 10 min (`conversations::WINDOW`), one row each, always. Words, in columns: the letter in the session's colour, bold (`A`, … `AA`, never reused); the context now (last prompt), padded to the widest; the state now in few words: `answering 110 tok/s` (cyan; the running request's own speed where reported, else `answering`), `reading prompt 86%` (blue, only while tokens of the prompt are read), `waiting 36s` while queued or in the prompt phase with no token read for 5 s (`request_history::WAITING_AFTER`), white, yellow from 10 s (`LONG_WAIT`), else `idle 38s` since its last request ended (muted; whole minutes, `idle 4m`, from two minutes). No request counts, ids or numbers on a row. A session idle 2 min or more (`QUIET`) is dimmed whole: letter, context and state in the dim colour, its marks with the dim modifier. Then, on the same row from one shared column (the widest words + 2, the timelines keeping 12 columns at least), its timeline on the panel's own 10-minute axis (independent of the shared window and zoom), built from request history (`Stretch`: start = end − waited + prefill + decode, waited being the queue plus the stalled prompt phase, laid first; a running request ends now): each column the phase with most time in it, `·` waiting (yellow), `▂` prompt (blue), `▄` answer (cyan), blank while the client works; every request at least one column. No mark fills its cell (never a background fill), so adjacent rows cannot merge into one block. Row order: sessions with a request in the server, by session id; then requests whose prompt size is not reported yet, which have no session so far (`Lane::Unsized`), on one row `?  4 requests  waiting 2m 1s` (the longest wait; `arriving` while none waits), counted in the title's waiting; then the idle sessions, the most recently active first; then one dim row `one-off calls` (side calls, `Lane::Other`) with their marks, only while the window holds any. A tick row (`-10m … now`, steps of 1/2/5/10 min to fit), dimmed before mlxtop's first sample. Short of rows: `one-off calls` goes first, then the sessions idle longest, with `+N more`. Title: `N sessions · M answering` (`· R reading`, `· W waiting` when any). Bottom edge: `· waiting ▂ prompt ▄ answer`, then `first token: median 10s · worst 37s` (waited + prompt of the window's requests that answered, once three have; `first token median 10s`, then `first token 10s`, where the full wording does not fit beside the key; the last note to drop), then `together 177 · alone 121 tok/s` (medians of the server's live generation tok/s this run with ≥ 2 vs exactly 1 request writing, once each has 20 samples), then `longest wait Xs` (≥ 2 s), as room allows; enlarged, the requests now listed above. The footer names the selected panel `sessions · 10m` (its own axis; the charts' zoom does not apply). Inference (`src/conversations.rs`): a request continues the session active in the last 10 min whose last prompt is the largest one not above its own, provided its prompt is at most twice that prompt plus 16,000 tokens (`conversations::continues`: `GROWTH`, `GROWTH_ALLOWANCE`), else starts one; a one-request session under 2,000 tokens is a side call, continued only by another small request. The bound keeps a one-off request (a test prompt at full context) from taking over a session whose own next request could then not join it. Prompt load's `Δ` compares with the previous request in the same session (`vs previous in B`). Otherwise independent active/waiting request history and counts; request marks when compact |

**Request identity.** Generation and prefill use the same request numbers
as the live list. Overview keeps one full-height plot per phase regardless
of concurrency. Consecutive speed bars touch. On Enter the expanded chart
shows lanes for overlapping requests. A missing rate leaves a gap only for
the request missing that sample. A single known reader uses the runtime’s live prefill rate when available.
With multiple readers or no live rate, use each prompt’s own progress between
polls and exclude newly credited cache hits. When all readers have measurements,
the title sums those same intervals for providers with synchronized polls.
For Splash, never add estimates from independent intervals. With no timed
engine rate, show `measuring` and retain available lane estimates. Discard
the held rate when the set of prefill request IDs changes.
When the runtime provides only a combined rate, keep the aggregate chart
and omit individual time estimates for concurrent prompts.

The unified requests card shows current counts in the header, progress
bars in the live list and the selected prompt's exact counts, remaining
tokens and available timing on the right. During generation the detail
shows elapsed answer time when the live list already shows the output
count and rate. Keep the readings in the detail if the row is hidden.
The queue strip uses a colour
key. The footer omits the recent count when the summary already gives it.

**Sharing is not a fault.** A slowdown whose reason is a new prompt read
beside an answer (`CorrelationInsight::is_sharing`) is titled `Sharing the
model`, neutral (cyan, `●`), evidence `A's answer beside B's prompt · gen
↓62%…` (letters where known), not actionable; it paints no chart samples,
draws no anomaly usual line or `▼` reason, and tags no panel. Every other
reason keeps its warning colour.

The KV cache and sessions panels must remain separate, independently
selectable panels; never merge them under a shared card. Consolidate cache
readings only with the KV cache and runtime disk charts.
Do not add summary cards repeating these charts. Reserve space for recent Journal events; show explicitly measured first-token
latency alongside them when width permits. There is no
dedicated Diagnostics card. The borderless assessment shares the static report’s
diagnosis, with full evidence in the `d` overlay; existing alarms remain visible.

**Recent Journal: flip-flops.** The Journal follows four tracks (the host's
state, paging on or off, the runtime's status, the GPU's load band;
`src/journal_turns.rs`), each change whether or not it gets a row. A track
that goes back to the state it left within 30 s (`collector::FLIP_FLOP`) was
flip-flopping: the excursion's row and the return's leave the Overview's
preview and stay in the full Journal. Any healthy host state (`LLM READY`,
`GPU BUSY`, `IDLE`) is a return to a healthy host; another state than the one
left is an escalation, not a return. A state the flip-flopping ends in, other
than the one it began from, is put back once it has held longer than 30 s,
unless the newest row showing on its track already says it. A row told in
red is never taken out, and an excursion told in red takes its return with
it. The tag column (13 columns in the preview, 16 in the full view) never
cuts a tag: `view_journal::journal_tag` shows `COMPRESSION ACTIVE`,
`MEMORY BOTTLENECK`, `SWAP THRASHING` and `PAGE-IN RECOVERY` as `COMPRESSION`,
`MEMORY FULL`, `SWAP THRASH` and `PAGE-IN`, and a longer tag widens the
preview's column for the rows showing.

On short terminals, show percentage capacity bars and exact readings rather
than misleading one-row traces with 0/100 axes, with a sparkline of recent
samples in a spare row. Rate panels too short for axes draw a sparkline. The
queue chart retains both counts and its request marks even when history
cannot fit. Enter expands a selected compact panel into history. A quiet swap
lane says what swap holds independently of paging-rate availability.
Cache never substitutes an aggregate gauge for its interval history. When
interval data is absent, show an empty state and retain the since-start and prefix hit text. A visible history window containing only
gaps must explain the missing samples, even if older off-screen data exists.

## Chart forms

**Choose the form by metric.**

| Data | Form | Panels |
| --- | --- | --- |
| A level over time | Shaded area with a bright edge in the colour of each reading | memory headroom, VRAM left, occupancy without composition counters |
| A current composition | Horizontal segmented meter with a colour key and amounts | RAM |
| A composition over time | Stacked columns with eighth-cell boundaries | KV cache shares in tall or expanded panels, compact queue counts |
| A token rate | Bars from zero with a shared scale across concurrent requests within each phase. A missing rate leaves a gap. A measured generation zero gets a baseline tick and a prefill pause leaves the axis clear | generation, prefill |
| A bursty per-sample rate or ratio | Bars from zero, one per sample, raw values; a measured zero is a coloured baseline tick except during prefill pauses, which leave the axis clear. Missing samples have no bar | paging lanes, runtime disk lanes and queue samples |
| Latency trend | Bars above the visible minimum, with headroom at the peak. Repeated values form a thin line. Missing samples leave gaps. | Overview TTFT and inter-token latency |
| GPU history | Multi-row plots use solid bars for sensors and a shaded area for VRAM. Load and temperature keep a distinct height for each configured grade and colour the edge by the actual reading. One-row plots and Inspector use solid sparklines from `▁` to `▇`, leaving the top eighth clear between devices. The device table grades every block by its raw utilization using the same thresholds as the live meter. Height smoothing never changes the grade. Gaps reset the quarter-step hysteresis. | GPU load, per-device VRAM, temperature and power |
| One value per request | Bars with eighth-block tops, ordinal spacing | prompt load, first token |
| A request's time, in a row of text | `phase_bar::phase_spans`: the sessions marks `·` waiting, `▂` prompt, `▄` answer in their colours, cells by largest remainder, one at least for a part that took time; 16 cells (8 on a narrower row), the length the request's time against the slowest on the page | Journal request rows |
| Parts of a whole, in a row of text | `phase_bar::share_spans`: the same marks filling 12–36 cells, what is neither a `▁` track in `EDGE` | Session summary (`watched`, `requests`) |
| A cached share, in a row of text | `phase_bar::cached_span`: an 8-cell eighth-block meter, `GREEN` on a `BLUE` track (prompt load's cached and computed) | Journal request rows |
| A trend beside its figure | `chart_render::share_trend`: the last ten measured shares, one eighth-block each on a fixed 0–100% scale, samples that measured nothing taking no cell; needs two | generation's `draft 39% ▃▃▄▅▅▄▃▃▂▃` (panel ≥ 52 columns) |
| A level far from zero that moves little | `footprint_chart` uses a shaded area on an axis spanning the window's values rounded outward (step ≥ 128 MiB above 1 GiB, a quarter of the axis per step at most), both ends labelled, from zero only when the lowest value is under half the highest; a `┄` guide at the lifetime peak where the axis reaches it | Processes footprint |
| A percentile pair | `view_processes::latency_line`: `●` at the median, `━` to `┥` at the 95th percentile, on one log scale 1 ms–100 s of 20–40 cells shared by every row, `·` track in `DIM` | Processes ENGINE panel (Splash TTFT, inter-token) |
| A few discrete items | Marks: `●` running, `○` waiting, `+` overflow | compact queue chart |
| A session's work over time | One row a session, marks that never fill their cell: `·` waiting, `▂` prompt, `▄` answer | sessions |
| A share of capacity | Meter of horizontal eighth blocks on a dim track | GPU memory, the `weights` row, process MEM% |

Fill the background of every full bar cell to avoid seams between rows.
Keep a matching `█` glyph in throughput bars so text captures preserve their shape.
Avoid `▓`/`░` textures to tell series apart, except for unread tokens and queued requests. Saturated colours are for small marks and lines; large areas
use softened colours, so no panel outshouts the rest.

## Units and automatic ranges

**Only percentage charts use a 0–100 axis. Every numeric chart automatically
fits its visible observations and labels the axis in the measured unit.**

| Measurement | Axis |
| --- | --- |
| Generation and prefill | tok/s; independent ranges with readable rounded ticks and headroom |
| Prompt size | tokens; zero-based automatic ceiling, size label on every visible bar |
| Paging lanes, runtime disk | B/s, KiB/s or MiB/s; a ceiling covering the visible peak and, for paging, at least the warning rate |
| GPU power | W; zero-based, a round ceiling at or above the window's peak, at least 5 W |
| Queue chart | requests; zero-based automatic ceiling shared by active and waiting |
| Sessions | the panel's own ten minutes, ticks of 1/2/5/10 min |
| First-token latency | measured milliseconds; zero-based automatic ceiling |
| System memory, GPU utilization, cache percentage | 0–100%, explicitly identified as percentages |

Use the visible history after horizontal zoom/scroll to compute numeric ranges.
An old off-screen spike must not flatten the current trace. Generation around
35 tok/s should get an axis near that workload, not a hard-coded 100 tok/s
ceiling. A different provider/model starts a new throughput history. Handle
empty, zero, constant, very small and very large observations without division
by zero, clipping a valid visible peak or inventing observations.

Paging lanes keep the warning rate in range so that light background
traffic stays small even in a quiet window. Each bar carries the grade
of its own reading.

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

Keep a separate history for each GPU by device identity. Leave a gap
only in the affected series when a sensor misses a poll. The expanded
view compares cards and includes memory. Use `[` and `]` to page.

Grade every GPU load and temperature sample and the current reading with
the same settings. In multi-row charts, each nonempty band gets a distinct height
even when thresholds are adjacent. Tall bars change colour through the bands.
The top cell always uses the measured load or temperature. Keep the load grade during slowdowns and emphasise affected samples
in bold. The panel edge carries the slowdown tag.

Settings groups temperature, load, cache and paging thresholds by section.
PgUp and PgDn jump between groups. Temperature thresholds are entered in
the selected unit and saved in Celsius. The table gives the defaults.

| Metric | Green | Orange | Red |
| --- | --- | --- | --- |
| `pressure` label and memory ribbon (or trace) | normal pressure | warning pressure | critical pressure |
| Paging rate (swap, plus file paging while memory is tight), each bar by its own rate | below 1 MiB/s | 1 MiB/s to below 16 MiB/s | 16 MiB/s or more |
| Compression (pages being compressed; pages read back are not graded, and are blue from 64 MiB/s) | below 64 MiB/s, and any blip: under 3 s at that rate and under 1 GiB in one spike | heavy: 64 MiB/s or more for 3 s, or 1 GiB compressed in one spike; stays orange down to 32 MiB/s | none: no critical threshold is defined |
| Cache reuse (interval and prompt `cached` share) | 50% or more | 20% to below 50% | below 20% |
| GPU utilization (trace and live reading, `busy` and `saturated` are the Journal's and the cards' table's words) | below 75% | 75% to below 90% (`busy`) | 90% or more (`saturated`) |
| GPU temperature and CPU warm/hot levels | below 75°C | 75°C to below 85°C | 85°C or higher |
| CPU meter, share of all logical cores | below 75% (cyan) | 75% to below 90% | 90% or higher |
| GPU memory reading | below 90% (ordinary colour) | 90% to below 97% | 97% or higher |
| GPU wired-limit marker | — | wired memory over the limit, with `wired over GPU limit` in the legend | — |

In Requests, a prompt below `cache_graded_prompt` (4,096 tokens by default) gets a neutral cache label. A conversation's first prompt (the first request of an inferred session, or a side call) is new to the cache, so its reuse, and an interval in which only such prompts were read, is drawn in neutral cyan and never graded; prompt load says `cached 5% · new conversation`.

The selected request and its Journal row show `token limit` only for a
reported cutoff. Compute the thinking share from reported reasoning and
output tokens when both counts are valid. Keep each label whole. Drop
the comparison with the previous prompt first on a crowded output row.
Processes shows engine measurements below the provider’s own text and
above the latency ranges. Fit whole readings from left to right.

Generation uses cyan for answers and prefill uses blue for prompts, matching
the Journal. Neither rate has a fixed warning threshold. Yellow marks impact on any time chart and is used for nothing
else: on the generation chart, the samples of a slowdown or stall; on another
chart, the samples whose reading was unusual beside it. A reading that is
unusual while the model keeps its speed keeps its ordinary colour. When the live verdict changes, keep the latest reason beside a yellow
square until the last highlighted bar leaves the visible window. For a
slowdown without a matching signal, label the comparison as usual speed
against the median of the last three slow samples when space permits.

The generation chart's
reference line is the usual speed, with its value on the axis: a grey dashed
line (`┄`) while the speed is healthy, one solid yellow line (`━`) during a
slowdown. Until a usual speed is known the chart keeps the grey midline every
chart has. While more than one request generated at once in the window, the
expanded chart draws a lane per request instead, all on one scale and each named by
its latest request's number (`#14`). When space permits, the live rate sits
below the number and the title shows the total. Lanes shorter than three
rows use a one-row sparkline. A trace breaks when another request takes
over a lane. The bottom edge gives the shared scale once (`0–400 tok/s per request`, or
`0–400 tok/s` when narrow); a request that starts after
another ended takes its lane. Lanes draw no reference line: the usual speed
is for all requests together. Every lane drawn has the same height
(`plot rows / lanes`, rounded down); rows left over stay empty above the
lanes. A session's lane (`lane_chart::CONVERSATION_KEY`) is its own and the
sessions' lanes come first, in the order of their letters (A … Z, AA …), so
a session's place does not depend on which wrote first in the window;
requests outside a session share lanes under them. With fewer rows than
lanes, the lanes that wrote most recently are drawn, in the same order, and
the bottom edge counts the rest (`· +2 more`). The GPU chart has no load word on its bottom edge: its line and reading
take the load's grade. Prompt `cached` shares below 4,096 tokens stay
neutral cyan.

Chart colors agree with the assessment where both grade the same signal: a
swap bar turns red from the critical rate, and the compression lane keeps the
finding's heavy rule and its enter/exit hysteresis. A swap bar takes no
colour from the host's state: a critical finding raised by file paging does
not paint a trickle of swap red. GPU saturation is red on the chart while the
assessment still reports no bottleneck unless a slowdown is measured. Journal
paging events use the paging band: traffic below the warning rate is logged
as `light`, in green.

RAM percentage and bytes still measure physical occupancy including file cache.
The memory chart's reading slot shows the `pressure` label in its severity color.
Its meters read wired memory against the GPU limit and RAM in use against
the total, each with what is left. The history is the room before
swapping (free plus file cache, or the room under the GPU limit where that
is less), and each sample keeps the pressure severity captured with it,
so a full but healthy RAM stays green. Without composition counters the
history is an occupancy line graded the same way. Short panels keep the
meters and drop the history. How much more context fits (`≈37k more tokens of
context each · 2 requests`) is an estimate in plain muted text, never graded: it takes a row
only where every other row keeps its own.
Missing occupancy remains muted.

On macOS, paging counts file page-ins and page-outs as well as swap, because
a Mac without swap drops file-backed pages (model weights included) and reads
them back from disk. File paging has no lane; it counts against the system
(the paging title, Journal, assessment) only while memory is tight
(`Sample::memory_tight`): the OS's pressure level at watch or critical; with
pressure normal, 5% free or less, or 10% free or less while file paging is
heavy (`SWAP_CRITICAL_RATE`, 16 MiB/s); where the OS reports no level, 10%
free or less. Under tight memory, page-ins at twice `swap_critical_rate` are
heavy paging. A bar connector never takes a grade
above the samples it joins. Native macOS
pressure is authoritative. Linux derives pressure from unavailable memory
(`100 - MemAvailable%`) using configured 70/85 defaults, with full PSI stalls
of 1%/5% escalating to watch/critical. Occupancy is never a pressure threshold.

Use resolved configuration thresholds, not duplicated constants in renderers.
The GPU load chart uses the configured utilization bands. `busy` is orange and `saturated` red.
Utilization alone does not establish a bottleneck, so it never sounds an alarm
or becomes a finding without a measured slowdown. GPU Journal
events use load terms such as saturated, eased and idle; they must not call
utilization critical or report recovery from missing readings. Recovery colors
follow measured load. GPU power has no grade: one colour, red only where the
clock was held, and the slowdown colour over a slowdown linked to the GPU
chart (mark_unusual marks the power samples with the load's). Thresholds stay in the original
units when an axis changes. A history sample keeps its captured color when a
new sample arrives, the axis rescales, or the viewport changes.

Keep the swap plot on a traffic scale even during idle windows. Show
`Idle · 0 B/s` for a measured stop at normal pressure and label the
visible traffic peak separately. Use a dim baseline for zero and muted
footer text for occupancy. A high first sample is blue. At normal
pressure, warn from the second consecutive high poll within ten seconds.
Preserve slowdown attribution and immediate OS pressure warnings. Distinguish
unavailable, no allocated swap and measured zero usage.

Series without a defined health threshold must not invent one from their
display range: a fast token rate, large prompt or large footprint is not by
itself a fault. Throughput uses phase colours and cache uses the graded bands above. The queue chart identifies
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
Panel titles stay monochrome (bold white with muted subtitles) so color belongs
strictly to live data series, indicators, states and callouts; the focused
chart tints its rounded border cyan with a `▸` title marker, and empty meter
tracks use stippled `░`. Tall and expanded generation and prefill charts render
their headline rate in three-row geometric block digits above the plot.
Text uses text colors: a legend's swatch carries the series color, its words
stay in the text color. System memory labels its physical occupancy as
resident, with bytes/total. macOS uses total RAM minus free and speculative pages;
Linux uses MemTotal minus MemFree. Neither includes swapped-out bytes.
Missing counters yield a gap, never 0% or 100%. Resident occupancy does not
establish memory pressure. The `pressure` label remains authoritative, including critical pressure at low
occupancy and normal pressure at high occupancy. GPU, paging and measured
throughput warnings retain their captured severity colors.

## Navigation

Mouse capture defaults to on. Press `m` to switch to terminal text selection.
This ends any active drag and clears its highlight. The footer prioritizes
`m enable mouse` while capture is off. The `mouse` setting controls startup.

Tab/Shift-Tab always switch views; 1/2/3 open a view directly. Arrows and mouse
clicks select charts in Overview; Up and Down pick the panel in the adjacent
row that overlaps most, then the nearest edge, so a short panel is never
skipped for a taller one below it. Enter enlarges a chart; Esc restores it.
Keep these roles distinct. A one-row header holds the brand, the views and a
heartbeat spinner that advances with every sample (`NO SAMPLE 12s`,
`STOPPED` or `PAUSED` in its place); a bottom bar holds contextual controls
and a persistent help/quit hint.
On a live inference Overview the header shows the visible elapsed time
(`Last 21s` for 22 one-second polls). Pause or sampler status takes priority.
The history keys belong in the footer beside other controls.
Only add complete hint fields that fit. The footer names the focused chart and
its zoom (the sessions panel its own `10m`), while expanded views expose
detailed window statistics. Over a border it says what a drag does there,
and while the panels are arranged by hand it shows `L reset layout`.

## Inspect

`i` takes a fixed snapshot of the sample window. Interactive replay uses all
valid samples in file order. Show the verdict as assessed at each poll,
including unconfirmed low readings in the traces. A later confirmation
does not rewrite a previous verdict. The reference changes independently
of the observation selected with the cursor.

Keep the timestamp and value columns aligned. At 68 columns, draw a shared
one-cell-per-sample axis. Center the selected poll where possible. Use `▼`
for selection, `◆` for reference and `▲` for actionable warnings, in that
priority order. Missing values leave gaps. A low tick marks zero except for prefill pauses. Scale percentages to 100
and other traces to the maximum in the visible window. Display changes in
percentage points for percentages and degrees of difference for temperature.
Hide differences across engine or model boundaries.

## Serving statistics

On a server with aggregate metrics, use the empty prompt panel for a stage
table and retain the queue chart. Show the mean since the last poll
beside cumulative p50, p95 and p99 estimates with the observation count.
Drop trailing columns on narrow panels. Show a greater-than sign above
the last finite bucket and a dash for an unavailable measurement. Distinguish
time per output token from gaps between individual tokens. Preserve real
request history when present. Pressing `v` expands the server data including
aligned traces for the current run. Exclude local sensors for remote engines.

## Workload fit

Advisor opens with the selected plan and the best distinct options already
compared. DONE counts once per finished request with a known final length.
BUSY tests context and overlap together once per sized active observation.
Leave unknown coverage blank with a dash. Label target-only comparisons
when there is no sized work. Advisor and Inspect open the same comparison
with a fixed window using `f`. Preserve
the selected plan as the first row and suppress duplicate alternatives.
Show demand coverage as a count and full-reservation margin as a separate
signed quantity. Mark a context beyond training even when memory remains.
Enter jumps to the first observed capacity miss or, on full coverage, the
longest individual request. The cursor uses the same poll indices as Inspect.

## History, labels and review

A narrow prefill card can shorten `650.2 tok/s` to `650.2/s` and then
`prefill` to `pref` to keep the number and its unit together.

- Overview time-series panels share the same trailing sample window and zoom.
  Size the window to fit the narrowest plot, then widen the same samples across
  larger plots without dropping spikes or averaging observations. Missing data
  stays disconnected. Relative horizontal positions refer to the same sample.
  An enlarged chart names the common window, e.g. `window 34s · 1×`
  (sampling cadence times sample slots); Overview chart titles do not. This
  is a rolling span. During startup it grows to the available width as
  observations arrive, then stays fixed while the chart scrolls. The sessions panel keeps its own ten minutes.
  Expanded charts use the available width for a longer history. Prompt/latency
  bars remain ordinal, with independent zoom; sampling cadence is unchanged.
- Selected prompt history identifies its provider/model when it differs from
  the runtime strip, so retained requests cannot be mistaken for the current model.
- At 1× the unified Overview card shows at most eight requests ending at
  the selection. Compute the scale and legend from that window. The legend
  identifies cached tokens (green), computed tokens (blue), live work
  (cyan), unknown cache splits (grey) and queued prompts (hatched).
  Expansion and zoom use the available width. On wide cards with at least eight rows,
  show prompt and output token totals, cache share by token count and median
  positive generation speed beside the bars. Add computed tokens when a
  sixth summary line fits. Use a dash for incomplete totals and missing
  speeds. Keep the row labels next to the bars.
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
  retained results use `avg`/`last` labels and never become live samples.
- oMLX prefill progress initializes `speed` to zero before a chunk rate exists;
  treat that placeholder as missing, retaining the separately labeled average.
- Distinguish Cache's interval reading and last interval age from aggregate
  reuse `since start` (and `prefix` hit rate), and both from the selected
  request's `cached` share in prompt load. An expanded chart's title labels its statistics `avg` and `peak` over the visible window; provider averages use
  `server avg` in expanded views; keep Overview focused on `live` and `last`. Explain trailing gaps with the last sample
  and age, and mark isolated observations with a visible dot. Counter resets,
  stale intervals and inconsistent cache deltas leave gaps, never false zeros.
- Round lines to the nearest terminal row. Bars use eighth-cell tops.
  Short queue charts without at least three plot rows show exact counts and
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
- A paging lane with no traffic in the window keeps its baseline and its
  reading (`0 B/s`), with no artificial nonzero ceiling. Real historical
  traffic retains its automatic scale.
- Percentage ticks include `%`. `last sample` identifies a polled observation;
  `server avg` identifies provider counters which may predate this monitor.
  Cache `since start` identifies aggregate reuse, distinct from interval samples.
- A KV cache bar is the cached share of the reading it belongs to, not of
  its own interval (`collector::ReadingStretch`): prompt and cached token
  deltas are summed while the same requests run, through polls that count
  nothing, and start again when a request starts. Splash credits a restore
  once, at a request's start, and computed tokens in chunks afterwards, so
  interval shares read 99%, 0%, 0%, … for one request. With no request list
  each interval is its own. The exported `recent_reuse_ratio` stays the
  interval's own share.

- Prompt output speed belongs to the selected provider/model/request ID. Read
  oMLX generation speed or distributed per-request decode_tps, never prefill
  or aggregate throughput. `live` marks active measurements; `avg` requires a
  completed request with measured speed; `last` retains the last sampled rate
  and its age. Missing/invalid timing never becomes zero or another request's
  rate. A completion without timing must not promote a retained sample to AVG.
  Keep prompt panel allocation unchanged and preserve size labels on its bars.

With a runtime, expanded GPU load pairs per-device load and memory with engine-wide prompt, prefill, decode, KV occupancy, cache reuse and runtime I/O. These panels share the GPU zoom. Press `t` for sensors and compute allocations. Without runtime data the expanded GPU panel defaults to sensors.

The `--simulate-nvidia MODEL COUNT` demo opens Overview using the selected Linux or Windows platform. Press `g` to expand GPU load. Each simulated device has a stable SIM ID, per-profile VRAM, bandwidth, power and clock limits, and an offset 48-sample cycle. Try `--simulate-nvidia 2x4090,1xh100` for unequal cards or `--simulate-nvidia N` for N RTX A6000s.

### GPU inference

Use the same table and row order for Apple silicon and driver-reported devices. Place the table directly below the assessment. For Metal, display GPU RAM in use against the reported limit, leaving unknown sensors blank or marked `—`. Keep per-card utilization, VRAM, power, clocks and temperatures together. Include load history where space allows. Show total power only when all cards report it. Keep the sensor and VRAM charts available in GPU details (`g`) and give requests and host resources the full width. Keep the host RAM and aggregate VRAM meters for capacity and runtime attribution.

When a runtime supplies latency readings, show TTFT and inter-token latency beside throughput where the device table is visible, or above the sensor column on other layouts. Compare the latest reported p50 with the median of the preceding 5–30 consecutive valid p50 readings. Reset on a runtime or model change. Hide the comparison when the baseline is zero or the data is stale. Use amber at a rise of 20% or more and green at a drop of 20% or more.

Keep the reported p50 and p95 in milliseconds beside the trend. Suppress changes that round to 0%. Scale each trend separately with a minimum span of 5% of its peak. If all visible readings agree, label the line with the statistic and elapsed time, such as `p50 steady · 30s`. For engines that only report averages, show a separate mean history and omit the percentile comparison. Keep gaps and runtime boundaries on the shared time axis.

In the default host row, pair RAM and VRAM meters, then show KV occupancy, prompt reuse and available eviction counters. Distinguish a change in evicted tokens from the SSD cache's lifetime block count. Restore the memory histories during inspection. Show the runtime's disk reads and writes when observed. Give the space to paging during pressure, recent swap traffic or inspection of a swap event. On Windows only plot commitment above RAM when supplied. Leave unsupported traffic unavailable. Keep idle swap in the memory heading.

All time charts use the same poll window. `,` pauses and moves one poll back. `.` moves ahead and Space returns to live sampling. A highlighted column and historical summary follow the chosen poll. Request bars keep their request axis. Use solid sparklines in one-row GPU lanes. Taller GPU plots use solid sensor bars or shaded memory areas. Missing samples leave gaps. Where space permits, the row above throughput bars shows minimum, arithmetic mean, nearest-rank p95 and maximum over visible measured polls, including zeroes. Service percentiles come directly from the runtime.
