<div align="center">

# mlxtop

**See why your local LLM is slow.**

The `top` for local inference: memory, paging and the GPU next to the engine's
own tokens per second, and one line that says what is holding the model back.
Ollama, LM Studio, llama.cpp, vLLM, MLX and more, 17 engines on macOS, Linux
and Windows.

[![Release](https://img.shields.io/github/v/release/maximpri/mlxtop?color=blue)](https://github.com/maximpri/mlxtop/releases/latest)
[![CI](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml/badge.svg)](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey)

[![mlxtop on a real server: five sessions send prompts at once, and mlxtop says first tokens are waiting 35 s where 8 s would do alone, and what to change](assets/demo/mlxtop-demo.gif)](assets/demo/mlxtop-demo.mp4)

<sub>A real run: five agent sessions send prompts at once to Splash serving Qwen4-35B-A3B on an M4 Max. mlxtop names the wait and what to change. [Full video (74 s)](assets/demo/mlxtop-demo.mp4)</sub>

</div>

```sh
brew install maximpri/tap/mlxtop && mlxtop
```

<div align="center">

[Install](#install) · [Quick start](#quick-start) · [Engines](#supported-inference-engines) · [Export](#export-and-integrations) · [Why mlxtop](#why-mlxtop) · [User guide](docs/USER_GUIDE.md) · [Changelog](CHANGELOG.md)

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
Press `b` to see what slowed the server down, ranked by the time it cost,
with one fix for each.

**Whether a model fits.** The memory panel shows how many GiB are left for
models before the OS starts to swap. If a model is too big and is read from
disk while it answers, mlxtop says so.

**Why the first token is late.** Every session has a row that shows what it
is doing (answering, reading its prompt or waiting) and how large its
context is. A request that waits ten seconds for its first token appears in
the top line.

**Whether the GPU is the limit.** mlxtop shows GPU load on every platform.
On Apple silicon it also shows the GPU's power and clock speed, without
sudo. `clock held` means the GPU is busy but running below its top speed.

**What happens when agents share a model.** Each session gets its own row,
its speed and its last ten minutes. Sharing a model makes answers slower,
and mlxtop doesn't report that as a fault. With Splash it tells a coding
agent from the subagents it starts: `1 agent · 4 subagents`.

### New in 3.7

- **Qwen4-35B-A3B**: its 20 GiB n-gram table, streamed from SSD, gets its own
  lane on the runtime disk chart and is never taken for weights read from disk
  or a model that doesn't fit.
- **What a token reads, from the GGUF header**: bytes per pass, active
  parameters and bits per weight for Splash and llama.cpp models (Qwen4: 2.9 GiB
  a pass, 3.3B of 56.4B parameters).
- **Recurrent models** that lose their cache are told to keep the prompt's
  earlier text unchanged, not to give the cache more memory.
- **The runtime's port is found from its process** (3.7.1), so a server on a
  port other than its default is monitored without configuration.
- **Bars in place of figures** (3.7.1): each Journal request row draws its
  cached share and where its time went; the KV cache chart grades a prompt
  as a whole; Processes charts the runtime's footprint.

### New in 3.6

- **`b`: what limits this server**, ranked by the time each limit cost, with
  one thing to change for each.
- **Several sessions at once**, each with its own row, and agents told from
  their subagents (3.6.1).
- **Apple GPU power and clock without sudo**, charted under GPU load.
- **Fewer false alarms**: lasting paging only, calm queues until a first token
  actually waits (3.6.1).
- **A busy server stays calm**: a GPU at 100% is not painted red, and an
  answer slowed by a prompt read beside it is said to be sharing the model,
  not a fault (3.6.2).
- **Real first-token waits named**: a request queued where the runtime does
  not list it, and a prompt read beside others set against reading it alone
  (`A 44s (≈12s alone)`), with the time lost under `b` (3.6.3).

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
download; it comes from the same release, so it is not a signature. Linux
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
your engine, send it a prompt, and watch Overview while it answers. The
charts need a terminal of at least 72×22; smaller, mlxtop shows a
[digest](docs/USER_GUIDE.md#small-terminals) instead: the verdict, the speeds,
a line per session, memory, the GPU and the cache.

![mlxtop 3.6 Overview: memory room for models, KV cache and runtime disk, an agent session answering, generation, GPU load and GPU power](docs/screenshots/overview-3.6.png)

Not seeing tokens per second? Run `mlxtop doctor`, or press `d` in the
dashboard: it lists what your engine reports and how to turn on the rest.

| View | What it shows |
| --- | --- |
| **1 · Overview** | The verdict and the biggest limit; memory, KV cache and runtime disk, paging; prompt load, sessions and the queue; generation, prefill, GPU load and GPU power; recent events |
| **2 · Processes** | Model processes and the CPU, memory, compressed memory and page-ins each one uses |
| **3 · Journal** | Requests and resource changes since mlxtop started |
| **4 · Settings** | Every config option, edited in place and applied without a restart |

<details>
<summary>Keys</summary>

| Key | Action |
| --- | --- |
| `1`–`4` / `Tab` | Switch view |
| Arrows / click, `Enter` / double-click | Select a chart, enlarge or restore it |
| `+` `-` / wheel | Zoom chart history |
| Drag a border, `Ctrl`/`Alt`+arrows | Resize panels (saved); double-click a border resets it |
| `x` / `X` | Hide the selected dashboard / show them all |
| `L` | Reset the whole layout to the default |
| `Space` / `p` | Pause or resume sampling |
| `{` `}` | Change the refresh interval |
| `[` `]` | Select a GPU card |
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
machine's memory, paging and GPU are shown for every engine; the table is
what each engine adds.

| Engine | Speed | Queue | Cache reuse | Engine memory | Also shows |
| --- | :---: | :---: | :---: | :---: | --- |
| [Ollama](https://github.com/ollama/ollama) | after | no | after | ✓ | Loaded models, CPU/GPU placement, quantization, context size |
| [LM Studio](https://lmstudio.ai) | after | no | after | no | Loaded instances, quantization, context size, parallel requests |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | live | ✓ | ✓ | no | Active slots; queue, cache and averages need `--metrics` |
| [vLLM](https://github.com/vllm-project/vllm) | live | ✓ | ✓ | no | KV-cache room, preemptions, draft tokens per pass, first-token time |
| [SGLang](https://github.com/sgl-project/sglang) | live | ✓ | ✓ | no | KV-cache room, retractions, where the scheduler's time goes |
| [oMLX](https://github.com/jundot/omlx) | live | ✓ | ✓ | ✓ | Requests with prefill progress; follows oMLX serving through Splash |
| [MLX-LM](https://github.com/ml-explore/mlx-lm), [LocalAI](https://github.com/mudler/LocalAI), [Jan](https://github.com/janhq/jan), [GPT4All](https://github.com/nomic-ai/gpt4all), [Magnitude](https://github.com/magnitudedev/magnitude) | after | no | after | no | Model catalogue |
| [KoboldCpp](https://github.com/LostRuins/koboldcpp) | last request | ✓ | no | no | Model name, the last request's token counts |
| [Splash](https://github.com/incoai/splash) | live | ✓ | ✓ | ✓ | Prefill progress, DFlash acceptance, first-token time, the model's quant, Engram table and loop adapter |
| [mlx-serve](https://github.com/ddalcu/mlx-serve), [sushi](https://github.com/beamivalice/sushi) | live | ✓ | ✓ | ✓ | Each running request's own speed (mlx-serve needs `--metrics`) |
| [TensorFold](https://github.com/ashhart/TensorFold) | live | ✓ | ✓ | ✓ | Draft tokens per pass, preemptions, refused requests |
| [Strata](https://github.com/niko1221/strata) | live | ✓ | ✓ | ✓ | KV-cache occupancy, first-token time |
| [Basalt](https://github.com/jesdga95/basalt) | live | ✓ | ✓ | ✓ | First-token time; loading, asleep and unloaded models |

**live** is the speed while a request runs. **after** is the speed and cached
tokens of each finished request, recorded by the
[usage recorder](docs/USER_GUIDE.md#request-token-telemetry) or the included
[Python helper](scripts/record_usage.py). mlxtop monitors one server at a
time; see [provider endpoints](docs/USER_GUIDE.md#provider-endpoints) for
ports, custom URLs and authentication, and the
[user guide](docs/USER_GUIDE.md#omlx-telemetry) for each engine's details.

## Platforms

| | macOS (Apple Silicon) | Linux (x86_64, ARM64) | Windows (x86_64) |
| --- | --- | --- | --- |
| Memory pressure | Native | `MemAvailable` and PSI | Commit charge |
| Compression | ✓ | no | no |
| Paging | ✓ | ✓ | Not available from Windows |
| GPU | Apple GPU | NVIDIA via `nvidia-smi`, AMD via amdgpu sysfs | NVIDIA via `nvidia-smi` |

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

Hardware monitors show the machine. mlxtop also reads the inference engine,
so it can tell a slow model from a busy machine.

| | mlxtop | [asitop](https://github.com/tlkh/asitop) | [nvtop](https://github.com/Syllo/nvtop) | [nvitop](https://github.com/XuehaiPan/nvitop) | [btop](https://github.com/aristocratos/btop) |
| --- | --- | --- | --- | --- | --- |
| Runs on | macOS, Linux, Windows | Apple Silicon Macs | Linux; macOS experimental | Linux, Windows | Linux, macOS, BSD |
| Watches | The machine and the inference engine | CPU, GPU, memory, power | GPUs of most vendors and their processes | NVIDIA GPUs and their processes | CPU, memory, disks, network, GPU |
| Tokens per second, queue and cache from the engine | ✓ | no | no | no | no |
| Names what slowed the model | ✓ | no | no | no | no |
| Works without sudo | ✓ | no | ✓ | ✓ | ✓ |

Those are good monitors, and mlxtop doesn't replace them for general system
work. For local inference it is the only one of these that reads the engine.

## Configuration

mlxtop works without configuration. Press `4` for **Settings**: every option
is edited in place, applied at once and saved to
`~/.config/mlxtop/config.json`. Every field and default is listed in the
[configuration reference](docs/USER_GUIDE.md#configuration).

## Limits

- GPU activity covers the whole system, not a single model.
- Polling is sampled, so a request that starts and finishes between two
  samples can be missed.
- mlxtop shows what changed when a model slowed down; it can't prove the
  cause. Its findings say what was measured and how, so you can judge them.
- Sessions are inferred from how each conversation's prompt grows: engines
  don't report them. After an agent compacts its context, its next request
  can be counted as a new session. Agents are told from subagents only with
  Splash on the same machine, whose log names each request's tool set.
- Charts and the Journal cover the current run only; the usual speeds a
  slowdown is judged against are kept across runs.

## Privacy

mlxtop reads system counters, process information and your engine's local
APIs. It doesn't track how you use it, doesn't upload anything, and by
default sends provider credentials only to endpoints on your own machine.
Its local diagnostic log never contains prompts, model output or API keys. It
goes to the internet only when you run `mlxtop update`, which downloads a
release from GitHub and checks its SHA-256; it never checks for updates by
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

## Star history

[![Star history of maximpri/mlxtop](https://api.star-history.com/svg?repos=maximpri/mlxtop&type=Date)](https://star-history.com/#maximpri/mlxtop&Date)

## License

[MIT](LICENSE). Dependencies keep their [own licenses](THIRD_PARTY_NOTICES.md).
mlxtop is an independent project and isn't affiliated with Apple.
