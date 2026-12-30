#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Exercise the built mlxtop CLI and real Overview without a TTY or GPU."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
EXE = "mlxtop.exe" if os.name == "nt" else "mlxtop"
GIB = 1 << 30
MIB = 1 << 20
FLEET = ["--simulate-nvidia", "4x5090,2x6000", "--simulate-platform"]
CASES = {
    "macos": ["--simulate-mac", "m4max", "64"],
    "linux": FLEET + ["linux"],
    "windows": FLEET + ["windows"],
}
# poll, active, waiting, swap or excess commit (MiB), signed growth (MiB/s)
PHASES = [
    (11, 1, 1, 0, 0),
    (20, 2, 0, 0, 0),
    (24, 3, 0, 256, 256),
    (25, 3, 0, 512, 256),
    (29, 3, 0, 1536, 256),
    (33, 3, 0, 2048, 0),
    (38, 4, 0, 1024, -256),
    (44, 0, 0, 0, 0),
]


def check(ok, message):
    if not ok:
        raise ValueError(message)


def readings(platform, poll, data, active, waiting, used, delta):
    host, runtime = data["host"], data["runtime"]
    memory, cards = host["memory"], host["gpus"]
    mac = platform == "macos"
    windows = platform == "windows"
    check(data["simulation"] == {"mode": "synthetic", "poll": poll}, "simulation provenance")
    check(host["platform"] == platform, "host platform")
    check(runtime["provider"] == ("oMLX" if mac else "vLLM"), "provider")
    requests = runtime["requests"]
    check((requests["active"], requests["waiting"]) == (active, waiting), "request roster")
    check(len(requests["list"]) == active + waiting, "request details")
    check((runtime["generation"]["tok_per_s"] > 0) == bool(active), "generation")
    check(runtime["prefill"]["tok_per_s"] == (2048 if poll in (24, 25) else 0), "prefill")
    check(0 <= runtime["kv_occupancy_ratio"] <= 1, "KV capacity")
    check(memory["pressure"] == ("critical" if 24 <= poll <= 33 else "normal"), "pressure")
    swap = memory["swap"]
    check(swap["used_bytes"] == used * MIB, "swap or excess commit")
    check(swap["growth_bytes_per_s"] == delta * MIB, "paging direction")
    for key, rate in [("in", -delta), ("out", delta)]:
        check(swap[key + "_bytes_per_s"] == (None if windows else max(rate, 0) * MIB),
              "unsupported or incorrect paging rate")
    if poll == 25:
        check(runtime["cache"]["recent_reuse_ratio"] > 0.66, "cached prefix")
        check(runtime["cache"]["ssd_loads"] == 192, "SSD restore")
        check(host["runtime_process"]["disk_read_bytes_per_s"] == (None if windows else 320 * MIB),
              "runtime disk reads")
        check(runtime["latency"]["ttft_p50_ms"] > 0, "first token latency")
    if mac:
        check(host["chip"] == "Apple M4 Max" and host["gpu_cores"] == 40, "Mac profile")
        check(len(cards) == 1 and cards[0]["vendor"] == "apple", "Apple GPU")
        check(memory["layout"] == "unified" and memory["vram"] is None, "double-counted VRAM")
        ram = memory["ram"]
        check(ram["used_bytes"] + ram["left_bytes"] == host["ram_bytes"] == 64 * GIB, "RAM")
        gpu = memory["gpu"]
        check(0 < gpu["used_bytes"] <= min(gpu["limit_bytes"], ram["wired_bytes"]), "GPU pages")
        return [gpu["used_bytes"]]
    check(memory["layout"] == "dedicated", "dedicated GPU memory")
    check([g["memory_total_bytes"] for g in cards] == [32 * GIB] * 4 + [96 * GIB] * 2, "card limits")
    check(all(0 < g["memory_used_bytes"] <= g["memory_total_bytes"] for g in cards), "VRAM overflow")
    allocated = [g["memory_used_bytes"] for g in cards]
    check(sum(allocated) == memory["vram"]["used_bytes"], "VRAM sum")
    check(host["runtime_process"]["memory_bytes"] == 6 * GIB, "host RSS")
    return allocated


