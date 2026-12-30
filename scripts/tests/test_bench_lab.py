import json
import runpy
import sys
import tempfile
import unittest
from contextlib import chdir
from pathlib import Path
from unittest.mock import Mock, patch

scripts = Path(__file__).parents[1]
score = runpy.run_path(str(scripts / "bench/score.py"))


class ResourceLimits(unittest.TestCase):
    def test_incomplete_samples_cannot_pass(self):
        positive = score["positive"]
        for bad in ([1, 1], [1, 1, float("nan")], [1, 1, True], [0, -1, 1]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                positive(bad, 3)

    def baseline(self):
        old = {
            f"{name}.{metric}": 1 for name in ("idle", "scrolling", "video_call") for metric in score["RESOURCE_LIMITS"]
        }
        old.update(dict.fromkeys(score["CHAT_LIMITS"], 10))
        old.update(switch_p95_ms=15, after_bytes=100 * 2**20, change_bytes=-1)
        return old

    def test_independent_limits_include_growth_and_video(self):
        old = self.baseline()
        new = dict(old, change_bytes=15 * 2**20, wheel_ms=16, typing_ms=11)
        new.update({"video_call.cpu_percent": 1.4, "idle.pss_bytes": 0})
        self.assertEqual(set(score["regressions"](old, new)), {"change_bytes", "wheel_ms", "video_call.cpu_percent"})

    def test_two_slow_releases_do_not_hide_a_scroll_regression(self):
        row = self.baseline()
        slow = {**row, "scrolling.cpu_percent": 98, "gaps_ms": 33}
        self.assertEqual(set(score["regressions"](slow, slow)), {"scrolling.cpu_percent", "gaps_ms"})
        self.assertEqual(score["regressions"](slow, row), {})

    def test_gap_includes_first_and_last_wait(self):
        burst = {"input_ms": list(range(0, 300, 50)), "update_ms": [30, 70, 100]}
        self.assertEqual(score["gap"]([burst] * 24), 50)
        for changes in ([], [151], [50, 25], [10, 10]):
            with self.assertRaises(ValueError):
                score["gap"]([dict(burst, update_ms=changes)] * 24)


sys.path.insert(0, str(scripts / "bench"))
controller = runpy.run_path(str(scripts / "bench/controller.py"))
sys.path.pop(0)


class LabAutomation(unittest.TestCase):
    def test_multiple_promotions_are_measured_in_order(self):
        promotions = controller["promotions"]
        feeds = {
            key: {"sequence": n, "release": {"version": f"1.0.{n}"}}
            for n, key in enumerate([controller["BASE"], "older", "latest"], 10)
        }
        with patch.dict(promotions.__globals__, git=lambda *args: "older\nlatest", feed_at=feeds.get):
            self.assertEqual([(a["sequence"], b["sequence"]) for a, b in promotions()], [(10, 11), (11, 12)])
            feeds["latest"]["sequence"] += 1
            with self.assertRaisesRegex(ValueError, "Gap"):
                list(promotions())

    def test_late_report_advances_only_the_chart_on_the_current_site(self):
        publish = controller["publish"]
        measured = {"sequence": 20, "release": {"version": "1.0.9"}}
        latest = {"sequence": 21, "release": {"version": "1.0.10"}}
        data = {"release": measured["release"], "review": {}}
        live = Mock()
        git = Mock(return_value="same-site")
        beta = Mock(version_tuple=controller["beta"].version_tuple, SITE="https://teams.rs")
        with tempfile.TemporaryDirectory() as tmp, chdir(tmp):
            Path("site/stories").mkdir(parents=True)
            index = Path("site/index.html")
            index.write_text('<p data-benchmark="1.0.8"></p>')
            Path("site/stories/measurements.js").write_text("measured")
            beta.download.side_effect = lambda url: Path("site", url.removeprefix(beta.SITE + "/") or "index.html").read_bytes()
            with patch.dict(
                publish.__globals__, sync=lambda: None, feed_at=lambda _: latest, current_live=live,
                promotions=lambda: [(None, measured), (measured, latest)], beta=beta, git=git, run=Mock(),
            ):
                publish(data, measured)
            self.assertEqual(json.loads(Path("site/stories/linux-1.0.9.json").read_text()), data)
            self.assertEqual([args[0] for args, _ in live.call_args_list], [latest, latest])
            git.assert_any_call("push", "origin", "HEAD:main")

    def test_unrelated_measurements_cannot_deploy(self):
        publish = controller["publish"]
        with patch.dict(
            publish.__globals__, sync=lambda: None, feed_at=lambda _: {"sequence": 21}, promotions=lambda: [],
        ), self.assertRaisesRegex(ValueError, "promotion history"):
            publish({"release": {"version": "1.0.9"}}, {"sequence": 20})

    def test_superseded_measurements_cannot_deploy(self):
        publish = controller["publish"]
        measured = {"sequence": 20, "release": {"version": "1.0.9"}}
        latest = {"sequence": 21, "release": {"version": "1.0.10"}}
        with patch.dict(
            publish.__globals__,
            sync=lambda: None,
            feed_at=lambda key: latest,
            promotions=lambda: [(None, measured), (measured, latest)],
            current_live=lambda feed: self.fail("Attempted to publish stale results"),
        ), patch.object(Path, "read_text", return_value='<p data-benchmark="1.0.10"></p>'):
            publish({"release": measured["release"]}, measured)

    def test_flagged_run_is_saved_without_publishing_or_repeating(self):
        process = controller["process"]
        feed = {"release": {"version": "1.0.0"}}
        old = {"release": {"version": "0.9.0"}}
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            (folder / "1.0.0.json").write_text(json.dumps({"release": feed, "previous_release": old}))
            with patch.dict(
                process.__globals__,
                RESULTS=folder,
                metadata=lambda release: release,
                review=lambda _: {"scrolling.cpu_percent": [10, 20]},
                publish=lambda *args: self.fail("A flagged run must be reviewed"),
                measure=lambda *args: self.fail("A completed run must be reused"),
            ):
                with self.assertRaisesRegex(ValueError, "scrolling.cpu_percent"):
                    process(old, feed)
                self.assertTrue((folder / "1.0.0.review").is_file())
                process(old, feed)

    def test_failed_deploy_can_retry_the_same_measurements(self):
        process = controller["process"]
        feed = {"release": {"version": "1.0.0"}}
        old = {"release": {"version": "0.9.0"}}
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            (folder / "1.0.0.json").write_text(json.dumps({"release": feed, "previous_release": old}))
            with (
                patch.dict(
                    process.__globals__,
                    RESULTS=folder,
                    metadata=lambda release: release,
                    review=lambda _: {},
                    measure=lambda *args: self.fail("A failed deployment must reuse the existing run"),
                ),
                patch.dict(process.__globals__, publish=lambda *_: None),
            ):
                with (
                    patch.dict(process.__globals__, publish=lambda *_: sys.exit("deploy failed")),
                    self.assertRaises(SystemExit),
                ):
                    process(old, feed)
                self.assertFalse((folder / "1.0.0.done").exists())
                process(old, feed)
                self.assertTrue((folder / "1.0.0.done").exists())

    def test_tag_commit_peels_annotated_and_lightweight_tags(self):
        tag_commit = controller["tag_commit"]
        responses = {
            "git/ref/tags/v0.1.49": {"object": {"type": "commit", "sha": "a" * 40}},
            "git/ref/tags/v0.1.50": {"object": {"type": "tag", "sha": "b" * 40}},
            "git/tags/" + "b" * 40: {"object": {"type": "commit", "sha": "c" * 40}},
        }
        with patch.dict(tag_commit.__globals__, api=responses.__getitem__):
            self.assertEqual(tag_commit("v0.1.49"), "a" * 40)
            self.assertEqual(tag_commit("v0.1.50"), "c" * 40)

    def test_monthly_gcp_run_cap_blocks_when_limit_reached(self):
        check = controller["check_monthly_gcp_budget"]
        record = controller["record_monthly_gcp_run"]
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            with (
                patch.dict(check.__globals__, RESULTS=folder),
                patch.dict("os.environ", {"TEAMS_BENCH_MAX_MONTHLY_RUNS": "2"}),
            ):
                log, used, limit = check("2026-12")
                self.assertEqual((used, limit), (0, 2))
                record(log, "vm-1", "us-central1-a", "STANDARD")
                record(log, "vm-2", "us-central1-b", "STANDARD")
                with self.assertRaisesRegex(RuntimeError, r"2/2"):
                    check("2026-12")


class Stability(unittest.TestCase):
    def test_one_outlier_keeps_the_median_but_three_disjoint_samples_need_review(self):
        row = {metric: [4] * 15 for metric in score["CHAT_LIMITS"]}
        for workload in ("idle", "video_call", "scrolling"):
            row[workload] = [dict.fromkeys(score["RESOURCE_LIMITS"], 10) for _ in range(3)]
        row["scrolling"][2]["cpu_percent"] = 100
        self.assertEqual(score["unstable"](row), [])
        row["scrolling"][0]["cpu_percent"] = 1
        self.assertEqual(score["unstable"](row), ["scrolling.cpu_percent"])

    def test_l4_low_gpu_jitter_does_not_flag_while_real_gpu_regression_does(self):
        old = ResourceLimits().baseline()
        old["video_call.gpu_percent"] = 0.05
        self.assertEqual(score["regressions"](old, {**old, "video_call.gpu_percent": 1.25}), {})
        self.assertEqual(
            set(score["regressions"](old, {**old, "video_call.gpu_percent": 3.5})),
            {"video_call.gpu_percent"},
        )

    def test_review_ignores_chrome_instability_but_flags_teams_instability(self):
        review = controller["review"]
        stable_row = {
            "launch_ms": [1000] * 5,
            "switch_ms": [15] * 15,
            "switch_rechecks_ms": [[15] * 15, [15] * 15],
            "typing_ms": [8] * 15,
            "wheel_ms": [12] * 15,
            "scroll_bursts": [{"input_ms": list(range(0, 300, 50)), "update_ms": [16, 33, 50, 66, 83, 100, 116, 133]}] * 24,
            "growth_pss_bytes": [100 * 2**20] * 121,
        }
        for workload in ("idle", "video_call", "scrolling"):
            stable_row[workload] = [dict.fromkeys(score["RESOURCE_LIMITS"], 10) for _ in range(3)]
        noisy_chrome = json.loads(json.dumps(stable_row))
        noisy_chrome["idle"][0]["cpu_percent"] = 1
        noisy_chrome["idle"][2]["cpu_percent"] = 100
        offline = {k: {"p50": 5.0, "p95": 8.0} for k in ("short", "long", "typing", "wheel", "scrolled")}
        data = {
            "clients": {
                "teams": stable_row,
                "previous": stable_row,
                "chrome": noisy_chrome,
                "teams-for-linux": stable_row,
            },
            "offline_ms": {"previous": offline, "teams": offline},
        }
        self.assertEqual(review(data), {})
        data["clients"]["teams"] = noisy_chrome
        self.assertEqual(review(data), {"unstable.teams": ["idle.cpu_percent"]})

    def test_live_launch_network_jitter_does_not_block_while_offline_launch_does(self):
        review = controller["review"]
        stable_row = {
            "launch_ms": [1250] * 5,
            "switch_ms": [15] * 15,
            "switch_rechecks_ms": [[15] * 15, [15] * 15],
            "typing_ms": [8] * 15,
            "wheel_ms": [12] * 15,
            "scroll_bursts": [{"input_ms": list(range(0, 300, 50)), "update_ms": [16, 33, 50, 66, 83, 100, 116, 133]}] * 24,
            "growth_pss_bytes": [100 * 2**20] * 121,
        }
        for workload in ("idle", "video_call", "scrolling"):
            stable_row[workload] = [dict.fromkeys(score["RESOURCE_LIMITS"], 10) for _ in range(3)]
        slow_cloud_launch = json.loads(json.dumps(stable_row))
        slow_cloud_launch["launch_ms"] = [1257, 2050, 2281, 1851, 1241]
        offline_prev = {
            "launch": {"p50": 270.0, "p95": 300.0},
            **{k: {"p50": 5.0, "p95": 8.0} for k in ("short", "long", "typing", "wheel", "scrolled")},
        }
        offline_ok = json.loads(json.dumps(offline_prev))
        offline_ok["launch"] = {"p50": 285.0, "p95": 320.0}
        data = {
            "clients": {
                "teams": slow_cloud_launch,
                "previous": stable_row,
                "chrome": stable_row,
                "teams-for-linux": stable_row,
            },
            "offline_ms": {"previous": offline_prev, "teams": offline_ok},
        }
        self.assertEqual(review(data), {})
        data["offline_ms"]["teams"]["launch"] = {"p50": 350.0, "p95": 420.0}
        self.assertEqual(
            review(data),
            {"offline.launch.p50": "requires repeat", "offline.launch.p95": "requires repeat"},
        )
        bad_launch = json.loads(json.dumps(stable_row))
        bad_launch["launch_ms"] = [1000] * 4
        with self.assertRaises(ValueError):
            score["readings"](bad_launch)

    def test_gate_candidate_blocks_on_regression_and_passes_when_clean(self):
        gate = controller["gate_candidate"]
        baseline = {"sequence": 69, "release": {"version": "0.1.68"}}
        cand = {
            "version": "0.1.69", "sequence": None, "commit": "a" * 40,
            "rune": "b" * 40, "workflow": 12345, "archive_sha256": None,
        }
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            fake_archive = folder / "teams-linux-x64.tar.zst"
            fake_archive.write_bytes(b"tar")
            with patch.dict(
                gate.__globals__,
                RESULTS=folder,
                feed_at=lambda _: baseline,
                current_live=lambda _: None,
                candidate_metadata=lambda _: dict(cand),
                download_candidate_archive=lambda run_id, dest: fake_archive,
                measure=lambda before, after, candidate_archive=None: {"clients": {}, "offline_ms": {}},
                metadata=lambda release: release["release"],
                review=lambda _: {"wheel_ms": [12, 25]},
            ):
                with self.assertRaisesRegex(ValueError, "Blocked production candidate v0.1.69"):
                    gate(12345)
                self.assertTrue((folder / "candidate-0.1.69-12345.review").is_file())
            (folder / "candidate-0.1.69-12345.review").unlink()
            with patch.dict(
                gate.__globals__,
                RESULTS=folder,
                feed_at=lambda _: baseline,
                current_live=lambda _: None,
                candidate_metadata=lambda _: dict(cand),
                review=lambda _: {},
            ):
                res = gate(12345)
                self.assertEqual(res["release"]["version"], "0.1.69")
