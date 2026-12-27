# From a slow answer to a capacity decision

This review covers public documentation for 31 projects and tools in six
groups. The question was what a person with a running local model could
learn without changing servers, retaining prompt text or deliberately
sending more load. This is a feature review, not a head-to-head speed test.
Private tools, undocumented capabilities and projects outside this sample
may offer similar workflows.

## Closest alternatives

| Area | What is already available | Design consequence for mlxtop |
| --- | --- | --- |
| Local inference terminals | [ProgrammerPeasant/llmtop](https://github.com/ProgrammerPeasant/llmtop) relates GPU energy to tokens. [juliantsu/llmtop](https://github.com/juliantsu/llmtop) covers slot state and history. [llamastat](https://github.com/bryanvine/llamastat) shows the work and context in each llama.cpp slot. [llm-visuals](https://github.com/DingoOz/llm-visuals) includes logged-session replay, speculative decoding and routing detail. | A history chart or replay command alone is common. Link a warning to the original poll, preserve a reference and let the operator test a different plan against the same run. |
| Server and cluster monitors | [mjacobs/llmtop](https://github.com/mjacobs/llmtop) combines local and remote GPUs. [InfraWhisperer/llmtop](https://github.com/InfraWhisperer/llmtop) targets clusters. [EngineMetrics](https://github.com/0rand/EngineMetrics) targets vLLM and TensorFold. [vllm-monitor](https://github.com/Subterra-Technologies/vllm-monitor) puts service and GPU data together. [vllm-mlx-dashboard](https://github.com/janhilgard/vllm-mlx-dashboard) offers a browser dashboard. | Separate remote engines from local host measurements. A local GPU reading cannot explain another machine's slowdown. |
| Engine-specific visibility | [oMLX](https://github.com/jundot/omlx) manages batching and SSD caching. [vLLM](https://docs.vllm.ai/en/latest/usage/metrics/) exposes service metrics. [ollama-monitoring](https://github.com/creatidy/ollama-monitoring) uses journal telemetry. [ollama-token-monitor](https://github.com/TiniLLM/ollama-token-monitor) pairs output rates with CPU and thread data. | Trust direct counters. Keep measured preemptions distinct from occupancy, and time to first token separate from generation rate. |
| Hardware monitoring | [asitop](https://github.com/tlkh/asitop), [macmon](https://github.com/vladkens/macmon), [mactop](https://github.com/metaspartan/mactop) and [actop](https://github.com/binlecode/actop) cover Apple silicon. [gptop](https://github.com/evilsocket/gptop) spans Apple and NVIDIA. [btop](https://github.com/aristocratos/btop), [nvtop](https://github.com/Syllo/nvtop), [nvitop](https://github.com/XuehaiPan/nvitop) and [DCGM Exporter](https://github.com/NVIDIA/dcgm-exporter) cover broader resource, process and GPU telemetry. | Prefer measured sensor readings, preserve gaps, and show which measurements changed at the same time as throughput. Keep per-GPU allocation constraints visible when estimating capacity. |
| Model selection and sizing | [llmfit](https://github.com/AlexsJones/llmfit), [llmsizer](https://github.com/onepunk/llmsizer) and [Paddock](https://github.com/MaximeDeconinck/paddock) help select a model for the hardware. [LLM Capacity Planner](https://github.com/nemmusu/llm-capacity-planner), [SelfHostLLM](https://github.com/erans/selfhostllm) and [inference-calc](https://github.com/RadmirAmir/inference-calc) estimate capacity and concurrency. | Start with the model in memory. Preserve the weight choice and score context, slots and KV against simultaneous demand seen on the host. |
| Simulation, optimization and benchmarking | [Vidur](https://github.com/microsoft/vidur) simulates serving using workload traces. [AIConfigurator](https://github.com/ai-dynamo/aiconfigurator) optimizes deployment options offline. [AIPerf](https://github.com/ai-dynamo/aiperf) supports deterministic workload replay. | Give the operator a lightweight capacity check before a load test. Memory coverage cannot predict future TTFT, sustained throughput or quality. |

## What to try

From the repository root, run the following in a terminal.

```sh
cargo run --locked -- replay src/tests/fixtures/splash_five_sessions_2026-12-07.rec --inspect
```

1. Start on a first-token wait. Press `f` to compare possible allocations
   using the recorded host and loaded model. The selected preview starts
   with one slot. A row can cover the observed sizes while reserving too
   much memory. Check both coverage and margin.
2. On the selected row, press Enter. The cursor jumps to the first reading
   that needs more than one running slot, at 03:35:11. Inspect the queue
   and GPU at that time. Space pins it for comparison.
3. Reopen `f`, choose a row covering all 34 sized readings and press Enter.
   It jumps to the longest observed request at 03:36:00. The peak length
   and peak number of simultaneous requests occurred at different times.
4. With a live model, start from `4`, adjust the simulated parameters and
   press `f`. Repeat the comparison without changing the running service.

The combination worth keeping is **a reversible path from diagnosis through
workload sizing to the exact observation that breaks a plan**. I found no
equivalent end-to-end shortcut in the reviewed documentation. That observation
does not establish exclusivity. The [detector experiment](DETECTION_RESEARCH.md)
and [workload tests](../src/tests/workload.rs) provide repeatable checks.

## Boundaries

A plan is a full-reservation memory estimate. A paged allocator can reserve
less through on-demand allocation and sharing, as illustrated by
[PagedAttention](https://arxiv.org/abs/2309.06180). Device placement,
pool fragmentation, temporary buffers, unsupported KV formats and other
processes can reduce practical capacity. A sample counts once even if it
contains four simultaneous requests. The denominator excludes unobserved
work. Compare a plan on the actual server before relying on it.
