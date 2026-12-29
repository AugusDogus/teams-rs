"""Validate, publish and promote one Teams beta. Run from the repository root."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import tomllib

REPOSITORY = "AugusDogus/teams-rs"
REPO = f"https://github.com/{REPOSITORY}"
API = f"repos/{REPOSITORY}/releases"
FEED = Path("site/updates/teams-beta.json")
NIGHTLY_FEED = Path("site/updates/teams-nightly.json")
CHANNELS = ("beta", "nightly")
PUBLIC_KEY = Path("ui-rune/src/updates/beta.pub")
SITE = "https://teams.rs"
TARGETS = {
    "linux-x64-appimage": "teams.AppImage",
    "linux-x64-tar": "Teams-{}-linux-x64.tar.zst",
    "linux-x64-zst": "Teams-{}-linux-x64-update.tar.zst",
    "macos-arm64-dmg": "Teams-{}-macos-arm64.dmg",
    "macos-arm64-zst": "Teams-{}-macos-arm64.tar.zst",
    "macos-x64-dmg": "Teams-{}-macos-x64.dmg",
    "macos-x64-zst": "Teams-{}-macos-x64.tar.zst",
    "windows-x64-zip": "Teams-{}-windows-x64.zip",
    "windows-x64-zst": "Teams-{}-windows-x64.tar.zst",
}


def feed_path(channel="beta"):
    if channel == "beta":
        return FEED
    if channel == "nightly":
        return NIGHTLY_FEED
    raise ValueError(f"Unsupported update channel {channel!r}")


def version_tuple(version):
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version):
        raise ValueError(f"Expected a numeric desktop version, got {version!r}")
    return tuple(map(int, version.split(".")))


def semver_key(version):
    if match := re.fullmatch(r"((?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2})(?:-nightly\.([1-9][0-9]*))?", version):
        base = tuple(map(int, match.group(1).split(".")))
        nightly = match.group(2)
        return (*base, 0, int(nightly)) if nightly is not None else (*base, 1, 0)
    raise ValueError(f"Expected X.Y.Z or X.Y.Z-nightly.N version, got {version!r}")


def check_channel_version(version, channel="beta"):
    if channel == "beta":
        version_tuple(version)
        return semver_key(version)
    if channel == "nightly":
        if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}-nightly\.[1-9][0-9]*", version):
            raise ValueError(f"Expected a nightly version X.Y.Z-nightly.N, got {version!r}")
        return semver_key(version)
    raise ValueError(f"Unsupported update channel {channel!r}")


def next_sequence(previous, version, tag, channel="beta"):
    if tag != f"v{version}":
        raise ValueError(f"Tag {tag} must match the app version {version} and advance the published {channel}")
    key = check_channel_version(version, channel)
    if previous is None:
        if channel != "nightly":
            raise ValueError("Missing previous beta feed")
        return 1
    if key <= semver_key(previous["release"]["version"]):
        raise ValueError(f"Tag {tag} must match the app version {version} and advance the published {channel}")
    sequence = previous["sequence"]
    if type(sequence) is not int or not 0 < sequence < 2**64 - 1:
        raise ValueError(f"Invalid previous {channel} sequence")
    return sequence + 1


def check_current(previous, new, current):
    # Publishing GitHub, pushing the links and deploying can fail independently.
    if current != previous and current != new:
        raise ValueError("The update feed changed independently. Check the live version and sequence before retrying.")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def download(url):
    # curl can discard a partial attempt when writing to a file instead of a pipe.
    with tempfile.TemporaryDirectory() as tmp:
        dest = Path(tmp) / "download"
        subprocess.run(["curl", "--proto", "=https", "-fsSL", "--retry", "5", "--retry-all-errors",
                        "--retry-max-time", "120", "--max-time", "180", "--output", dest, url], check=True)
        return dest.read_bytes()


def verify_target(file, entry, version, sequence, target, channel="beta"):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

    name = TARGETS[target].format(version)
    size = file.stat().st_size
    sha = digest(file)
    if (entry["url"], entry["size"], entry["sha256"]) != (f"{REPO}/releases/download/v{version}/{name}", size, sha):
        raise ValueError(f"Update URL, length or checksum mismatch for {name}")
    public = Ed25519PublicKey.from_public_bytes(PUBLIC_KEY.read_bytes())
    message = f"rune-update-v1\0target\0teams-rune\0desktop\0{channel}\0{sequence}\0{version}\0{target}\0{size}\0sha256:{sha}\0"
    public.verify(base64.b64decode(entry["signature"], validate=True), message.encode())


def verify(directory, version, sequence, channel="beta"):
    manifest_name = f"{channel}.json"
    feed = json.loads((directory / manifest_name).read_bytes())
    release = feed["release"]
    if (feed["schema"], feed["app"], feed["artifact"], feed["channel"], feed["sequence"],
        release["version"], release["rollout_percent"]) != (1, "teams-rune", "desktop", channel, sequence, version, 100):
        raise ValueError(f"Unexpected signed {channel} identity, sequence or version")
    if set(release["targets"]) != TARGETS.keys():
        raise ValueError("Unexpected update targets")
    files = {name: directory / name for name in ["SHA256SUMS", manifest_name]}
    for target, pattern in TARGETS.items():
        name = pattern.format(version)
        file = files[name] = directory / name
        verify_target(file, release["targets"][target], version, sequence, target, channel=channel)
    sums = "".join(f"{digest(files[name])}  {name}\n" for name in sorted(files) if name != "SHA256SUMS")
    if set(directory.iterdir()) != set(files.values()) or files["SHA256SUMS"].read_text() != sums:
        raise ValueError("Unexpected release contents or inconsistent SHA256SUMS")
    return files


def missing_assets(assets, expected):
    missing = expected.copy()
    for asset in assets:
        file = missing.pop(asset["name"], None)
        if (file is None or asset["state"] != "uploaded" or asset["size"] != file.stat().st_size
                or asset["digest"] != "sha256:" + digest(file)):
            raise ValueError(f"Conflicting release asset {asset['name']}. Inspect the release before retrying.")
    return list(missing.values())


def github_release(tag, *, prerelease=False):
    # The releases-by-tag API omits drafts.
    pages = json.loads(subprocess.check_output(["gh", "api", API, "--paginate", "--slurp"]))
    matches = [item for page in pages for item in page if item["tag_name"] == tag]
    if len(matches) > 1 or (matches and bool(matches[0]["prerelease"]) != prerelease):
        raise ValueError(f"Unexpected release already present for {tag}")
    return matches[0] if matches else None


def create_draft(tag, sha, highlights, *, prerelease=False):
    notes = (f"[Downloads and installation]({REPO}#download) · "
             f"[Checksums]({REPO}/releases/download/{tag}/SHA256SUMS)\n\n"
             "The macOS builds are signed ad hoc and lack notarization. The Windows preview is unsigned.")
    if highlights:
        bullets = "\n".join(f"- {line}" for line in highlights.splitlines())
        notes = f"## What's changed\n\n{bullets}\n\n{notes}"
    title = f"Teams {tag} (Nightly)" if prerelease else f"Teams {tag}"
    flag = "true" if prerelease else "false"
    # The releases list can lag creation. Use the POST response for all uploads.
    return json.loads(subprocess.check_output([
        "gh", "api", API, "-X", "POST", "-f", f"tag_name={tag}", "-f", f"target_commitish={sha}",
        "-f", f"name={title}", "-f", f"body={notes}", "-F", f"prerelease={flag}", "-F", "draft=true",
    ]))


def upload(release_id, file):
    url = f"https://uploads.github.com/{API}/{release_id}/assets?name={file.name}"
    subprocess.run(["gh", "api", url, "-X", "POST", "-H", "Content-Type: application/octet-stream",
                    "--silent", "--input", file], check=True)


def wait_for_draft(release_id, tag, files, *, prerelease=False):
    delays = (0, 2, 4, 8, 16, 30)
    for delay in delays:
        if delay:
            time.sleep(delay)
        try:
            item = json.loads(subprocess.check_output(["gh", "api", f"{API}/{release_id}"]))
        except subprocess.CalledProcessError:
            if delay == delays[-1]:
                raise
            continue
        if item["tag_name"] != tag or bool(item["prerelease"]) != prerelease or not item["draft"]:
            raise ValueError(f"Unexpected change to the draft for {tag}")
        if not missing_assets(item["assets"], files):
            return
    raise ValueError(f"Incomplete draft for {tag}. Check uploads and rerun the publish job.")


def publish(tag, sha, files, *, channel="beta"):
    prerelease = channel == "nightly"
    manifest_name = f"{channel}.json"
    item = github_release(tag, prerelease=prerelease)
    if not item:
        feed = json.loads(files[manifest_name].read_bytes())
        item = create_draft(tag, sha, feed["release"].get("notes"), prerelease=prerelease)
    if item["tag_name"] != tag or bool(item["prerelease"]) != prerelease:
        raise ValueError(f"Unexpected release for {tag}")
    missing = missing_assets(item["assets"], files)
    if item["draft"]:
        for file in missing:
            upload(item["id"], file)
        wait_for_draft(item["id"], tag, files, prerelease=prerelease)
        flag = "true" if prerelease else "false"
        latest = "false" if prerelease else "true"
        subprocess.run(["gh", "api", "-X", "PATCH", f"{API}/{item['id']}", "-F", "draft=false",
                        "-F", f"prerelease={flag}", "-f", f"make_latest={latest}", "--silent"], check=True)
    elif missing:
        raise ValueError(f"Published release {tag} is incomplete. Refusing to modify it.")
    verify_downloads(tag, files)


def verify_downloads(tag, files):
    for name, file in files.items():
        data = download(f"{REPO}/releases/download/{tag}/{name}")
        if hashlib.sha256(data).hexdigest() != digest(file):
            raise ValueError(f"The public download for {name} differs from the verified package")


def check_live():
    # A new alias may briefly return the previous deployment with HTTP 200.
    # Recheck the whole set together, including the legacy updater and nightly feed when present.
    paths = ["index.html", "teams-demo.js", "teams-demo.wasm", "updates/teams-beta.json", "updates/beta.json"]
    if NIGHTLY_FEED.is_file():
        paths.append("updates/teams-nightly.json")
    expected = {name: (Path("site") / name).read_bytes() for name in paths}
    for delay in (0, 2, 4, 8, 16, 30, 60):
        if delay:
            time.sleep(delay)
        for name, content in expected.items():
            if download(SITE + "/" + ("" if name == "index.html" else name)) != content:
                print(f"Waiting for the live {name} to match the release", flush=True)
                break
        else:
            return
    raise ValueError(f"The live {name} still differs from the release. Check the Vercel production alias.")


def links(text, old, new):
    for prefix in (f"{REPO}/releases/tag/v", f"{REPO}/releases/download/v", "[v", ">v"):
        text = re.sub(re.escape(prefix + old) + r'(?=/|\)|"| release\]|</a>)', prefix + new, text)
    return text.replace(f"/v{new}/Teams-{old}-", f"/v{new}/Teams-{new}-")


def git_feed_at(sha, path):
    proc = subprocess.run(["git", "show", f"{sha}:{path}"], capture_output=True)
    if proc.returncode != 0:
        return None
    return json.loads(proc.stdout)


def promote(directory, tag, sha, *, channel="beta"):
    version = tag.removeprefix("v")
    check_channel_version(version, channel)
    if subprocess.check_output(["git", "rev-parse", f"refs/tags/{tag}^{{commit}}"], text=True).strip() != sha:
        raise ValueError("The tag no longer points to the tested commit")
    # GitHub can implicitly create a missing tag on publication. Require the admin's tag.
    remote = subprocess.check_output(["gh", "api", f"repos/{REPOSITORY}/commits/refs/tags/{tag}", "--jq", ".sha"], text=True)
    if remote.strip() != sha:
        raise ValueError("The protected GitHub tag no longer points to the tested commit")
    subprocess.run(["git", "merge-base", "--is-ancestor", sha, "HEAD"], check=True)
    target_feed = feed_path(channel)
    previous = git_feed_at(sha, target_feed)
    if channel == "nightly":
        prod = git_feed_at(sha, FEED)
        if not prod or semver_key(version) <= semver_key(prod["release"]["version"]):
            raise ValueError(f"Nightly {version} must advance past production {prod['release']['version'] if prod else 'unknown'}")
    sequence = next_sequence(previous, version, tag, channel=channel)
    files = verify(directory / "release", version, sequence, channel=channel)
    manifest_name = f"{channel}.json"
    new = json.loads(files[manifest_name].read_bytes())
    local_current = json.loads(target_feed.read_bytes()) if target_feed.is_file() else None
    check_current(previous, new, local_current)
    if previous is not None:
        check_current(previous, new, json.loads(download(f"{SITE}/updates/{target_feed.name}")))
    if channel == "nightly":
        publish(tag, sha, files, channel="nightly")
        shutil.copyfile(files[manifest_name], NIGHTLY_FEED)
        return
    pages = {}
    for path in [Path("README.md"), Path("site/index.html")]:
        content = links(path.read_text(), previous["release"]["version"], version)
        downloads = re.findall(re.escape(f"{REPO}/releases/download/{tag}/") + r'([^"\s)]+)', content)
        if len(downloads) != (6 if path.name == "README.md" else 5) or not set(downloads) <= files.keys():
            raise ValueError(f"Check download links in {path} before publishing")
        pages[path] = content
    if not (directory / "teams-demo.js").stat().st_size or not (directory / "teams-demo.wasm").stat().st_size:
        raise ValueError("Missing WebAssembly demo")
    publish(tag, sha, files, channel="beta")
    for path, content in pages.items():
        path.write_text(content)
    shutil.copyfile(files[manifest_name], FEED)
    shutil.copyfile(directory / "teams-demo.js", "site/teams-demo.js")
    shutil.copyfile(directory / "teams-demo.wasm", "site/teams-demo.wasm")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="operation", required=True)
    seq_cmd = commands.add_parser("sequence")
    seq_cmd.add_argument("--tag", required=True)
    seq_cmd.add_argument("--channel", choices=CHANNELS, default="beta")
    check = commands.add_parser("verify")
    check.add_argument("--directory", type=Path, required=True)
    check.add_argument("--sequence", type=int, required=True)
    check.add_argument("--channel", choices=CHANNELS, default="beta")
    ship = commands.add_parser("publish")
    ship.add_argument("--directory", type=Path, required=True)
    ship.add_argument("--tag", required=True)
    ship.add_argument("--sha", required=True)
    ship.add_argument("--channel", choices=CHANNELS, default="beta")
    commands.add_parser("live")
    args = parser.parse_args()
    if args.operation in ("sequence", "verify"):
        version = tomllib.loads(Path("ui-rune/Cargo.toml").read_text())["package"]["version"]
    if args.operation == "sequence":
        target_feed = feed_path(args.channel)
        previous = json.loads(target_feed.read_bytes()) if target_feed.is_file() else None
        if args.channel == "nightly":
            prod = json.loads(FEED.read_bytes())
            if semver_key(version) <= semver_key(prod["release"]["version"]):
                raise ValueError(f"Nightly {version} must advance past production {prod['release']['version']}")
        print(next_sequence(previous, version, args.tag, channel=args.channel))
    elif args.operation == "verify":
        verify(args.directory, version, args.sequence, channel=args.channel)
    elif args.operation == "publish":
        promote(args.directory, args.tag, args.sha, channel=args.channel)
    else:
        check_live()
