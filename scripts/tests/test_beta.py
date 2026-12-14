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
        text = f'[v{old} prerelease]({beta.REPO}/releases/tag/v{old})\n' \
               f'{beta.REPO}/releases/download/v{old}/Teams-{old}-macos-x64.dmg\n' \
               f'From v{old}, v0.1.0 or v0.1.20'
        changed = beta.links(text, old, new)
        self.assertIn(f'[v{new} prerelease]({beta.REPO}/releases/tag/v{new})', changed)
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
            partial = dict(id=13, draft=True, assets=assets[:1])
            complete = dict(partial, assets=assets)
            with patch.object(beta, "github_release", side_effect=[partial, complete]), \
                 patch.object(beta.subprocess, "run") as run, \
                 patch.object(beta, "download", side_effect=[p.read_bytes() for p in files.values()]):
                beta.publish("v1.2.3", "abc", files)
                upload, publish = run.call_args_list
                self.assertEqual(upload.args[0][-1], files["teams.AppImage"])
                self.assertNotIn(files["beta.json"], upload.args[0])
                self.assertIn("draft=false", publish.args[0])
            with patch.object(beta, "github_release", return_value=partial), \
                 patch.object(beta.subprocess, "run") as run:
                with self.assertRaisesRegex(ValueError, "Incomplete draft"):
                    beta.publish("v1.2.3", "abc", files)
                self.assertEqual(run.call_count, 1)
                self.assertEqual(run.call_args.args[0][2], "upload")
            with patch.object(beta, "github_release", return_value=dict(complete, draft=False)), \
                 patch.object(beta.subprocess, "run") as run, patch.object(beta, "download", return_value=b"wrong"):
                with self.assertRaisesRegex(ValueError, "public download"):
                    beta.publish("v1.2.3", "abc", files)
                run.assert_not_called()
