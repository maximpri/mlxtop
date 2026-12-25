# mlxtop UX design rules

These rules apply to the terminal UI and to reviews of UI changes. Extend the
existing visual language before introducing a new convention.
The [shared chart specification](CHART_SPEC.md) governs all chart colors,
units, automatic ranges, consolidation and history behavior.

## Naming and typography

| Element | Convention | Examples |
| --- | --- | --- |
| Navigation | Title case | Overview, Processes, Journal |
| Operational section heading | Uppercase | RECENT JOURNAL, LLM PROCESSES |
| Chart title | Lowercase words; preserve acronyms | prompt load, generation, prefill, GPU |
| Status or compact metric label | Uppercase | LIVE, LAST SEEN, QUEUED, PREFILL, HISTORY |
| Explanation or suggested action | Sentence case | Inspect added context or large tool results. |
| Keyboard hint | Match the actual key and use a short action | p pause, Home latest |

Charts at the same level must use the same title casing, weight, spacing and
border treatment. A chart does not become an operational section merely because
it spans the full width. Preserve standard units and names: tok/s, GiB, GPU,
oMLX and MLX. Use bold for the primary reading or status, not every line.

## Say it once, show it if you can

- Every line of text must tell the operator something the screen does not
  already show. Delete labels that describe the interface ("Includes file
  cache", "older → now", "auto", a SCOPE line), restate a chart, or report a
  normal state ("THERMAL nominal", "0s old").
- Prefer a graphic to words: an icon for a verdict (✓ ▲ ✖, → for an action),
  a meter for a share of capacity, a mark per item for small counts (`●`/`○`),
  a progress bar with time left for work under way, and a spinner for
  activity. Motion means the sample clock advanced; a still spinner means
  sampling stopped.
- Name shared context once. The chart window and refresh interval live in the
  top bar, not in every chart title.
- Show notes only when they are actionable or explain a missing reading. An
  empty panel is one line, and its rows go to panels with data.
- Graphic elements still need a readable label or value beside them, and
  color alone never carries severity.

## Information hierarchy and space

- Overview answers: what is running, is it healthy, what is limiting it, and
  what should the operator inspect? Host-critical resources come first:
  memory (pressure and composition), the runtime's cache and paging, then prompt size,
  which drives KV-cache memory. Throughput is the outcome and stays compact.
- Charts show trends and comparisons. Keep their primary reading, units and
  freshness adjacent. Keep supporting explanations shorter than the chart.
- Use thin rounded borders (`╭─╮│╰─╯`) per sibling panel on a flat canvas,
  skipping borders only on compact panels (`height <= 4`) when doing so saves
  screen space. Place a dense full-width runtime strip above the histories;
  do not wrap charts in nested boxes.
  The runtime card owns the provider, engine, model and status badge, and on
  its bottom edge the hardware identity, cores, the chip's published peak
  memory bandwidth (a muted fact, the first field to drop), GPU memory meter
  and the runtime's memory and CPU; thermal state appears only when it is not
  normal.
  Put a fixed borderless assessment below it: an icon and the finding, with
  evidence only when something is wrong, then a second line only for the next
  check (→), a missing reading worth knowing about, or, under a healthy
  verdict while decode runs near the best this machine has reached, what
  would make it faster (a muted note). Lead with the verdict:
  with no runtime detected, show a neutral `● Host monitoring only` and
  setup keys unless a host problem needs attention. With a runtime,
  when nothing is actionable and OS pressure is normal, say
  `✓ Healthy · no bottleneck` in green; high GPU use is evidence, never the
  headline. Findings use sentence case. Use `d` for full evidence and runtime
  setup; do not add another diagnosis card. A critical alarm replaces the
  assessment, never the runtime card.
  Show each fact once. The runtime card's title repeats runtime prompt counters
  only when they differ from the request shown in prompt load.
  Every row shares one grid of three equal columns, so panel edges line up.
  The host row takes all remaining height (at least six rows): memory, cache
  and paging. The memory reading slot shows PRESSURE. Its body is headroom,
  never a resident percentage, which reads as an alarm on a machine whose
  cache is full and whose pressure is normal: a GPU meter of wired memory
  against the GPU wired limit, with what is left under it; a RAM meter of
  what is in use (wired, app, compressed) with file cache as its last
  segment, and what is left (free plus cache); under it, how much more
  context fits, in tokens per request in flight (`≈37k tokens at 2
  requests`): a forecast in muted text, never a grade, and the first row to
  go when rows run short; and a trace of what was left over time, each
  sample in its pressure colour. Short panels keep the two meters. Without
  composition counters the line tracks occupancy. The plot keeps the panel background.
  Compression charts compress + decompress traffic (the compressor's size is
  in the memory legend, not repeated as a share of RAM); paging includes the
  swap capacity bar. Prompt history spans two
  columns of the next row (about 28% of the height, nine to fourteen rows; one
  line until the first request); compression and queue stack in the third, and
  on Linux, which has no compressor counters, the queue takes it alone. Each
  prompt bar carries its cached share as a green segment. The KV cache panel
  charts the KV cache hit rate over time; while the runtime's disk moved in
  the window, read and write lanes sit under it. Its bottom edge gives the
  hits' tiers (`RAM 88% · SSD <1%`), the prefill time the cache saved, what
  the SSD tier is doing and how much it holds, the most that fits. Reads made while decoding, with no prompt prefilling and no
  prompt-cache block loaded, are weights (an engine streaming MoE experts):
  those samples are blue, and a blue `weights` bar gives the share of
  decoding that read from disk with the median decode speed then and from
  memory. Its title is the KV cache hit rate, the share of the session's
  prompt tokens served from cache, with the prefill time that saved at the
  median measured prefill speed. Where the cache tier counts its own hits, one
  bar splits them: green from memory, cyan loaded back from the SSD (never
  thinner than a cell when it served any), dim computed; a second bar is the
  last prompt's hit rate. The runtime's disk traffic is charted beneath (a
  sparkline when short, never a sentence). An external KV cache is meant to
  fill, so the SSD row gives its size and what it did this session (blocks
  loaded back, saved, evicted), not a fill bar, and the bottom edge says what
  the SSD tier did last: loading, saving or evicting prefixes, or idle.
  Without OS disk readings (remote or non-macOS runtimes) it plots each
  interval's reuse. Generation,
  prefill and GPU take one column each in a seven- to ten-row row (four on
  short terminals, where readings stay in the titles). Journal grows from five
  to ten rows on tall terminals; everything else goes to the host row.
  OS footprint remains in Processes and the static report, without a chart.
  Show measured latency beside Journal when space permits.
- Requests are named by their number, `#14`, counted in arrival order since
  mlxtop started, the same in prompt load, the queue, the generation lanes and
  Journal. A runtime's own id is a hash nobody relates to; exports keep it.
- When the runtime lists its requests, Queue is a bar per request in
  arrival order, newest at the right, beside prompt load's bars for the same
  requests: tokens there, seconds here. A bar stacks what it waited (`░`),
  its prompt (blue) and its answer (cyan), whole cells filled so a bar is one
  block; its number and total time are under it. Nothing scrolls with the
  clock. The bottom edge keys the parts and gives the worst seen (`2 at once
  · longest wait 3s`), the worst first when both do not fit.
- Paging is one panel: a lane each for swap, file I/O and compression, name
  and reading on the left, history on the shared time axis in each sample's
  grade. A quiet lane keeps two rows; the title says whether any of it can
  slow the model.
- Enlarged, Queue lists the requests in the server now above its bars,
  one row each in fixed columns: a state mark (`◐` prefill, `●` generating,
  `○` queued), the uppercase state, the request's number,
  then the phase's own indicator: a progress bar and percentage while
  prefilling, tokens out and tok/s while generating (`—` without a rate), and
  prompt size while queued. Readings share the right edge. Work under way
  leads, so a short panel never hides the prefill holding the others up.
  Runtime counts sit in the top border (`●2 ○0` when narrow); `+N more` in
  the bottom border names rows that did not fit. Enlarged, the list sits
  above the history. The id goes first when width is short.
- Progress percentages round down: unfinished work never reads 100%, and
  less than a second left reads `<1s`, never `0s`.
- At very short chart heights, use percentage capacity bars and exact readings
  instead of one-row traces with misleading axes. Preserve units on standalone
  narrow rate charts. Keep an accessible help hint and separate chart/view keys.
- Give prompt history nine to thirteen rows on regular terminals (more on tall
  terminals, see above), seven on
  short macOS terminals and six with a compact NVIDIA table. Journal gets
  five rows on regular terminals (three event lines) and no compact preview; the full Journal is available with `3`. Wrap summaries to at most
  two rows, align time/state columns, and mark shortened messages.
- Keep a one-row header for views and sampling state (heartbeat, interval,
  shared window), and contextual controls in a bottom bar. Show current readings in chart headers, moving detailed
  window statistics into expanded views. Help and quit remain accessible.
- Empty and populated states have the same layout. Keep dimensions stable
  through live pressure, queue spikes and idle transitions; alarms and colors
  provide changing emphasis. The selected chart can always expand for detail.
- Keep exact selected values readable independently of bar height. Give prompt
  history its full allocated width, with a compact token-count label beneath every
  visible bar. Reserve enough width per request to keep these labels readable
  at every zoom level; anchor the newest bar at the right with fixed slot spacing,
  including a single request. Retain older requests through history navigation. Keep a
  single numeric size summary in the bottom border. Do not put long
  request IDs or raw payloads in Overview; use Journal for request detail.
- For NVIDIA devices, put a compact per-card comparison directly below the
  operational summary. Preserve utilization, VRAM used/total and temperature
  on narrow terminals; add load state and a VRAM bar when width permits, then
  power against its cap, clock against its maximum, memory activity and the
  PCIe link, each only when a card reports it. A GPU without memory of its
  own (an AMD APU, DGX Spark) shows the RAM it holds, never a VRAM meter. Use
  `[` / `]` to select cards and reveal overflow, with the visible range labeled.
  Keep card identities distinct and label the combined utilization `GPU max`.
  What holds a card back (its power cap, a low clock, a slow link, who holds
  its memory) is said in Diagnostics, never painted.
- At narrower widths, remove secondary detail before clipping primary values.
  Keep status, throughput, request sizes and resource readings available. Avoid wrapping chart
  headers or allowing long identifiers to displace readings.

## Color and emphasis

Use the existing palette; do not introduce per-widget color schemes.

| Role | Treatment |
| --- | --- |
| Healthy or favorable measured condition | Green plus a label or value |
| Condition worth inspecting | Orange plus an explicit reason |
| Critical measured condition | Red plus an explicit reason |
| Chart identity | Existing metric color; a title color alone is not severity |
| Live request in prompt history | Cyan plus LIVE |
| Historical request in prompt history | Blue plus LAST SEEN or REPORTED and age |
| Queued request in prompt history | Hatched bar plus QUEUED |
| Prompt size changes | Muted numeric comparison; never warning markers on bars |
| Resident RAM | Bytes and percentage; the PRESSURE label and the history's ribbon carry OS pressure severity |
| RAM composition | Wired blue, app cyan, compressed and cache two greys of different lightness, free empty; softened toward the panel in the history |
| GPU utilization | Green/orange/red configured load bands with a numeric reading and load label (`within target`, `busy`, `saturated`) |
| Throughput | Generation uses cyan bars and prefill uses blue bars. Both start at zero. Missing readings leave gaps. |
| Impact | Yellow, on every time chart, and used for nothing else: the samples of a slowdown or stall on the generation chart, and the readings unusual beside it on their own charts. People react to colour, so a reading that is unusual while the model keeps its speed is not painted |
| Cache reuse | Green from 50%, orange from 20%, red below 20% (prompt CACHED share from 4,096 tokens) |
| Queue waiting series | Orange only while requests wait in view; muted at zero |
| Supporting text, unknown data, historical advice | Muted |

Never require color alone to interpret severity, freshness or selection. Use
text, symbols and values alongside it. Text uses text colors; a series color
belongs on its swatch, line or bar, not on the words beside it. Large filled
areas use softened colors, keeping saturated color for
lines, bars and marks. Preserve captured severity
colors in time-series history instead of recoloring old samples on refresh.

## Metric truth and operator advice

- Keep implementation scope within mlxtop. Use existing provider interfaces
  and operating-system metrics; do not patch, inject into, reconfigure or
  restart serving runtimes to obtain counters. Omit unavailable-only dashboard
  summaries rather than filling operator space with implementation limitations.
- Unknown is `—`, not zero. Distinguish idle, stale, live and reported data.
- Show observation age for retained request values. Redrawing must not refresh
  their timestamps. Label historical assessments HISTORY.
- State chart units and scales. Only percentage charts use 0–100; numeric
  axes automatically fit visible observations in their actual units. These
  display ranges are not model or hardware limits. Retain exact selected
  values. Keep time-series gaps disconnected and never drop captured samples to fit a plot.
- Compare like-for-like provider/model observations. Say previous observed
  request; do not assume conversation membership or a tool loop.
- Show cache reuse only when reported for that request. Do not substitute an
  aggregate cache metric or infer latency from token counts alone.
- The prompt-load headline is the selected request's exact input-token count,
  including cached tokens. Keep that total prominent when browsing history or
  zooming; cached and uncached segments partition the same total.
- Stacked prompt bars use green for reported cached tokens, and cyan/live or
  blue/historical for the remainder. Unknown cache reuse stays unsplit. Prompt
  changes appear numerically; do not mark growth as an alarm. `↑` marks scale
  overflow. Keep the selected `▲` beside its bar's size label. Compact labels
  use `k` for thousands of tokens and `M` for millions, never KB. The selected
  observation's local timestamp (Journal's zone; labeled UTC only when the
  offset is unknown) stays in the headline when it fits; output speed
  takes priority on narrow panels, with full metadata in the expanded view. Horizontal spacing
  represents request order.
  Cache availability must not alter bar height. Partial cells that cannot fit
  both segment colors and empty space stay unsplit in the request color; the
  selected readout retains the precise count and reported cache reuse (`CACHED`).
