# Changelog

## 3.12.0-rc.15 — 2026-12-29

Every block in the GPU table’s `LOAD TREND` now shows the load at that poll. The same green, amber and red thresholds apply to the full history and the live utilization meter.

## 3.12.0-rc.14 — 2026-12-29

GPU load, power and temperature now use solid bars on macOS, Linux and Windows. RAM, VRAM and KV cache history use shaded areas with a bright edge. Press `g` for GPU details and `t` for sensors.

## 3.12.0-rc.13 — 2026-12-29

Single-row GPU trends now use solid sparklines that stay readable in fonts that draw a grid around Braille dots. In the device table, cyan shows the history and the newest block matches the utilization meter.

## 3.12.0-rc.12 — 2026-12-29

Steady GPU load now draws a level line in the device table and Inspector. The Overview header shows the time covered by the charts, such as `Last 21s`. Press `,` or `.` to step through readings and `i` to open the Inspector.

## 3.12.0-rc.11 — 2026-12-29

Mac and NVIDIA users now see the same Overview layout. Memory, KV cache and disk activity sit directly under GPU devices. Press `g` to inspect the workload and `t` for sensors.

### Highlights

- **Check GPU memory.** The Mac table shows how much unified RAM the GPU uses and its limit when available. Dedicated cards show VRAM per device.
- **Read latency.** Wide charts spell out the wait for the first token and the gap between tokens. Simulated runs label the timing estimates.

## 3.12.0-rc.10 — 2026-12-29

The GPU devices table is back at the top of Overview, just below the status lines. Load, VRAM, power, clocks and temperature stay together. Requests and memory use the full width. Press `g` for detailed load and VRAM histories.

## 3.12.0-rc.9 — 2026-12-29

Overview puts generation and prefill first. On wide screens, latency sits beside them so you can see when a fast model still keeps requests waiting.

### Highlights

- **Spot slowdowns.** Compare first-token and inter-token latency with recent readings. When prefill goes idle, check the last rate and how long ago it was measured.
- **Follow memory use.** See how much VRAM the runtime holds when the driver reports it. Check KV cache occupancy, prompt reuse and evictions separately.
- **Compare GPUs.** Read each card’s load history and VRAM changes in the device table. Drag a resize handle without obscuring chart captions.

## 3.12.0-rc.8 — 2026-12-29

Charts now use the same visual rules on macOS, Linux and Windows. Changing the number of GPUs keeps the same chart style.

### Highlights

- **Compare token rates.** Generation uses cyan bars and prefill uses blue bars, including on multi-GPU systems. Wider dashboards show the minimum, average, 95th percentile and maximum above the bars.
- **Follow each GPU.** Load, VRAM, power and temperature keep their stepped lines even in a single row. Missing samples leave gaps.
- **Check a dashboard in CI.** Run `python3 scripts/uat.py --full` to verify chart shapes on simulated Macs and single or mixed NVIDIA systems.

## 3.12.0-rc.7 — 2026-12-29

Repeat a simulation and get the same request times and chart ages.

### Highlights

- **Check the last request after recovery.** At poll 44, the last active request now reads three seconds old. The previous preview used your computer's clock and could show zero seconds.
- **Compare every poll.** Run `python3 scripts/uat.py --full` from a checkout to repeat the whole workload. Earlier checks covered selected polls only.

## 3.12.0-rc.6 — 2026-12-29

Preview Apple silicon and reproduce a workload at the same point on any test machine.

### Highlights

- **Choose a Mac.** Try `--simulate-mac m4max 64` or use `--simulate-mac list` to see the supported chips and unified memory sizes. Earlier previews required NVIDIA profiles.
- **Watch VRAM change.** The previous demo kept allocations flat. Overview now shows temporary buffers growing during prefill and shrinking after it finishes, even on large cards.
- **Reproduce a dashboard in CI.** Add `--simulate-at 25 --simulate-screen 166x42` to print Overview with chart history. Previously, jumping to a poll started with empty charts.

## 3.12.0-rc.5 — 2026-12-29

Compare inference speed with per-card GPU load, VRAM and paging on the same timeline.

### Highlights

- **Check where memory went.** Overview previously called host memory `LLM`. It now separates host RSS, model size and GPU memory attributed to runtime processes.
- **Step through a slowdown.** On multi-GPU Overview, press `,` to pause and move back one poll. Press `.` to move forward and Space to resume.
- **Try `--simulate-nvidia 4x5090,2x6000 --simulate-at 29`.** The demo now shows memory pressure, swap and recovery. The `6000` alias selects the RTX PRO 6000 Blackwell.
- **Review a recording on another machine.** Use `--simulate-recording run.jsonl --simulate-platform linux` for a Linux NVIDIA capture. Choose `windows` for a Windows capture.

## 3.12.0-rc.4 — 2026-12-29

Preview the Linux or Windows Overview on a Mac and compare cards alongside the work the runtime is doing.

### Highlights

- **Try `mlxtop --simulate-nvidia 2x4090,1xh100 --simulate-platform windows`.** Select `linux` for the Linux preview. The simulator previously opened a single expanded chart. It now starts on Overview with the selected platform's memory, paging and process readings.
- **Press `g` to see the workload.** Each GPU has a named row. Prompt, prefill, decode, KV cache, reuse and runtime disk activity share the same time window. Press `t` for sensors and compute processes.

## 3.12.0-rc.3 — 2026-12-29

Choose a GPU model and count, mix cards and see how the smallest memory and slowest bandwidth affect a simulated workload.

### Highlights

- **Run `mlxtop --simulate-nvidia list`** to see 11 profiles with individual memory, bandwidth and power limits. Try `--simulate-nvidia h100 4` for four H100s. The original count alone still selects RTX A6000s.
- **Try `--simulate-nvidia 2x4090,1xh100` and press `4`.** Advisor now separates installed memory from what fits when each card holds an equal share. Simulated speeds are illustrative estimates.

## 3.12.0-rc.2 — 2026-12-29

Try the NVIDIA dashboard on a Mac, investigate the last proxy turn and test which plan completed the same work faster.

### Highlights

- **Try `mlxtop --simulate-nvidia 4`.** The dashboard opens on four simulated RTX A6000 cards. You previously needed a machine with supported GPUs to explore the charts.
- **Press `4` after a proxy request.** Advisor puts prompt growth, cache misses, reasoning, tool timing and overlapping host measurements together. Previously you had to piece the evidence together across views.
- **Run `mlxtop compare --help` to test plans.** Compare two to four local endpoints on checked synthetic answers. Use `--workload FILE` to exercise prompt sizes and overlap from a recording. Advisor previously relied on capacity estimates alone.
- **Opt in with `mlxtop proxy ENGINE --learn-plan CONTEXTxSLOTS/KV`.** Comparable first-output times from subsequent sessions can now break ties between plans with equal coverage and memory safety.

## 3.12.0-rc.1 — 2026-12-29

Advisor now compares plans as soon as you open it. You can also check whether a delay coincided with a queue, a cache shortage or a busy GPU.

### Highlights

- **Press `4` for the best options.** Advisor compares context, slots and KV settings against recent work. See how many finished requests fit and how often the plan covered simultaneous demand. Press `f` for the first miss and `t` to preview an alternative.
- **Press `v` to see where requests spend time.** Compare the latest averages with server percentiles and aligned history. This works with vLLM, SGLang, TensorFold, Strata, Basalt, mlx-serve and sushi where metrics are available. You previously saw a prompt placeholder on servers that report only totals.
- **Press `g` to inspect a GPU.** Compare memory, load, power and temperature even on one card. Linux now shows the largest NVIDIA compute allocations before the card fills up. Supported NVIDIA cards also show memory clock and fan target.
- **See more of Ollama without a proxy.** On builds with `/metrics`, mlxtop reads the queue, cache reuse and server timings. Older builds keep their existing model inventory.
- **Measure native LM Studio chat.** The proxy now counts `/api/v1/chat` responses and separates streamed reasoning from visible text. It previously passed these requests through without measuring them.

### Fixed

- A rejected request could disable usage collection for later streams. An idle proxy could also hide an unavailable engine.
- Advisor could carry a Basalt cache format into another engine or show a comfortable fit above the trained context limit.


## 3.11.0 — 2026-12-27

You can now trace a slowdown back to a specific moment, even after the run ends. Advisor shows which settings would have covered your recent requests and how much memory they would leave.

### Highlights

- **Go back to a slowdown with `i`.** Jump between issues with the up and down arrows. Pin a reading with Space to compare token rates, queue depth, memory and GPU readings. Live sampling continues.
- **Test a plan with `4` then `f`.** Advisor compares context, slots and KV formats against recent demand. See which combinations cover the workload and how much memory they leave. Press Enter to inspect the first missed sample or `t` to try an alternative in the simulation.
- **Investigate saved runs offline.** Open `mlxtop replay FILE --inspect` for the same timeline and workload comparison. Plain replay still prints a report for scripts.
- **See what changed with the slowdown.** A newly counted KV preemption can now outrank paging already present at normal speed. High KV occupancy and lower GPU power get separate explanations. JSON adds `kv_pressure` and `gpu_power_drop` as possible slowdown causes.
- **See more readings on Linux and Windows.** Linux reads compressed swap sizes and additional CPU temperature sensors. Windows tracks working-set growth. Both can find custom engine ports with `netstat`.

### Also improved

- Advisor directs you to the serving machine for remote models. It previously combined the remote model with local memory.
- When GPU memory is unavailable, the llama.cpp preview explains how to plan with host RAM.

### Fixed

- A stale reading could carry gradual slowdown evidence forward. Switching between per-token and per-pass speeds could also confirm a slowdown too early.
- Advisor now respects the trained context limit and accounts for the reported KV precision when estimating memory. Its highlight follows the keys immediately between readings.

Update with `mlxtop update` or, for Homebrew installations, `brew upgrade maximpri/tap/mlxtop`.

## 3.10.4 — 2026-12-26

Advisor now reads Basalt's live KV cache precision, context ceiling and GPU memory breakdown instead of falling back to defaults. It also adds 512k context presets and NVFP4 KV cache modelling.

### Highlights

- **Follow Basalt's live KV cache and context.** Advisor used to ignore `--kv` and `--max-context` on Basalt and fall back to `Q8_0` and `32.8k ctx`. mlxtop now reads Basalt's active KV format and context limit from `/v1/status`, `/metrics` and process flags until you choose another value.
- **Model `NVFP4`, `K8V4` and `K8V5` KV caches.** The KV selector on Basalt now offers `NVFP4` and `K8V4` alongside `FP16` and `int8`, and recognizes `K8V5` when active. `NVFP4` uses its ~4.5 bits/element size (~0.28× FP16) rather than falling back to `Q8_0`.
- **Measure Basalt GPU memory without double-counting KV.** Basalt's `--mle-in-ram` keeps MoE experts in system RAM while sharing VRAM with elastic KV. mlxtop now subtracts live KV VRAM and computes per-token KV size from Basalt's reported GPU memory parts and KV capacity.
- **Plan up to `524.3k` (`512k`) context.** Context presets in Advisor now reach `524.3k` so high-context models fit and highlight accurately. Narrower terminals compact the preset chips instead of clipping `512k`.

### Also improved

- Basalt recommendations in Advisor now show live status for `--kv`, `--max-context` and `--mle-in-ram` with `--resident-experts`.

Update with `mlxtop update` or, for Homebrew installations, `brew upgrade maximpri/tap/mlxtop`.

## 3.10.3 — 2026-12-25

mlxtop now separates time spent waiting for a first token from estimates of lost work. It also catches gradual slowdowns and explains what it can measure before an engine connects.

### Highlights

- **Start with a clearer Overview.** When no engine connects, mlxtop says `Host monitoring only` and shows setup shortcuts. The default layout gives memory, paging and GPU charts more space until an engine appears.
- **Check session limits with `b`.** The cyan meter shows the share of request time spent waiting. Overlapping waits count separately. Amber bars compare estimates of lost work. Narrow terminals keep the full cost visible below the title.
- **Compare similar workloads.** Disk estimates now use only periods with comparable concurrency and context length. Previously, mlxtop could apply a slowdown to all disk reads, even when only some had a baseline.
- **Catch slow starts and gradual drift.** With saved speeds, mlxtop can identify heat, memory pressure, paging or a full KV cache during startup. A gradual slowdown no longer pulls the baseline down before a warning appears.
- **Check a recording again.** `mlxtop replay FILE` now includes session findings and their estimated costs when the recording has enough data.

### Also improved

- Busy servers keep learning normal speeds as requests come and go. The GPU power check now scales from low-power laptops to multi-GPU servers drawing over 1,000 W.
- Session limits now include busy GPUs that throttle or hold down their clocks. They also flag heavy swapping or compression while reported memory pressure stays normal.

### Fixed

- Splash can report live rates of zero between requests. Replay now excludes those idle samples from prompt processing, and zero generation rates no longer hide idle waits.
- mlxtop stops comparing draft speeds directly when draft counts disappear. Batch memory estimates now include each active request’s fixed state on hybrid and recurrent models.
- Idle GPU throttle flags no longer trigger heat warnings. A sudden increase in an already high reading can now help explain a slowdown.

Update with `mlxtop update` or, for Homebrew installations, `brew upgrade maximpri/tap/mlxtop`.

## 3.10.2 — 2026-12-25

Settings now saves complete access tokens and lets you leave Host and Port blank. On Splash, Overview keeps prefill speeds tied to the active prompts.

- **Paste an access token.** Settings used to save only the first 512 characters. Select API key, paste the token alone and press Enter. A copied newline stays out of the key.
- **Leave Host and Port blank.** Empty entries used to trigger errors. Clear either field and press Enter to restore automatic detection. If a saved address is invalid, Settings names the field to fix before saving the token.
- **Follow back-to-back prompts.** A new prompt on Splash could inherit the previous speed. When the active readers change, Overview waits for a fresh timed chunk.
- **Read concurrent speeds.** Overview could add Splash estimates covering different times. The title now says `measuring` when the engine has no timed rate. Requests keeps the individual estimates marked with `≈`.

## 3.10.1 — 2026-12-22

Overview now shows how each GPU behaves during a request. When generation slows, you can compare the time per verify pass with the usual time for similar work.

- **Compare GPUs.** Follow load, power and temperature separately for each card. Press `Enter` on a GPU chart to compare memory too. Use `[` and `]` to see more cards.
- **Keep each card’s history.** A change in driver order no longer mixes readings between cards. A missing reading leaves a gap on just that card’s trace.
- **Explain a dip in speed.** For one answer with draft statistics, mlxtop accounts for changes in tokens per pass across the last three slow readings. When no other signal matches, Overview and Journal show estimated pass times if available.
- **Read earlier slowdowns.** A yellow square keeps the latest explanation visible while highlighted bars remain on the chart, even after live speed recovers.
- **Read the full cache estimate.** Advisor keeps the last KV cache size visible at 120 columns and leaves room for the scrollbar beside tuning tips.

## 3.10.0 — 2026-12-20

You can now follow several prompts through the same model and see which one is still waiting. Overview puts GPU load, power and temperature on the same timeline so you can compare them with generation speed.

### Highlights

- **Follow each prompt.** Overview gives prompt processing and generation one full-height chart each. Press `Enter` on either chart to compare overlapping requests by number. Each prompt column separates cached, newly processed and unread tokens.
- **Check a long wait.** Select a prompt with Shift and the arrow keys to see the tokens left and an estimated finish time. On Splash, `engine` shows the measured prefill speed. The `≈` mark identifies estimates for concurrent prompts.
- **Compare GPU readings.** Wide terminals stack GPU load, power and temperature on the right when sensors are available. Load and temperature change colour at the thresholds you set. Missing samples leave gaps.
- **Make room for live requests.** Press `L` to restore the new layout. At 166×42, Requests and throughput each get ten rows. Your saved layout stays in place until you reset it.
- **See where the first token went.** For supported engines, Processes shows median and 95th percentile latency. The proxy separates reasoning tokens from visible output and reports when a reply hits its token limit.

### Also improved

- Press `5` to choose Celsius or Fahrenheit and set separate CPU and GPU temperature limits. Page Up and Page Down move between groups of settings.
- On macOS, wide Processes views show GPU time for each process when Metal reports it.
- On Linux, mlxtop can show how much data the runtime reads and writes. File paging and swap traffic have separate labels.
- JSON snapshots and Prometheus metrics include more latency, cache and batching measurements when the engine supplies them.

### Fixed

- Prefill bars now touch between consecutive readings. A missing generation speed for one request no longer erases the others.
- Splash prefill could appear to stop between chunks. The chart keeps the last measured engine speed and shows `measuring` before the first timed chunk.
- A GPU going to sleep could make its temperature panel disappear. The panel now shows `No reading` until the sensor reports again.
- A past swap burst could look like current activity. The heading now shows the latest rate and labels an idle interval.
- Requests keeps its height when the queue empties, so you can compare the same charts before and after a request.

### Update

Run `mlxtop update` for a script install or `brew upgrade maximpri/tap/mlxtop` for Homebrew.

## 3.9.2 — 2026-12-19

mlxtop now shows live requests, the queue and recent prompts together.
You can see when the model switches from reading a prompt to writing an answer.

### Highlights

- **Follow requests in one place.** The requests card shows up to eight
  prompts at 1×. Select a bar to check its size, cache reuse and output.
  Press `Enter` for a longer history.
- **Compare reading and writing speeds.** Blue tracks prefill and cyan
  tracks generation. A single reading appears as a short stroke.
  Gaps show when no speed was available.
- **Resize the requests card.** Drag the divider to give live requests or
  history more space. The surrounding cards keep their widths.
  Double-click the divider to reset it.
- **See how much memory remains.** The memory line shows room for the model
  on systems with memory breakdowns. Its colour tracks pressure.
  The Processes chart shows small changes in the runtime's memory footprint.

