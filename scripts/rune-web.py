#!/usr/bin/env python3
"""Build or lint the web demo with the locked Rune paint patch."""
import json
import os
import subprocess
import sys

from rune_patches import APP, ROOT, paint_fix_config

WEB = APP / "web"
MANIFEST = "ui-rune/web/Cargo.toml"


def main():
    os.chdir(ROOT)
    subprocess.run(["bash", "scripts/prepare-anomaly.sh"], check=True)
    args = sys.argv[1:]
    metadata = [
        "cargo", "metadata", "--manifest-path", MANIFEST,
        "--format-version=1", "--filter-platform=wasm32-unknown-unknown",
    ]
    metadata.extend(arg for arg in args if arg in ("--locked", "--offline", "--frozen"))
    packages = json.loads(subprocess.check_output(metadata))["packages"]
    config = paint_fix_config(packages, manifest_dir=WEB, target_subdir="patched")
    manifest = [] if "--manifest-path" in args else ["--manifest-path", MANIFEST]
    os.execvp("cargo", ["cargo", *args[:1], "--config", str(config), *manifest, *args[1:]])


if __name__ == "__main__":
    main()