- Keep OS process memory in Processes and the static report, attributed to its
  PID and source. Keep footprint, RSS and allocator counters distinct.
- Suggestions must follow visible evidence. Prompt history emphasizes actual
  token counts and the recent median. GPU utilization alone establishes
  neither a slowdown nor a compute bottleneck. Diagnostics should pair a
  measured throughput drop with what else was unusual, and give a short
  testable next step.
  Measure decode speed as tokens produced between polls, not a runtime's
  average since the request began, which hides a stall. A generating request
  with no token for 1.5 s has stalled: say so first, with what the host was
  doing meanwhile, and journal its end with its length.
- Count decode efficiency per verify pass, never per token: with a draft a
  pass emits several tokens, and per token a healthy server reads 450% of its
  chip's peak. It is an estimate: say so in its words, never colour it, and
  show nothing when an input is unknown or it comes out above 100%. Judge it
  against the best this machine has reached with the model, not the
  published peak, which no chip reaches.
- Find slowdowns by anomaly detection, with one rule for every signal. A
  signal has a usual value (the middle of its last 300 samples taken while
  generation ran at its usual speed) and a usual spread (how far it
  ordinarily strays from that). A sample is unusual when it is at least 3.5
  spreads from the usual value and far enough to matter. A runtime whose
  speed swings between 20 and 120 tok/s has a wide spread and those swings
  are usual; one that holds 50 ± 1 shows a drop to 38. Fixed percentages do
  not survive speculative decoding: replayed over 76 minutes of one server's
  generation, the 10% rule this replaced journaled 474 slowdowns; this rule
  journals 8.
