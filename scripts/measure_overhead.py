#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Measure a real mlxtop Overview in a 120x40 pseudo-terminal on macOS or Linux."""

import argparse
import errno
import os
from pathlib import Path
import select
import statistics
import struct
import subprocess
import sys
import tempfile
import time

if sys.platform in ("darwin", "linux"):
    import fcntl
    import pty
    import termios


def environment(home):
    return dict(HOME=home, PATH=os.environ["PATH"], TERM="xterm-256color",
                COLORTERM="truecolor", LANG="en_US.UTF-8")


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("expected a positive integer")
    return number


def drain(fd, deadline):
    """Keep the terminal writable without printing or saving its contents."""
    while True:
        timeout = deadline - time.monotonic()
        if timeout <= 0 or not select.select([fd], [], [], timeout)[0]:
            return True
        try:
            if not os.read(fd, 65536):
                return False
        except OSError as exc:
            if exc.errno == errno.EIO:  # Linux PTYs close with EIO.
                return False
            raise


def measure(binary, interval, seconds):
    with tempfile.TemporaryDirectory() as home:
        master, slave = pty.openpty()
        proc = None
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
            start = time.monotonic()
            proc = subprocess.Popen(
                [binary, "-i", str(interval)], cwd=home, env=environment(home),
                stdin=slave, stdout=slave, stderr=slave,
            )
            os.close(slave)
            slave = None
            rss = []
            for tick in range(1, seconds + 1):
                if not drain(master, start + tick):
                    raise RuntimeError("dashboard exited before the measurement finished")
                reading = subprocess.check_output(["ps", "-o", "rss=", "-p", str(proc.pid)])
                rss.append(int(reading) / 1024)
            os.write(master, b"q")
            if drain(master, time.monotonic() + 15):
                raise RuntimeError("dashboard did not respond to quit")
            # wait4 accounts for the dashboard and its reaped helpers, excluding
            # our own ps samples and the cost of reading the terminal.
            _, status, usage = os.wait4(proc.pid, 0)
            proc.returncode = os.waitstatus_to_exitcode(status)
            if proc.returncode:
                raise RuntimeError(f"dashboard exit code {proc.returncode}")
            elapsed = time.monotonic() - start
            cpu = (usage.ru_utime + usage.ru_stime) * 100 / elapsed
            return cpu, statistics.median(rss)
        finally:
            if proc is not None and proc.returncode is None:
                proc.kill()
                proc.wait()
            os.close(master)
            if slave is not None:
                os.close(slave)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/mlxtop"))
    parser.add_argument("--seconds", type=positive, default=60, help="seconds per run")
    parser.add_argument("--runs", type=positive, default=3, help="runs per interval")
    parser.add_argument("--intervals", type=positive, nargs="+", default=[1, 5],
                        help="poll intervals in seconds (default: 1 5)")
    args = parser.parse_args()
    if sys.platform not in ("darwin", "linux") or sys.version_info < (3, 9):
        parser.error("requires macOS or Linux with Python 3.9 or later")
    if any(interval > 60 for interval in args.intervals):
        parser.error("refresh intervals must be 1–60 seconds")
    binary = args.binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error(f"cannot run {binary}. Build mlxtop or specify --binary PATH")
    with tempfile.TemporaryDirectory() as home:
        version = subprocess.check_output([binary, "--version"], cwd=home,
                                          env=environment(home), text=True, timeout=15)
    print(version.strip(), flush=True)
    print(f"120x40 Overview, {args.seconds}s/run, CPU % of one core including helpers, "
          "median dashboard RSS in MiB", flush=True)
    trials = {interval: [] for interval in args.intervals}
    for trial in range(1, args.runs + 1):
        for interval, rows in trials.items():
            cpu, rss = measure(binary, interval, args.seconds)
            rows.append((cpu, rss))
            print(f"run {trial}  -i {interval}  CPU {cpu:.2f}%  RSS {rss:.2f} MiB", flush=True)
    for interval, rows in trials.items():
        cpu, rss = map(statistics.median, zip(*rows))
        print(f"median -i {interval}  CPU {cpu:.2f}%  RSS {rss:.2f} MiB")


if __name__ == "__main__":
    main()
