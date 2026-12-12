#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Append allowlisted completion counters to MLXTOP_USAGE_FILE (macOS, Linux, Windows).

Import append_usage in your client, or pipe one completed JSON response to this
script. It performs no network requests and never writes response content.
"""

import argparse
import json
import math
import os
import sys
import time
import uuid

try:
    import fcntl
except ImportError:  # Windows
    fcntl = None
    import msvcrt

PROVIDERS = {
    "tensorfold": "TensorFold", "omlx": "oMLX", "mlx-lm": "mlx-lm", "mlx_lm": "mlx-lm",
    "mlx_lm.server": "mlx-lm", "ollama": "Ollama",
    "llama.cpp": "llama.cpp", "llama-server": "llama.cpp",
    "lmstudio": "LM Studio", "lm studio": "LM Studio",
    "koboldcpp": "KoboldCpp", "localai": "LocalAI",
    "vllm": "vLLM", "sglang": "SGLang", "jan": "Jan", "gpt4all": "GPT4All",
    "llmster": "LM Studio", "mlx-serve": "mlx-serve", "mlx_serve": "mlx-serve",
    "splash": "Splash", "strata": "Strata", "basalt": "Basalt", "magnitude": "Magnitude",
}


def _count(value):
    return type(value) is int and 0 <= value < 2**64


def _identifier(value):
    if not isinstance(value, str) or not value or len(value) > 120:
        raise ValueError("Identifiers must be nonempty strings of at most 120 characters")
    if any(not ch.isprintable() for ch in value):
        raise ValueError("Identifiers must be printable")
    return value


def _rate(value, message):
    if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
        raise ValueError(message)
    return value


def usage_record(provider, response, *, request_id=None, model=None,
                 observed_at=None, ttft_ms=None):
    """Extract a completed response; callers must pass the final usage chunk."""
    provider = PROVIDERS.get(provider.lower())
    if provider is None:
        raise ValueError("Unsupported provider")
    if not isinstance(response, dict) or response.get("done") is False:
        raise ValueError("Expected a completed response")
    usage = response.get("usage") or response.get("stats") or response
    if not isinstance(usage, dict):
        raise ValueError("Missing usage counters")
    counters = {}
    for target, aliases in (
        ("prompt_tokens", ("prompt_tokens", "input_tokens", "prompt_eval_count")),
        ("completion_tokens", ("completion_tokens", "output_tokens", "total_output_tokens", "eval_count")),
    ):
        for key in aliases:
            if key in usage:
                if not _count(usage[key]):
                    raise ValueError("Token counters must be unsigned integers")
                counters[target] = usage[key]
                break
    if "prompt_tokens" not in counters:
        raise ValueError("Missing full prompt count; enable final streaming usage")
    # llama-server's timings, read whatever runtime sent them: Splash and
    # proxies send the same shape.
    supplied = response.get("timings", {})
    if not isinstance(supplied, dict):
        raise ValueError("Invalid timings")
    cached = usage.get("cached_tokens", usage.get("prompt_eval_cached_count"))
    for key in ("input_tokens_details", "prompt_tokens_details"):
        if isinstance(usage.get(key), dict):
            cached = usage[key].get("cached_tokens", cached)
    if cached is None:
        cached = supplied.get("cache_n")
    if cached is not None:
        if not _count(cached) or cached > counters["prompt_tokens"]:
            raise ValueError("Invalid cached token count")
        counters["prompt_tokens_details"] = {"cached_tokens": cached}
    now = int(time.time())
    timestamp = now if observed_at is None else observed_at
    if not _count(timestamp) or timestamp > now:
        raise ValueError("Completion time must be Unix seconds, not in the future")
    record = {"provider": provider,
              "request_id": _identifier(str(uuid.uuid4()) if request_id is None else request_id),
              "observed_at": timestamp, "usage": counters}
    model = model if model is not None else response.get("model", response.get("model_instance_id"))
    if model is not None:
        record["model"] = _identifier(model)
    timings = {}
    speed = supplied.get("output_tokens_per_second")
    if speed is None and provider == "LM Studio":
        speed = usage.get("tokens_per_second")
    if speed is None and provider == "Ollama":
        duration = usage.get("eval_duration")
        count = usage.get("eval_count")
        if duration is not None and not _count(duration):
            raise ValueError("Invalid decode duration")
        if duration and _count(count):
            speed = count / duration * 1_000_000_000
    if speed is None:
        speed = supplied.get("predicted_per_second")
    if speed is not None:
        timings["output_tokens_per_second"] = _rate(speed, "Invalid output throughput")
    # How fast the prompt was read, over the tokens the runtime computed:
    # llama-server's prompt speed, oMLX's usage extension (which counts only
    # the tokens it computed), or Ollama's prompt time (nanoseconds) over its
    # uncached tokens. Zero is a time the runtime did not have.
    prefill = supplied.get("prompt_tokens_per_second", supplied.get("prompt_per_second"))
    if prefill is None and provider == "oMLX":
        prefill = usage.get("prompt_tokens_per_second")
    if prefill is None and provider == "Ollama":
        duration = usage.get("prompt_eval_duration")
        if duration is not None and not _count(duration):
            raise ValueError("Invalid prompt evaluation duration")
        if duration:
            computed = counters["prompt_tokens"] - (cached or 0)
            prefill = computed / duration * 1_000_000_000
    if prefill is not None and _rate(prefill, "Invalid prompt throughput") > 0:
        timings["prompt_tokens_per_second"] = prefill
    # How long the request waited for the model to load: Ollama's
    # `load_duration` (nanoseconds), LM Studio's `model_load_time_seconds`,
    # which it sends only after a load, or oMLX's `model_load_duration`
    # (seconds), which it sends only for a load that took over a second.
    load_ms = supplied.get("model_load_ms")
    if load_ms is None and provider == "Ollama":
        duration = usage.get("load_duration")
        if duration is not None and not _count(duration):
            raise ValueError("Invalid load duration")
        if duration:
            load_ms = duration // 1_000_000
    if load_ms is None and provider in ("LM Studio", "oMLX"):
        seconds = usage.get("model_load_time_seconds" if provider == "LM Studio"
                            else "model_load_duration")
        if seconds is not None:
            if _rate(seconds, "Invalid model load time") * 1000 >= 2**64:
                raise ValueError("Invalid model load time")
            load_ms = int(seconds * 1000)
    if load_ms is not None:
        if not _count(load_ms):
            raise ValueError("Model load time must be whole milliseconds")
        timings["model_load_ms"] = load_ms
    if ttft_ms is None:
        ttft_ms = supplied.get("time_to_first_token_ms")
    if ttft_ms is None and provider == "LM Studio":
        seconds = usage.get("time_to_first_token_seconds")
        if seconds is not None:
            if (type(seconds) not in (int, float) or not math.isfinite(seconds)
                    or seconds < 0 or seconds * 1000 >= 2**64):
                raise ValueError("Invalid first-token timing")
            ttft_ms = int(seconds * 1000)
    if ttft_ms is not None:
        if not _count(ttft_ms):
            raise ValueError("TTFT must be an explicitly measured integer in milliseconds")
        timings["time_to_first_token_ms"] = ttft_ms
    if timings:
        record["timings"] = timings
    return record


def append_usage(path, provider, response, **kwargs):
    """Append one record, using a file lock for cooperating concurrent clients."""
    record = usage_record(provider, response, **kwargs)
    data = (json.dumps(record, separators=(",", ":")) + "\n").encode()
    flags = os.O_WRONLY | os.O_CREAT | os.O_APPEND | getattr(os, "O_BINARY", 0)
    fd = os.open(path, flags, 0o600)
    with os.fdopen(fd, "wb") as output:
        with _locked(output):
            output.write(data)
            output.flush()
    return record["request_id"]


class _locked:
    """Holds the file's lock while a record is written.

    fcntl.flock on macOS and Linux. On Windows, msvcrt locks the file's first
    byte: every writer takes the same byte, and appends still go to the end.
    """

    def __init__(self, output):
        self.output = output

    def __enter__(self):
        if fcntl is not None:
            fcntl.flock(self.output, fcntl.LOCK_EX)
            return
        fd = self.output.fileno()
        os.lseek(fd, 0, os.SEEK_SET)
        while True:
            try:
                msvcrt.locking(fd, msvcrt.LK_LOCK, 1)
                return
            except OSError:
                # LK_LOCK gives up after about ten seconds; keep waiting.
                continue

    def __exit__(self, *exc):
        if fcntl is not None:
            return
        fd = self.output.fileno()
        os.lseek(fd, 0, os.SEEK_SET)
        msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--provider", required=True)
    parser.add_argument("--file", default=os.environ.get("MLXTOP_USAGE_FILE"))
    parser.add_argument("--request-id")
    parser.add_argument("--model")
    parser.add_argument("--observed-at", type=int)
    parser.add_argument("--ttft-ms", type=int)
    args = parser.parse_args()
    if not args.file:
        parser.error("Set --file or MLXTOP_USAGE_FILE")
    try:
        append_usage(args.file, args.provider, json.load(sys.stdin),
                     request_id=args.request_id, model=args.model,
                     observed_at=args.observed_at, ttft_ms=args.ttft_ms)
    except (ValueError, OSError):
        # Do not echo an input response or credentials in errors.
        parser.exit(1, "Could not record usage: check completion counters, metadata and file permissions.\n")


if __name__ == "__main__":
    main()