- Generation speed depends on the work, so its usual speed is the usual
  speed of similar work: earlier samples with as many requests writing at
  once (1, 2, 3, 4 or more) and a context (prompt and output, together)
  within a factor of two. On one server's week of 4,725 requests a lone
  answer ran at 83 tok/s with under 1k tokens of context and 54 tok/s with
  64k–128k, and each answer ran at 73, 55, 43 and 31 tok/s with one to four
  writing at once. Judged against all requests alike, 10.3% of them were
  slow; against similar ones, 3.5%. Work not seen before has no usual speed
  until eight samples of it have been: it is learned, never judged against
  different work. Request count and prompt size are therefore never a
  slowdown's reason.
- Compare like with like within similar work, one sentence per rule. "With a
  draft model, speed is judged per verify pass, so a change in how well the
  draft guesses is reported as the text, not as a slowdown": where the
  runtime counts tokens per pass, earlier speeds are taken at this sample's
  count. On one Mac Studio thinking off ran 123 tok/s at 7.8 tokens a pass
  and thinking on 88 at 5.55, both about 15.8 passes a second; over 8,088 of
  its requests the passes a second within a context band did not move with
  tokens per pass. "Speed is compared with earlier work at a similar depth,
  after allowing for the cache each token reads": with the model's weight
  and KV bytes known, earlier speeds are scaled by
  (W + kv·t_then) ÷ (W + kv·t_now), since a KV-heavy model loses about a
  quarter from 16k to 32k inside one factor of two. The bytes model, not a
  slope learned from the session, because it needs no depth spread to learn
  from and cannot learn a slowdown as depth; on a hybrid model it explains
  half of what depth costs and leaves at most 8% per doubling. Judged per
  pass, the usual speed on the edge follows the text, beside the draft's
  share (`draft 64% · usual 87.5`).