def panel_position(rows, title):
    # Enhanced terminals prefix some headings with a single geometric icon.
    marker = re.compile(r"╭ (?:[^\w\s] )?" + re.escape(title) + " ")
    for i, row in enumerate(rows):
        match = marker.search(row)
        if match:
            return i, match.start()
    raise ValueError("missing " + title + " chart")


def chart_header(rows, title):
    y, x = panel_position(rows, title)
    return rows[y][x:].split("╮", 1)[0]


def chart_body(rows, title):
    start, x = panel_position(rows, title)
    end = rows[start].find("╮", x)
    check(end > x, "missing right edge on " + title)
    body = []
    for row in rows[start + 1:]:
        if row[x] == "╰":
            return body
        body.append(row[x + 1:end])
    raise ValueError("missing bottom edge on " + title)


def check_trace(body, title, *, changing=False):
    # A single row leaves the top eighth clear between stacked cards.
    # Some common fallback fonts draw a visible grid for every Braille cell.
    marks = {c for row in body for c in row if c != " "}
    check(marks and marks <= set("▁▂▃▄▅▆▇"), title + " expected a solid sparkline")
    if changing:
        check(len(marks) >= 2, title + " missed load change")


def chart_styles(rows):
    cache = chart_body(rows, "KV cache")
    occupancy = next((i for i, row in enumerate(cache) if "prompt reuse" in row), 0)
    check(any(c in "▁▂▃▄▅▆▇█" for row in cache[:occupancy] for c in row),
          "missing KV occupancy area")
    for title in ("generation", "prefill"):
        body = chart_body(rows, title)
        check("p95" in body[0] and "now" in body[-1], title + " statistics or time axis missing")
        # Inspect the actual bottom of the plot. Prefill must go quiet
        # between prompt bursts and decode must stay continuous at poll 25.
        baseline = body[-2][6:]
        check("██" in baseline, title + " bars missing")
        check(("─" in baseline) == (title == "prefill"), title + " unexpected gaps")


def device_table(rows, count, *, unified=False, changing=False):
    check("GPU devices" in rows[4], "device table must follow the status lines")
    check(not any(re.search(r"╭ (?:[^\w\s] )?(?:GPU load|VRAM) [─ ]", row)
                  or "GPU load " in row for row in rows),
          "duplicate per-card chart on Overview")
    check(not any(re.search(r"╭ (?:[^\w\s] )?GPU (?:power|temperature) ", row)
                  for row in rows), "separate GPU sensors on Overview")
    if len(rows[0]) < 152:
        if len(rows) == 24:
            top = 6 if count == 1 else 8
            check("memory" in rows[top] and "KV cache" in rows[top],
                  "compact resources must directly follow the table")
        return
    header = next((i for i, row in enumerate(rows) if "LOAD TREND" in row), None)
    check(header is not None, "device load history missing")
    memory = ("RAM LOAD", "RAM USED / LIMIT") if unified else ("VRAM USED / TOTAL", "CLOCK", "MEM BUSY")
    for title in ("UTILIZATION", "POWER", "TEMP", *memory):
        check(title in rows[header], "missing device column " + title)
    left, right = rows[header].index("LOAD TREND"), rows[header].index("STATE")
    for index, row in enumerate(rows[header + 1:header + count + 1]):
        check(re.match(r"[│ ][▸ ] " + str(index) + " ", row), f"missing GPU {index}")
        check_trace([row[left:right]], f"device {index} load history", changing=changing)
    host = panel_position(rows, "memory")[0]
    rates = panel_position(rows, "generation")[0]
    check(host == header + count + 2 == panel_position(rows, "KV cache")[0],
          "resource row must directly follow the device table")
    check(host < rates < panel_position(rows, "requests")[0], "workload rows out of order")
    for title in ("requests", "memory"):
        y, _ = panel_position(rows, title)
        check(rows[y].endswith("╮"), title + " row must span the screen")


