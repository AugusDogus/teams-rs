"""Run from the private timer installation. The public checkout is data only."""

import argparse
import contextlib
import fcntl
import json
import os
import re
import runpy
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path

from score import readings, regressions, unstable

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import beta

release_check = runpy.run_path(str(SCRIPTS / "bench-release.py"))
DEFAULT_GCP_ZONES = (
    "us-central1-a,us-central1-b,us-central1-c,"
    "us-east1-b,us-east1-c,us-east1-d,"
    "us-east4-a,us-east4-c,"
    "us-west1-a,us-west1-b,us-west1-c,"
    "us-west4-a,us-west4-c,"
    "northamerica-northeast1-b,northamerica-northeast1-c,"
    "northamerica-northeast2-a,northamerica-northeast2-b,"
    "europe-west4-a,europe-west4-b,europe-west4-c,"
    "europe-west1-b,europe-west1-c,"
    "europe-west3-a,europe-west3-b,"
    "europe-west2-a,europe-west2-b"
)
BASE = "551c6e171b8464a0a6e6730db5007b489ea85838"
ROOT = Path.home() / ".local/share/teams-bench"
RESULTS = ROOT / "reports"
# Keep ephemeral g2-standard-4 runs (~$1.80 each) comfortably below monthly cloud credits.
DEFAULT_MAX_MONTHLY_GCP_RUNS = 25


def monthly_gcp_log(month=None):
    ym = month or time.strftime("%Y-%m", time.gmtime())
    return RESULTS / f"gcp-runs-{ym}.log"


def check_monthly_gcp_budget(month=None):
    raw = os.environ.get("TEAMS_BENCH_MAX_MONTHLY_RUNS", str(DEFAULT_MAX_MONTHLY_GCP_RUNS)).strip()
    limit = int(raw)
    if limit <= 0:
        raise RuntimeError("TEAMS_BENCH_MAX_MONTHLY_RUNS must be positive")
    log = monthly_gcp_log(month)
    used = len([line for line in log.read_text().splitlines() if line.strip()]) if log.exists() else 0
    if used >= limit:
        raise RuntimeError(f"Monthly GCP benchmark cap reached ({used}/{limit} runs in {log.stem}); skipping VM launch")
    return log, used, limit


def record_monthly_gcp_run(log, name, zone, model):
    log.parent.mkdir(parents=True, exist_ok=True)
    stamp = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    with log.open("a") as f:
        f.write(f"{stamp} {name} {zone} {model}\n")


def run(*args):
    return subprocess.check_output(args, text=True).strip()


def git(*args):
    return run("git", *args)


def api(path):
    return json.loads(run("gh", "api", f"repos/{beta.REPOSITORY}/{path}"))


def sync():
    if git("status", "--porcelain"):
        raise ValueError("Uncommitted benchmark work in the private checkout")
    git("fetch", "-q", "--no-tags", "origin", "main")
    git("switch", "--quiet", "--detach", "origin/main")
    if beta.PUBLIC_KEY.read_bytes() != (SCRIPTS.parent / beta.PUBLIC_KEY).read_bytes():
        raise ValueError("Review the new beta verification key before measuring binaries")


def feed_at(commit):
    return json.loads(git("show", f"{commit}:{beta.FEED}"))


def promotions():
    previous = feed_at(BASE)
    for commit in git(
        "log", "--first-parent", "--reverse", "--format=%H", BASE + "..HEAD", "--", beta.FEED
    ).splitlines():
        feed = feed_at(commit)
        if feed == previous:
            continue
        version = feed["release"]["version"]
        if beta.next_sequence(previous, version, f"v{version}") != feed["sequence"]:
            raise ValueError("Gap in signed beta sequence")
        yield previous, feed
        previous = feed


def tag_commit(tag):
    obj = api("git/ref/tags/" + tag)["object"]
    for _ in range(4):
        if obj["type"] == "commit":
            return obj["sha"]
        if obj["type"] != "tag":
            raise ValueError(f"Unexpected tag target type {obj['type']!r} for {tag}")
        obj = api("git/tags/" + obj["sha"])["object"]
    raise ValueError(f"Annotated tag chain too deep for {tag}")


