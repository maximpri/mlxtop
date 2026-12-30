# SPDX-License-Identifier: MIT
"""Smoke tests for the dashboard overhead measurement on macOS and Linux."""

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("measure_overhead.py")


@unittest.skipUnless(sys.platform in ("darwin", "linux") and sys.version_info >= (3, 9),
                     "requires a Unix pseudo-terminal and Python 3.9+")
class MeasureOverheadTests(unittest.TestCase):
    def run_measurement(self, *args):
        return subprocess.run([sys.executable, SCRIPT, *args], capture_output=True,
                              text=True, timeout=25)

    def test_invalid_intervals_and_durations_are_rejected_before_startup(self):
        for option, value in [("--intervals", "61"), ("--seconds", "0"), ("--runs", "-1")]:
            with self.subTest(option=option):
                result = self.run_measurement(option, value)
                self.assertEqual(result.returncode, 2)
                self.assertNotIn("Traceback", result.stderr)

    def test_dashboard_has_a_private_home_and_terminal_output_is_discarded(self):
        with tempfile.TemporaryDirectory() as folder:
            binary = Path(folder) / "test-dashboard"
            binary.write_text("""#!/usr/bin/env python3
from pathlib import Path
import os, sys, tty
assert Path.home().resolve() == Path.cwd()
if sys.argv[1:] == ['--version']:
    print('test-dashboard')
else:
    assert sys.argv[1:] == ['-i', '5']
    assert os.get_terminal_size() == (120, 40)
    tty.setraw(0)
    print('sample-data' * 20000, flush=True)
    assert os.read(0, 1) == b'q'
""")
            binary.chmod(0o700)
            result = self.run_measurement("--binary", binary, "--seconds", "1",
                                          "--runs", "1", "--intervals", "5")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn("sample-data", result.stdout)
            self.assertRegex(result.stdout, r"median -i 5  CPU [\d.]+%  RSS [\d.]+ MiB")
