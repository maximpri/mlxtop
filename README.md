<div align="center">

# mlxtop

**top for your local LLM**

See why inference slows down, where your agent waits and which settings fit your workload.

**[17 engines](#supported-inference-engines) · macOS, Linux and Windows**

[![Release](https://img.shields.io/github/v/release/maximpri/mlxtop?color=blue)](https://github.com/maximpri/mlxtop/releases/latest)
[![CI](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml/badge.svg)](https://github.com/maximpri/mlxtop/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

[**Quick start**](#quick-start) · [Ollama & LM Studio](#proxy-mode) · [Advisor](#advisor) · [Download](https://github.com/maximpri/mlxtop/releases/latest) · [Guide](docs/USER_GUIDE.md)

[![Watch the full-size 1080p demo. Throughput falls on a four-GPU server as the host starts swapping.](assets/demo/mlxtop-demo.gif)](https://maximpri.github.io/mlxtop/mlxtop-demo.mp4 "Watch the full-size demo (1080p)")

</div>

## Quick start

### macOS

```sh
brew install maximpri/tap/mlxtop
```

### Linux

For updates through your package manager, add the **signed mlxtop repository** once.

[Ubuntu / Debian](docs/linux-install.md#ubuntu-and-debian) · [Fedora / RHEL](docs/linux-install.md#fedora-and-rhel) · [openSUSE](docs/linux-install.md#opensuse) · [Arch](docs/linux-install.md#arch-linux) · [Alpine](docs/linux-install.md#alpine) · [Gentoo](docs/linux-install.md#gentoo) · [AppImage](docs/linux-install.md#appimage) · [Nix](docs/linux-install.md#nix)

Or install for your user without sudo.

```sh
curl -fsSL https://raw.githubusercontent.com/maximpri/mlxtop/main/scripts/install.sh | sh
```

### Windows

Run in PowerShell, then open a new terminal.

```powershell
irm https://raw.githubusercontent.com/maximpri/mlxtop/main/scripts/install.ps1 | iex
```

### First run

Run `mlxtop` or [try it without a model](#run-the-demo).

Send a prompt to your server. **Overview** shows token rates alongside GPU
load, memory pressure and paging. For per-request readings in **Ollama** or
**LM Studio**, [start the proxy](#proxy-mode).

If you see `Host monitoring only`, press `d` or run `mlxtop doctor`.
Press `?` for [controls](docs/USER_GUIDE.md#controls) or `q` to quit.

## Why did generation slow down?

In the [four-GPU demo](#run-the-demo), generation drops from **186.7 to 73.7 tok/s**.
The busiest GPU falls from 95% to 52%. All four cards have free VRAM,
but the host starts writing **256 MiB/s** to swap.

![Overview flags critical memory pressure at 122 of 128 GiB of RAM. Each GPU uses 8.9 GiB of VRAM.](assets/demo/overview.png)

Press `b` to rank bottlenecks or `i` to compare two moments.
[Find what slowed down a request](docs/slow-local-llm.md).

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

<details>
<summary>When to use mlxtop, nvtop, btop or another inference monitor</summary>

| If you want to… | Try |
| --- | --- |
| Trace a slow answer across token rates, queue depth and memory, then compare settings | **mlxtop** |
| Check GPU utilization, memory and processes across GPU vendors | [nvtop](https://github.com/Syllo/nvtop) |
| Monitor CPU, memory, disks, network and processes | [btop](https://github.com/aristocratos/btop) |
| Track GPU energy per token | [llmtop](https://github.com/ProgrammerPeasant/llmtop) |
| Follow llama.cpp slots and throughput | [llamastat](https://github.com/bryanvine/llamastat) |

</details>

## Advisor

Press `4` to compare context length, parallel slots and KV cache precision.
Advisor ranks plans against recent requests without changing your server.

In the demo, one slot covers **2 of 32** busy samples. Four slots cover **all 32**
at the same 32K context and FP8 precision, using an estimated 5.8 GiB more memory.

![Advisor compares four plans. Moving from one to four slots leaves 99.2 GiB of estimated headroom, down from 105.0 GiB.](assets/demo/advisor.png)

Press `f` for [workload fit](docs/USER_GUIDE.md#workload-fit), then Enter
to inspect the first sample that exceeded a plan’s limits.

<details>
<summary>Benchmark plans and track later sessions</summary>

Start two to four local OpenAI-compatible endpoints with identical model
weights. Label each port with its actual context length, slot count and KV format.

```sh
mlxtop compare ollama qwen3 11434@16384x2/Q8_0 11435@32768x4/Q8_0
```

The command sends synthetic requests to each endpoint. To use time to first
visible output from later sessions to break ties, run the proxy with
`--learn-plan CONTEXTxSLOTS/KV`.
[How comparisons and learning work](docs/USER_GUIDE.md#verify-and-learn-from-a-comparison)

</details>

## Proxy mode

Keep `mlxtop` open. Start **one** proxy in a second terminal, then route your
client through it. Direct requests bypass the proxy.

### Ollama

With Ollama running on port `11434`, start the proxy.

```sh
mlxtop proxy ollama
```

In another shell on macOS or Linux, substitute a model from `ollama list`.

```sh
OLLAMA_HOST=127.0.0.1:10064 ollama run llama3
```

### LM Studio

[Start the local server](https://lmstudio.ai/docs/developer/core/server) on
port `1234`, load a model and run the proxy.

```sh
mlxtop proxy lmstudio
```

In your [OpenAI-compatible client](https://lmstudio.ai/docs/developer/openai-compat),
set the base URL to `http://127.0.0.1:10064/v1` and send a prompt.
Restore the original URL before stopping the proxy.

### Where did the agent wait?

Press `4` to [inspect the last turn](docs/USER_GUIDE.md#agent-turns-in-advisor).
In this example with two synthetic requests, the prompt doubled to 8,192 tokens.
The first reasoning token arrived at 315 ms. The first visible text took 1,767 ms.

![Advisor shows a 4,096-token increase, 4,096 uncached tokens, 80 reasoning tokens and 730 ms of client-reported tool time.](assets/demo/agent-turn.png)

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

See the [proxy guide](docs/USER_GUIDE.md#live-readings-through-mlxtop-proxy)
or [report usage from a client](docs/USER_GUIDE.md#request-token-telemetry).

</details>

## Install

[Download a release](https://github.com/maximpri/mlxtop/releases/latest) or use an [install script](#install-scripts).

### Platforms

| System | Package | GPU |
| --- | --- | --- |
| macOS 11+ (Apple silicon) | Unsigned DMG or tarball | Apple |
| Linux (x86_64, ARM64) | [Linux packages and AppImage](docs/linux-install.md) or tarball | NVIDIA, AMD |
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

The [Linux](#linux) and [Windows](#windows) scripts above install without administrator
privileges. The [shell installer](scripts/install.sh) also works on macOS.

<details>
<summary>Checksums, updates and source builds</summary>

The shell script installs `mlxtop` in `~/.local/bin`. Both scripts check
the SHA-256 checksum published with the release. This detects corruption
but provides no independent signature.

To update a Homebrew install, run `brew upgrade maximpri/tap/mlxtop`.
For Linux packages, use your [package manager](docs/linux-install.md).
For script installs, run `mlxtop update` for the latest stable release or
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

## Export and integrations

Run `mlxtop --once` for a text report over SSH.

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

[Configuration reference](docs/USER_GUIDE.md#configuration) · [CLI options](docs/USER_GUIDE.md#command-line-options) · [Chart guide](docs/USER_GUIDE.md#what-it-shows)

## Run the demo

Run the four-GPU example on any supported platform. It uses sample data
and needs no model, server or NVIDIA hardware.

```sh
mlxtop --simulate-nvidia 2x5090,1x6000,1xh100 --simulate-platform linux --simulate-at 12
```

Watch what happens when swap writes stop. The same three requests are
generating at both samples. RAM use stays at 122 GiB and swap holds 2 GiB.

| Reading | Sample 31 | Sample 32 |
| --- | ---: | ---: |
| Generation | 110.5 tok/s | 200.9 tok/s |
| Busiest GPU | 52% | 96% |
| Swap out | 256 MiB/s | 0 B/s |

Press `,` to step back, `.` to advance and Space to resume.
Press `4` then `f` to [compare plans](#advisor).

For an Apple silicon example, run `mlxtop --simulate-mac m4max 64`.
For the Windows dashboard, replace `linux` with `windows` in the command above.

[Mac profiles](docs/USER_GUIDE.md#simulate-a-mac) · [NVIDIA profiles](docs/USER_GUIDE.md#simulate-nvidia-gpus-on-a-mac) · [CI checks](CONTRIBUTING.md#simulation-acceptance-tests)

## Privacy and limits

- mlxtop reads system counters and your engine's API. It sends no usage analytics.
- The proxy and metrics server listen on loopback only. The proxy saves model names, counts and timings locally. It never logs prompt or response bodies.
- Short requests can fall between samples. Concurrent requests share device readings, so a spike alone cannot establish the cause of a [slowdown](docs/USER_GUIDE.md#slowdowns).

[Changelog](CHANGELOG.md) · [Data sources and privacy](docs/USER_GUIDE.md#data-sources-and-privacy) · [Report a security issue](SECURITY.md)

## Contributing

[Report a bug](https://github.com/maximpri/mlxtop/issues/new?template=bug_report.md)
with your OS, engine, `mlxtop --version` and redacted `mlxtop doctor` output.
For documentation fixes or new engine adapters, start with the
[contributing guide](CONTRIBUTING.md). Open an issue before starting a large change.

## Credits

mlxtop was developed with the [Declass](https://github.com/maximpri/declass) coding agent.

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
