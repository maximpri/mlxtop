# mlxtop user guide

[Back to the README](../README.md) · [Quick start](../README.md#quick-start)

[Troubleshoot slow responses](slow-local-llm.md) · [Controls](#controls) · [Server setup](#provider-endpoints) · [Proxy](#live-readings-through-mlxtop-proxy) · [Advisor](#advisor) · [CLI](#command-line-options) · [Simulation](#simulation)

## What it shows

| View | Question answered | Key information |
| --- | --- | --- |
| Overview | What is the model doing, and what on the machine slows it? | The verdict, memory, the KV cache and the runtime's disk, paging, prompt load, client sessions, generation, prefill, GPU load and power, recent events |
| Processes | Which process owns the workload? | PID, command, CPU, memory %, RSS, footprint, compressed memory, page-ins, OS state and selected runtime details |
| Journal | What changed during this session? | Requests as they end, slowdowns, memory episodes, paging, compression, GPU, thermal, provider/model changes and recovery |
| [Advisor](#advisor) | Which settings fit recent requests? | Context, parallel slots, KV precision, estimated memory headroom and the last [proxy turn](#agent-turns-in-advisor) |
| Settings | How is mlxtop configured? | Every `config.json` option with its current value and default, editable in place |

Press `b` from any view to [rank bottlenecks](#what-limits-this-server) for this session.

On Apple silicon and NVIDIA dashboards with room for the device table, GPU
devices appear first, followed by memory, cache and I/O. Panels keep their
positions as requests arrive or the model goes idle. Select a chart with the
arrows or the mouse and press Enter for its full view; drag the borders to
[arrange the panels](#arrange-the-overview).

### Header and verdict

The **top bar** holds the views and a heartbeat spinner that turns with every
sample. When no sample has arrived for three intervals it reads `NO SAMPLE
12s` in red instead, `STOPPED` when sampling has ended (the assessment then
says `Sampling stopped`; the log has the reason), and `PAUSED` while paused.
A sample that takes longer than 300 ms names what it is doing, with a spinner
that keeps turning and its seconds: `trying port 8080, 2 of 3 0.8s`,
`finding the runtime's port`, `asking Ollama`. The screen never waits for a
sample; this says why the numbers have not moved yet. Past three intervals the
step follows `NO SAMPLE`.

The dashboard redraws on input and new samples. Between samples it updates
the age labels once a second and animates the spinner during slow reads.
Changing the refresh interval affects sampling only.

The **runtime strip**, one row with no box, names the provider, engine and
model with their state, for example `● idle · live`: a dot in the state's
colour, the spinner while work is under way, and where the reading comes
from. Only an unreachable runtime gets a filled badge, since that one needs
attention. With exactly one request in the server the strip adds its prompt,
output and context; with more it names no request and no session, since one
request's counts would describe only one of them (the
[sessions panel](#prompt-load-and-sessions) says who is doing what). The
machine sits at the right edge: device, GPU cores, the chip's peak memory
bandwidth, CPU or host temperature, and whole-machine power (`23 W`).
Where temperature is unavailable, the strip can show the OS thermal state.

The bandwidth, for example `410 GB/s`, is the peak the chip's maker
publishes, and it bounds generation, which reads every weight for each token.
mlxtop looks it up from what it already reads: on a Mac the chip, its GPU core
count and its RAM, because bins of one chip differ (a 32-core M4 Max has
410 GB/s, a 40-core one 546, and an M6 153 GB/s with 16 GB but 170 with 24 or
32 GB); elsewhere the one card's name and memory. A chip it does not know, or
whose bin those readings cannot tell, shows no figure. When the edge runs
short a normal thermal reading goes first, then the bandwidth; `--once` prints
it on the `METAL` line.

Below it, the **verdict** takes two rows and leads with an icon: ✓ for
`Healthy · no bottleneck`, ● for a calm state worth knowing (a prompt being
read, sessions sharing the model), ▲ for a condition to inspect, ✖ for a
critical one. The right side of its first row shows the runtime's memory
(`LLM 26.1 GiB`) and CPU usage. The number counts 100% per core. The meter shows the runtime's
share of the logical processors available to mlxtop at startup. For example,
400% fills a quarter of the meter on a 16-core machine. It turns amber at 75%
of capacity and red at 90%. With less space the memory total or meter drops
out. Evidence follows only when something is wrong. The second row holds
the step the measurements support (→), a missing reading worth knowing about,
or, under a healthy verdict, the biggest [limit](#what-limits-this-server)
the session has measured (`Biggest limit this session: … · b for all`). How
the verdict decides is under [Slowdowns](#slowdowns); its rarer findings are
under [Decode efficiency](#decode-efficiency) and
[GPU findings](#gpu-findings).

On a healthy server, the verdict can show live generation speed, active
requests and queue depth. Below GPU devices, read memory, KV cache and
disk or paging activity together. Generation, prefill and latency follow,
then requests and recent events. An idle prefill chart keeps the
last measured rate and its age while the reading remains in view.

On a wide screen the latency panel shows time to first token (TTFT) and
inter-token latency (ITL) in milliseconds. A signed percentage compares the
latest p50 with the median of the previous 5 to 30 consecutive p50 readings
for this runtime and model. A rise of 20% or more appears in amber and a
fall of 20% or more in green. Missing samples interrupt the comparison.

**4/4 active** means the server is using all four request slots. The queue
counts requests still waiting for a slot. TTFT measures the initial wait
and ITL measures the gap between output tokens. A positive ITL change
means a longer pause between tokens. Each plot uses its own vertical scale.
The bars show how the median (p50) moves above its lowest visible value.
Read the milliseconds beside the label to compare TTFT with ITL. The p95
value describes the slower end of the distribution.

A thin line marked **p50 steady · 30s** means the server reported the same
median for the 30 seconds in view. New requests can finish without moving
that median. Gaps mean a reading was unavailable. Engines that report only
an average get a **mean** trace and no p50 comparison.

In a generated simulation the timings are synthetic. The simulator models
the median from the workload and sets p95 to 1.10 times the first-token
wait and 1.45 times the token gap. Use live readings for performance tests.

The device table below the status lines shows each card’s limits and, on wide screens,
its load history and VRAM changes since the previous poll. A spread of 20 pp
means the busiest GPU ran 20 percentage points above the least busy GPU.

With no engine detected, `● Host monitoring only` means mlxtop can assess the
machine but cannot judge inference speed. Host alerts still take priority.
Start a runtime, press `d` to inspect detection, or open `5` to check connection
settings. On the default layout, host charts use the space of empty runtime
panels until an engine appears. A disconnect keeps the charts and history.
Custom layouts stay as you arranged them. Press `b` from Overview to see
session limits, even during a warning.

A healthy verdict holds steady. Its titles (`Healthy · no bottleneck`,
`Host healthy · learning usual speed`, `Generation below usual · checking`)
follow each sample's reading, so one replaces another only once the samples
have given it for five seconds; any other verdict shows at once. Once a usual
speed is known, the host is no longer said to be learning it.

### Memory

**Memory** says what holds memory and how close it is to a limit, with the
OS's **pressure** level (`pressure normal`, `pressure watch`, `pressure
critical`) in the reading slot. It is laid out as the hardware is.

Where the GPU has no memory of its own (Apple Silicon, NVIDIA's integrated
GPUs such as DGX Spark and Jetson, which report no device memory, and AMD
APUs such as Strix Halo, whose model lives in GTT) there is one pool, and one
bar:

- **RAM** is memory in use (wired, app and compressed) against all of RAM,
  with the file cache as the bar's last segment. What the GPU holds is part
  of wired RAM and is the first part of the bar; where the runtime reports
  its model's size, that part splits into the model and `KV cache & other`.
  The rest of wired RAM follows as `wired`. Near the GPU limit the
  GPU's part turns orange from 90% and red from 97%.
- Under the bar, on the right: how much RAM models can still use before
  macOS has to page or swap. That is free memory plus the file cache, which
  the OS drops on demand (`3.8 GiB for models before swapping`), or the room
  under the GPU limit where that is less (`2.0 GiB for models · GPU limit`);
  past the limit it says so in red (`over GPU limit by 1.0 GiB`). Where RAM
  is the cap and a GPU limit is known, a muted line under it gives the
  limit's larger room (`GPU limit allows 6.2 GiB`): a model can still grow
  that far, but past free memory and cache only by macOS compressing and
  swapping other apps. On Linux the GPU's part is what an AMD APU holds (its BIOS
  carve-out and GTT), or what the processes on an integrated NVIDIA GPU hold
  (`nvidia-smi --query-compute-apps`).
- Under it, how much more context that room holds: the tokens each request
  in flight can still add, or with none in flight the next request
  (`≈95k more tokens of context`, `≈37k more tokens of context each · 2
  requests`; `of context` gives way on a narrow panel). It is an estimate,
  in muted text, never a warning colour, and the first row to go: it is
  drawn only where every other row keeps its own. Diagnostics (`d`) gives
  the arithmetic.
- **Room before swapping** appears as a shaded area. The axis
  runs from zero to a rounded size in MiB or GiB. A falling edge means
  less room for the model. Its colour shows memory pressure at each sample
  and highlights intervals linked to a slowdown.
- Each part's size, with its unit, is on the panel's bottom edge, the most
  detailed split that fits (`█GPU 23.8 GiB █wired 2.1 GiB █app 4.4 GiB …`). A
  panel too narrow for the sizes on one row puts them on its last two rows
  instead; names alone are the last resort, never a size without its unit.
  Which app holds the memory is in Processes; the header's `LLM` figure is
  the runtime's footprint.

Where cards have memory of their own there are two pools, so **VRAM** and
**RAM** each get a meter with what is left, and the chart is what the card
has left. Without composition counters the line shows memory occupancy.

Linux derives pressure from unavailable memory (`MemTotal - MemAvailable`)
and full PSI stalls; `memory_warn_load` and `memory_critical_load` configure
those Linux bands. macOS uses its native pressure level rather than
percentage thresholds. macOS `memory_pressure -Q` includes pageable
application pages in its reported percentage and is not used as RAM usage.

### KV cache and runtime disk

The **KV cache** title shows the latest reported cache share. In a compact
card, the horizontal meter shows the **average** of the measured percentages
in the visible window. Each measured interval has equal weight. The hits
row places one mark per measured poll and leaves idle periods blank.

Expand the card with **Enter** to see a stacked bar for each interval.
Green shows what came from cache and blue shows what the model computed.
Orange and red flag poor reuse on follow-up prompts. A new conversation
can start with an empty cache without triggering a warning.

While the same requests run, the share covers all tokens read since the
reading began. This keeps a cache restore at the start of a request and
the work that follows it together. A new request starts a new reading.
The bottom edge shows the cache tiers, time saved and disk activity when
an SSD tier is available. Otherwise it shows reuse since start and the
prefix hit rate.

While the runtime reports its own disk traffic, the column holds a second
chart under it, **runtime disk**, each with five rows at least: a `weights`
row first while decoding reads the model's weights from disk (`43% · 124 vs
166 tok/s`: the share of decoding samples that read weights, and the median
speed with and without those reads), then the runtime's reads above its
writes, each a lane on its own baseline with its scale. The title shows
the read rate or, during writes alone, the write rate. `Idle` means both
rates were measured at zero. On narrow cards the title shortens to
`disk`. The bottom edge identifies activity such as streaming weights,
reading an n-gram table or saving prefixes. A model with an n-gram table it streams by design (Qwen4's
Engram, `per_layer_token_embd`) has its reads in an `n-gram table` lane above
the others; they are never counted as weights. Without room for
both charts the KV cache chart draws the weights row and lanes itself. A
model read from disk while it answers is a verdict of its own (see
[Slowdowns](#slowdowns)).

### Paging

**Swap activity** shows how fast the OS moves pages into and out of swap.
`Idle · 0 B/s` means the latest measured interval had no traffic. A dash
means the rate is unavailable. Earlier bursts stay on the chart, with the
visible peak beside the bars when idle.

The muted footer gives the amount still in swap, such as `1.4 GiB in swap`.
It can stay there after traffic stops. Model headroom is a separate estimate.
For example, with 27 GiB used against a 32 GiB GPU limit, the chart can
stay at 5 GiB of model room even while the OS moves pages.

At normal pressure a single burst at or above the warning rate (1 MiB/s
by default) appears in blue. A second consecutive high reading within
ten seconds triggers a swap warning. Sustained traffic is orange from the
warning rate and red from the critical rate (16 MiB/s by default).
The OS pressure warning appears immediately. The journal can record a
brief burst even when it causes no observed slowdown.

When the panel also shows file paging or compression, its heading is
**paging**. On macOS compression has its own chart when at least 30 rows
and enough panel space are available. Compression and file paging keep
their recent ten-second peaks. Swap uses the latest rate.

**File paging** (the file pages the OS reads in and writes out) gets a third
lane, `file paging`, only while the window holds some that counted: read or
written while memory was tight, at the warning rate or more. Outside tight
memory it is every process's ordinary file reading and is not drawn, and the
runtime disk chart's `weights` row shows the runtime's own reads. So whenever
the title or a `HEAVY PAGING` row names file paging, its samples are on the
chart. It counts only while memory is tight. Memory is tight when the OS's pressure level is
watch or critical; with pressure normal, when 5% or less of memory is free,
or 10% or less while file paging is heavy (16 MiB/s), which is pages evicted
and read straight back. A Mac serving a model that fills most of its RAM runs
at 10% free with pressure normal; that alone is not tight.

**Compression and decompression are told apart**, because they mean
different things. Pages being **compressed** are memory being squeezed, once
it is **heavy**: at the warning rate (`compression_warn_rate`, 64 MiB/s) for
three seconds or more, or a gibibyte compressed in one spike. Then the lane
turns orange (the bars of that spike drawn before it counted included), the
host state is `COMPRESSION ACTIVE`, the title says `compressing 865.6 MiB/s`
and the [Journal](#journal) tells it as part of a memory episode. A second of
compression, however fast, is a **blip**: it keeps the lane's own green,
raises no state and writes nothing. Pages being **read back** at the warning
rate, with no heavy compression, are a process that had been idle touching
its own memory again: nothing is short, so the lane draws that sample blue,
no state is raised, and the title says `decompressing 64.5 MiB/s`, in blue.

A spike that is worth telling (heavy compression, or decompression at the
warning rate) is **put on the processes whose memory it moved**. macOS
counts compressor traffic for the whole machine only, so mlxtop reads each
process's compressed memory and footprint from `top` about every five seconds.
If pressure is normal, swap is idle and the compressor counters stay the
same, it reuses the reading for up to 30 seconds. During a spike it checks
about once a second and compares the readings before and after the spike.

- **decompression:** the processes whose compressed memory fell are the ones
  that read it back: `WindowServer read back 140.0 MiB`;
- **compression:** the processes whose compressed memory rose were squeezed,
  and the process whose footprint grew most in the same span is what they
  were squeezed for: `Safari, Notes squeezed for splash`. Where the process
  that grew is the one squeezed (a runtime growing into its own compressed
  memory), that is said once: `splash grew 553.8 MiB, 324.0 MiB of it
  compressed`.

At most two processes a side are named, every process of one name together,
and only those that moved at least 16 MiB and a fifth of the spike's bytes;
when none does nothing is named. A process that exited between the readings
is not named: it freed its memory, it did not read it back. The names go on
the paging panel's bottom edge while the spike moves and for half a minute
after it (the title is for what moves now), and in the [Journal](#journal).
Two limits: `top` prints sizes to three or four digits, so a process moving
under a mebibyte of a large total can go unseen, and a spike that begins
before mlxtop's first reading has nothing from before it to compare. Reading
`top` is a setting, `compressed_processes` (**Name memory spikes** in
Settings); off, a spike is told with its size and duration alone. Only the
dashboard reads it: `--once`, `stream`, `serve` and `doctor` have no screen
to name a process on, and their output never carries process names, so they
run no `top`. Its cost is under [Overhead](#overhead).

### Prompt load and sessions

At 76 columns and wider, the **requests** panel keeps its height from
startup through prefill, generation and idle. On a 166×42 terminal it uses
ten rows by default. Your saved row sizes take precedence. A new request
or a change in queue depth never moves the surrounding charts.

The live list and queue history sit on the left and recent prompts on the
right. Drag the divider to adjust their widths. On narrower screens the
two dashboards have separate frames.

Drag the bottom border up to make Requests smaller. At three rows the
card shows one line of detail for the selected request. It includes a
progress percentage during prefill or a short trend of recent prompt sizes when
idle, as space allows. Press `Enter` to see the full chart and `Esc` to
return to your layout. Use `Shift-↑` and `Shift-↓` to browse requests.

When concurrency changes or requests wait, the queue strip stacks active
requests in cyan and queued requests in amber. A steady queue with no wait
uses one status line. An active request can still be waiting for its first token. The
header shows that wait separately when space allows. TTFT is the median
time to first token for requests that began answering. The worst time
appears alongside it when the displayed values differ.

At 1× the card shows up to eight requests ending at the selection. Each bar
shows the prompt size in tokens. During prefill, read the column from
bottom to top. Green marks the cached prefix, cyan marks newly read tokens
and light shading (░) marks what remains. The percentage in the live list
measures progress through the **uncached** tokens. A large cache hit can
therefore give a tall green base while prefill is still at 0%.
Heavier shading (▒) marks a queued request. For finished prompts, blue
marks computed tokens and grey means the cache split is unknown.
Where space permits, match the request numbers above the columns to the
live list. The legend follows the visible requests.

An arrow marks a bar that exceeds the scale. Its sections still show the
proportions of the whole prompt. The selected
request's exact size, change from its previous prompt and output or prefill
progress appear above the bars. Press `Enter` to see a longer history.

When space allows, a summary beside the bars shows total prompt and output
tokens, the share of prompt tokens served from cache, computed tokens and
the median of the measured positive generation speeds. Incomplete totals
are omitted. A dash in the speed row means no speed was reported. Use `Shift-↑` and `Shift-↓` to move
through history. The summary follows the bars. See
[Request-token telemetry](#request-token-telemetry).

**How a session is found.** A request continues the session whose last
prompt is the largest one not above it, if it is at most twice that prompt
plus 16,000 tokens: an agent resends its whole context each turn, so its
prompts only grow, an answer and a tool result at a time. Anything else
starts a new session with the next letter. Letters are not reused in a run,
so after a while the rows read `G`, `L`, `M`. The count in the title is the
sessions with a request in the last ten minutes, not what runs now.

**Agents and subagents.** With Splash on this machine, mlxtop also reads
Splash's log (`~/Library/Logs/splash-*/splash.stdout.log`), which names each
finished request's tool set: `tools 34·9569e382`, how many tools and a
fingerprint. A coding agent sends its full set; the subagents it starts for a
task send a smaller one (Claude Code: 34 tools against 8); a title or summary
call sends none. The session with the largest set in the window is an
**agent**, one with half that many tools or fewer a **subagent**. The rows
then say which is which, agents first, the title counts them (`1 agent · 4
subagents`), and the rows that do not fit are counted by kind (`+3 more · 3
subagents`). With no tool set known, or no subagent in the window (every
session sends the same set, so each would be an agent), the panel reads as
before, `5 sessions`.
The JSON's `sessions[]` gives each one's `kind` and `tools`.

### Generation, prefill and GPU

Overview gives each phase one full-height chart. The scale stays the same
for all requests in a phase at a given moment. Consecutive readings touch,
so a pause between bursts is visible even when the chart is wide.

The cyan **Generation** bars show how fast the model writes answers.
Each blue **Prefill** bar shows how fast it processed a burst of prompt tokens.
The charts have independent scales
in tokens per second starting at zero. Read the value in the title
(`live 104.4 tok/s`, `last 1420.5 tok/s · 2s old`, `idle`).
On narrow cards, `gen` and `pref` stand for generation and prefill.
A prefill rate of `650.2/s` means 650.2 tokens per second.
Generation's bottom edge says the usual speed it is judged against, for the
work being done (`tok/s · ┄ usual 152.4 for 1 request · 44.1k context`), and
a grey dashed line marks it on the chart (see [Slowdowns](#slowdowns)).
With speculative decoding the edge also gives the share of draft tokens
accepted, and on a panel 52 columns or wider its trend: `draft 39%
▃▃▄▅▅▄▃▃▂▃`, the last ten intervals that drafted, oldest first, each bar on
0–100%. The share moves with the text being written, and speed with it.
Select **Generation** or **Prefill** and press `Enter` to compare concurrent
requests. When the engine reports individual speeds, the expanded chart
shows one lane per overlapping request on a shared scale. Match each
number to the live list. If one speed is missing, the others stay visible.
Prefill speed comes from the change in processed tokens between polls,
excluding newly credited cache hits. The selected prompt shows the tokens
remaining and an ETA when its speed is known. A combined speed alone
cannot tell you how long each of two concurrent prompts will take.
The title gives the total. With concurrent Splash prompts, `engine` is the
server’s measured prefill speed. Each request’s estimate uses its own token
progress and includes the time between chunk updates. An estimate can
remain visible for up to five seconds without progress. Requests marks it
with `≈`. The estimates cover different periods, so their sum can differ from
the engine reading. If the readers change, Splash waits for a fresh timed
chunk before showing an engine speed. While the title says `measuring`,
individual estimates can still appear. Where two rows fit, the chart prints each rate under
the request number. A finished request keeps its history and loses its live
reading.

When **GPU devices** is visible, use the table at the top to compare each
GPU’s load, memory, power and temperature. Press `g` for the workload,
then `t` for sensors. With enough room, latency and queue depth sit beside
generation and prefill. Requests span the full width below them.

On a Mac, **RAM USED / LIMIT** shows the part of unified RAM held by
the GPU and the Metal limit when known. The memory panel includes this
usage in system RAM. On dedicated cards the panel separates host RAM
from device memory. Where the driver reports process
allocations, the VRAM meter distinguishes the runtime from other allocations.
The header shows the elapsed time covered by the charts. For example,
`Last 21s` covers 22 readings taken a second apart. Press `,` to step back,
`.` to step forward and Space to resume. Press `i` for the Inspector. The KV cache
panel separates occupancy, prompt reuse and evictions. Evicted tokens
refer to the last interval and SSD eviction totals count blocks over the
cache's lifetime.

For other layouts at 144 columns or wider, **Overview** can group GPU load, power and
temperature down the right side. Read straight down to compare them at the
same moment. The column needs 21 rows across the main charts, a throughput
panel and a power or temperature sensor. The saved Requests height stays in
place. Smaller layouts keep the GPU in the throughput row.

With multiple GPUs, press `g` to compare load and memory by card.
Press `t` for power and temperature. Use `[` and `]` to see more cards.
History follows each device if the driver changes their order.

**GPU load** uses a fixed 0–100% scale. In **LOAD TREND**, the newest
reading is on the right. Every block uses the same thresholds as the utilization
meter. By default, green means below 75%, amber means 75–89%, and red means
90% or higher. Changing **Settings → Thresholds** recolors the whole history.
A low tick marks zero. A blank means the reading is missing. The top
eighth of each row stays clear so you can follow adjacent cards separately.
Taller charts show solid bars and add low, average and peak readings
when load varies and space permits.

On Apple Silicon it is the share of the poll the GPU spent working, from the
same counters as its power: macOS's `Device Utilization %` is a moment's
reading that swings from 0 to 100% several times a second, so one read a poll
showed a GPU busy all the time as a quarter to half busy. Bands:
green below `gpu_warn_load` (75%), orange from it, red from
`gpu_critical_load` (90%). These are load bands, not a fault: a model server
runs its GPU flat out, and a busy GPU alone never becomes a finding. On Linux
and Windows with several cards the chart is the busiest (`GPU max`), and its
bottom edge gives a lone card's memory activity and, without a power chart,
the cards' power against their caps.

While the GPU has a power reading (the Apple GPU's own, read without sudo,
or the cards' board power summed) and the column has eight rows, **GPU
power** sits under the load. Its bars use a watts axis from zero to
a round number at or above the window's peak (5 W at least), the newest
reading in the title (`45 W`). Power has no bands: its use is to line up with
the speeds. While the Apple GPU is at least 90% busy below 90% of its highest
clock, the bottom edge says `clock held 1204/1578 MHz` in red. The bars
turn red for those samples. During a slowdown attributed to the GPU the
bars take the slowdown's colour.

### Recent journal and footer

The **recent journal** shows what changed, newest first: slowdowns, memory
episodes, paging and compression, engine changes, and the finished requests
that stand out. A state that flips back within half a minute stays out of it.
The bottom edge counts the events and the rows available in the full Journal
(`6 events · 14 more requests`). Press `3` to open it. The rules are under
[Journal](#journal).

The **footer** names the selected chart and its zoom (`prompt load · 1×`)
and the keys that act on it. Over a border it says what a
drag does there (`drag ↕ to resize rows · double-click resets`); while the
layout differs from the default it shows `L reset layout`.

Press **L** to restore the startup layout. At 166×42 with one GPU,
the resource row gives memory 67 columns, KV cache 46 and I/O 53.
The resource, throughput, requests and recent journal rows use 10, 9, 9
and 5 lines respectively. Requests gives about 40% of its width to live
work and 60% to history. The layout adapts to terminal size and the
number of visible GPUs.

### How charts are drawn

Only percentage charts use a 0–100 axis. Numeric charts fit the visible
observations in their own units: tok/s, tokens, bytes, bytes/s, watts,
requests or milliseconds. Generation and prefill have independent ranges, so
a model running at 35 tok/s is not forced onto a 100 tok/s ceiling. Zooming
the history recalculates these ranges. An axis's limits are display ranges,
not hardware or model limits. See the [chart specification](CHART_SPEC.md)
for the rules every chart shares.

Memory history uses a shaded area with a bright edge.
Generation bars rise from zero. A measured zero leaves a cyan tick.
Missing readings leave gaps.
Blue prefill bars show the speed of reading prompt tokens. With a single
reader the chart and time estimate use the engine’s live prefill rate.
Splash times each chunk, so the rate holds between progress updates.
Until a rate is available, the chart says `measuring`. An unchanged counter
before the first timed chunk leaves a gap. A reported zero still counts.
With overlapping prompts or no live rate, each prompt uses the change in
its own processed tokens, excluding newly cached tokens.
During decoding a measured pause leaves the baseline clear and the footer
shows the last positive prefill rate still in view. Paging lanes and the
cache interval use bars with a coloured baseline tick for measured
zero. Missing samples leave the column empty. Rate panels too
short for axes draw a sparkline of recent samples. Newest samples are at the
right, and every Overview time series shares one trailing window of samples
and one zoom; wider plots widen the same observations, and no samples are
dropped. An enlarged chart shows more history and names its window (`window
3m · 1×`). The sessions panel keeps its own ten minutes.

A chart with nothing in its window says so in one line: `No samples in this
window` where older samples exist, `No rate samples yet` or `No cache
samples yet` where none were captured. While a prompt is in hand, three
charts say that instead, so no panel claims nothing is happening beside a
prompt that has been read for minutes:

- **KV cache:** `a 261.9k prompt is being read · its cache hit is counted
  when it ends` (a hit rate is counted when a prompt has been read), in
  fewer words on a narrower panel: `reading a 261.9k prompt · hit counted
  when it ends`, then `a 261.9k prompt is being read`.
- **generation:** `no answer yet · first token in about 30s`, where the
  prompt's progress and the live prefill speed give a time left; otherwise
  `no answer yet · a prompt is being read`. While another request is
  writing an answer the chart keeps its own words.
- **prefill:** `a 261.9k prompt is being read · the runtime reports no
  speed for it`.

A prompt that [waits for the model](#operator-charts) is said to wait (`a
43.9k prompt is waiting to be read`), and several prompts are counted (`2
prompts are being read`).

Rate charts contain only active-request telemetry. Server averages and
retained results stay explicitly labeled `avg` or `last`; they are never
plotted as live samples. Missing, stale, idle and completion-log-only rate
samples leave gaps. A provider/model change starts a new throughput history.
When recent samples are missing, the chart labels the last visible reading
and its age. An enlarged chart's `avg` and `peak` summarize the visible
captured samples; `server avg` in enlarged views is the separate provider
average, which may predate mlxtop. The KV cache chart labels interval samples
apart from its cumulative reuse since start and prefix hit rate; it never
switches to a cumulative gauge. oMLX's initial prefill speed placeholder
leaves a gap until a measured rate is available. A short prefill can finish
between polls without producing a live rate sample; its server average
remains available in the enlarged chart.

Each sample keeps the colour recorded with it, so a later refresh cannot
recolor history. Memory occupancy uses a deadband based on
the chart's row resolution. Movement of at most a quarter-row is held at the
prior plotted level, while larger changes pass through immediately, using
only earlier samples. Bars show raw values. Headlines and statistics always
use raw values. Colour is a secondary cue: labels use states such as
`normal`, `watch` and `critical`, and verdicts carry an icon. On narrower
terminals, panels keep numeric readings when a secondary trace cannot fit.
The Journal records transitions rather than duplicating the live process
table.

## What limits this server

The verdict says what is happening now. `b` answers the other question:
over this session, what held the server back most, and what would change
it. It lists the session's own measurements, each as one finding:

- what was measured, with its numbers and how much of the session it
  covers;
- what it cost, in seconds;
- the one step the measurement supports;
- how it was measured.

The first-token finding comes first when available. Its cyan meter shows
the share of request time spent waiting. Concurrent waits count separately.
If three requests each wait ten seconds together, that adds up to thirty
seconds across requests during ten seconds on the clock. `≈` marks an
estimate, including extra prompt time compared with reading a prompt alone.

With two or more work estimates, amber meters scale each to the largest.
Findings can overlap, so adding the bars can overstate the time you could
save. Use the suggested change as a test and compare similar requests.

| Finding | Its rule | Its cost | The step |
| --- | --- | --- | --- |
| Weights are read from disk while it answers | The runtime read the model's weights from disk in at least a tenth of the seconds it answered (thirty or more watched, ten samples with reads), and answered at least 10% slower in them across comparable concurrency and context bands | Estimated time lost in comparable work. For each context and concurrency group, mlxtop multiplies the seconds with reads by the fractional speed drop in that group | A model or quantisation that fits in memory, with the size that fits here: what the model holds now plus what is [left for models](#memory) |
| Requests waited for a first token | Five or more finished requests spent at least a tenth of their time, and 30 s in all, in the runtime's queue, in the prompt phase with [no token read](#operator-charts), or to a first token beyond what reading the prompt alone takes | The seconds they lost: waited, or beyond reading alone | Fewer sessions at once, said when a first token took at least twice as long with more requests in the server; check disk latency when the runtime read from disk while requests waited |
| Memory ran short | The OS reported memory pressure above normal, heavy compression, or active swapping for 10 s or more. It says how long, in how many episodes, what was compressed and swapped, the largest prompt in the server, and how much GPU memory grew in the five minutes before | The seconds a [slowdown](#slowdowns) was put on memory (paging, compression, pressure), where there was one | A smaller context or a smaller model, with what is left for models now |
| Prompts lost their cache | Long prompts were read in full right after cached ones for 5 s or more, or the runtime recomputed requests because its KV cache was full (see [time lost before the first token](#time-lost-before-the-first-token)) | The reading time repeated | More memory for the KV cache, or fewer sessions sharing it |
| Heat held the machine back | The OS held the machine back for heat, a busy discrete GPU throttled for heat, or a GPU's clock was held below its top speed while busy, for 10 s or more | The seconds a slowdown was put on heat | Airflow / GPU cooling |
| Answers share the model | With 20 s of each: what the server writes with two or more answers at once, against one | None: it is a trade, not a fault, and is listed last | Nothing to fix |

After request waits, estimates of lost work appear in descending order.
Findings without an estimate follow. On a server where
five agent sessions shared a model too large for its memory, the list read:

```text
1. Requests waited for a first token · 16m 40s across requests
   Requests waited for the model for 82% of their time: a first token took a
   median 44s (worst 1m 52s) over 25 requests. With 5 requests in the server
   it took a median 44s; with 2, 1.6s. In 67% of the waiting nothing was read
   or written: the GPU was idle and the runtime read a median 36.1 MiB/s
   from disk.
   → Try fewer simultaneous requests and compare first-token times.
     Check disk latency during the wait.
   measured across 25 finished requests. Overlapping waits count separately.
            Includes queue time, stalled prompts and estimated extra time
            reading prompts together.

2. Weights are read from disk while it answers · ≈50s of answering lost in 3m 33s
   While it answers, the runtime reads the model's weights from disk in 75%
   of the seconds, at a median 118 tok/s against 172 without (31% slower).
   The model's files are 42.3 GiB on 36.0 GiB of memory.
   → Try a model or quantisation of about 29.6 GiB or less (27.0 GiB held
     now + 2.6 GiB left for models).
   measured from 213 answering seconds, by whether the runtime read weights
            from disk in each

3. Memory ran short
   Memory pressure was above normal for 1m 45s: 1.6 GiB was compressed. A
   261.9k-token prompt was in the server. GPU memory grew 1.2 GiB to
   27.8 GiB before it.
   → 2.6 GiB is left for models now: a smaller context or a smaller model
     keeps the OS from compressing and swapping.
   measured from the OS's memory pressure level and its compression and swap
            counters
```

For disk reads, mlxtop needs at least ten samples on each side of the
comparison, with at least five on each side per group. Only matched time
contributes to the estimate. If 20 of 80 seconds with reads have a comparable
baseline and those answers were 50% slower, mlxtop reports about 10 seconds
lost. The remaining 60 seconds have no estimate.

A model too large for memory needs nothing measured: where the size of the
model's weight files is known (Ollama reports it; for a local oMLX, mlxtop
sizes the weight files in the model's folder), `The model's files are
42.3 GiB on 36.0 GiB of memory` is said from the first sample, and the speeds
join it once thirty answering seconds have been watched.

Where it shows:

- **Overview.** Under a calm verdict (`✓ Healthy`) the second line names
  the first finding and the key. For waits the line begins with
  `This session`. An example for disk reads is `Biggest
  limit this session: weights read from disk while answering, 31% slower in
  75% of the time · b for all`. A warning, a fault, a wait for a first
  token or a prompt being read keeps its own line. The
  [digest](#small-terminals) shows the same line where it has a row for it.
- **`b`.** The whole list, each finding with its cost, what was measured,
  the step and how it was measured.
- **The session summary (`u`)** carries the list under its first line.
- **`mlxtop --once`** prints, under `WHAT LIMITS THIS SERVER`, what one pass
  can know of it: a model whose files are larger than the machine's memory.
- **`stream` and `serve`** carry it as [`limits`](#fields).

`r` resets the findings with the session. What mlxtop does not see is
which disk a runtime keeps its cache on and how that disk is connected: a
finding says the runtime read from disk while requests waited, and at what
rate, not which disk it was.

## Slowdowns

mlxtop finds slowdowns by anomaly detection, with one rule for every signal:
a sample is **unusual** when it is further from the signal's usual value than
the signal ordinarily strays. The usual value is the middle of the signal's
recent samples (about five minutes of generation, for one model on one
runtime). A runtime whose speed jumps about is rarely unusual; a steady one
shows a small change.

Generation speed depends on the work: a longer context and more requests
writing at once are slower, and with a draft model so is text the draft
guesses less well. So a sample's speed is compared with earlier samples of
**similar work**: as many requests writing at once (1, 2, 3, or 4 and more),
with a context (prompt and output so far) within a factor of two. Work
mlxtop has not seen before is learned for eight samples before it is judged;
it is never compared with different work. Two rules then compare like with
like:

- **With a draft model, speed is judged per verify pass, so a change in how
  well the draft guesses is reported as the text, not as a slowdown.** One
  pass of the model verifies a block of drafted tokens and emits those it
  accepts and one of its own. When the runtime counts the tokens a pass
  emits (Splash does), each earlier speed is taken at this sample's tokens
  per pass, so what is compared is the machine's verify passes a second. On
  one Mac Studio a short answer ran at 123 tok/s with thinking off (7.8
  tokens a pass) and 88 with thinking on (5.55): about 15.8 passes a second
  either way, and no slowdown. Over a month of that server's requests the
  passes a second at a given depth were the same whatever the draft landed.
  A slowdown judged per pass is never put down to draft acceptance; while
  lower acceptance is new, Diagnostics lists it under `Unusual:`. Speeds
  measured before the runtime counted are not compared per pass. oMLX does
  not pass Splash's count on, so behind oMLX speed is judged per token.
- **Speed is compared with earlier work at a similar depth, after allowing
  for the cache each token reads.** A pass reads the model's weights and the
  KV cache of the context, so when the [model's facts](#model-facts) give
  both, each earlier speed is scaled to this depth by (W + kv × earlier
  context) ÷ (W + kv × context now), W being the weight bytes a pass reads
  and kv the KV bytes a token adds. A KV-heavy model such as Qwen3-30B-A3B
  reads 5.1 GB a pass at 16k context and 6.7 GB at 32k, so it runs about a
  quarter slower twice as deep with nothing wrong. On the hybrid Qwen3.8-27B
  (15.0 GB a pass, 33 KB of KV a token) the bytes explain about half of what
  depth costs, and attention work the rest: at most 8% per doubling is left,
  well inside the slow rule's margin. An MoE model with a draft is not
  scaled: a pass that verifies several tokens reads the experts each of them
  routes to.

A **sudden drop** has to clear three tests at once. It must exceed the
ordinary variation for that work, fall at least 20% below usual and lose at
least 2 tok/s. Smaller losses can add up over time. A cumulative sum (CUSUM)
tracks that drift and can flag a sustained loss as small as 8% on a steady
run. Noisy runs can hide much larger changes. Three qualifying readings
confirm a slowdown. A stale reading clears the pending evidence. Changing
between per-token and per-pass measurements starts a fresh comparison.

When no answer is being written, mlxtop checks **prefill** against earlier
work on similar prompts. A gradual prefill warning needs another unusual
signal. A sudden drop can qualify on its own. Partial intervals at request
boundaries are skipped.

mlxtop ranks what changed around the drop. A rise in the runtime's count of
preempted requests can show `KV cache full · 2 requests recomputed (usual 0)`.
New paging, heat or memory pressure still takes priority. Paging already
high while the model was fast ranks below a new preemption. A counter that
falls after a restart counts as no rise.

`KV cache pressure` means occupancy rose unusually high or compaction was
slow. Only a counter increase supports a recomputation claim. `GPU power drop`
means a busy GPU drew less power. Check clocks, temperature and power limits
to find out why. See the [detector comparison](DETECTION_RESEARCH.md) for the
rules, measured delays and cases they miss.

The generation chart's bottom edge says what speed it judges against, for
the work being done, for example `usual 30.0 for 2 requests · 131.2k
context`. Judged per pass, that speed follows the text: beside `draft 97%`
it may read `usual 123.0`, and beside `draft 64%` `usual 87.5` for the same
work. A grey dashed line marks that usual speed on the chart; during a
slowdown it turns solid yellow, so the gap under it is the drop.

When more than one request writes its answer at once, expand Generation
with `Enter` to give each its own lane, named by its number (`#14`), or with several
sessions a lane per session named by its letter in its colour, all on
one scale. The bottom edge gives the scale once, for example
`0–400 tok/s per request`. When another request takes over a lane, its
line starts a new segment. The usual speed applies to all requests together,
so it appears only in the footer.

Every lane has the same height. A taller bar means a faster answer.
Lanes under three rows tall use a single row of sparkline bars.
Sessions have their own lanes in alphabetical order with `A` at the top.
A session stays in the same place
for as long as the same sessions are in the window. Where the panel has
fewer rows than lanes, the lanes that wrote most recently are drawn and the
bottom edge counts the rest, `· +2 more`.

Yellow means impact and nothing else. It appears only while the model is
slowed or stalled:

- the slowdown's samples on the generation chart;
- the samples on another chart whose reading was unusual beside it: paging,
  compression, memory, disk, or a GPU left idle;
- readings without a chart, in place: the header's `CPU 380% (usual 95%)` and
  `THERMAL` note.

A reading that is unusual while the model keeps its speed changes no colour;
Diagnostics lists it under `Unusual:`.

**Sharing the model is not a fault.** When the reason is a new prompt read
beside an answer, the answer is slower because the two share the GPU, and it
recovers when the prompt is read. The verdict says so in a neutral colour,
`● Sharing the model · A's answer beside B's prompt · gen ↓62.0% (125.0→47.5
tok/s)` (the letters where sessions are known, else `an answer beside a new
prompt`), with nothing to fix; no chart is painted and no panel tagged.
Paging, memory, heat, disk, a stall and the other reasons stay warnings.
A request in its prompt phase beside the answers is that reason whether or
not it is unusual: with several sessions one is there most of the time, so
its count is the usual one, and a slowdown with nothing else unusual would
read "nothing on the machine explains it". With one request in the server
nothing is shared, and that slowdown is still told as one.

**Waiting for a first token is the verdict.** While any request has waited
ten seconds or more for its first token (in the runtime's queue, or in its
prompt phase with [no token read](#operator-charts)) and still has none,
a calm verdict gives way to `▲ Waiting for first token · C 1m 8s · E 1m 6s`:
who waits, by session letter (by request number with one conversation), and
for how long, the longest three and `+N` for the rest. Beside it is what
the server is doing meanwhile, as the sample lists it: `3 prompts waiting
while 1 answer is written`, `… while 1 prompt is read`, or `3 prompts
waiting · none being read`. The line under it is the step the measurements
support, `→ Fewer sessions at once shortens the wait.` (on the server this
was found on, first tokens took a median 1.6 s with two sessions and 9.8 s
with five). When nothing is read and nothing written, it first says what
the machine shows: `The GPU is idle while the runtime reads 36.1 MiB/s from
disk.` That is what was seen, not a cause: mlxtop does not know why the
runtime makes a request wait. A warning or a fault (paging, memory, heat, a
stall) keeps the line. A prompt read at the server's own speed is not
waiting, however long the prompt; one read beside other prompts is, once
its first token has taken ten seconds and twice what reading it alone would
take. Alone is the part of the prompt the cache does not hold, at the speed
this server read prompts over the last two minutes (the upper quartile of
the runtime's live prompt speed). Such a request shows what it is set
against, `▲ Waiting for first token · A 44s (≈12s alone) · B 33s`, and the
line under it says why: `5 sessions are sending prompts at once; each waits
for the others. Fewer at once, or a smaller first prompt, gets first tokens
sooner.` Its row on the sessions panel says `reading prompt 45% · 31s` in
the wait's colour. A runtime that counts a request as waiting without
listing it (Splash lists only the requests it runs) has that wait timed
too: `queued 22s` from ten seconds on, and once the request is listed its
row and its session keep the time it spent queued. A queue under ten
seconds stays `N requests queued`. The Journal writes one `FIRST TOKEN` row
when the waits begin, naming the longest (`2 requests waiting · longest B
11s (≈5s alone)`), and one when half a minute has passed with none.

**A model read from disk while it answers is the verdict.** A model whose
files are larger than the memory it has is read partly from disk as it
answers, and it answers slower in those seconds. The runtime disk chart's
`weights` row measures that: the share of answering seconds that read
weights from disk, and the speed with and without those reads. When that
share is half or more and the answers are at least 15% slower in those
seconds, a calm verdict gives way to `▲ Weights read from disk while
answering · 118 vs 172 tok/s`, with the share beside it (`75% of answering
time`) and the step under it: `The model does not all fit in memory, so the
runtime reads part of it from disk as it answers. A smaller model or
quantisation keeps it in memory.` It shows only while an answer is being
written; a warning, a fault, a wait for a first token or sessions sharing
the model keep the line.

A reading that stays unusual for 30 seconds while generation keeps its usual
speed becomes the usual value. Requests, prompts and sessions are not marked
on their own; they are what you asked the runtime to do.

During a slowdown the same colour ties the panels together:

- the usual-speed line turns yellow and the reason appears below the line;
- the panel that shows the reason turns its border yellow with `▲` and tags its bottom edge `▲ with gen drop ↓50%`;
- the sessions panel (or the queue chart) is tagged when the reason is how
  many requests waited.

An expanded generation chart (`Enter`) and Diagnostics (`d`) show what a
slowdown is judged against, for example `usual 50.0 · slow below 40.0`;
Diagnostics also lists everything unusual right now.

The Journal writes one row when a slowdown begins and one when it ends:

```text
SLOWDOWN   gen ↓50.0% (50.0→25.0 tok/s) · paging 96.0 MiB/s (usual 2.0 MiB/s) → Reduce active models; recheck paging.
RECOVERED  generation back to 50.0 tok/s after 42s · low 25.0 tok/s
```

When no other signal matches, the cause remains unknown. For one answer
with comparable draft statistics, Overview and Journal show the estimated
time per verify pass alongside the usual time. The warning compares the
last three slow readings at the same draft yield and context depth when
available. The live rate can recover first. Three readings back at the
usual speed clear the warning. If the lower speed holds without another
unusual signal for 30 seconds, it becomes the usual speed (`SETTLED`).

The chart keeps the latest explanation beside a yellow square while
highlighted bars remain visible.

mlxtop needs eight samples of
generation before it has a usual speed to compare with, unless it keeps
usual speeds from earlier sessions. Where speed is not judged per verify
pass, those samples must also come from more than one request: one
answer's speed swings with its text, most of all with a draft model, and
its fast stretch is not what the work usually runs at.

### Usual speeds across sessions

mlxtop keeps the usual generation speed of each kind of work across sessions,
so a new session judges its first request against what the model ran at
before instead of learning eight samples first, and a runtime or macOS update
that slowed the model is named. Earlier sessions' speeds stand in only until
the session has eight samples of its own of that kind of work; from then on
it is judged against itself, as it would be without them. It is on by
default; **Keep usual speeds** in
[Settings](#settings) (`"baselines": false`) turns it off, and then the file
is neither read nor written.

What is kept, for each machine (its model identifier such as `Mac16,9`, its
chip and its RAM), runtime, model with its quantization, runtime version,
whether a draft runs, band of context (under 1k, 1k–4k, 4k–16k, 16k–64k and
64k or more) and number of requests writing at once, is the latest 300
speeds generation held outside slowdowns, in the quantity the detector
judges: verify passes a second where the runtime counts tokens per pass,
else tokens a second, each taken to the middle of its band by the bytes
model above. With a draft, only verify passes are kept and compared: tokens
a second then also measure how well the draft guesses that session's text,
and another session is another text. Behind oMLX, which does not pass
Splash's count on, nothing is kept for a model with a draft. A speed
measured during a slowdown, or adopted by the 30-second settle rule, is never
kept. A kind of work not seen for 180 days is forgotten. Fifty kinds take
about 150 KB.

The file is `~/Library/Application Support/mlxtop/baselines.json` on macOS,
`$XDG_STATE_HOME/mlxtop/baselines.json` (by default
`~/.local/state/mlxtop/baselines.json`) on Linux and
`%LOCALAPPDATA%\mlxtop\baselines.json` on Windows: the places those systems
keep an application's own state for this machine. It is readable by you only,
in a folder only you can open, and holds numbers and names only, never a
prompt, output, request id, command line or process name; a model loaded from
a path keeps only its file name. It is saved at once the first time, then
when the model changes, every five minutes while generation runs and when
sampling stops, each time written whole to a temporary file and
renamed into place, so an interrupted save leaves the last good file. The
first time it is created, the Journal says so in one `SYSTEM` row. A file
mlxtop cannot use (damaged, or written by a newer version) is ignored, said
once in the diagnostics log, and set aside as `baselines.json.unread` when it
is replaced.

When work the session has no usual speed for yet runs clearly below its
usual from earlier sessions, by the same rule as any slowdown, Diagnostics
says so from the first judged sample:

```text
Unusual: This model now generates 31% below its usual from earlier sessions at this depth, since oMLX 0.7.3 became 0.8.0
```

The update is named only when the runtime's version then and now are both
known and differ; otherwise the sentence ends at "from earlier sessions at
this depth". Held for three samples it is a slowdown like any other: its
samples turn yellow, it leads the assessment with the sentence as its next
step, and the Journal tells it once:

```text
SLOWDOWN   gen ↓31.0% (58.0→40.0 tok/s) · below earlier sessions → This model now generates 31% below its usual from earlier sessions at this depth, since oMLX 0.7.3 became 0.8.0.
```

Anything else unusual at the time is named instead, as for any slowdown.
Once it ends, whether speed came back, settled or the request finished while
slow, the session is judged against itself from then on: the finding is told
once a session. The [JSON snapshot](#json-output) gives the finding as
`earlier_sessions` (how far below, and the update it names), and
[`/metrics`](#prometheus-endpoint) as
`mlxtop_llm_below_earlier_sessions_ratio` and
`mlxtop_llm_runtime_update_info`. After an
update, the old version's speeds judge the new one until it has its own,
which are kept as they are learned. `r` asks before it resets the session;
`f` at its prompt also forgets the usual speeds kept for this machine.

## Time lost before the first token

Some costs never show as slower generation: they make the first token late.
mlxtop names four, each in one sentence, from the requests a runtime lists
or reports. None of them colours anything or changes the headline, since
colour means a change in generation speed: each is a Journal row, the
[session summary](#session-summary) adds the time it cost, and Diagnostics
(`d`) gives the evidence.

- **A long prompt was read in full right after a prompt of similar length
  was almost all cached** (`CACHE MISS`): at least 4,096 prompt tokens
  computed with under 10% from the cache, right after a request of the same
  model at least 80% cached whose prompt was within a factor of two of it.
  A much shorter or longer prompt is another context (an agent that
  compacted its history, a new task) that no cache could have served. The
  cost is the prompt's reading time at this machine's usual prefill speed:
  the median of the prefill speeds measured this session, else the
  runtime's own figure. oMLX lists no cached count beside a request; it
  adds each request's prompt and cached tokens to its totals as the request
  ends, and mlxtop reads the request's count from that rise. With
  [sessions](#operator-charts) running together, the row says who took the
  room: the largest prompt another session sent since this session's
  previous request, `· after B's 45.7k prompt`.
- **The first token waited for the model to load** (`MODEL LOAD`): a load
  of a second or more that a runtime reported for the request: Ollama's
  `load_duration`, LM Studio's `model_load_time_seconds`, oMLX's
  `model_load_duration`, or `model_load_ms` in a [usage
  record](#client-reported-usage-file).
- **Running two requests at once gained no throughput on this machine and
  raised the wait for the first token N-fold** (`OVERLAP`, at most once a
  session). It is judged once the session holds a minute of two requests
  writing at once, from three pairs or more, and the first tokens of ten
  requests that started alone and ten that started while another wrote.
  Each request's speed while it shared is counted against its own speed
  while it wrote alone (for two seconds or more): 1× is no gain, 2× is both
  at full speed. It is told when two at once did under 1.1× the work of one
  at a time and the first token waited at least 1.5 times as long. Where the
  runtime says how many requests it is set to run at once (oMLX's
  `max_concurrent_requests`, llama.cpp's `--parallel`) and more ran,
  Diagnostics says so and the row adds it. It needs each request's own
  speed while it shares, which oMLX and llama.cpp report and Splash on its
  own does not.
- **The KV cache was full: N requests were recomputed** (`KV CACHE FULL`):
  the runtime's count of requests preempted, retracted or suspended for want
  of KV cache rose (vLLM, SGLang, TensorFold, Splash). A rise within a
  minute of the last row is the same story.

```text
OVERLAP        two requests at once gained no throughput (0.97× one at a time) and made first tokens wait 3.0× as long · oMLX is set to run 1 at a time
CACHE MISS     #34 · 45.0k prompt read in full right after one of 44.0k was 98% cached · ≈2m 56s of prompt reading
MODEL LOAD     #35 · first token waited 6.5s for the model to load
KV CACHE FULL  3 requests were recomputed
```

The thresholds were counted on a Mac Studio's own logs: Splash's record of
10,653 requests over 23 active days and oMLX's of 18,658 since August. The
cache rule fired 5 times (0.5 per 1,000 requests, never twice in a day),
each costing 20 s to 3 minutes of prompt reading; without the similar-length
condition it fired 60 times, 51 of them a prompt under half the cached one
before it. Two requests wrote at once for minutes on 5 of the 23 days, though
oMLX was set to run one request at a time; on 4 of them the overlap rule had
its minute and its pairs, and first tokens waited 2.4 to 4.6 times as long
beside another request. Requests that wrote almost wholly beside another ran
at under half their speed alone, so two at once did 0.92 to 0.97 times the
work of one. Sixteen requests waited for a model load, from 2.5 s to 82 s.
`mlxtop replay FILE` counts each finding on a recording, as it counts
slowdowns (see [Command-line options](#command-line-options)).

## Decode efficiency

Writing an answer reads the model's weights for every forward pass, so the
chip's memory bandwidth bounds generation. mlxtop estimates how much of the
chip's published peak (the figure on the runtime strip) decode reads, counted
per **verify pass**:

- **Passes per second** are the generation speed divided by the tokens a pass
  emits. With speculative decoding one pass of the model verifies a block of
  drafted tokens and emits those it accepts plus one of its own; the runtime
  reports that count. Without a draft a pass emits one token.
- **Bytes per pass** are what one pass reads, from the
  [model's facts](#model-facts): its weights, the KV cache of the context being
  decoded (KV bytes per token × the prompt and output so far) and the
  sequence's fixed state, counted once, as it is read.
- **The share** is passes per second × bytes per pass ÷ the chip's peak.

Counted per token instead, the figure is impossible: a Mac Studio (M4 Max,
32-core GPU, 410 GB/s) decoding Qwen3.8-27B at 123 tok/s with a draft that
lands 7.8 tokens a pass would read 450% of its peak. Per verify pass it reads
59% under 2k context, falling to 50% at 64k–128k, where attention work costs
time beyond the KV cache it reads. The draft's own reads are left out
(`draft excluded`): a runtime may hold the draft in another format than its
files (Splash loads a bf16 draft as 4-bit), so its bytes are not known.

It is an estimate, labelled as one and never coloured. It is shown only while
one request decodes alone on this machine and every input is known: nothing
for a remote runtime, a model partly in CPU memory, a chip whose bin mlxtop
cannot tell, a model whose bytes it does not know, an MoE model with a draft
(a pass that verifies several tokens reads the experts each of them routes
to), or a draft whose runtime does not report its tokens per pass. A share
above 100% means an input is wrong, and is not shown either.

No chip reaches its published peak, and how close it gets depends on the
chip, the quantization and the runtime (from about 40% to 95% in llama.cpp's
measurements), so mlxtop judges decode against the best it has reached on
this machine with this model in this session, while generation ran at its
usual speed: the share nine samples in ten of similar work (a context within
a factor of two) stayed under, once there are twenty. While the middle of the
last five samples is within a tenth of that best, a healthy assessment says
what would make decode faster:

```text
 ✓ Healthy · no bottleneck
   Decode is near its estimated limit: fewer bytes/token or a better draft.
```

Fewer bytes per token means a smaller quantization, a quantized KV cache, a
shorter context or a model with fewer active parameters; a better-matched
draft lands more tokens a pass. Without a draft, the line ends `or a draft
model`. Diagnostics (`d`) gives the share and the best, and with a draft what
the draft pays: its tokens per pass, and the speed this machine could not
exceed without it (one token a pass at the full peak):

```text
Decode estimate: 59% of 410 GB/s per verify pass, draft excluded; best 61%.
Draft: 7.8 tokens per pass; without it, at most an estimated 27 tok/s.
```

`--once` prints the same on `DECODE` and `DRAFT` lines beside the usual speed,
without a best, and the [session summary](#session-summary) gives decode by
context. The [JSON snapshot](#json-output) carries it as `efficiency`, and the
[Prometheus endpoint](#prometheus-endpoint) as `mlxtop_llm_decode_*`, with the
best from `mlxtop stream` and `mlxtop serve`, which watch the session.

## oMLX telemetry

mlxtop asks oMLX for its readings only when an oMLX process runs on this Mac
(the menu bar app, `omlx serve` and `python -m omlx.server` are all found),
when `MLXTOP_PROVIDER=omlx` chooses it, or when an `omx` host or port is set
in the config. Until then it sends nothing to oMLX's port, not even `/health`:
another runtime may listen there out of sight, in a container or behind a
tunnel, and SGLang answers `/health` by generating a token. An oMLX this Mac
cannot see, such as one on another machine reached through a tunnel, needs
`MLXTOP_PROVIDER=omlx` or an `omx` host or port.

The oMLX adapter checks `http://127.0.0.1:8000/health` by default, oMLX's own
default port. It discovers the host, port and optional API key from:

```text
~/.config/omlx-coding/server.env
```

Without that file, it takes the port from `OMLX_PORT`, then from `server.port`
(and `server.host`) in oMLX's `settings.json`, found in `OMLX_BASE_PATH` or by
default `~/.omlx`. Where oMLX's processes do not listen on that port, mlxtop
asks oMLX where they do (see
[Provider endpoints](#provider-endpoints)); an `omx` host or port in the config is used
as given.

oMLX's admin statistics (speeds, requests, cache) need its API key. mlxtop
takes the first it finds: `MLXTOP_PROVIDER_API_KEY`, the **API key** in
Settings (`api_key` in `config.json`), oMLX's own
`OMLX_API_KEY`, an `API_KEY=` line in `server.env`, then `auth.api_key` in
oMLX's `settings.json`. It sends the key only to a loopback address (unless
`MLXTOP_ALLOW_REMOTE_AUTH=1`) and only to an oMLX found or chosen as above;
another program answering on the port never receives it. With no key, the
Overview says `No live rates: oMLX admin key not set`, and the first time
that happens in a session mlxtop opens Settings on the API key, ready to
type (see [Settings](#settings)).

oMLX can also run with **Disable all authentication**
(`auth.skip_api_key_verification`) on a loopback bind. It then serves the
admin statistics without a login, and needs no key. Without a key, mlxtop asks
oMLX for the statistics without a credential first; if oMLX refuses, mlxtop
asks again a minute later. When a key is set but oMLX has none, the login fails
with `No API key configured`, and mlxtop then tries the statistics without a
login as well. If oMLX still asks for a login, `mlxtop doctor` says that oMLX
has no API key configured.

When the local admin API is available, values are marked `live`. If it is not,
mlxtop may use the latest structured completion record from these logs and
labels that fallback with its age:

```text
~/.omlx-coding/logs/server.log
~/.omlx-coding/logs/launchd.stdout.log
~/.omlx-coding/logs/launchd.stderr.log
```

oMLX logs a request's tokens over the time after its first token, but over
the whole request, the wait for the first token included, when it recorded no
first token: an answer that was not streamed, which on one Mac Studio was most
short requests served through Splash. That figure is no generation speed, so
the fallback shows a logged rate only when it is clearly faster than the
request's tokens over its whole time, and leaves `gen` unknown otherwise.

API credentials are sent only to loopback endpoints by default. To use an
intentionally remote oMLX endpoint, set `MLXTOP_ALLOW_REMOTE_AUTH=1` and use a
trusted, protected network path.

### oMLX serving through Splash

oMLX 0.7.1 can serve a model through [Splash](https://github.com/incoai/splash)
as an external engine: it starts `splash serve` on a private loopback port and
keeps reporting the model, requests and cache through its own admin API. mlxtop
stays on oMLX in that setup, even when the Splash engine sorts first in the
process list, and names the engine in the runtime strip and report
(`oMLX · Splash · <model>`). oMLX's own MLX memory readings (active, cache,
peak, footprint) are dropped, because the model does not live in oMLX's MLX
runtime; device facts stay.

oMLX's admin benchmark sends its requests straight to Splash, so oMLX reports
nothing active while the GPU is saturated. When the GPU is busy and oMLX
tracks no active or waiting request, the status reads **untracked** rather than
idle, the assessment says `GPU busy outside oMLX's request tracking (oMLX
benchmark on Splash?) · no live rates`, and prompt load says it is busy outside
oMLX.

oMLX starts Splash on a loopback port it picks at each start, with an API key
it generates and hands to Splash privately, and passes on none of Splash's
draft counters; Splash answers `/status` only with that key. mlxtop therefore
cannot see tokens per verify pass, draft acceptance or what held Splash's work
up for a model oMLX serves through Splash, and Diagnostics says why:

```text
Draft: tokens per verify pass unknown · oMLX keeps Splash's status private
```

A Splash run on its own reports all of them (see [Splash](#provider-endpoints)).

### Model facts

For the one model oMLX serves on this machine, mlxtop works out what the
model costs per token and per sequence, and shows it in Diagnostics (`d`):

- **Read per pass**: the weight bytes one forward pass reads, from the JSON
  header at the start of each of the model's `model*.safetensors` shards. It
  counts the decoder layers and the output head, and leaves out what a text
  token never reads: a vision tower, an MTP head and the embedding table, which
  is only a lookup (unless the model ties it to the output head). For MoE models
  it counts the experts one token uses.
- **Bits per weight** over those bytes, scales and biases included, with the
  quantization from `config.json` (`4-bit g64` for 4-bit weights with a scale
  and bias per group of 64, `4/5-bit g64` where some layers differ, `mxfp4`),
  and the parameters.
- **KV per token**: keys and values for every layer that keeps them (a
  hybrid model's linear-attention layers do not), in the format the KV cache
  is stored in: for Splash, `integrations.splash_kv_format` in oMLX's settings
  (`int8` costs a byte a value and a byte of scale per 64 values); for oMLX's
  own engine, the model's activation dtype unless its `turboquant_kv_*`
  settings quantize the cache, whose size mlxtop does not work out.
- **State per sequence**: what a sequence holds whatever its length: the
  recurrent state of linear-attention (Gated DeltaNet) layers, full sliding
  windows, and with Splash the DFlash draft's context window it keeps beside
  each state.
- **Draft**: Splash always drafts with a DFlash2 checkpoint; its size is shown
  when the draft configured in `dflash_draft_model` fits the model. On oMLX's
  own engine, the model's MTP head, a DFlash draft or a vision model's
  assistant, as its settings say; a model without settings, or no
  `model_settings.json` at all, runs on oMLX's defaults, with no draft.
- **Context** oMLX allows for the model (`/v1/models/status`) and the context
  the model was trained for, and the oMLX and Splash versions.

A Splash run on its own states its model's KV layers, heads, format and cost per
token, the state each request holds, whether it drafts and the contexts in its
`/status` memory plan, and mlxtop shows those; it names neither the bytes a pass
reads nor the parameters.

Two things set one serving of a model apart from another of the same weights,
and the identity line names both after the model (`Splash ·
unsloth/Qwen4-35B-A3B-GGUF · engram Q8_0 · loop ×3`):

- **The Engram table's type.** Qwen4's per-layer n-gram embedding
  (`per_layer_token_embd.weight`, 20.5B values) is looked up a few rows a token,
  so Splash streams it from disk, and its rows can be stored as BF16, Q8_0, Q5_1
  or IQ4_NL whatever the model's own quant: swapping the table file swaps the
  type. mlxtop reads the type from the GGUF header of the file that holds the
  table (a split model's last file), never its data, and again when the file
  changes. Diagnostics says `Engram: Q8_0 n-gram table, 20.3 GiB · streamed
  from disk, 336.5 MiB cached, 66% of answer lookups hit`, the cache and its
  hits as Splash's `/status` counts them since the engine started.
- **A loop adapter.** Looped-Qwen4's adapter (`splash serve --loop-adapter
  DIRECTORY`) runs a span of the layers more than once a token. mlxtop reads the
  folder from Splash's engine command line and the passes and layers from its
  `loop_adapter_mlx.json`: `Loop adapter: 3 passes over layers 12–27`.

Both are read only for a Splash on this machine, and the JSON snapshot carries
them as `runtime.model_facts.engram_type`, `engram_bytes`, `engram_cache_bytes`
and `loop_adapter_passes`.

The model's directory comes from oMLX's `/v1/models/status` and oMLX's version
from `/api/status`, asked once a minute and sent the same API key as the admin
login, under the same rules (the key alone, as a bearer token: no admin
session); the per-model settings come from `model_settings.json` in oMLX's base
directory. `/api/status` also names the custom kernels oMLX could not load,
which leaves the models that use them on much slower generic code, and the
models whose Neural Engine prefill was shed back to the GPU; for a model on
oMLX's own engine these lead its runtime details, in Diagnostics and the
Processes view's engine panel. mlxtop reads only
`config.json` and the shard headers, never the weights; it reads them once per
model and again only when a file changes, which it checks once a minute. A
file it cannot read leaves its facts unknown, and a remote oMLX's files are not
read at all. The JSON snapshot carries the same facts under
`runtime.model_facts`, and `mlxtop serve` writes them as metrics.

Other runtimes give what they report themselves, in the same lines: Ollama the
quantization, the context it is loaded with, and from `/api/show` the parameters,
trained context and experts (see [provider endpoints](#provider-endpoints)); LM
Studio the quantization, the context it is loaded with and the model's own; vLLM the
KV format and whether a draft is configured; SGLang the KV bytes per token, the
context it allows and whether it drafts; TensorFold whether it drafts.

For llama.cpp, the facts come from what llama-server says of itself, asked
every ten seconds through `/v1/models` and `/props`, which never wake a
sleeping server: the parameters and the size of the weights (so bits per
weight), the quantization (`Q4_K - Medium`), the context a slot allows and the
one the model was trained for, whether its slots draft speculatively, and the
build (`llama.cpp b8240-4f1e2a7`). llama.cpp reports the size of all the
weights, not what one pass reads (a mixture-of-experts model reads only a few
experts, and nothing in its API says whether a model is one), and no API gives
the KV cache's layout or format, so the bytes per pass and KV per token stay
unknown. The model's name is its alias, or the file name of the path it was
loaded from.

## MLX and Metal telemetry

MLX allocator state belongs to the serving process. When an oMLX-compatible
endpoint exposes it, mlxtop displays the three counters separately:

- **active** — bytes currently held by live MLX arrays;
- **cache** — bytes retained by MLX's allocator pool; and
- **peak** — the process-local MLX peak since the runtime reset it.

The adapter also reads oMLX device/settings metadata when available, including
the MLX device name, architecture, unified-memory size, recommended working
set, maximum buffer size, process footprint and effective Metal limit. The
current model-memory and runtime-cache figures remain separate from allocator
memory so the dashboard does not double-count them.

On Apple silicon, mlxtop uses `ioreg` at startup to identify the GPU and
count its cores. It reads utilization, Metal memory, per-process GPU time,
system power and Neural Engine activity directly from the I/O Registry
where available. It falls back to `ioreg` when a direct read fails.
Neither path needs sudo. `hw.machine` and `iogpu.wired_limit_mb` add
the architecture and explicit wired limit when the operating system exposes
them. The dashboard shows only allocator counters actually reported by the
provider; when none are available, it omits the allocator summary. The static
report retains `—` for missing fields. RSS, GPU load and model memory are never
substituted for allocator readings. mlxtop reads existing provider interfaces
and operating-system metrics; it does not patch or restart serving runtimes.

Choose **5 Settings → General → Temperature unit** and press Enter or Space
to switch between Celsius (default) and Fahrenheit. This changes the current
display and text reports. The saved key is `"temperature_unit": "fahrenheit"`.
JSON, Prometheus and recorded measurements stay in Celsius.

The Overview header grades CPU or host temperature. GPU temperature has its
own chart, and GPU memory appears in the memory panel. By default,
the CPU meter adds a segment at 45, 60, 75 and 85°C (113, 140, 167 and 185°F).
In **5 Settings → Thresholds · temperature**, edit CPU and GPU warm and hot
levels separately in your chosen unit. Keep the two levels at least 1°C
(1.8°F) apart. The file stores both levels in Celsius. Changing units leaves
them in place. The colours are a visual guide. Only independent evidence of thermal limits affects the diagnosis.
Apple silicon uses available CPU and GPU sensors from AppleSMC every five
seconds. Sensor coverage varies by chip and power state. Linux includes thermal
zones, CPU sensors under `/sys/class/hwmon` and supported GPUs. Windows uses supported GPU readings. With multiple
cards the chart shows the hottest GPU. Where sensors are unavailable the strip
falls back to the OS thermal state if known.

The thermal state on macOS is macOS's own thermal pressure level, read every
five seconds with `notifyutil -g com.apple.system.thermalpressurelevel`:
`nominal`, `moderate`, `heavy`, `trapping` or `sleeping`. From `moderate` up,
macOS is holding the Mac back for heat: the runtime strip reads
`thermal heavy`, the assessment `Thermal limit`, and a slowdown at the same
time is put down to heat (`thermal pressure heavy`) unless the level was
already that high while speed was usual. `pmset -g therm` reports no CPU speed
limit on Apple Silicon; on Intel Macs mlxtop reads its `CPU_Speed_Limit` too
(`limited 70%`). A level that could not be read shows as `thermal —`, never as
nominal. macOS can keep the level at nominal while the GPU slows for heat, so a
nominal level does not rule heat out.

The Apple GPU's own power and clock, and how busy the efficiency and
performance cores were and at what clock, come from the kernel's IOReport
channels, also without sudo: the GPU driver's energy counter, and the time
the GPU and each CPU cluster spent at each clock step, priced at the clocks
the device tree lists for those steps. mlxtop reads them through public IOKit
calls, not Apple's private IOReport library. The power is the GPU's alone, an
average since the last sample. The clock is the average while the GPU worked,
recorded once it worked a fifth of the time.

The GPU charts share a time window.

- With multiple GPUs, press `g` to compare load and memory by card.
Press `t` for power and temperature. Use `[` and `]` to see more cards.
History follows each device if the driver changes their order.

**GPU load** shows the busy share on a 0–100% scale. The bar tops and
  current percentage use your busy and saturated thresholds.
- **GPU power** shows the Apple GPU’s own watts or the combined board
  power of discrete cards. Its scale starts at zero and reaches at least
  5 W. One-row charts use solid sparklines. Taller charts use solid bars. The bottom edge shows the cards’ power cap when available.
- **GPU temperature** tracks the hottest measured GPU on a scale of
  0–100°C (32–212°F). Higher readings or thresholds extend the scale to
  the next 10°C. The reading and bar tops turn amber at 75°C (167°F) and
  red at 85°C (185°F) by default. The system reports throttling separately.
  In the compact and expanded layouts, a diamond above the bars marks
  the current temperature against the two limits. Missing readings leave
  gaps. Press Enter on power or temperature to enlarge both together.

  On Apple silicon, mlxtop checks for a GPU sensor at startup, even when
  the GPU is asleep. On other platforms, the first temperature reading opens
  the panel. It stays in place through gaps. A dash means the latest reading
  is missing. **No reading** means the whole visible window is empty.
  In a side-by-side layout with fewer than 36 columns, power
  takes priority. A GPU that reports only temperature gets a full-width gauge.
- **clock held:** the clock is not drawn. While the GPU is at least 90% busy
  and its clock is below 90% of its highest, it is held back: the power
  chart's bottom edge says `clock held 1204/1578 MHz` in red, and its bars are
  red where it was held. A lightly loaded GPU at a low clock is saving power
  and never shows it.

A chip whose clock steps do not match its table shows the power without a
clock. The
power manager's CPU, Neural Engine and memory energy counters do not update
for a process without root, so mlxtop shows no power for them.

On macOS, Processes and the static report show OS process memory. Values come
directly from `proc_pid_rusage` for the detected LLM process with the largest
RSS. They describe that one process, not the sum of all model servers; the PID
identifies the scope.

- **Footprint** is the current OS-accounted physical footprint.
- **Peak** is the OS-reported lifetime maximum footprint, including activity
  before mlxtop started.
- **Growth** is the signed change in footprint per second between consecutive
  successful samples. It starts as `—` and resets after a missing sample, PID
  change or process restart. A positive value alone is not a memory alarm.

The static report includes that process's RSS as well. Footprint, RSS and MLX
allocator memory have different accounting; they are not interchangeable or
additive. OS process readings remain available while the server is idle and do
not require provider changes, restarts or administrator access for accessible
processes. Failed OS reads omit the process summary. This collector is macOS
only; Linux retains its existing metrics.

The GPU dashboard is enabled on Linux when `nvidia-smi` detects at least one
NVIDIA GPU or the amdgpu driver exposes at least one AMD card, and on Windows
when `nvidia-smi` detects an NVIDIA GPU. macOS and systems without detected
cards use the standard Overview. Overview's **GPU
DEVICES** panel lists every detected card with its index, name,
utilization, VRAM used/total and temperature. Wider terminals add, in
order, a textual load state (from 104 columns), the card's power against its
cap (`183/450 W`, from 114), a VRAM bar (from 124), the graphics clock
against its maximum (`2520/3105 MHz`) and memory activity (`MEM BUSY`, the
share of time the card's memory was read or written; near 100% while
decoding means memory bandwidth is the limit) from 154, and the PCIe link
the card and its slot allow (`Gen4 x16`) from 184. A column appears only
when a card reports its reading, and a card without it shows `—`. Use `[` /
`]` to select a card; when the list is taller than the panel, the selected
card scrolls into view and the footer shows the visible range. At 80×24,
status, throughput, prompt sizes, GPU readings and prompt history remain
visible; historical charts return with more space. The **GPU** panel's
bottom edge adds a lone card's memory activity, and what the cards draw
together against their caps where the column has no GPU power chart, while
the edge has room.

Press `g` on Overview for the device charts, including on a single card.
Use `[` and `]` to change the selected device. Compare its load and memory
with power and temperature when available. A selected NVIDIA card also
shows the current PCIe link, memory clock and fan target where supported.
The fan target is the intended percentage, which can exceed 100%. It
does not measure rotation. Press `g` or `Esc` to restore Overview.

Power, clocks, memory activity and the link come from an `nvidia-smi
--query-gpu` call of their own, apart from the core counters and the
clock-limit reasons (`power.draw`,
`enforced.power.limit`, `clocks.sm`, `clocks.max.sm`, `utilization.memory`
and the current and maximum `pcie.link.gen` and `pcie.link.width`): a field
a driver does not know fails the whole query, and the core readings must not
go with it. It runs every five seconds and its readings are kept between,
like a Mac's power reading; a query that fails outright is tried again a
minute later. `[N/A]`, `[Not Supported]` and anything else that is not a
number read as unknown, field by field. On Linux, `nvidia-smi
--query-compute-apps` lists compute allocations for every NVIDIA card on
the same schedule. The device view ranks up to eight PIDs by memory held
on that card, even below the VRAM warning threshold. Host RSS, CPU and
name appear only for PIDs matched to the runtime list. These observations
can be several seconds old. A missing process list gives no evidence of
zero usage. On older drivers mlxtop retries the limits query without
`clocks.mem` and `fan.speed` if the extended request fails.

AMD cards are read on Linux from the amdgpu driver's sysfs files under
`/sys/class/drm/card*/device`, with no ROCm install or extra tool:
`mem_info_vram_used` and `mem_info_vram_total`, `gpu_busy_percent`,
`mem_busy_percent` (memory activity), `mem_info_gtt_used` and
`mem_info_gtt_total` (system RAM the GPU maps), the top level of
`pp_dpm_sclk`, and from the card's hwmon sensors the `edge` temperature (the
junction sensor runs hotter; edge is the closest match to the core
temperature NVIDIA reports), `power1_average` (or `power1_input`) against
`power1_cap`, and the graphics clock `freq1_input`. Names come from the
driver's `product_name` when present, otherwise from the system's `pci.ids`
(`AMD Radeon RX 9070/9070 XT/9070 GRE`). AMD cards follow NVIDIA cards in the
list and are identified as `AMD-` plus the driver's `unique_id`, or the PCI
slot when the card has none. Clock-limit reasons are not read on AMD, so the
STATE column shows load only.

A card the kernel has put to sleep (`power/runtime_status` other than
`active`), such as a hybrid laptop's idle dGPU, stays listed with its VRAM
but without any other reading. On kernels before 6.13 the busy, sensor and
clock files wake the card when read, so polling them once a second would
keep it powered and drain the battery; and while it sleeps its VRAM is moved
to GTT, which would read as its own work. VRAM counters never wake it.

An APU (Strix Halo, and the Ryzen APUs before it) has no memory of its own:
its VRAM is a BIOS carve-out of system RAM, and a model on it lives mostly in
GTT. It is recognised by a carve-out under 1 GiB, or by the northbridge
voltage sensor (`in1_label` = `vddnb`) amdgpu gives APUs alone, so a large
carve-out is recognised too. Its memory reads as the RAM it holds, carve-out
and GTT together, against the most it may hold (`RAM USED / LIMIT`, `58.4/112.5
GiB`), and the memory panel draws one pool with the GPU's part inside RAM,
never a near-empty VRAM meter. An APU is listed only on a machine without a
card of its own: beside an NVIDIA or AMD card it drives the desktop, as
before. Its power reading covers the whole chip, CPU cores included, and
amdgpu offers APUs no memory activity and, on most, no power cap.

Cards are tracked by UUID, following [NVIDIA's guidance on stable device
identity](https://docs.nvidia.com/deploy/nvidia-smi/), so identical model names remain distinct and a
selection follows the same device if driver indices change. The **GPU max**
chart and summary show the highest utilization across cards, not an average.
If any card's utilization is unavailable, the combined reading stays
unavailable while the other per-card readings remain visible. A failed poll
retains known device names but clears their counters until a successful poll.
Unsupported counters appear as `—`; idle utilization is a measured `0%`.

The v1.2 example below uses simulated readings for four NVIDIA cards. It shows
the per-card fields; the current Overview layout is described above.

![v1.2 Overview example with four simulated NVIDIA cards and per-card utilization and VRAM](screenshots/nvidia-multi-gpu.png)

VRAM is shown separately for each card; any **VRAM sum** in the summary is an
inventory total, not a shared allocation pool. `--once` lists all cards and
their UUIDs without pagination, with every reading each card gives. These
are physical-device readings. MIG instances are not broken down. Renderer/tiler splits
and core counts are Apple-only and stay unavailable. Thermals come from
`/sys/class/thermal` (plus the NVIDIA or AMD card temperature when available).

With one card, the runtime strip gives its peak memory bandwidth
when the card's name settles it. A name several cards share needs the card's
memory to tell them apart: amdgpu's `Radeon RX 9070/9070 XT/9070 GRE` is
640 GB/s with 16 GB and 432 GB/s with 12 GB, and an RTX 3080 has a figure
only as the 10 GB card. An RTX 4070 (sold with two kinds of memory), a bare
`A100` and Strix Halo, whose pci.ids name also covers a 128-bit part, show
none; neither do several cards.

## Controls

Letter keys work by position on a Cyrillic or Greek keyboard layout, such as
Ukrainian or Russian: the key marked D opens Diagnostics whether it types `d`
or `в`. Text you type, such as a process filter, keeps the letters as typed.

### Global

| Key | Action |
| --- | --- |
| `1` / `o` | Overview |
| `2` / `t` | Processes |
| `3` / `j` | Journal |
| `4` | [Advisor](#advisor) |
| `5` | Settings |
| `Tab` / `Shift-Tab` | Next / previous view, including while filtering processes |
| `Space` / `p` | Pause or resume sampling |
| `r` | Reset rates, charts, the Journal and session totals, after asking: `y` or `Enter` resets, `f` also forgets the [usual speeds kept across sessions](#usual-speeds-across-sessions) for this machine, any other key keeps everything |
| `{` / `}` | Change refresh interval (1–60 seconds) |
| `a` | Acknowledge the current critical system alarm |
| `d` | [Diagnostics](#diagnostics-and-runtime-setup): the full assessment, what else was unusual, and the runtime connection |
| `i` | [Inspect history](#inspect-history) |
| `u` | The [session summary](#session-summary) |
| `b` | [What limits this server](#what-limits-this-server): request waits, then estimated work lost and what to try. Use the arrows or Page Up/Down to scroll, Home/End to jump and Esc to close |
| `?` / `h` | Help |
| `q` / `Ctrl-C` | Quit |
| `Esc` | Close help, diagnostics, a filter or an enlarged chart; with nothing open, ask before quitting (`y`, `q` or `Enter` quits, any other key stays) |

### Inspect history

Press **`i`** to go back to a slowdown after it passes. The timeline stays
still while live sampling and alarms continue. Close and reopen to see new
samples. Live history holds up to the configured `history` limit (300 polls
by default). A paused session stays paused.

Inspect opens on the latest slowdown, stall or first-token wait. If there
is none, it prefers a critical warning, then another issue, then the newest
sample. Each issue begins when the actionable verdict changes or a different
engine or model reports an issue. The Journal groups repeated events
separately. The first confirmation can follow the start of a drop.

| Key | In Inspect |
| --- | --- |
| `←` / `→` or wheel | Move one sample |
| `↑` / `↓` | Jump to the previous or next issue |
| `PgUp` / `PgDn` | Move ten samples |
| `Home` / `End` | First or last sample |
| `Space` | Pin the selection as a reference, or unpin it |
| `f` | Test the selected model against this window in [Workload fit](#workload-fit) |
| `m` | Toggle mouse capture. Click a trace or a row in Changes to jump there |
| `Esc` / `i` | Return to the live dashboard or exit interactive replay |
| `q` / `Ctrl-C` | Quit mlxtop |

**Before** shows the last calm reading for the same engine and model ahead
of a warning. Otherwise **Previous** compares neighbouring readings.
**Max context** is the longest individual active prompt plus output at
that poll when the request sizes are known. The detector can use the
combined context of several writers.
**Usual** is the detector's estimate for comparable work. The two actual
readings can differ in request count and context. Check these before
interpreting the difference. A pin across engines, models or local and
remote sessions shows both values and hides the difference. `pp` means
percentage points. A dash is missing data.

Each column in the traces represents one poll. The triangles mark the
selection (`▼`) and warnings (`▲`). A diamond marks the reference when in
view. A low tick marks a measured zero. Missing samples and pauses
in prefill leave gaps. Widen the terminal to see more samples. Extra rows reveal changes in status and verdict.

### Diagnostics and runtime setup

Press `d` from any main view to open **Diagnostics**. During process-filter entry,
`d` remains a filter character; finish the filter first. The panel shows the full
assessment and what else was unusual when generation slowed. Local hardware findings are explicitly labeled when the selected
API is remote; they do not establish a remote inference bottleneck.
Beside the usual speed it gives the [decode efficiency](#decode-efficiency)
estimate, when one is known, and with a draft what the draft pays.

The connection section shows selection provenance, the resolved endpoint, hidden
credential status, polling ages, endpoint failures and capability sources. A
connected inventory API does not establish live throughput. Native live rates,
server averages, last completions, and client-reported usage retain their separate
meanings. A missing reading stays unavailable. Optional endpoint failures can
leave a connection partially available; legacy LM Studio fallbacks remain usable.

For a model oMLX serves on this machine, the connection section also gives the
[model's facts](#model-facts), each only when known. On a Mac Studio serving
Qwen3.8-27B through Splash:

```text
Model: 14.0 GiB read per pass · 4.69 bits per weight, 4/5-bit g64 · 26.9B parameters · draft 3.6 GiB
Context: KV 32.5 KiB per token, int8 · 152.6 MiB state per sequence · 131.1k tokens allowed of 262.1k trained
Version: oMLX 0.7.3 · Splash 1.5.0
Draft: tokens per verify pass unknown · oMLX keeps Splash's status private
```

Under the facts, how much more context fits, with its arithmetic. Tokens
left for each request = (room − margin) ÷ (KV bytes per token × requests in
flight), and no more than the context window less the most context one of
them holds. Requests in flight already hold their state, so it is not taken
off the room again; with none in flight, the next request's state is taken
off memory the machine has left, never off a runtime's plan, which keeps
state apart from its KV cache. The room
is the runtime's own where it reports it: the KV cache it has left in
tokens, or what its memory plan has left in bytes, taken as given. A runtime
that sizes its KV cache for its window when it loads a model (llama.cpp,
KoboldCpp, Jan, Ollama) has its window left whatever memory does. oMLX's own
engine, mlx-lm and mlx-serve grow the cache as tokens arrive, so their room
is what the memory panel says is left, less 1 GiB kept back for the system
and the runtime's working memory. Splash plans its memory itself and says
nothing until its plan is read. It needs the context window, the requests
in flight with the context they hold and, for a room in bytes, the KV bytes
a token costs; without any of them nothing is shown. On a Mac Studio whose
Splash plan leaves 5.02 GB for requests, two agentic contexts of 63.7k
tokens fill it:

```text
Context left: ≈1k more tokens for each of the 2 requests in flight (estimate)
By memory: 64.3 MiB left in Splash's memory plan ÷ (2 requests × 32.5 KiB a token) = 1.0k tokens each, the smaller
By window: 131.1k tokens allowed − 63.7k held = 67.4k tokens each
Held: 127.3k tokens in 2 requests: 3.9 GiB of KV cache and ≈610.5 MiB of state (305.2 MiB each), 98% of the KV cache Splash's plan has (4.0 GiB)
```

A Splash request in flight holds two state cells, so its state is counted
twice; the draft's attention cache beside them (40 MiB for Qwen3.8-27B's
DFlash2 draft) is not among the facts, so the state shown is a lower bound.

Once GPU memory reaches 90% of the GPU wired limit (`iogpu.wired_limit_mb`)
or of Metal's recommended working set, where MLX warns that generation can
be slow, the assessment here adds the advice in words: raise the limit
(`sudo sysctl iogpu.wired_limit_mb=…`) or shorten the context. It changes no
verdict and no colour; a slowdown blamed on model or Metal memory gives the
same advice as its next step.

For vLLM, SGLang and TensorFold it adds what their own counters say about
speculative decoding and the KV cache, each only when reported (see
[provider endpoints](#provider-endpoints)). On a vLLM server with a draft:

```text
Speculative decoding: 2.9 tokens per verify pass
KV cache: 41.2k tokens free · 4 requests preempted since the server started
```

For llama.cpp it adds what [llama-server](#provider-endpoints) says of its
slots, each line only while it says something: the context left for the
running request nearest its limit, a prompt being read, the slots and how
many shared a decode step, speculative decoding since the server started,
and whether the server is asleep:

```text
Context left: 1.8k tokens, for the running request nearest its limit
Reading a prompt: 12.3k tokens so far, 8.2k of them from the cache
Slots: 4 · 1.6 busy per decode step since the server started
Speculative decoding: 3.4 tokens per verify pass, 60% of drafted tokens accepted, since the server started
```

For every runtime, the readings end with what requests lost
[before their first token](#time-lost-before-the-first-token), each line
only once there is something to say:

```text
Cache misses: 1 long prompt read in full right after cached ones, ≈2m 56s of prompt reading; the last at 14:06:57, 45.0k after one of 44.0k was 98% cached
Model loads: first tokens waited 6.5s for 1 load; the longest 6.5s at 14:06:58
Two requests at once: 0.97× the work of one at a time over 3m 20s (10 pairs); first token median 6.0s when started beside another writing, 2.0s alone (10 and 23 requests)
oMLX is set to run 1 request at a time (max_concurrent_requests), yet 2 ran at once
KV cache full: 3 requests recomputed this session, the last at 14:07:00
```

The two-at-once line appears once the evidence is enough to judge, whether
or not two at once paid.

Use arrows, Page Up/Down, Home/End, or the mouse wheel to scroll. `d` or Esc closes
the panel. Tab/Shift-Tab and 1/2/3 close it and switch views. Space or `p` pauses sampling,
`a` acknowledges a critical alarm, and `q` or Ctrl-C quits. Opening the panel does
not make additional API requests or edit configuration.

```sh
mlxtop doctor
mlxtop doctor --interval 2
MLXTOP_PROVIDER=ollama mlxtop doctor
```

The doctor command uses the same report and configuration precedence. It samples
twice, honors the refresh interval, and needs no TTY. Exit code 1 means invalid
configuration, incomplete host counters, or an unusable selected primary API;
exit code 0 includes no detected runtime and partial connections with missing
optional measurements. Recorder-only collection is labeled separately and does
not claim an API connection. High pressure is reported without making the command fail.
Unlike the dashboard's tolerant startup, doctor rejects malformed configuration
and out-of-range interval/history values. `doctor` cannot be combined with `--once`.

Setup guidance explains API activation and recorder requirements. Integrate the
[client recorder](#client-reported-usage-file) in the calling client before setting
`MLXTOP_USAGE_FILE`; the environment variable alone does not record requests.
Credentials and raw API responses are excluded from the report.

![Read-only Diagnostics panel with runtime capabilities](screenshots/diagnostics.png)

On compact terminals, the assessment uses the Overview Journal preview's
space. The complete Journal remains accessible with `3`.

### Overview charts

| Control | Action |
| --- | --- |
| Arrow keys | Select a neighboring chart |
| `m` | Switch between dashboard mouse controls and terminal text selection for this session |
| Mouse click | Select the chart under the pointer |
| `+` / `-` or mouse wheel | Zoom time series together, or selected request bars, from 1× to 8× |
| `0` | Reset time-series zoom, or selected request bars, to 1× |
| `Enter` / `Esc` | Enlarge / restore the selected chart |
| Double-click / right-click | Toggle enlarged view |
| `Shift-↑` / `Shift-↓` | Inspect newer / older prompt observations |
| `Home` / `End` | Select newest / oldest prompt |
| `PgUp` / `PgDn` | Move through prompt history by ten requests |
| `[` / `]` | Select a GPU card on Linux |
| Drag a border | Resize the panels on either side of it; a corner, where a row border meets a column border, moves both |
| Double-click a border | Reset that border to its default |
| `Ctrl` or `Alt` + arrow | Widen (→), narrow (←), heighten (↓) or shorten (↑) the selected chart by one cell |
| `L` or `l` | Reset the whole layout to the default — the borders where they were dragged, and every dashboard on; shown on the footer (`L reset layout`) while the layout differs from the default |
| `x` | Hide the dashboard the selected chart is in; `X` shows every dashboard again |
| Point at a dashboard, press its `X` | Hide that dashboard; the `X` is in the panel's top-right corner while the pointer is over it |

#### Arrange the Overview

Mouse controls are on by default. If the footer says `m enable mouse`,
press `m` to restore dragging. To start in text selection mode, turn off
**Mouse capture** in Settings.

Drag between the throughput, requests, host and recent Journal rows to
change their heights. Memory and generation share a column, as do KV cache
and prefill. When the GPU has its own column, prefill also uses the
space above paging. Drag a column edge to resize the cards that share it. The divider inside **requests** moves independently. With
that card selected, `Ctrl` or `Alt` with `←` or `→` moves its divider one cell.
You can also resize stacked pairs such as KV cache and runtime disk, paging
and compression, or GPU load and GPU power.

Grab a horizontal border by the lower panel edge above it (a panel's
title row stays a click that selects it) and a vertical one by either edge.
Where a row border meets a column border, dragging moves both. A short
white handle marks the nearest free border stroke. Look for `◀▶` between
columns and `↕` between rows. Chart captions stay readable as you drag.
The footer says what a drag does there (`drag ◀▶ to resize columns ·
double-click resets`, `drag ↕ to resize rows`, or rows and columns at a
corner). It stays marked while dragged. No panel
goes below its minimum: six rows for the host row, three for prompt load,
four for throughput, three for the Journal, twenty columns for a grid column
and four rows for each stacked chart. The live and history panes keep at
least 28 and 36 columns respectively.

Where the terminal supports it, the mouse pointer also changes shape (OSC 22):
an up-down arrow over a row border, a left-right arrow over a column border,
a move cross over a corner and a hand over a chart you can click. Terminals
that implement OSC 22, such as kitty, Ghostty and foot, show it; others
ignore the request. The pointer goes back to the terminal's own when it
leaves the Overview, when an overlay opens and when mlxtop exits. If your
terminal prints stray characters instead, turn **Pointer shapes** off in
Settings (`pointer_shapes`). The resize handle works either way.

The arrangement is saved when you release a border, as shares of the screen
rather than cells, in `config.json`'s `layout` object, so it applies at any
terminal size; it comes back the next time mlxtop starts. Terminals under 32
rows keep their own compact rows. `L` puts everything back, and removes the
key from the file.

#### Show or hide a dashboard

Every dashboard is on: memory, KV cache, paging, prompt load, sessions,
generation, prefill, GPU and the recent Journal. Point at one and an `X`
appears in its top-right corner; press it and that dashboard goes. The keys
do the same: `x` hides the one the selected chart is in and `X` shows them
all again. Settings lists them under **Overview** (`panels` in `config.json`,
one key per dashboard, `false` to hide it).

The `X` is drawn only under the pointer, because a mark always there would
sit against the panel titles and read as part of them. Every panel's title
leaves the corner free for it, so each dashboard has one.

A row lays out without what is hidden: the dashboards left share its
columns, prompt load's two becoming the row's whole width when the sessions
are the only ones left. A row with none left takes no rows at all, and what
it had goes to the rows that do. The selection moves off a chart that is no
longer drawn, and the last dashboard stays: an empty Overview tells nothing.
What is kept is which dashboards are off, not where anything was, so it
applies at any terminal size and comes back next time mlxtop starts.

Time-series charts share zoom. Prompt and latency bars retain their own zoom. Zoom widens captured observations and shows a
shorter history range; it does not change the sampling interval or the values.
Expanded charts keep sampling, and Enter/Esc restores the dashboard. Hold the
terminal's selection modifier (Shift in most terminals, Option in iTerm2 and Terminal) to select text with the mouse.

### Small terminals

The charts need 72 columns and 22 rows on Mac, or 24 rows with a
discrete GPU table. At 80×24 one GPU fits in a two-line table. A Mac in
an 80×23 tmux window keeps the compact charts and omits the table.
When the cache and runtime disk charts stack, they each need five rows.

Smaller than that, mlxtop does not refuse: it shows a **digest**, one
column with the most important first, as many lines as the terminal has
rows:

```text
 ▲ Waiting for first token · C 11s
 → Fewer sessions at once shortens the wait.
 gen live 113.8 tok/s · B 56 · D 57 · prefill last 227.0 tok/s
 A 91.2k idle 23s
 B 52.0k answering 56 tok/s
 C 43.9k waiting · 11s
 D 40.3k answering 57 tok/s
 E 34.2k idle 20s
 memory 3.8 GiB for models before swapping · pressure normal
 GPU 87% · 30 W · KV cache 64% · memory not tight
 q quit · Space pause · charts from 72×22 · ? help
```

1. the verdict, and its advice where a row is left for it;
2. the speeds now, with each session's own where the runtime gives them;
3. a line per session: its letter, its context, what it is doing, and its
   speed, or, while it has not answered yet, how long its request has been
   in the server; short of rows, as many as fit and `+N more`, and with one
   row to spare `5 sessions · 1 reading · 2 answering`;
4. what memory models still have before swapping, and the pressure level;
5. the GPU's load and power, the KV cache's hit rate, and the paging
   panel's verdict;
6. from 14 rows, three-row histories of generation and GPU load (side by
   side from 60 columns), then the newest rows of the recent Journal;
7. on the last row, the keys that act there and the size the charts need,
   with the runtime and model at the right where they fit.

A line too long for the width gives up whole fields, the least telling
first, never half a word. Under 30×6 only the verdict is drawn. In the digest
`q` (and Esc, which asks first) quits, `Space` or `p` pauses and resumes, and
`i` opens Inspect. `?` lists the keys. The other views wait
for a terminal the charts fit in, since what they change could not be seen.

### Critical system alarms

Critical memory pressure, heavy paging, swap thrashing and page-in recovery
ring the terminal bell once and display a banner. File paging is heavy only
once it lasts: file pages read back at twice the critical swap rate (32 MiB/s)
while memory is tight, for three samples in a row. On a Mac that keeps 5–10%
free, one second of it is a process opening a large file and slows nothing. In Overview the banner takes
the place of the assessment, so the runtime strip's model, state and data age
stay visible. Enable the audible bell in
your terminal settings to hear it. `a` dismisses the banner for the rest of
that episode; a confirmed recovery re-arms the alarm. Missing system counters
do not count as recovery. High GPU utilization is normal workload activity
and never triggers this alarm by itself. Set `"alarms": false` in the
[configuration](#configuration) to turn the bell and banner off.

Diagnostics distinguish measured throughput drops from resource usage. When
nothing needs action and memory pressure is normal, the assessment reads
**Healthy · no bottleneck**; GPU utilization appears as evidence beside it, and
a busy GPU alone never becomes the finding. Requests in the runtime's queue
read **N requests queued**, in grey and with no step to take: a queue is the
runtime sharing its slots, and on the server this was measured on, total speed
rose with more requests at once. What a queue costs is the wait for a first
token, which becomes the finding once a request has waited ten seconds. A measured drop shows the rate
change, what else was unusual, and a short suggested check.
Linux temperature readings are shown as measurements, not inferred throttling.

### GPU findings

On Linux and Windows with NVIDIA cards, and on Linux with AMD cards, the
assessment names three GPU
problems that limit local inference. They rank below critical host memory,
swap thrashing, heavy paging and page-in recovery, and above memory stress
and host thermal limits:

| Finding | Measured from | Suggested check |
| --- | --- | --- |
| `Model partly on CPU` / `Model running on CPU` | Ollama `/api/ps`: `size` minus `size_vram` is at least 2% of the model | Smaller quantization or context; if nothing is on the GPU, the GPU driver |
| `GPU N VRAM full` | A card at 97% memory or more, held until it falls below 94% | Unload unused models or reduce context and KV cache |
| `GPU N thermal slowdown`, `power brake`, `hardware slowdown` | `nvidia-smi` clock-limit reasons on a card above 20% load | GPU cooling, power supply and cables |

Placement ranks first, then VRAM, then clocks. vLLM and SGLang reserve 90% of
VRAM by default, below the full threshold. A power cap under load is the card
running at its configured limit: the GPU panel's STATE column shows
`power cap`, but it is not a finding. Clock-limit reasons come from a separate
`nvidia-smi` query (`clocks_throttle_reasons.active`, then
`clocks_event_reasons.active` on newer drivers), so a driver without them
still shows utilization, VRAM and temperature. AMD cards report no
clock-limit reasons, so on AMD the findings are placement and VRAM only. On Windows a full card may
spill into shared system memory, which the driver does not report; the
finding says so. Offload is not reported for a remote runtime, whose
placement says nothing about local cards. An APU's memory is RAM, so it
never reads as `VRAM full`.

What else holds a card back is evidence, said in words in Diagnostics (`d`)
and under `GPU LIMIT` in `--once`, never a finding or a colour of its own:

- a busy card's clock-limit reason, with its power against the cap or its
  temperature, and its clock (`GPU 0 clocks limited by power cap · 448/450 W ·
  2010/3105 MHz`);
- a busy card's clock under two thirds of its maximum with no reason given;
- a busy card's PCIe link below what it and its slot allow (an idle card
  slows its link on purpose);
- who holds a card's memory, where that was read (`GPU 0 memory by process:
  ollama (77) 18.0 GiB · pid 912 4.0 GiB`);
- the system RAM (GTT) an AMD card with VRAM of its own holds beyond 1 GiB of
  staging buffers: a model spilling out of VRAM.

A thermal slowdown on an NVIDIA card is the thermal input the slowdown
detector judges, as a Mac's thermal state is: if generation slows while a
card is held for heat, and it was not while generation ran at its usual
speed, the slowdown's reason is `thermal limit` and the next step names that
card's cooling. While generation keeps its speed it is only listed under
`Unusual:`. A power cap is not that input: compute-heavy work such as a
prompt read beside the answer reaches it, and that work is the better
reason.

### Processes

The title shows the process count. When the filter matches multiple
processes, it also shows their combined CPU usage and RSS. On macOS a **GPU%** column
beside CPU (in the selected-process line on narrower terminals) reports each
process's share of wall time on the Metal GPU from `AGXDeviceUserClient`. A
**FOOTPRINT** column shows what the OS charges each process for, including
GPU memory. A runtime holding a 23 GiB model can show just 7 GiB of RSS.
**COMPRESSED** gives how much memory macOS holds compressed for each
process, from the reading that [names compressor spikes](#paging).
Both columns fit from 95 columns wide. Narrower tables show the details
for the selected process. The runtime's processes are the table's rows, so
its bottom edge names the programs holding the most compressed memory on the
whole machine, most first, every process of one name together:
`compressed memory · splash 557.0 MiB · python3.12 283.0 MiB · WeatherMenu
149.0 MiB`. Those are the processes a later decompression spike is likely to
be put on. Neither appears on Linux or Windows, or with `compressed_processes`
off.
Select a row to see its full command, OS state, CPU, RAM share, RSS and page-ins
per second. OS footprint/peak/growth appear only for their measured PID.

Where the table leaves six rows or more, a **footprint** chart of the
runtime's measured process sits between it and the selected process.
A line tracks the readings, with gaps for missing samples and the newest
reading on the right. A loaded model holds tens of GiB and moves
by tens of MiB, so the axis spans what the window holds, rounded outward, and
both its ends are labelled (`27.5 GiB` above `27.1 GiB`); it starts at zero
only when the window includes a load from near nothing. The lifetime peak is
a dashed line, named on the bottom edge (`┄ peak 30.5 GiB`), where the axis
reaches it. The selected process panel supplies the peak if it falls
outside the chart. Without a chart it also gives the footprint and growth.

The **engine** panel and Diagnostics (`d`) show KV occupancy, decode batch
width and nonzero outcome counts when reported. Occupancy measures how much
of the KV pool is in use. The cache hit rate measures how much prompt work
was reused. Splash keeps the latest valid batch width while idle. A fractional
batch width is an average. The outcome counts
cover the runtime or proxy’s lifetime. The energy figure covers this run.

Splash, vLLM, SGLang, Strata and Basalt can report first-token and inter-token
latency. Processes draws each available pair of percentiles as a range.
In this example, a first token usually arrives in 451 ms, while the slowest
5% take at least 4.4 seconds.

`first token  ·····●━━━━━━┥·····  p50 451 ms · p95 4.4 s`. The dot is the
median, the bar reaches the 95th percentile, and every row is on one log
scale from 1 ms to 100 s, so a long bar is a long tail and the rows compare.
For a streamed request the proxy measures the gaps between output chunks.
A chunk can carry several tokens. With concurrent streams the display uses
the median of the streams’ p50 values and the median of their p95 values.
Provider-wide model/state telemetry is labeled **RUNTIME** in the details;
it is never assigned to every process row. Remote telemetry does not imply
that a corresponding process exists on the machine running mlxtop.

| Key | Action |
| --- | --- |
| `↑` / `↓` | Select a process |
| `PgUp` / `PgDn` | Move by ten processes |
| `Home` / `End` | First or last process |
| `s` | Cycle sort: RSS, CPU, PID, name, and compressed memory where there is a COMPRESSED column |
| `f` / `/` | Enter a text filter |
| `c` | Clear the filter |

### Session summary

`u` opens what the session amounted to: how long the model was watched and
worked, [what limited it](#what-limits-this-server) ranked by cost, the
speed each cause cost, the time first tokens lost, decode by
context, where requests' time went (queue, prompt, answer) with the slowest
answers, the time the prompt cache saved, the energy per token, and the peak
memory of each model load. Two of its lines are parts of a whole and are
drawn as bars, in the sessions panel's marks and colours:
`watched 25s  ▂▂▂▂▂▂▄▄▄▄▁▁▁▁▁  reading prompts 6s · writing 4s` (the rest of
the track is idle time) and `requests 3  ·▂▂▂▂▂▂▂▄▄▄  waiting 5% · prompt 65%
· answer 30%`. The same summary, in words,
is printed when mlxtop exits, if the model did any work. Energy uses
whole-system power where macOS reports it. Otherwise, `GPU power only`
uses the Apple GPU or the combined power of all cards on Linux and Windows.
If a card lacks a reading, mlxtop skips that interval. On AMD, `APU power
only` includes the APU's CPU cores. The summary includes the latest engine
readings when available.
Energy per output token includes prompt processing and stalls. It counts
only local intervals with power readings, including any other work on the
same hardware.

A model load lasts while the runtime's live telemetry names the same model;
it ends when another model is named or the runtime goes away, and is kept
after that, the last eight loads in all. Its peak is the runtime's
footprint at its highest, the header's `LLM` figure (on
macOS it includes the GPU memory the runtime holds), with the context in
flight at that moment, so a quant that fit only before its context grew
shows:

```text
Peak memory per model load:
  Qwen3.6-27B-4bit: 21.0 GiB with 64.0k tokens of context in 2 requests
  Qwen3.8-27B-oQ4e-mtp: 26.0 GiB with 1.9k tokens of context · now
```

The time first tokens lost is what the [findings before the first
token](#time-lost-before-the-first-token) cost: the reading time of prompts
read in full after cached ones, model loads, and, once two requests at once
are found to buy nothing, how much longer requests that started beside
another waited for their first token than the median request that started
alone. A cause that cost under a second is left out, and with none the
lines are not shown:

```text
Time lost before first tokens: 3m 43s
  cache misses               2m 56s
  model loads                7s
  overlap                    40s
```

`mlxtop stream` and `mlxtop serve` give the same seconds, by cause, with
whether the overlap has been told, in the [JSON
snapshot](#json-output) (`lost_before_first_tokens`) and in
[`/metrics`](#prometheus-endpoint).

Decode by context is the [decode efficiency](#decode-efficiency) estimate
over the session, for the model being served: for each band of context with
twenty samples of usual-speed decode, the usual share of the chip's peak, the
usual speed and, with a draft, the usual tokens per pass. The bands are under
4k tokens, then by factors of four:

```text
Decode per verify pass by context (estimate, draft excluded):
  under 4k  58% of 410 GB/s · usual 123 tok/s · 7.8 tokens per pass
  64k–256k  50% of 410 GB/s · usual 52 tok/s · 4.5 tokens per pass
```

### Journal

The heading combines the active filter, event count and age of the latest
matching event. When the results span multiple screens it also shows the
visible range.

Each request the engine lists gets one row, `DONE`, written when it ends:
its number, its prompt, the share the cache held and what it wrote, then,
in a column of its own, where its time went, such as
`#9    32.8k prompt · 98% cached · 1.4k out   prompt 5s → answer 25s`.
Time it waited comes first, `waited 34s → prompt 2s → answer 2s`: the
runtime's queue, and the prompt phase while no token of the prompt was read.
mlxtop numbers requests as they arrive, `#1` onwards, and every panel names
a request by that number: prompt load's headline, the enlarged sessions
panel's list, both token rate charts and Journal. The engine's own id stays in exports.
A long prompt or answer stands out by its place. Requests are not written
as they start: prompt load and the sessions panel show them while they run.

Where the row is wide enough (about 100 columns of message), both Journals
draw two of those figures as bars beside the words:
`#9    32.8k  ████████  98% cached · 1.4k out   ▂▂▂▄▄▄▄▄▄▄▄▄▄   prompt 5s → answer 25s`.
The first bar is the prompt, the cached share green on the computed blue, as
prompt load colours it. The second is where the time went, in the sessions
panel's marks (`·` waiting, `▂` prompt, `▄` answer); its length is the
request's time against the slowest request on the page, so a slow request is
the long bar. A narrower Journal draws the time bar half as long, and a
narrow one the words alone.
Slowdowns, memory pressure, paging and engine changes keep rows of their own.

The Overview's recent Journal is for what changed. It shows every change,
but a finished request only when it stands out: it ended without an answer
or while reading its prompt, waited ten seconds or more for the model and
at least twice what the requests before it waited (where sessions share a
model most requests wait, and one row each would fill the preview), took at
least twice the median time of the requests before it (its own session's, once that
session has finished five; else every session's, once five have finished),
or ended during a slowdown. The others stay in the full Journal, and the
preview's bottom edge counts them, `6 events · 14 more requests`,
so a steady stream of ordinary requests cannot push the changes out.

A state that goes back to the one it left within 30 seconds was
flip-flopping, and the rows of that excursion leave the preview and stay in
the full Journal. That holds for each state the Journal follows: the host's
(`THERMAL LIMIT` for a few seconds, then `LLM READY` again), paging (`light`, then
`cleared`), the runtime's status (`status idle → untracked`, then back) and
the GPU's load. Any healthy host state (`LLM READY`, `GPU BUSY`, `IDLE`)
counts as a return to a healthy host. Three things still show:

- a change that holds, from the moment it happens: its row only leaves if
  the state goes back within those 30 seconds;
- a state that flip-flops and then holds: once it has held for more than 30
  seconds it is told after all, and its end is told when it comes;
- anything told in red (`HEAVY PAGING`, `MEMORY FULL`), however brief.

Getting worse is not going back: `THERMAL LIMIT`, then `MEMORY STRESS`
shows both.

A row's tag is never cut. The host states with long names are told by a
shorter tag in the Journal, in the preview and the full view alike:
`COMPRESSION` (compression active), `MEMORY FULL` (memory bottleneck: the
OS reports critical pressure), `SWAP THRASH` (swap thrashing) and `PAGE-IN`
(page-in recovery).

**A stretch of tight memory is one story.** When memory runs short the OS
raises its pressure level, the compressor works, swap moves, and the host's
state changes and changes back. The Journal tells all of it as one **memory
episode**. It begins in the sample where the OS's pressure level leaves
normal, compression turns heavy, or swap reaches its warning rate, and it
is over once none of those has held for half a minute. The Journal writes
one `MEMORY` row when it begins, with what is measured then:

```text
MEMORY  pressure watch · 2.1 GiB left for models · GPU memory 27.8 GiB, +1.2 GiB in 4m · while a 261.9k prompt is read
```

the level (or, with pressure normal, what began it: `heavy compression
120.0 MiB/s`, `swapping 2.0 MiB/s`), what models have left as the memory
panel's headline has it, what grew in the five minutes before where that is
half a gibibyte or more (GPU memory, which holds the model and its KV
cache; else the runtime's own memory), and the size of a prompt being read.
And one when it is over:

```text
MEMORY  normal again after 1m 45s · compressed 1.6 GiB · swap peak 614.4 KiB/s · splash grew 553.8 MiB, 324.0 MiB of it compressed
```

how long it lasted, what it compressed, the most swap moved, and the
processes its last compression spike moved. The rows the same stretch
writes one by one (`PRESSURE`, `PAGING`, `COMPRESSION`, `MEMORY STRESS` and
the states it passes through and returns to, `LLM READY` among them) stay
in the full Journal and out of the preview, whose bottom edge counts them
(`4 events · 9 more`). A state told in red (`MEMORY FULL`,
`HEAVY PAGING`, critical pressure) keeps its own row in the preview.
`MEMORY` rows follow the `journal.memory` setting and are among the
pressure events in the filter.

A compression or decompression spike worth telling is one `COMPRESSION`
row, written when it ends (three quiet seconds, or a minute at most): how
much moved, for how long, and the
[processes whose memory it was](#paging), such as
`decompressed 150.0 MiB in 2s · WindowServer read back 140.0 MiB` or
`compressed 1.2 GiB in 9s · Safari, Notes squeezed 390.0 MiB · splash grew
2.1 GiB`. Heavy compression is a memory episode, so its row is one of that
episode's details and its processes go on the episode's closing row; a
decompression spike is not, and its row shows in the preview. A blip of
compression (under three seconds at the warning rate and under a gibibyte)
writes no row at all. Readings that name no one say `no single process`;
with `compressed_processes` off, or nothing read before it began, the row
gives the size and time alone. There is no row when a spike starts and none
for the state the machine returns to after it, and a decompression spike
changes no state at all. The row is among the paging events in the filter.

The full Journal's filter (`f`) runs through the kinds of event, then one
filter for each session it has rows about (`session A`, `session B`), then
back to all.

| Key | Action |
| --- | --- |
| `↑` / `PgUp` / `Home` | Move toward newer events |
| `↓` / `PgDn` / `End` | Move toward older events |
| `f` / `]` | Next event filter |
| `[` | Previous event filter |

### Serving statistics

On Overview press `v` to compare the latest interval with the server's
history. This works with vLLM, SGLang, TensorFold, Strata, Basalt,
mlx-serve (including sushi) and Ollama builds exposing `/metrics`.
Enable the Prompt load panel if hidden. Press `v` again or `Esc` to return.
Before there are individual requests to chart, the prompt panel shows a
short version beside the live queue. Actual request history takes priority.
The `--once` report includes the stage table where available.

- **Poll avg** divides the increase in a histogram's sum by the increase
  in its count between matching scrapes. Idle intervals, counter resets
  and the first scrape can leave this blank.
- **p50, p95, p99** estimate the median and tails from the cumulative
  buckets exported by the server. `N` counts observations for that row.
  Token gaps can have many more observations than complete requests.
  `>1.00s` means the percentile falls above the last finite bucket, one
  second here. A dash means unavailable. Treat small samples cautiously.
- The server may expose first token, queue wait, end to end, prompt read,
  decode, token gaps, time per output token or input/output sizes.
  **Time/output** is a distribution of per-request averages. **Token gap**
  uses individual intervals. These rows can describe different requests
  and overlap. Do not add them. Token lengths are in tokens, timings in
  ms or seconds. Server aggregates cannot recover one request's timeline.
- When available, the panel separates KV occupancy from prefix reuse,
  room left, current preemptions or retractions, total preemptions and
  speculative decoding. Traces use one column per poll, newest on the
  right, for the same server and model. Missing values leave gaps.
  A remote server excludes local sensors. Press `i` to investigate a
  change in more detail.

### Advisor

**Advisor** (`4`) focuses on the active model loaded on this server, combining
its measured weight bytes, per-slot state, KV bytes per token, and this
machine's memory budget and peak bandwidth across all 17 supported engines.

**Best options** compares the selected plan with alternatives automatically.
It updates as work arrives or you change a setting. The comparison keeps
your engine and weights fixed. A starved workload and an idle server can
have the same memory use, so check both coverage columns and the margin.
Press `f` for the full comparison and Enter to inspect the first miss.
[Benchmark two plans](#verify-and-learn-from-a-comparison) to check which
performs better. With a proxy, [inspect the last turn](#agent-turns-in-advisor)
to separate time spent waiting for output from reported tool time.

For a remote engine, open Advisor on the serving machine or inspect its
recording locally. Advisor does not combine a remote model with local
memory. If no GPU budget is visible, the llama.cpp preview starts with
host RAM and suggests checking device visibility before GPU offload.
On macOS, elevated memory pressure takes priority over raising the Metal
limit. For low prefix reuse, compare time to first token on a repeated
prompt before changing cache settings.

- **Server & model banner:** shows the active model and quant, interactive
  parameter knobs (`w` quant, `c` context, `k` KV precision, `n` slots), a live
  stacked memory bar (`weights`, `state`, `KV`, and headroom left), and max
  context / slot ceilings. When connected to a live server, Context Window and
  KV Cache follow the server's configured setting until adjusted.
- **Parameter combinations:** renders a `CTX × SLOTS` fit matrix (`8k`–`512k` ×
  `1`/`2`/`4`/`8` slots) for the active model, a `weight quant impact` table
  comparing the loaded quant against 4-bit, 6-bit, 8-bit and 16-bit, and a
  `kv cache precision impact` breakdown (`FP16`, `Q8`/`int8`/`FP8`, `K8V4`,
  `Q4`/`NVFP4`) showing estimated memory saved and maximum context.
- **Engine parameters:** lists concrete flags, environment variables and values
  computed for this server across all 17 supported engines, promoting live
  bottlenecks (disk weight reads, CPU offload, memory pressure, lost prefix
  cache, thermal limits) to the top when active.

| Key | Action |
| --- | --- |
| `↑` / `↓` | Select the parameter to adjust |
| `←` / `→` | Adjust that parameter |
| `Enter` | Cycle the selected parameter |
| `[` / `]` | Switch inference engine |
| `f` | Check the current simulation against [recent demand](#workload-fit) |
| `w` | Cycle simulated weight quantization for the active model |
| `c` / `C` | Cycle target context window (`8k`–`512k`) |
| `k` | Cycle KV cache precision (`FP16`, `Q8`/`int8`/`FP8`, `K8V4`, `Q4`/`NVFP4`) |
| `n` | Cycle concurrent request slots (`1`, `2`, `4`, `8`) |
| `0` / `a` | Reset to the auto-detected live engine and loaded quant |
| `PgUp` / `PgDn` / wheel | Scroll engine parameter recommendations |

### Workload fit

In Advisor press **`f`** to answer a practical question. Would this
configuration have covered the requests you just served? The comparison
holds the current history still while live collection continues.
From [Inspect](#inspect-history), including interactive replay, press `f`
to start with the model at the cursor, its detected context and KV format
when available, and one slot. A preview never changes the server.

| Key | In Workload fit |
| --- | --- |
| `↑` / `↓` | Compare plans |
| `Enter` | Inspect the first sample exceeding the selected context or slots, or the longest request if all fit |
| `t` | Try a fitting alternative in Advisor when opened from that tab and the controls support the preset |
| `Esc` / `f` | Go back |

**DONE** counts the finished requests whose final prompt plus output fits
the context. A proxy can provide lengths only at the end. Each identified
request with known sizes counts once in the window, even if its completion
appears on several polls. Some providers estimate output from stream pieces.
Completions alone reveal no overlap, so Advisor keeps your slot target
when possible. No prompt or response text is needed.

**BUSY** counts distinct busy observations from the same uninterrupted
model and engine run. Each must fit both the longest prompt plus output
so far and the number of requests already running. The full prompt counts
during prefill. Queued work, completions and incomplete rosters add no
slots. A single active request with known context can count. Repeated
observation timestamps count once. A slow request can span many polls.

A dash means no evidence for that column. With neither measurement,
**Target only** compares the selected slot and context targets. These
results estimate capacity. They cannot predict latency, quality or speed.

**Margin** estimates the memory left after reserving the full context in
every slot, including weights, state and runtime buffers. Context beyond a
known trained ceiling fails the check even if memory fits. The maximum
context cells use the margin at the displayed maximum. A tight fit leaves
less than 12% of the budget. A plan can cover the recorded request sizes
and still be too large if every slot fills up.

With the weight choice fixed, mlxtop searches the context presets, selected
context and model cap at 1, 2, 4 and 8 slots across the modelled KV formats.
**Best fit** maximizes the lower of the two measured coverage fractions
within budget and model limits, then the higher fraction. Equal pairs favor
finished requests.
With only one measurement it optimizes that one. Ties favor a comfortable
margin. With coverage and memory class equal, a [measured preference](#verify-and-learn-from-a-comparison)
can break the tie. Otherwise Advisor favors unchanged KV format, higher KV
precision, then a smaller allocation.
**Keep KV** holds the format fixed and **12% spare** requires a comfortable
margin. **More room** frees memory at equal coverage. **Longer** and
**More slots** show what scales while holding the other dimension fixed.
Identical plans appear once. **Best (sel)** means your choice already wins.
Some engines allocate KV on demand. Estimated weights can include buffers.
Verify model support for KV formats and how the runtime shards a multi-GPU
model before using a plan.

For a reproducible example see [the comparison walkthrough](COMPARISON.md).
The saved run exceeds a 16,384-token slot by just 72 tokens on one sample.
Use Enter on that row to see the reading in context.

### Verify and learn from a comparison

Press `4`, then `f`, and pick two plans that fit. Configure each on a
different local OpenAI-compatible endpoint using the same model and
weights. Label each port with its actual context, slots and KV format.
Quote labels with spaces. mlxtop trusts these labels and leaves the
server configuration alone.

```sh
mlxtop compare ollama qwen3 11434@16384x2/Q8_0 11435@32768x4/Q8_0
```

**What runs.** The command sends synthetic prompts to two to four
loopback ports at `/v1/chat/completions`. Check the upstream route first.
A local server can forward calls elsewhere. Each plan gets four rounds
of arithmetic checks, with the endpoint order reversed each round.

**How to read the result.** Compare median wall time, including loading,
scheduling and client costs. Each answer must match the expected integer.
A failed check disqualifies that plan. A winner needs at least two
qualifying plans and a lead over 5%. Check the quality of your own tasks
before switching.

**Match recent demand.** Add `--workload` with a trusted mlxtop recording.

```sh
mlxtop compare --workload run.rec ollama qwen3 11434@16384x2/Q8_0 11435@32768x4/Q8_0
```

The four batches approximate low through peak combined prompt demand,
with up to four concurrent requests each. The test uses only lengths and
overlap. It generates fresh input with up to 8,192 words of padding per
request. Tokenization varies. Compare batch completion times within the
same test. Different workload shapes are scored separately.

**Learn from future requests.** Start the [proxy](#live-readings-through-mlxtop-proxy)
with the settings of its current upstream. Update the label each time
those settings change.

```sh
mlxtop proxy ollama --learn-plan 16384x2/Q8_0
```

- The proxy saves time to first visible output for completed local
  requests with prompt counts. Advisor groups results by engine, exact
  model name and power-of-two prompt size range.
- Each plan needs at least four observations across at least two proxy
  runs. A failed native tool or missing positive output excludes the
  plan from that comparison. HTTP errors and disconnects have separate
  counters. Compare similar workloads and cache conditions.
- Press `4` or run `mlxtop --once` to see the leading pair and the number
  of observations and runs per plan. With current weights and the same
  engine, a measured preference can break a tie in coverage and memory
  safety. Comparable live evidence can override a synthetic result.
  Stale, remote and simulated engines skip saved trials.

**Reset learning.** Delete `advisor-trials-v1.json` beside the
[usual speed baselines](#usual-speeds-across-sessions) after changing
hardware or replacing the model or runtime under the same name. The file
holds up to 2,048 rows with an engine/model fingerprint, plan, timestamp,
workload bucket or test fingerprint, latency and result. It excludes
private messages and credentials. Records older than 14 days are ignored
and pruned on the next write. The baseline setting is independent.

### Settings

Settings lists every [configuration](#configuration) option, grouped into
General, Overview, Journal, Inference server and Thresholds. Values saved
in `config.json` appear in white with their defaults alongside. Unset values
show the default once, in grey. Rates are
entered in MiB/s and stored in bytes per second.

Use **PgUp** and **PgDn** to jump between sections. **Thresholds** groups
temperature, load, cache and paging controls. Temperature edits update the
gauge, threshold labels and current temperature grade. Enter values in the unit shown next to
the cursor. If two levels conflict, Settings explains which to adjust
before it writes the file.

| Key | Action |
| --- | --- |
| `↑` / `↓` / `Home` / `End` | Select a setting |
| `PgUp` / `PgDn` | Jump to the previous or next section |
| `Enter` | Edit the value, toggle an on/off setting, or step to the next theme (`Space` too) |
| `Enter` while editing | Check and save; an invalid value is refused with the reason |
| `Esc` while editing | Cancel the edit |
| `x` / `Delete` | Reset to the default by removing the key |

**API key** accepts an access token or the inference server’s admin key.
Select the row, press Enter, paste just the token without a `Bearer` prefix,
then press Enter to save. Terminals with bracketed paste also accept a paste
directly on the selected row. Long tokens are saved in full. The field shows
dots and starts empty when you edit it again. Saving it makes
`config.json` readable by you only. `MLXTOP_PROVIDER_API_KEY` overrides it,
and the rules on where a key is sent are unchanged. The first time in a
session that the engine asks for a key mlxtop does not have, or refuses the
one in the file, mlxtop opens Settings on this field with the cursor in it:
type or paste the key and press Enter. Esc carries on without it; host
readings do not need a key.

**Host** and **Port** are optional. Leave both on auto to use server discovery.
To restore auto, edit the field, clear its contents and press Enter. Enter a
host name or IP address without a scheme, and a port from 1 to 65535.
**Endpoint URL** is also optional. When set, it takes precedence over both
fields. Settings checks the address format before saving a key. The server
checks the token on the next connection.

**Theme** sets the colours: `auto` (the default), `dark` (true-black
flat canvas with thin rounded panel borders, monochrome chrome and pastel-vivid
data hues), `light`,
`contrast` (pure black, brighter text and fuller colours), `colorblind`
(Okabe–Ito hues, so no grade relies on telling red from green) or `terminal`
(your terminal's own sixteen colours and background). Enter or Space steps to
the next; it is `"theme"` in `config.json`.

`auto` asks the terminal for its background colour when mlxtop starts and
draws `light` on a light background, `dark` otherwise. A terminal that does
not answer, and the Windows console, get `dark`; `COLORFGBG` is read when
the terminal sets it. The answer is read once, so after switching the
terminal between light and dark, restart mlxtop. A terminal that answers
nothing at all delays the start by up to a second; choose a theme by name to
skip the question.

**Keep usual speeds** keeps each model's usual generation speed by context
across sessions (see [Usual speeds across sessions](#usual-speeds-across-sessions));
off, the file is neither read nor written, and what was learned and not yet
saved is dropped.

**Overview** lists the nine dashboards, each on or off (see
[Show or hide a dashboard](#show-or-hide-a-dashboard)); turning one off
takes its panel off the Overview at once and writes `panels` to the file.

**Mouse capture** (`mouse`) enables clicks, scrolling and border drags.
Press `m` to switch temporarily to text selection and again to resume dragging.

**Pointer shapes** (`pointer_shapes`) asks the terminal to change the mouse
pointer over the Overview's borders and charts (see
[Arrange the Overview](#arrange-the-overview)); turn it off if your terminal
prints stray characters. **Name memory spikes** (`compressed_processes`,
macOS) reads each process's compressed memory to name the processes a
compressor spike moved (see [Paging](#paging)). The panel layout you drag is
saved too (`layout`), but is not a row here: `L` on the Overview resets it.

A saved change takes effect at once and is written to `config.json`, so the
next start uses it too. Keys the view doesn't know are kept. A file that
doesn't parse is shown with the error and never overwritten; fix it by hand.
Changing the refresh interval or history here replaces a value given with
`--interval` or `--history` for the rest of the session. The file is read
again each time Settings opens, so edits made by hand show up.

## Command-line options

```text
-i, --interval N   refresh interval in seconds, 1–60 (default: 1)
-n, --history N    chart/journal history, 20–3600 (default: 300)
-1, --once         print a static report and exit
--json             print the static report as one line of JSON (implies --once)
--schema N         with --json or stream: stop unless the JSON is schema N
--record FILE      append every sample to FILE, one JSON line each
-V, --version      print the installed version and exit
-h, --help         show help

mlxtop stream [--interval N]   write the JSON snapshot of every sample, one line each
mlxtop serve [--listen ADDR]   answer /metrics, /snapshot and /health on loopback
mlxtop doctor [--interval N]   diagnose the connection and readings, then exit
mlxtop proxy ENGINE [--to URL] [--listen ADDR] [--learn-plan CONTEXTxSLOTS/KV]
                               monitor client requests through a loopback proxy
mlxtop compare [--workload FILE] ENGINE MODEL PORT@CONTEXTxSLOTS/KV PORT@CONTEXTxSLOTS/KV
                               benchmark two to four configured local endpoints
mlxtop update [--rc]           install the latest release (--rc: or release candidate)
mlxtop replay FILE [--inspect] [--baselines KEPT]
                               read a recording back through the detection rules
```

`--once --json` and `mlxtop stream` are described under
[JSON output](#json-output), and `mlxtop serve` under
[Prometheus endpoint](#prometheus-endpoint).
See [proxy setup](#live-readings-through-mlxtop-proxy), [benchmarking and learning](#verify-and-learn-from-a-comparison)
and the [Mac and NVIDIA simulation flags](#simulation).

In a terminal, `mlxtop replay FILE --inspect` opens [Inspect](#inspect-history)
on the recording. It skips malformed lines and shows the count. It reads
each sample once and keeps a compact row for each valid sample. The file
can be longer than live history. No engine or network connection is needed.
Use `--baselines KEPT` to include saved speeds read-only. Both modes use
the current rules. Use plain `mlxtop replay FILE` for scripts.

Replay counts positive live rates as work. A live zero between requests,
as reported by Splash, contributes no generation or prefill sample. The
session limits panel still counts time spent waiting in the queue while
the engine reports zero.

When there are session findings, `mlxtop replay FILE` ends with
`WHAT LIMITS THIS SERVER`. Compare the same recording across builds to
check changes in the wait totals and estimates from `b`.

A recording keeps every sample as mlxtop saw it: the machine's readings and
the runtime's, request by request, each with the moment it was taken (`ts`,
milliseconds since the epoch), so a recording that runs past midnight stays
in order. `mlxtop replay FILE` runs them through today's rules and Journal
and prints how many generation and prefill samples there were, how long
generation ran, how many samples fell inside a slowdown or stall, a tally of
the reasons given, a tally of what requests lost before their first tokens,
and each finding with its time:

```text
GENERATION  7000 samples over 2h 0m · 21 in a slowdown or stall (0.3%)
PREFILL     0 samples · 0 in a slowdown (—)
REASON                      SLOW  EPISODES  PER HOUR
paging                        12         3      1.50
nothing else unusual           6         1      0.50
generation stalled             3         1      0.50
BEFORE FIRST TOKEN          ROWS  PER HOUR      LOST
cache miss                     5      2.50    9m 24s
KV cache full                  4      2.00         —
model load                     2      1.00       13s
```

For each reason, `SLOW` counts the samples inside a slowdown or stall it was
given for, `EPISODES` the slowdowns and stalls the Journal began with it, and
`PER HOUR` those episodes per hour of generation; the reason told most often
comes first. Each [finding before the first
token](#time-lost-before-the-first-token) is counted the same way: `ROWS`
counts the rows the Journal wrote of it (`CACHE MISS`, `MODEL LOAD`,
`KV CACHE FULL`, and `OVERLAP` at most once), `PER HOUR` those rows per hour
of generation, and `LOST` the time first tokens lost to it as the [session
summary](#session-summary) counts it; a full KV cache's cost is not counted
(`—`). Their rows are listed with the slowdowns, in time order; a tally
with nothing to count is left out. That count is how a change to the rules
is checked: record a
session in which the model slowed, replay it before and after the change, and
compare. A replay starts with nothing learned, as a session without kept
speeds does; `--baselines KEPT` judges it against the
[usual speeds kept](#usual-speeds-across-sessions) in the file KEPT instead,
which it reads and never writes. A recording also goes with a bug report. A recording holds the
machine's readings, hardware names, the name of the process using the most
memory, and the runtime's request ids, model names and token counts. It never
holds prompts, output or process command lines, and it is created readable by
you only. Each sample adds about 3 KB, about 10 MB an hour at the default
one-second interval; nothing limits the file's size. Recordings made by 3.3.0 do contain the command lines of runtime
processes; check one before sharing it.

For [Linux packages](linux-install.md), use your package manager for updates.

For standalone installations, `mlxtop update` downloads the release archive for this platform from GitHub,
checks it against the release's `SHA256SUMS` and the new binary's reported
version, and renames it over the running binary, so a failed update leaves the
old one in place. `--rc` also considers release candidates, which are
published as GitHub prereleases. Homebrew installs are pointed to
`brew upgrade maximpri/tap/mlxtop`, and an install in a root-owned directory, such as the
macOS package in `/usr/local/bin`, needs `sudo mlxtop update`. Restart open
sessions afterwards.

## JSON output

`mlxtop --once --json` prints the static report as one line of JSON, and
`mlxtop stream` writes the same snapshot for every sample, one line each, for
scripts, agents and other tools:

```sh
mlxtop --once --json | jq .verdict
mlxtop stream | jq -c '{ts: .ts_ms, gen: .runtime.generation.tok_per_s, verdict: .verdict.state}'
mlxtop stream -i 5 >> samples.ndjson
```

Like `--once`, `--once --json` takes two samples an interval apart, so that
rates are measured. `mlxtop stream` takes a first sample to start the rates,
then writes a line every `--interval` seconds, or at the configured interval,
as the dashboard does, until it is stopped. It ends with exit status 0 and
says nothing when whatever reads it goes away (`mlxtop stream | head -3`) and
on Ctrl-C, SIGTERM or SIGHUP. A typical line takes 3.5–5.7 KB. The size grows with
the number of requests, GPUs, sessions and findings in the snapshot.
Standard output carries only JSON; a config file that was ignored is
said on standard error.

`mlxtop stream` and [`mlxtop serve`](#prometheus-endpoint) watch the session
as the dashboard does, so their snapshots carry what only a session knows:
the best decode reached here (`efficiency.best_bandwidth_share_ratio`), the
note a healthy verdict gains near it (`verdict.next`), what first tokens
lost (`lost_before_first_tokens`), what limited the server (`limits`) and energy during local work (`run.energy`).
`--once --json` watches no session, so it has none of them.

The layout carries a `schema_version`, now 1, and is **experimental through
3.4**: until then a field may still change without a new number. After that,
fields are only added within a version, and renaming or removing one, or
changing its unit or meaning, takes a new number, so a reader should ignore
fields it does not know. `--schema N` stops mlxtop with an error that names
both numbers unless it writes schema N, so a script that pins its schema
hears about a change instead of misreading it.

Every field follows the same rules:

- Units are in the names: `_bytes` (a pass's, a token's or a sequence's where
  the name says so), `_bytes_per_s`, `_tok_per_s`, `_tokens`, `_s` (seconds),
  `_ms` (milliseconds; times are milliseconds since the Unix epoch), `_w`
  (watts) and `_celsius`. Shares are ratios from 0 to 1, named `_ratio`;
  nothing is a percentage. `relative_change` is a plain number: -0.5 is half
  as fast.
- A reading that is unknown is `null`, never 0: a counter that could not be
  read, a platform that has none, a runtime that does not report it.
- Where a figure comes from is the `source` of the object that holds it,
  which covers everything inside it: `host` (measured by mlxtop from the
  operating system), `runtime` (reported by the runtime, through its API, its
  log or a usage file) or `estimate` (mlxtop's own judgement from other
  readings: the usual speed and what is slow against it, how far below
  earlier sessions' usual this work runs, which chip this is and so its
  published bandwidth, what the model costs, how much of that bandwidth decode
  reads, how much more context fits, and what first tokens lost). A figure whose
  source is not its object's names its own beside it: the GPU memory limit,
  which can come from either side, in `limit_source`; the published bandwidth
  in `published_bandwidth_source`; KV bytes per token, which the runtime may
  report, in `kv_bytes_per_token_source`.
- Values that name a state are lowercase words joined by underscores.
- There are no process names, command lines or process ids, so a stream can
  go to another machine. Runtime and model names stay.

### Fields

| Field | Meaning |
| --- | --- |
| `schema_version` | The layout's version, 1 |
| `mlxtop_version` | The mlxtop that wrote it |
| `ts_ms` | When the sample was taken |
| `interval_s` | Seconds between samples: what rates are measured over |
| `verdict.state` | The verdict by name: `healthy`, `no_runtime` (host monitoring only, neutral), `no_bottleneck` (nothing found, but memory pressure is not reported normal), `collecting_baseline`, `counters_incomplete`, `generation_slowed`, `prefill_slowed`, `generation_stalled`, `requests_waiting` (requests in the runtime's queue with none waiting ten seconds for a first token: severity `neutral`, nothing to do), `first_token_wait` (a request has waited ten seconds or more for its first token; only with a session watching the requests, so never from `--once --json`), `weights_from_disk` (the runtime reads the model's weights from disk in half or more of its answering seconds and answers at least 15% slower in them; a session's finding too), `memory_bottleneck`, `memory_stress`, `swap_thrashing`, `heavy_paging`, `page_in_recovery`, `paging_active`, `watch_paging`, `compression_active`, `thermal_limit`, `cpu_offload`, `vram_full` or `gpu_throttled` |
| `verdict.severity` | Its icon on screen: `ok` ✓, `warning` ▲, `critical` ✖ or `neutral` ● |
| `verdict.title` | The headline, as the Overview shows it |
| `verdict.evidence` | The reading behind it |
| `verdict.context` | What else bears on it, as the static report's EVIDENCE line ends |
| `verdict.next` | The line under the headline, or `null` when there is none |
| `verdict.actionable` | `next` is a step to take (→), not a note |
| `host.source` | `host`: everything under `host` was measured from the operating system |
| `host.platform` | `macos`, `linux` or `windows` |
| `host.arch` | CPU architecture: `arm64`, `x86_64` |
| `host.chip` | The Apple chip, as its GPU is named (`Apple M4 Max`) |
| `host.gpu_cores` | The Apple GPU's cores |
| `host.ram_bytes` | All of RAM |
| `host.published_bandwidth_bytes_per_s` | The peak memory bandwidth the chip's maker publishes: the Mac's chip, or the one NVIDIA or AMD card, as the host footer shows it; `null` where mlxtop's table does not hold the chip or cannot tell its bin, and with several cards |
| `host.published_bandwidth_source` | `estimate`: which chip this is, and so its figure, is mlxtop's judgement from its name, GPU cores and memory |
| `host.memory.layout` | `unified` (the GPU's memory is RAM: Apple Silicon, DGX Spark), `dedicated` (cards with VRAM), or `null` with no GPU reading |
| `host.memory.pressure` | The operating system's memory pressure: `normal`, `warning` (shown as "watch") or `critical` |
| `host.memory.tight` | Pressure is raised, or almost no memory is free (5%; 10% while file paging is heavy), so file paging counts against the machine |
| `host.memory.available_ratio` | The share of RAM the operating system reports available |
| `host.memory.ram.used_bytes` | Wired, app and compressed memory: what the RAM meter fills |
| `host.memory.model_room_bytes` | What models can still use before macOS pages or swaps, as the memory panel's headline: free memory and file cache, or the room under the GPU limit where that is less; 0 once over the limit |
| `host.memory.ram.left_bytes` | Free memory and file cache: what RAM can still take before macOS pages or swaps |
| `host.memory.ram.wired_bytes` | Memory that cannot be paged out (on Linux, the kernel's and other memory that cannot be reclaimed) |
| `host.memory.ram.app_bytes` | Apps' memory |
| `host.memory.ram.compressed_bytes` | RAM held by compression (macOS or readable Linux compressed swap) |
| `host.memory.ram.file_cache_bytes` | File cache |
| `host.memory.ram.free_bytes` | Free memory |
| `host.memory.gpu` | The GPU's part of RAM on unified memory, else `null` |
| `host.memory.gpu.used_bytes` | What the GPU holds (Metal's in-use count) |
| `host.memory.gpu.limit_bytes` | The GPU's wired-memory limit: `iogpu.wired_limit_mb`, else Metal's recommended working set as the runtime's MLX reports it |
| `host.memory.gpu.limit_source` | `host` for the macOS setting, `runtime` for the runtime's report |
| `host.memory.gpu.left_bytes` | The room left under the limit; 0 once over it |
| `host.memory.vram` | The cards' own memory, all cards together, where they have any; else `null` |
| `host.memory.vram.used_bytes` | VRAM in use |
| `host.memory.vram.total_bytes` | All VRAM |
| `host.memory.vram.left_bytes` | VRAM left |
| `host.memory.swap.total_bytes` | Swap allocated |
| `host.memory.swap.used_bytes` | Swap in use |
| `host.memory.swap.in_bytes_per_s` | Swapped in |
| `host.memory.swap.out_bytes_per_s` | Swapped out |
| `host.memory.swap.growth_bytes_per_s` | How fast swap use grows (negative while it shrinks) |
| `host.memory.file_paging.in_bytes_per_s` | Disk reads outside swap. Linux estimates this from `pgpgin` less swap reads. macOS counts page-ins. |
| `host.memory.file_paging.out_bytes_per_s` | Disk writes outside swap. Linux estimates this from `pgpgout` less swap writes. macOS counts page-outs. |
| `host.memory.reactivated_bytes_per_s` | Inactive memory macOS brought back into use each second |
| `host.memory.compression.compress_bytes_per_s` | Memory compressed (macOS) |
| `host.memory.compression.decompress_bytes_per_s` | Memory decompressed (macOS) |
| `host.memory.compression.logical_bytes` | Uncompressed bytes held inside the memory compressor (macOS) |
| `host.gpus` | The Apple GPU of a Mac, or each NVIDIA and AMD card |
| `host.gpus[].index` | Its number |
| `host.gpus[].vendor` | `apple`, `nvidia` or `amd` |
| `host.gpus[].name` | Its name |
| `host.gpus[].busy_ratio` | How busy it is |
| `host.gpus[].renderer_ratio` | The Apple GPU's renderer, busy for this share |
| `host.gpus[].tiler_ratio` | The Apple GPU's tiler, busy for this share |
| `host.gpus[].memory_used_bytes` | A card's own memory in use |
| `host.gpus[].memory_total_bytes` | A card's own memory |
| `host.gpus[].temperature_celsius` | A card's temperature |
| `host.gpus[].power_w` | What it draws: the Apple GPU's own power since the last sample, or a card's board power |
| `host.gpus[].power_cap_w` | A discrete GPU's enforced power cap, in watts |
| `host.gpus[].memory_busy_ratio` | Share of time a discrete GPU's memory controller was busy (0 to 1) |
| `host.gpus[].clock_mhz` | Its clock: the Apple GPU's average while it worked (shown once it worked a fifth of the time), or a card's graphics clock now |
| `host.gpus[].clock_max_mhz` | Its highest clock |
| `host.gpus[].throttle` | Why the driver holds a card's clocks down: `thermal`, `power_brake`, `hardware_slowdown`, `power_cap` or `none` |
| `host.gpus[].pcie_gen` | Current PCIe link generation |
| `host.gpus[].pcie_gen_max` | Highest supported PCIe generation |
| `host.gpus[].pcie_width` | PCIe lanes in use |
| `host.gpus[].pcie_width_max` | Maximum supported lane count |
| `host.thermal.level` | macOS's thermal pressure level: `nominal`, `moderate`, `heavy`, `trapping` or `sleeping` |
| `host.thermal.limited` | macOS is holding the machine back for heat: pressure from `heavy` up, or a CPU speed limit |
| `host.thermal.cpu_speed_limit_ratio` | The share of full CPU speed macOS allows (Intel Macs) |
| `host.thermal.hottest_celsius` | The hottest temperature measured across available Apple silicon sensors, Linux thermal zones and GPUs |
| `host.system_power_w` | What the whole machine draws, where macOS reports it |
| `host.ane_active` | Apple Neural Engine power state, active or idle, when available |
| `host.cpu_clusters` | An Apple chip's CPU cores, one entry for each kind (empty elsewhere) |
| `host.cpu_clusters[].kind` | `efficiency` or `performance` |
| `host.cpu_clusters[].busy_ratio` | How busy the cores of that kind were since the last sample |
| `host.cpu_clusters[].clock_mhz` | Their average clock while busy |
| `host.cpu_clusters[].clock_max_mhz` | Their highest clock |
| `host.runtime_process.count` | The runtime's processes |
| `host.runtime_process.memory_bytes` | What the runtime holds: its largest process's footprint (GPU memory included) or the resident size of all its processes, whichever is more |
| `host.runtime_process.peak_bytes` | Its largest process's lifetime peak footprint (macOS) |
| `host.runtime_process.growth_bytes_per_s` | Growth of the largest runtime process (working set on Windows) |
| `host.runtime_process.cpu_cores` | CPU its processes use, in cores |
| `host.runtime_process.gpu_busy_ratio` | Share of the interval the largest runtime process spent on the Metal GPU. The process name and PID stay private. |
| `host.runtime_process.disk_read_bytes_per_s` | Its storage reads: a prompt cache on disk, or weights streamed from it (macOS) |
| `host.runtime_process.disk_write_bytes_per_s` | Its storage writes (macOS) |
| `host.runtime_process.disk_weights_bytes_per_s` | The part of its reads that was weights read while decoding: a model streamed from disk (macOS) |
| `host.runtime_process.disk_table_bytes_per_s` | The part of its reads that was an n-gram table the runtime streams from disk by design, never counted as weights (macOS) |
| `runtime.source` | `runtime`: everything under `runtime` is what the runtime reported |
| `runtime.provider` | The runtime: `oMLX`, `Ollama`, `llama.cpp` … |
| `runtime.engine` | The engine it serves through when that is not its own (oMLX's Splash) |
| `runtime.model` | The model it names |
| `runtime.status` | Its state in its own word: `generating`, `prefilling`, `idle` …; `null` when no runtime was found |
| `runtime.telemetry` | Where its readings came from: `live_api`, `completion_log` (the last finished request in its log) or `reported_usage` (a usage file) |
| `runtime.fresh` | Its readings are live and current |
| `runtime.observed_at_ms` | When it last answered; its age is `ts_ms` minus this |
| `runtime.connected` | Its API answered the last poll; `null` when no runtime was found to ask |
| `runtime.remote` | It runs on another machine: the `host` readings are not its own |
| `runtime.details` | Its own facts in words, as the static report's PROVIDER line |
| `runtime.model_memory_bytes` | Memory its models take |
| `runtime.model_memory_ceiling_bytes` | The most memory it lets them take |
| `runtime.model_size_bytes` | The loaded model's size: what Ollama says it allocated, or the size of a local oMLX model's weight files (its safetensors shards, or its GGUF files) |
| `runtime.model_offloaded_bytes` | The part of the model it placed outside GPU memory (Ollama) |
| `runtime.context_allowed_tokens` | The context it allows for the model |
| `runtime.kv_free_tokens` | KV-cache room it reports left, in tokens: a pool its requests share (vLLM, SGLang, Splash), or for llama.cpp the room of the running slot nearest its limit |
| `runtime.kv_free_bytes` | KV-cache room it reports left, in bytes: what Splash's memory plan has left, or SGLang's free tokens at the bytes a token costs |
| `runtime.preemptions_total` | Requests it preempted (vLLM, TensorFold), retracted (SGLang) or suspended (Splash) for want of KV cache, its own count since it started |
| `runtime.kv_occupancy_ratio` | KV-cache occupancy share reported by the runtime (0 to 1) |
| `runtime.decode_batch_width` | Latest or running-average decode batch width |
| `runtime.gpu_time_ratio` | GPU execution time as a share of wall time (0 to 1) |
| `runtime.latency` | Server- or proxy-reported tail latency percentiles (`ttft_p50_ms`, `ttft_p95_ms`, `itl_p50_ms`, `itl_p95_ms`, `queue_wait_ms`) |
| `runtime.outcomes` | Structured outcome counters (`errors_total`, `rejections_total`, `aborts_total`, `truncated_total`, `restarts_total`) |
| `runtime.outcomes.http_4xx_total` | Upstream 4xx responses the proxy saw |
| `runtime.outcomes.http_5xx_total` | Upstream 5xx responses and transport failures. Both HTTP counters are included in the proxy’s error total. |
| `runtime.model_facts` | What the model costs a pass, a token and a sequence, as mlxtop works it out from the model's own files (see [Model facts](#model-facts)); `null` when none of it is known |
| `runtime.model_facts.source` | `estimate` |
| `runtime.model_facts.weight_bytes_per_pass` | Weight bytes one forward pass reads for a token: the decoder layers and the output head; for MoE, the experts one token uses |
| `runtime.model_facts.bits_per_weight` | Bits per parameter a pass reads, scales and biases included |
| `runtime.model_facts.parameters` | The model's parameters, from its files (a GGUF's header, an MLX model's safetensors) |
| `runtime.model_facts.active_parameters` | The parameters one pass reads: for MoE, the experts one token uses; never an embedding lookup or n-gram table |
| `runtime.model_facts.kv_bytes_per_token` | KV-cache bytes one more token of context costs |
| `runtime.model_facts.kv_bytes_per_token_source` | `runtime` where the runtime reports it, `estimate` where mlxtop works it out from the model's layers |
| `runtime.model_facts.state_bytes_per_sequence` | What a sequence holds whatever its length: linear-attention state, full sliding windows, a draft's context window; 0 for a model with none |
| `runtime.model_facts.context_trained_tokens` | The context the model was trained for, as its `config.json` (else the runtime) declares it |
| `runtime.model_facts.draft_weight_bytes` | The draft's weight bytes as stored, or as the runtime holds them where it says (Splash), where speculative decoding drafts |
| `runtime.model_facts.engram_type` | The type the model's Engram table (its per-layer n-gram embedding) is stored as, from the GGUF that holds it: `Q8_0`, `IQ4_NL`, `BF16` |
| `runtime.model_facts.engram_bytes` | The Engram table's bytes |
| `runtime.model_facts.engram_cache_bytes` | Where the runtime streams the Engram table from disk: the bytes of it it keeps in memory |
| `runtime.model_facts.loop_adapter_passes` | Where a loop adapter runs a span of the model's layers more than once a token: the passes |
| `runtime.mlx` | The MLX allocator inside it, where it reports one; else `null` |
| `runtime.mlx.version` | Its MLX version |
| `runtime.mlx.active_bytes` | MLX's active memory |
| `runtime.mlx.cache_bytes` | MLX's cache |
| `runtime.mlx.peak_bytes` | MLX's peak |
| `runtime.mlx.process_footprint_bytes` | The serving process's footprint, as the runtime reports it |
| `runtime.generation.tok_per_s` | How fast the answer is written |
| `runtime.generation.basis` | What that rate is: `live` (over the last interval), `average` (the runtime's own, while it reports no live rate) or `last_request` (the last finished request's), as the screen's gen, server avg gen and last gen |
| `runtime.prefill.tok_per_s` | How fast prompts are read |
| `runtime.prefill.basis` | What that rate is, as for generation |
| `runtime.prefill.done_tokens` | Prompt tokens read so far by the prefill in flight |
| `runtime.prefill.expected_tokens` | Prompt tokens it will read |
| `runtime.requests.active` | Requests running |
| `runtime.requests.waiting` | Requests queued |
| `runtime.requests.prefilling` | Running requests reading their prompt, where the runtime lists its requests |
| `runtime.requests.generating` | Running requests writing their answer, where it lists them |
| `runtime.requests.context_tokens` | Tokens the requests writing an answer hold, prompt and output together: the context their speed is judged at |
| `runtime.requests.prompt_tokens` | The runtime's prompt token count, as the static report's TOKENS line |
| `runtime.requests.output_tokens` | Its output token count, as the TOKENS line |
| `runtime.requests.list` | Each request it lists |
| `runtime.requests.list[].id` | The id the runtime gave it |
| `runtime.requests.list[].state` | `queued`, `prefilling`, `generating` or `completed` |
| `runtime.requests.list[].prompt_tokens` | Its prompt, cached tokens included |
| `runtime.requests.list[].cached_tokens` | Prompt tokens served from cache |
| `runtime.requests.list[].prefilled_tokens` | Prompt tokens read so far, while the prompt is read |
| `runtime.requests.list[].output_tokens` | Tokens written |
| `runtime.requests.list[].tok_per_s` | Its output speed: the latest interval's while it writes, its average once completed |
| `runtime.requests.list[].first_token_ms` | Time to its first token |
| `runtime.requests.list[].idle_s` | How long it has gone without a token, where the runtime says |
| `runtime.requests.list[].reasoning_tokens` | Output tokens the engine counted as reasoning |
| `runtime.requests.list[].first_visible_token_ms` | Time until the proxy saw the first non-reasoning output chunk, including tool calls |
| `runtime.requests.list[].finish_reason` | The engine’s stop reason, such as `length` when the answer reached its token limit |
| `runtime.cache.reuse_ratio` | The share of prompt tokens served from cache since the runtime started |
| `runtime.cache.recent_reuse_ratio` | The same over the last interval |
| `runtime.cache.prefix_hit_ratio` | Prefix-cache hits |
| `runtime.cache.prompt_tokens_total` | Prompt tokens it was sent, its own total |
| `runtime.cache.cached_tokens_total` | Of those, the ones served from cache |
| `runtime.cache.ssd_used_bytes` | Its prompt cache on disk (oMLX and Splash) |
| `runtime.cache.ssd_capacity_bytes` | That cache's size |
| `runtime.cache.ssd_loads` | Blocks restored from the disk cache |
| `runtime.cache.ssd_saves` | Blocks saved to the disk cache |
| `runtime.cache.ssd_evictions` | Blocks evicted from the disk cache |
| `runtime.cache.ssd_disk_hit_tokens` | Prompt tokens the runtime served by restoring KV blocks from disk |
| `runtime.draft.acceptance_ratio` | The share of drafted tokens accepted since the last poll (speculative decoding) |
| `runtime.draft.tokens_per_pass` | Tokens one verify pass emitted since the last poll: the drafted tokens it accepted and the model's own |
| `efficiency` | Decode per verify pass against the chip's published peak, as Diagnostics gives it (see [Decode efficiency](#decode-efficiency)): only while one request decodes alone on this machine and every input is known; else `null` |
| `efficiency.source` | `estimate` |
| `efficiency.draft` | A draft proposes the tokens a pass verifies, so the share is counted per verify pass, the draft's own reads left out |
| `efficiency.verify_passes_per_s` | Verify passes a second: the generation speed over tokens per pass |
| `efficiency.tokens_per_pass` | Tokens a pass emits: the runtime's count with a draft, 1 without |
| `efficiency.bytes_per_pass` | What one pass reads: the weights, the KV cache of the context it decodes and the sequence's fixed state |
| `efficiency.bandwidth_share_ratio` | The share of the chip's published peak those passes read |
| `efficiency.best_bandwidth_share_ratio` | The best share decode has reached for similar work this session while generation kept its usual speed; `null` until there are twenty such samples, and always from `--once`, which watches no session |
| `efficiency.no_draft_ceiling_tok_per_s` | The speed this machine could not exceed without a draft: one token a pass at the chip's full peak |
| `context_left` | How much more context fits, as Diagnostics works it out (see [Diagnostics and runtime setup](#diagnostics-and-runtime-setup)): only while the runtime, its window, the requests in flight and where the room comes from are known; else `null` |
| `context_left.source` | `estimate` |
| `context_left.tokens_per_request` | Tokens each request can still add: the smaller of the two limits below |
| `context_left.requests` | The requests it is for: those in flight, or with none in flight the next one |
| `context_left.by_memory_tokens` | What memory alone leaves each request: the KV room the runtime reports in tokens, else the bytes its memory plan or the machine (less 1 GiB) has left at the KV bytes a token costs; `null` where only the window limits it: a runtime that sized its KV cache for the window when it loaded the model, or a model with no KV cache |
| `context_left.by_window_tokens` | What the context window alone leaves each request: the window less the most context one of them holds |
| `context_left.limited_by` | `memory` or `window`: the limit `tokens_per_request` is (`memory` where the two are equal) |
| `usual_speed` | The usual speed for the work being done, once there is one; else `null` |
| `usual_speed.source` | `estimate` |
| `usual_speed.phase` | `generation` or `prefill` |
| `usual_speed.tok_per_s` | What earlier samples of similar work ran at |
| `usual_speed.slow_below_tok_per_s` | Below this, this work is slow |
| `usual_speed.work` | The work it is for: `1 request · 41.0k context` |
| `usual_speed.relative_change` | This sample's speed against it as a relative change: -0.5 is half as fast, 0 the usual; in a slowdown, against the speed it fell from |
| `earlier_sessions` | Generation clearly below its [usual from earlier sessions](#usual-speeds-across-sessions) at this depth, while this session has no usual of its own for the work; else `null` |
| `earlier_sessions.source` | `estimate` |
| `earlier_sessions.below_ratio` | How far below that usual, as a share of it: 0.31 is 31% below |
| `earlier_sessions.runtime_from` | The runtime's version earlier sessions' usual was measured on (`oMLX 0.7.3`), where the finding names an update: `null` unless the version then and now are both known and differ |
| `earlier_sessions.runtime_to` | The runtime's version now (`oMLX 0.8.0`), under the same rule |
| `unusual` | What else is unusual in this sample, the most telling first: an estimate against each signal's usual value |
| `unusual[].cause` | The signal, by the names `slowdown.cause` uses |
| `unusual[].note` | It beside its usual value, in words |
| `slowdown` | The slowdown or stall under way, or `null` |
| `slowdown.source` | `estimate` |
| `slowdown.phase` | `generation` or `prefill` |
| `slowdown.stalled` | An answer has stopped producing tokens |
| `slowdown.cause` | The reason it is given: `none` (nothing else unusual), `stall`, `paging`, `compression`, `memory_pressure`, `thermal`, `metal_memory`, `queueing`, `concurrent_prefill`, `model_memory`, `disk_io`, `cpu`, `gpu_idle`, `draft_acceptance`, `kv_preemption` (the count of preempted requests rose), `kv_pressure` (high occupancy or slow compaction), `gpu_power_drop` (power fell on a busy GPU) or `earlier_sessions` (below earlier sessions' usual, with nothing else unusual) |
| `slowdown.reason` | The reason in words, with its usual value |
| `slowdown.usual_tok_per_s` | The speed it fell from |
| `slowdown.lowest_tok_per_s` | The slowest it has been |
| `slowdown.duration_s` | How long it has lasted |
| `slowdown.samples` | Its samples so far |
| `slowdown.stalled_s` | How long a stalled answer has gone without a token |
| `slowdown_ended` | Set on the one sample where a slowdown ended, else `null` |
| `slowdown_ended.source` | `estimate` |
| `slowdown_ended.phase` | `generation` or `prefill` |
| `slowdown_ended.how` | `recovered` (speed came back), `settled` (the slower speed held with nothing else unusual and is now the usual) or `finished` (the request ended while slow) |
| `slowdown_ended.duration_s` | How long it lasted |
| `slowdown_ended.lowest_tok_per_s` | The slowest it was |
| `slowdown_ended.tok_per_s` | The speed it ended at |
| `slowdown_ended.usual_tok_per_s` | The speed it had fallen from |
| `lost_before_first_tokens` | What first tokens lost this session, as the [session summary](#session-summary) counts it (see [Time lost before the first token](#time-lost-before-the-first-token)): only from `stream` and `serve`, and only while a runtime is found; else `null` |
| `lost_before_first_tokens.source` | `estimate` |
| `lost_before_first_tokens.cache_misses_s` | The reading time of long prompts read in full right after cached ones, at this machine's usual prefill speed |
| `lost_before_first_tokens.model_loads_s` | The model loads the runtime reported first tokens waiting for |
| `lost_before_first_tokens.overlap_s` | How much longer requests that started beside another writing waited for their first token than the median request that started alone; 0 until the overlap is told |
| `lost_before_first_tokens.overlap_told` | The session has told the overlap: two requests at once gained no throughput and made first tokens wait longer |
| `sessions` | The client sessions with a request in the last ten minutes, as the [sessions panel](#operator-charts) infers them (an estimate: runtimes report no session; side calls are left out). Only from `stream` and `serve`; `null` from `--once --json` |
| `sessions[].letter` | `A`, `B`, … as every panel names the session |
| `sessions[].first_seen_ms` | When its first known request began |
| `sessions[].last_active_ms` | When it last had a request in the server |
| `sessions[].requests` | How many requests it has sent |
| `sessions[].context_tokens` | Its latest prompt: the context the conversation has now |
| `sessions[].state` | `waiting` (in the runtime's queue, or in the prompt phase with no token read for five seconds), `reading_prompt`, `answering`, or `client_turn` while none of its requests is in the server |
| `sessions[].waited_s` | Seconds its requests spent waiting: in the runtime's queue, and in the prompt phase while no token was read |
| `sessions[].kind` | `agent`, `subagent` or `session`, by its client's tool set, as the sessions panel says; absent where no tool set is known (only Splash's log gives them) |
| `sessions[].tools` | The tool set its latest request named, `34·9569e382`; absent where unknown |
| `limits` | Request waits and estimated work lost this session, as [`b` lists it](#what-limits-this-server); `[]` while nothing has. Only from `stream` and `serve`; `null` from `--once --json` |
| `limits[].source` | `estimate` |
| `limits[].id` | `weights_from_disk`, `first_token_wait`, `memory_pressure`, `lost_cache`, `heat`, `slowdowns` or `sharing` |
| `limits[].lost_s` | For `first_token_wait`, cumulative seconds across requests including overlapping waits. Otherwise, estimated seconds of work lost. Findings may overlap. `null` when unknown |
| `limits[].informational` | `true` for a trade or a fact rather than something to change (`sharing`) |
| `limits[].what` | What was measured, in a sentence or two with its numbers. It names the runtime's own work only: no process names |
| `limits[].step` | The step the measurement supports |
| `run` | Measurements accumulated by `stream` or `serve`. A single snapshot returns `null`. |
| `run.energy` | Energy during local inference, or `null` before a power reading is available during work |
| `run.energy.scope` | `system` for whole-machine readings, `gpu` for board power (including integrated CPU cores on an APU), or `mixed` if the source changed |
| `run.energy.joules` | Estimated energy while reading prompts, writing answers and stalled. This includes other work on the measured hardware. |
| `run.energy.joules_per_token` | Joules divided by output tokens over the same measured intervals. Remote inference and intervals with missing power are excluded. |

## Prometheus endpoint

`mlxtop serve` samples without the dashboard and answers HTTP requests on
this machine's loopback interface, for Prometheus, Grafana, the
OpenTelemetry Collector's Prometheus receiver or a script:

```sh
mlxtop serve                                # http://127.0.0.1:10063
mlxtop serve --listen 127.0.0.1:19063 -i 2  # another port, a sample every 2 s
curl -s localhost:10063/metrics | grep tokens_per_second
curl -s localhost:10063/snapshot | jq .verdict
```

| Path | Answer |
| --- | --- |
| `/metrics` | The newest sample in Prometheus's text format (`text/plain; version=0.0.4`, which Prometheus 3 requires) |
| `/snapshot` | The newest sample's [JSON snapshot](#json-output), one line as `mlxtop stream` writes it; 503 before the first sample |
| `/health` | `ok` while sampling is current; 503 and how long there has been no sample otherwise |

Every answer comes from the newest sample, taken every `--interval` seconds
as the dashboard takes them: a request never starts a sample or waits for
one, so a runtime that hangs never holds up a scrape. Sampling is current
while the newest sample is at most three intervals old, and 5 s at least, the
dashboard's rule for NO SAMPLE. Otherwise `mlxtop_up` is 0 and no reading is
written, because Prometheus would store an old reading as the present one.
Rates (`_per_second`) cover the last interval alone, so at the default 1 s
interval a scrape every 15 s sees one second in fifteen; the runtime's
counters (`_total`) count everything.
`--record FILE` works as with the dashboard. `mlxtop serve` stops on Ctrl-C,
SIGTERM or SIGHUP, and ends with an error if sampling stops, which the log
explains.

It listens on loopback only. `--listen` takes a loopback address and a port
(`127.0.0.1:PORT`, `[::1]:PORT` or `localhost:PORT`) and refuses any other,
`0.0.0.0` included. A request must name a loopback host (`localhost`,
`127.0.0.1` or `[::1]`, with any port), so a web page whose name a DNS server
points at 127.0.0.1 (DNS rebinding) gets 403. Only GET and HEAD are answered,
one request at a time; a request head may take 8 KiB and 2 seconds at most;
and there are no CORS headers and no HTML. Any local user or process can
still read the answers, which name the runtime and its model.

To read it from another machine, forward the port over SSH from that machine
and point Prometheus at the near end:

```sh
ssh -N -L 10063:127.0.0.1:10063 you@mac-studio.local
```

```yaml
scrape_configs:
  - job_name: mlxtop
    static_configs:
      - targets: ["127.0.0.1:10063"]
```

### Metrics

Like the JSON, the names are **experimental through 3.4**. Each begins
`mlxtop_` and ends in its base unit (`_bytes`, `_seconds`, `_celsius`,
`_watts`, `_per_second`; `_ratio` is a share from 0 to 1), and the counters
end in `_total`. A reading that is unknown is left out, never written as 0.
Labels are few and bounded: `provider` and `model` on
`mlxtop_llm_model_info`, `from` and `to` on `mlxtop_llm_runtime_update_info`,
`limiter` on `mlxtop_bottleneck`, `limit` on `mlxtop_limit_lost_seconds`,
`cluster` for CPU clusters and a GPU's index in `gpu`. Labels never include a request
id or a process name. Help that begins
`Estimate:` is mlxtop's own judgement, as `source` `estimate` is in the
JSON. A runtime's speed is written under the name of its kind: measured over
the last interval, the runtime's own average, or the last finished
request's, as the screen's gen, server avg gen and last gen. To see a figure beside
the model it was measured for, join the info metric:
`mlxtop_llm_generation_tokens_per_second * on(instance) group_left(model) mlxtop_llm_model_info`.

| Metric | Type | Meaning |
| --- | --- | --- |
| `mlxtop_up` | gauge | 1 while sampling is current (the newest sample at most three intervals old, 5 s at least); 0 otherwise, and then no reading is written |
| `mlxtop_sample_age_seconds` | gauge | Seconds since the newest sample was taken |
| `mlxtop_bottleneck` | gauge | The verdict as a state set: one series for each state `verdict.state` names in the JSON, labelled `limiter`; 1 for the verdict's state, 0 for every other |
| `mlxtop_llm_model_info` | gauge | 1, labelled with the runtime found (`provider`) and the model it serves (`model`) |
| `mlxtop_llm_runtime_update_info` | gauge | Estimate: 1, while generation runs below its usual from earlier sessions, labelled with the runtime version their usual was measured on (`from`) and the one now (`to`); left out unless both are known and differ |
| `mlxtop_interval_seconds` | gauge | Seconds between samples: the span each rate is measured over |
| `mlxtop_ram_total_bytes` | gauge | All of RAM |
| `mlxtop_ram_available_ratio` | gauge | The share of RAM the operating system reports available |
| `mlxtop_memory_pressure_level` | gauge | The operating system's memory pressure: 0 normal, 1 warning, 2 critical |
| `mlxtop_memory_tight` | gauge | 1 while pressure is raised, or almost no memory is free (5%; 10% while file paging is heavy), so file paging counts against the machine |
| `mlxtop_ram_used_bytes` | gauge | Wired, app and compressed memory: what the RAM meter fills |
| `mlxtop_memory_model_room_bytes` | gauge | What models can still use before swapping: free memory and file cache, or the room under the GPU limit where that is less |
| `mlxtop_ram_left_bytes` | gauge | Free memory and file cache: what RAM can still take before swapping |
| `mlxtop_ram_wired_bytes` | gauge | Memory that cannot be paged out |
| `mlxtop_ram_app_bytes` | gauge | Apps' memory |
| `mlxtop_ram_compressed_bytes` | gauge | RAM held by compression (macOS or readable Linux compressed swap) |
| `mlxtop_ram_file_cache_bytes` | gauge | File cache |
| `mlxtop_ram_free_bytes` | gauge | Free memory |
| `mlxtop_gpu_memory_used_bytes` | gauge | What the GPU holds of RAM, where it has no memory of its own |
| `mlxtop_gpu_memory_limit_bytes` | gauge | The GPU's wired-memory limit, where it shares RAM |
| `mlxtop_gpu_memory_left_bytes` | gauge | The room left under that limit; 0 once over it |
| `mlxtop_vram_used_bytes` | gauge | The cards' own memory in use, all cards together |
| `mlxtop_vram_total_bytes` | gauge | The cards' own memory, all cards together |
| `mlxtop_vram_left_bytes` | gauge | The cards' own memory left, all cards together |
| `mlxtop_swap_total_bytes` | gauge | Swap allocated |
| `mlxtop_swap_used_bytes` | gauge | Swap in use |
| `mlxtop_swap_in_bytes_per_second` | gauge | Swapped in, over the last interval |
| `mlxtop_swap_out_bytes_per_second` | gauge | Swapped out, over the last interval |
| `mlxtop_swap_growth_bytes_per_second` | gauge | How fast swap use grows; negative while it shrinks |
| `mlxtop_file_paging_in_bytes_per_second` | gauge | Disk reads outside swap. Linux estimates this from `pgpgin` less swap reads. macOS counts page-ins. |
| `mlxtop_file_paging_out_bytes_per_second` | gauge | Disk writes outside swap. Linux estimates this from `pgpgout` less swap writes. macOS counts page-outs. |
| `mlxtop_memory_reactivated_bytes_per_second` | gauge | Inactive memory macOS brought back into use each second |
| `mlxtop_memory_compressed_bytes_per_second` | gauge | Memory compressed, over the last interval (macOS) |
| `mlxtop_memory_decompressed_bytes_per_second` | gauge | Memory decompressed, over the last interval (macOS) |
| `mlxtop_memory_compression_ratio` | gauge | Uncompressed bytes stored per byte occupied in the memory compressor (macOS or readable Linux compressed swap) |
| `mlxtop_published_bandwidth_bytes_per_second` | gauge | Estimate: the peak memory bandwidth the maker publishes for this chip (the Mac's, or the one card) |
| `mlxtop_thermal_pressure_level` | gauge | macOS's thermal pressure: 0 nominal, 1 moderate, 2 heavy, 3 trapping, 4 sleeping |
| `mlxtop_thermal_limited` | gauge | 1 while macOS holds the machine back for heat |
| `mlxtop_cpu_speed_limit_ratio` | gauge | The share of full CPU speed macOS allows (Intel Macs) |
| `mlxtop_hottest_temperature_celsius` | gauge | The hottest temperature measured across available Apple silicon sensors, Linux thermal zones and GPUs |
| `mlxtop_system_power_watts` | gauge | What the whole machine draws (macOS) |
| `mlxtop_ane_active` | gauge | 1 when the Apple Neural Engine reports active, 0 when idle |
| `mlxtop_energy_joules` | gauge | Estimated whole-system or GPU energy during local inference this run |
| `mlxtop_energy_joules_per_token` | gauge | Estimated joules per output token including prompt reads and stalls, as in `run.energy` |
| `mlxtop_limit_lost_seconds` | gauge | Estimated seconds lost to each measured cause this run, labelled by `limit` using the values in `limits[].id` |
| `mlxtop_runtime_processes` | gauge | The runtime's processes |
| `mlxtop_runtime_process_memory_bytes` | gauge | What the runtime holds: its largest process's footprint or all its processes' resident size, whichever is more |
| `mlxtop_runtime_process_peak_bytes` | gauge | Its largest process's lifetime peak footprint (macOS) |
| `mlxtop_runtime_process_growth_bytes_per_second` | gauge | Growth of the largest runtime process (working set on Windows) |
| `mlxtop_runtime_process_cpu_cores` | gauge | CPU the runtime's processes use, in cores |
| `mlxtop_runtime_process_gpu_busy_ratio` | gauge | Metal GPU time as a share of elapsed time for the largest runtime process |
| `mlxtop_runtime_process_disk_read_bytes_per_second` | gauge | The runtime's storage reads (macOS) |
| `mlxtop_runtime_process_disk_write_bytes_per_second` | gauge | The runtime's storage writes (macOS) |
| `mlxtop_runtime_process_disk_weights_bytes_per_second` | gauge | The part of the runtime's storage reads attributed to model weights |
| `mlxtop_runtime_process_disk_table_bytes_per_second` | gauge | The part of the runtime's storage reads from a streamed lookup table |
| `mlxtop_llm_up` | gauge | 1 while the runtime's API answers, 0 when it does not |
| `mlxtop_llm_remote` | gauge | 1 when the runtime runs on another machine: the host readings are not its own |
| `mlxtop_llm_telemetry_age_seconds` | gauge | How old the runtime's readings were when the sample was taken |
| `mlxtop_llm_generation_tokens_per_second` | gauge | Generation speed over the last interval |
| `mlxtop_llm_generation_average_tokens_per_second` | gauge | The runtime's own average generation speed, while it reports no live one |
| `mlxtop_llm_last_request_generation_tokens_per_second` | gauge | The last finished request's generation speed, from a completion log or a usage file |
| `mlxtop_llm_prefill_tokens_per_second` | gauge | Prompt reading speed over the last interval |
| `mlxtop_llm_prefill_average_tokens_per_second` | gauge | The runtime's own average prompt reading speed, while it reports no live one |
| `mlxtop_llm_last_request_prefill_tokens_per_second` | gauge | The last finished request's prompt reading speed |
| `mlxtop_llm_prefill_done_tokens` | gauge | Prompt tokens the prefill in flight has read |
| `mlxtop_llm_prefill_expected_tokens` | gauge | Prompt tokens the prefill in flight will read |
| `mlxtop_llm_requests_active` | gauge | Requests running |
| `mlxtop_llm_requests_waiting` | gauge | Requests queued |
| `mlxtop_sessions_active` | gauge | Estimate: client sessions with a request in the last ten minutes (from `stream`'s and `serve`'s session) |
| `mlxtop_sessions_running` | gauge | Estimate: client sessions with a request in the runtime now |
| `mlxtop_llm_requests_prefilling` | gauge | Running requests reading their prompt, where the runtime lists its requests |
| `mlxtop_llm_requests_generating` | gauge | Running requests writing their answer, where the runtime lists its requests |
| `mlxtop_llm_context_tokens` | gauge | Tokens the requests writing an answer hold, prompt and output together |
| `mlxtop_llm_model_memory_bytes` | gauge | Memory the runtime's models take |
| `mlxtop_llm_model_memory_ceiling_bytes` | gauge | The most memory the runtime lets its models take |
| `mlxtop_llm_model_size_bytes` | gauge | The loaded model's size: what Ollama allocated, or a local oMLX model's weight files |
| `mlxtop_llm_model_offloaded_bytes` | gauge | The part of the model placed outside GPU memory (Ollama) |
| `mlxtop_llm_context_allowed_tokens` | gauge | The context the runtime allows for the model |
| `mlxtop_llm_kv_free_tokens` | gauge | KV-cache room the runtime reports left, in tokens: a pool its requests share, or llama.cpp's running slot nearest its limit |
| `mlxtop_llm_kv_free_bytes` | gauge | KV-cache room the runtime reports left, in bytes: Splash's memory plan, or SGLang's free tokens at its bytes a token |
| `mlxtop_llm_preemptions_total` | counter | Requests the runtime preempted, retracted or suspended for want of KV cache, by its own count since it started |
| `mlxtop_llm_kv_occupancy_ratio` | gauge | KV-cache occupancy share reported by the runtime (0 to 1) |
| `mlxtop_llm_decode_batch_width` | gauge | Latest or running-average decode batch width |
| `mlxtop_llm_gpu_time_ratio` | gauge | GPU execution time as a share of wall time (0 to 1) |
| `mlxtop_llm_ttft_p50_seconds` | gauge | Median time to first token reported by the runtime or proxy |
| `mlxtop_llm_ttft_p95_seconds` | gauge | 95th percentile time to first token reported by the runtime or proxy |
| `mlxtop_llm_itl_p50_seconds` | gauge | Median inter-token latency reported by the runtime or proxy |
| `mlxtop_llm_itl_p95_seconds` | gauge | 95th percentile inter-token latency reported by the runtime or proxy |
| `mlxtop_llm_queue_wait_seconds` | gauge | Mean request queue wait over the last interval |
| `mlxtop_llm_requests_errors_total` | counter | Failed requests reported by the runtime or proxy |
| `mlxtop_llm_requests_http_4xx_total` | counter | Upstream 4xx responses the proxy saw |
| `mlxtop_llm_requests_http_5xx_total` | counter | Upstream 5xx responses and transport failures the proxy saw |
| `mlxtop_llm_requests_rejected_total` | counter | Requests refused admission by the runtime |
| `mlxtop_llm_requests_aborted_total` | counter | Requests cancelled or disconnected before completion |
| `mlxtop_llm_requests_truncated_total` | counter | Requests stopped at the token limit (`length` or `max_tokens`) |
| `mlxtop_llm_restarts_total` | counter | Engine restarts reported by the runtime |
| `mlxtop_llm_weight_bytes_per_pass` | gauge | Estimate: weight bytes one forward pass reads for a token |
| `mlxtop_llm_bits_per_weight` | gauge | Estimate: bits per parameter a pass reads, scales and biases included |
| `mlxtop_llm_kv_bytes_per_token` | gauge | KV-cache bytes one more token of context costs: the runtime's figure where it reports one, else an estimate from the model's layers |
| `mlxtop_llm_state_bytes_per_sequence` | gauge | Estimate: what a sequence holds whatever its length (linear-attention state, sliding windows, a draft's window) |
| `mlxtop_llm_context_trained_tokens` | gauge | Estimate: the context the model was trained for, as its config.json declares it |
| `mlxtop_llm_draft_weight_bytes` | gauge | Estimate: the draft model's weight bytes as stored, where speculative decoding drafts |
| `mlxtop_llm_mlx_active_bytes` | gauge | MLX's active memory in the runtime |
| `mlxtop_llm_mlx_cache_bytes` | gauge | MLX's cache |
| `mlxtop_llm_mlx_peak_bytes` | gauge | MLX's peak memory |
| `mlxtop_llm_mlx_process_footprint_bytes` | gauge | The serving process's footprint, as the runtime reports it |
| `mlxtop_llm_cache_reuse_ratio` | gauge | The share of prompt tokens served from cache since the runtime started |
| `mlxtop_llm_cache_recent_reuse_ratio` | gauge | The share of prompt tokens served from cache over the last interval |
| `mlxtop_llm_prefix_cache_hit_ratio` | gauge | Prefix-cache hits |
| `mlxtop_llm_prompt_tokens_total` | counter | Prompt tokens the runtime was sent, by its own count since it started |
| `mlxtop_llm_cached_prompt_tokens_total` | counter | Of those, the ones served from its cache |
| `mlxtop_llm_ssd_cache_used_bytes` | gauge | The runtime's prompt cache on disk (oMLX and Splash) |
| `mlxtop_llm_ssd_cache_capacity_bytes` | gauge | The size of that cache |
| `mlxtop_llm_ssd_cache_loads_total` | counter | Blocks restored from the runtime's disk cache |
| `mlxtop_llm_ssd_cache_saves_total` | counter | Blocks written to the runtime's disk cache |
| `mlxtop_llm_ssd_cache_evictions_total` | counter | Blocks evicted from the runtime's disk cache |
| `mlxtop_llm_ssd_cache_disk_hit_tokens_total` | counter | Prompt tokens served by restoring KV blocks from disk |
| `mlxtop_llm_draft_acceptance_ratio` | gauge | The share of drafted tokens accepted since the last poll (speculative decoding) |
| `mlxtop_llm_tokens_per_verify_pass` | gauge | Tokens one verify pass emitted since the last poll: the drafted tokens accepted and the model's own (speculative decoding) |
| `mlxtop_llm_decode_verify_passes_per_second` | gauge | Estimate: verify passes a second while one request decodes alone: generation speed over tokens per pass |
| `mlxtop_llm_decode_bytes_per_pass` | gauge | Estimate: what one decode pass reads: the weights, the KV cache of its context and the sequence's state |
| `mlxtop_llm_decode_bandwidth_share_ratio` | gauge | Estimate: the share of the chip's published peak bandwidth decode reads, per verify pass where a draft runs (its own reads left out) |
| `mlxtop_llm_decode_best_bandwidth_share_ratio` | gauge | Estimate: the best share decode has reached for similar work this session, while generation kept its usual speed |
| `mlxtop_llm_decode_no_draft_ceiling_tokens_per_second` | gauge | Estimate: the generation speed this machine could not exceed without a draft: one token a pass at the chip's full peak |
| `mlxtop_llm_context_left_tokens` | gauge | Estimate: tokens each request in flight can still add, or the next with none in flight: the smaller of what memory and the context window allow |
| `mlxtop_llm_context_left_requests` | gauge | Estimate: the requests that context is for: those in flight, or 1 for the next |
| `mlxtop_llm_context_left_by_memory_tokens` | gauge | Estimate: what memory alone leaves each request; left out where only the context window limits it |
| `mlxtop_llm_context_left_by_window_tokens` | gauge | Estimate: what the context window alone leaves each request: the window less the most context one holds |
| `mlxtop_llm_usual_generation_tokens_per_second` | gauge | Estimate: the speed earlier samples of similar generation ran at |
| `mlxtop_llm_generation_slow_below_tokens_per_second` | gauge | Estimate: below this speed, this generation is slow |
| `mlxtop_llm_usual_prefill_tokens_per_second` | gauge | Estimate: the speed earlier samples of similar prompt reading ran at |
| `mlxtop_llm_prefill_slow_below_tokens_per_second` | gauge | Estimate: below this speed, this prompt reading is slow |
| `mlxtop_llm_below_earlier_sessions_ratio` | gauge | Estimate: how far generation runs below its usual from earlier sessions at this depth, as a share of it, while this session has no usual of its own for the work |
| `mlxtop_llm_slowdown_seconds` | gauge | Estimate: how long the slowdown under way has lasted |
| `mlxtop_llm_stall_seconds` | gauge | Estimate: how long a stalled answer has gone without a token |
| `mlxtop_llm_first_tokens_lost_to_cache_misses_seconds` | gauge | Estimate: seconds first tokens lost this session to long prompts read in full right after cached ones, at the usual prefill speed |
| `mlxtop_llm_first_tokens_lost_to_model_loads_seconds` | gauge | Estimate: seconds first tokens waited this session for model loads the runtime reported |
| `mlxtop_llm_first_tokens_lost_to_overlap_seconds` | gauge | Estimate: seconds requests that started beside another writing waited for their first token beyond the median of those that started alone, once the overlap is told; 0 until then |
| `mlxtop_llm_overlap_told` | gauge | Estimate: 1 once this session found that two requests at once gained no throughput and made first tokens wait longer; 0 until then |

Each GPU (the Apple GPU of a Mac, or each NVIDIA and AMD card) is labelled
with its index, `gpu`:

| Metric | Type | Meaning |
| --- | --- | --- |
| `mlxtop_gpu_busy_ratio` | gauge | How busy the GPU is |
| `mlxtop_gpu_renderer_busy_ratio` | gauge | How busy the Apple GPU's renderer is |
| `mlxtop_gpu_tiler_busy_ratio` | gauge | How busy the Apple GPU's tiler is |
| `mlxtop_gpu_vram_used_bytes` | gauge | A card's own memory in use |
| `mlxtop_gpu_vram_total_bytes` | gauge | A card's own memory |
| `mlxtop_gpu_temperature_celsius` | gauge | A card's temperature |
| `mlxtop_gpu_power_watts` | gauge | What a GPU draws |
| `mlxtop_gpu_power_cap_watts` | gauge | A discrete GPU's enforced power cap |
| `mlxtop_gpu_memory_busy_ratio` | gauge | The share of time a discrete GPU's memory controller was busy (0 to 1) |
| `mlxtop_gpu_clock_hertz` | gauge | A GPU's clock: the Apple GPU's average while busy, a card's now |
| `mlxtop_gpu_clock_max_hertz` | gauge | A GPU's highest clock |
| `mlxtop_gpu_pcie_generation` | gauge | Current PCIe link generation |
| `mlxtop_gpu_pcie_generation_max` | gauge | Highest supported PCIe generation |
| `mlxtop_gpu_pcie_width` | gauge | PCIe lanes in use |
| `mlxtop_gpu_pcie_width_max` | gauge | Maximum supported lane count |
| `mlxtop_gpu_throttled` | gauge | 1 while the driver holds a card's clocks down: heat, power brake, hardware slowdown or power cap |

On an Apple chip, each kind of CPU core is labelled `cluster`, `efficiency`
or `performance`:

| Metric | Type | Meaning |
| --- | --- | --- |
| `mlxtop_cpu_cluster_busy_ratio` | gauge | How busy an Apple chip's efficiency or performance cores were |
| `mlxtop_cpu_cluster_clock_hertz` | gauge | Their average clock while busy |
| `mlxtop_cpu_cluster_clock_max_hertz` | gauge | Their highest clock |

## Configuration

Press `5` to edit these options in [Settings](#settings), or create
`~/.config/mlxtop/config.json` by hand. All fields are optional, and anything
you leave out keeps its built-in default.

```json
{
  "interval": 2,
  "history": 500,
  "provider": {
    "engine": "auto",
    "url": "http://127.0.0.1:8000",
    "host": "127.0.0.1",
    "port": 8000,
    "allow_remote_auth": false
  },
  "cpu_temp_warm_c": 75,
  "cpu_temp_hot_c": 85,
  "gpu_temp_warm_c": 75,
  "gpu_temp_hot_c": 85,
  "cpu_warn_load": 75,
  "cpu_critical_load": 90,
  "gpu_memory_warn": 90,
  "gpu_memory_critical": 97,
  "cache_low_percent": 20,
  "cache_good_percent": 50,
  "cache_graded_prompt": 4096,
  "paging_active_rate": 4194304,
  "tight_free_percent": 10,
  "file_thrash_samples": 3,
  "memory_warn_load": 70,
  "memory_critical_load": 85,
  "gpu_warn_load": 75,
  "gpu_critical_load": 90,
  "gpu_warn_exit": 70,
  "swap_warn_rate": 1048576,
  "swap_critical_rate": 16777216,
  "swap_warn_exit": 2097152,
  "compression_warn_rate": 67108864,
  "compression_warn_exit": 33554432,
  "journal": {
    "gpu": false
  }
}
```

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `api_key` | string | unset | Key sent to the monitored inference engine when it asks for one; `MLXTOP_PROVIDER_API_KEY` overrides it. Keep the file readable by you only (Settings does) |
| `interval` | integer | 1 | Refresh interval in seconds (1–60) |
| `history` | integer | 300 | Chart/journal history size (20–3600) |
| `provider.engine` | string | "auto" | Monitored engine (`auto`, or any of the 17 supported engines); `MLXTOP_PROVIDER` overrides it |
| `provider.url` | string | unset | Full `http://` or `https://` root URL for any local or remote server; overrides `provider.host` and `provider.port`; `MLXTOP_PROVIDER_URL` overrides it |
| `provider.host` | string | unset | Server host name or IP for any local or remote engine |
| `provider.port` | integer | unset | Server port (1–65535) for any supported engine; `MLXTOP_PROVIDER_PORT` overrides it |
| `provider.allow_remote_auth` | boolean | false | `true` opts in to sending `api_key` to a non-loopback (remote) host; `MLXTOP_ALLOW_REMOTE_AUTH=1` overrides it |
| `omx.host` | string | "127.0.0.1" | Legacy oMLX-only server host (honoured when `provider` is unset) |
| `omx.port` | integer | 8000 | Legacy oMLX-only server port (honoured when `provider` is unset) |
| `cpu_temp_warm_c` | number | 75 | CPU or host temperature in °C that turns the meter amber |
| `cpu_temp_hot_c` | number | 85 | CPU or host temperature in °C that turns the meter red |
| `gpu_temp_warm_c` | number | 75 | GPU temperature in °C that turns the marker amber |
| `gpu_temp_hot_c` | number | 85 | GPU temperature in °C that turns the marker red |
| `cpu_warn_load` | integer | 75 | Runtime share of all logical CPUs (%) that turns the meter amber |
| `cpu_critical_load` | integer | 90 | Runtime share of all logical CPUs (%) that turns the meter red |
| `gpu_memory_warn` | integer | 90 | GPU memory in use (%) that turns the reading amber |
| `gpu_memory_critical` | integer | 97 | GPU memory in use (%) that turns the reading red |
| `cache_low_percent` | integer | 20 | Reuse below this percentage is red |
| `cache_good_percent` | integer | 50 | Reuse at or above this percentage is green |
| `cache_graded_prompt` | integer | 4096 | Minimum prompt length in tokens for a graded Requests cache label. New conversations stay neutral |
| `paging_active_rate` | integer | 4 MiB/s | Swap traffic that enters active paging, stored in bytes per second |
| `tight_free_percent` | integer | 10 | Low available memory (%). Under normal pressure, also require heavy file traffic unless availability falls to half this level |
| `file_thrash_samples` | integer | 3 | Consecutive heavy file reads under memory pressure before reporting heavy paging (1–255 samples) |
| `memory_warn_load` | integer | 70 | Unavailable-memory threshold (%) for derived Linux pressure; macOS uses native pressure |
| `memory_critical_load` | integer | 85 | Critical unavailable-memory threshold (%) for derived Linux pressure; macOS uses native pressure |
| `gpu_warn_load` | integer | 75 | GPU load (%) that turns "GPU BUSY" on, shown in orange |
| `gpu_critical_load` | integer | 90 | GPU load (%) reported as "saturated" and shown in red; the Journal clears saturation 10 points lower; never an alarm by itself |
| `gpu_warn_exit` | integer | 70 | GPU load (%) below which "GPU BUSY" clears |
| `swap_warn_rate` | integer | 1 MiB/s | Swap churn that counts as light paging |
| `swap_critical_rate` | integer | 16 MiB/s | Swap rate that counts as thrashing (in and out); a swap bar is red from this rate |
| `swap_warn_exit` | integer | 2 MiB/s | Swap churn below which "PAGING ACTIVE" clears |
| `compression_warn_rate` | integer | 64 MiB/s | Compression (pages being compressed) that is heavy, and raises "COMPRESSION ACTIVE", once it has held for three seconds (or a spike has compressed 1 GiB); decompression that reaches it is told in the paging title and the Journal |
| `compression_warn_exit` | integer | 32 MiB/s | Compression below which it clears |
| `compressed_processes` | boolean | true | On macOS, use `top` for the COMPRESSED column and [identify processes during compression spikes](#paging). Check every 5 s, every 30 s at idle and about once a second during a spike. Set to `false` to skip `top` and report spike sizes only. |
| `alarms` | boolean | true | `false` turns off the critical-condition bell and banner; charts, the assessment and the Journal still show the condition |
| `mouse` | boolean | true | Capture clicks, scrolling and border drags. Set to `false` for native text selection at startup |
| `pointer_shapes` | boolean | true | Ask the terminal to change the mouse pointer's shape over the Overview's borders and charts (OSC 22); `false` never asks. See [Arrange the Overview](#arrange-the-overview) |
| `layout` | object | unset | The Overview's arrangement, written when you drag a border and removed by `L`: `rows` (four shares: host, requests, throughput, Journal), `columns` (three shares), `gpu_split`, `cache_split` and `paging_split` (upper chart share), and `requests_split` (live pane share). Shares need not sum to 1; a malformed part is ignored. Not shown in Settings |
| `baselines` | boolean | true | `false` keeps no [usual speeds across sessions](#usual-speeds-across-sessions): the file is neither read nor written |
| `journal.prompts` | boolean | true | Record a row for each finished request: prompt, cached share, output and where its time went |
| `journal.llm` | boolean | true | Record model, status, telemetry and request start/finish changes |
| `journal.queue` | boolean | true | Record requests starting to wait and the queue clearing, and waits of ten seconds or more for a first token starting and ending (`FIRST TOKEN`) |
| `journal.memory` | boolean | true | Record memory pressure changes; a move to critical pressure is always recorded |
| `journal.paging` | boolean | true | Record light paging starting and clearing |
| `journal.gpu` | boolean | true | Record GPU BUSY, saturated and eased changes |
| `journal.thermal` | boolean | true | Record thermal warning changes |

Rates are bytes per second; loads are percentages. A `journal` toggle set to
`false` stops new rows of that kind. System rows, assessment findings
(such as HEAVY PAGING, GPU THROTTLED or VRAM FULL) and a move to critical
memory pressure are always recorded.

### Precedence

- **CLI arguments override config file values.** `--interval` and `--history` win
  over `interval` and `history`.
- **Explicit endpoint settings override discovery.** Environment variables
  (`MLXTOP_PROVIDER*`) override `provider.*` in `config.json`, which overrides
  legacy `omx.*` and local discovery. Each field resolves on its own, so setting
  only `provider.port` keeps the discovered host.
- **Out-of-range `interval` or `history` in the file falls back to the default**
  and is recorded in the diagnostics log, so a typo in `config.json` cannot stop
  mlxtop from starting. The same value passed on the command line is still a hard
  error, because you can see the message straight away.
- **mlxtop bounds thresholds loaded from a file.** Percentages are held to
  0–100, a critical level is never allowed below its warning level, and a
  hysteresis exit is never allowed above the level that turns the state on, so a
  stray value cannot silently remove a severity band. A config file that fails to
  parse is logged to the diagnostics log and ignored in full.

## Crash diagnostics

Every run writes a small local diagnostic log to:

```text
~/Library/Logs/mlxtop/mlxtop.log        # macOS
~/.local/state/mlxtop/mlxtop.log        # Linux ($XDG_STATE_HOME respected)
%LOCALAPPDATA%\mlxtop\mlxtop.log        # Windows
```

Follow it while reproducing a crash:

```sh
tail -f ~/Library/Logs/mlxtop/mlxtop.log        # macOS
tail -f ~/.local/state/mlxtop/mlxtop.log        # Linux
```

Set `MLXTOP_LOG_PATH` to use another path. The log records session lifecycle,
sampling duration, provider/API availability, sampler failures, terminal
errors and panic backtraces. A normal shutdown ends with `event=process_exit`;
if that record is missing, the process was interrupted or crashed. The active
log is capped at 8 MiB and rotated once to `mlxtop.log.1`.

Each sample adds an `event=sample` line of `name=value` fields: memory,
paging, GPU, generation and prefill speed, requests and the runtime's disk
work, then `pressure=` (the memory pressure level), `thermal=`, `power_mw=`
(the whole machine's draw), `draft=` (the share of draft tokens accepted since
the last poll) and `ts=`, the sample's time as a recording gives it. A
reading that was not taken is `na`. New fields are only ever added at the
end.

A compressor spike that was told adds an `event=compressor_spike` line when
it ends: `kind=` (`compression` or `decompression`), `bytes=`, `peak=` (bytes
per second), `seconds=`, `read=` (whether two `top` readings could be
compared), `named=` (how many processes were named) and `attributed_bytes=`.
It names no process. `event=compressed_memory_read_slow` says, once, that
`top` took too long or failed and will be read rarely.

It contains counters and model/provider names for diagnosis, but never prompts,
model output, request bodies or provider API keys. Diagnostics are local-only
and are not uploaded.

## Request-token telemetry

The **prompt load** panel in **Overview** shows **prompt size in input tokens**.
The headline is the selected request's exact input-token count, including cached
tokens. For example, a 20,000-token prompt with 15,000 cached tokens still shows
**20,000 tokens**; its uncached portion is 5,000 tokens. Each bar represents one
observed request, and selecting an older request updates the headline to that
request's size.

The summary also shows the change from the previous observed request, for
example `Δ +12,768 (+63.8%) vs previous`, when there is one. The requests card
shares its row between live activity and prompt history. By default the row
uses about 28% of the chart height, nine to twelve rows (seven on terminals under 32 rows, six
with a compact table of GPU cards); with no requests yet the panel is a single
line (`No requests yet`, `waiting for the prompt size`, or `busy outside
oMLX`) and the row keeps fewer. Enter expands it for a larger view.
Newest requests stay at the right with fixed spacing, including a single bar.
Every visible bar has a size label beneath it,
such as `12.0k` for 12,000 tokens (`k` means thousands, `M` means millions;
these are token counts, not kilobytes). Each request gets enough horizontal
space to keep its label readable, including at 1×. Older requests remain
available with Shift+↑↓ and Home/End; `#n / m` shows the position while
browsing. Exact selected tokens, cache reuse and the previous-request
comparison stay above the chart, with the local observation time and age for
requests that are no longer live; recent prompt-size statistics sit in the
bottom border.
`live` requires a matching request in a fresh live sample. A request waiting
in the runtime's queue reads `queued` and its bar is hatched. Once absent or
stale, an incomplete request reads `last seen`; completed request counts read
`reported`.

On a panel that keeps at least two rows of bars, which the Overview's does
at 167×42, a row under the size labels shows the speed each request
generated at, so prompts can be compared by what they cost; a request that
has generated nothing yet shows none. On a panel that keeps four rows of
bars besides, the tokens each request has generated go under that, so the
count needs no subtraction. At 80×24 the panel is too short for either;
Enter expands it. Both rows are kept by the panel's height, so the bars
don't shrink when a request first generates output. One exception keeps a
row of mostly blanks off the panel: the speed row is there only while at
least half of the finished requests shown have a speed, and otherwise gives
its row to the bars (a request still running has no speed yet and counts
neither way, so the row does not come and go as answers start).

Under the headline go the change against the request before and the output
(or the prefill progress). A panel at least 96 columns wide inside, as the
Overview's is from about 150 columns, puts both on one row, the output
first (`prefill ████ 86% · 225,280 / 261,889 · 30s left · Δ +208,689
(+392.3%) vs previous`), which leaves the bars a row more; a narrower panel
gives each its row. The width alone decides, so the bars do not move as a
request goes from its prompt to its answer.

For a selected request, `out 200 · token limit · 75% thinking` means the
engine stopped at its output limit and counted 150 reasoning tokens.
The Journal keeps those details when the request finishes. On narrow
screens it wraps between readings and aligns them under the request.
A proxy reading
such as `visible 840 ms` measures time to the first visible text or tool call.
It appears when that differs from the first token or the first-token time is
unknown. Expand with `Enter` if the row is too narrow.

The rows under the bars are named at the plot's left edge: `prompt` (each
request's size), `tok/s` (the speed its answer was written at) and `out`
(the tokens it wrote); a row with nothing in it yet has no name. A plot with
room for five bars or more keeps those seven columns clear, so no bar is
drawn over the names. A narrower plot gives every column to its bars and
names the rows only while the bars leave the room; each speed then says its
own unit (`24.5/s`, or `24.5 tok/s` where the bar is wide enough).

A request the runtime lists before it has counted its prompt has no size to
draw. One such request keeps a slot with `…` under it; two or more are a
single count at the right, `+3 awaiting size`, marked `▲` while the selected
request is one of them, instead of a row of empty slots.

While the selected live request is prefilling, its column fills as the
runtime reads the prompt. The selected request shows the exact count
and the estimated time left when a rate is available.

The time left divides the remaining prompt tokens by the live prefill rate;
narrow panels drop the counts first, then the time left. Progress comes from
oMLX's prefilling rows and Splash's `prompt_processed`; runtimes that do not
report it keep the output line.
Age comes from the request observation or the client timestamp, not the most
recent redraw. The last sampled output is not assumed to be a final total.

Each selected prompt also shows its output count and output speed, for example
**out 346 · last 40.0 tok/s**. `live` is the active request's reported decode
speed; `avg` is a completed request's reported average; `last` is its last
measured rate when no final timing is available. Use Shift+↑↓ to compare speeds
for earlier prompts. Missing request timing shows `speed —`; the server average,
prefill rate and other concurrent requests are never used as substitutes.
A later observation without timing retains the previous speed and its original
age, labeled `last`. Request speed uses the existing prompt metadata rows;
small panels prioritize it over the clock and optional comparison details.

A completed request whose runtime reported more of its timing adds it to the
same line, each detail shown whole or not at all:
**out 512 · avg 40.0 tok/s · model load 3.2s · prefill 812 tok/s**.
`model load` is how long the request waited for the model to load (Ollama's
`load_duration`, LM Studio's `model_load_time_seconds`); a load under a second
is not shown, since Ollama reports a few milliseconds even for a loaded model.
`prefill` is how fast the prompt was read, over the tokens the runtime
computed rather than took from its cache (llama-server's `prompt_per_second`,
Ollama's `prompt_eval_duration`); a request that computed fewer than 512 prompt
tokens, one batch, shows none, since fixed costs dominate its time.

Prompt counts, output-speed observations, chart samples and Journal events are
kept in memory for this mlxtop session. After a restart, the prompt panel waits
for new requests; the server's aggregate averages may still be available.

For oMLX this is each generating row's `tokens_per_second`, or distributed
per-request `decode_tps`. These rates cover output generation. Once an oMLX
request disappears between polls, the retained sample is not a final average.
KoboldCpp supplies `last_eval_speed`. A completed Ollama usage record can supply
`eval_count` and `eval_duration` (nanoseconds); their ratio yields output tok/s.
Total request duration and prompt-evaluation duration are not decode timing;
prompt-evaluation duration over the uncached prompt tokens is the request's
`prefill` speed. llama.cpp's live requests come from `/slots` (see Provider
endpoints): each answering request's own speed is its output's growth between
samples.


The colored bar chart reads older to newer, with the selected request marked
`▲` beside the size label below the rightmost bar. A single request starts at
the right edge; fixed spacing keeps it there as more requests arrive. Its local
timestamp stays in the headline once it is no longer live. Spacing represents request order, not elapsed time; the selected marker
remains visible during jumps and overflow. When request-specific cache counts are reported, bars stack
green cached tokens below uncached tokens (cyan for live requests, blue for
history). Without a cache count the bar is grey, `unknown` in the legend:
it does not mean zero reuse. The headline says `cached unknown this
request` only where the runtime lists running requests with their cached
counts: there a request without one is a gap. A runtime that lists none
(Splash, oMLX) leaves the grey bar and the legend to say it once. A blue bar
with no green is a prompt the cache held none of. oMLX lists no cached count
beside a running request; mlxtop takes it from oMLX's totals as the request
ends, which works whenever
one request ends between two polls. Two ending within one poll leave theirs
unknown. Splash lists none either, but adds each prompt token to its totals
as it reads it, cached and computed: from its totals just before a request
was first seen, a rise of exactly its prompt is that request's, so a prompt
read while no other was gets its split; two read at once leave theirs
unknown. A request still running therefore has no count until it ends, every
time, and the headline does not say so on each one. The headline names the
selected request by its number (`#14`), as the sessions panel and Journal do. Changes
in prompt size remain numeric comparisons, without warning marks above bars.
Bar heights use eighth-cell precision and do not change with cache availability.
Where a partial cell cannot show both segments and empty space, it uses the
dominant segment color. Exact selected values remain in the summary and cache
readout. Labels accompany color cues.

The bottom line shows the median of up to eight contiguous observations
ending at the selection, from the same provider/model, and how many it covers
(`median 12,000 tokens · recent 7`); the bars show the range. Moving
back through history excludes later requests from those statistics. These are
prompt sizes in tokens, not health or latency assessments. The headline keeps
the exact selected prompt size and its observation age visible.

Request cache reuse uses the cache chart's bands for prompts of at least 4,096
tokens: green from 50%, orange from 20%, red below 20%. Smaller prompts stay
cyan, and so does a conversation's first prompt, which is new to the cache
(`cached 5% · new conversation`); the KV cache chart leaves an interval in
which only such prompts were read ungraded too. A low percentage on a
follow-up request is what the colours are for; even then, it alone does not
establish a cache problem.

The chart uses an **automatic zero-based token scale** derived from the visible
requests. A history of roughly 800-token prompts therefore fills a useful
range near 1,000 tokens. Larger prompts and history zoom update that range;
the headline always gives the selected request's exact count. This is a display
range, not a context limit or pressure threshold.

**One huge prompt does not set the scale.** The scale covers every prompt
shown up to three times their median, rounded up to a round number. A
larger prompt is drawn to the top of the plot with one `↑` cut out of the
middle of its top cells and its own size under it, and the title says so beside the range:
`prompt load · 0–60,000 tokens · ↑ above scale`. A session of 53k-token
requests with one 262k-token request among them keeps its bars at their
heights, where a scale of 0–300,000 would flatten each to a sliver until
the large one scrolled out; the large one still reads as the tallest.
Only a few are cut: two, or a quarter of the prompts shown. More are no
outliers but a conversation of large prompts beside one of small ones (28k
prompts in session A, 1.2k in B), and the largest sets the scale.
Cache counts appear only when reported for the selected request. Aggregate cache
statistics and prefill rates are never substituted for request-specific data.

Comparisons are with the previous observed request (`vs previous`), within
the request's own session, which is named once there are several (`vs
previous in B`), and are suppressed across changes of provider or model. They do not establish conversation membership or explain
latency on their own. Request identifiers and sampled output counts remain in
Journal instead of occupying an Overview table.

Up to 240 distinct requests are retained. Repeated polls update an existing
observation, and past requests stay available. Use **Shift-↑ / Shift-↓** or
**PgUp / PgDn** to browse, **Home** for latest, **End** for oldest, and **r** to reset history.

## Operator charts

| Chart | Form | Reading |
| --- | --- | --- |
| memory | headroom line coloured by memory pressure (occupancy without composition counters) | pressure; the RAM bar (the GPU's part, wired, app, compressed, cache) and the room before swapping |
| KV cache | compact average meter and hit markers, or stacked 0–100% bars | interval hit %; the hits' tiers and time saved, or reuse since start and prefix hit |
| runtime disk | a `weights` row, then a read lane above a write lane | read rate, write rate when only writing, or idle |
| paging | swap (and file paging while it counts), bars from zero with room for the warning rate; compression (macOS) in its own chart under it from 30 rows | what memory is doing now: the pressure level and what moves |
| requests | stacked active and queued counts over time, plus one size bar per prompt | the selected request and any first-token waits among active requests |
| sessions | a row per inferred client session: what it is doing in a few words, then its last ten minutes on the panel's own time axis (`·` waiting, `▂` prompt, `▄` answer), while the runtime lists its requests; the queue under it | sessions and how many are answering, reading or waiting; the first-token wait; together vs alone speed; the longest wait |
| queue | with a runtime that lists no requests: active and waiting counts over time on a shared count axis; `●`/`○` marks when compact. With one, the sessions panel's last three rows: the counts in its title and the window's bars under them | active and waiting counts |
| generation, prefill | cyan and blue bars from zero | live tok/s, or a labeled `last` reading |
| GPU | graded bars and current percentage on 0–100% | utilization |
| GPU power | solid bars on a zero-based watts axis (at least 5 W) | the newest watts; `clock held` in red while held |
| first token | one bar per request | the latest reported time in the visible window |

All time-series panels share a visible sample window and zoom in Overview;
an enlarged chart names it (`window 46s · 1×`). The window is the rolling
history span, not elapsed runtime, and stays fixed while new samples enter on
the right. Resize the terminal, enlarge a chart or change zoom to change it.
The sessions panel keeps its own ten minutes.

GPU and paging samples retain green/orange/red value bands.
GPU defaults are green below 75%, orange from 75% and red from 90%; these are
load bands, not proof of a bottleneck. GPU power has no bands: one colour,
red only where the clock was held, and in the slowdown colour over a
slowdown put on the GPU (heat, a held clock, an idle GPU), so a drop in watts
lines up with the slow samples. Configured thresholds apply consistently
to numeric readings, traces and device meters. Percentage axes stay at 0–100;
all other axes use the real measured unit and fit the visible data.

When the runtime lists its requests (oMLX, mlx-serve, llama.cpp slots and
others), the panel is **sessions**: each client session of the last ten
minutes, so two agents working at once are two sessions, one under the
other. A session takes one row. First what it is doing now, in a few words:
its letter in its colour, the context it has, then `answering 110 tok/s`
(its running request's own speed, where the runtime gives one), `reading
prompt 86%`, `waiting 36s`, or `idle 4m` since its last request ended (the
client is running a tool, or a person is reading). Then, on the same row,
its last ten minutes on the panel's own time axis, with minutes marked along
the bottom: `·` waiting (yellow), `▂` reading its prompt (a low blue bar)
and `▄` writing its answer (a cyan bar of half the row), blank while the
client works. No mark fills its cell, so the rows of two sessions never run
together into one block. Every request shows in one column at least:

```text
┌ sessions ───────────────────────────────────── 4 sessions · 1 answering ┐
│A  55.1k   answering 110 tok/s     ▄▄ ▄▄    ▄▄ ▄▄ ▄▄               ···▄▄▄│
│D  261.9k  idle 1m 20s                            ▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▄      │
│C  11.1k   idle 6m                          ▂▄                           │
│B  11.3k   idle 7m                   ▂▄                                  │
│one-off calls                                   ▄                        │
│                                -10m    -8m    -6m    -4m    -2m     now │
└ · waiting ▂ prompt ▄ answer · first token: median 2s · worst 3m 32s ────┘
```

Sessions with a request in the server come first, in a steady order; then
the others, the most recently active first. A session idle for two minutes
steps back: its row is dimmed, and its idle time is given in whole minutes.
Small one-off calls (a title, a summary) share one dim row, `one-off
calls`, with their marks, shown only while the last ten minutes hold any.

The ten minutes are the panel's own, whatever the other charts' zoom: a
session lasts that long between requests, so one that is idle stays
listed. Before mlxtop's first sample the axis is dimmed: the timelines know
nothing there. The footer calls the selected panel `sessions · 10m`.

**Waiting is not reading.** A request is waiting while it is in the
runtime's queue, and while it is in the prompt phase with no token of its
prompt read: one rule, a request in the prompt phase whose count of tokens
read has not moved for 5 seconds or more is waiting, counted from the
second the count stopped. With several sessions on one model this is where
the time goes: on one server five agent sessions sat in "prefill" for a
minute at a time with their count at zero, then had the whole prompt in one
poll; 82% of their requests' time was before the first token, and the
runtime's own count of waiting requests was 0 throughout. `reading prompt
42%` is said only while the count moves. `waiting` is plain under ten
seconds and yellow from ten. On the timeline those seconds are the yellow
`·`, laid before the prompt (their length is exact; a prompt that stalls
part-way is drawn the same way). A runtime that moves its counter in steps
more than five seconds apart would read as waiting between them; a lone
prompt beside a live prefill speed is always taken as being read.

**Requests with no session yet.** A session is inferred from a request's
prompt size, and some runtimes report the size only when the prompt starts
to be read (oMLX serving through Splash: on that server 97% of the waiting
was done before the size was known). Until then the request belongs to no
session, and such requests share one row, `?  4 requests  waiting 2m 1s`,
with the longest wait among them, listed after the sessions that have a
request in the server and before the idle ones; the title counts them as
waiting. One of the `?` requests may be an idle session's next. Once its
size is known the request joins its session, and the session's timeline
shows the whole wait.

Runtimes report requests, never the conversation they belong to, so mlxtop
infers sessions. An agent resends its whole context each turn, so a
conversation's prompts only grow, by an answer and a tool result at a time.
One rule: a request continues the session whose last prompt is the largest
one not above it, among sessions active in the last 10 minutes, provided
its prompt is at most twice that prompt plus 16,000 tokens; otherwise it
starts a session of its own. The bound is what keeps a one-off request from
taking over a session: a test prompt at the model's whole context (261.9k
tokens) sent while an agent session stood at 53.2k is its own session, and
the agent's next request (54.6k) still joins the agent's. Without the
bound, the test prompt would take the agent's letter, and the agent's own
next requests, smaller than "its" last prompt, would go to another session.
On two days of one server's requests (1,249) the bound changed four, all of
that kind, and broke no conversation.

A side call, a session of one request under 2,000 tokens (a title, a
summary), is continued only by another small request and stays among the
one-off calls until it has a second request. Sessions get letters, `A`
onwards, in the order they started, never reused while mlxtop runs. The
rule is a reading, not the runtime's record: a client that compacts its
context starts a new session; a conversation whose prompt more than doubles
in one turn (a very large file read into it) starts a new one too, under a
new letter; and one conversation overtaking another's size can be joined to
it.

The rate charts keep the same request numbers as the live list, even
when several inferred sessions are active.

The timelines start in one column, past the widest words, and keep a
dozen columns at least on a narrow panel. When the rows do not all fit, the
one-off calls go first, then the sessions idle longest, and a row says how
many more there are. The title counts the sessions and how many are
answering, reading or waiting now. The bottom edge keys the marks, then
says what sharing the model costs, `first token: median 10s · worst 37s`:
how long the window's requests took to their first token (waiting, then
reading the prompt), once three of them have answered; on a panel too
narrow for both it is `first token median 10s`. Then the server's
measured trade-off, `together 177 · alone 121 tok/s`: its median generation
speed this run with two or more requests writing against one alone, once
each has 20 samples. Together the server writes more in all while each
session writes slower. Then `longest wait 3s` when a request waited 2 s or
more. The notes drop from the right as room runs out, so the first-token
wait is the last to go. Prompt load compares a request with the one before
it in its own session (`Δ +692 (+8.2%) vs previous in B`), so interleaved
sessions do not read as a prompt that shrank. With a runtime that lists no
requests, the panel is the queue, below.

Enlarged, the panel lists the requests in the server now above the sessions,
one per line: its number, the tokens it has generated and its own
speed, such as `● GEN     #11   1.7k out    41.0 tok/s`. Compare a row with
what that request's client measures; the generation panel reports the whole
server. A request without a speed yet, or one the runtime can't measure on
its own (Splash with two requests running), shows `—` and keeps its row.

**The queue chart**, for a runtime that lists no requests, plots active
requests in cyan and waiting requests in orange on one
shared, labeled zero baseline. A compact queue keeps its counts and adds a
mark per request: `●` running, `○` waiting, `+` when they do not fit. A white `═` marks equal measured counts. Overlapping connectors merge into continuous muted lines and junctions.
Muted `≈` marks unequal values that coincide at terminal resolution. Exact
counts remain visible in the panel. Both series share an automatic request-count scale based on their visible
maximum. Idle zeros are valid; stale, missing and client-reported values
produce gaps. Queue length is a demand signal, not a latency measurement.

**First token** appears only after an explicit client timing is supplied in the
existing usage JSONL envelope:

```json
"timings": {"time_to_first_token_ms": 1250, "output_tokens_per_second": 40.0}
```

`output_tokens_per_second` is an optional finite, nonnegative completed-request
output average. It does not change the live generation chart. The envelope may
also carry `prompt_tokens_per_second`, the prompt's speed over the tokens the
runtime computed, and `model_load_ms`, how long the request waited for the
model to load; prompt load shows them as `prefill` and `model load`. A record
of any runtime may instead carry llama-server's own `timings` as the client
received them (Splash and proxies send the same shape): `predicted_per_second`
is read as the output speed, `prompt_per_second` as the prompt speed and
`cache_n` as the cached prompt tokens.

Use a nonnegative integer measured from request dispatch to the first generated
token. Add this field alongside `provider`, `request_id`, `observed_at` and
`usage` in a complete record. The chart uses one column per observed request at 1×,
shows missing timings as gaps, and automatically scales its millisecond axis
to the visible requests; bars have eighth-block tops. Its latest measured value
is labeled REPORTED with observation age.
Repeated polls update the same request rather than adding duplicate bars.
Prompt-evaluation duration, generation speed and polling intervals are never
used to estimate first-token latency. No provider changes are required.

When first-token data is available and the terminal is at least 120 columns
wide, its chart sits beside the recent Journal. The Journal keeps 70% of that
row, and remains available in full through its tab. Without measured timing,
the preview uses the full row and no empty latency panel consumes space.

The static report (`--once`) includes prompt/output counts and individual
request observations. The Journal writes a request's row once, when it ends
(see [Journal](#journal)), concurrent requests included; equal-sized requests
remain separate, and repeated polls of the same request do not add rows.

`observed` means a sampled active request. `reported` means a completed request
reported by a provider or client. Cached tokens are shown only when supplied for
that request; the aggregate CACHE percentage is never substituted. Counts and
rates from completed requests are historical and do not enter live rate charts.
The age on KoboldCpp results is time since first observed, because its performance
endpoint does not provide the completion timestamp.

### Provider endpoints

Automatic selection follows the detected provider. Explicit `MLXTOP_PROVIDER`
selection takes priority and also works when the server runs on another host.
The dashboard monitors one selected server at a time; use separate terminal
sessions to monitor independent endpoints concurrently.

| Provider name | Default port | Read-only endpoints |
| --- | --- | --- |
| `ollama` | 11434 | `/api/ps`, optional `/metrics` and read-only `POST /api/show` once per model |
| `lmstudio` or `llmster` | 1234 | `/api/v1/models`, fallback `/api/v0/models`, then `/v1/models` |
| `vllm` | 8000 | `/metrics` |
| `sglang` | 30000 | `/metrics` (requires `--enable-metrics`) |
| `llama.cpp` | 9931, then 8080 | `/metrics` (requires `--metrics`), `/props`, `/v1/models`, and `/slots` only while a request runs; builds from October 2026 listen on 9931 |
| `koboldcpp` | 5001 | `/api/extra/perf`, `/api/v1/model` |
| `mlx-serve` | 11234, then 12345 (sushi) | `/metrics` (requires `--metrics`; sushi serves it by default), `/metrics.json` |
| `splash` | the port Splash's launcher recorded, else 8000 | `/status` |
| `tensorfold` | 8080 | `/metrics`, `/v1/models` |
| `strata` | 8080, then 8095 | `/metrics?format=prometheus`, `/v1/models`; 8095 is a bare `strata serve` |
| `basalt` | 8080 | `/metrics?format=prometheus`, `/metrics`, `/v1/models`, `/v1/status` |
| `mlx-lm`, `localai` | 8080 | `/v1/models` |
| `jan` | 1337, then 6767 | `/v1/models` without the cloud models; the desktop app serves on 1337, older `jan serve` builds on 6767 |
| `gpt4all` | 4891 | `/v1/models`; enable the local API server in GPT4All |
| `magnitude` | 10100 | `/inference/v1/models` |

```sh
MLXTOP_PROVIDER=ollama mlxtop
MLXTOP_PROVIDER=llama.cpp MLXTOP_PROVIDER_PORT=8081 mlxtop
MLXTOP_PROVIDER=vllm MLXTOP_PROVIDER_URL=https://inference.example.net mlxtop
```

**The port is found from the runtime's process.** The ports above are
defaults. mlxtop asks the OS which TCP ports the runtime's processes listen on
(`lsof` on macOS, `ss` with a `netstat` fallback on Linux and `netstat.exe -ano` on Windows, again when the processes change, otherwise
every 10 s) and asks the runtime there: at its default port when it listens
there, else at the one port it listens on, else at the first of its ports that
answers. A default port the runtime does not listen on is never asked, so a
server started with `--port 9000`, or a container that holds port 8000, does
not mislead it. Only ports reachable on 127.0.0.1 count. Where the OS gives no
answer (for instance, no permission to see socket owners), the defaults are used as before.

`MLXTOP_PROVIDER_PORT` overrides the default loopback port, and the port found
from the process.
`MLXTOP_PROVIDER_URL` overrides host/port and can include a reverse-proxy path
prefix. Supply the server root (for example `https://host/llm`), **without** the
endpoint suffix such as `/v1` or `/metrics`. HTTP and HTTPS are supported;
HTTPS certificates are verified. Set the API key in Settings, or
`MLXTOP_PROVIDER_API_KEY` in the environment, when the server requires bearer
authentication. Remote credentials also require
`MLXTOP_ALLOW_REMOTE_AUTH=1`, preserving the existing authentication opt-in.
Keys are never printed or stored
in usage reports. Redirects and environment proxies are disabled; credentials
are sent only to the configured server. Requests time out, response sizes are
bounded and failures back off. Cached readings keep their original age and
become stale after five seconds. Invalid URLs or rejected authentication leave
telemetry unavailable; there is no unauthenticated fallback to another server.

oMLX retains its existing endpoint and login configuration; these provider
variables apply to the other adapters. API details appear in **Processes** and
`--once` reports. With a remote URL, OS memory, GPU and process readings still
belong to the machine running mlxtop. Remote rates are excluded from local
hardware slowdown correlation. Run mlxtop over SSH for matching remote OS data.
A URL that names an address one of this machine's interfaces holds is local,
as for a server bound to its LAN or Thunderbolt address. Credentials still go
only to loopback unless `MLXTOP_ALLOW_REMOTE_AUTH=1` is set.

- **oMLX:** reads active request IDs and prompt counts from admin statistics.
  A prefill's progress counts the cached prefix as already read, since oMLX
  counts its prefill over the uncached tokens. While oMLX preloads pinned
  models its `/health` answers 503; mlxtop shows it as `loading`, not down.
  Some engines/phases do not expose counts; untokenized queued zeros are skipped
  in the request journal. Queue counts, rates and output cover every loaded
  model; concurrent request rates and output counts are summed, and stay
  unavailable if any request omits its value. With several requests in flight,
  no single prompt size is shown. When more than one model is busy, the model
  reads `2 models · <first>` and the per-model prefix hit rate is not shown.
  For distributed (cluster) models, requests use rank zero's request IDs
  instead of oMLX's shared `rank0` placeholder, and stale rank-zero metrics are
  ignored.
- **KoboldCpp:** reads `/api/extra/perf` last-result counts and rates, and the
  number of queued requests. This is not a complete request history, and a new
  active request does not make the previous completion's rates live. The model
  name comes from `/api/v1/model`; a password-protected server does not name it.
- **llama-server:** detected by `llama-server` or llama.cpp's combined
  `llama serve` (or `llama server`). Reads `/metrics` first, when the server starts with
  `--metrics`: aggregate average rates, active/deferred queue counts, prompt
  tokens served from its cache (the KV cache panel's hit rate), how many slots
  each decode step served on average, and its speculative-decoding counters.
  It reads `/slots` only while `/metrics` counts a request in flight. A server
  started with `--sleep-idle-seconds` unloads its model when idle and loads it
  again for the next request; `/health`, `/props`, `/models` and `/metrics`
  neither wake it nor count as activity, while every `/slots` read does both. So
  mlxtop never wakes it, and an idle server it watches can fall asleep.
  Without `/metrics`, `/slots` is the only window on requests: mlxtop reads it
  every sample while `/props` says the server is awake, asks `/props` first
  after any pause, and stops while the server sleeps, rechecking every five
  seconds; those reads count as activity, so the server sleeps only if it was
  asleep before mlxtop looked. A sleeping server reads as idle, with
  `Asleep` in Diagnostics, never as an error; a server whose `/props` says
  `/slots` is off (`--no-slots`) is never asked for it, since asking would wake
  it.
  Output counts sum all active slots;
  if any active slot omits its output count, the total stays unavailable.
  `next_token` is read both as an object and as the per-sequence list newer
  builds return. While requests run, the generation rate is live: the growth of
  each running request's output between samples, counted only when the same
  slot runs the same task in both, so a finished or newly started request never
  reads as speed. A request also counts only once it has started decoding, so a
  prompt still being processed never reads as 0 tok/s. The server's `/metrics` rates average
  finished requests, read zero through a long first answer, and return when the
  server is idle.
  Each request that has read its prompt and started answering gets its own row
  in prompt load and Queue, named by its task number as the server's log names
  it (with `-1`, `-2` after a restart seen while watching): its whole prompt
  (the tokens taken from the cache plus those computed), its cached share,
  its output and its own speed. A prompt still being read has no row, since
  `/slots` does not say how long it is; Diagnostics says how many of its
  tokens are in so far and how many came from the cache. Diagnostics also
  gives how much more context fits in each slot's window (with a unified KV
  cache, llama-server's default with automatic slots, requests share one pool,
  so two at once each have less), the slots and how many shared a decode step
  since the server started, and speculative
  decoding's tokens per verify pass and accepted share since it started.
  Tokens per verify pass for the requests that finished since the last
  sample come from the growth of `spec_decode_num_accepted_tokens_total`
  over `spec_decode_num_drafts_total`; llama-server adds a request's drafts
  when it finishes and prints six significant digits, so on a server that
  has counted millions the figure waits until enough passes are counted to
  read it to within a hundredth. Use the usage-file integration below for
  exact completion usage.
- **Ollama:** After a valid inventory response mlxtop checks for
  [native metrics](https://github.com/ollama/ollama/blob/32f332fef119ce261fbe0c6d5319c898b2c6d855/docs/metrics.mdx).
  Where available they give server-wide running and waiting requests,
  prefix reuse, timing distributions and token rates at completion.
  Historical rates can jump after a long request finishes. The inventory
  remains usable if metrics are missing. A 404 delays the next metrics
  check by five minutes, other failures by 30 seconds.
  `/api/ps` supplies loaded models and summed resident VRAM, and for a
  single model its architecture and runner (`llama on llama.cpp`, `on MLX`), its
  quantization and the context it is loaded with. Residency does not establish
  request activity. For that model mlxtop also asks `POST /api/show` once per model
  digest: a read-only request that reads the model's manifest and file header and
  loads nothing. Its parameter count, trained context, experts and, for a GGUF model
  of standard attention, its layers, KV heads and head dimension become the
  [model's facts](#model-facts). A safetensors model on the MLX runner names no head
  dimension or layer kinds there, so those stay unknown, as does the KV format, which
  Ollama does not report. An answer that cannot be read is asked again a minute later,
  never on every poll, and a cloud model is never asked about. The native completion
  recorder preserves decode speed and cached prompt tokens; total request duration is
  not used as decode time or TTFT.
- **LM Studio:** native v1 supplies loaded instances; for a single instance also its
  quantization, the experts it runs per token, the context it is loaded with and the
  context the model supports (as model facts), its format, the size of its weights on
  disk and how many requests it runs at once. v0 supplies loaded model identity. The
  final fallback supplies an available-model catalogue. Download size is never
  reported as allocated RAM. Native completion stats supply output speed and
  explicitly reported first-token time through the usage recorder.
- **vLLM/SGLang:** Prometheus polling sums active/waiting requests and computes
  server-wide generation/prompt-token rates from successive counter samples.
  These are sampled server rates, not per-request averages. The first sample,
  counter resets, changed series and gaps longer than five seconds produce no
  rate. vLLM supplies interval and cumulative prefix-token cache reuse (from
  `gpu_prefix_cache_*` on vLLM 0.9.1 and earlier). SGLang's reuse is its cached
  prompt tokens over all prompt tokens. SGLang adds a request's prompt and output
  tokens to those counters only when it finishes, so its decode rate comes from
  `sglang:realtime_tokens_total{mode="decode"}`, which it advances on every decode
  step: live, and zero through a stall. An SGLang without it falls back to its
  `gen_throughput` gauge (the speed of its last few dozen decode steps), and one
  with neither to completion averages, kept out of live rate charts and slowdown
  detection. When `realtime_tokens_total{mode="prefill_compute"}` advances,
  mlxtop shows the rate of newly computed prompt tokens. Otherwise it can
  show a completion average. Cached tokens do not contribute to live prefill.
  Processes shows maximum reported KV occupancy across engines and cumulative mean
  TTFT. Aggregate latency is never inserted into individual request history.
  No per-request prompt counts or IDs are inferred from aggregate counters.
  Diagnostics adds what each engine counts about its own work, each only when it
  reports it:
  - **Since the last poll:** the mean queue wait and time between tokens of the
    work done (from the `_sum` and `_count` of `request_queue_time_seconds` and
    `inter_token_latency_seconds`, or SGLang's `queue_time_seconds`); vLLM's share
    of draft tokens accepted; SGLang's cached tokens evicted.
  - **Speculative decoding:** the tokens a verify pass emits, the draft tokens
    accepted plus the target's own: vLLM's accepted tokens per draft plus one,
    SGLang's `spec_accept_length` while it decodes. Whether a draft is configured
    at all is a model fact: vLLM registers its draft counters exactly when it has
    one, and SGLang names its draft once it has decoded.
  - **KV cache:** the room left in tokens, on the engine with the least: for vLLM
    each engine's capacity from `vllm:cache_config_info` (`kv_cache_size_tokens`,
    else blocks × block size) less what its usage gauge holds; for SGLang free
    slots plus cached prefixes it would evict. SGLang also gives the bytes a token
    costs (its KV pool over the tokens it holds; not for a hybrid sliding-window or
    Mamba pool), so the room in bytes, and the context it allows. Then the requests
    preempted (vLLM) or retracted (SGLang) for KV room since the server started.
    vLLM's KV format (`cache_dtype`) is a model fact unless it is `auto`.
  - **SGLang's time:** over the last half-minute, the share each scheduler spent
    with the GPU running forward passes (only with
    `SGLANG_ENABLE_METRICS_DEVICE_TIMER=1`), idle with no work at all, and on its
    own CPU time across threads. SGLang credits these about once a second and an
    idle stretch when work resumes, so a poll credited more than its own length is
    left out.
  A counter that falls (a restart) gives no figure for that interval, never a
  negative or inflated one.
- **mlx-serve / sushi:** polls `/metrics` (start mlx-serve with `--metrics`; sushi
  serves it by default; set
  `MLXTOP_PROVIDER_API_KEY` if it has an API key) and `/metrics.json` for the model and
  one entry per running request (prompt, cached and output counts; cache-only sessions
  are skipped). Each running request's own speed is read the same way from its
  `generated_tokens`, which counts the tokens its client receives; a request
  reused under the same id with a different prompt starts over, and a session still
  prefilling, or one without a `request_id`, has none. Generation rate keeps the points where the runtime's
  `mlx_serve:generation_tokens_live` (or `sushi:generation_tokens_live`)
  advanced and divides across a span of at least six seconds, because the server
  refreshes that gauge once every two seconds and a one-second delta reads 0 or twice
  the true speed; the last real speed stays shown, not live, for four seconds after the
  gauge stops, then the rate reads a live zero. Prefill rate is the growth of
  the runtime's `mlx_serve:prefill_tokens_live` (or `sushi:prefill_tokens_live`) since the prefill was first seen, over the time to its
  latest advance, because the gauge moves in coarse chunks; it shows nothing until the
  first chunk lands and is live only while a prefill is running. While it runs, the
  prefill panel's footer shows `prefill_tokens_live / prefill_tokens_expected` with the
  percentage. The last speed stays
  shown, not live, for three seconds, replaced by the finished request's own speed when
  it ends inside that time. A server without `/metrics.json` is asked once per restart. Cache reuse is tokens
  restored from the prefix cache over all prompt tokens. Sampling follows the vLLM rules.
- **Splash:** polls `/status` on the port Splash's launcher recorded for the server it
  started (`serve-<port>.lock` in `~/Library/Application Support/Splash/runtime`, the
  newest that answers), so `splash serve --port 8080` or `SPLASH_PORT` needs no setting;
  else 8000, or `MLXTOP_PROVIDER_PORT`. A server run with `--api-key` or `SPLASH_API_KEY`
  answers only with that key: mlxtop opens Settings on the API key, or set
  `MLXTOP_PROVIDER_API_KEY`. It is detected by its Metal engine process, `…/engine/splash`. Each request in prefill,
  decode or waiting for a grammar mask is listed with its prompt and generated counts;
  queued requests and those waiting for memory or a prefix count as waiting. Generation
  rate is the growth of `metrics.decode_output_tokens` between captures; a busy engine
  answers with its last snapshot, so each capture is dated by `transport.status_age_ms`
  and a repeated one keeps the previous rate. Prefill speed is prefilled tokens over the
  GPU time of the prefill commands (`metrics.prefill_wall_ms`), because both move once per
  chunk; while a prompt is still in prefill the last chunk's speed stays live, and it
  shows nothing until the first chunk lands. Once nothing is prefilling the last speed
  stays shown, not live, for three seconds. Cache reuse is `cache.reused_tokens` over
  reused plus prefilled tokens. An engine restart or a gap longer than 30 seconds
  produces no rate. Memory is Splash's Metal allocations (`memory_actual`), not process
  RSS, against `memory_governor.limit_bytes`. A request decoding alone gets its own
  output speed from the decode tokens over decode time; concurrent requests share those
  counters and keep their last observed output instead. A request that leaves the
  engine becomes a completed record for prompt load and the Journal, with an exact
  final output when nothing else was running. With a draft, tokens per verify pass are
  the draft tokens accepted per pass plus the one each pass adds, between captures:
  `metrics.accepted_draft_tokens` over the passes in `scheduler.decode_batches_by_width`,
  a batch of width w being w passes, as Splash's log counts its `tok/cycle`. Fewer than
  eight passes since the last capture give none. While one request writes alone, prompt
  load shows them beside its output (`out 1,200 · 7.8 tok/pass`). The memory plan gives
  the [model's facts](#model-facts) (KV layers, heads and format, KV per token, the state
  each request holds, the context allowed and trained) and the KV room left: the plan's
  KV pages less those running requests hold, pages that only hold cached prefixes
  counting as room. Requests suspended for memory (`cache.resource_suspensions`) are
  counted. The details line leads with problems
  (failed or cancelled requests, Metal health, capacity failures, requests waiting for
  memory, gated SSD cache writes, thermal state, pressure), then TTFT and inter-token
  p50/p95 (drawn as ranges in [Processes](#processes)) and Metal headroom. Splash 1.6 also counts what held work up, and the details
  line says what did since the last capture: requests waiting for more memory and
  Metal pipelines compiled while serving among the problems, then what paused decoding
  (`decode paused 3× for prefill (420 ms)`), what held each first token (`first token
  5.1 s: 3.4 s behind another prefill, 1.2 s own prefill`) and KV moved to or read from
  the SSD. Splash reports no per-request cached tokens or TTFT.
- **TensorFold:** detected by the `tensorfold` or `tensorfold-native` executable,
  or selected with `MLXTOP_PROVIDER=tensorfold`. Reads `/metrics` for active/queued requests,
  throughput, prefix-cache reuse, KV occupancy and model memory
  (device memory on CUDA, the process footprint on a Mac);
  `/v1/models` supplies model names. The decode rate is the growth of the tokens its
  running streams hold (`generation_tokens_running`) plus its finished total, so a
  request ending between two polls neither adds nor loses tokens: it is live and needs
  two samples. A TensorFold without that gauge, and the prefill rate always, advance
  only when requests finish; those rates are labeled as averages and excluded from live
  throughput charts and slowdown alarms. Diagnostics adds the tokens a decode round of
  the requests finished since the last poll emitted with MTP drafting (whether it
  drafts is a model fact, known once requests have finished), the requests that gave a
  lane up to a later one, and the requests its admission limits refused. Request history and individual
  prompt/cache counts require the client usage recorder. No dashboard flag is required.
  For an authenticated local server, replace `/path/to/api-key` with the key file
  configured for that server:

  ```sh
  MLXTOP_PROVIDER=tensorfold \
    MLXTOP_PROVIDER_API_KEY="$(cat "/path/to/api-key")" mlxtop
  ```

  Set `MLXTOP_PROVIDER_PORT` for a custom port or `MLXTOP_PROVIDER_URL` to the server
  root URL (without `/v1`). The existing remote-auth restrictions also apply.
- **Strata:** detected by the `strata` or `strata-engine` executable (or the
  `strata-hy4` and `strata-inkling` engines), or selected with `MLXTOP_PROVIDER=strata`. Reads `/metrics?format=prometheus` for active and waiting
  queues, KV occupancy, prefix-cache reuse, mean first-token time and engine GPU memory;
  `/v1/models` supplies model names beside the metric labels. Strata's own `strata:live_tok_s`
  and `strata:live_prefill_tok_s_mean` gauges drive live decode and prefill speeds; the prefill
  gauge counts as live only while `strata:live_state` says the engine reads a prompt, since it
  keeps the prompt pass's mean through decode. Without the gauges the completion counters give
  averages that are excluded from live throughput charts and slowdown alarms. An unloaded
  model shows as `unloaded`. The JSON `/metrics` lists the requests Strata
  finished; mlxtop reads the newest 128 of them into request history and the
  prompt load chart, each with its prompt size, the tokens it reused from the
  cache, its output, its decode speed and how fast it read the rest of its
  prompt. A request appears when it finishes, not while it runs. No dashboard
  flag is required. For an authenticated local server, replace
  `/path/to/api-key` with the key file configured for that server:

  ```sh
  MLXTOP_PROVIDER=strata \
    MLXTOP_PROVIDER_API_KEY="$(cat "/path/to/api-key")" mlxtop
  ```

  Set `MLXTOP_PROVIDER_PORT` for a custom port or `MLXTOP_PROVIDER_URL` to the server
  root URL (without `/v1`). The existing remote-auth restrictions also apply.
- **Basalt:** detected by the `basalt` executable (the `basalt serve` launcher and
  the `basalt --serve` engine it starts), or selected with `MLXTOP_PROVIDER=basalt`.
  Basalt forks Strata and serves the same routes under its own `basalt_` names:
  `/metrics?format=prometheus` gives active and waiting requests, prefix-cache
  reuse, mean first-token time, GPU memory in use (and its KV/weight split via
  `basalt_gpu_memory_part_bytes` and `basalt_kv_cache_capacity_tokens`), and the
  engine's live decode and prefill rates, read as live while `basalt_model_state`
  says it generates or reads a prompt. `/v1/models` names the model, and
  `/metrics` (JSON) and `/v1/status` report its KV cache format (`nvfp4`,
  `k8v4`, `k8v5`, `int8`, `fp16`) and configured/elastic context ceiling (with
  `--kv` and `--max-context` flags read from local process arguments as fallback).
  An unloaded, loading or asleep model shows as such. When the JSON
  `/metrics` response lists finished requests, mlxtop adds them to history.
  Otherwise use the client recorder with provider `basalt`. Set `MLXTOP_PROVIDER_PORT` to the
  `server.port` in `basalt_config.json`, and a configured API key in
  `MLXTOP_PROVIDER_API_KEY`.
- **Magnitude:** detected by the `magnitude` CLI, the Magnitude desktop app
  (`magnitude-desktop` on Linux), the `magnitude-service` that serves its API, or
  its `magnitude-inference` engine, or selected with `MLXTOP_PROVIDER=magnitude`.
  mlxtop reads the model catalogue at `/inference/v1/models` on port 10100.
  Magnitude publishes no live rates, queues or cache counters there; its engine's
  own routes are private to the app. For request history use `mlxtop proxy magnitude` or the client
  recorder with provider `magnitude`; Magnitude's responses carry
  `usage.prompt_tokens_details.cached_tokens`. Set `MLXTOP_PROVIDER_URL` to the
  server root or to the same `…/inference` base your clients use. A server with
  network access enabled needs its Network access key in `MLXTOP_PROVIDER_API_KEY`,
  and the existing remote-auth restrictions apply.
- **MLX-LM, LocalAI, Jan and GPT4All:** `/v1/models` supplies the available model
  catalogue. This is not proof that models are loaded or processing a request.
  Completion usage needs client integration, and missing counts/rates stay
  unavailable. LocalAI aggregate usage is not treated as individual requests.
  Jan's catalogue leaves out the cloud providers' models it lists beside the
  local ones. Jan is detected by its `Jan-Desktop` app and the `jan-llama-worker`
  and `mlx-server` engines in its resources. GPT4All answers 401 while its local
  API server is off; mlxtop says to enable it rather than asking for a key.

### Live readings through mlxtop proxy

Ollama, LM Studio, MLX-LM, LocalAI, Jan, GPT4All and Magnitude can
provide individual usage through the proxy. Server-wide totals cannot
separate individual clients. `mlxtop proxy` sits between the client
and the engine and counts each response as it passes.

Leave the server running and open `mlxtop`. Press `5` to select the
engine if several are running. In another terminal, start one proxy.

**Ollama** listens on `11434` by default.

```sh
mlxtop proxy ollama
```

In a separate macOS or Linux shell, replace `llama3` with an installed model.
This command changes the address for this invocation only.

```sh
OLLAMA_HOST=127.0.0.1:10064 ollama run llama3
```

**LM Studio** uses port `1234` by default. [Start the server](https://lmstudio.ai/docs/developer/core/server)
and load a model.

```sh
mlxtop proxy lmstudio
```

For either engine, point an OpenAI-compatible client at
`http://127.0.0.1:10064/v1`. For a client using LM Studio's native chat API,
send requests to `http://127.0.0.1:10064/api/v1/chat`. Keep mlxtop's
provider address set to the engine. Restore the client's original URL
before stopping the proxy.

Send a prompt. Overview shows the requests in flight, wait for first token
and streaming speed. On completion mlxtop uses the engine's token counts
and timings where available. Press `4` to [inspect the last turn](#agent-turns-in-advisor).

| Option | Meaning |
| --- | --- |
| `--to http://HOST:PORT` | The engine's address. The default is the engine's usual port on this machine. |
| `--listen ADDR:PORT` | The loopback address clients connect to. The default is `127.0.0.1:10064`. |
| `--learn-plan CONTEXTxSLOTS/KV` | Save [local timing evidence](#verify-and-learn-from-a-comparison) for the supplied settings. The label does not configure the server. |

**Request handling**

- It forwards client requests. The proxy measures completion requests to
  `/v1/chat/completions`, `/v1/completions`, `/v1/responses`, `/v1/messages`,
  `/api/chat`, `/api/generate` and LM Studio's native `/api/v1/chat`.
  For native LM Studio chat, reasoning chunks start the first-token timer
  and text chunks mark the first visible answer. The final result supplies
  input, output, reasoning, speed and load time where reported.
- It keeps counts, timings and the engine’s stop reason. Prompt and
  response bodies pass through memory and stay out of logs.
- It adds `stream_options.include_usage` to a streaming OpenAI request that
  sets no stream options, because most engines send no token counts without
  it. The extra usage chunk is removed before the client sees the stream.
  On HTTP 400 or 422 it retries once with the original request. Only a
  successful retry turns off injection for the rest of the proxy run.
  A request that fails twice leaves later usage collection enabled.
- It asks the engine for an uncompressed answer to a completion, so it can
  read it.
- When a client disconnects, the proxy closes its upstream connection.
  The engine decides when to stop work.
- A WebSocket connection is passed through and not counted.

**Limits**

- Live speed uses stream pieces as a token estimate. On completion the
  engine's own output count takes priority. Without a prompt count the
  proxy cannot add a finished request to the size history.
- A request waiting for its first token may be queued or may be reading its
  prompt. The proxy cannot tell which, so mlxtop shows it as reading.
- A request that does not stream is counted when it ends.
- The proxy listens on loopback only and forwards over plain HTTP.
- Requests sent straight to the engine's own port are not seen.
- The proxy must keep running for the client to reach the engine. Run one
  proxy per engine, each on its own port.

The proxy writes `proxy-ENGINE.json` beside the [speed baselines](#usual-speeds-across-sessions).
This includes the listener and upstream addresses, model names, active
requests, up to 128 finished requests, aggregate counts and a numeric
summary of the latest turn. Prompt and answer text stay out of the file.

### Agent turns in Advisor

With the proxy running, press `4` or run `mlxtop --once` for the last
completed turn across its clients. Timing starts after the proxy receives
the request body. A dash means there was no measurement.

| Reading | What to look for |
| --- | --- |
| `first` and `visible` | Reasoning can start before visible text or a tool request. Both times are measured from the start. |
| `In` and `uncached` | Input tokens, the change from the preceding matched call and how many tokens needed fresh computation. |
| `out` and `reasoning` | Output and reasoning token counts reported by the engine. |
| `tool`, `tool results` and `schemas` | Tool time in milliseconds, bytes of string results and bytes of compact JSON schemas. |
| `missing` | Completed requests that lacked an input or output count, out of all completions. |
| Host polls | Peak GPU load, paging rate and memory pressure during this local turn. Concurrent work shares the readings. |

**Match agent turns.** Set `X-MLXTop-Session` to an opaque, distinct ID per
conversation. Otherwise the proxy uses a temporary fingerprint of the
first text user message. Shared opening messages can group unrelated
requests to the same model. The summary excludes message text, tool
arguments, client session identifiers and their fingerprints.

**Measure tools.** For external tools, have the client send
`X-MLXTop-Tool-Ms` on the next request with the preceding execution time
in milliseconds. For LM Studio's native chat, the proxy combines
overlapping intervals from tool start to success or failure, including
argument construction. Native timings take precedence. The proxy removes
both custom headers before forwarding these requests.

A fast request may finish between polls. Remote targets and missing
history cannot supply local hardware readings for the turn.

### Client-reported usage file

A client can append one counters-only JSON object per completed request to a
local JSONL file, then launch mlxtop with:

```sh
MLXTOP_USAGE_FILE=/absolute/path/usage.jsonl ./target/release/mlxtop
```

For all live native adapters, the file supplements polling: completed requests appear
in prompt history while live slots and queue counts remain available. Completed
prompt counts are never combined with an active slot's output to estimate context.
For other runtimes, valid file records take priority over native last-result
reports (and over oMLX polling). An empty or invalid file does not disable
native polling.

mlxtop only reads the file; your client must write the records. Explicit or
detected provider selection filters the file to that runtime. If no runtime is
selected, the newest valid record selects the provider for that refresh.
Each record requires `provider`, a unique `request_id`,
`observed_at` (completion time as Unix seconds), and token counts. `model` is
optional. Example shape (replace the timestamp with the completion time):

```json
{"provider":"mlx-lm","request_id":"req-123","model":"local-model","observed_at":1700000000,"usage":{"prompt_tokens":32768,"completion_tokens":120,"prompt_tokens_details":{"cached_tokens":24576}}}
```

Supported provider names: `omlx`, `mlx-lm` (also `mlx_lm.server`), `ollama`,
`llama.cpp` (also `llama-server`), `lmstudio` (also `LM Studio`), `koboldcpp`,
`localai`, `vllm`, `sglang`, `jan`, `gpt4all`, `mlx-serve`, `splash`, `tensorfold`, `strata`,
`basalt`, and `magnitude`.

Copy only usage counters from the response, with the required envelope above:

| Response format | Counter fields |
| --- | --- |
| OpenAI-compatible usage, including MLX-LM | `usage.prompt_tokens`, `usage.completion_tokens`, optional `usage.prompt_tokens_details.cached_tokens` |
| Responses-style usage | `usage.input_tokens`, `usage.output_tokens`, optional `usage.input_tokens_details.cached_tokens` |
| Ollama native | `prompt_eval_count`, `eval_count`, optional `prompt_eval_cached_count`; decode speed from `eval_count / eval_duration`, prompt speed from the uncached prompt tokens over `prompt_eval_duration`, model load from `load_duration` (all nanoseconds) |
| LM Studio native | `stats.input_tokens`, `stats.total_output_tokens`, `stats.tokens_per_second`, `stats.time_to_first_token_seconds`, `stats.model_load_time_seconds` (sent only after a load); `model_instance_id` is accepted as the model |
| oMLX usage extension | `usage.prompt_tokens`, `usage.completion_tokens`, `usage.prompt_tokens_details.cached_tokens`; prompt speed from `usage.prompt_tokens_per_second` (over the tokens oMLX computed, cached ones left out), model load from `usage.model_load_duration` (seconds, sent only for a load over a second) |
| llama-server `timings`, from any runtime | `predicted_per_second`, `prompt_per_second`, `cache_n` |

For MLX-LM streaming, request `stream_options: {"include_usage": true}` and copy
the final usage chunk. Other streaming APIs may likewise require usage to be
enabled. Do not include prompts, messages, generated text, request bodies or keys
in this file. Use opaque request IDs, unique across server restarts.

The repository includes a standard-library Python helper, `scripts/record_usage.py`.
Call it from your existing client after a completion:

```python
from scripts.record_usage import append_usage

# response is the final response dictionary from your existing API call.
append_usage("/absolute/path/usage.jsonl", "ollama", response)
```

It accepts the response formats in the table for every listed provider, normalizes
native timings into the allowlisted `timings` envelope and excludes response text. For SDK
objects, pass their dictionary representation (for example, `model_dump()`).
For streaming, pass only the final usage-bearing chunk, or LM Studio's final
aggregated response. The helper generates a unique request ID and completion
timestamp; pass `request_id`, `observed_at`, `model` or measured `ttft_ms` explicitly
when needed. When importing a saved response, supply its original completion
time rather than treating the import time as the completion time.

Alternatively, pipe a completed JSON response to the helper:

```sh
python3 scripts/record_usage.py --provider mlx-lm \
  --file /absolute/path/usage.jsonl < completed-response.json
MLXTOP_PROVIDER=mlx-lm MLXTOP_USAGE_FILE=/absolute/path/usage.jsonl mlxtop
```

The helper writes only allowlisted identifiers, counters and explicit timing.
It excludes messages, generated content, reasoning, tool results and keys. New
files have mode `0600` on macOS and Linux. Cooperating writers share a file lock
on every platform, Windows included. On Windows, run it with `python` or `py`
in place of `python3`. It neither proxies
requests nor changes a serving runtime. Python is needed only for this optional
helper, not for mlxtop itself.

Only newline-terminated records are read. Invalid records are skipped, missing
counts remain unavailable, and future timestamps are rejected. Reading is bounded
to the last 256 KiB and at most 128 distinct recent requests for the selected
provider. Duplicate provider/model/request IDs retain their last file record.
The original timestamp
is retained on every refresh; polling an old file does not make its data live.
To retain every completion, the client should keep its own usage history. mlxtop's
sampled journal is not an accounting ledger.

Prompt differences are not labeled as conversation growth: provider request IDs
do not establish that successive requests belong to the same tool loop.

### Runtime detection and endpoint references

Process detection includes Python's `-m mlx_lm.server`, `KoboldCpp.py`, `local-ai`,
LM Studio desktop/engine paths, its `llmster` daemon, and the Bionic app executable
(`Bionic.app/Contents/MacOS/Bionic`). Bionic is labeled as LM Studio. If several
runtimes are running, use `MLXTOP_PROVIDER` to choose which provider supplies telemetry.
Detection alone does not expose request tokens from process memory.

The adapters follow the upstream [llama-server monitoring API](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md)
and [KoboldCpp performance endpoint](https://github.com/LostRuins/koboldcpp/blob/concedo/koboldcpp.py).
Client formats are documented by [MLX-LM](https://github.com/ml-explore/mlx-lm/blob/main/mlx_lm/SERVER.md),
[Ollama](https://docs.ollama.com/api/usage), and
[LM Studio](https://lmstudio.ai/docs/developer/rest/chat).
Native adapters target a single loopback server, without authentication;
llama-server router mode and authenticated monitoring endpoints are not supported.

### Provider API references

The adapters follow the documented read-only APIs:
[Ollama running models](https://docs.ollama.com/api/ps),
[LM Studio model inventory](https://lmstudio.ai/docs/developer/rest/list),
[vLLM metrics](https://github.com/vllm-project/vllm/blob/main/vllm/v1/metrics/loggers.py),
[SGLang production metrics](https://docs.sglang.io/docs/references/production_metrics),
[Jan CLI](https://www.jan.ai/docs/desktop/cli),
[Magnitude API](https://docs.magnitude.dev/api/overview), and
[GPT4All API server](https://docs.gpt4all.io/gpt4all_api_server/home.html).

## Overhead

These measurements are for the mlxtop 3.12.0 dashboard on an Apple M4
with 10 CPU cores, 32 GiB of RAM and macOS 27.2.1. The machine had about
850 processes and no active model server. The dashboard showed Overview
in a 120×40 terminal with default settings.

| Refresh interval | CPU including helpers, % of one core | Dashboard RSS |
| --- | ---: | ---: |
| 1 second (default) | 10.87% | 15.06 MiB |
| 5 seconds (`mlxtop -i 5`) | 4.51% | 14.47 MiB |

To repeat the test from the repository root on macOS or Linux, use
Python 3.9 or later.

```sh
cargo build --release --locked
python3 scripts/measure_overhead.py
```

For an installed build, use `python3 scripts/measure_overhead.py --binary "$(command -v mlxtop)"`.
The [script](../scripts/measure_overhead.py) launches the real dashboard
in a pseudo-terminal with an empty home directory. Local engine detection
still runs. Stop background inference servers if you want a host-only test.

The script alternates intervals for three 60-second runs each and reports
the median result. CPU includes startup, shutdown and helper processes
that mlxtop waits for. It excludes the terminal emulator and the sampling
script. Resident memory (RSS) is the median of one reading per second for
the dashboard process alone. Helper memory is excluded.

Results depend on the OS, process count, available sensors and workload.
On macOS, mlxtop reads CPU, RSS and page-ins on every poll. It looks up
commands for new processes and when a process's start time or short name
changes. At the default interval it rechecks all commands every ten seconds.
An app that replaces itself under the same name and PID may take that
long to appear.

The dashboard checks macOS compressor counters on every poll and runs
`top` less often to [identify processes during compression spikes](#paging).
It waits longer after slow reads. Turn off `compressed_processes` in [Settings](#settings) to skip
that work. `stream`, `serve` and `--once` skip it automatically.

## Platform workarounds

- On Linux, the memory bar and Inspect show the physical size of readable
  compressed swap pools. mlxtop uses [Zswap and Zswapped](https://docs.kernel.org/filesystems/proc.html)
  and the [zram memory statistics](https://docs.kernel.org/admin-guide/blockdev/zram.html)
  for active swap devices in `/proc/swaps`. This memory already counts toward
  used RAM. Compression rates and per-process compressor activity stay
  unavailable. Missing pools can make the reported total a lower bound.
- Without CPU thermal zones, Linux can still read processor temperatures
  from [hwmon](https://docs.kernel.org/hwmon/sysfs-interface.html), including
  coretemp and k10temp. Check the kernel driver and sensor permissions if
  the temperature is missing.
- On Windows, `--once` and the JSON stream show changes in the largest
  runtime process's working set across readings of the same process.
  Compare this with available RAM and commit growth. These measurements
  cannot identify page-file traffic. To investigate hard faults, use
  Windows Resource Monitor's Memory tab alongside mlxtop. Hard faults
  can include file-backed reads.
- For custom ports, mlxtop checks [Windows netstat](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/netstat)
  or Linux `ss` and then `netstat` when `ss` is absent. If the process owner
  is hidden or the runtime is behind a container port mapping, set
  `MLXTOP_PROVIDER_PORT` to the port reachable on loopback.
- For engines without live token counters, use [the local proxy](#live-readings-through-mlxtop-proxy).
  For missing GPU drivers or unavailable sensors, Inspect preserves the
  gaps. A recording from the affected host can be reviewed on any platform.

## Data sources and privacy

mlxtop reads macOS counters from IOKit, `sysctl`, `memory_pressure`, `vm_stat`,
`ioreg`, `notifyutil`, `pmset` and `ps`, and each process's compressed
memory and footprint from `top` (`top -l 1 -stats pid,command,cmprs,mem`,
unless `compressed_processes` is off). On Linux it reads `/proc/meminfo`, `/proc/vmstat`,
`/proc/pressure/memory`, `/sys/class/thermal`, `nvidia-smi` (when present:
the core counters and clock-limit reasons each poll, power, clocks and links
every five seconds, and per-process GPU memory where described above),
the amdgpu files under `/sys/class/drm` and the system `pci.ids` (when present)
and `ps`. On Windows it reads memory, commit charge and the process list
through the Windows APIs (the `sysinfo` crate) and `nvidia-smi` when present.

For supported engines, mlxtop reads configured endpoints and local logs.
From Splash's local log it takes each finished request's number and tool
set (a count and a hash). For local oMLX models it reads the
model's `config.json`, the headers of its safetensors shards (never the
weights) and oMLX's `model_settings.json`, once per model and change.

During normal monitoring, non-GET requests include
oMLX's admin login and Ollama's read-only `POST /api/show` for model details.
The monitoring adapters avoid routes that change state or generate text,
including SGLang's `/health_generate`, `/flush_cache` and its profiler, memory and
session routes, llama-swap's `/unload` and `/upstream/…`, KoboldCpp's
`/api/extra/shutdown`, Foundry Local's load and unload routes and exo's benchmark.
The SGLang adapter asks for `/metrics` alone, never `/health`, which generates a
token by default, and oMLX's port is asked nothing until an oMLX process is
found or oMLX is chosen (see [oMLX telemetry](#omlx-telemetry)), so an SGLang
server listening there unseen is not asked either.

Monitoring sends no synthetic prompts or usage analytics. Two commands
handle inference traffic explicitly. `mlxtop proxy` forwards client requests
to the configured upstream. [`mlxtop compare`](#verify-and-learn-from-a-comparison)
sends synthetic prompts to the loopback endpoints you name. Those servers
may forward requests elsewhere. Check their configuration before benchmarking.

`--once --json` and `mlxtop stream` write snapshots to standard output.
The metrics server (`mlxtop serve`) binds to loopback. Any local user or
process can read its responses. These exports omit process names, command
lines and process IDs. During a compression spike, process names appear
on screen and in the Journal. The diagnostic log records the size,
duration and process count without names.

Besides configuration, logs and recordings you request, these files can
appear in the [local state directory](../SECURITY.md).

| File | When it is used |
| --- | --- |
| `baselines.json` | [Usual speeds across sessions](#usual-speeds-across-sessions), controlled by **Keep usual speeds** in Settings. |
| `proxy-ENGINE.json` | [Proxy request metadata](#live-readings-through-mlxtop-proxy) for the selected engine. |
| `advisor-trials-v1.json` | Trial results from `compare` or `proxy --learn-plan`. [Learning](#verify-and-learn-from-a-comparison) is independent of the baseline switch. |

Provider credentials are read only when needed and are never displayed. See
[SECURITY.md](../SECURITY.md) for responsible vulnerability reporting and the
remote-authentication boundary.

## Development

Run the same checks used by CI:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
python3 -m unittest discover -s scripts -p 'test_*.py'
cargo build --release --locked
```

CI also enforces at least 90% production Rust line coverage on macOS and Linux.
Run `scripts/coverage.sh` after installing cargo-llvm-cov and the matching LLVM
tools. The [coverage instructions](../CONTRIBUTING.md#coverage-gate) explain
setup, the test-file exclusion, reports and the HTML view.

For UI changes, test both the interactive dashboard and `mlxtop --once` and
include a terminal screenshot with the pull request. See
[CONTRIBUTING.md](../CONTRIBUTING.md) for design boundaries and contribution
licensing. The longer-term provider and architecture plan is documented in
[OPEN_SOURCE_ROADMAP.md](https://github.com/maximpri/mlxtop/blob/main/OPEN_SOURCE_ROADMAP.md).

## Deployment helper

### Private RC testing over SSH

Use Python 3.8+ and an SSH alias or `user@host`. To build on the oMLX server
and download the result to this Mac, run this in the server's RC checkout:

```sh
python3 scripts/rc.py build --stage-for-fetch
```

Then on this Mac:

```sh
python3 scripts/rc.py fetch omlx-server
python3 scripts/rc.py run
```

You can also build this Mac's working tree and test it on the server:

```sh
# Build the current working tree and stage it separately on the oMLX server.
python3 scripts/rc.py push omlx-server

# Test the server's staged RC in an SSH terminal (q exits).
python3 scripts/rc.py run omlx-server
python3 scripts/rc.py run omlx-server --once

# Download a staged server RC to this Mac and test it locally.
python3 scripts/rc.py fetch omlx-server
python3 scripts/rc.py run
```

Replace `omlx-server` with your SSH host alias. `push`, `fetch` and remote `run`
accept `--port`, `--identity` and `--dry-run`. `run --record FILE` also
appends every sample to `FILE` on the machine that runs mlxtop, so a session
that showed a problem can be replayed later with `mlxtop replay FILE`. To
test only on this Mac, run `python3 scripts/rc.py build` followed by
`python3 scripts/rc.py run`.

`rc.py` accepts only an `X.Y.Z-rc.N` version in `Cargo.toml`. When a script
runs `push` without a terminal, give it `< /dev/null` so the command never
waits on input.

The build includes uncommitted changes and requires Rust plus the native build
tools. On macOS it selects the SDK belonging to the active Xcode toolchain.
The other host only needs Python 3 and a compatible OS/CPU architecture. A
Mac binary cannot run on Linux; build on a matching host before transferring.
Running locally measures this Mac; remote `run` measures the oMLX server.

Each artifact records the RC version, revision, dirty state, platform and a
unique build ID. Transfers verify SHA-256, reject incompatible platforms, and
check the executable's version before switching the separate RC symlink.
Local artifacts live in `target/private-rc/releases`; the local test command
uses `target/private-rc/current/mlxtop`. Remote RCs live in
`~/.local/share/mlxtop/rc/releases`, with `current/mlxtop` pointing to the tested
candidate. Failed verification leaves the previous RC active. Earlier builds
are retained. Neither stable `mlxtop` installations nor oMLX services are changed.
This workflow creates no Git tag, push, GitHub release or public download.

### Versioned deployment

The optional deployment script creates versioned remote releases and
updates a `current` symlink. A binary-only deployment sends only the locally
built executable:

```sh
cargo build --release --locked
BUILD_ON_REMOTE=0 ./scripts/cicd.sh --host example.local --user deploy
```

To deploy a release that GitHub-hosted runners built instead of building at
all, pass its tag. The script picks the archive for the remote's platform and
verifies it against the release's `SHA256SUMS` before installing:

```sh
./scripts/cicd.sh --release v3.1.0 --host example.local --user deploy
```

Useful overrides:

```text
REMOTE_DIR                 remote install root (default: $HOME/mlxtop)
SSH_KEY                    private key for SSH/SCP
BUILD_ON_REMOTE            1 to build on target, 0 for binary-only install
RELEASE_TAG                deploy this GitHub release (same as --release)
KEEP_RELEASES              release count to retain
RESTART_COMMAND            optional restart hook
HEALTHCHECK_COMMAND        optional post-deploy check
```

## Build a macOS disk image

Start with a release payload containing the `mlxtop` binary, documentation,
`LICENSE`, `THIRD_PARTY_NOTICES.md`, and a `licenses` directory with the dependency
and Rust standard-library notices. Package it on macOS:

```sh
./scripts/package-dmg.sh path/to/release-payload target/dmg-release
```

This creates a compressed DMG containing `Install mlxtop.pkg` and installation
instructions, plus a `SHA256SUMS` file beside the DMG. The package installs the
command in `/usr/local/bin` and documentation and notices under
`/usr/local/share/mlxtop/<version>`. It requires an administrator account.
The build script creates an unsigned package and does not notarize it.

The Terminal installer in `scripts/install.sh` downloads the same DMG, verifies
its checksum, and extracts the package to install the command in `~/.local/bin`
without sudo. Use the installer linked from the current README; the original
installer in the historical v1.0.0 source tag used the superseded tarball.

## Simulation

### Simulate a Mac

Select an Apple silicon chip and unified memory size on any supported host.
If you omit the memory size, the profile uses its starred default. The
default host for `--simulate-mac` or `--simulate-platform macos` is an
M4 Max with 64 GiB. The list shows representative CPU and GPU core counts.
A memory size can select a different chip configuration.

```sh
mlxtop --simulate-mac list
mlxtop --simulate-mac m1 8
mlxtop --simulate-mac m4max 64 --simulate-at 25
mlxtop --simulate-mac m3ultra 512 --simulate-at 44
```

The `SIM MAC` header marks a synthetic oMLX workload. GPU allocations count
once within wired memory. Occupied KV blocks, prefill buffers, compression,
swap and disk activity change with the workload. Hosts with 8 GiB use a
3B example. Hosts with 16–24 GiB use 8B. Larger profiles use 32B.
Chip bandwidth sets the decode budget. The working-set ceiling, throughput,
power and temperatures are illustrative. Use a recording from an actual
Mac to review measured behavior with `--simulate-recording run.jsonl --simulate-platform macos`.

#### Reproduce a CI failure

```sh
python3 scripts/uat.py                       # build and run the suite
python3 scripts/uat.py --full --binary target/release/mlxtop --captures target/uat
mlxtop --simulate-mac m4max 64 --simulate-at 25 --simulate-screen 166x42
mlxtop --simulate-nvidia 4x5090,2x6000 --simulate-platform windows --simulate-at 25 --once --json
```

The first two commands run from a source checkout. A failed check exits
with a nonzero status. Captures are opt-in. The suite checks the release
binary on all three simulated platforms, including the dashboard at
80×24 and 166×42. It covers the queue at poll 11, decode at 20, prefill
at 24, SSD restore at 25, swap-out at 29, a pause in paging at 33, swap-in
at 38 and recovery at 44. Add `--full` to compare JSON and both frame
sizes at every poll across two runs. CI and private RC builds run this
extended check automatically. Windows reports excess commit and leaves
unsupported paging rates blank.

`--simulate-screen WIDTHxHEIGHT` draws one plain-text Overview without a
terminal, then exits. Valid sizes are 60–400 columns by 16–150 rows.
Use `--simulate-at` to pick a poll. Synthetic charts include the earlier
polls automatically. Synthetic time starts at noon UTC and advances one
second per poll. Request timestamps and chart ages follow this same clock,
including when the dashboard is paused. Simulated static reports and screen captures use default
settings for repeatable checks. Interactive previews use your settings.
Simulation JSON includes `simulation.mode` and `simulation.poll`. A normal
live report omits these fields. The suite exercises rendering and analysis.
Native driver, OS counter and real engine behavior still need hardware tests.

### Simulate NVIDIA GPUs on a Mac

Choose 1–16 simulated cards. No NVIDIA driver is required.

```sh
mlxtop --simulate-nvidia list                   # IDs and per-card limits
mlxtop --simulate-nvidia h100 4                 # four H100s
mlxtop --simulate-nvidia 2x4090,1xh100 --simulate-platform linux
mlxtop --simulate-nvidia 2x4090,1xh100 --simulate-platform windows
mlxtop --simulate-nvidia 4                      # four RTX A6000s
mlxtop --simulate-nvidia 4x5090,2x6000 --simulate-platform linux --simulate-at 29
mlxtop --simulate-nvidia 1x5080 --once --json  # one snapshot
```

Simulation starts in the normal Overview. Choose `--simulate-platform linux` (default on macOS and Linux) or `--simulate-platform windows` (default on Windows). The header shows `SIM LNX` or `SIM WIN`. The simulated engine supplies example requests and SSD cache data. Actual engines vary in what they report. The Windows preview leaves process disk rates, GPU process allocations and paging rates unavailable, just as the Windows collector does. Both previews use the host terminal and your local settings. They cannot test drivers or native OS collection.

Press `g` in Overview to open the GPU view. The load rows name each GPU and the matching VRAM rows show used and total memory. The VRAM header sums installed capacity. Use `[` and `]` to change the selected card, `t` to switch between workload and sensors, `Esc` to restore Overview and `4` to open Advisor.

With a runtime connected, the charts below the cards show the whole engine. Prompt sums the input tokens of running requests when available. It falls back to the reported prompt count or a labeled server median. Prefill and decode show tokens per second. KV cache shows occupancy or available space. Cache reuse shows the share of prompt tokens served from cache. The I/O trace sums runtime reads and writes, with separate current rates and SSD cache usage when available. A dash marks a missing reading. Power, temperature, clocks and compute processes remain available with `t`.

**Reading the Overview.** `Model` is the reported model size. `Host RSS` sums the resident sizes of runtime processes, which can include shared pages more than once. `LLM VRAM` sums allocations attributed to matching runtime PIDs on the cards. A dash means attribution is incomplete or unavailable. The memory panel and device table include other users of the cards. Model weights already count toward the runtime allocation when loaded on the GPU.

**Reading the charts.** On macOS, Linux and Windows, generation uses solid cyan bars and prefill uses blue bars. A small tick marks a measured pause in generation. Prefill stays clear between bursts. Single-row GPU histories use solid sparklines. Taller charts show solid bars for load, power and temperature. A bright edge above a shaded area shows the history of RAM, VRAM or KV cache occupancy. Missing readings leave gaps. When there’s room, the row above the bars shows the minimum, average, 95th percentile and maximum of the visible samples. These include measured zeroes and skip missing samples.

On the Mac and NVIDIA inference dashboards, press `,` to pause and go back one poll. Use `,` and `.` to compare samples, then Space to resume. Read the historical summary under the current status. The card table and chart headings keep the latest values. Use `+` and `-` to change the time window. The per-request rate averages the reported rates of decoding requests when the roster is complete. Latency uses the engine's reported first-token and inter-token percentiles. The small traces follow the medians. Missing readings leave gaps.

**Reproduce memory pressure.** `--simulate-at N` starts on a particular poll. With `--once` it reports just that poll. Without a starting poll, the demo advances through a repeating 48-poll cycle. One poll represents one simulated second. On Linux, polls 24–31 write 256 MiB per poll to swap. Polls 32–34 hold 2 GiB. Polls 35–42 read it back, then the system recovers. The Windows collector shows commit above physical RAM. Its paging I/O rates are unavailable. The simulation uses both platforms' memory accounting rules without allocating the memory on your computer.

**Replay captured NVIDIA readings.** Run `mlxtop --record run.jsonl` on the target Linux or Windows host. Quit after the scenario, then open the file on the test computer with `mlxtop --simulate-recording run.jsonl --simulate-platform linux` or `--simulate-platform windows`, matching the source. The `REC` header identifies playback. One captured sample advances per refresh. Playback pauses on the last sample. Press Space to restart or add `--simulate-at N` to start at a particular sample. The file must contain 1–3,600 complete samples from `--record`, up to 64 MiB. JSON snapshots from `--once` use a different format. Keep recordings private as they can contain model names and device identifiers. Process command lines are omitted. New recordings retain the aggregate runtime VRAM value when available. Older files can lack this field. The dashboard recalculates findings with local settings and the history seen so far.

Both modes skip live sampling and saved speed baselines. Exit and launch normally for live monitoring.

**How to read the estimates.** `6000` and `pro6000` select the RTX PRO 6000 Blackwell (96 GiB). `a6000` selects the RTX A6000 (48 GiB). The demo treats nominal memory sizes as GiB. Advisor assumes equal shards. Two 24 GiB cards and one 80 GiB card have 128 GiB installed, but equal shards can use only 3 × 24 = 72 GiB. A single 16 GiB card runs a smaller 8B example with 5 GiB of weights. The other setups use a 32B example with 20 GiB of weights.

The demo estimates decode speed by dividing 60% of the slowest card's bandwidth times the card count by the weight size in bytes. It divides this rate by `1 + 0.10 × additional cards` for synchronization and by `1 + 0.65 × additional active requests` per request. During a simulated transfer, decode speed and core load scale to 55% of their usual values. The demo reserves a 4 GiB KV pool, reduced to 2 GiB on the single 16 or 24 GiB card examples, with 32 KiB per token. Each worker holds 512 MiB of persistent GPU workspace and 1 GiB of host RSS. Another process holds 1 GiB on each card. Active requests, prefill and SSD restores add temporary GPU buffers within each card's available memory. The KV pool stays reserved when occupancy changes. For two 5090s and two PRO 6000s at idle this gives 20 GiB of weights, 26 GiB of runtime VRAM, 30 GiB of total VRAM use and 4 GiB of host RSS. At poll 24 the temporary buffers raise runtime VRAM to 31.5 GiB and total use to 35.5 GiB. These are illustrative assumptions. The synthetic workload includes example request and storage data that a standalone engine may omit. Use captured readings and benchmarks for performance decisions.

Profile references include NVIDIA's [GeForce 3090](https://www.nvidia.com/en-us/geforce/graphics-cards/30-series/rtx-3090-3090ti/), [4090](https://www.nvidia.com/en-us/geforce/graphics-cards/40-series/rtx-4090/), [5080](https://www.nvidia.com/en-us/geforce/graphics-cards/50-series/rtx-5080/), [5090](https://www.nvidia.com/en-us/geforce/graphics-cards/50-series/rtx-5090/), [RTX A6000](https://www.nvidia.com/en-us/design-visualization/rtx-a6000/), [RTX PRO 6000](https://www.nvidia.com/en-us/products/workstations/professional-desktop-gpus/rtx-pro-6000/), [L40S](https://www.nvidia.com/en-us/data-center/l40s/), [A100](https://www.nvidia.com/en-us/data-center/a100/) and [HGX systems](https://docs.nvidia.com/reference-architectures/hgx-ai-factory-h100-h200-b200/components).