def metadata(feed):
    version = feed["release"]["version"]
    beta.version_tuple(version)
    tag = "v" + version
    release = api(f"releases/tags/{tag}")
    commit = release["target_commitish"]
    if (
        release["draft"]
        or release["prerelease"]
        or release["tag_name"] != tag
        or not re.fullmatch("[a-f0-9]{40}", commit)
    ):
        raise ValueError(f"Expected the published release {tag}")
    if tag_commit(tag) != commit:
        raise ValueError("Public release and tag disagree")
    if json.loads(beta.download(f"{beta.REPO}/releases/download/{tag}/beta.json")) != feed:
        raise ValueError("Release and promoted manifest disagree")
    runs = api(f"actions/workflows/release.yml/runs?head_sha={commit}&status=success")["workflow_runs"]
    for workflow in runs:
        if workflow["head_branch"] == tag and workflow["head_sha"] == commit:
            jobs = api(f"actions/runs/{workflow['id']}/jobs")["jobs"]
            success = {j["name"] for j in jobs if j["conclusion"] == "success"}
            if {"publish", "deploy"} <= success:
                break
    else:
        raise ValueError(f"Waiting for the production release of {tag}")
    cargo = tomllib.loads(git("show", commit + ":ui-rune/Cargo.toml"))
    if cargo["package"]["version"] != version:
        raise ValueError("Tag differs from app version")
    return {
        "version": version,
        "sequence": feed["sequence"],
        "commit": commit,
        "rune": cargo["dependencies"]["rune"]["rev"],
        "workflow": workflow["id"],
        "archive_sha256": feed["release"]["targets"]["linux-x64-tar"]["sha256"],
    }


def lab_dir():
    default = "/var/lib/teams-bench/release" if os.environ.get("TEAMS_BENCH_GCP_PROJECT") else "/mnt/cache/dev/teams-release-bench"
    return os.environ.get("TEAMS_BENCH_LAB", default)


