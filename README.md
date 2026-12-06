<div align="center">

# mlxtop

**The `top` for local LLMs, on macOS, Linux and Windows, for 17 inference engines.**

See whether memory, paging or the GPU is what's slowing your model down.

[![Release](https://img.shields.io/github/v/release/maximpri/mlxtop?color=blue)](https://github.com/maximpri/mlxtop/releases/latest)
[![CI](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml/badge.svg)](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey)

![mlxtop 3.6 Overview on a Mac Studio running oMLX through Splash: memory room for models, KV cache and runtime disk, an agent session answering, generation, GPU load and GPU power](docs/screenshots/overview-3.6.png)

[Install](#install) · [Quick start](#quick-start) · [Engines](#supported-inference-engines) · [Export](#export-and-integrations) · [Why mlxtop](#why-mlxtop) · [User guide](docs/USER_GUIDE.md) · [Changelog](CHANGELOG.md)

</div>

mlxtop is one monitor for local inference wherever you run it: Apple Silicon
Macs, Linux machines with NVIDIA or AMD cards, and Windows PCs. It began as
a Mac tool for MLX, hence the name, and now reads 17 inference engines, among
them Ollama, llama.cpp, vLLM, LM Studio, Strata and oMLX.

When a local model slows down, the cause is usually the machine: a model
larger than memory, memory pressure, swapping, a full GPU or a throttled
card. mlxtop shows those readings next to the engine's own numbers, such as
tokens per second, prefill progress, sessions waiting and cache reuse, says
which one changed when the model slowed, and what to change.

- **Every platform:** macOS, Linux (x86_64 and ARM64) and Windows, with Apple,
  NVIDIA and AMD GPUs. One binary, no sudo.
- **17 inference engines:** Ollama, llama.cpp, vLLM, LM Studio, LocalAI,
  Strata, Jan, SGLang, oMLX, KoboldCpp, Magnitude, MLX-LM, Splash and more,
  [detected automatically](#supported-inference-engines).
- **Live inference:** generation and prefill speed, prompt sizes, cached
  tokens, queues and prefill progress from the engine itself, never
  estimated from CPU or GPU use.
- **The GPU's own power and clock:** on Apple silicon, read without sudo
  and without Apple's private libraries; on NVIDIA and AMD, from the driver.
- **Memory first:** what RAM holds (wired, app, compressed, cache), OS
  pressure, compression and paging, each judged against its warning rate.
- **A plain verdict:** a single line reads `✓ Healthy`, or names the problem,
  such as heavy paging, requests waiting for their first token, a model
  partly on the CPU, a full card or heat throttling.
- **What limits this server:** `b` lists what held the session back, ranked
  by the seconds it cost, each with the one step that would change it.
- **Built for several sessions:** each client session is told apart, with
  its own state, speed and timeline, and a slowdown that is only sessions
  sharing the model is said calmly. The queue stays under them, so the
  reading that says whether work is piling up never leaves the screen.
- **The Overview is yours:** drag the borders between panels, hide the
  dashboards you don't watch, and `L` puts the layout back.
- **Local and read-only:** no account, no usage tracking. It never sends
  prompts or touches your models or engine settings.

### New in 3.6

- **What limits this server, and what to change.** mlxtop ranks what held
  the session back by the time it cost — requests waiting for a first token,
  a model read from disk while it answers, memory running short, lost cache,
  heat — and gives the one step each measurement supports. The biggest shows
  under the verdict; `b` lists them all. Verdicts name the cost:
  `Waiting for first token · C 1m 8s`, and `Weights read from disk while
  answering · 118 vs 172 tok/s` when the model does not fit in memory.
- **Sessions, told apart.** No runtime reports a session, so mlxtop infers
  one from how each conversation's context grows: a one-off request starts
  its own, and each row says what it is doing now (answering, reading its
  prompt, waiting, idle), its context size and its last ten minutes. Waiting
  for a first token is told apart from reading one, and a conversation's
  first prompt is not graded against its own. The queue stays under them —
  `N active · M waiting` and the window's shape — so the reading that says
  whether work is piling up never leaves the screen. Two sessions sharing the
  model is said calmly, not as a fault.
- **The Apple GPU's own power and clock, without sudo.** Read from IOReport
  over public IOKit, with no private libraries and no Apple code to sign: the
  GPU's watts on a chart under its load, and `clock held` when it is busy
  below its top speed. A slowdown put on the GPU marks its power samples too.
- **The Overview is yours.** Drag any border between panels; the layout is
  saved as proportions and scales to any window. `x` hides the dashboard you
  are on, `X` shows them all, and pointing at a panel puts an `X` in its
  corner to close it. `L` puts the whole layout back. A window too small for
  the panels gets a digest instead of a refusal.
- **Memory in the model's terms.** `3.8 GiB for models before swapping`, and
  a verdict that says what is measured. One Journal story per memory episode:
  when it began, what grew, the prompt being read, and how long until it was
  normal again. A compression or decompression spike is put on the processes
  behind it (`Safari, Notes squeezed · splash grew 2.1 GiB`), and
  decompression alone is not tight memory.
- **Qwen4's Engram table and loop adapter, named.** Two things set one serving
  of `unsloth/Qwen4-35B-A3B-GGUF` apart from another of the same weights, and
  3.6 reads both, so the identity line says which one you are watching:
  `Splash · unsloth/Qwen4-35B-A3B-GGUF · UD-Q4_K_XL · engram Q8_0 · loop ×3`.
  Qwen4's per-layer n-gram embedding — 20.5B values, looked up a few rows a
  token — is streamed from disk by Splash, and its rows can be stored as BF16,
  Q8_0, Q5_1 or IQ4_NL whatever the model's own quant, so swapping the table
  file swaps the type. mlxtop reads the type from the GGUF header of the file
  that holds it, never its data, and again when the file changes: `Engram: Q8_0
  n-gram table, 20.3 GiB · streamed from disk, 336.5 MiB cached, 66% of answer
  lookups hit`. A loop adapter runs a span of the layers more than once a
  token: `Loop adapter: 3 passes over layers 12–27`, read from Splash's engine
  command line and the adapter's `loop_adapter_mlx.json`. Both reach the JSON
  snapshot as `runtime.model_facts.engram_type` and `loop_adapter_passes`.
- **Prompt load that reads honestly.** One huge prompt does not set the scale
  and stand half the bars cut: at most two are cut at the top, and more than
  that means two conversations of different sizes rather than outliers, so
  the largest sets it. One arrow per cut bar, in the middle column.

[All changes →](CHANGELOG.md)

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
download; it comes from the same release, so it is not a signature. Linux builds are static
binaries with no runtime dependencies. You can also download a macOS
installer (`.dmg`, unsigned) or an archive from the
[latest release](https://github.com/maximpri/mlxtop/releases/latest).

To update, run `mlxtop update` (`--rc` for release candidates), or
`brew upgrade maximpri/tap/mlxtop` if you installed with Homebrew. From 3.3.0, update with
the install script or Homebrew instead, or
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
mlxtop stream     # one line of JSON per sample, for scripts (--once --json for one)
mlxtop serve      # /metrics, /snapshot and /health at 127.0.0.1:10063, loopback only
mlxtop doctor     # check the engine connection and which readings are available
```

Memory and GPU readings appear straight away, even with no model loaded. Start
your engine, send it a prompt, and watch Overview while it answers. The
charts need a terminal of at least 72×22; smaller, mlxtop shows a
[digest](docs/USER_GUIDE.md#small-terminals) instead: the verdict, the speeds,
a line per session, memory, the GPU and the cache.

Not seeing tokens per second? Run `mlxtop doctor`, or press `d` in the
dashboard: it lists what your engine reports and how to turn on the rest.

| View | What it shows |
| --- | --- |
| **1 · Overview** | The verdict and the biggest limit; memory, KV cache and runtime disk, paging; prompt load and sessions; generation, prefill, GPU load and GPU power; recent events |
| **2 · Processes** | Model processes and the CPU, memory, compressed memory and page-ins each one uses |
| **3 · Journal** | Requests and resource changes during the session |
| **4 · Settings** | Every config option, edited in place and applied without a restart |

| Key | Action |
| --- | --- |
| `1`–`4` / `Tab` | Switch view |
| Arrows / click, `Enter` / double-click | Select a chart, enlarge or restore it |
| `+` `-` / wheel | Zoom chart history |
| Drag a border, `Ctrl`/`Alt`+arrows | Resize panels (saved); double-click a border resets it |
| `L` | Reset the whole layout to the default |
| `Space` / `p` | Pause or resume sampling |
| `[` `]` | Select a GPU card |
| `d` | Diagnostics and setup help for the current engine |
| `b` | What limits this server: the session's findings by cost, and what to change |
| `?` / `q` | Help / quit (`Esc` asks first) |

The [user guide](docs/USER_GUIDE.md) explains every chart, its thresholds and
where each reading comes from.

## Supported inference engines

mlxtop finds a running engine by its process and reads its local API. The
machine's memory, paging and GPU are shown for every engine; the table is
what each engine adds.

| Engine | Speed | Queue | Cache reuse | Engine memory | Also shows |
| --- | :---: | :---: | :---: | :---: | --- |
| [oMLX](https://github.com/jundot/omlx) | live | ✓ | ✓ | ✓ | Requests with prefill progress; follows oMLX serving through Splash |
| [Splash](https://github.com/incoai/splash) | live | ✓ | ✓ | ✓ | Prefill progress, DFlash acceptance, first-token time; the model's quant, engram table and loop adapter; found on the port its launcher recorded |
| [mlx-serve](https://github.com/ddalcu/mlx-serve), [sushi](https://github.com/beamivalice/sushi) | live | ✓ | ✓ | ✓ | Each running request's own speed (mlx-serve needs `--metrics`) |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | live | ✓ | ✓ | — | Active slots; queue, cache and averages need `--metrics` |
| [vLLM](https://github.com/vllm-project/vllm) | live | ✓ | ✓ | — | KV-cache room, preemptions, draft tokens per pass, first-token time |
| [SGLang](https://github.com/sgl-project/sglang) | live | ✓ | ✓ | — | KV-cache room, retractions, where the scheduler's time goes |
| [TensorFold](https://github.com/ashhart/TensorFold) | live | ✓ | ✓ | ✓ | Draft tokens per pass, preemptions, refused requests |
| [Strata](https://github.com/niko1221/strata) | live | ✓ | ✓ | ✓ | KV-cache occupancy, first-token time |
| [Basalt](https://github.com/jesdga95/basalt) | live | ✓ | ✓ | ✓ | First-token time; loading, asleep and unloaded models |
| [KoboldCpp](https://github.com/LostRuins/koboldcpp) | last request | ✓ | — | — | Model name, the last request's token counts |
| [Ollama](https://github.com/ollama/ollama) | after | — | after | ✓ | Loaded models, CPU/GPU placement, quantization, context size |
| [LM Studio](https://lmstudio.ai) | after | — | after | — | Loaded instances, quantization, context size, parallel requests |
| [MLX-LM](https://github.com/ml-explore/mlx-lm), [LocalAI](https://github.com/mudler/LocalAI), [Jan](https://github.com/janhq/jan), [GPT4All](https://github.com/nomic-ai/gpt4all), [Magnitude](https://github.com/magnitudedev/magnitude) | after | — | after | — | Model catalogue |

**live** is the speed while a request runs. **after** is the speed and cached
tokens of each finished request, recorded by the
[usage recorder](docs/USER_GUIDE.md#request-token-telemetry) or the included
[Python helper](scripts/record_usage.py). mlxtop monitors one server at a
time; see [provider endpoints](docs/USER_GUIDE.md#provider-endpoints) for
ports, custom URLs and authentication, and the
[user guide](docs/USER_GUIDE.md#omlx-telemetry) for each engine's details.

### Platforms

| | macOS (Apple Silicon) | Linux (x86_64, ARM64) | Windows (x86_64) |
| --- | --- | --- | --- |
| Memory pressure | Native | `MemAvailable` and PSI | Commit charge |
| Compression | ✓ | — | — |
| Paging | ✓ | ✓ | Not available from Windows |
| GPU | Apple GPU | NVIDIA via `nvidia-smi`, AMD via amdgpu sysfs | NVIDIA via `nvidia-smi` |

macOS 11 or later is required. Intel Macs aren't supported.

## Export and integrations

Everything mlxtop shows can also go to your own scripts, dashboards and
agents. It all stays on this machine unless you forward it yourself.

| Command | What you get | Good for |
| --- | --- | --- |
| `mlxtop --once` | A plain-text report, then exit | SSH sessions, cron, bug reports |
| `mlxtop --once --json` | One JSON snapshot, then exit (two samples an interval apart, so rates are measured) | A quick check from a script |
| `mlxtop stream [-i N]` | One JSON snapshot per sample, a line each (about 3–4 KB), until stopped | `jq`, log shippers, agents |
| `mlxtop serve [--listen ADDR] [-i N]` | An HTTP server on `127.0.0.1:10063` | Prometheus, Grafana, the OpenTelemetry Collector |
| `--record FILE` | Every sample appended to `FILE`, one JSON line each, with the dashboard or `serve`; the file is readable by you only | Keeping a session, attaching it to an issue |
| `mlxtop replay FILE` | A recording run back through today's detection rules: samples, slowdowns, the reasons given | Checking whether a rule change helps |
| Diagnostic log | One `event=sample` line of `name=value` fields per poll, plus sampler errors and crashes | `tail -f`, quick history without a recording |

```sh
mlxtop --once --json | jq .verdict
mlxtop stream | jq -c '{ts: .ts_ms, gen: .runtime.generation.tok_per_s, verdict: .verdict.state}'
mlxtop stream -i 5 >> samples.ndjson
mlxtop --record ~/session.jsonl            # the dashboard, recording as it runs
mlxtop replay ~/session.jsonl
tail -f ~/Library/Logs/mlxtop/mlxtop.log   # Linux: ~/.local/state/mlxtop/mlxtop.log
```

### JSON

`--once --json`, `stream` and `serve`'s `/snapshot` write the same snapshot.
(A recording is different: it keeps mlxtop's own sample format for `replay`,
not this schema.)

- **Versioned.** Each snapshot carries `schema_version` (now 1). Fields are
  added without a new number, so ignore fields you don't know; renaming or
  removing one, or changing its unit or meaning, takes a new number.
  `--schema 1` makes mlxtop stop with an error instead of writing a schema
  your script doesn't expect.
- **Units in the names:** `_bytes`, `_bytes_per_s`, `_tok_per_s`, `_tokens`,
  `_s`, `_ms`, `_w`, `_celsius`; shares are `_ratio` from 0 to 1. Times are
  milliseconds since the Unix epoch.
- **Unknown is `null`, never 0**, so a missing counter can't pass for an
  idle one.
- **Where each figure comes from:** every object has a `source`: `host` (read
  from the operating system), `runtime` (reported by the engine) or
  `estimate` (mlxtop's own judgement, such as the usual speed or how much
  more context fits).
- **No process names, command lines or process ids**, so a stream can leave
  the machine. Engine and model names stay.
- `stream` and `serve` watch a session as the dashboard does, so their
  snapshots also carry what only a session knows: the best decode reached
  and the time lost before first tokens. `--once --json` has none of that.

### Prometheus

`mlxtop serve` samples in the background and answers three paths:

| Path | Answer |
| --- | --- |
| `/metrics` | The newest sample in Prometheus text format |
| `/snapshot` | The newest sample as one line of JSON, as `stream` writes it |
| `/health` | `ok` while sampling is current; 503 with how long it has been otherwise |

- **Metric names** start with `mlxtop_` and end in their base unit
  (`_bytes`, `_seconds`, `_watts`, `_per_second`, `_ratio`); counters end in
  `_total`. Examples: `mlxtop_llm_generation_tokens_per_second`,
  `mlxtop_memory_pressure_level`, `mlxtop_gpu_busy_ratio`,
  `mlxtop_gpu_power_watts`.
- **Unknown readings are left out**, never written as 0. When sampling falls
  behind, `mlxtop_up` is 0 and no stale reading is served.
- **Labels are few and bounded** (`provider`, `model`, `gpu`, `cluster`,
  `limiter`), never a request id or a process name.
- **Loopback only.** `--listen` refuses any address that isn't loopback,
  `0.0.0.0` included, and requests must name a loopback host, which stops DNS
  rebinding from a web page. Only GET and HEAD are answered.

To scrape it from another machine, forward the port over SSH:

```sh
ssh -N -L 10063:127.0.0.1:10063 you@mac-studio.local
```

```yaml
scrape_configs:
  - job_name: mlxtop
    static_configs:
      - targets: ["127.0.0.1:10063"]
```

Every JSON field and metric, with its meaning, is listed in the user guide:
[JSON output](docs/USER_GUIDE.md#json-output),
[Prometheus endpoint](docs/USER_GUIDE.md#prometheus-endpoint),
[recording and replay](docs/USER_GUIDE.md#command-line-options) and the
[diagnostic log](docs/USER_GUIDE.md#crash-diagnostics).

## Why mlxtop

Hardware monitors show the machine. mlxtop also reads the inference engine,
so it can tell a slow model from a busy machine.

| | mlxtop | [asitop](https://github.com/tlkh/asitop) | [nvtop](https://github.com/Syllo/nvtop) | [nvitop](https://github.com/XuehaiPan/nvitop) | [btop](https://github.com/aristocratos/btop) |
| --- | --- | --- | --- | --- | --- |
| Runs on | macOS, Linux, Windows | Apple Silicon Macs | Linux; macOS experimental | Linux, Windows | Linux, macOS, BSD |
| Watches | The machine and the inference engine | CPU, GPU, memory, power | GPUs of most vendors and their processes | NVIDIA GPUs and their processes | CPU, memory, disks, network, GPU |
| Tokens per second, queue and cache from the engine | ✓ | — | — | — | — |
| Names what slowed the model | ✓ | — | — | — | — |
| Works without sudo | ✓ | — | ✓ | ✓ | ✓ |

Those are good monitors, and mlxtop doesn't replace them for general system
work. For local inference it is the only one of these that reads the engine.

## Configuration

mlxtop works without configuration. To change the refresh rate, history length,
oMLX endpoint, alarms or warning thresholds, press `4` for **Settings**: changes
apply at once and are saved to `~/.config/mlxtop/config.json`. You can also edit
that file by hand:

```json
{
  "interval": 2,
  "omx": { "host": "127.0.0.1", "port": 8000 }
}
```

Every field and default is listed in the
[configuration reference](docs/USER_GUIDE.md#configuration).

## Limits

- GPU activity covers the whole system, not a single model.
- Polling is sampled, so a request that starts and finishes between two
  samples can be missed.
- mlxtop shows what changed when a model slowed down; it can't prove the
  cause. Its findings say what was measured and how, so you can judge them.
- Sessions are inferred from how each conversation's prompt grows: engines
  don't report them. After an agent compacts its context, its next request
  can be counted as a new session.
- History is kept for the current session only.

## Privacy

mlxtop reads system counters, process information and your engine's local
APIs. It doesn't track how you use it, doesn't upload anything, and by
default sends provider credentials only to endpoints on your own machine. Its local
diagnostic log never contains prompts, model output or API keys. It goes to
the internet only when you run `mlxtop update`, which downloads a release from
GitHub and checks its SHA-256; it never checks for updates by itself, and
`serve` listens on loopback only. See
[data sources and privacy](docs/USER_GUIDE.md#data-sources-and-privacy) and the
[security policy](SECURITY.md).

## Contributing

Bug reports, documentation fixes and new engine adapters are welcome. Please
read [CONTRIBUTING.md](CONTRIBUTING.md) first, and open an issue before starting
a large change. When you [report a bug](https://github.com/maximpri/mlxtop/issues),
include the output of `mlxtop --version` and `mlxtop doctor`, plus your OS and
engine.

mlxtop was developed with the Duet coding agent.

## Credits

External contributions are credited here, with thanks.

- [Samuel Reed](https://github.com/STRML) (@STRML) — the mlx-serve runtime
  support, per-request decode speeds, prefill progress with time left, sushi
  gauge support, the Journal recording overhaul, and runtimes on this
  machine's own LAN or Thunderbolt addresses counted as local (#15, #37, #38,
  #43, #44, #65).
- David ([@sandbranch](https://github.com/sandbranch)) — AMD GPU monitoring on
  Linux from amdgpu sysfs, and live llama.cpp generation rate and slot
  readings (#40, #41, #42).
- Minoru Mizutani ([@mmizutani](https://github.com/mmizutani)) — the TensorFold
  runtime support (#45).
- Sumit Chaudhary ([@EduardoSaverin](https://github.com/EduardoSaverin)) — the
  configuration file support (#1).
- Prashant ([@prashant11235](https://github.com/prashant11235)) — Linux
  monitoring via nvidia-smi (#2).

## License

[MIT](LICENSE). Dependencies keep their [own licenses](THIRD_PARTY_NOTICES.md).
mlxtop is an independent project and isn't affiliated with Apple.
