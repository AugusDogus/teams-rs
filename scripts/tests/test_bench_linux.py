import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location("bench", Path(__file__).parents[1] / "bench-linux.py")
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


class BenchLinux(unittest.TestCase):
    def test_retry_replaces_partial_tree_and_sums_pss_separately(self):
        def read(path):
            pid = int(path.parent.name)
            if path.name == "comm":
                return "chrome"
            self.assertEqual(path.name, "smaps_rollup")
            if pid == 3:
                raise FileNotFoundError()
            return f"Rss: 100 kB\nPss: {pid} kB\nPss_Anon: 1 kB\nAnonymous: 20 kB\n"

        trees = [{1: [3, 2]}, {1: [4], 4: [5]}]
        with patch.object(Path, "read_text", read), patch.object(bench, "process_tree", side_effect=trees):
            self.assertEqual(bench.memory_snapshot(1, "chrome"), {
                "pss_bytes": 10 * 1024, "private_bytes": 60 * 1024,
            })

    def test_incomplete_cpu_sample_cannot_count_as_idle(self):
        result = {
            "id": "test", "valid": True, "timing": "clean", "process": "teams", "duration_ms": 30000,
            "values": {"cpu.app.total": 0}, "refused": {"cpu.app.total": "helper exited"},
        }
        memory = {"reading": {"unreadable": 0, "processes": [{"pid": 1, "private_working_set": 1024}]}}
        with patch.object(bench, "process_tree", return_value={}), patch.object(Path, "read_text", return_value="teams"), \
                patch.object(bench.subprocess, "check_output", side_effect=[json.dumps(result), json.dumps(memory)]):
            with self.assertRaisesRegex(SystemExit, "helper exited"):
                bench.record("strobe", 1, "teams")