### Also improved

- Wide request cards show token totals, cache reuse and median generation
  speed for the visible requests.
- The compact KV cache meter labels the average for the visible window.
  Expand it to see how much work the model computed in each interval.
- Press `b` to compare how much time different slowdowns cost during the session.

### Fixed

- Mouse resizing works by default again. Press `m` to select terminal text
  and again to resume dragging. Your saved mouse setting still applies.
- An active prompt waiting for its first token no longer inflates the
  queued count. Small queues stay visible beside active requests.
- Compact charts follow the selected time window. The first-token chart
  no longer shows a time from outside that window.
- Narrow cards keep disk traffic separate from KV cache readings.
  The generation scale now matches the total speed on short screens.

### Update

Run `mlxtop update` for a script install or `brew upgrade maximpri/tap/mlxtop`
for Homebrew.

## 3.9.1 — 2026-12-17

mlxtop 3.9.1 redesigns the compact KV cache panel and adds per-request live
speeds for concurrent Splash sessions. It also labels concurrent totals clearly
across aggregate-only engines.

### Highlights

- **Cleaner compact KV cache panel.** In Overview, KV cache now draws a
  cached-vs-computed share bar over a time-aligned `hits` strip (`●` hit, `◐`
  partial, blue cold open, red miss). That removes the green vertical barcode on
  healthy sessions. Press `Enter` to expand the panel to the full `0–100%` plot.
- **Per-request live speeds on concurrent Splash sessions.** Splash now tracks
  each concurrent request's own generated tokens between captures and keeps its
  observed average on completion. `sessions` shows each session's actual tok/s,
  `generation` splits into per-session lanes with per-session speeds in the
  title, and `prompt load` shows each request's live speed.
- **Multi-request totals across all 17 engines.** Engines that expose aggregate
  `/metrics` without a per-request list (vLLM, SGLang, TensorFold, vLLM-MLX, TGI
  and TabbyAPI) now fall back to `active_requests`. The generation chart labels
  their concurrent runs as `total of N requests`.

Update with `mlxtop update`, or `brew upgrade maximpri/tap/mlxtop` if you
installed with Homebrew.

## 3.9.0 — 2026-12-16

mlxtop 3.9 adds a live Parameter Advisor (`4`) for the loaded model across all
17 supported engines. It also replaces oMLX-only host fields with universal
`Inference server` Settings (`5`) and refreshes the TUI across every view.

### Highlights

- **Parameter Advisor (`4 · Advisor`).** Press `4` to see in one `what fits`
  table which quantization, context window and KV cache (`FP16`, `int8`, `Q4`)
  fit on your server for the loaded model. Each row shows exact weight size,
  maximum context per KV precision, estimated speed and a plain verdict.
- **Live five-row parameter tuner.** Below `what fits`, press `↑` and `↓` to
  pick `Quant`, `Context Window`, `KV Cache`, `Parallel Users` or `Engine`, and
  press `←` and `→` to adjust it. The stacked memory bar, headroom and
  engine-specific recommendations update live across all 17 supported engines.
- **Universal Inference Server Settings (`5 · Settings`).** Settings now
  configure any local or remote engine under `provider.*`: `Engine` (`auto`
  plus all 17 engines), `Endpoint URL`, `Host`, `Port`, `API key` and explicit
  remote-key opt-in. Changes apply immediately without restarting mlxtop, and
  existing `omx.host`, `omx.port` and `MLXTOP_PROVIDER*` settings keep working.
- **Refreshed TUI visual language.** Every view now draws on a true-black
  canvas with thin rounded panel borders that drop only on compact strips to
  save space. Stippled `░` headroom tracks, three-row hero digits on tall rate
  charts, `▄` Journal cache bars and Limits time-lost bars keep readings clear.

### Also improved

- Settings moves to `5` (`1`–`5` switch Overview, Processes, Journal, Advisor
  and Settings), with `←` and `→` stepping choice and toggle rows.
- When DFlash drafting, int8 KV pages or a raised Metal wired limit are already
  active, Advisor marks them `✓ OK` with live readings instead of setup steps.
- Dynamic MoE quant scaling uses whole-model precision rather than active-pass
  bits per weight, so `Q6` and `Q8` sizing stays accurate on tight budgets.

Update with `mlxtop update`, or `brew upgrade maximpri/tap/mlxtop` if you
installed with Homebrew.

## 3.8.0 — 2026-12-12

Ollama, LM Studio and five other engines that report nothing while they
work can now show live speed and requests in flight, through the new
`mlxtop proxy`. This release also answers three issues: shortcuts on
Cyrillic and Greek keyboards, a theme that follows the terminal, and
request history for Strata.

### Highlights

- **`mlxtop proxy` makes quiet engines live.** Ollama, LM Studio, MLX-LM,
  LocalAI, Jan, GPT4All and Magnitude report nothing while a request runs.
  Before, mlxtop showed a request only after a client reported it. Run
  `mlxtop proxy ollama` and point the client at `127.0.0.1:10064`. Each
  request then shows as it runs, with its wait for a first token and its
  speed.
- **Finished requests carry the engine's own counts.** Prompt, cached and
  output tokens come from the engine's response, with no recorder in the
  client. The KV cache chart and the Journal work for these engines as they
  do for the others.
- **No prompt is kept.** Prompts and answers pass through the proxy's memory
  and are never stored or logged. It writes only counts and timings, to a
  file only you can read. It listens on loopback only.
