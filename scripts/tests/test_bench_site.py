"""Run the chart builder on isolated numeric fixtures, never on the public checkout."""

import copy
import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "bench-site.mjs"


@unittest.skipUnless(shutil.which("bun") or shutil.which("node"), "web job checks the chart")
class Chart(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.stories = self.root / "site/stories"
        self.stories.mkdir(parents=True)
        self.index = self.root / "site/index.html"
        self.index.write_text('<p data-benchmark="old"></p><a data-samples href="old">Samples</a>')
        self.samples = self.stories / "linux-1.0.0.json"
        workload = [
            {"pss_bytes": n * 2**20, "cpu_percent": n, "gpu_percent": n, "vram_mib": n, "switches_per_second": n}
            for n in (3, 1, 2)
        ]
        client = {
            "idle": workload,
            "scrolling": workload,
            "video_call": workload,
            "growth_pss_bytes": [n * 2**20 for n in range(1, 122)],
            "launch_ms": [1000] * 5,
            "typing_ms": [5] * 15,
            "switch_ms": [9] * 15,
            "wheel_ms": [6] * 15,
            "scroll_bursts": [{"input_ms": list(range(0, 300, 50)), "update_ms": [30, 90, 140]}] * 24,
        }
        self.data = {
            "release": {"version": "1.0.0", "commit": "a" * 40, "archive_sha256": "b" * 64},
            "review": {},
            "date_utc": "2026-01-01",
            "seconds_per_sample": 30,
            "elapsed_seconds": list(range(0, 7201, 60)),
            "clients": {k: copy.deepcopy(client) for k in ("teams", "teams-for-linux", "chrome")},
        }

    def build(self, *args):
        self.samples.write_text(json.dumps(self.data))
        return subprocess.run(
            [shutil.which("bun") or "node", SCRIPT, *args], cwd=self.root, capture_output=True, check=False
        ).returncode

    def test_attribution_and_chart_must_match(self):
        self.assertEqual(self.build("1.0.0"), 0)
        self.assertIn("January 1, 2026", self.index.read_text())
        self.assertIn("stories/linux-1.0.0.json", self.index.read_text())
        chart = (self.stories / "measurements.js").read_text()
        self.assertIn('"ram":[2,2,2]', chart)
        self.assertIn('"change":[120,120,120]', chart)
        self.assertEqual(self.build("--check"), 0)
        self.assertEqual(self.build("--check", "1.0.0"), 0)
        self.assertNotEqual(self.build("--check", "1.0.1"), 0)
        self.index.write_text(self.index.read_text().replace("January", "February"))
        self.assertNotEqual(self.build("--check"), 0)

    def test_partial_or_mismatched_data_does_not_publish(self):
        old = self.index.read_bytes()
        self.assertNotEqual(self.build("1.1.0"), 0)
        self.data["review"] = {"switch_ms": [5, 20]}
        self.assertNotEqual(self.build("1.0.0"), 0)
        self.data["review"] = {}
        self.data["clients"]["teams"]["growth_pss_bytes"].pop()
        self.assertNotEqual(self.build("1.0.0"), 0)
        self.assertEqual(self.index.read_bytes(), old)
        self.assertFalse((self.stories / "measurements.js").exists())
