import json
import runpy
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

scripts = Path(__file__).parents[1]
sys.path.insert(0, str(scripts))
release = runpy.run_path(str(scripts / "bench-release.py"))
sys.path.pop(0)


class BenchRelease(unittest.TestCase):
    def test_both_absolute_and_relative_slowdown_required(self):
        def metrics(time):
            return {key: {"p50": time, "p95": time} for key in ("short", "long", "typing", "wheel", "scrolled")}

        slower = release["slower"]
        self.assertFalse(slower(metrics(0.1), metrics(0.5)))
        self.assertFalse(slower(metrics(10), metrics(11)))
        slower_typing = metrics(2)
        slower_typing["typing"] = {"p50": 2.6, "p95": 3.1}
        self.assertEqual(slower(metrics(2), slower_typing), {"typing.p50", "typing.p95"})

    def test_offline_launch_uses_startup_budgets(self):
        base = {
            "launch": {"p50": 250.0, "p95": 290.0},
            **{key: {"p50": 5.0, "p95": 8.0} for key in ("short", "long", "typing", "wheel", "scrolled")},
        }
        within = {**base, "launch": {"p50": 285.0, "p95": 360.0}}
        regressed = {**base, "launch": {"p50": 310.0, "p95": 400.0}}
        self.assertEqual(release["slower"](base, within), set())
        self.assertEqual(release["slower"](base, regressed), {"launch.p50", "launch.p95"})

    def test_only_reproduced_slowdowns_block(self):
        guard = release["guard"]
        with (
            patch.dict(guard.__globals__, compare=lambda a, b: {"wheel.p95"}),
            self.assertRaisesRegex(SystemExit, "wheel.p95"),
        ):
            guard("old", "new")
        results = iter([{"wheel.p95"}, {"short.p50"}])
        with patch.dict(guard.__globals__, compare=lambda a, b: next(results)):
            guard("old", "new")

    def test_previous_package_cannot_be_substituted(self):
        feed = json.loads((scripts.parent / "site/updates/teams-beta.json").read_bytes())
        with tempfile.TemporaryDirectory() as tmp:
            archive = Path(tmp) / "previous.tar.zst"
            archive.write_bytes(b"wrong binary")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                release["fetch"](feed, archive)
