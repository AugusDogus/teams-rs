import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import beta


def feed(version, sequence):
    return {"sequence": sequence, "release": {"version": version}}


class Beta(unittest.TestCase):
    def test_next_sequence_matches_the_tag_and_must_advance(self):
        previous = feed("0.1.9", 7)
        self.assertEqual(beta.next_sequence(previous, "0.1.10", "v0.1.10"), 8)
        for version, tag in [("0.1.10", "v0.1.11"), ("0.1.8", "v0.1.8"), ("0.1.9", "v0.1.9"),
                             ("1.0", "v1.0"), ("1.0.0-beta", "v1.0.0-beta"), ("01.0.0", "v01.0.0")]:
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                beta.next_sequence(previous, version, tag)

    def test_cannot_replace_a_newer_or_conflicting_feed(self):
        before = feed("0.1.9", 7)
        new = feed("0.1.10", 8)
        beta.check_current(before, new, before)
        beta.check_current(before, new, new)
        for current in [feed("0.1.11", 9), feed("0.1.11", 8), feed("0.1.10", 7), dict(new, other=1)]:
            with self.assertRaises(ValueError):
                beta.check_current(before, new, current)

    def test_retarget_only_release_links_and_the_displayed_version(self):
        old = "0.1.2"
        new = "0.2.0"
        text = f'[v{old} release]({beta.REPO}/releases/tag/v{old})\n' \
               f'{beta.REPO}/releases/download/v{old}/Teams-{old}-macos-x64.dmg\n' \
               f'From v{old}, v0.1.0 or v0.1.20'
        changed = beta.links(text, old, new)
        self.assertIn(f'[v{new} release]({beta.REPO}/releases/tag/v{new})', changed)
        self.assertIn(f'v{new}/Teams-{new}-macos-x64.dmg', changed)
        self.assertIn(f'From v{old}, v0.1.0 or v0.1.20', changed)
        self.assertEqual(changed, beta.links(changed, old, new))

    def test_untouched_files_in_an_interrupted_draft_can_resume(self):
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "teams.AppImage"
            file.write_bytes(b"download")
            asset = {"name": file.name, "state": "uploaded", "digest": "sha256:" + beta.digest(file),
                     "size": file.stat().st_size}
            expected = {file.name: file}
            self.assertEqual(beta.missing_assets([], expected), [file])
            self.assertEqual(beta.missing_assets([asset], expected), [])
            for invalid in [dict(asset, digest="sha256:bad"), dict(asset, name="extra"), dict(asset, size=1)]:
                with self.assertRaises(ValueError):
                    beta.missing_assets([invalid], expected)

    def test_draft_uploads_only_missing_files_and_verifies_before_publishing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            files = {name: root / name for name in ["beta.json", "teams.AppImage"]}
            for name, file in files.items():
                file.write_text(name)
            assets = [{"name": name, "state": "uploaded", "digest": "sha256:" + beta.digest(file),
                       "size": file.stat().st_size} for name, file in files.items()]
            partial = dict(id=13, tag_name="v1.2.3", prerelease=False, draft=True, assets=assets[:1])
            complete = dict(partial, assets=assets)
            with patch.object(beta, "github_release", return_value=partial), \
                 patch.object(beta.subprocess, "check_output", return_value=json.dumps(complete)), \
                 patch.object(beta.subprocess, "run") as run, \
                 patch.object(beta, "download", side_effect=[p.read_bytes() for p in files.values()]):
                beta.publish("v1.2.3", "abc", files)
                upload, publish = run.call_args_list
                self.assertEqual(upload.args[0][-1], files["teams.AppImage"])
                self.assertNotIn(files["beta.json"], upload.args[0])
                self.assertIn("draft=false", publish.args[0])
                self.assertIn("prerelease=false", publish.args[0])
                self.assertIn("make_latest=true", publish.args[0])
            with patch.object(beta, "github_release", return_value=partial), \
                 patch.object(beta.subprocess, "check_output", return_value=json.dumps(partial)), \
                 patch.object(beta.time, "sleep"), patch.object(beta.subprocess, "run") as run:
                with self.assertRaisesRegex(ValueError, "Incomplete draft"):
                    beta.publish("v1.2.3", "abc", files)
                self.assertEqual(run.call_count, 1)
                self.assertIn("/13/assets?name=teams.AppImage", run.call_args.args[0][2])
            with patch.object(beta, "github_release", return_value=dict(complete, draft=False)), \
                 patch.object(beta.subprocess, "run") as run, patch.object(beta, "download", return_value=b"wrong"):
                with self.assertRaisesRegex(ValueError, "public download"):
                    beta.publish("v1.2.3", "abc", files)
                run.assert_not_called()

    def test_publish_uses_creation_id_even_while_github_reads_are_stale(self):
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "beta.json"
            feed = json.dumps({"release": {"notes": "Choose a speed.\nSee photos sooner."}}).encode()
            file.write_bytes(feed)
            draft = dict(id=42, tag_name="v1.2.3", prerelease=False, draft=True, assets=[])
            asset = dict(name=file.name, state="uploaded", size=len(feed), digest="sha256:" + beta.digest(file))
            replies = [json.dumps(item) for item in [[[]], draft, draft, dict(draft, assets=[asset])]]
            with patch.object(beta.subprocess, "check_output", side_effect=replies) as api, \
                 patch.object(beta.subprocess, "run") as run, patch.object(beta.time, "sleep") as sleep, \
                 patch.object(beta, "download", return_value=feed):
                beta.publish("v1.2.3", "abc", {file.name: file})
            listing, create, stale, ready = api.call_args_list
            self.assertIn("--paginate", listing.args[0])
            self.assertIn("POST", create.args[0])
            self.assertIn("prerelease=false", create.args[0])
            self.assertIn("- Choose a speed.\n- See photos sooner.", next(arg for arg in create.args[0] if arg.startswith("body=")))
            self.assertEqual(stale.args[0][2], beta.API + "/42")
            self.assertEqual(stale, ready)
            sleep.assert_called_once_with(2)
            upload, publish = run.call_args_list
            self.assertIn("/42/assets?name=beta.json", upload.args[0][2])
            self.assertIn(beta.API + "/42", publish.args[0])
            self.assertIn("draft=false", publish.args[0])

    def test_resume_only_accepts_a_regular_release(self):
        item = dict(tag_name="v1.2.3", prerelease=False, draft=False, assets=[])
        for prerelease in (False, True):
            response = json.dumps([[dict(item, prerelease=prerelease)]])
            with patch.object(beta.subprocess, "check_output", return_value=response), patch.object(beta.subprocess, "run") as run:
                if prerelease:
                    with self.assertRaises(ValueError):
                        beta.publish("v1.2.3", "abc", {})
                else:
                    beta.publish("v1.2.3", "abc", {})
                run.assert_not_called()

    def test_live_check_waits_for_a_consistent_deployment_and_stops_on_persistent_drift(self):
        for has_nightly, count, last in [(False, 5, "/updates/beta.json"), (True, 6, "/updates/teams-nightly.json")]:
            with self.subTest(has_nightly=has_nightly), patch.object(Path, "is_file", return_value=has_nightly), \
                 patch.object(Path, "read_bytes", return_value=b"new"), patch.object(beta.time, "sleep") as sleep, \
                 patch.object(beta, "download", side_effect=[b"new", b"old"] + [b"new"] * count) as fetch:
                beta.check_live()
                sleep.assert_called_once_with(2)
                self.assertEqual(fetch.call_args_list[0], fetch.call_args_list[2])
                self.assertEqual(fetch.call_args.args[0], beta.SITE + last)
        with patch.object(Path, "read_bytes", return_value=b"new"), patch.object(beta.time, "sleep"), \
             patch.object(beta, "download", return_value=b"old"):
            with self.assertRaisesRegex(ValueError, "index.html still differs"):
                beta.check_live()

    def test_nightly_sequence_and_semver_ordering(self):
        self.assertEqual(beta.next_sequence(None, "0.1.69-nightly.1", "v0.1.69-nightly.1", channel="nightly"), 1)
        prev = feed("0.1.69-nightly.1", 1)
        self.assertEqual(beta.next_sequence(prev, "0.1.69-nightly.2", "v0.1.69-nightly.2", channel="nightly"), 2)
        self.assertEqual(beta.next_sequence(prev, "0.1.70-nightly.1", "v0.1.70-nightly.1", channel="nightly"), 2)
        self.assertTrue(beta.semver_key("0.1.68") < beta.semver_key("0.1.69-nightly.1") < beta.semver_key("0.1.69-nightly.2") < beta.semver_key("0.1.69"))
        for bad_v, bad_tag in [
            ("0.1.69", "v0.1.69"),
            ("0.1.69-nightly.0", "v0.1.69-nightly.0"),
            ("0.1.69-nightly.1", "v0.1.69-nightly.1"),
            ("0.1.68-nightly.5", "v0.1.68-nightly.5"),
        ]:
            with self.subTest(bad_v=bad_v), self.assertRaises(ValueError):
                beta.next_sequence(prev, bad_v, bad_tag, channel="nightly")

    def test_nightly_publish_marks_prerelease_and_not_latest(self):
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "nightly.json"
            body = json.dumps({"release": {"notes": "Nightly highlight."}}).encode()
            file.write_bytes(body)
            draft = dict(id=77, tag_name="v0.1.69-nightly.1", prerelease=True, draft=True, assets=[])
            asset = dict(name=file.name, state="uploaded", size=len(body), digest="sha256:" + beta.digest(file))
            replies = [json.dumps(item) for item in [[[]], draft, dict(draft, assets=[asset])]]
            with patch.object(beta.subprocess, "check_output", side_effect=replies) as api, \
                 patch.object(beta.subprocess, "run") as run, \
                 patch.object(beta, "download", return_value=body):
                beta.publish("v0.1.69-nightly.1", "abc", {file.name: file}, channel="nightly")
            create = api.call_args_list[1].args[0]
            self.assertIn("prerelease=true", create)
            self.assertIn("name=Teams v0.1.69-nightly.1 (Nightly)", create)
            patch_call = run.call_args_list[1].args[0]
            self.assertIn("prerelease=true", patch_call)
            self.assertIn("make_latest=false", patch_call)
