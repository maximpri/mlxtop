<div align="center">

# mlxtop

**See why your local LLM is slow.**

The `top` for local inference. It shows memory, paging and the GPU next to
the engine's own tokens per second, and one line says what is holding the
model back. It reads Ollama, LM Studio, llama.cpp, vLLM, MLX and more: 17
engines on macOS, Linux and Windows.

[![Release](https://img.shields.io/github/v/release/maximpri/mlxtop?color=blue)](https://github.com/maximpri/mlxtop/releases/latest)
[![CI](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml/badge.svg)](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey)

[![mlxtop shows a 22-second first-token wait, then expands Generation to show each request’s speed](assets/demo/mlxtop-demo.gif)](assets/demo/mlxtop-demo.mp4)

<sub>Five simulated agent sessions sent eight requests to Splash on an M4 Max. mlxtop 3.10.0 measured a median time to first token of 7 seconds and a longest wait of 48 seconds. [Watch the full demo (73 s)](assets/demo/mlxtop-demo.mp4)</sub>

</div>

```sh
brew install maximpri/tap/mlxtop && mlxtop
```

<div align="center">

[Install](#install) · [Quick start](#quick-start) · [Engines](#supported-inference-engines) · [Platforms](#platforms) · [Export](#export-and-integrations) · [Why mlxtop](#why-mlxtop) · [User guide](docs/USER_GUIDE.md) · [Changelog](CHANGELOG.md)

</div>

When a local model gets slow, the cause is usually the machine. The model
doesn't fit in memory, the OS is swapping, or the GPU is full or too hot.
mlxtop puts those readings on one screen with the engine's tokens per second.
It tells you which one moved when the speed dropped, and what to change.

It is a single binary. It needs no sudo and no account, and your prompts stay
on your machine.

## What you can find out

**Why the model is slow.** The top line says `✓ Healthy` or names the
problem, for example heavy paging or requests waiting for their first token.
With no engine connected, it says `Host monitoring only`. Press `b` to see
how long requests waited, which slowdowns cost the most work, and what to try.

**What changed just before a slowdown.** Press `i` to
[inspect history](docs/USER_GUIDE.md#inspect-history) while sampling continues.
Jump between warnings with `↑↓`, pin a reference with Space and compare token
rates, queue depth, memory and GPU readings at the same two moments.

**Whether a model fits — and how far you can push it.** The memory panel shows
how many GiB are left before the OS starts to swap, and flags when a model is
read from disk while it answers. Press `4` for **Advisor**. It automatically
compares context, slots and KV settings for your model, showing which plans
cover finished requests and busy periods and how much memory would remain.
Use the arrows to tune the simulation. Press `f` for
[the evidence behind each plan](docs/USER_GUIDE.md#workload-fit).
Enter jumps to the first sample that exceeded the plan.

**Why the first token is late.** The requests card separates work still in
the queue from active prompts waiting for a first token. When the engine
reports progress, you can see how much of each prompt it has read.

**Whether the GPU is the limit.** mlxtop shows GPU load on every platform.
Where sensors are available, you can compare load with power and temperature.
Press `g` on a detected NVIDIA or AMD card to compare load, memory usage,
power and temperature. On Linux, see the largest NVIDIA compute allocations
by PID. On multi-GPU hosts, each chart labels its traces by GPU number.
Expand Memory to see host RAM and each card’s memory history together.
Use `[` and `]` to select a card and bring it into view across the charts.
A dash means that sensor has no reading. The power total appears only when
every card reports its draw.

On Apple silicon it also shows the GPU’s clock speed without sudo.
`clock held` means the GPU is busy but running below its top speed.

**What yellow bars mean.** Yellow bars in Generation or Prefill mark a
detected slowdown. The warning compares usual speed with the median of
the last three slow readings. The chart’s live rate can recover first.
Three readings back at usual speed clear the warning.

For a single answer with draft statistics, mlxtop compares readings at
the same tokens per verify pass and context depth when available.
If no other signal explains the drop, it shows estimated milliseconds
per pass alongside the usual time. Longer passes explain the lower
token rate, but the measurements alone cannot identify the cause.

Once the live verdict changes, the chart keeps the
earlier reason beside a yellow square while those bars are visible.
If several causes appear in the window, the label names the latest one.

**What happens when agents share a model.** Compare the server's total
generation speed with each answer's speed when the engine reports it.
For engines that report only the total, mlxtop labels the number of
requests sharing that rate.

**Whether prefix caching is actually working.** The KV cache panel shows a
cached-vs-computed share bar over a time-aligned hit strip (`●` hit, `◐`
partial, blue cold open, red follow-up miss), and expands to the full `0–100%`
history with `Enter`.

## Install

**Homebrew** (macOS and Linux):

```sh
brew install maximpri/tap/mlxtop
```

**Install script** (macOS on Apple Silicon, Linux x86_64 and ARM64), installs
to `~/.local/bin` without sudo:

```sh
curl -fsSL https://raw.githubusercontent.com/maximpri/mlxtop/main/scripts/install.sh | sh
```

**Windows** (x86_64, PowerShell, no administrator rights needed):

```powershell
irm https://raw.githubusercontent.com/maximpri/mlxtop/main/scripts/install.ps1 | iex
```

Both scripts verify the download's SHA-256 checksum, which detects a damaged
download. The checksum comes from the same release, so it is not a signature. Linux
builds are static binaries with no runtime dependencies. You can also
download a macOS installer (`.dmg`, unsigned) or an archive from the
[latest release](https://github.com/maximpri/mlxtop/releases/latest).

To update, run `mlxtop update` (`--rc` for release candidates), or
`brew upgrade maximpri/tap/mlxtop` if you installed with Homebrew. If you are
still on 3.3.0, update with the install script or Homebrew instead, or
[check what `mlxtop update` installed](CHANGELOG.md#updating-from-330-with-mlxtop-update).

<details>
<summary>Build from source</summary>

You'll need Rust 1.88 or newer:

```sh
git clone https://github.com/maximpri/mlxtop.git
cd mlxtop
cargo install --path . --locked
```

</details>

## Quick start

```sh
mlxtop            # open the dashboard
mlxtop --once     # print a text report and exit (works over SSH)
mlxtop doctor     # check the engine connection and which readings are available
```

Memory and GPU readings appear straight away, even with no model loaded. Start
your engine, send it a prompt, and watch Overview while it answers.

The charts need a terminal of at least 72×22. In a smaller one mlxtop shows a
[digest](docs/USER_GUIDE.md#small-terminals) instead: the verdict, the speeds,
a line per session, memory, the GPU and the cache.

Not seeing tokens per second? Run `mlxtop doctor`, or press `d` in the
dashboard. Both list what your engine reports and how to turn on the rest.

| View | What it shows |
| --- | --- |
| **1 · Overview** | The verdict and the biggest limit; memory, KV cache and runtime disk, paging; live requests, queue and prompt history; generation, prefill, GPU load, power and temperature; recent events |
| **2 · Processes** | Model processes and the CPU, memory, compressed memory and page-ins each one uses |
| **3 · Journal** | Requests and resource changes since mlxtop started |
| **4 · Advisor** | What fits on this server for the loaded model (`quant × context × KV cache`), a 5-row arrow-key tuner and engine-specific parameter guidance across all 17 engines |
| **5 · Settings** | Every config option — including any local or remote inference server — edited in place and applied without a restart |

<details>
<summary>Keys</summary>

| Key | Action |
| --- | --- |
| `1`–`5` / `Tab` | Switch view (Overview, Processes, Journal, Advisor, Settings) |
| `↑↓` / `←→` (in Advisor) | Pick a parameter (`Quant`, `Context Window`, `KV Cache`, `Parallel Users`, `Engine`) and adjust it live; `0` resets |
| `←→` / `Enter` (in Settings) | Step engine and theme choices, toggle switches or edit values in place |
| Arrows / click, `Enter` / double-click | Select a chart, enlarge or restore it |
| `+` `-` / wheel | Zoom chart history |
| `Shift`+`↑` / `↓` | Browse earlier or later requests |
| `m` | Switch between mouse controls and terminal text selection |
| Drag a border, `Ctrl`/`Alt`+arrows | Resize panels (saved); double-click a border resets it |
| `x` / `X` | Hide the selected dashboard / show them all |
| `L` | Reset the whole layout to the default |
| `Space` / `p` | Pause or resume sampling |
| `{` `}` | Change the refresh interval |
| `v` | Compare [server timings](docs/USER_GUIDE.md#serving-statistics) on engines with metrics |
| `g` | Compare device charts and compute allocations where available |
| `[` `]` | Select a GPU across the table and charts |
| `i` | Inspect recent readings, jump to issues and compare two moments |
| `d` | Diagnostics and setup help for the current engine |
| `b` | What limits this server: findings by cost, and what to change |
| `u` | Summary since mlxtop started |
| `r` | Reset charts and counters (asks first) |
| `?` / `q` | Help / quit (`Esc` asks first) |

</details>

The [user guide](docs/USER_GUIDE.md) explains every chart, its thresholds and
where each reading comes from.

## Supported inference engines

mlxtop finds a running engine by its process and reads its local API. The
machine's memory, paging and GPU are shown for every engine. The table lists
what each engine adds.

| Engine | Speed | Queue | Cache reuse | Engine memory | Also shows |
| --- | :---: | :---: | :---: | :---: | --- |
| [Ollama](https://github.com/ollama/ollama) | 🟢 proxy | ✅ metrics or proxy | ✅ metrics or proxy | ✅ | Optional server timings, loaded models, time to unload, CPU/GPU placement, quantization, context size |
| [LM Studio](https://lmstudio.ai) | 🟢 proxy | ✅ proxy | ✅ proxy | — | Native chat through the proxy, loaded instances, quantization, context size, parallel requests |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | 🟢 live | ✅ | ✅ | — | Active slots, decode batch width, queue and cache readings with `--metrics` |
| [vLLM](https://github.com/vllm-project/vllm) | 🟢 live | ✅ | ✅ | — | KV-cache occupancy, preemptions, draft tokens per pass, p50/p95/p99 latency |
| [SGLang](https://github.com/sgl-project/sglang) | 🟢 live | ✅ | ✅ | — | Live prefill, draft acceptance, p50/p95/p99 latency, KV-cache room and retractions |
| [oMLX](https://github.com/jundot/omlx) | 🟢 live | ✅ | ✅ | ✅ | Requests with prefill progress; follows oMLX serving through Splash |
| [MLX-LM](https://github.com/ml-explore/mlx-lm), [LocalAI](https://github.com/mudler/LocalAI), [Jan](https://github.com/janhq/jan), [GPT4All](https://github.com/nomic-ai/gpt4all), [Magnitude](https://github.com/magnitudedev/magnitude) | 🟢 proxy | ✅ proxy | ✅ proxy | — | Model catalogue |
| [KoboldCpp](https://github.com/LostRuins/koboldcpp) | 🟡 last request | ✅ | — | — | Model name, the last request's token counts |
| [Splash](https://github.com/incoai/splash) | 🟢 live | ✅ | ✅ | ✅ | Per-request speed, timed engine prefill, prompt estimates, draft acceptance, latency, KV occupancy, SSD cache and decode batches |
| [mlx-serve](https://github.com/ddalcu/mlx-serve), [sushi](https://github.com/beamivalice/sushi) | 🟢 live | ✅ | ✅ | ✅ | Request speeds and server latency percentiles (mlx-serve needs `--metrics`) |
| [TensorFold](https://github.com/ashhart/TensorFold) | 🟢 live | ✅ | ✅ | ✅ | Draft tokens per pass, preemptions, refusals and server latency |
| [Strata](https://github.com/niko1221/strata) | 🟢 live | ✅ | ✅ | ✅ | KV-cache occupancy, p50/p95/p99 latency, each finished request's prompt and cache share |
| [Basalt](https://github.com/jesdga95/basalt) | 🟢 live | ✅ | ✅ | ✅ | p50/p95/p99 latency, finished requests when exposed, spilled experts and model state |

When the engine reports reasoning tokens, select a request to see how much
of the output went to thinking. The Journal marks answers that hit the token
limit. Processes and Diagnostics show energy per token during local inference.

- 🟢 **live**: the speed while a request runs.
- 🟢 **proxy**: live, once you run `mlxtop proxy`. See
  [proxy mode](#proxy-mode-for-quiet-engines) below.
- 🟡 **last request**: the counts of the request that last finished.
- ✅ the engine reports it. — it doesn't.

mlxtop monitors one server at a time and finds its port from the engine's
process. See [provider endpoints](docs/USER_GUIDE.md#provider-endpoints) for
custom URLs and authentication, and the
[user guide](docs/USER_GUIDE.md#omlx-telemetry) for each engine's details.

### Proxy mode for quiet engines

For Ollama, LM Studio, MLX-LM, LocalAI, Jan, GPT4All and Magnitude,
the model list alone cannot show individual requests. Builds of Ollama
that expose `/metrics` also give server totals, queue counts and timings.
The proxy adds the requests passing through it, including streaming speed.
The in-flight count alone cannot tell how many are waiting in the engine.

`mlxtop proxy` closes that gap. It is a small pass-through on your machine.
Your client talks to the proxy, the proxy forwards every request to the
engine, and it counts each answer as it streams back. The dashboard picks up
those counts by itself.

1. Start the proxy with the engine's name. Leave it running.

   ```sh
   mlxtop proxy ollama
   ```

2. Point your client at port `10064` instead of the engine's own port.

   ```sh
   OLLAMA_HOST=127.0.0.1:10064 ollama run llama3
   ```

   An OpenAI-compatible client or agent sets its base URL to
   `http://127.0.0.1:10064/v1`.

3. Run `mlxtop` in another terminal.

Overview then shows each request while it runs, its wait for the first
token, the live speed, and how many requests are in flight. Each finished
request keeps the engine's own counts: prompt, cached and output tokens.

| Engine | Start with | Forwards to |
| --- | --- | --- |
| Ollama | `mlxtop proxy ollama` | `127.0.0.1:11434` |
| LM Studio | `mlxtop proxy lmstudio` | `127.0.0.1:1234` |
| MLX-LM | `mlxtop proxy mlx-lm` | `127.0.0.1:8080` |
| LocalAI | `mlxtop proxy localai` | `127.0.0.1:8080` |
| Jan | `mlxtop proxy jan` | `127.0.0.1:1337` |
| GPT4All | `mlxtop proxy gpt4all` | `127.0.0.1:4891` |
| Magnitude | `mlxtop proxy magnitude` | `127.0.0.1:10100` |

If your engine listens elsewhere, add `--to http://HOST:PORT`. To run a
second proxy for a second engine, give it its own port with
`--listen 127.0.0.1:PORT`.

What it means for you:

- Your client gets the same answers. Nothing about the conversation changes.
- Prompts and answers are never stored, logged or sent anywhere but the
  engine. The proxy keeps counts and timings only.
- It listens on loopback only, so other machines can't reach it.
- While your client points at the proxy, the proxy must keep running. Stop
  it, and the client can't reach the engine until you point it back.
- Requests sent straight to the engine's own port aren't counted.

`mlxtop doctor` and the Diagnostics view (`d`) suggest the proxy when they
see one of these engines. If you'd rather not put mlxtop in the request
path, a client can report finished requests with the
[usage recorder](docs/USER_GUIDE.md#request-token-telemetry) instead. The
[user guide](docs/USER_GUIDE.md#live-readings-through-mlxtop-proxy) covers
exactly what the proxy does with each request.

## Platforms

| | macOS (Apple Silicon) | Linux (x86_64, ARM64) | Windows (x86_64) |
| --- | --- | --- | --- |
| Memory pressure | Native | `MemAvailable` and PSI | Commit charge |
| Compression | Size and rates | zswap and zram swap pool sizes | — |
| Paging | ✅ | ✅ | Commit and working-set growth only |
| Runtime port discovery | `lsof` | `ss` or `netstat` | `netstat.exe` |
| GPU | Apple GPU | NVIDIA via `nvidia-smi`, AMD via amdgpu sysfs | NVIDIA via `nvidia-smi` |

See [platform workarounds](docs/USER_GUIDE.md#platform-workarounds) for missing sensors and quiet engines.

macOS 11 or later is required. Intel Macs aren't supported.

## Export and integrations

Everything mlxtop shows can also go to your own scripts, dashboards and
agents. It all stays on this machine unless you forward it yourself.

| Command | What you get | Good for |
| --- | --- | --- |
| `mlxtop --once --json` | One JSON snapshot, then exit | A quick check from a script |
| `mlxtop stream [-i N]` | One JSON snapshot per sample, a line each | `jq`, log shippers, agents |
| `mlxtop serve` | `/metrics`, `/snapshot` and `/health` on `127.0.0.1:10063`, loopback only | Prometheus, Grafana, the OpenTelemetry Collector |
| `--record FILE` / `mlxtop replay FILE` | Every sample kept, and played back through the detection rules | Keeping a run, attaching it to an issue |
| `mlxtop replay FILE --inspect` | Interactive timeline of a saved run | Investigating a slowdown offline |

```sh
mlxtop --once --json | jq .verdict
mlxtop stream | jq -c '{ts: .ts_ms, gen: .runtime.generation.tok_per_s, verdict: .verdict.state}'
```

The JSON is versioned (`schema_version`), unknown readings are `null` rather
than 0, and every figure says whether it came from the host, the engine or an
estimate. Every field and metric is listed in the user guide:
[JSON output](docs/USER_GUIDE.md#json-output),
[Prometheus endpoint](docs/USER_GUIDE.md#prometheus-endpoint) and
[recording and replay](docs/USER_GUIDE.md#command-line-options).

## Why mlxtop

See the [comparison with inference monitors, profilers and planners](docs/COMPARISON.md)
and [the slowdown detection experiments](docs/DETECTION_RESEARCH.md).

Hardware monitors show the machine. mlxtop also reads the inference engine,
so it can tell a slow model from a busy machine.

| | mlxtop | [asitop](https://github.com/tlkh/asitop) | [nvtop](https://github.com/Syllo/nvtop) | [nvitop](https://github.com/XuehaiPan/nvitop) | [btop](https://github.com/aristocratos/btop) |
| --- | --- | --- | --- | --- | --- |
| Runs on | macOS, Linux, Windows | Apple Silicon Macs | Linux; macOS experimental | Linux, Windows | Linux, macOS, BSD |
| Watches | The machine and the inference engine | CPU, GPU, memory, power | GPUs of most vendors and their processes | NVIDIA GPUs and their processes | CPU, memory, disks, network, GPU |
| Tokens per second, queue and cache from the engine | ✅ | — | — | — | — |
| Names what slowed the model | ✅ | — | — | — | — |
| Works without sudo | ✅ | — | ✅ | ✅ | ✅ |

Those are good monitors, and mlxtop doesn't replace them for general system
work. For local inference, it is the only one of these that reads the engine.

## What's new in 3.11.0

**Find the moment a plan stopped fitting.** In a recorded five-session run,
four slots with 16,384 tokens each covered 33 of 34 busy samples. One
request went 72 tokens over. Doubling the context covered all 34, leaving
an estimated 3.2 GiB free. Here's how to check your own workload.

1. Press `4` then `f` for [Workload fit](docs/USER_GUIDE.md#workload-fit).
   Compare context, parallel slots and KV precision against recent requests.
   Press `t` on a supported alternative to try it in the simulation.
2. Press Enter to see the first sample a plan missed, or the longest request
   if all fit. Press Space to pin it and use `←` and `→` to compare readings.
3. Press `i` from the dashboard to [inspect a slowdown](docs/USER_GUIDE.md#inspect-history)
   while sampling continues. Use `mlxtop replay FILE --inspect` for a saved run.

**Better clues across platforms.** Slowdown reports distinguish KV cache
pressure from a counted preemption. Linux gains compressed swap readings
and more CPU sensors. Windows tracks working-set growth. Both can find
custom engine ports through `netstat`.

Every release is in the [changelog](CHANGELOG.md).

## Configuration

mlxtop works without configuration. Press `5` for **Settings**: every option —
including selecting any of the 17 supported local or remote inference servers
(`provider.engine`, `provider.url`, `provider.host`, `provider.port`, `api_key`,
`provider.allow_remote_auth`) — is edited in place, applied at once and saved to
`~/.config/mlxtop/config.json`. Existing `omx.host` / `omx.port` keys and
`MLXTOP_PROVIDER*` environment variables continue to work. Every field and
default is listed in the [configuration reference](docs/USER_GUIDE.md#configuration).

## Limits

- GPU activity covers the whole system, not a single model.
- Polling is sampled, so a request that starts and finishes between two
  samples can be missed.
- mlxtop shows what changed when a model slowed down. It can't prove the
  cause. Its findings say what was measured and how, so you can judge them.
- Sessions are inferred from how each conversation's prompt grows, because
  engines don't report them. After an agent compacts its context, its next request
  can be counted as a new session. Agents are told from subagents only with
  Splash on the same machine, whose log names each request's tool set.
- Charts and the Journal cover the current run only. The usual speeds a
  slowdown is judged against are kept across runs.

## Privacy

mlxtop reads system counters, process information and your engine's local
APIs. It doesn't track how you use it, doesn't upload anything, and by
default sends provider credentials only to endpoints on your own machine.
Its local diagnostic log never contains prompts, model output or API keys. It
goes to the internet only when you run `mlxtop update`, which downloads a
release from GitHub and checks its SHA-256. It never checks for updates by
itself, and `serve` listens on loopback only. See
[data sources and privacy](docs/USER_GUIDE.md#data-sources-and-privacy) and the
[security policy](SECURITY.md).

## Contributing

Bug reports, documentation fixes and new engine adapters are welcome. An
adapter for an engine mlxtop doesn't read yet is a good first contribution:
the existing adapters (`src/providers.rs`, `src/provider_*.rs`) and their
tests show the pattern. Please
read [CONTRIBUTING.md](CONTRIBUTING.md) first, and open an issue before
starting a large change. When you
[report a bug](https://github.com/maximpri/mlxtop/issues), include the output
of `mlxtop --version` and `mlxtop doctor`, plus your OS and engine.

mlxtop was developed with the Duet coding agent.

## Credits

External contributions are credited here, with thanks.

- [Samuel Reed](https://github.com/STRML) (@STRML): the mlx-serve runtime
  support, per-request decode speeds, prefill progress with time left, sushi
  gauge support, the Journal recording overhaul, and runtimes on this
  machine's own LAN or Thunderbolt addresses counted as local (#15, #37, #38,
  #43, #44, #65).
- David ([@sandbranch](https://github.com/sandbranch)): AMD GPU monitoring on
  Linux from amdgpu sysfs, and live llama.cpp generation rate and slot
  readings (#40, #41, #42).
- Minoru Mizutani ([@mmizutani](https://github.com/mmizutani)): the TensorFold
  runtime support (#45).
- Sumit Chaudhary ([@EduardoSaverin](https://github.com/EduardoSaverin)): the
  configuration file support (#1).
- Prashant ([@prashant11235](https://github.com/prashant11235)): Linux
  monitoring via nvidia-smi (#2).

## License

[MIT](LICENSE). Dependencies keep their [own licenses](THIRD_PARTY_NOTICES.md).
mlxtop is an independent project and isn't affiliated with Apple.

### NVIDIA demo on any platform

Preview [Apple silicon](docs/USER_GUIDE.md#simulate-a-mac) with `mlxtop --simulate-mac m4max 64`. List chip, core count, bandwidth and unified memory options with `mlxtop --simulate-mac list`. In a source checkout, run `python3 scripts/uat.py` to build and check the macOS, Linux and Windows dashboards without a driver or inference server.

Try `mlxtop --simulate-nvidia h100 4` for four H100s or `mlxtop --simulate-nvidia 2x4090,1xh100` for a mixed setup. List the profiles and their limits with `mlxtop --simulate-nvidia list`. Add `--simulate-platform linux` or `--simulate-platform windows` to preview that platform’s Overview. Press `g` for workload charts, `t` for sensors and `[` or `]` to select a card. This synthetic demo runs on macOS, Linux and Windows without an NVIDIA driver.

Start `mlxtop --simulate-nvidia 4x5090,2x6000 --simulate-platform linux --simulate-at 29` to see swap-out. The `6000` profile is the 96 GiB RTX PRO 6000 Blackwell. Use `a6000` for the 48 GiB RTX A6000. On multi-GPU Overview, press `,` to pause and step back one poll, `.` to step forward and Space to resume.

To review measurements captured on a different machine, use `mlxtop --simulate-recording run.jsonl --simulate-platform linux` with a file from `mlxtop --record run.jsonl`. Choose `windows` for a Windows capture. See the [NVIDIA preview guide](docs/USER_GUIDE.md#simulate-nvidia-gpus-on-a-mac).

### Test a plan

[Compare two configured local endpoints](docs/USER_GUIDE.md#verify-and-learn-from-a-comparison) with `mlxtop compare`. Use `--workload FILE` for synthetic requests sized from a recording. [Proxy turn analysis](docs/USER_GUIDE.md#agent-turns-in-advisor) shows what changed in recent traffic. Opt in to cross-session observations with `mlxtop proxy ENGINE --learn-plan CONTEXTxSLOTS/KV`.
