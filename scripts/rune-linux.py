#!/usr/bin/env python3
"""Build with the Linux window patches against the locked Rune sources."""
import json
import os
import subprocess
import sys

from rune_patches import ROOT, patched_config


def main():
    os.chdir(ROOT)
    subprocess.run(["bash", "scripts/prepare-anomaly.sh"], check=True)
    args = sys.argv[1:]
    # Resolve the normal manifest first. This also fetches an uncached pin
    # and checks the real lockfile before deriving the Linux one.
    host = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
    metadata = ["cargo", "metadata", "--manifest-path", "ui-rune/Cargo.toml",
                "--format-version=1", f"--filter-platform={host}"]
    metadata.extend(arg for arg in args if arg in ("--locked", "--offline", "--frozen"))
    packages = json.loads(subprocess.check_output(metadata))["packages"]
    config = patched_config(packages)
    # Clippy starts a second Cargo process. Pass the configuration after
    # the subcommand so it checks the same patched crates as the build.
    os.execvp("cargo", ["cargo", *args[:1], "--config", str(config), *args[1:]])


if __name__ == "__main__":
    main()