@contextlib.contextmanager
def lab_connection():
    project = os.environ.get("TEAMS_BENCH_GCP_PROJECT", "").strip()
    if not project:
        host = os.environ["TEAMS_BUILD_HOST"]
        ssh = ["ssh", "-oBatchMode=yes", "-oServerAliveInterval=30", host]
        yield host, ssh, None, False
        return

    budget_log, used, limit = check_monthly_gcp_budget()
    gcloud = os.environ.get("TEAMS_BENCH_GCLOUD", str(Path.home() / ".local/bin/gcloud"))
    snapshot = os.environ.get("TEAMS_BENCH_GCP_SNAPSHOT", "teams-bench-lab-v2")
    machine = os.environ.get("TEAMS_BENCH_GCP_MACHINE", "g2-standard-4")
    zones = [z.strip() for z in os.environ.get("TEAMS_BENCH_GCP_ZONES", DEFAULT_GCP_ZONES).split(",") if z.strip()]
    user = os.environ.get("TEAMS_BENCH_GCP_USER", os.environ.get("USER", "augie"))
    ssh_key = os.environ.get("TEAMS_BENCH_GCP_SSH_KEY", str(Path.home() / ".ssh/google_compute_engine"))
    # Stopping the service unwinds the run, which deletes the machine.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    name = f"teams-bench-run-{os.getpid()}-{int(time.time())}"
    chosen_zone = None
    last_err = ""
    models = [m.strip().upper() for m in os.environ.get("TEAMS_BENCH_GCP_MODELS", "STANDARD,SPOT").split(",") if m.strip()]
    for model in models:
        for zone in zones:
            cmd = [
                gcloud,
                "compute",
                "instances",
                "create",
                name,
                f"--project={project}",
                f"--zone={zone}",
                f"--machine-type={machine}",
                f"--provisioning-model={model}",
                "--maintenance-policy=TERMINATE",
                f"--source-snapshot={snapshot}",
                "--boot-disk-size=50GB",
                "--boot-disk-type=pd-balanced",
                "--boot-disk-auto-delete",
                "--quiet",
            ]
            if model == "SPOT":
                cmd.append("--instance-termination-action=DELETE")
            proc = subprocess.run(cmd, text=True, capture_output=True)
            if proc.returncode == 0:
                chosen_zone = zone
                record_monthly_gcp_run(budget_log, name, zone, model)
                print(
                    f"Started ephemeral {model} benchmark VM {name} in {zone} ({used + 1}/{limit} monthly runs)",
                    file=sys.stderr,
                )
                break
            last_err = (proc.stderr or proc.stdout).strip()
            if any(
                s in last_err
                for s in (
                    "ZONE_RESOURCE_POOL_EXHAUSTED",
                    "stockout",
                    "does not have enough resources",
                    "does not exist in zone",
                )
            ):
                print(f"Zone {zone} has no {machine} {model} capacity, trying next", file=sys.stderr)
                continue
            raise RuntimeError(f"Failed creating {name} ({model}) in {zone}: {last_err}")
        if chosen_zone:
            break
    if not chosen_zone:
        raise RuntimeError(f"No {machine} capacity across zones ({', '.join(zones)}): {last_err}")

    try:
        ip = run(
            gcloud,
            "compute",
            "instances",
            "describe",
            name,
            f"--project={project}",
            f"--zone={chosen_zone}",
            "--format=value(networkInterfaces[0].accessConfigs[0].natIP)",
        )
        host = f"{user}@{ip}"
        ssh_opts = [
            "-i",
            ssh_key,
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=no",
            "-oUserKnownHostsFile=/dev/null",
            "-oConnectTimeout=5",
            "-oServerAliveInterval=30",
        ]
        ssh = ["ssh", *ssh_opts, host]
        for _ in range(30):
            if subprocess.run([*ssh, "true"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0:
                break
            time.sleep(3)
        else:
            raise RuntimeError(f"Timed out waiting for SSH on {name} ({ip})")
        subprocess.run([*ssh, "sudo touch /tmp/teams-bench-active"], check=True)
        rsync_e = "ssh " + " ".join(shlex.quote(o) for o in ssh_opts)
        yield host, ssh, rsync_e, True
    finally:
        print(f"Deleting ephemeral benchmark VM {name} in {chosen_zone}", file=sys.stderr)
        subprocess.run(
            [gcloud, "compute", "instances", "delete", name, f"--project={project}", f"--zone={chosen_zone}", "--quiet"],
            check=False,
        )


def measure(before, after, check_only=False):
    lab = lab_dir()
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp)
        if not check_only:
            for name, feed in (("previous", before), ("current", after)):
                release_check["fetch"](feed, path / (name + ".tar.zst"))
        stage = path / "scripts"
        stage.mkdir()
        for script in (SCRIPTS / "bench").glob("*"):
            if script.suffix in (".sh", ".py"):
                shutil.copy(script, stage)
        for name in ("bench-linux.py", "bench-rune.py", "rune_inspector.py", "callharness/native-session.sh"):
            shutil.copy(SCRIPTS / name, stage)
        with lab_connection() as (host, ssh, rsync_e, use_sudo):
            sudo_prefix = "sudo " if use_sudo else ""
            scratch = run(*ssh, f"{sudo_prefix}mktemp -d {lab}/run.XXXXXXXX")
            if not re.fullmatch(re.escape(lab) + r"/run\.[a-zA-Z0-9]{8}", scratch):
                raise ValueError("Invalid benchmark workspace")
            try:
                rsync_cmd = ["rsync", "-a"]
                if rsync_e:
                    rsync_cmd.extend(["-e", rsync_e])
                if use_sudo:
                    rsync_cmd.append("--rsync-path=sudo rsync")
                rsync_cmd.extend([tmp + "/", host + ":" + scratch + "/"])
                subprocess.run(rsync_cmd, check=True)
                if check_only:
                    subprocess.run(
                        [*ssh, f"{sudo_prefix}bash -c {shlex.quote(f'cd {scratch} && bash scripts/remote.sh --check')}"],
                        check=True,
                    )
                    return {"checked": True}
                inner = f"cd {scratch} && flock -w 120 ../run.lock timeout 4h bash scripts/remote.sh >&2 && cat result.json"
                remote_cmd = f"sudo bash -c {shlex.quote(inner)}" if use_sudo else inner
                return json.loads(run(*ssh, remote_cmd))
            finally:
                subprocess.run([*ssh, f"{sudo_prefix}rm -rf -- {scratch}"], check=False)


def review(data):
    current = data["clients"]
    for key in ("teams", "previous", "chrome", "teams-for-linux"):
        readings(current[key])
    issues = regressions(readings(current["previous"]), readings(current["teams"]))
    for key, row in current.items():
        if flags := unstable(row):
            issues[f"unstable.{key}"] = flags
    stats = data["offline_ms"]
    for metric in release_check["slower"](stats["previous"], stats["teams"]):
        issues["offline." + metric] = "requires repeat"
    return issues


def report(samples, before, after):
    result = {**samples, "previous_release": metadata(before), "release": metadata(after)}
    result["review"] = review(result)
    result["method"] = json.loads((SCRIPTS / "bench/method.json").read_text())
    return result


def current_live(feed):
    if api("releases/latest")["tag_name"] != "v" + feed["release"]["version"]:
        raise ValueError("Latest release changed during measurement")
    if json.loads(beta.download(beta.SITE + "/updates/teams-beta.json")) != feed:
        raise ValueError("Wait for the promoted feed")


def publish(data, measured):
    version = data["release"]["version"]
    sync()
    # A release can ship during the two-hour run. Advance the chart independently,
    # but only on the current live site and for a release still in its history.
    feed = feed_at("HEAD")
    if measured != feed and not any(after == measured for _, after in promotions()):
        raise ValueError("Measured release is missing from the current promotion history")
    markers = re.findall(r'<p data-benchmark="([^"]+)">', Path("site/index.html").read_text())
    if len(markers) != 1:
        raise ValueError("Expected one measured version on the benchmark chart")
    if beta.version_tuple(version) < beta.version_tuple(markers[0]):
        print("Newer measurements already published, keeping the current chart")
        return
    current_live(feed)
    name = f"stories/linux-{version}.json"
    source = Path("site", name)
    if not source.exists():
        beta.check_live()
        source.write_text(json.dumps(data, indent=2, allow_nan=False) + "\n")
        run("bun", SCRIPTS / "bench-site.mjs", version)
        run("bun", SCRIPTS / "bench-site.mjs", "--check")
        git("add", source, "site/index.html", "site/stories/measurements.js")
        git("diff", "--cached", "--check")
        git("commit", "-m", f"Refresh Linux measurements for v{version}")
        git("push", "origin", "HEAD:main")
    elif json.loads(source.read_bytes()) != data:
        raise ValueError("Release already has different public samples")
    else:
        # A failed deploy may leave the report on main. Revalidate before retrying.
        run("bun", SCRIPTS / "bench-site.mjs", "--check", version)
    git("fetch", "-q", "--no-tags", "origin", "main")
    if git("rev-parse", "HEAD:site") != git("rev-parse", "origin/main:site"):
        raise ValueError("Site changed before deployment")
    current_live(feed)
    if beta.download(beta.SITE + "/") != Path("site/index.html").read_bytes():
        with tempfile.TemporaryDirectory() as deploy:
            tar = subprocess.check_output(["git", "archive", "HEAD:site"])
            subprocess.run(["tar", "xf", "-"], cwd=deploy, input=tar, check=True)
            subprocess.run(["vercel", "deploy", "--prod", "--yes"], cwd=deploy, check=True)
    beta.check_live()
    for asset in (name, "stories/measurements.js"):
        if beta.download(beta.SITE + "/" + asset) != Path("site", asset).read_bytes():
            raise ValueError(f"Production differs for {asset}")


def process(before, after, no_publish=False):
    version = after["release"]["version"]
    path = RESULTS / (version + ".json")
    if path.with_suffix(".done").exists() or path.with_suffix(".review").exists():
        return
    if not path.exists():
        metadata(after)
        if after == feed_at("HEAD"):
            current_live(after)
        result = report(measure(before, after), before, after)
        path.with_suffix(".tmp").write_text(json.dumps(result, allow_nan=False))
        path.with_suffix(".tmp").replace(path)
    data = json.loads(path.read_bytes())
    if data["release"] != metadata(after) or data["previous_release"] != metadata(before):
        raise ValueError("Saved report has a different release identity")
    if issues := review(data):
        path.with_suffix(".review").write_text(json.dumps(issues))
        raise ValueError(f"Check v{version} regression candidates: {', '.join(issues)}")
    if no_publish:
        print(f"Saved validated v{version} report to {path} (--no-publish)")
        return
    publish(data, after)
    path.with_suffix(".done").touch()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Read-only verification of the newest promotion")
    parser.add_argument("--smoke", action="store_true", help="Boot the lab VM, run remote.sh --check, and tear down")
    parser.add_argument("--no-publish", action="store_true", help="Measure and validate without pushing or deploying")
    parser.add_argument("--latest-only", action="store_true", help="Process only the newest promotion")
    args = parser.parse_args()
    os.umask(0o077)
    RESULTS.mkdir(exist_ok=True)
    with (ROOT / "run.lock").open("w") as lock, contextlib.chdir(ROOT / "public"):
        if not args.check:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                print("A release comparison is already running")
                return
        sync()
        history = list(promotions())
        if args.check:
            before, after = history[-1]
            current_live(after)
            print(metadata(before), metadata(after))
            return
        if args.smoke:
            before, after = history[-1]
            print(measure(before, after, check_only=True))
            return
        targets = [history[-1]] if args.latest_only else history
        for before, after in targets:
            process(before, after, no_publish=args.no_publish)


if __name__ == "__main__":
    main()
