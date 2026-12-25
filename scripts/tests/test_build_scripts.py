"""The scripts that build and draw on another machine, run with stand-ins
for ssh, docker and rsync: the "other machine" is a temporary directory."""

import os
import shutil
import signal
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

scripts = Path(__file__).parents[1]


class Scripts(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.host = self.root / "host"
        self.bin = self.root / "bin"
        for directory in (self.root / "scripts", self.root / "ui-rune", self.host, self.bin):
            directory.mkdir()
        shutil.copy(scripts / "remote-build.Dockerfile", self.root / "scripts")
        self.stub("ssh", 'for last; do :; done; cd "$HOST_DIR" && exec bash -c "$last"')
        self.stub("docker", '[ "$1" = run ] || exit 0; while [ "$1" != -c ]; do case "$1" in -e) export "$2" ;; esac; shift; done; exec bash -c "$2"')
        self.stub("rsync", 'echo "$*" >> "$HOST_DIR/rsync.log"')

    def stub(self, name, body):
        path = self.bin / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("#!/bin/bash\n" + body + "\n")
        path.chmod(0o755)

    def run_script(self, name, *args):
        shutil.copy(scripts / name, self.root / "scripts")
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", HOST_DIR=str(self.host), TEAMS_BUILD_HOST="host",
                   TEAMS_BUILD_DIR=str(self.host), TEAMS_BUILD_JOBS="1")
        return subprocess.run(["bash", self.root / "scripts" / name, *args], env=env, text=True, capture_output=True, timeout=60)

    def test_a_quiet_build_command_succeeds_and_a_failed_one_does_not(self):
        for status in (0, 7):
            self.stub("cargo", f"exit {status}")
            self.assertEqual(self.run_script("remote-build.sh", "check", "-q").returncode, status)

    def test_a_build_argument_with_a_space_stays_one(self):
        self.stub("cargo", 'printf "<%s>\\n" "$@"')
        self.assertIn("<two words>", self.run_script("remote-build.sh", "test", "--", "--skip", "two words").stdout)

    def test_remote_build_prunes_stale_target_caches_while_keeping_recent_and_newest_hashes(self):
        self.stub("cargo", "exit 0")
        now = int(os.path.getmtime(self.host))
        old = now - 5 * 86400
        inc_old = self.host / "ui-rune/target/debug/incremental/old-session"
        inc_new = self.host / "ui-rune/target/debug/incremental/new-session"
        for d in (inc_old, inc_new):
            d.mkdir(parents=True)
        os.utime(inc_old, (old, old))
        # Five old hashes for one package: newest 4 stay, oldest 5th is pruned.
        pkg = self.host / "ui-rune/target/debug/build/teams-rune"
        hashes = [pkg / f"h{i}" for i in range(5)]
        for i, h in enumerate(hashes):
            h.mkdir(parents=True)
            t = old - (4 - i) * 60
            os.utime(h, (t, t))
        # Single old hash for an unchanged dependency is always kept.
        single = self.host / "ui-rune/target/debug/build/ort-sys/only"
        single.mkdir(parents=True)
        os.utime(single, (old, old))
        self.assertEqual(self.run_script("remote-build.sh", "check").returncode, 0)
        self.assertFalse(inc_old.exists())
        self.assertTrue(inc_new.exists())
        self.assertFalse(hashes[0].exists())
        for h in hashes[1:]:
            self.assertTrue(h.exists())
        self.assertTrue(single.exists())

    def test_a_failed_tear_install_does_not_run_the_tear_before_it(self):
        text = (scripts / "tear.sh").read_text().replace("/root/.cache", str(self.host / "cache"))
        shutil.copytree(scripts.parent / "ui-rune", self.root / "ui-rune", dirs_exist_ok=True, ignore=lambda d, names: [n for n in names if n != "Cargo.toml"])
        self.stub("cargo", "echo no network >&2; exit 101")
        self.stub("../host/cache/tear/bin/tear", "echo the old tear ran")
        (self.root / "scripts/tear.sh").write_text(text)
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", HOST_DIR=str(self.host), TEAMS_BUILD_HOST="host", TEAMS_BUILD_DIR=str(self.host))
        ran = subprocess.run(["bash", self.root / "scripts/tear.sh", "--no-build"], env=env, text=True, capture_output=True, timeout=60)
        self.assertEqual((ran.returncode, ran.stdout), (3, ""))
        self.assertIn("no network", ran.stderr)

    def snapped(self, teams):
        self.stub("../host/ui-rune/target/release/teams", teams)
        kept = self.host / "ui-rune/target/rune-snap-all/base/dark/chat.png"
        kept.parent.mkdir(parents=True)
        kept.touch()
        return kept

    def test_a_mistyped_scene_leaves_the_saved_stills_alone(self):
        kept = self.snapped('case "$*" in *--list-scenes) echo chat ;; esac')
        ran = self.run_script("rune-snap-all.sh", "base", "chta")
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn("chta", ran.stderr)
        self.assertTrue(kept.exists())
        self.assertFalse((self.host / "rsync.log").exists(), "nothing is fetched over the stills here")

    def test_a_scene_that_does_not_draw_fails_the_set(self):
        self.snapped('case "$*" in *--list-scenes) echo chat ;; *) exit 1 ;; esac')
        self.assertNotEqual(self.run_script("rune-snap-all.sh", "base", "chat").returncode, 0)
        self.assertTrue((self.host / "rsync.log").exists(), "its .err is fetched")

    def test_stopping_a_benchmark_deletes_its_machine(self):
        self.stub("gcloud", 'echo "$3" >> "$HOST_DIR/gcloud.log"; [ "$3" != describe ] || echo 192.0.2.1')
        self.stub("ssh", "exit 0")
        program = textwrap.dedent(f"""
            import runpy, sys, time
            sys.path.insert(0, {str(scripts / "bench")!r})
            lab = runpy.run_path({str(scripts / "bench/controller.py")!r})["lab_connection"]
            with lab():
                print("up", flush=True)
                time.sleep(30)
        """)
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", HOME=str(self.root), HOST_DIR=str(self.host),
                   TEAMS_BENCH_GCP_PROJECT="fixture", TEAMS_BENCH_GCLOUD=str(self.bin / "gcloud"))
        with subprocess.Popen([sys.executable, "-B", "-c", program], env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as run:
            self.assertEqual(run.stdout.readline(), "up\n")
            run.send_signal(signal.SIGTERM)
            run.wait(20)
        self.assertEqual((self.host / "gcloud.log").read_text().split(), ["create", "describe", "delete"])


if __name__ == "__main__":
    unittest.main()