def overview(platform, size, text):
    rows = text.splitlines()
    width, height = map(int, size.split("x"))
    check(len(rows) == height and all(len(row) == width for row in rows), "frame dimensions")
    badge = {"macos": "SIM MAC", "linux": "SIM LNX", "windows": "SIM WIN"}[platform]
    for label in [badge, "sim #25", "MEMORY BOTTLENECK", "KV cache", "requests", "3 active",
                  "prefill", "12,288 tokens"]:
        check(label in text, "missing " + label)
    mac = platform == "macos"
    device_table(rows, 1 if mac else 6, unified=mac, changing=True)
    if size == "166x42":
        # Poll 25 fills the narrower discrete table's 22-sample window.
        span = "Last 24s" if mac else "Last 21s"
        check(span in rows[0] and "polls" not in rows[0] and "inspect" not in rows[0],
              "incorrect Overview time span")
        check("[,] [.] history" in rows[-1] and "i inspect" in rows[-1],
              "history and Inspector keys must be distinct")
        check("Space pause" in rows[-1], "history hint displaced pause")
    if mac:
        check("Apple M4 Max" in text and "VRAM" not in text, "incorrect Apple GPU accounting")
    if size == "80x24":
        check("generation" in text or "╭ gen " in text, "missing compact generation")
        check("2048.0 tok/s" in text or "2048.0/s" in text, "missing compact rate")
        if platform == "macos":
            check("critical" in chart_header(rows, "memory") and "256.0 MiB/s" in text,
                  "missing compact pressure or paging rate")
        elif platform == "linux":
            check("swap 512.0 MiB" in chart_header(rows, "memory"), "clipped swap reading")
        return
    check("2048.0 tok/s" in text, "missing prefill speed")
    check("☰" not in text, "ambiguous-width journal icon")
    chart_styles(rows)
    # Check the relative placement of actual panel headings. The same
    # hierarchy must survive changes in platform and available sensors.
    def panel_row(title):
        return panel_position(rows, title)[0]

    check(0 < panel_row("memory") < panel_row("generation") == panel_row("prefill") == panel_row("latency")
          < panel_row("requests") < panel_row("recent journal"),
          "inference panels out of order")
    for label in ("TTFT · first token", "ITL · token gap", "p50 vs recent median · simulated"):
        check(label in text, "missing latency explanation " + label)
    if platform == "macos":
        for label in ["unified memory", "compression", "SSD", "swap activity", "prompt reuse"]:
            check(label in text, "missing " + label)
        return
    for label in ["Host RSS 6.0 GiB", "Model 20.0 GiB", "RTX PRO 6000 Blackwell", "TTFT", "ITL",
                  "LLM VRAM —" if platform == "windows" else "LLM VRAM 35.5 GiB"]:
        check(label in text, "missing " + label)
    check("LOAD TREND" in text and "prompt reuse" in text, "missing load trend or cache reuse")
    check(("per-process VRAM unavailable" if platform == "windows" else "LLM 35.5 GiB · other 6.0 GiB")
          in text, "incorrect VRAM attribution")