- Generation is slow when it is unusually far below the usual speed for its
  work, by at least a fifth and 2 tok/s, for three samples in a row. A slowdown ends
  after three samples back at the usual speed (`RECOVERED`). The usual
  values are fixed while it lasts, so a slowdown that is still going on does
  not become usual by going on. It waits while nothing generates, and is
  over after 30 idle seconds.
- A slowdown's reason is whatever else is unusual at the same time, judged
  by the same rule against its own usual value: thermal limiting, memory
  pressure, paging, requests recomputed because the KV cache was full (a rise
  in the runtime's count of preempted requests), the runtime's disk work, a
  prompt prefilling beside the answer, compression, the queue, model and
  Metal memory, the runtime's CPU, and a GPU left idle. The host's limits
  come first when several are unusual; an idle GPU comes last, because it is
  what a slowdown looks like and a reason only by itself. Each
  is said beside its usual value (`paging 96.0 MiB/s (usual 2.0 MiB/s)`,
  `2 waiting (usual 0)`). A signal at its usual level is not the reason,
  however high that level is. With nothing else unusual, say so
  (`nothing else unusual`): never guess. Such a slowdown becomes the usual
  speed for that work after 30 s (`SETTLED`).
- Usual speeds are kept across sessions, numbers only, in one private file
  per user: for each machine, runtime, model and quantization, runtime
  version, draft, band of context and number of requests writing, the latest
  speeds held outside slowdowns, never one adopted by the settle rule; with a
  draft, verify passes only, since tokens a second are also the text. Work a
  session has not yet done is judged against them from its first sample,
  until the session has its own usual for it (eight samples). One
  sentence: "This model now generates N% below its usual from earlier
  sessions at this depth, since <runtime> <old> became <new>", the update
  named only when the version is known then and now and differs. It is said
  in Diagnostics from the first judged sample and becomes a slowdown, with
  its colour and Journal row, only as any other does; once it ends, the
  session judges itself and it is not told again. The first time the file is
  created one `SYSTEM` row says where it is and that Settings turns it off.
- Journal writes a slowdown's start once, each further reason once, and its
  end. A slowdown that repeats the last one's reason within a minute is the
  same story: no new rows.
- Anomaly detection is visible all the time, but drawn only when it
  matters. A healthy generation chart's bottom edge says what it judges
  against (`tok/s · ┄ usual 30.0 for 2 requests · 131.2k context`), and a
  grey dashed line marks that speed, so a fall shows before it is called a
  slowdown. During a slowdown the line turns solid yellow, so the gap under
  it is the drop. The line is one level, the current usual speed: a
  per-sample dashed line that stepped with the work was tried in 3.3.0 RCs
  and read as stray dots.
- Several answers at once share the model, and the summed speed hides
  which one gets less of it. When concurrent requests have individual rates in the
  window, generation and prefill each use one scale across request lanes.
- Performance is the prompt read as well as the answer written. With no
  answer being written, prefill speed is judged by the same rule against
  earlier prefills of similar prompts, with its own usual values, and a slow
  prefill is drawn on the prefill chart as a slow answer is on generation's.
- Colour means impact. The app exists to find what limits the model, so
  nothing is painted for being unusual alone: an unusual reading of the host
  (thermal, pressure, paging, disk, compression, memory, runtime CPU, idle
  GPU) while generation keeps its usual speed is listed in Diagnostics and
  keeps its colour. The workload (requests, prompts, the queue) is never a
  finding on its own: it changes because someone asked. A reading that stays unusual for
  30 s with speed still usual becomes its usual value; one that comes and
  goes widens its usual range. None of this is journaled: the Journal is
  for slowdowns.
- Draw a slowdown with the same colour, on the samples it concerns, and
  nowhere else. Its samples are yellow on the generation chart, and so are
  the samples of each signal that was unusual with it on that signal's
  chart: the two line up by eye. No chart is tinted behind its marks, and a
  chart whose signal was usual is untouched. While a slowdown lasts, the
  usual-speed line turns yellow (the gap under it is the drop) and the
  chart names the reason
  under its bars (`▼ paging 96.0 MiB/s (usual 2.0 MiB/s)`, or
  `▼ nothing else unusual`). The panel that shows the reason tints its border
  yellow with a `▲` title marker and says what it did at the right of its
  bottom edge:
  `▲ slowed GEN ↓50%` (`▲ stalled GEN`), shortened to `▼ GEN` on a narrow
  panel. A bottom summary that would run into the tag gives way to it.
  The assessment says how long a slowdown has lasted from 5 s.
- Anomalies live where their signal is already shown; they get no view of
  their own. A reading with no chart turns yellow in place with its usual
  value: the header's `CPU 380% (usual 95%)` and its `THERMAL` note, the
  queue's active count and the samples of its history. An expanded
  generation chart and Diagnostics say what a slowdown is judged against
  (`usual 50.0 · slow below 40.0`), and Diagnostics lists everything unusual
  right now.
- Journal gives a request one row as it starts (`PROMPT id · 67.8k prompt ·
  99% cached`) and one as it ends (`DONE id · 1.2k out`). The runtime and
  model are in the header, not on every row. While the runtime lists its
  requests, the GPU going busy and idle and the status moving between idle,
  prefilling and generating are those requests' own work and get no rows;
  conditions worth inspecting still do. Wrap advice instead of
  truncating it. Avoid generic tuning advice when no problem is established.
- What a request loses before its first token is said in words, never in
  colour, which is for generation speed: a long prompt read in full right
  after a cached one of similar length, a model load, two requests at once
  that bought no throughput (once a session), and a full KV cache each get
  a Journal row; the session summary adds the time first tokens lost, and
  Diagnostics the evidence.
- Ring the terminal bell once when critical memory pressure or severe paging
  begins. Keep a visible, acknowledgeable banner. High GPU utilization alone
  must never trigger an alarm. Missing counters do not establish recovery.

## Interaction and review

- Preserve the five views: Overview, Processes, Journal, Advisor and Settings. Place request load
  in Overview, with contextual history controls and a clear selected marker.
- Tab/Shift-Tab switch views globally, including from an expanded chart or
  an active process filter. In Overview, arrow keys select charts. Mouse clicks select,
  the wheel and +/− zoom the selected history, and Enter/Esc enlarge/restore.
  Time-series charts share their window and zoom in Overview, widening the
  same observations to fit different panel widths. Prompt and latency bars
  retain independent ordinal zoom. Sampling cadence remains unchanged.
  Show selection with a cyan border and `▸` title marker as well as color.
- Processes prioritizes the process table and selected-process details. Show
  filtered aggregate CPU/RSS and full commands. OS readings must belong to
  the selected PID; label provider-wide telemetry as runtime data rather than
  assigning a model/state to every process. Do not repeat Overview charts.
- Preserve 1/2/3 for views and p for pause. `d` opens read-only Diagnostics
  outside text entry; Esc/d closes it, and view switching dismisses it. Keep
  quit and alarm acknowledgment available and label retained paused observations.
  What cannot be undone asks first: Esc before quitting, and `r` before it
  clears the session (`y`), where `f` also forgets the usual speeds kept
  across sessions; any other key keeps everything. Shift-↑↓ and Home/End inspect prompt
  history. Use { / } for sampling cadence. Show contextual controls.
- Review at 80×24, a medium terminal, and a wide terminal. Check empty, live,
  idle/historical, unavailable and large-value states when affected.
- For layout changes, inspect an actual terminal rendering. For data semantics,
  use focused tests that verify freshness, comparisons and missing data. Follow
  the build and validation checks in [CONTRIBUTING.md](../CONTRIBUTING.md).
