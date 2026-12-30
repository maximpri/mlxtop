# Why is my local LLM slow?

[Install mlxtop](../README.md#quick-start) and send a prompt that usually
feels slow. Press `b` to see the biggest delays in this session. Pick the
symptom that matches what you saw.

| Symptom | Check first |
| --- | --- |
| [Long wait before the answer starts](#slow-first-token) | Queue, prompt size, prefill and prefix reuse |
| [Tokens arrive slowly](#slow-generation) | Per-request speed, GPU load, paging and other active requests |
| [An agent pauses between steps](#slow-agent-turns) | Reasoning, tool results and time to first visible output |

## Slow first token

In **Requests**, check how many requests are queued and how many are
reading prompts. If the queue grows, repeat the request with other
clients paused. If the delay disappears, press `4` to compare how many
parallel slots your recent workload needs.

With an empty queue, look at **Prefill** and **KV cache**. Repeat the
same long prompt twice, then try a version with the changing part at the
end. Check whether more of the prefix was reused and whether the wait
fell. Keep the model loaded for both runs so startup time stays out of
the comparison.

Engine support varies. Press `v` for [server timings](USER_GUIDE.md#serving-statistics).
A proxy sees the wait until the first output. Only the server can tell
you how much of it was spent in its queue.

## Slow generation

Check whether **Generation** shows the server total or the rate per
answer. Two answers can each slow down while the server produces more
tokens per second overall. Retry with one active request.

To see a different cause, run this example on any supported platform.
It needs no model or GPU.

```sh
mlxtop --simulate-nvidia 2x5090,1x6000,1xh100 --simulate-platform linux --simulate-at 24 --once
```

```text
SIGNAL       MEMORY BOTTLENECK · CRITICAL
PRESSURE     critical
MEMORY       122.0 / 128.0 GiB · swap used 256.0 MiB
PAGING       256.0 MiB / 8.0 GiB · 3% used · in 0 B/s · out 256.0 MiB/s
```

Change `24` to `23` and run it again. One second earlier, generation was
186.7 tok/s and swap was idle. At sample 24 generation falls to 73.7 tok/s,
even though every card still has spare VRAM. Host RAM and GPU memory are
separate on this server. A third request also starts prefill at sample 24.

For a closer comparison, try samples `31` and `32`. The same three requests
are generating, prefill is idle and 2 GiB stays in swap. When writes stop,
throughput rises from 110.5 to 200.9 tok/s. This is why the dashboard
shows both the amount in swap and the rate of traffic.

On a live system, press `i` and pin an earlier sample with Space.
Look for a rise in paging when the rate drops. Close a memory-heavy
application you can spare and repeat the same request. Check whether
paging subsides **and** throughput recovers. A single coincident spike
is weak evidence while other workloads are running.

[Inspect history](USER_GUIDE.md#inspect-history) · [Windows and Linux counter limits](USER_GUIDE.md#platform-workarounds)

## Slow agent turns

Connect [Ollama or LM Studio through the proxy](../README.md#proxy-mode).
Send two turns in the same conversation. Press `4` after the second turn.

- **Input grew and most tokens were uncached.** Trim a large tool result
  or keep repeated instructions together at the start. Compare uncached
  input and time to first output.
- **First output was fast but visible output came later.** Check reasoning
  tokens. If the model supports a reasoning budget, try a smaller one and
  check answer quality.
- **Tool time dominates.** Check that tool's duration in the client.
  A dash means the timing was unavailable. [Report tool time](USER_GUIDE.md#agent-turns-in-advisor)
  to distinguish execution from the model requesting a tool.

## Did the change help?

Keep the model, prompt, cache state and number of clients comparable.
Change one setting at a time. Check the same delay across several runs,
then check the answers. Advisor's [workload fit](USER_GUIDE.md#workload-fit)
estimates capacity. To measure latency across two configured servers,
[benchmark the plans](USER_GUIDE.md#verify-and-learn-from-a-comparison).