def run(binary, captures, home, full):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(("MLXTOP_", "OMLX_"))}
    env.update(HOME=home, USERPROFILE=home, XDG_CONFIG_HOME=home, XDG_STATE_HOME=home,
               APPDATA=home, LOCALAPPDATA=home)

    env["MLXTOP_GRAPHICS"] = "standard"
    enhanced = dict(env, MLXTOP_GRAPHICS="enhanced")
    enhanced.pop("NO_COLOR", None)

    def invoke(args, capture, reject=False, environment=env):
        result = subprocess.run([str(binary)] + args, env=environment, cwd=home, capture_output=True,
                                encoding="utf-8", timeout=20)
        if reject:
            check(result.returncode > 0 and "mlxtop:" in result.stderr, "accepted invalid input")
            return
        check(result.returncode == 0, result.stderr.strip() or f"exit {result.returncode}")
        if "--simulate-screen" in args:
            # Only the header uses Braille, for the polling indicator.
            check(not re.search(r"[\u2800-\u28ff]", result.stdout.partition("\n")[2]),
                  "dotted chart in " + " ".join(args))
        if captures and capture:
            (captures / capture).write_text(result.stdout, encoding="utf-8")
        return result.stdout

    for platform, args in CASES.items():
        points = {}
        for poll, *expected in PHASES:
            name = f"{platform}-{poll}"
            raw = invoke(args + ["--simulate-at", str(poll), "--once", "--json"], name + ".json")
            try:
                points[poll] = readings(platform, poll, json.loads(raw), *expected)
            except (ValueError, KeyError, TypeError) as error:
                raise ValueError(f"{name} {error}") from error
        for i, (base, prefill, decode, idle) in enumerate(zip(*(points[p] for p in (20, 25, 29, 44)))):
            check(prefill > max(base, decode) and idle < base, f"{platform} GPU {i} workspace lifecycle")
        for size in ("80x24", "166x42"):
            name = f"{platform}-25-{size}.txt"
            options = args + ["--simulate-at", "25", "--simulate-screen", size]
            frame = invoke(options, name)
            try:
                overview(platform, size, frame)
                rich = invoke(options, "enhanced-" + name, environment=enhanced)
                check("◉ requests" in rich, "enhanced graphics missing")
                overview(platform, size, rich)
                check(frame == invoke(options, ""), "frame changed on repeat")
            except ValueError as error:
                raise ValueError(f"{name} {error}") from error
        if platform != "windows":
            normal = invoke(args + ["--simulate-at", "6", "--simulate-screen", "166x42"],
                            f"{platform}-6-166x42.txt").splitlines()
            check(panel_position(normal, "SSD I/O")[0] == panel_position(normal, "memory")[0],
                  "SSD I/O must line up with memory")
        recovered = invoke(args + ["--simulate-at", "44", "--simulate-screen", "166x42"],
                           f"{platform}-44-166x42.txt")
        check("idle" in recovered and "sim #44" in recovered and "Healthy" in recovered,
              f"{platform} did not recover")
        check("12:00:41" in recovered and "3s old" in recovered,
              f"{platform} last request did not use the simulated clock")
        print(f"PASS {platform}  {len(PHASES)} workload phases, 80x24 and 166x42 Overview")
    for platform in ("linux", "windows"):
        options = ["--simulate-nvidia", "1x5090", "--simulate-platform", platform,
                   "--simulate-at", "25", "--simulate-screen", "166x42"]
        rows = invoke(options, f"{platform}-single-25-166x42.txt").splitlines()
        chart_styles(rows)
        device_table(rows, 1, changing=True)
    print("PASS generation, prefill, KV and GPU chart styles across single and mixed fleets")

    for bad in (["--simulate-mac", "m1", "128"], ["--simulate-mac", "--simulate-platform", "windows"],
                ["--simulate-nvidia", "17"], ["--simulate-mac", "--simulate-at", "49"]):
        invoke(bad + ["--once", "--json"], "", reject=True)
    for size in ("80", "0x42", "400x151", "401x80"):
        invoke(["--simulate-mac", "--simulate-screen", size], "", reject=True)
    print("PASS invalid configurations rejected")

    if full:
        # Run whole passes separately so wall-clock leaks also show up in
        # short-lived frames. Report the precise CLI input on a mismatch.
        outputs = [(["--once", "--json"], ".json"),
                   (["--simulate-screen", "80x24"], "-80x24.txt"),
                   (["--simulate-screen", "166x42"], "-166x42.txt")]
        baseline = {}
        for zone in ("Asia/Tokyo", "America/Toronto"):
            env["TZ"] = zone
            for platform, args in CASES.items():
                for poll in range(1, 49):
                    for output, suffix in outputs:
                        key = f"{platform}-{poll}{suffix}"
                        options = args + ["--simulate-at", str(poll)] + output
                        value = invoke(options, "" if key in baseline else key)
                        check(value == baseline.setdefault(key, value),
                              "changed on repeat " + " ".join(options))
        print(f"PASS {len(baseline)} repeat comparisons across all 48 polls")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="test this binary instead of building a release")
    parser.add_argument("--captures", type=Path, help="save synthetic JSON and text frames here")
    parser.add_argument("--full", action="store_true", help="compare all 48 polls in two runs")
    args = parser.parse_args()
    if args.binary is None:
        subprocess.run(["cargo", "build", "--locked", "--release", "--target-dir", "target"],
                       cwd=ROOT, check=True)
        args.binary = ROOT / "target" / "release" / EXE
    if args.captures:
        args.captures.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as home:
        run(args.binary.resolve(), args.captures, home, args.full)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as exc:
        sys.exit(f"Simulation UAT failed — {exc}")