- **The theme follows the terminal.** The new default, `auto`, asks the
  terminal for its background when mlxtop starts and draws light on a light
  one. Before, a light terminal needed `light` chosen in Settings. A theme
  you chose keeps working ([#91](https://github.com/maximpri/mlxtop/issues/91)).
- **Strata fills request history and the prompt load chart.** mlxtop reads
  the finished requests Strata lists, with each one's prompt, cached share
  and speeds. Before, both stayed empty unless the client ran the usage
  recorder ([#92](https://github.com/maximpri/mlxtop/issues/92)).

### Also improved

- `mlxtop doctor` and the Diagnostics view suggest the proxy for these
  engines.
- When a client hangs up, the proxy closes the engine's connection, so the
  engine stops working on the request.

### Fixed

- **Shortcuts did nothing on a Ukrainian, Russian or Greek keyboard.** The
  D key typed `в`, which mlxtop ignored. Letter keys now act by position, so
  the key marked D opens Diagnostics on any of these layouts
  ([#93](https://github.com/maximpri/mlxtop/issues/93)).
- **The usage recorder failed to start on Windows.** It used a file lock
  that exists only on macOS and Linux. It now locks the file on Windows too.

### Update

```sh
brew upgrade maximpri/tap/mlxtop    # Homebrew
mlxtop update                       # installed with the script
```

Nothing changes for the quiet engines until you start `mlxtop proxy`.
Requests sent straight to the engine's own port are not seen. The live
speed counts pieces of the stream, not tokens. A terminal that does not
answer the background question gets the dark theme, after a wait of up to
a second. mlxtop cannot ask the terminal on Windows, so choose `light` in
Settings there.

## 3.7.1 — 2026-12-11

mlxtop now finds your engine when it runs on a port other than its default.
Several readings that were only numbers are now charts. The KV cache chart
no longer shows a cached prompt as a row of misses.

### Highlights

**mlxtop finds the engine's port by itself.** An engine started on another
port used to go unnoticed. mlxtop now looks up the ports the engine's
process listens on and connects there. A port or URL you set in the config
still wins. This works on macOS and Linux, while Windows keeps the default
ports.

**The KV cache chart tells hits from misses.** Each prompt is one full bar,
green for the part served from the cache and blue for the part computed. A
bar turns orange or red only when a follow-up prompt missed a cache it
should have hit. Before, a prompt that was 98% cached on Splash showed as
one green bar and then a row of red ones.

**Charts where there were only numbers.**

- Journal: each request row has a bar for its cached share and a bar for
  where its time went (waiting, reading the prompt, answering).
- Session summary (`u`): two bars show how the time was split.
- Generation: with speculative decoding, the chart's edge shows how draft
  acceptance is trending, for example `draft 39% ▃▃▄▅▅▄▃▃▂▃`.
- Processes: a chart of the engine's memory footprint over time. With
  Splash, first-token and inter-token latency are drawn as ranges from the
  median to the 95th percentile.

**GPU load has its colours back.** The GPU line is green below 75%, orange
from 75% and red from 90%. In 3.6.2 it was one colour at every load, so a
saturated GPU looked like an idle one. A busy GPU alone still never raises
an alarm. Both thresholds are in Settings.

### Also improved

- The top bar says what mlxtop is doing when a sample takes longer than
  300 ms, for example `trying port 8080, 2 of 3`. The screen used to look
  frozen.
- Swap in use is drawn as a line that shows how full swap is, also when
  nothing is being swapped.
- On a terminal of 30 rows or more, compression has its own chart under
  paging.
- On a Mac, mlxtop follows a GPU memory limit (`iogpu.wired_limit_mb`) that
  changes while it runs.

### Fixed

- Splash: prompt load showed `unknown` for the cached share when several
  sessions sent prompts at once. It now shows the share.
- The sessions panel called every session an `agent` when all of them used
  the same tools. It names kinds only when a subagent is present.
- The session summary named requests by the engine's internal id. It now
  says `#3`, like every other panel.

### Update

```sh
brew upgrade maximpri/tap/mlxtop    # Homebrew
mlxtop update                       # installed with the script
```

## 3.7.0 — 2026-12-07

Qwen4-35B-A3B support: what its n-gram table, its 256 experts, its MTP layer
and its recurrent layers mean for what mlxtop measures, checked against the
UD-Q4_K_XL GGUF served by Splash 1.7.7.

### The n-gram table is not the model

- **An n-gram table read from disk is not weights.** Qwen4 keeps a 20.3 GiB
  n-gram table (Engram, `per_layer_token_embd`) that Splash streams from SSD
  a few rows a token. Every decode read counted as weights, so the runtime
  disk panel said `streaming weights from disk` and `b` listed weights read
  from disk. Splash's own count of the table's reads is now taken off the
  runtime's disk reads, a 16 KiB page for each 136-byte row (on the server,
  161k rows read cost the SSD 1.8 GB though Splash asked for 22 MB); with a
  model known to carry a table and no count, what it reads while decoding is
  the table. Only reads beyond it are weights, for the panel, the verdict and
  `b`. A count Splash has not updated yet keeps its last rate for one sample,
  so weights streamed beside the table still show.
- **The table has a lane of its own.** The runtime disk chart draws its reads
  in an `n-gram table` lane above the other reads, its edge says `reading its
  n-gram table`, and a slowdown's reasons say `n-gram table read` instead of
  `disk read`. `--json` gives `disk_weights_bytes_per_s` and
  `disk_table_bytes_per_s`.
- **"Does not fit" uses what the model holds.** The table is no part of the
  model that has to fit: 43.3 GiB of files are 23.0 GiB of model. Splash's
  own count of the weights it holds (`target_weights_bytes`) wins over the
  files when it streams no experts, and the verdict then says `the model's
  weights are larger`. Other runtimes' figures (oMLX's memory after loading,
  llama.cpp's whole file, SGLang's per-GPU share) are not used for it.
- **A table kept on the CPU is no offload problem.** On Ollama, a model with
  an n-gram table no longer raises `CPU OFFLOAD` (`Model partly on CPU`, use
  a smaller quant) for what may be the table; the runtime line says what is
  on the CPU, `its n-gram table included`. Where the table's size is known,
  only what is beyond it counts as offloaded.

### What a token reads, from the GGUF

- **GGUF models get their facts from the header.** For a local Splash or
  llama.cpp, mlxtop reads the model's GGUF header (never a weight), only as
  far as its tensor list, and only the file the polled server serves
  (llama.cpp's `/props` path; an embedding server beside it is never read
  in its place): bytes per
  pass with 8 of 256 experts and without the embedding lookups, the n-gram
  table or the MTP layer; parameters and those a pass reads; bits per weight
  on the pass; experts; KV layers, heads and head size; the trained context.
  Qwen4-35B-A3B UD-Q4_K_XL: 2.89 GiB a pass, 3.32B of 56.38B parameters,
  7.5 bits per weight. llama.cpp's bits per weight no longer averages the
  table into the quant. Older Mixtral files with a tensor per expert count
  the experts a token routes to; a corrupt header gives no facts.
- **MLX models leave the table and the MTP layer out.** `per_layer_token_embd`
  and layers past `num_hidden_layers` (`nextn`) were counted as read every
  pass. A config with recurrent or hybrid layers it can't place, or keys kept
  compressed, leaves KV per token unknown instead of counting every layer as
  full.
- **Decode efficiency with a draft on an MoE model.** A verify pass reads the
  experts any drafted token routes to; that is now estimated from the tokens
  a pass emits and the share of drafts accepted, so Qwen4 with its DFlash2
  draft gets an estimate instead of none.

### Splash

- **The draft's size and the request's state are Splash's own.** The draft's
  weights come from `draft_weights_bytes` (406 MB for DFlash2), and what a
  request holds from its lane state (both state cells and the draft's
  cache) instead of the staging cell twice. Acceptance is labelled MTP when
  the model's own layer drafts and DFlash when a draft model does.

### Lost cache

- **A recurrent model that read a prompt again points at the client.** Its
  recurrent state can't roll back to a changed prefix: the step says to keep
  the template and earlier turns unchanged, not to give the KV cache more
  memory, and the Journal row says the earlier text changed. Only models with
  recurrent layers (SSM, Gated DeltaNet) get this; a sliding-window model or
  a plain model on Splash keeps the advice to give the cache more memory.

## 3.6.3 — 2026-12-07

mlxtop names real first-token waits. Five sessions sent their first prompts
to Splash at once. The 16k prompt took 47 s to a first token where reading
it alone takes about 12 s, and one request waited 26 s in a queue Splash
counts but does not list. 3.6.2 said `2 requests queued` and then nothing at
all about the waits.

- **A request the runtime does not list is timed.** Splash counts a queued
  request (`waiting: 1`) without listing it. mlxtop now times that count
  itself, from when it rose. Ten seconds of it is a wait for a first token:
  `▲ Waiting for first token · queued 12s`. Once the request is listed, it
  keeps the time it spent queued, so the wait is neither lost nor counted
  twice. Splash numbers its requests in arrival order, which tells which
  queued request was listed; with other ids, the oldest leaves first.
- **A prompt read slowly beside others is a wait.** mlxtop compares each
  prompt with how long reading it alone would take: the uncached part, at
  the speed this server read prompts over the last two minutes. Once the
  first token has taken ten seconds and twice that, the title says so:
  `▲ Waiting for first token · A 26s (≈12s alone) · B 24s (≈8s alone) ·
  queued 23s`. The line under it reads `3 sessions are sending prompts at
  once; each waits for the others. Fewer at once, or a smaller first prompt,
  gets first tokens sooner.` The session's row on the sessions panel says
  `reading prompt 45% · 24s` in the wait's colour.
- **`b` counts the time lost.** The limit is now `Requests waited for a
  first token`, costed as the time lost: the wait, or the time to a first
  token beyond reading the prompt alone (`2m 0s lost … Of that, 1m 8s is
  prompts read beside each other`).
- **One Journal row per episode** still, now naming the longest wait:
  `2 requests waiting · longest B 11s (≈5s alone)`.
- Calm stays calm: a queue under ten seconds is `N requests queued`, and
  the launch demo's 30k prompt read beside two answers (later than alone,
  not twice as late) is still `Reading prompt + generating`. Both takes are
  now test fixtures.

## 3.6.2 — 2026-12-07

Fixes from recording the launch demo on a Splash server: two sessions
answering, then a 30k-token prompt read beside them, the GPU at 99–100%.

### A busy server stays calm

- **A busy GPU is one colour again.** A model server's GPU is meant to be
  busy, yet 90–100% turned its chart, reading, device meters and Journal rows
  red under a header that said healthy. GPU load now keeps the chart's own
  colour at every level; red and orange come only from a slowdown or finding
  put on the GPU, a held clock (`clock held` stays red) or heat. The `busy`
  and `saturated` words still follow `gpu_warn_load` and
  `gpu_critical_load`, which keep working as before.
- **No red "GPU is waiting on the runtime" after a shared slowdown.** As the
  last answer of that slowdown ended, the polls after it still counted its
  final tokens with the GPU at 40%, then 1%, and the header turned red:
  `× Generation slowed … The GPU is waiting on the runtime`; it stayed so
  while the next request ran at 249 tok/s. Now:
  - a poll where no request is writing (none active, or only prompts being
    read) is not judged, whatever the decode counters grew by;
  - one idle GPU reading is not a reason: it must hold for two polls in a row;
  - a prompt read beside the answers is the reason ahead of everything but
    heat, memory pressure, paging and a full KV cache, and ahead of the
    draft model's acceptance (a 65% drop, 84.4 → 29.4 tok/s, had been put on
    the draft), so the slowdown reads calmly as `Sharing the model`;
  - a slowdown put on such a prompt ends when the runtime goes idle.
- **A slowdown from sharing the model is tagged calmly in the Journal.** Its
  SLOWDOWN tag takes the colour the header's `Sharing the model` has; a
  slowdown with an unexpected cause keeps the warning colour.
- **The healthy verdict holds still.** Its titles (`Healthy · no
  bottleneck`, `Host healthy · learning usual speed`, `Generation below usual
  · checking`) followed each sample and could switch every second or two
  while nothing was wrong. One now replaces another only once the samples
  have given it for five seconds, and once a usual speed is known the host is
  no longer said to be learning it.

### Fixes

- **An idle engine is not reading a prompt.** Splash reports its prefill
  and decode rates live at 0 once its requests are done; the verdict took
  that for prompt reading and kept `Reading prompt + generating · before
  first token` under a header that said idle. A live rate counts only above 0.
- **A request answered between two polls keeps its answer.** A 30k prompt
  read beside two sessions, alone once they ended, wrote 200 tokens in about
  a second and left the engine between polls; the Journal said `ended while
  prefilling`. With nothing else running at its last poll or since, Splash's
  decode counters are its own, so its output is counted. Where a poll cannot
  tell, the row says `no answer seen` instead of claiming it was cut off.
- **`b` agrees with the Journal.** With no finding ranked yet, it said
  `Nothing has limited this server so far` beside that slowdown. It now says
  what slowdowns have cost so far, and to what, until a finding has enough
  samples to be ranked.

## 3.6.1 — 2026-12-06

Fixes from watching 3.6.0 on a busy Splash server: five agent sessions,
a 42 GiB model on a 36 GiB Mac.

### Sessions

- **Sessions say which is the agent.** With Splash on this machine, mlxtop
  reads each finished request's tool set from Splash's log (`tools
  34·9569e382`). The session with the largest set is the **agent**; one
  with half as many tools or fewer is a **subagent** it started. Agents lead
  the panel, the title counts them (`1 agent · 4 subagents`, where 3.6.0 said
  `7 sessions`), and the rows that do not fit are counted by kind (`+3 more
  · 3 subagents`). `sessions[]` gains `kind` and `tools`. Without tool sets
  the panel reads as before. The user guide now says how sessions are found.

### Fixes

- **A run whose terminal hung up ends.** crossterm reads a hung-up terminal
  in a loop that never returns, so a run whose SSH session dropped held a
  core at 100% and ignored SIGTERM and SIGHUP. Two such runs on a test
  server had done so for 11 and 20 days. A watchdog now ends the run 3 s
  after one terminal poll stops returning.
- **HEAVY PAGING needs file paging that lasts.** File pages read back at 32
  MiB/s while memory is tight are heavy paging after three samples in a row,
  not one. Six of nine alarms in an evening were single seconds at 45–87 MiB/s
  while generation held at 149–172 tok/s, and the chart showed none of them.
- **The paging panel draws file paging when it counts.** A `file paging` lane
  opens while the window holds file paging that counted against memory, so a
  red row or title always has its samples on the chart.
- **A queue is calm until a first token waits.** `2 requests waiting →
  Reduce concurrency` is now `2 requests queued`, in grey, with no step and
  the "what limits this server" line under it. On that server total speed
  rose with more requests at once (114 tok/s with one answering, 183 with
  four) while first tokens took a median 1.9 s. A request waiting ten seconds
  for its first token still becomes the finding.
- **Apple GPU load is the poll's busy share.** It comes from the same
  IOReport counters as GPU power. ioreg's `Device Utilization %` is a moment's
  reading that swings 0 → 100% several times a second; one read a poll showed
  25–56% for a GPU busy 99–100% of the time.
- **One Journal row per request, by its name.** Splash reports a finished
  request once more after it leaves the engine; that record no longer adds a
  `PROMPT 967 · …` row beside the request's `DONE H·500 …` row.
- **The diagnostics log stays readable with several mlxtop runs.** Each line
  is one write, and a run follows the log when another one rotates it. Two
  runs' lines had interleaved into lines no reader could parse.

## 3.6.0 — 2026-12-06

### The Overview is yours to arrange and trim

- **Drag any border** between Overview panels; the layout is saved as
  proportions and scales to any window. `L` puts it back — the borders and the
  dashboards you hid — and is on the footer whenever the layout differs from
  the default. A window too small for the panels gets a digest instead of a
  refusal.
- **Hide the dashboards you don't watch.** `x` hides the one the selected
  chart is in, `X` shows them all, and pointing at a panel puts an `X` in its
  top-right corner to close it. Settings lists the nine under **Overview**
  (`panels` in `config.json`). A row lays out without what is hidden, and a
  row with none left takes no rows, its height going to the rows that do. What
  is kept is which dashboards are off, not where anything was, so the choice
  applies at any terminal size.

### Sessions and the queue

- **One row a session, timelines that stay apart.** A one-off request starts
  its own session; each row says what it is doing now — answering, reading its
  prompt, waiting, idle — with its context size and its last ten minutes. Two
  sessions sharing the model is said calmly, not as a fault.
- **The queue never leaves the screen.** The sessions panel keeps the queue
  under it: `N active · M waiting`, and one row of bars for the window's shape.

### What limits this server

- **`b` ranks what held the session back** by the time it cost — requests
  waiting for a first token, a model read from disk while it answers, memory
  running short, lost cache, heat — each with the one step that measurement
  supports. The biggest shows under the verdict.
- **Verdicts name the cost:** `Waiting for first token · C 1m 8s`, and
  `Weights read from disk while answering · 118 vs 172 tok/s` when the model
  does not fit in memory.

### Memory and paging

- **Memory in the model's terms:** `3.8 GiB for models before swapping`, and a
  verdict that says what is measured.
- **One Journal story per memory episode:** when it began, what grew, the
  prompt being read, and how long until it was normal again.
- **A compression or decompression spike is put on the processes behind it**
  (macOS), and decompression alone is not tight memory.

### Splash, and the model's identity

- **The GGUF's quant is named** from the file or folder name, keeping
  unsloth's `UD-` prefix; the engram table's type is read from the header of
  the file holding it, and a loop adapter from the engine's command line:
  `Splash · unsloth/Qwen4-35B-A3B-GGUF · UD-Q4_K_XL · engram Q8_0 · loop ×3`.
- **Splash on a port of its own is found** from its launcher's lock files,
  rather than a hardcoded port.
- **Prompt-load bars split cached from computed** under Splash, from its
  running totals, since Splash reports no per-request cached count.

### Prompt load reads cleanly

- **One arrow per cut bar,** in the middle column, and at most two — or a
  quarter of — prompts are cut at the top: more than that means two
  conversations of different sizes rather than outliers, so the largest sets
  the scale and the rest keep their heights.

### Code

- **One word for each kind of session:** a run is one mlxtop process, a
  conversation an inferred client session. On-screen text, JSON keys and
  metric names keep the word "session".


## 3.6.0-rc.31 — 2026-12-05

- **`L reset layout` is on the Overview footer always**, not only once the
  panels have been arranged by hand. A key you have to remember is a key that
  is not there when you need it.
- **Every panel carries its own close mark.** A dashboard drawn as more than
  one panel — the queue under the sessions, GPU power under the GPU, the
  runtime disk under the cache — left its smaller panels without an `X`. Each
  panel now has one, and pressing any of them hides the dashboard it belongs
  to.


## 3.6.0-rc.30 — 2026-12-05

- **Every dashboard has its close mark.** A panel whose title ran into the
  top-right corner — memory, KV cache, paging, the GPU, the recent Journal —
  left no room for the `X`, so pointing at those showed none. Their titles now
  leave the corner free, and every dashboard shows its mark under the pointer.
- **`L` resets the whole layout**: the borders where they were dragged, and
  every dashboard on. The footer shows `L reset layout` while the layout
  differs from the default.


## 3.6.0-rc.29 — 2026-12-05

- **A dashboard can be closed from its corner.** Point at one and an `X`
  appears in its top-right corner; press it and the dashboard goes. The mark
  is drawn only under the pointer, since a mark always there would sit against
  the panel titles that run to the corner and read as part of them.
- **`L reset layout` is back in the help, on its own line**, and the footer
  now shows `X show all` while a dashboard is hidden. The help popup is a row
  taller on a short terminal so every key line fits.
- The rc.28 commit was missing `src/panels.rs` and `src/tests/panels.rs`, so
  it did not build from a clean checkout; both are committed here.


## 3.6.0-rc.28 — 2026-12-05

- **The queue no longer disappears.** The sessions panel keeps the queue
  under it: three rows whose title carries `N active · M waiting` and one row
  of bars for the window's shape. The border reads `sessions · queue`.
- **Dashboards can be hidden and shown.** `x` hides the dashboard the
  selected chart is in, `X` shows them all again, and Settings lists the nine
  under **Overview** (`panels` in `config.json`). A row lays out without what
  is hidden — the dashboards left share its columns — and a row with none
  left takes no rows, its height going to the rows that do.

## 3.6.0-rc.27 — 2026-12-05

- **The GGUF's quant is named.** The identity line reads `Splash ·
  unsloth/Qwen4-35B-A3B-GGUF · UD-Q4_K_XL · engram Q8_0 · loop ×3`, and
  Diagnostics' Model line leads with it: the quant the file (or its folder)
  is named for, since the header calls unsloth's UD-Q4_K_XL plain Q4_K_M.
- **Prompt load's bars under Splash are cached and computed, not grey.**
  Splash adds each prompt token to its totals as it reads it; from its
  totals just before a request was first seen, a rise of exactly its prompt
  is its own, so a prompt read while no other was gets its split.
- **A cut bar has one arrow**, in the middle of its top, not a row of them.
- **Two conversations of different sizes are not outliers.** Only two
  prompts, or a quarter of those shown, are cut at the top; with 28k
  prompts in one session and 1.2k in another, the largest sets the scale
  instead of half the bars standing cut.

## 3.6.0-rc.26 — 2026-12-05

- **The Engram table's type and a loop adapter are named.** Under Splash,
  the identity line reads `… · engram Q8_0 · loop ×3`, and Diagnostics
  gives the table's type and size, the cache Splash streams it through and
  its hit rate while answering (`Engram: Q8_0 n-gram table, 20.3 GiB ·
  streamed from disk, 336.5 MiB cached, 66% of answer lookups hit`), and the
  loop adapter's passes and layers (`Loop adapter: 3 passes over layers
  12–27`). The type comes from the GGUF header of the file that holds the
  table, so a swapped table shows; the adapter from Splash's
  `--loop-adapter` folder and its `loop_adapter_mlx.json`. The JSON snapshot
  adds `engram_type`, `engram_bytes`, `engram_cache_bytes` and
  `loop_adapter_passes` to `runtime.model_facts`.

## 3.6.0-rc.25 — 2026-12-05

- **Splash on a port of its own is found.** mlxtop read Splash's `/status`
  on port 8000 only, so a server started with `splash serve --port 8080` (or
  `SPLASH_PORT`) gave no model and no telemetry. It now tries the ports
  Splash's launcher recorded for the servers it started, the newest first,
  then 8000; `MLXTOP_PROVIDER_PORT` still overrides. A server that asks for
  its API key is found too, and Settings opens on the key.

## 3.6.0-rc.24 — 2026-12-05

- **Code: one word for each kind of session.** The screen says "session"
  for two things: mlxtop's own run (the session summary, `u`) and the
  client sessions it infers (the sessions panel, `session A`). The code
  now calls the first a run (`run.rs`, was `session.rs`) and the second a
  conversation (`conversations.rs`, was `sessions.rs`), as do its comments;
  the usual speeds kept from earlier runs are `EarlierRuns`. The screen, the
  Journal, the JSON snapshot and the metrics read as before. CONTRIBUTING
  explains the words.

## 3.6.0-rc.23 — 2026-12-05

- **A slowdown put on compression tags the paging panel.** Compression is a
  lane of the paging panel; the tag went to a standalone compression chart
  the Overview no longer draws, so nothing was tagged.
- **Docs:** the user guide walks the Overview in the order it is drawn, with
  "What limits this server" right after it; stale descriptions (a standalone
  compression panel, swap and file I/O panels, the queue as the requests
  panel, the header's window) are gone. The README's "New in 3.6" leads with
  what limits the server.

## 3.6.0-rc.22 — 2026-12-05

### What limits this server

- **mlxtop says what limits the server and what to change.** A ranked list
  of what this session measured, each with its cost (seconds waited, answer
  time lost), what was measured and the one step it supports: requests
  waiting for a first token, weights read from disk while answering (with
  the model size that would fit), memory episodes (how long, what was
  compressed, the prompt being read), lost cache, heat, and sessions sharing
  the model. Under a healthy verdict the Overview names the biggest
  (`Biggest limit this session: … · b for all`); `b` opens the list; `u`,
  `--once` and `limits[]` in `stream`/`serve` carry it. mlxtop now finds a
  GGUF model's size on disk (`runtime.model_size_bytes`).
- **A memory verdict says what is measured:** the room left for models and
  the prompt being read, instead of `Free memory; stop unused models or
  apps`.

### Sessions

- **A one-off request starts its own session.** A request continues a
  session only when its prompt is at most twice that session's last plus
  16,000 tokens: a 261.9k test prompt no longer takes over session A and
  pushes A's next requests into B. Two days of the oMLX log: four requests
  re-filed, no conversation broken.
- **One row a session:** letter, context, `answering 110 tok/s`, `reading
  prompt 86%`, `waiting 36s` or `idle 4m`, then its last ten minutes on the
  same row. Prompt and answer marks no longer merge between rows; sessions
  idle for two minutes are dimmed; the footer says `sessions`.

### Paging

- **The title says what memory is doing now** (the last 10 s): `memory not
  tight`, or the OS's level and what moves, `pressure watch · compressing
  865.0 MiB/s`. It no longer shows a red `swapping · memory is short` a
  minute after an event, for 0.6 MiB/s of swap.
- **Each lane's bars are coloured by their own rate**, and a one-second
  compression blip is not heavy compression (3 s at the warning rate, or
  1 GiB in a spike).
- **One Journal story per memory episode:** a `MEMORY` row when it begins
  (`pressure watch · 2.1 GiB left for models · GPU memory 27.8 GiB, +1.2 GiB
  in 4m · while a 261.9k prompt is read`) and one when it ends (`normal again
  after 1m 45s · compressed 1.6 GiB · swap peak 614.4 KiB/s`), instead of
  seven rows in the preview.

### Prompt load

- **One huge prompt does not set the scale:** it covers the prompts shown up
  to three times their median; a larger one is drawn to the top with `↑` and
  its own size.
- **Quieter rows:** the change and the prefill progress share a row on a
  wide panel; the speed row shows only when most bars have one; `cached
  unknown` only where the runtime reports cached counts per request.
- **Empty charts say what is in hand:** the KV cache chart `reading a 261.9k
  prompt · hit counted when it ends`, generation `no answer yet · first
  token in about 30s`.

## 3.6.0-rc.21 — 2026-12-05

- **A model read from disk while it answers is named.** On the owner's
  server the model's files are 42 GiB on a 36 GiB Mac: three answering
  seconds in four read weights from disk, at 118 tok/s against 172 without,
  and the verdict said `Healthy · no bottleneck`. When half or more of the
  answering seconds read weights from disk and the answers are at least 15%
  slower in them, the verdict is `▲ Weights read from disk while answering ·
  118 vs 172 tok/s`, with the share of answering time and the step that
  follows (a smaller model or quantisation). `verdict.state` gains
  `weights_from_disk`.
- **GPU power draws no gaps between samples** on a wide panel: under the
  GPU's unbroken load line they read as missing samples.

## 3.6.0-rc.20 — 2026-12-04

- **A quick way back to the default layout.** `L` (or `l`, without Shift) on
  the Overview puts every panel back and removes the saved layout. While the
  panels are arranged by hand the footer shows it, `L reset layout`, and over
  a border, `L resets all` beside the double-click that resets that border.

## 3.6.0-rc.19 — 2026-12-04

### What caused a memory spike

- **Compressor spikes are put on the processes they moved** (macOS). mlxtop
  reads every process's compressed memory with `top` every 5 s, and at once
  when the compressor moves 16 MiB/s or more; a spike is compared before
  and after. Pages read back: the processes whose compressed memory fell
  (`WindowServer read back 140 MiB`). Pages compressed: the processes that
  were squeezed and the one that grew (`Safari, Notes squeezed · splash grew
  2.1 GiB`); `no single process` when none stands out.
- **Decompression alone is not tight memory.** It is drawn in blue, changes
  no state and is never titled "memory is tight"; orange and `heavy
  compression` are for pages being compressed.
- **Paging title:** `decompression up to 67.0 MiB/s · WindowServer read back
  140.0 MiB`; the names go on the panel's bottom edge when the title has no
  room.
- **Journal:** one `COMPRESSION` row when a spike ends, with its size, time
  and names, instead of `compression churn` and the `LLM READY` after it.
- **Processes:** a `COMPRESSED` column and sort order, and the machine's
  largest holders on the table's edge.
- **Switch and cost:** `compressed_processes` ("Name memory spikes" in
  Settings), on by default; about 3 points of one core on the M4 Max server.
  A reading that takes 0.5 s or more backs off. Names stay on screen and in
  the Journal: not in exports, recordings or the log.

## 3.6.0-rc.18 — 2026-12-04

- **The border to drag is unmistakable.** Over a border between panels, the
  line a press grabs is drawn heavy and white with arrows at the pointer
  (`◀▶` across a column border, `↕` on a row border), and only that line:
  the selected chart's cyan frame steps back until the pointer leaves, and
  the title row under a row border, which selects a chart, is no longer
  marked. The footer says which way it resizes (`drag ◀▶ to resize columns`,
  `drag ↕ to resize rows`).

## 3.6.0-rc.17 — 2026-12-04

### Waiting for a first token

- **Waiting is told apart from reading.** A request in the prompt phase whose
  count of tokens read has not moved for 5 s is waiting, not reading. On the
  owner's server with five sessions, requests spent 82% of their time that
  way (first token: median 44 s, worst 112 s) while mlxtop said `healthy`.
- **Verdict:** `▲ Waiting for first token · C 1m 8s · E 1m 6s`, with what the
  sample shows (`2 prompts waiting while 1 answer is written`, or `The GPU is
  idle while the runtime reads 36.3 MiB/s from disk`) and `Fewer sessions at
  once shortens the wait`. `verdict.state` gains `first_token_wait`.
- **Sessions panel:** `waiting 1m 8s` (yellow from 10 s) and yellow dots on
  the timeline for those seconds; `reading prompt 42%` only while tokens are
  read. Requests whose size the runtime has not reported yet share a `?`
  line. Every session is listed: one line each when two do not fit. The
  bottom edge leads with `first token: median 10s · worst 37s`.
- **Journal:** the time column reads `waited 39s → prompt 2s → answer 3s`;
  one `FIRST TOKEN` row when waits begin and one when they are over.
- **Sharing:** a slowdown with no other reason and a prompt-phase request
  beside the answers is sharing the model, said calmly.

### Small terminals

- **A digest instead of a refusal.** Below the charts' minimum (now 72×22,
  was 72×24) mlxtop shows the verdict, the speeds, a line per session, the
  memory headline and GPU, KV cache and paging in words; from 14 rows, small
  histories of generation and GPU and the newest Journal rows. It works down
  to 30×6.

### Overview

- The header names no session: the sessions panel does, and the machine's
  facts keep their place.
- From 40 rows the host row keeps 11 rows by default.
- The Journal preview leaves out a state that returns within 30 s (paging,
  compression, status, GPU load); no tag is cut.
- Generation lanes are equal in height and ordered by letter.
- Prompt load names the rows under its bars (`prompt`, `tok/s`, `out`) and
  counts requests awaiting their size as one (`+3 awaiting size`).
- The footer calls the paging panel `paging`.

## 3.6.0-rc.16 — 2026-12-04

- **"Memory is tight" follows the OS.** A Mac serving a model that fills most
  of its RAM runs at 10–16% free with macOS pressure normal; mlxtop called
  that tight because of its 10%-free rule, beside a memory panel saying
  `3.7 GiB for models before swapping`. With pressure normal, memory is now
  tight only at 5% free or less, or at 10% while file paging is heavy (16
  MiB/s, pages evicted and read straight back). Warning and critical
  pressure count as before.
- **The paging title gives the file paging it means:** `file paging up to
  8.0 MiB/s · memory is tight`, since file paging has no lane.

## 3.6.0-rc.15 — 2026-12-04

### Several sessions at once

- **Every panel knows the sessions.** With two sessions or more, each has a
  letter and a colour of its own (none of them a warning colour), and a
  request is named `A·16` on every panel: prompt load's headline and bars, the
  generation lanes (one per session), the sessions panel and the Journal. The
  header gives one status per session: `A answering 63.9k · B reading 45.7k`.
- **Sharing the model is said calmly.** A slowdown whose reason is a new
  prompt read beside an answer is `● Sharing the model · A's answer beside
  B's prompt`, in cyan; nothing is painted and no panel is tagged. Real
  causes stay warnings. The generation title gives each session's speed when
  the runtime reports every answer's.
- **Journal:** finished requests carry their session; the full Journal's
  filter steps through each session; a request is long against its own
  session's usual; a cache miss says whose prompt took the room
  (`after B's 9.9k prompt`); status and GPU rows that flip back within 30 s
  stay out of the Overview's preview.
- **Export:** `sessions[]` in the JSON snapshot; `mlxtop_sessions_active` and
  `mlxtop_sessions_running` in Prometheus.
- **A conversation's first prompt is not graded:** it is new to the cache,
  so prompt load says `cached 14% · new conversation` in cyan and the KV
  cache chart does not draw that interval red.

### Arrange the Overview

- **Drag a border** between rows or columns to resize panels, or the line
  between GPU and GPU power, or KV cache and runtime disk; drag a corner to
  move both. Double-click a border to reset it, `L` resets everything. With a
  chart selected, Ctrl (or Alt) + arrows grow and shrink it. The layout is
  kept in `config.json` as proportions, so it fits any window size.
- **The pointer shows what it can do** in terminals that support OSC 22
  (kitty, Ghostty, foot): resize arrows over borders and corners, a hand over
  charts. In every terminal a border under the pointer turns cyan and the
  footer says `drag to resize · double-click resets`. `pointer_shapes`
  turns the shapes off.
- **Short windows:** throughput keeps 8 rows at 100×30 (it had 4), and a
  resize redraws the whole screen.

### Smaller changes

- The GPU chart has no load word on its edge; its colour says it.
- `cached unknown this request` appears only where other requests' cached
  counts are known; the baseline status is said once.

## 3.6.0-rc.14 — 2026-12-04

### Overview

- **Sessions say what they are doing.** Each session takes two lines: its
  letter, context, what it is doing now (`answering`, `reading prompt 42%`,
  `waiting` or `client's turn 38s`), its speed and how many requests it sent;
  then its last ten minutes on the panel's own time axis, with a minute scale
  under them: waiting as yellow dots, the prompt in blue, the answer in cyan,
  blank while the client works. A session stays listed for ten minutes after
  its last request, so one between requests no longer disappears. The bottom
  edge gives the server's measured speed with requests together and alone
  (`together 177 · alone 121 tok/s`) once both have been seen.
- **GPU power marks a slowdown put on the GPU:** its samples take the
  slowdown's colour, so a drop in power lines up with the slow generation.

## 3.6.0-rc.13 — 2026-12-04

### Overview

- **The queue shows your sessions.** Runtimes report no session, so mlxtop
  infers one: a request joins the session whose context it continues (its
  prompt is at least that session's last one; 10 minutes idle ends a
  session). Each session has a lane on the shared time axis: waiting `░`,
  reading its prompt `▒`, writing its answer, blank while the client works.
  The gutter gives its letter and context; small one-off calls share an
  `other` lane. On the oMLX server's log the rule split two concurrent agent
  sessions cleanly.
- **Prompt load compares within a session:** `Δ +692 vs previous in B`,
  instead of against whichever session asked last.
- **Memory says how much models can still use before swapping:** `3.8 GiB
  for models before swapping` (free memory plus file cache), with `GPU limit
  allows 6.2 GiB` beneath when the limit is further; `2.0 GiB for models ·
  GPU limit` when the limit comes first. The Journal, `--once`, the advice
  and the new `host.memory.model_room_bytes` / `mlxtop_memory_model_room_bytes`
  use the same figure.
- **GPU load is graded again** (green, orange from 75%, red from 90%), and
  **GPU power is a chart of its own** under it, with a watts axis; `clock held
  1204/1578 MHz` in red only while the GPU is busy below its top clock.
- **The KV cache hit chart and the runtime's disk traffic are separate
  charts** in the same column.
- **Row heights:** memory, KV cache and paging take a fixed share; generation,
  prefill and the GPU get the rest; the recent Journal is shorter.
- **Space pauses and resumes**, and the footer says so on every view.

## 3.6.0-rc.12 — 2026-12-04

### Overview

- **The Apple GPU is one chart again.** The rc.11 lanes ran together. The
  busy area keeps its 0/50/100% axis, and the GPU's power is a second line of
  white dots on its own scale; the title reads `100% · 44 W` and the bottom
  edge keys both, `━ busy · • power 0–50 W`. The clock is not drawn: while
  the GPU is at least 90% busy below 90% of its top clock, the edge leads with
  `clock held 1204/1578 MHz` in red and the power dots turn red.
- **Paging has no file I/O lane.** Outside tight memory it showed every
  process's ordinary file reads; the KV cache panel's `weights` row shows the
  runtime's own reads from disk. Heavy file paging while memory is tight
  still names the panel's title, `file paging · memory is tight`.

## 3.6.0-rc.11 — 2026-12-04

### Overview

- **The Apple GPU as three lanes.** On Apple silicon the GPU panel draws
  busy, power and clock as lanes, the way the paging panel draws its own:
  a clock held below its top shows as a dip in its lane. The changing
  `GPU 33 W 1577 MHz` text is gone from the header and the chart's edge.
- **The queue splits each request into waited and running.** One-second polls
  cannot see a short prompt being read, so the old prompt/answer split
  mostly showed a whole request as answer. A wait of 2 s or more, and at
  least a quarter of the request's time, is yellow.
- **The recent Journal shows what changed.** Slowdowns, pressure, paging and
  engine changes always show. A finished request shows only when it stands
  out: it ended without an answer, waited 2 s or more, took twice the
  recent median, or ended during a slowdown. The full Journal (`3`) keeps
  every request.
- **A busy GPU is not an alarm.** GPU load is drawn in the chart's own
  colour at every level; red comes only from a slowdown linked to the GPU.
- **Labels are lowercase** (`live`, `last`, `median`, `cached`, `out`,
  `pressure`, `recent journal`). The Journal's event tags stay in capitals.
- **Memory:** the history chart's axis is a plain scale (`5.0 GiB`), and
  every part in the legend has its unit.
- **Generation lanes** name the request alone; the scale is given once on
  the bottom edge.

### Fixes

- The Journal and the queue now give a request the same time: the Journal
  counted only the gaps between sightings and missed the poll a request
  ended in.
- The recent Journal kept a finished request's time in its own column only
  in the full view; the Overview's preview rewrapped the row and lost it.

## 3.6.0-rc.10 — 2026-12-04

### Apple silicon

- **The Apple GPU's own power and clock, without sudo.** The header gives
  `GPU 8.5 W 1577 MHz` beside the machine's power, and the GPU chart's bottom
  edge gives the clock against its highest (`saturated · 8.5 W · 1204/1578
  MHz`), so a GPU held below its top clock while the model slows shows where
  the slowdown does. The clock shows once the GPU works a fifth of the time.
  mlxtop reads the kernel's IOReport channels through public IOKit calls,
  not Apple's private IOReport library: the GPU driver's energy counter, and
  the time the GPU and each CPU cluster spend at each clock step, priced at
  the clocks the device tree lists.
- **CPU clusters:** how busy the efficiency and performance cores were and at
  what clock, in `--json`, `stream` and `serve`.
- **Export:** `host.gpus[].power_w`, `clock_mhz` and `clock_max_mhz` (an
  NVIDIA or AMD card's board power and graphics clock too), `host.cpu_clusters`,
  and the Prometheus metrics `mlxtop_gpu_power_watts`,
  `mlxtop_gpu_clock_hertz`, `mlxtop_gpu_clock_max_hertz` and
  `mlxtop_cpu_cluster_*` labelled `cluster="efficiency"|"performance"`.
- **The diagnostics log** ends each `event=sample` line with `gpu_mw=`,
  `gpu_mhz=` and `gpu_active=`, for judging a later held-clock rule against
  real sessions.

The power manager's CPU, Neural Engine and memory energy counters do not
update for a process without root, so mlxtop shows no power for them.

## 3.6.0-rc.9 — 2026-12-03

### Overview

- **The queue is a bar for each request.** rc.8's timeline scrolled with
  the clock, so a request slid away while you read it. Each request in the
  window is now one vertical bar, in the order they arrived, newest on the
  right: its height is its time, stacked as waited `░`, prompt (blue) and
  answer (cyan), with its number and total seconds under it. A bar moves only
  when a new request arrives. The bottom edge keeps the most at once and the
  longest wait.
- **Paging is one panel.** Swap, file I/O and compression are lanes of one
  panel, each scaled to its own peak and coloured by how much it can hurt.
  A quiet lane shrinks to a baseline (swap keeps `1.1 GiB of 2.0 GiB held`),
  and the title says whether any of it can slow the model: `light swapping ·
  memory not tight`, `file paging · memory is tight`, `swapping · memory is
  short`.
- **Memory is a bar, a headroom line and a chart of what is left.** Under
  the RAM bar, one line gives what is left before the GPU limit (or RAM runs
  out) and the context forecast; below it a chart of that margin over time
  shows it shrinking. The kinds of memory and their sizes moved to the bottom
  edge. The GPU % line and the by-app list are gone: the header and Processes
  show them.
- **KV cache charts its hit rate.** SSD read and write lanes appear under it
  only while the disk moved in the window. The bottom edge gives the RAM and
  SSD shares, the prefill time the cache saved, what the SSD is doing and its
  size. A model reading its weights from disk still gets its warning row at
  the top.

## 3.6.0-rc.8 — 2026-12-03

### Overview

- **The queue is a timeline of the requests.** With one request running it
  was a flat line at 1 across most of the panel. It now draws each request
  in the window on the same time axis as generation and GPU, a lane each:
  `░` while it waited, `▒` while its prompt was read, `█` while it answered,
  named under its start by its number, prompt size and where its time went
  (`#13 3.0k · waited 6s · prompt 4s · answer 30s`). The bottom edge gives
  the window's most at once and longest wait. Enlarged, the requests running
  now are listed above it. With more at once than rows, or a runtime that
  lists none, the counts over time stay.
- **Requests have numbers instead of ids.** `#14` names a request in prompt
  load's headline, the queue, the generation lanes and Journal, counted as
  they arrive. Journal showed an id's first eight characters and the queue
  its last six, so the same request had two names nobody could relate to.
- **Prompt load shows the cached share of prompts that hit oMLX's cache.**
  Those were the grey `unknown` bars: oMLX sizes a cached prompt by its
  uncached part while reading it, so its totals as it ended never matched.
  A blue bar with no green is a prompt the cache held none of, as oMLX's own
  totals say.

## 3.6.0-rc.7 — 2026-12-02

### Overview

- **The host row is back.** 3.6.0-rc.6 replaced the memory chart,
  the KV cache chart and the swap and file I/O charts with two text panels
  and three one-line rows, so when a model slowed, memory, paging and the
  cache could no longer be compared with it over time. Overview again leads
  with memory (pressure, GPU and RAM meters, what is left and its history),
  the KV cache's hit rate or disk traffic, and swap above file I/O above
  compression, as in rc.5. The fixes that came with that change stay: pending
  prompt sizes, "prefilling + generating", waits that keep showing during a
  prefill, and stall recoveries that stay visible.
- **The queue lists each running request with its own speed again**, in
  place of a table of past timings with columns that could not fill.
- **The GPU chart is a line again, with no grey fill under it.** A busy GPU
  filled the plot, and the fill read as a grey background.
- **Swap and file I/O stop flipping their words.** A closed panel's one-line
  state now describes its window, not the last poll, with a small history of
  the traffic beside it.
- **The footer names `Shift+↑↓` (requests) and `{ / }` (interval) again.**

### Journal

- **The runtime's lifetime average reads `SERVER AVG GEN`**, not `AVG GEN`,
  and a GPU BUSY row gives a speed only when it is measured live. On the
  owner's server a row read "GPU 93% busy · AVG GEN 73.4 tok/s" while
  answers ran at 121 tok/s.
- **Request times read `4s`, not `4.0s`**, when polls measured whole seconds.

## 3.6.0-rc.6 — 2026-12-01

### Overview

- **Generation draws its usual speed while all is well**, as a grey dashed
  line with its value on the axis, so a fall shows before it is called a
  slowdown. During a slowdown it is the solid yellow line as before.
- **Answers sharing the model get a lane each.** While more than one
  request generated at once in the window, the generation chart draws each
  request's own speed in a lane, on one scale, named by its id's tail.
  The summed speed hid which answer got less of the model.
- **A saturated GPU's load word is red**, as its line and reading are; it
  was drawn in the panel's blue.

### Keys

- **`q` quits from the help screen**, as the help itself says; it was
  swallowed until help closed. **`Q` (Shift or Caps Lock) quits** as `q`
  does, except in the process filter and Settings fields, where it is typed.

## 3.6.0-rc.5 — 2026-11-30

### Overview

- **One answer's fast stretch is no longer a usual speed to fall from.**
  On the owner's server one answer from a drafting model ran at 55, then
  115, then 55 tok/s at the same depth on a busy GPU; mlxtop learned the
  115 and called the return a 48% slowdown. Where speed is not judged per
  verify pass, a usual speed must now come from more than one request, or
  from earlier sessions. Replaying that day's log, flagged samples fell
  from 23 to 4.
- **Prompt load no longer calls an unseen cache share "computed".** A
  request whose prefill ran before mlxtop started drew all blue; its bar
  is now grey, `CACHED unknown`, with an `unknown` swatch in the legend,
  until oMLX's totals give its cached count as it ends.
- **An empty prefill chart says why**, `No prompt read since mlxtop
  started`, and its title no longer shows the server's lifetime average,
  which read as a reading of the empty chart.
- **A GPU busy with the model is cyan, not red.** Load is a warning only
  when something other than the model keeps the GPU busy.

- **Swap and file I/O chart only what can slow the model.** Swap draws its
  lanes while something is swapped in the window, file I/O while memory is
  tight; otherwise each says its state on one row. Compression moves up
  beside them and takes the rows, and the queue has its slot to itself.
- **One Journal row per request, when it ends.** A short ID, prompt, cached
  share and output, then where its time went in a column of its own
  (`prompt 5.0s → answer 25s`). The two PROMPT rows each request had, one
  reading `0 prompt` before the engine counted it, are gone, as are status
  rows flipping between untracked and prefilling.

- **Disk traffic reads as two lanes.** Swap, file I/O and the KV cache
  panel's disk work draw `read` above `write`, each a bar chart on its own
  baseline, named and scaled at its left; a lane with nothing in the window
  keeps one line, `write · none`. The mirrored charts of rc.1 and rc.2, read
  above a zero line and write hanging below it, were hard to read.

- **The queue's bars count requests.** One running request is one row, not
  a full panel; a queue taller than the panel is scaled to it.

- **Prefill is charted on a well-cached session.** oMLX publishes a live
  prefill rate only after two chunks; a prompt mostly restored from its
  cache finishes sooner, so the chart stayed empty. Each prefill is now
  charted when it ends, at the tokens it computed over the time it took.
- **A prefill is judged at the depth it has reached.** Every chunk attends
  over all before it, so a long prompt reads slower as it goes; judged by
  prompt size, its first chunks became its usual speed and the rest a
  slowdown. And the blocks a prefill saves to the SSD cache are no longer a
  reason it slowed: they are its work showing.
- **The KV cache panel draws the engine's reads and writes**, as the
  paging panels do, and drops its "last" row, which
  repeated prompt load's CACHED reading. Its weights row shows only once a
  model is really read from disk while decoding.
- **The memory history uses the bar's own colours**, and the legend spaces
  each swatch from its name, so a band is matched to its name at a glance.
- **The queue panel** puts its counts on the edge (`1 active · 0 waiting`)
  over stacked bars of the window, running under waiting.
- **The GPU chart is a line**, without the grey body a busy GPU filled the
  plot with. **The top bar keeps only the heartbeat.**
- **The terminal theme** keeps the terminal's own background and text
  colour: information is its text colour, secondary text is dimmed, grades
  are its red, yellow and green, and impact is magenta. It reads on a blue
  or white terminal as well as a black one.

- **Swap and file I/O are two panels.** "paging / I/O" drew swap and file
  paging as one bar, so a model reading its files looked like swapping. Now
  **swap** and **file I/O** stand one above the other, each with what was
  read and what was written. Swap is graded always; file paging only while memory is
  tight, and is blue otherwise. A panel with no traffic keeps one line.
- **Charts name what their bars are made of.** The KV cache chart's bars
  show the model's weights under KV cache traffic, and prompt load's show
  cached under computed tokens, each with a legend in its title.
- **The top takes three rows, not five.** The runtime card's box is gone:
  one row names the runtime, model and state (`● idle · live`) with the
  machine at the right, and the assessment's row carries GPU memory, the
  runtime's memory and CPU. The state is a quiet dot and word; only an
  unreachable runtime keeps a filled badge. The rows go to the charts.
- **Themes.** Settings has a **Theme**: dark, light, contrast, colorblind
  (Okabe–Ito) or terminal (your terminal's own colours). Every frame is
  drawn in the dark palette and recoloured, so no view is left out.

### Fixes

- **An idle GPU is no longer blamed for slowdowns it had no part in.** Apple
  Silicon's GPU counter reads 0% in about a third of the samples of a model
  decoding at full speed; replayed against a Mac Studio's log, 9 of 15
  slowdown samples named "GPU underused · GPU 0%" as the reason. While a
  model generates on unified memory, a 0% reading now keeps the last real
  one. The GPU chart stops flickering to 0% for the same reason.

- **The Homebrew upgrade hint works on Homebrew 7.** `mlxtop update` and the
  docs now say `brew upgrade maximpri/tap/mlxtop`. Homebrew 7 refuses the
  short `brew upgrade mlxtop` for installs made before it began requiring
  third-party taps to be trusted; the full name is accepted either way.

## 3.5.0 — 2026-11-28

### Runtimes

- **Basalt.** mlxtop detects [Basalt](https://github.com/jesdga95/basalt), the
  Strata fork for NVIDIA Blackwell, by its `basalt` executable, or selects it
  with `MLXTOP_PROVIDER=basalt` (default port 8080). It reads Basalt's
  `basalt_*` Prometheus series and `/v1/models`: live decode and prefill
  rates, running and waiting requests, prefix-cache reuse, first-token time,
  GPU memory, and whether the model is unloaded, loading or asleep. The
  usage recorder accepts `basalt`.
- **Magnitude.** mlxtop detects [Magnitude](https://github.com/magnitudedev/magnitude)
  by its `magnitude` CLI, desktop app, the `magnitude-service` that serves
  its API or its `magnitude-inference` engine, or selects it with
  `MLXTOP_PROVIDER=magnitude` (default port 10100). It reads the model
  catalogue at `/inference/v1/models`; Magnitude publishes no live rates or
  queues, so request history comes from the usage recorder, which now
  accepts `magnitude`.
- **oMLX without authentication.** With "Disable all authentication" on a
  loopback bind, oMLX serves its admin statistics without a login, but
  mlxtop needed a key to log in first, so speeds, requests and cache stayed
  `not observed`. Now mlxtop asks for the statistics without a credential
  when it has no key, or when oMLX answers a login with `No API key
  configured`. `mlxtop doctor` names that answer instead of suggesting the
  endpoint is disabled. A login oMLX refuses with that answer or with its
  lockout (429) is retried once a minute, not on every poll. Thanks to
  jetnet (#69).
- **Adapters checked against each runtime's current release.**
  - llama.cpp's combined `llama serve` binary is detected.
  - Sushi is found on its own port, 12345, after mlx-serve's 11234.
  - oMLX's prefill progress counts the cached prefix as read; oMLX counts its
    prefill over the uncached tokens, so a mostly cached prompt read near 0%.
    A server preloading pinned models shows as `loading`, not down.
  - Strata's prefill gauge counts as live only while the engine reads a
    prompt; it keeps the prompt pass's mean through decode. Its `strata-hy4`
    and `strata-inkling` engines are detected, and an unloaded model shows as
    `unloaded`.
  - Jan's catalogue leaves out its cloud models, and its `Jan-Desktop` app and
    `jan-llama-worker` and `mlx-server` engines are detected.
  - Magnitude's Linux `magnitude-desktop` app is detected.
  - TensorFold restarts are noticed from its own start-time series.
  - KoboldCpp shows its model name and queued requests.
  - GPT4All's 401 says to enable its local API server, not to check a key.

### Fixes

- **`mlxtop serve` answers a refused request.** A client that sent its
  request too slowly or too large could get a connection reset instead of
  the 408 or 413 reply: the server closed with request bytes still unread.
  It now ends the reply and drains the client briefly before closing.

## 3.4.1 — 2026-11-22

### Runtimes

- **A server on this machine's own address is local.** A runtime bound to
  one of this machine's LAN or Thunderbolt addresses, as on a cluster where
  each Mac serves its peers, was called a remote API and left out of local
  hardware correlation. Now an address one of this machine's interfaces
  holds counts as local, like loopback. Credentials still go only to
  loopback unless `MLXTOP_ALLOW_REMOTE_AUTH=1` is set. Thanks to Samuel Reed
  (#65).

### Delivery

- **The Windows clock reads the time with `jiff`.** `chrono`, used only for
  the Windows header clock, is unmaintained, and the dependency check
  refused it (#66).

If you run 3.3.0, update with the install script or Homebrew, or [check what
`mlxtop update` installed](https://github.com/maximpri/mlxtop/blob/main/CHANGELOG.md#updating-from-330-with-mlxtop-update).

## 3.4.0 — 2026-11-16

mlxtop learns what fast means for the machine it watches. It reads what the
model reads per forward pass and what the chip can move, and estimates how
close decode runs to that limit; it judges usual speed per verify pass and at
the same context depth, keeps it across sessions, says how much more context
fits, and names what first tokens lose to cache misses, model loads and
overlapping requests. It also carries every fix from the review of 3.3.0
(3.3.1 was never released; its fixes ship here). **Update with the install
script or Homebrew:** 3.3.0's updater runs on the TLS crates this release
replaces; if you use it anyway, check what it installed as shown below.

### Updating from 3.3.0 with `mlxtop update`

`mlxtop update` in 3.3.0 still works, but it downloads over the TLS crates
this release replaces. The install script or Homebrew avoid them. If you use
`mlxtop update` anyway, confirm afterwards with your system's own tools that
the installed binary is the published one (macOS on Apple Silicon, Linux):

```sh
mlxtop update
v=3.4.0
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) t=aarch64-apple-darwin ;;
  Linux-x86_64) t=x86_64-unknown-linux-musl ;;
  Linux-aarch64) t=aarch64-unknown-linux-musl ;;
esac
a="mlxtop-$v-$t.tar.gz"; u="https://github.com/maximpri/mlxtop/releases/download/v$v"
d="$(mktemp -d)" && cd "$d" &&
curl -fsSLO "$u/$a" &&
curl -fsSL "$u/SHA256SUMS" | grep " $a\$" | shasum -a 256 -c - &&
tar -xzf "$a" &&
cmp "mlxtop-$v-$t/mlxtop" "$(command -v mlxtop)" &&
echo "OK: the installed mlxtop is the published $v"
```

It prints `OK` only when the binary `mlxtop update` installed is byte for byte
the one in the release; otherwise reinstall with the install script. From 3.4.0
on, `mlxtop update` is safe again.

### Is this speed normal?

- **How close decode runs to the chip.** Diagnostics (`d`) estimates the
  share of the chip's peak bandwidth decode reads, counted per verify pass,
  and with a draft its payoff; `--once` adds `DECODE`/`DRAFT` lines, the
  session summary gives it by context, and a healthy verdict notes when decode
  is near the best this Mac has reached. Nothing is shown when an input is
  unknown or it would exceed 100%.
- **The chip's memory bandwidth.** The runtime card's bottom edge names the
  peak its maker publishes beside the chip (`410 GB/s` on a 32-core M4 Max,
  not the 40-core part's 546), and `--once` adds it to the METAL line. A chip
  or bin mlxtop cannot tell apart shows nothing, and the figure is the first
  field to go when the edge is short.
- **What the model costs, in Diagnostics.** `d` and `mlxtop doctor` show the
  weights one forward pass reads (decoder layers and output head, not a
  vision tower, MTP head or embedding lookup), bits per weight and
  quantization, KV bytes per token and its format, the state each sequence
  holds, the draft, the context allowed and trained, and the runtime's
  version. For a local MLX model they come from its `config.json` and
  safetensors headers, never its weights, read once per model; llama.cpp,
  Ollama, LM Studio, vLLM and SGLang give theirs through their APIs.
- **Usual speed compared like with like.** With a draft whose runtime counts
  tokens per verify pass (Splash), speed is judged per pass, so text the draft
  guesses less well, such as thinking on, is not a slowdown. With the model's
  weight and KV bytes known, earlier speeds are scaled to the current depth,
  so a KV-heavy model twice as deep is not called slow.
- **Usual speeds survive restarts and upgrades.** mlxtop keeps each model's
  usual generation speed by context, numbers only, in a private file, so a
  new session judges its first request against earlier sessions. A model that
  now runs slower says so once: "This model now generates 31% below its usual
  from earlier sessions at this depth, since oMLX 0.7.3 became 0.8.0". Turn it
  off in Settings; `r` now asks first, and `f` there forgets what was kept.

### What limits it

- **Heat is named on Apple Silicon.** mlxtop reads macOS's thermal pressure
  level (`notifyutil`) every 5 s; `pmset` printed no CPU limit on Apple
  Silicon, so Thermal never fired there. From `heavy` up the card reads
  `THERMAL heavy` and the verdict `Thermal limit`; a slowdown while the level
  rises (from `moderate` up) is put down to `thermal pressure …`. A level that
  cannot be read shows `thermal —`, never nominal; Intel Macs keep `pmset`'s
  CPU speed limit.
- **How much more context fits.** The memory panel shows the tokens each
  request in flight can still add (`≈37k tokens at 2 requests`), from the
  runtime's own KV room or plan where it reports one, the configured window
  for llama.cpp-style runtimes, or memory left for MLX. Diagnostics shows the
  arithmetic. It is an estimate, never coloured, and the first row to drop.
- **Wired-limit advice** comes from 90% of `iogpu.wired_limit_mb` or of
  Metal's recommended working set, where MLX warns generation can slow.
- **The session summary keeps each model load's peak memory**, with the
  context it held then, after the model is unloaded.
- **What first tokens lose.** The Journal names a long prompt read in full
  right after a cached one of similar length (`CACHE MISS`), a model load
  (`MODEL LOAD`), requests recomputed for a full KV cache (`KV CACHE FULL`)
  and, once a session, two requests at once that bought no throughput
  (`OVERLAP`, noting oMLX's `max_concurrent_requests`). The summary adds the
  time first tokens lost and Diagnostics the evidence. Nothing is coloured: on
  a month of one Mac Studio's logs the cache rule fired 5 times in 10,653
  requests.
- **A full KV cache is named.** A slowdown while the runtime recomputes
  preempted requests reads `KV cache full · 2 requests recomputed`, ahead of
  the prefill it causes.
- **NVIDIA and AMD limits.** The GPU table adds power against its cap
  (`183/450 W`), clock against its maximum, memory activity and the PCIe link
  as width allows. Throttling, slow links and who holds a full card's memory
  are told in Diagnostics, and a card held for heat is named when generation
  slows. A field an older driver lacks no longer costs the core readings.
- **Strix Halo and other AMD APUs** show their memory as the one pool it is,
  RAM held against its GTT limit, never a near-empty VRAM meter. AMD cards add
  memory activity, power, clocks and GTT, without waking a sleeping card.
- **Energy per token on Linux and Windows** uses the GPUs' own power,
  labelled as such.

### Runtimes

- **Splash's draft, counted per verify pass.** mlxtop reads tokens per verify
  pass from Splash's counters, matching Splash's own log within its rounding,
  shows them beside a lone request's output, and reads the KV room in
  Splash's memory plan. Splash 1.6 also says what paused decoding and held
  each first token. Under oMLX, Splash's status is private, and Diagnostics
  says so.
- **The completion log no longer passes off a whole request's rate as
  generation speed.**
- **llama.cpp no longer wakes a sleeping server.** mlxtop reads `/metrics`
  first and `/slots` only while a request runs; a server started with
  `--sleep-idle-seconds` can sleep and reads as idle, with `Asleep` in
  Diagnostics. Each answering request gets its own row in prompt load, the KV
  cache panel shows its hit rate, and Diagnostics adds slots and speculative
  decoding.
- **Prompt speed and model load for finished requests.** The usage recorder
  reads llama-server `timings` from any runtime, Ollama's prompt and load
  durations, LM Studio's model load time, and oMLX's prompt speed and model
  load. Prompt load shows `MODEL LOAD`
  and `PREFILL` beside a reported request's speed.
- **SGLang and TensorFold speeds are live.** Decode rates come from counters
  that move every step, so slowdowns are judged while they generate. vLLM,
  SGLang and TensorFold add KV room left, preemptions, draft tokens per verify
  pass and per-interval queue waits to Diagnostics. Ollama (one read-only
  `/api/show` per model) and LM Studio add quantization, parameters, experts
  and context to the model facts. No adapter asks a runtime for a route that
  changes state or generates a token.
- **No request to oMLX's port until an oMLX is found.** With no oMLX process
  detected and none chosen, mlxtop no longer probes `127.0.0.1:8000/health`;
  SGLang answers `/health` by generating a token, so an unseen SGLang there
  was made to generate one every few seconds. An oMLX behind a tunnel needs
  `MLXTOP_PROVIDER=omlx` or an `omx` port.

### Output

- **JSON for scripts and agents.** `mlxtop --once --json` prints the static
  report as one line of JSON, and `mlxtop stream` writes one per sample,
  ending quietly when its reader goes away or on a signal. Units are in every
  field name, unknown readings are null, each figure is tagged host, runtime
  or estimate, and no process names leave the machine. Schema 1, experimental
  through 3.4.
- **`mlxtop serve`** answers `/metrics` (Prometheus), `/snapshot` and
  `/health` on 127.0.0.1:10063 from the newest sample, loopback only (reach it
  from another machine with `ssh -L`). The snapshot and metrics carry the
  chip's published bandwidth, the model's facts, decode efficiency, context
  left, the runtime's KV room, preemptions and tokens per verify pass, each
  tagged or described as an estimate where it is one.

- **For scripts and Prometheus:** `stream` and `serve` add the session's time
  lost before first tokens; every snapshot adds the finding against earlier
  sessions (how far below, and the update), and `/metrics` carries both.

### Evidence

- **`mlxtop replay` tallies each reason:** its slow samples, the episodes the
  Journal began with it and episodes per hour of generation. It also lists
  cache misses, model loads, full KV caches and overlap with the slowdowns,
  tallied with their rows per hour and the time each cost.
- **Each sample keeps more evidence.** Log lines end with `pressure=`,
  `thermal=`, `power_mw=`, `draft=` and `ts=` (`na` if not read), and recorded
  samples carry `ts`; older recordings replay as before.

### Fixes

- **A Mac's memory is one pool wherever it is shown.** The memory panel chose
  its layout from the build target, so four tests failed on Linux in the
  3.3.1 test builds (and would in CI there), and a Mac's recording replayed on Linux
  drew the wrong panel. An Apple GPU reading now decides.
- **A local port nobody listens on is asked again within seconds on
  Windows too.** Windows retries a refused connect for about two seconds, so
  the oMLX client read it as a hung server and waited up to 30 s. A connect
  that times out on a loopback address is now a refusal; a hung server still
  waits up to 30 s.

### Fixes from the review of 3.3.0

The rest of this release's notes are the fixes made after a full review of
3.3.0, tried as 3.3.1 test builds and never released on their own.

### Security and privacy

- **TLS crates refreshed.** rustls 0.23.46, rustls-webpki 0.103.17 and
  webpki-roots 1.0.12 clear RUSTSEC-2026-0346 to -0349, -0381 and -0382;
  the last two let a distrusted certificate authority vouch for a server,
  which mattered to `mlxtop update`. CI now runs every cargo-deny check,
  weekly too.
- **Recordings hold no command lines** and are created readable by you
  only. A runtime's command line can carry a key or a home path, and a
  recording is meant to go with a bug report. Recordings made by 3.3.0 do
  contain them: check one before sharing it.
- **No control characters reach the terminal** from `--once`, `doctor`,
  `replay` or the exit summary, whatever a runtime or a recording holds.
- **The oMLX key goes only to a found oMLX.** It is sent when an oMLX
  process was detected or oMLX was chosen, never to another program
  answering on port 8000. The updater accepts release assets only from
  `https://github.com/`; the log is created owner-only.

### The verdict

- **A measured slowdown leads the headline.** A 67% drop read `Compression
  active` while the chart and Journal showed the slowdown; any host state
  other than a critical one now gives way to `Generation slowed` or
  `Generation stalled`.
- **The verdict holds between samples at every interval.** Freshness is
  decided when a sample is taken, so a slowdown no longer turns `Healthy` 5 s
  after a sample at long intervals or while paused. Slowdowns are found at
  30 s and 60 s intervals, the session summary counts work above 10 s, and
  counter-based runtimes keep their rates at 5 s and more.
- **One bell and one story per incident.** A critical episode ends after
  three calm samples (the bell rang 8 times in 75 s near a threshold), a
  state already told within 10 samples is not told again, and a stall that
  comes back within a minute is the same stall. `Paging active` begins at
  the documented 4 MiB/s.
- **A prompt being read is not a slowdown** on runtimes that count tokens
  but list no requests, and a slowdown whose request ends is closed with an
  `ENDED` row.
- **Stopped sampling is shown.** `NO SAMPLE 12s` or `STOPPED` replaces the
  heartbeat, and the verdict reads `Sampling stopped`; a panic message no
  longer prints over the dashboard.

### Readings

- **A failed reading is unknown, not zero.** One failed `ps` made the
  runtime vanish and emptied its speed chart; one failed `vm_stat` raised
  `SWAP THRASHING` at 76 GiB/s. A comma-decimal locale (German, French,
  ...) hid every process and zeroed swap; one non-UTF-8 argument anywhere
  discarded the process list.
- **Process names are real** on macOS (`Google Chrome`, not `Go`), and only
  serving processes are runtimes: `tail -f ollama-notes.txt` is not Ollama.
  Runtimes started through `python` or `node` are still found;
  `MLXTOP_PROVIDER` forces a choice.
- **A stock oMLX shows its speeds.** The key is read from
  `MLXTOP_PROVIDER_API_KEY`, `OMLX_API_KEY`, `server.env` or `auth.api_key`
  in oMLX's own `settings.json`; with none, the Overview says so.
- **A runtime that hangs costs one short wait.** Every request of one poll
  shares 1.5 s, so memory and paging keep being sampled; quit does not wait
  for it. A runtime started after mlxtop shows within seconds, not 30.
  `localhost` and kept-open connections work for oMLX.
- **No runtime reads `No LLM runtime detected`**, and one that stopped
  answering reads `UNREACHABLE` with its age. Every runtime's connection
  changes are logged.
- **llama.cpp averages come from its counters**, not gauges each scrape
  resets; vLLM prefill leaves out cached tokens and is not called live;
  mlx-serve restarts are seen; a server answering 401 or 503 on its second
  port is found there.
- **GPU memory is compared with a limit only when one is known**, and the
  Linux memory panel no longer counts the page cache twice: cache and free
  add up to `MemAvailable`.

### Interface

- **Signals restore the terminal.** `kill`, `pkill`, `timeout` or a closed
  session no longer leave the shell in raw mode; Ctrl-C quits from Help.
- **Small terminals show the verdict** above the size note, and keys other
  than quit wait until the terminal is larger.
- **The Journal reaches its oldest event** when rows wrap; Down past the end
  no longer stores an index Up has to unwind.
- **Replay lists every finding** (it stopped after about 120 requests),
  reports lines it could not read, and refuses files that are not
  recordings.
- **Messages name what is wrong:** `mlxtop dcotor` says `unknown command`,
  a `config.json` that does not parse is reported once, and Settings keeps a
  symlinked config linked and private.
- **The memory panel is laid out as the hardware is.** Where the GPU has
  no memory of its own (Apple Silicon, and NVIDIA's integrated GPUs such as
  DGX Spark and Jetson) there is one pool and one bar: what the GPU holds
  is the first part of RAM's wired memory, split into the model and the KV
  cache and everything else where the runtime gives the model's size. Under
  it are how near the GPU is to its limit, what is left (free memory and
  cache, or the room under the GPU limit where that is less), each part's
  size, the runtime's footprint and the largest other app, and the same
  pool over time in dimmed colours. Where cards have their own memory,
  VRAM and RAM each get a meter and a chart. The trace of what was left and
  the sentence repeating the GPU meter are gone.
- **Each prompt shows the speed it generated at.** Under every bar of the
  prompt-load chart, below its size: `24.5/s`. The Overview's panel shows
  it without being expanded; the count of generated tokens moves one row
  down, on panels tall enough for both.
- **Processes show each process's footprint** on macOS, beside its RSS and
  in the title's total: a runtime's resident size leaves its GPU memory
  out (7.0 GiB of RSS for a process holding 23.4 GiB).
- **Nothing is cut mid-word at 80 columns.** The KV panel shortens its name
  and keeps its reading (it read `KV cache / model I/O %`), the paging
  footer and the empty-window message use a shorter wording that fits, and
  any other bottom-edge summary drops whole fields.
- **Settings holds the inference engine's API key.** It is typed and shown
  as dots, saved to a `config.json` readable by you only, and used at once.
  `MLXTOP_PROVIDER_API_KEY` still overrides it. The first time in a session
  that the engine asks for a key mlxtop does not have, or refuses the one in
  the file, mlxtop opens Settings on the key, ready to type; Esc carries on
  without it. The Overview names a missing or refused key (`No live rates:
  llama.cpp refused the API key · 4 for Settings`).
- **One figure per fact.** The header's `LLM` and the memory panel's `by
  app` both give the runtime's footprint (the header gave its resident
  size: 7.2 GiB beside 23.4 GiB). The Journal's first row, `--once` and the
  critical-pressure line give RAM in use and what is left, as the panel
  does. The KV bar's `RAM` and `SSD` shares add up to the title's hit rate
  as printed (92% and 2% under `KV hit 90%`). An expanded memory chart's
  title no longer gives a share "resident" over a panel that gives RAM by
  kind (`avg 98%` over `31.7 / 36.0 GiB`).
- **Zero and a trickle stand on one baseline.** A zero rate drew a dash
  through the middle of its row and a tiny rate a sliver at the bottom, so
  compression that came and went looked like a dashed line. Byte-rate axes
  top out at round figures: `1.5 MiB/s`, not `1.4 MiB/s`.
- **Idle is said once.** The empty generation and prefill panels read `No
  rate samples yet`, the GPU panel's edge says nothing under `0%`, and an
  empty panel carries no `tok/s`. The SSD cache row keeps words when it is
  short of room (`1.5k loaded · 1.3k saved`), not `↑1.5k ↓1.3k ✕327`.
- **A short compression or paging panel keeps a trickle small.** At two
  rows tall the panel scaled to its own peak, so 16 KiB/s of compression
  drew full bars; it now scales against the warning rate, as the taller
  chart does.
- Smaller fixes: `CPU 0.0%`, not `-0.0%`; `1 request waiting`; the paging
  panel says `memory is short` only from the warning rate; the
  discrete-GPU layout drops `% resident` and `No paging traffic`.

### Delivery

- Each release is installed by a machine with both install scripts and
  updated from the previous one, on macOS, Linux and Windows. Jobs have
  timeouts, the toolchain action is pinned, a final release with no
  changelog section fails, and a CI job checks Rust 1.88.

## 3.3.0 — 2026-11-11

### Diagnosis

- **Slowdowns are found by anomaly detection.** One rule for every signal: a
  sample is unusual when it is further from the signal's usual value than the
  signal ordinarily strays. Generation is slow when it is unusually low for
  three samples in a row. This replaces the "10% below baseline" rule and the
  scoring of a dozen conditions. Replayed over one server's log (speculative
  decoding, speed swinging 20–120 tok/s), the old rules put 48% of samples inside a
  slowdown; this one puts 5% inside one.
- **Speed is judged against similar work.** A sample is compared with
  earlier samples with as many requests writing at once and a context within
  a factor of two. On one oMLX server's week of 4,725 requests, speed fell
  from 83 to 54 tok/s as context grew from under 1k to 64k–128k, and each
  answer ran at 73, 55, 43 and 31 tok/s with one to four writing at once.
  Judged against similar requests, 3.5% were slow instead of 10.3%. Work not
  seen before is learned for eight samples, never judged against different
  work.
- **A slow prefill is found like a slow answer.** While no answer is being
  written, the speed prompts are read at is judged by the same rule,
  against earlier prefills of similar prompts, with usual values of its own:
  `PREFILL ↓61% (180.0→70.0 tok/s) · paging …`. Its samples are marked on
  the prefill chart, the panel behind it is tagged `slowed PREFILL`, and
  the headline reads `Prefill slowed`. Beside an answer being written, a
  prefill stays a reason, not a subject. On one server's log (2,607 prefill
  samples in 235 prefills) the rule found no slowdown.
- **Advice names the change and the reading behind it**: `Wired memory is
  31.0 GiB of the 32.0 GiB GPU limit: raise it (sudo sysctl
  iogpu.wired_limit_mb=…) or shorten the context`, `The model no longer
  fits beside everything else (2.0 GiB of RAM left)`, `macOS is limiting
  speed for heat at 92 W`. With nothing on the machine to explain a
  slowdown, the advice says so and points at the text, the draft model or
  the runtime.
- **Speculative decoding's draft acceptance is measured.** With Splash, the
  share of draft tokens accepted since the last poll is read, shown on the
  generation chart's edge (`draft 72%`), and named as a slowdown's reason
  when it falls: the machine is then not the limit. oMLX keeps it private.
- **A request that starts or ends between two polls is not judged.** Its
  tokens are divided over an interval it wrote for only part of, so its
  speed reads low: a 73-token reply at 130 tok/s read 76 tok/s and was
  marked unusual with nothing else unusual beside it. Only samples with the
  same requests writing at both ends of the interval are judged or learned.
- **The reason is what else is unusual at the same time**, said beside its
  usual value: `paging 96.0 MiB/s (usual 2.0 MiB/s)`. Reasons are paging,
  compression, memory pressure, thermal limiting, disk and SSD-cache work, a
  prompt prefilling beside the answer, the queue, the runtime's CPU and a GPU
  left idle. Request count and prompt size are never the reason: the usual
  speed already allows for them. With nothing else unusual the finding says
  so and suggests the runtime's log.
- **Stalls are seen and named.** oMLX reports a request's speed as its
  average since it began, which barely moves when generation stops. mlxtop
  now measures tokens produced between polls, so a stall drops to 0 on the
  chart. After 1.5 s without a token the headline reads `Generation
  stalled`, with what the host was doing: `no new token for 2s · GPU idle ·
  disk read 850 MiB/s · 38 SSD cache blocks loaded · SSD cache full`.
- **Disk-cache stalls are named.** mlxtop reads the runtime's own storage
  traffic and oMLX's SSD-cache counters (blocks loaded, saved, evicted, and
  how full the cache is), and points the next step at the cache disk.
- **A stall blames only what ran differently while the model was fast.**
  On one server two requests wrote 38 MiB/s to disk at 60–85 tok/s, then
  stopped for seven seconds with the GPU idle and the writes unchanged. The
  stall was blamed on the disk and its samples coloured on the cache chart.
  A disk, paging, compression or memory-pressure reading now explains a
  stall only if it was not reached twice in recent samples at the usual
  speed; otherwise it is listed as `as when it ran fast: disk write 37.1
  MiB/s`, nothing but generation is coloured, and the advice points inside
  the runtime.
- **A slowdown is remembered until it ends**, keeps the speed it fell from,
  and keeps its first reason for as long as that reason holds.
- The diagnostic log records `generating=` and `context=` for each sample,
  so a session can be replayed against its work.

### Dashboards

- **Impact is yellow; warnings are orange.** The anomaly colour was
  magenta. It is now a clear yellow, and the warning grade (pressure
  `watch`, warning lines, queued requests, a nearly full GPU) moves from amber
  to orange so yellow still means impact and nothing else.
- **Memory's history has an axis like every other chart's.** It topped out
  at its own peak, so steady headroom filled the plot to the top and read as
  horizontal stripes. It now rounds up past the peak, as the rate charts do.
- **The generation chart draws its usual speed only while slow**: one solid
  yellow line, its value on the axis, so the gap under it is the drop. A
  healthy chart keeps the plain midline every chart has. The bottom edge,
  Diagnostics and `--once` say what the usual speed is for: `usual 30.0 for
  2 requests · 131.2k context`.
- **Yellow means impact, and nothing else.** During a slowdown or stall its
  samples are yellow on the generation chart, and what was unusual beside
  it is yellow on that signal's own chart or in the header, so the cause
  reads off the charts. A reading that is unusual while the model keeps its
  speed changes no colour: Diagnostics lists it. A host reading that stays
  unusual for 30 seconds at the usual speed becomes its usual value.
- **The KV cache panel shows weights streamed from disk.** For engines that load MoE
  experts from disk, such as Splash and Strata, what the runtime reads while
  it decodes, with no prompt prefilling and no prompt-cache block loaded,
  counts as weights. Those samples are blue on the chart, a `weights` bar
  gives the share of decoding that read from disk, with the decode speed
  then and from memory (`25% of decode from disk · 18 vs 42 tok/s`), and the
  bottom edge reads `streaming weights from disk`. The cache panel is
  now titled `KV cache / model I/O`.
- **KV cache leads with its hit rate**: `KV hit 91% · ≈1h 25m
  saved`, the share of the session's prompt tokens served from cache and
  the prefill time that saved at the measured prefill speed. Where the cache
  tier counts its own hits (oMLX with Splash), one bar splits them: green
  from memory, cyan loaded back from the SSD, dim computed (`RAM 91% · SSD
  <1%`). A second bar gives the last prompt's hit rate. The disk traffic is
  always charted, and the bottom edge says what the SSD tier is doing:
  loading, saving or evicting prefixes, or idle.
- **The SSD row says what the SSD cache did, not how full it is.** An
  external KV cache is meant to fill, so the fill bar is gone: `SSD 120.0 GiB
  · 1.5k blocks loaded · 1.3k saved · 327 evicted` this session. A full,
  evicting cache is no longer shown as a warning.
- **The paging panel says what paging means**: `no paging`, `reading files
  · memory not tight`, `reading files back: memory is tight` or `swapping:
  memory is short`, where it repeated the title's rate as `page-in … ·
  page-out …`.
- **The memory panel's GPU meter reads what the header reads**: Metal's
  count of GPU memory in use against the GPU limit, where the OS gives it,
  else wired memory. They disagreed (18.0 and 3.2 GiB on one screen).
- With no runtime found, the header says `No LLM runtime detected` once,
  not `not detected · not detected`.
- **The enlarged memory view gives each kind's size** (wired, app,
  compressed, cache, free) under its meters.
- **KV cache and compression swap places.** The cache sits in the host row
  between memory and paging; compression stacks above the queue. On Linux,
  with no compressor counters, the queue takes that column.
- **Memory shows headroom.** A GPU meter reads wired memory against the GPU
  limit and what is left (`25.6 / 32.0 GiB`, `6.4 GiB left`); a RAM meter
  reads memory in use with the file cache as its last segment and what is
  left, free plus cache (`31.7 / 36.0 GiB`, `4.3 GiB left`); a trace shows
  what was left over time in each sample's pressure colour. `98% resident`
  is gone: it read as an alarm on a Mac whose cache was full and whose
  pressure was normal. The stacked composition history and its two-row
  legend made way for the meters.
- **The header reads GPU memory against the GPU limit** the memory legend
  marks (`iogpu.wired_limit_mb`, or the runtime's recommended working set),
  not the driver's current allocation, which grows with use and read
  near full: `GPU mem 23.8 GiB / 32.0 GiB` where it said `/ 24.6 GiB`.
- **Thermal state is always in the header**, with the power the machine
  draws: `thermal ok · 61 W`. It was shown only when macOS reported a
  warning. Power comes from macOS's power telemetry and needs no sudo.
- **Swap that macOS has not created yet reads `swap 0 B used`**, not `swap
  off`: macOS adds swap files only when it needs them.
- **A short compression panel draws its traffic**, not `Light compression ·
  below warning`, and drops the rate split that repeated its title.
- **Charts are no longer shaded during a slowdown.** The panel behind it says
  what it did instead: `▲ slowed GEN ↓50%` or `▲ stalled GEN`.
- **Generation and prefill bars are green.** They were graded yellow and red
  against a rolling baseline, which flickered with every swing in speed.
- **Queue shows what each request is doing**: `◐ PREFILL` with a progress
  bar, `● GEN` with tokens out and tok/s, `○ QUEUED` with its prompt size.
- **Prefill progress counts new tokens** and never reads 100% before it
  finishes. oMLX starts a prefill with the cached prefix already counted, so
  a 72k cached prompt read 96% before any work.
- **Rate headlines match their charts:** `LAST 71.7 tok/s · 1s old` between
  prefills, and `total of 2 requests` when generation is a sum.
- **Each fact once.** The status badge, queue, prefill, prompt load and
  compression panels no longer repeat what another panel says.

### Journal

- **Rows say what, why and what next:** `STALL`, `SLOWDOWN`, `RESUMED`, and
  `RECOVERED` or `SETTLED` when a slowdown ends. A slowdown that repeats the
  last one's reason within a minute is not journaled again.
- **One row as a request starts, one as it ends:** `PROMPT` with its size
  and cached share, `DONE` with the tokens produced. GPU busy and idle flips
  are no longer journaled.

### Runtimes

- **oMLX is found at its own default port, 8000**, and from its own
  settings: `OMLX_PORT`, then `server.port` in `~/.omlx/settings.json` (or
  `OMLX_BASE_PATH`). A `~/.config/omlx-coding/server.env` still comes first.
- **Strata's metrics are read again.** mlxtop polled `/metrics/prometheus`,
  which holds llama-server's names, so every Strata series was empty; it now
  reads `/metrics?format=prometheus`. A bare `strata serve` on 8095 is found
  as well as the launcher on 8080.
- **llama-server is looked for on 9931, its default since October 2026,**
  then on 8080, and the Jan desktop app on 1337, then `jan serve` on 6767.
  The port that answered is kept until a poll fails.
- **SGLang shows a cache hit rate**: cached prompt tokens over all prompt
  tokens. The counter names mlxtop read do not exist in SGLang. Its rates
  move only when a request finishes, so they are now averages, not live.
- **TensorFold shows model memory on a Mac**, from the process footprint;
  device memory is reported on CUDA only.
- **vLLM 0.9.1 and earlier show a cache hit rate**, from the older
  `gpu_prefix_cache_*` names.
- **llama.cpp usage records keep their speed and cache:** a record carrying
  llama-server's own timings is read for `predicted_per_second` and
  `cache_n`.
- **LM Studio's `decision` models are not counted as chat models**, and a
  model listed without loaded instances no longer empties the model list.

### Session summary

- **`u` opens what the session amounted to**, and mlxtop prints it on exit:
  time watched and spent writing and reading prompts; speed lost to each
  cause, largest first (the share of each interval spent below the usual
  speed, a stall's whole interval); where the requests' time went (queue,
  prompt, answer) with the median and slowest time to first token and the
  three slowest answers; the KV cache hit rate with the prefill time saved
  while watched; and joules per token written, from the machine's power.
- **A finished request says where its time went** on its Journal row:
  `DONE 4c6a… · 700 out · queued 0.4s → prompt 18s → answer 12s`.

### Quality

- **A QA judge checks every screen.** The test suite renders mlxtop in
  each state that matters (idle, healthy, prefilling, Linux, a slowdown, a
  stall, the session summary, Diagnostics) at five terminal sizes, from
  80×24 to 200×60, and fails on the anomaly colour with nothing slowed, a
  slowdown no chart shows, a noise phrase coming back, a broken value, a
  missing panel, a broken border or a key bar that lost `q quit`.
  `scripts/qa_judge.py` has a model review the same screens against the UX
  rules on any OpenAI-compatible local server, and fails on a blocker; the
  release steps run both.

### Recording and replay

- **`--record FILE` writes every sample to a file**, one JSON line each,
  and **`mlxtop replay FILE`** reads it back through the detection rules
  and Journal: how many generation and prefill samples there were, how many
  fell inside a slowdown or stall, and each finding with its time. A rule
  can be checked against a real incident, and a recording can go with a
  bug report. `scripts/rc.py run HOST --record FILE` records a staged RC.
- The diagnostic log records, for each sample, which requests were
  writing, the runtime's disk reads, writes and weight reads, and SSD
  blocks loaded and saved. `generating=` reads 0 when nothing is.

### Changed

- **Lighter sampling.** One `vm_stat` per poll serves both the memory
  reading and paging rates (it ran twice), and thermal state and power,
  which change over seconds, are read every five seconds instead of every
  poll: three fewer processes per second on macOS.

- `--once` prints `SLOWDOWN`, `UNUSUAL` and `USUAL SPEED` where it printed
  `CORRELATION` and `EVIDENCE`.
- **Prefill time saved counts only what mlxtop watched.** The KV cache
  title's `≈… saved` covers prompt tokens served from cache since mlxtop
  started, not the runtime's lifetime total (which read `≈121h saved` on
  one server). The lifetime hit rate stays.

## 3.2.1 — 2026-11-03

### Dashboards

- **The prefill progress bar is back in prompt load.** A bug fix brings
  Samuel Reed's prefill progress bar and its time-left readout (#37) back.

## 3.2.0 — 2026-11-02

### Journal

- **GPU rows mark real load changes.** GPU load wobbling around a line during
  processing, such as 84% → 79% → 81% or 99% → 94%, no longer writes a row
  each sample. The busy band turns on at `gpu_warn_load` and holds until load
  drops below `gpu_warn_exit`, and saturation clears 10 points below
  `gpu_critical_load`. A `GPU BUSY` assessment row now files under the GPU
  filter and replaces the duplicate "busy burst started" row.
- **"GPU busy" in Settings now sets GPU BUSY.** The assessment used a fixed
  80%; it now reads `gpu_warn_load` (default 75%), so the Settings value and
  the state agree.
- **Telemetry online is recorded once.** An idle server whose rate comes and
  goes between polls no longer logs "live API telemetry online" every few
  seconds. It logs again for a new provider or source, or after the server
  went away and came back.
- **Choose what the Journal records.** `journal.prompts`, `journal.llm`,
  `journal.queue`, `journal.memory`, `journal.paging`, `journal.gpu` and
  `journal.thermal` turn each kind of row off, from `config.json` or the new
  Journal section in Settings. System rows, assessment findings such as
  HEAVY PAGING or GPU THROTTLED, and a move to critical memory pressure are
  always recorded.

### Dashboards

- **Strata servers are supported.** Detects the `strata` process or accepts
  `MLXTOP_PROVIDER=strata`, using port 8080 by default. Strata serves vLLM's
  gauge names on `/metrics/prometheus` beside its own `strata:` live-rate
  gauges, so mlxtop shows live decode and prefill speeds, active and waiting
  queues, KV occupancy, prefix-cache reuse, mean first-token time and engine
  GPU memory. Model names come from the metric labels and `/v1/models`;
  individual request history uses the client usage recorder.

- **TensorFold is now supported.** Detects the `tensorfold` or
  `tensorfold-native` process or accepts
  `MLXTOP_PROVIDER=tensorfold`, using port 8080 by default. Reads model names,
  active and queued requests, prefix-cache reuse, KV occupancy and device memory
  through the existing authenticated provider connection. Throughput is sampled
  from completed-request counters and excluded from live throughput charts and
  slowdown alarms; individual request history uses the client usage recorder.

- **Sushi servers report their own generation and prefill rates.** The
  `mlx-serve` adapter now reads the `sushi:` gauge names when a server
  publishes them instead of `mlx_serve:` (`sushi serve` does), beside the
  shared vLLM-shaped queues. Decode, prefill, per-request speeds and prefill
  progress work unchanged; `MLXTOP_PROVIDER=mlx-serve` stays the selection,
  and a running `sushi` process is detected as mlx-serve.
- **Every Overview panel scales with the terminal, in balance.** The
  throughput row held seven rows on any terminal tall enough for the full
  layout, and the request row held six until the first request arrived, so
  on a small window — a laptop beside a server, an SSH session from another
  machine — idle panels kept their space while the memory, compression and
  paging charts absorbed the whole change and grew to half the screen. All
  three rows now follow the same floor-share-ceiling shape the Journal
  already had, so the host charts keep near two fifths of the height at
  every size instead of dwarfing the rest, and each window resizes with the
  screen dimensions between compact and tall.
- **The prefill rate stays after the prefill finishes.** A finished
  request's prefill speed was held for three seconds and then replaced by a
  live zero, so a request that decoded for longer than that showed
  `PREFILL 0.0` for the rest of its run. The last measured speed now stays,
  labeled `LAST PREFILL`, until a newer prefill replaces it. A fresh
  dashboard seeds its first reading from the server's cumulative finished
  prefill counters instead of showing nothing. The chart does not redraw
  that held reading on every poll, and it is never labeled `LIVE`.
- **The cache panel keeps a reading through a long decode.** Prefix-cache
  counters only move when a request completes, so the interval rate went
  blank while a request decoded. When no completed request supplied an
  interval rate, mlxtop now uses the prefix reuse of the requests still
  running.

## 3.1.2 — 2026-10-22

Running requests now show their own generation speeds, llama.cpp reports a live
generation rate, and Linux detects AMD GPUs without extra tools.

### Dashboards

- **Each running request shows its own speed.** While the runtime reports a
  decode speed per request, the Overview queue lists its running requests in
  its own rows, each with the tokens it has generated and its speed, such as
  `8f31a2 1.7k · 41.0 tok/s`, so a client's own tokens/s can be checked
  against it while the generation panel reports the whole server. oMLX
  reports these for every generating request; mlx-serve now does too, from
  each session's `generated_tokens`, read through the same stepping window as
  the server's decode speed; Splash has one while a request runs alone. A
  request without one shows `—` and keeps its row. The panel keeps its size,
  and the history returns when nothing is running.
- **Prompt load shows the tokens each request generated.** On a panel tall
  enough to keep four rows of bars, a row under the size labels shows each
  request's generated tokens. Whether the row is there depends on the panel's
  height alone, so the bars never shrink partway through a session.
- **llama.cpp reports a live generation rate.** Active decoding slots supply
  the current output rate, while slots still prefilling do not count toward it.
  The adapter accepts both object- and list-shaped `/slots` responses.
- **Linux reads AMD GPU counters from amdgpu sysfs.** Overview shows utilization,
  VRAM and temperature without a ROCm install. A runtime-suspended card stays
  listed without polling counters that could wake it on older kernels.
- **mlx-serve session rates reset after a server restart.** Reused request IDs
  cannot inherit a previous process's per-request speed.

## 3.1.1 — 2026-10-20

A Settings tab edits the config in place, `Esc` asks before quitting, one
switch turns off alarms, a double-click enlarges a chart, and mlx-serve shows
prefill progress with a steadier decode rate.

### Dashboards

- **mlx-serve prefill shows how far it has got.** While a prefill runs, the
  prefill panel's footer reads `41.0k / 61.5k · 67%` from the server's
  `prefill_tokens_live` and `prefill_tokens_expected` gauges, and `--once`
  carries the same figures beside the prefill rate.
- **mlx-serve decode speed no longer stutters.** The server refreshes
  `generation_tokens_live` once every two seconds, so a one-second delta read 0
  or twice the true speed on alternating samples. mlxtop keeps the points where
  the gauge advanced and divides across a six-second span, holds the last real
  speed for four seconds after the gauge stops moving, and reads a live zero
  once nothing has been generated for that long.

### Controls

- **A Settings tab.** Press `4` to see every config option with its value and
  default, and edit it in place. A change is checked, applied without a
  restart and saved to `~/.config/mlxtop/config.json`; `x` resets an option to
  its default. Unknown keys are kept, and a file that doesn't parse is never
  overwritten.
- **Double-click enlarges a chart.** A double-click on an Overview chart
  enlarges it, and another restores it, like `Enter` and right-click.
- **`Esc` no longer quits straight away.** It still closes help, diagnostics,
  a filter or an enlarged chart; with nothing open it asks before quitting,
  because quitting discards the session's charts and Journal. `q` still quits
  at once.
- **`"alarms": false` turns off critical alarms.** One config switch silences
  the terminal bell and the banner; charts, the assessment and the Journal
  still show the condition.

## 3.1.0 — 2026-10-19

A redesigned Overview: every panel draws its data in the form that suits it,
text that said nothing new is gone, and icons, meters and motion carry state
instead. mlxtop also updates itself, follows oMLX serving through Splash, and
catches heavy paging on a Mac without swap.

### Dashboards

- **Memory history shows what RAM holds.** The memory chart was a line near
  92% almost all the time, because file cache fills RAM. Each column now
  stacks the sample's wired, app, compressed and cache memory at eighth-cell
  precision, with free memory empty at the top. A model load reads as wired
  memory jumping while cache is squeezed out. A ribbon along the bottom keeps
  each sample's pressure colour. Linux stacks app and cache, Windows memory in
  use; without composition counters the chart stays an area.
- **Chart forms by data.** Levels (GPU busy, memory without composition) are
  areas: a graded line over one neutral fill. Bursty per-second rates
  (generation, prefill, compression, paging) and the cache interval are bars
  from zero, one per sample as measured; a measured zero is a coloured
  baseline tick, unlike a missing sample. The queue's compact view marks
  requests (`● ● ○`), first-token bars have eighth-block tops, and the process
  table's MEM% has a meter. Full cells are drawn as background fills, so bars
  no longer stripe between rows.
- **Paging and compression against their warning rates.** Their axes never
  shrink below the warning rate, drawn as a dotted yellow line, so a trickle is
  a short bar instead of a panel-high slab. The swap row reads `swap off` when
  there is none, and the compressor row is its share of RAM.
- **Prefill progress.** A request still prefilling shows
  `PREFILL ▕████░░░▏ 52% · 34,078 / 65,536 · 4m 12s left` in prompt load, the
  time left from the live prefill rate, and the status badge reads
  `PREFILLING 52%`. It comes from oMLX's prefilling rows and Splash's
  `prompt_processed`.
- **Queued prompts are not live.** Requests waiting in oMLX's queue draw as
  hatched bars and read `QUEUED`, so a benchmark batch no longer shows six
  identical live bars while one runs.
- Rate panels too short for axes, and the row under compact gauges, draw a
  sparkline instead of "Enter: history".

### Less text, more signal

- The top bar has a heartbeat spinner that turns with every sample, the
  refresh interval, and the one window all Overview charts share, instead of
  `window` in seven chart titles.
- The runtime card replaces SYSINFO: model and engine, a status badge that
  spins while work is under way, the source's age only once it is 3 s old,
  a GPU memory meter graded at 90% and 97%, and thermal state only when it is
  not normal.
- The assessment leads with ✓, ▲ or ✖; evidence appears only when something
  is wrong, and a second line only for an action (→) or a missing reading
  worth knowing about.
- Prompt load without requests is one line, and the host charts get the rows.
  A live request drops its age and clock; the comparison reads
  `Δ +12,768 (+63.8%) vs previous` and appears only when there is one.
- Chart footers name their numbers (`tok/s`, `compressing / decompressing`,
  `page-in / page-out`, cache `since start / prefix`); "auto", "Includes file
  cache" and "older → now" are gone.
- Tab 2 is **Processes**, since it lists any runtime. Its totals sit in the
  table title. The Journal's header is one line.
- Up and Down in Overview move to the adjacent row by edge distance, so a
  short panel is no longer skipped for a taller one.

### Runtimes and host

- **oMLX through Splash.** oMLX 0.7.1 can serve a model through a Splash
  engine. mlxtop keeps oMLX as the provider even when the engine sorts first
  in the process list, names the engine (`oMLX · Splash`), and drops oMLX's
  own MLX memory readings, which no longer hold the model. oMLX's admin
  benchmark talks to Splash directly, so a busy GPU with nothing tracked reads
  **untracked** with "GPU busy outside oMLX's request tracking", not idle.
- **Splash on its own** feeds the standard dashboards: a request decoding
  alone gets its own output speed, finished requests become completed records
  for prompt load and the Journal, and the details line leads with problems
  (failures, Metal health, requests waiting for memory, thermal, pressure).
- **System paging on macOS.** The paging panel counted only swap traffic, so
  a Mac without swap always read `0 B/s` while it paged model weights from
  disk. It now counts file page-ins and page-outs too. File paging counts
  against the system only while memory is tight (warning pressure, or 10% free
  or less); page-ins at twice the critical rate are **Heavy paging**. A model
  loading on a roomy machine shows in green as "Disk reads · memory not
  tight".

### Install and update

- Add `mlxtop update`, which replaces the running binary with the latest
  release, and `mlxtop update --rc`, which also considers release candidates.
  It downloads the archive for this platform from GitHub, checks it against the
  release's `SHA256SUMS` and the binary's reported version, and renames it into
  place, so a failed update leaves the old binary. Homebrew installs are pointed
  to `brew upgrade mlxtop`; a root-owned install (the macOS package) needs sudo.
- Release candidates tagged `vX.Y.Z-rc.N` are built on GitHub's runners and
  published as prereleases, which installers and plain `mlxtop update` skip.
- The macOS installer mounts the disk image with `diskutil image` where it
  exists, so macOS 27 no longer prints `hdiutil` deprecation warnings.

## 3.0.0 — 2026-10-17

mlxtop now covers local LLMs beyond Apple Silicon: NVIDIA GPUs and Windows,
plus the mlx-serve and Splash runtimes.

- Windows (x86_64) support: memory, commit charge, processes and runtime
  detection through the Windows APIs, NVIDIA GPUs through `nvidia-smi`, logs in
  `%LOCALAPPDATA%\mlxtop`, a PowerShell installer (`scripts/install.ps1`) and a
  release zip. Windows exposes no paging counters through those APIs, so paging
  rates show as unavailable rather than zero.
- NVIDIA findings: the assessment names a model partly or fully on CPU
  (Ollama placement), a card with full VRAM (97%, held until below 94%), and
  thermal, power-brake or hardware clock slowdowns on a busy card. The GPU
  panel's STATE column shows the clock-limit reason, and full VRAM turns the
  card's memory reading yellow.
- Add Splash (`MLXTOP_PROVIDER=splash`, default port 8000), detected by its
  Metal engine process. It polls `/status` for the model, each running request's
  prompt and output counts with prefill progress, waiting requests, a generation
  rate from the engine's decode counter, the prefill speed of its prefill
  commands, prefix-cache reuse, Metal memory against its limit, DFlash draft
  acceptance, server TTFT p50, and released weights, thermal state and memory
  pressure. An API key goes in `MLXTOP_PROVIDER_API_KEY`.
- Add mlx-serve (`MLXTOP_PROVIDER=mlx-serve`, default port 11234) with process
  detection. It polls `/metrics` for queues, a live generation rate that counts
  tokens of requests still running, a prefill rate that follows the prompt being
  processed now, interval and cumulative cache reuse, and MLX active memory. It reads
  `/metrics.json` for the model and the running requests' prompt, cached and
  output counts; sessions that only hold a prefix cache are not listed. The
  server needs `--metrics`, and an API key goes in `MLXTOP_PROVIDER_API_KEY`.

## 2.1.1 — 2026-10-09

Stable release of the 2.1 candidates below (2.1.0-rc.1 through rc.5).

- Overview leads with host-critical resources: memory (pressure, RAM
  composition and the GPU wired limit), a new macOS compression chart and
  paging, then prompt load, then a compact throughput row, on one aligned
  three-column grid. Tall terminals give extra height to the host resources.
- The assessment leads with a verdict (`Healthy · no bottleneck`), uses
  sentence case, and a critical alarm replaces it without hiding SYSINFO.
- Every chart is graded green/yellow/red by its configured thresholds, and
  generation and prefill by their rolling baseline. Chart, assessment and
  Journal colors agree.
- Prompt times use the local zone, each reading appears once, cache readings
  are labeled `CACHED`, `interval` and `SERVER TOTAL`, and narrow terminals
  keep full view names and units.
- `d` Diagnostics and `mlxtop doctor` explain the assessment, connection and
  runtime setup.

## 2.1.0-rc.5 — 2026-10-08

- Grade every chart by its thresholds. GPU is red again from
  `gpu_critical_load`; paging is red from `swap_critical_rate`, and the
  "Paging active" finding turns red at the same rate. The memory trace keeps
  the pressure severity captured with each sample. Cache reuse is green from
  50%, yellow from 20% and red below, for the cache chart and the prompt's
  CACHED share.
- Grade throughput against a rolling baseline: generation and prefill turn
  yellow 10% (and 2 tok/s) below the median of recent live samples and red at
  30%; the assessment reports a 30% generation drop in red too.

## 2.1.0-rc.4 — 2026-10-08

- Lay Overview on one grid of three equal columns so panel edges align across
  rows. Prompt load spans two columns with Cache above Queue in the third;
  generation, prefill and GPU take one column each.
- Give tall terminals' extra height to memory, compression and paging. Prompt
  load stops at fourteen rows, throughput at ten and Journal at ten, instead of
  one prompt bar or a long Journal filling the screen.

## 2.1.0-rc.3 — 2026-10-08

- Reorder Overview around host-critical resources: memory, compression and
  paging lead with the remaining height; prompt load follows; generation,
  prefill and GPU become a compact fixed row (seven rows, four on short
  terminals).
- Add a macOS compression chart: compress + decompress traffic, stored versus
  compressor bytes with the ratio, a COMP/DECOMP split and compressor occupancy
  as a share of RAM. Decompression of model or KV pages is a leading slowdown
  signal that paging alone misses. Linux keeps memory and paging at half width.
- Show RAM composition (wired, app, compressed, cache, free) under the memory
  reading, marking the GPU wired limit from `iogpu.wired_limit_mb` or the
  runtime's Metal working set; the marker turns red when wired memory exceeds
  it.
- Make chart colors agree with the assessment at every threshold. Paging turns
  red only with a critical paging finding (thrashing, heavy paging, page-in
  recovery), not at 16 MiB/s of one-way traffic; compression keeps the
  finding's 64/32 MiB/s enter/exit hysteresis; Journal logs paging below the
  warning rate as green `light` paging; the compact paging label uses `Watch
  paging` from 1 MiB/s and `Paging active` from 4 MiB/s; the GPU wired-limit
  marker is yellow with a legend reason instead of an unexplained red.

## 2.1.0-rc.2 — 2026-10-07

- Lead the Overview assessment with a verdict: `Healthy · no bottleneck` in
  green when nothing is actionable and pressure is normal. GPU load is evidence,
  never the headline; findings use sentence case, and an idle runtime reads
  `Idle · waiting for the next request.`
- Show memory PRESSURE in the memory chart's reading slot, with bytes and
  resident percentage beneath it. Short memory panels use a capacity bar with
  exact bytes instead of a flat trace on a 0–100% axis.
- Cap throughput charts at fourteen rows and give taller terminals' extra rows
  to prompt load and Journal.
- Show prompt-load timestamps in the local zone used by Journal (UTC, labeled,
  only when the offset is unavailable).
- Show each reading once: SYSINFO keeps runtime prompt counters only when they
  differ from the prompt-load request, and prompt load omits a live speed equal
  to the generation headline. Label cache readings `CACHED` (request),
  `interval` and `SERVER TOTAL`.
- Never color GPU utilization red; `saturated` labels the yellow band, and the
  GPU scale reads `within target`, `busy`, `saturated`. Keep the queue's waiting
  series muted while nothing waits, and use cyan for the paging chart title.
- In Overview, show a critical alarm in place of the assessment rows so
  SYSINFO stays visible.
- Keep full view names from 80 columns, keep units on narrow rate charts, and
  replace `int`/`decode` abbreviations. Use one empty-state vocabulary, spaced
  paging units, whole-token medians, `3 full journal`, a swatch legend for
  Queue, threshold-based compact paging wording, unsplit partial prompt-bar
  cells, left-aligned Journal states and a separate `r` help entry.

## 2.1.0-rc.1 — 2026-10-04

- Add a compact Overview assessment and the read-only `d` Diagnostics panel,
  including evidence, provider capabilities, polling ages and setup guidance.
- Add `mlxtop doctor` for the same diagnostic report without a TTY, with explicit
  configuration and primary-connection failure exit statuses.
- Distinguish transport, authentication, malformed-response and optional-endpoint
  failures without exposing credentials or raw responses. Label local host
  findings when monitoring a remote runtime.
- Split the executable into domain, collection, provider, analysis, application,
  rendering and reporting modules; separate history storage from chart widgets.

## 2.0.0 — 2026-10-02

- Expand native monitoring to eleven local LLM runtimes. Add Ollama loaded
  models, resident VRAM and context capacity, and LM Studio loaded instances
  with native v1, v0 and OpenAI-compatible API fallback.
- Add vLLM and SGLang process detection and Prometheus polling: active/waiting
  requests, sampled server token rates, cache statistics, KV occupancy and
  cumulative mean first-token timing. Preserve gaps across resets, changed
  series and outages; never infer per-request history from aggregate counters.
- Add explicit Jan/GPT4All detection and model-catalogue polling, plus native
  catalogue polling for MLX-LM and LocalAI. Keep unavailable performance data
  unknown. Monitor one selected endpoint per session.
- Support configured HTTP/HTTPS provider URLs and bearer tokens with verified
  certificates, bounded reads and timeouts, and no redirects or environment
  proxies. Preserve the remote-authentication opt-in and exclude remote API
  rates from local hardware slowdown correlation.
- Preserve Ollama and LM Studio completion speeds, cached tokens and explicit
  first-token timings in the counters-only usage recorder. Extend usage reports
  to all eleven runtimes. Show native API details in Top and text reports.
- Synchronize Overview time-series windows and zoom across panel widths without
  dropping samples. Keep independent zoom for request bars and label rolling
  durations explicitly, for example `window 34s`.
- Remove the process-memory chart and give throughput and prompt bars more
  vertical space. Retain OS process readings in Top and the static report.
- Render resident RAM occupancy in cyan with a separate pressure-severity label.
  Keep cache interval history stable when data is missing; show cumulative reuse
  as text. Move server averages to expanded charts and label live rates.
- Draw overlapping queue connectors as continuous lines with proper junctions.
  Mark equality only for equal measured counts; distinguish crossings and
  unequal values rounded to the same row. Keep arrow navigation adjacent.
- Add a 90% production Rust line-coverage gate on macOS and Linux, with
  per-file reports and tests excluded from the denominator. Move tests into
  dedicated files and cover missing telemetry, provider failures, request
  speeds, navigation, rendering and journal events.

## 1.2.1-rc.8 — 2026-10-01

- Color RAM readings, gauges and history by the captured memory-pressure state.
  High resident usage including file cache no longer creates a false red warning
  while macOS reports normal pressure. Missing pressure remains unknown.
- Preserve historical pressure colors across percentage changes and chart
  connectors. Linux derives pressure from MemAvailable and PSI, honoring the
  configured memory bands; macOS uses its native pressure state.

## 1.2.1-rc.7 — 2026-10-01

- Show output count and request-specific tokens/second in prompt details and
  retained prompt history. Label active samples LIVE, completed averages AVG,
  and retained observations LAST, independently of server-wide throughput.
- Capture oMLX local/distributed decode rates and KoboldCpp completed rates.
  Accept explicit output speed in usage records and Ollama decode timing.
  Preserve the last measured speed and age when a later sample omits timing.
- Keep the prompt panel's existing size and bar labels; fit output speed into
  its metadata rows, with no separate chart or additional screen allocation.

## 1.2.1-rc.6 — 2026-10-01

- Correct RAM history to physical occupancy, including file cache, with resident
  bytes/total and an explicit resident label. macOS pressure accounting no
  longer masquerades as RAM usage. Keep OS pressure independently visible.
- Remove the artificial 1 B/s axis from measured idle paging windows; preserve
  the zero trace, missing-data gaps and any visible historical traffic.
- Add percent units to axes, identify OS process footprint, and distinguish
  last sampled rates, server averages and cumulative cache reuse.

## 1.2.1-rc.5 — 2026-10-01

- Describe GPU Journal events as saturated, eased or idle instead of critical
  faults. Use the measured utilization band for recovery colors and honor the
  configured saturation threshold. Missing samples never report idle recovery.

## 1.2.1-rc.4 — 2026-10-01

- Prioritize memory pressure, process footprint and paging in Overview's main
  row. Give them at least twice the height of supporting throughput charts.
- Cap the generation/prefill/GPU row at six rows and reduce prefill to 30% of
  its width. Preserve compact prompt history and the expanded recent Journal.
- Label system memory as load percentage and color the separate PRESSURE
  reading using OS pressure severity. Keep compact rate units readable.

## 1.2.1-rc.3 — 2026-10-01

- Rebalance Overview: generation and prefill sit side by side, prompt history
  stays within eight rows, and recent Journal gets up to ten readable event
  rows with message wrapping. Keep the Journal visible beside measured latency.
- Rebuild process memory with a prominent current value, PID attribution,
  byte-axis ticks, a fitted range, and peak/growth details that fit the panel.
- Move contextual keyboard controls to a bottom bar. Simplify chart headers,
  reserve detailed statistics for expanded views, and preserve complete Queue
  counts and paging labels at 80 columns.

## 1.2.1-rc.2 — 2026-10-01

- Anchor prompt history at the right edge with fixed request spacing, including
  a single observed request.
- Treat oMLX's initial prefill speed as unavailable until measured. Distinguish
  interval cache readings, last-sample age, window statistics and session averages.
- Make isolated chart samples visible, round traces to the nearest row and show
  exact Queue counts when a short panel cannot represent its numeric scale.
- Leave cache-history gaps across stale telemetry, counter resets, provider
  changes and inconsistent deltas instead of reporting false zero reuse.

## 1.2.1-rc.1 — 2026-09-30

- Size Overview by operational importance: large prompt history beside stacked
  generation/prefill, a substantial memory/paging row and smaller GPU/cache/queue
  panels. Keep empty and active geometry stable instead of collapsing prompt load.
- Replace the tall SYSINFO card with a dense full-width strip; preserve model,
  state, freshness, hardware and current work counters on short terminals.
- Give empty prompt history a deliberate waiting state. Preserve exact selected
  size, cache, age, UTC time and per-bar labels on narrow charts.
- Identify unallocated swap explicitly in the static report.
- Record importance-based sizing and stable geometry in the shared chart spec.

- Separate Cache and Queue into independent Overview panels. Consolidate cache
  statistics only with the Cache chart; preserve Queue's active/waiting counts,
  history, selection and zoom. Keep both counts visible on short terminals.
- Remove nested throughput/memory frames, cap SYSINFO width, and move hardware,
  thermal and GPU allocation details there. Preserve units on standalone charts.
- Add a horizontal swap-capacity bar alongside paging traffic. Use percent bars
  in compact panels, keep queue counts readable and label cache average fallbacks.
- Explain visible history gaps, label retained prompt models, fix directional
  chart selection, and support large queue axis values.
- Record the flat layout and metric rules in the shared chart specification.

- Show a compact prompt-size label beneath every visible prompt-load bar at
  every zoom level. Reserve space for readable token counts and keep the
  selected request's exact count and UTC timestamp in the headline.
- Replace throughput summary cards with generation and prefill charts; remove
  diagnosis cards and expand model/state with queue, request, process and
  telemetry details. Consolidate throughput, system/process memory, GPU,
  paging/I/O and cache/queue; give prompt history a full row.
- Fit numeric chart axes to visible data in their actual units, including
  paging bytes/s, token rates, prompt tokens, process bytes, queue counts and
  latency. Keep 0–100 only for percentages. Restore green/yellow/red GPU load
  bands and document the shared rules for all charts in `docs/CHART_SPEC.md`.
- Restore Tab/Shift-Tab as global view navigation; keep arrows for chart
  selection. Make MLX Top a process table with filtered totals, full commands
  and selected-process details; label provider-wide model/state separately.
- Build, transfer, download and run private RCs with `scripts/rc.py` over SSH,
  with checksum/platform verification and a separate RC installation.

## 1.2.0 — 2026-09-30

- Release the Linux multi-GPU dashboard, interactive chart controls, exact
  prompt-size readings and critical memory/paging alerts described below as
  stable. There are no functional changes from 1.2.0-rc.2.

## 1.2.0-rc.2 — 2026-09-30

- Advance the release candidate version and rebuild the distribution. There are
  no functional changes from the locally built 1.2.0-rc.1 candidate.

## 1.2.0-rc.1 — 2026-09-29

- Clarify that prompt load shows each request's exact input-token count,
  including cached tokens, and document the selected request's freshness.
- Select Overview charts with Tab, arrows or the mouse; zoom each history
  independently with +/− or the wheel, and enlarge/restore with Enter/Esc.
  Move sampling interval controls to { / }.
- Replace prompt-growth warning marks and advice with actual token counts,
  recent median and size range.
- Show measured slowdowns and concise evidence in Diagnostics; high GPU usage
  stays neutral and does not establish a compute bottleneck.
- Sound the terminal bell for critical memory pressure as well as severe paging,
  once per episode. Acknowledgment persists through unavailable samples.
- Report Linux temperatures without inferring throttling from a fixed threshold.
- On Linux, collect every NVIDIA GPU, with UUID-based identity, per-card utilization,
  VRAM and temperature. Keep unavailable readings distinct from zero.
- Add a responsive GPU device panel to Overview; use `[` / `]` to select
  cards and reveal additional rows on smaller terminals. GPU summaries and
  history use the explicitly labeled maximum utilization across cards.
- Include every NVIDIA device in `--once` reports and run Rust CI on Linux
  as well as macOS.

## 1.1.2 — 2026-09-29

- Publish static Linux binaries for x86_64 and aarch64; the terminal installer
  now supports Linux as well as macOS on Apple Silicon.
- Introduce release-candidate versions using `X.Y.Z-rc.N`, including support
  for RC version strings in macOS packages and disk-image names.
- Expand prompt history across the panel with one bar per request and a
  consolidated UTC timestamp readout for the selected observation.
- Keep llama-server live telemetry alongside client-reported prompt history;
  poll slots and metrics independently and sum output across all active slots.
- Read llama-server active/deferred queue gauges without treating average rates
  as live generation speed.
- Recognize runtime entrypoints consistently, including MLX-LM Python modules,
  KoboldCpp scripts, LocalAI, LM Studio's headless daemon and the Bionic app.
- Filter usage files by provider, deduplicate request IDs and accept
  Responses-style usage and LM Studio model instance identifiers.
- Add a tested counters-only Python client helper with concurrent append support.
- Distinguish KoboldCpp generation IDs after an observed uptime reset.
- Keep successive oMLX distributed requests separate in prompt history by using
  rank zero's request IDs instead of the shared `rank0` placeholder.
- Report oMLX queue counts, rates and output across every loaded model and
  concurrent request, rather than only the first active model and request.

## 1.1.1 — 2026-09-15

- Fix disconnected corners in process-memory and queue traces.
- Give active and waiting requests one labeled zero baseline. A white `═`
  marks overlapping trace cells; exact counts and overflow remain visible.
- Show explanatory messages instead of empty indicator plots when no samples
  exist.
- Shorten prompt insights in narrow panels and use fractional bar heights
  when request cache counts are unknown.
- Update the installer, downloads and documentation to v1.1.1.

## 1.1.0 — 2026-09-15

### Operator dashboard

- Integrate prompt load into the wide Overview grid beside generation and
  prefill, retaining a stacked layout for smaller terminals.
- Show request input counts, freshness, previous-request changes and recent
  comparisons. Display cached/uncached segments only when reported for that
  request, with bounded history and keyboard navigation.
- Add active/waiting queue history and OS process-footprint charts. Keep
  missing readings as gaps and identify the measured process by PID.
- Show macOS process footprint, lifetime peak and signed memory growth without
  modifying or restarting the serving runtime.
- Display first-token latency only when explicit client timing is supplied.
  Otherwise, retain the recent Journal preview in that space.
- Document consistent title casing, colors, layout and telemetry semantics.

### Providers and platforms

- Add request telemetry adapters for oMLX, llama.cpp and KoboldCpp, plus an
  optional counters-only usage file for client-reported responses, including
  MLX-LM, Ollama, LM Studio and LocalAI.
- Distinguish live observations from retained or reported results. Polling may
  miss requests that finish between samples; timing and cache data are never
  inferred from unrelated counters.
- Include Linux support using `/proc`, `/sys` and optional `nvidia-smi`.
  The published DMG remains for Apple Silicon macOS; Linux uses source builds.
- Add the macOS-only `libproc` dependency and its dependency license notices.

### Distribution

- Publish an Apple Silicon DMG with a native installer, documentation,
  dependency notices and SHA-256 checksum.
- Update the terminal installer and download links to v1.1.0.
- The binary targets macOS 11 or later and is tested on macOS 26.5.1. The
  installer is unsigned and the release is not Apple notarized.

## 1.0.0 — 2026-09-11

- Initial release with Overview, MLX Top, Journal, oMLX serving telemetry,
  macOS memory/paging/GPU inspection and the `--once` static report.
- Apple Silicon distribution with checksum verification and license notices.
