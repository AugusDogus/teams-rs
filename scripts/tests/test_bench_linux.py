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

    def test_nvml_fallback_fills_gpu_metrics_only_when_strobe_omits_them(self):
        result = {
            "id": "test", "valid": True, "timing": "clean", "process": "teams", "duration_ms": 30000,
            "values": {"cpu.app.total": 1.5, "cpu.wakes": 42.0},
            "refused": {"gpu.process.3d": "unreadable", "gpu.vram": "unreadable"},
        }
        memory = {"reading": {"unreadable": 0, "processes": [{"pid": 1, "private_working_set": 2048}]}}

        class FakeNvml:
            def __init__(self, pid):
                self.pid = pid
            def start(self):
                return True
            def stop(self):
                return {"gpu_percent": 1.25, "vram_mib": 48.5}

        with patch.object(bench, "process_tree", return_value={}), \
                patch.object(Path, "read_text", return_value="teams"), \
                patch.object(bench, "memory_snapshot", return_value={"pss_bytes": 4096, "private_bytes": 2048}), \
                patch.object(bench, "_NvmlSampler", FakeNvml), \
                patch.object(bench.subprocess, "check_output", side_effect=[json.dumps(result), json.dumps(memory)]):
            row = bench.record("strobe", 1, "teams")
        self.assertEqual(row["gpu_percent"], 1.25)
        self.assertEqual(row["vram_mib"], 48.5)
        self.assertEqual(row["switches_per_second"], 42.0)

        # When Strobe already reports GPU metrics, Strobe values win over NVML.
        result_with_gpu = {
            "id": "test2", "valid": True, "timing": "clean", "process": "teams", "duration_ms": 30000,
            "values": {"cpu.app.total": 1.5, "cpu.wakes": 42.0, "gpu.process.3d": 0.4, "gpu.vram": 30.0},
            "refused": {},
        }
        with patch.object(bench, "process_tree", return_value={}), \
                patch.object(Path, "read_text", return_value="teams"), \
                patch.object(bench, "memory_snapshot", return_value={"pss_bytes": 4096, "private_bytes": 2048}), \
                patch.object(bench, "_NvmlSampler", FakeNvml), \
                patch.object(bench.subprocess, "check_output", side_effect=[json.dumps(result_with_gpu), json.dumps(memory)]):
            row2 = bench.record("strobe", 1, "teams")
        self.assertEqual(row2["gpu_percent"], 0.4)
        self.assertEqual(row2["vram_mib"], 30.0)

    def test_nvml_sampler_counts_other_pid_timestamps_as_zero_and_handles_idle(self):
        class FakeLib:
            def __init__(self, responses):
                self._responses = list(responses)

            def nvmlDeviceGetProcessUtilization(self, handle, buf, count_ptr, last_ts):
                if not self._responses:
                    return bench.NVML_ERROR_NOT_FOUND
                rc, rows = self._responses.pop(0)
                if rc != bench.NVML_SUCCESS:
                    return rc
                count_ptr._obj.value = len(rows)
                for idx, (pid, ts, sm) in enumerate(rows):
                    buf[idx].pid = pid
                    buf[idx].timeStamp = ts
                    buf[idx].smUtil = sm
                return bench.NVML_SUCCESS

        sampler = bench._NvmlSampler(100)
        sampler._handles = [1]
        # Prime returns ts=1000; next poll returns ts=2000 (other pid only) and ts=3000 (our pid + child = 6%)
        sampler._lib = FakeLib([
            (bench.NVML_SUCCESS, [(999, 1000, 12)]),
            (bench.NVML_SUCCESS, [(999, 2000, 10), (100, 3000, 4), (101, 3000, 2)]),
            (bench.NVML_ERROR_NOT_FOUND, []),
        ])
        with patch.object(bench, "process_tree", return_value={100: [101]}):
            sampler._last_ts = {0: sampler._prime_ts(1)}
            self.assertEqual(sampler._last_ts[0], 1000)
            sampler._last_record_wall = 10.0
            with patch.object(bench.time, "monotonic", return_value=10.5):
                sampler._sample_util()
            self.assertEqual(sampler._samples, [0.0, 6.0])
            self.assertEqual(sampler._last_ts[0], 3000)
            with patch.object(bench.time, "monotonic", return_value=12.5):
                sampler._sample_util()
            self.assertEqual(sampler._samples, [0.0, 6.0, 0.0, 0.0])
