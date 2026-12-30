<div align="center">

# mlxtop

**top for your local LLM**

Track token rates, GPU load and memory pressure in your terminal.

**[17 engines](#supported-inference-engines) · macOS, Linux and Windows**

[![Release](https://img.shields.io/github/v/release/maximpri/mlxtop?color=blue)](https://github.com/maximpri/mlxtop/releases/latest)
[![CI](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml/badge.svg)](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

[**Quick start**](#quick-start) · [Download](https://github.com/maximpri/mlxtop/releases/latest) · [Engines](#supported-inference-engines) · [Docs](docs/USER_GUIDE.md)

[![Watch the demo. Throughput falls on a four-GPU server as the host starts swapping.](assets/demo/mlxtop-demo.gif)](assets/demo/mlxtop-demo.mp4)

</div>

## Quick start

**macOS and Linux** · Homebrew

```sh
brew install maximpri/tap/mlxtop
mlxtop
```

[Windows](#install-scripts) · [Other installs](#install) · [Run the demo](#run-the-demo)

Send a prompt to your server. **Overview** shows how long it waits, how
fast the model reads it and how many tokens per second it generates.
Readings vary by [engine](#supported-inference-engines).

| Check | Where to look |
| --- | --- |
| Slowdowns | `b` ranks bottlenecks. `i` opens [history](docs/USER_GUIDE.md#inspect-history). |
| Time to first token | **Requests** separates [queue time](docs/USER_GUIDE.md#time-lost-before-the-first-token) from prompt processing. |
| Prompt reuse | **KV cache** shows the cached share of each prompt. |
| GPU imbalance | Press `g`, then `[` or `]` to switch cards. |
| Model fit | Press `4` to compare settings in [Advisor](#advisor). |

Press `?` for [help](docs/USER_GUIDE.md#controls) or `q` to quit.
If you see `Host monitoring only`, press `d` or run `mlxtop doctor` to check the connection.

## Install

[Download a release](https://github.com/maximpri/mlxtop/releases/latest) or use an [install script](#install-scripts).

### Platforms

| System | Package | GPU |
| --- | --- | --- |
| macOS 11+ (Apple silicon) | Unsigned DMG or tarball | Apple |
| Linux (x86_64, ARM64) | Static binary in a tarball | NVIDIA, AMD |
| Windows (x86_64) | ZIP | NVIDIA |

Charts need a 72×22 terminal. Smaller windows show a [compact summary](docs/USER_GUIDE.md#small-terminals).

<details>
<summary>Memory and GPU readings by platform</summary>

- **macOS** reports native memory pressure, compression and paging.
- **Linux** reports available memory, pressure stalls and paging.
- **Windows** reports commit charge and working-set growth.

GPU load covers the whole device. mlxtop reads NVIDIA cards through
`nvidia-smi` and AMD cards through `amdgpu`. A dash means a reading is unavailable.
[Check missing sensors](docs/USER_GUIDE.md#platform-workarounds).

</details>

### Install scripts

Both scripts install without administrator privileges.

**macOS and Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/maximpri/mlxtop/main/scripts/install.sh | sh
```

**Windows PowerShell**

```powershell
irm https://raw.githubusercontent.com/maximpri/mlxtop/main/scripts/install.ps1 | iex
```

<details>
<summary>Checksums, updates and source builds</summary>

The shell script installs `mlxtop` in `~/.local/bin`. Both scripts check
the SHA-256 checksum published with the release. This detects corruption
but provides no independent signature.

To update a Homebrew install, run `brew upgrade maximpri/tap/mlxtop`.
Otherwise, run `mlxtop update` for the latest stable release or
`mlxtop update --rc` to include release candidates.
If you're on [3.3.0](CHANGELOG.md#updating-from-330-with-mlxtop-update), use
Homebrew or the install script to upgrade.

To build from source, use Rust 1.88 or newer.

```sh
git clone https://github.com/maximpri/mlxtop.git
cd mlxtop
cargo install --path . --locked
```

</details>

## Supported inference engines

mlxtop detects local servers and monitors one at a time. Press `5` to switch
engines or [connect to a remote server](docs/USER_GUIDE.md#provider-endpoints).

| Token rate | Engines |
| --- | --- |
| Live | llama.cpp, vLLM, SGLang, oMLX, Splash, mlx-serve (sushi), TensorFold, Strata, Basalt |
| [Live through the proxy](#proxy-mode) | Ollama, LM Studio, MLX-LM, LocalAI, Jan, GPT4All, Magnitude |
| Last request | KoboldCpp |

<details>
<summary>Queue, cache, memory and timing support by engine</summary>

Some engines report a single rate for the whole server. The proxy measures
individual requests routed through it. Only the engine can report how
many are waiting in its queue.

| Engine | Additional readings |
| --- | --- |
| [Ollama](https://github.com/ollama/ollama) | Loaded models, memory, placement, quantization and context size. Queue, cache and timings with `/metrics`. |
| [LM Studio](https://lmstudio.ai) | Loaded instances, context size, quantization and parallel requests. Native chat via the proxy. |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | Active slots and decode batches. Enable `--metrics` for queue and cache readings. |
| [vLLM](https://github.com/vllm-project/vllm) | KV cache occupancy, preemptions, draft tokens per pass and latency percentiles. |
| [SGLang](https://github.com/sgl-project/sglang) | Start with `--enable-metrics` for prefill speed, draft acceptance, latency, free KV cache and retractions. |
| [oMLX](https://github.com/jundot/omlx) | Memory and per-request prefill progress, including [oMLX with Splash](docs/USER_GUIDE.md#omlx-serving-through-splash). |
| [MLX-LM](https://github.com/ml-explore/mlx-lm), [LocalAI](https://github.com/mudler/LocalAI), [Jan](https://github.com/janhq/jan), [GPT4All](https://github.com/nomic-ai/gpt4all), [Magnitude](https://github.com/magnitudedev/magnitude) | Model catalog and per-request statistics via the proxy. |
| [KoboldCpp](https://github.com/LostRuins/koboldcpp) | Model name, queue and token counts for the last request. |
| [Splash](https://github.com/incoai/splash) | Memory, per-request speed, timed prefill, draft acceptance, latency, SSD cache and decode batches. |
| [mlx-serve](https://github.com/ddalcu/mlx-serve), [sushi](https://github.com/beamivalice/sushi) | Memory, request speeds and latency percentiles. Enable `--metrics` on mlx-serve. |
| [TensorFold](https://github.com/ashhart/TensorFold) | Memory, draft tokens per pass, preemptions, refusals and latency. |
| [Strata](https://github.com/niko1221/strata) | Memory, KV cache occupancy, latency, prompt size and cached share per completed request. |
| [Basalt](https://github.com/jesdga95/basalt) | Memory, latency, spilled experts, model state and finished requests when available. |

Press `v` for [server timings](docs/USER_GUIDE.md#serving-statistics) where available.

</details>

## Advisor

Press `4` to compare context length, parallel slots and KV cache precision.
Advisor ranks plans against recent requests without changing your server.

In the [four-GPU demo](#run-the-demo), a 32K context fits every request individually.
Four slots handle the overlap. With FP8 cache, that takes an estimated
5.8 GiB more than one slot.

| Slots | Busy samples covered | Estimated free memory |
| ---: | ---: | ---: |
| 1 | 2 of 32 | 105.0 GiB |
| 4 | 32 of 32 | 99.2 GiB |

Press `f` for [workload fit](docs/USER_GUIDE.md#workload-fit), then Enter
to inspect the first sample that exceeded a plan’s limits.

<details>
<summary>Benchmark plans and track later sessions</summary>

Start two to four local OpenAI-compatible endpoints with identical model
weights. Label each port with its actual context length, slot count and KV format.

```sh
mlxtop compare ollama qwen3 11434@16384x2/Q8_0 11435@32768x4/Q8_0
```

The command sends synthetic requests to those endpoints. To use first-output
timings from later sessions to break ties, run the proxy with
`--learn-plan CONTEXTxSLOTS/KV`.
[How comparisons and learning work](docs/USER_GUIDE.md#verify-and-learn-from-a-comparison)

</details>

## Proxy mode

To track individual Ollama requests, start the proxy in a second terminal.

```sh
mlxtop proxy ollama
```

Point an OpenAI-compatible client at `http://127.0.0.1:10064/v1`.
For the Ollama CLI on macOS or Linux, replace `llama3` with an installed model.

```sh
OLLAMA_HOST=127.0.0.1:10064 ollama run llama3
```

In mlxtop, press `4` to [inspect the last agent turn](docs/USER_GUIDE.md#agent-turns-in-advisor).
Compare prompt growth, uncached tokens, reasoning and time to first visible
output. Tool time appears when the engine or client reports it.

<details>
<summary>Proxy commands and default ports</summary>

| Command | Default destination |
| --- | --- |
| `mlxtop proxy ollama` | `127.0.0.1:11434` |
| `mlxtop proxy lmstudio` | `127.0.0.1:1234` |
| `mlxtop proxy mlx-lm` | `127.0.0.1:8080` |
| `mlxtop proxy localai` | `127.0.0.1:8080` |
| `mlxtop proxy jan` | `127.0.0.1:1337` |
| `mlxtop proxy gpt4all` | `127.0.0.1:4891` |
| `mlxtop proxy magnitude` | `127.0.0.1:10100` |

If your engine listens elsewhere, add `--to http://HOST:PORT`. To run a
second proxy for a second engine, give it its own port with
`--listen 127.0.0.1:PORT`.

Switch your client back to the engine’s port before stopping the proxy.
See the [proxy guide](docs/USER_GUIDE.md#live-readings-through-mlxtop-proxy)
or [report usage from a client](docs/USER_GUIDE.md#request-token-telemetry).

</details>

## Export and integrations

Run `mlxtop --once` for a text report over SSH. This excerpt comes from
sample 24 of the [demo](#run-the-demo).

```text
SIGNAL       MEMORY BOTTLENECK · CRITICAL
PRESSURE     critical
MEMORY       122.0 / 128.0 GiB · swap used 256.0 MiB
PAGING       256.0 MiB / 8.0 GiB · 3% used · in 0 B/s · out 256.0 MiB/s
```

| Command | Output |
| --- | --- |
| `mlxtop --once --json` | One [JSON snapshot](docs/USER_GUIDE.md#json-output) |
| `mlxtop stream` | One JSON line per sample |
| `mlxtop serve` | [Prometheus metrics](docs/USER_GUIDE.md#prometheus-endpoint), `/snapshot` and `/health` on `127.0.0.1:10063` |
| `mlxtop --record run.jsonl` | A recording of the current run |
| `mlxtop replay run.jsonl --inspect` | An interactive timeline for offline analysis |

## Configuration

Press `5` to change the engine, server address, theme or layout.
Changes apply immediately and persist in `~/.config/mlxtop/config.json`.

[Configuration reference](docs/USER_GUIDE.md#configuration) · [CLI options](docs/USER_GUIDE.md#command-line-options) · [Chart guide](docs/USER_GUIDE.md#what-it-shows) · [Compare monitors](docs/COMPARISON.md)

## Run the demo

Run the four-GPU example on any supported platform. It uses sample data
and needs no model, server or NVIDIA hardware.

```sh
mlxtop --simulate-nvidia 2x5090,1x6000,1xh100 --simulate-platform linux --simulate-at 12
```

When the host starts swapping, generation slows down even though every GPU still has free memory.

| Reading | Sample 23 | Sample 24 |
| --- | ---: | ---: |
| Generation | 186.7 tok/s | 73.7 tok/s |
| Busiest GPU | 95% | 52% |
| Host RAM used | 100 GiB | 122 GiB |
| Swap out | 0 B/s | 256 MiB/s |

Press `,` to step back, `.` to advance and Space to resume.
Press `4` then `f` to [compare plans](#advisor).

For an Apple silicon example, run `mlxtop --simulate-mac m4max 64`.
For the Windows dashboard, replace `linux` with `windows` in the command above.

[Mac profiles](docs/USER_GUIDE.md#simulate-a-mac) · [NVIDIA profiles](docs/USER_GUIDE.md#simulate-nvidia-gpus-on-a-mac) · [CI checks](CONTRIBUTING.md#simulation-acceptance-tests)

## What's new in 3.12.0

Overview now shows [load history for each GPU](docs/USER_GUIDE.md#generation-prefill-and-gpu).
Advisor compares plans automatically and shows [where an agent spent time](docs/USER_GUIDE.md#agent-turns-in-advisor).
[Read the changelog](CHANGELOG.md#3120--2026-12-29)

## Privacy and limits

- mlxtop reads system counters and your engine's API. It sends no usage analytics.
- The proxy forwards prompts and responses to the engine without logging their contents. The proxy and metrics server listen on loopback only.
- Short requests can fall between samples. Concurrent requests share device readings, so a spike alone cannot establish the cause of a [slowdown](docs/USER_GUIDE.md#slowdowns).

[Data sources and privacy](docs/USER_GUIDE.md#data-sources-and-privacy) · [Report a security issue](SECURITY.md)

## Contributing

[Report a bug](https://github.com/maximpri/mlxtop/issues/new?template=bug_report.md)
with your OS, engine, `mlxtop --version` and redacted `mlxtop doctor` output.
For documentation fixes or new engine adapters, start with the
[contributing guide](CONTRIBUTING.md). Open an issue before starting a large change.

## Credits

mlxtop was developed with the Duet coding agent.

| Contributor | Contribution |
| --- | --- |
| [Samuel Reed (@STRML)](https://github.com/STRML) | mlx-serve, per-request speeds, prefill progress and ETA, sushi gauges, Journal recording and local network detection (#15, #37, #38, #43, #44, #65) |
| [David (@sandbranch)](https://github.com/sandbranch) | Linux AMD GPU monitoring and live llama.cpp generation rates and slots (#40, #41, #42) |
| [Minoru Mizutani (@mmizutani)](https://github.com/mmizutani) | TensorFold support (#45) |
| [Sumit Chaudhary (@EduardoSaverin)](https://github.com/EduardoSaverin) | Configuration files (#1) |
| [Prashant (@prashant11235)](https://github.com/prashant11235) | Linux monitoring via `nvidia-smi` (#2) |

## License

[MIT](LICENSE). Dependencies keep their [own licenses](THIRD_PARTY_NOTICES.md).
mlxtop is an independent project and isn't affiliated with Apple.

[Back to top](#mlxtop)
