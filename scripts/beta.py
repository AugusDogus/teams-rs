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


def version_tuple(version):
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version):
        raise ValueError(f"Expected a numeric desktop version, got {version!r}")
    return tuple(map(int, version.split(".")))


def next_sequence(previous, version, tag):
    if tag != f"v{version}" or version_tuple(version) <= version_tuple(previous["release"]["version"]):
        raise ValueError(f"Tag {tag} must match the app version {version} and advance the published beta")
    sequence = previous["sequence"]
    if type(sequence) is not int or not 0 < sequence < 2**64 - 1:
        raise ValueError("Invalid previous beta sequence")
    return sequence + 1


def check_current(previous, new, current):
    # Publishing GitHub, pushing the links and deploying can fail independently.
    if current != previous and current != new:
        raise ValueError("The beta feed changed independently. Check the live version and sequence before retrying.")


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


def verify_target(file, entry, version, sequence, target):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

    name = TARGETS[target].format(version)
    size = file.stat().st_size
    sha = digest(file)
    if (entry["url"], entry["size"], entry["sha256"]) != (f"{REPO}/releases/download/v{version}/{name}", size, sha):
        raise ValueError(f"Update URL, length or checksum mismatch for {name}")
    public = Ed25519PublicKey.from_public_bytes(PUBLIC_KEY.read_bytes())
    message = f"rune-update-v1\0target\0teams-rune\0desktop\0beta\0{sequence}\0{version}\0{target}\0{size}\0sha256:{sha}\0"
    public.verify(base64.b64decode(entry["signature"], validate=True), message.encode())


def verify(directory, version, sequence):
    feed = json.loads((directory / "beta.json").read_bytes())
    release = feed["release"]
    if (feed["schema"], feed["app"], feed["artifact"], feed["channel"], feed["sequence"],
        release["version"], release["rollout_percent"]) != (1, "teams-rune", "desktop", "beta", sequence, version, 100):
        raise ValueError("Unexpected signed beta identity, sequence or version")
    if set(release["targets"]) != TARGETS.keys():
        raise ValueError("Unexpected update targets")
    files = {name: directory / name for name in ["SHA256SUMS", "beta.json"]}
    for target, pattern in TARGETS.items():
        name = pattern.format(version)
        file = files[name] = directory / name
        verify_target(file, release["targets"][target], version, sequence, target)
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


def github_release(tag):
    # The releases-by-tag API omits drafts.
    pages = json.loads(subprocess.check_output(["gh", "api", API, "--paginate", "--slurp"]))
    matches = [item for page in pages for item in page if item["tag_name"] == tag]
    if len(matches) > 1 or (matches and matches[0]["prerelease"]):
        raise ValueError(f"Unexpected release already present for {tag}")
    return matches[0] if matches else None


def create_draft(tag, sha, highlights):
    notes = (f"[Downloads and installation]({REPO}#download) · "
             f"[Checksums]({REPO}/releases/download/{tag}/SHA256SUMS)\n\n"
             "The macOS builds are signed ad hoc and lack notarization. The Windows preview is unsigned.")
    if highlights:
        bullets = "\n".join(f"- {line}" for line in highlights.splitlines())
        notes = f"## What's changed\n\n{bullets}\n\n{notes}"
    # The releases list can lag creation. Use the POST response for all uploads.
    return json.loads(subprocess.check_output([
        "gh", "api", API, "-X", "POST", "-f", f"tag_name={tag}", "-f", f"target_commitish={sha}",
        "-f", f"name=Teams {tag}", "-f", f"body={notes}", "-F", "prerelease=false", "-F", "draft=true",
    ]))


def upload(release_id, file):
    url = f"https://uploads.github.com/{API}/{release_id}/assets?name={file.name}"
    subprocess.run(["gh", "api", url, "-X", "POST", "-H", "Content-Type: application/octet-stream",
                    "--silent", "--input", file], check=True)


def wait_for_draft(release_id, tag, files):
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
        if item["tag_name"] != tag or item["prerelease"] or not item["draft"]:
            raise ValueError(f"Unexpected change to the draft for {tag}")
        if not missing_assets(item["assets"], files):
            return
    raise ValueError(f"Incomplete draft for {tag}. Check uploads and rerun the publish job.")


def publish(tag, sha, files):
    item = github_release(tag)
    if not item:
        feed = json.loads(files["beta.json"].read_bytes())
        item = create_draft(tag, sha, feed["release"].get("notes"))
    if item["tag_name"] != tag or item["prerelease"]:
        raise ValueError(f"Unexpected release for {tag}")
    missing = missing_assets(item["assets"], files)
    if item["draft"]:
        for file in missing:
            upload(item["id"], file)
        wait_for_draft(item["id"], tag, files)
        subprocess.run(["gh", "api", "-X", "PATCH", f"{API}/{item['id']}", "-F", "draft=false",
                        "-F", "prerelease=false", "-f", "make_latest=true", "--silent"], check=True)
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
    # Recheck the whole set together, including the legacy updater.
    paths = ["index.html", "teams-demo.js", "teams-demo.wasm", "updates/teams-beta.json", "updates/beta.json"]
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


def promote(directory, tag, sha):
    version = tag.removeprefix("v")
    version_tuple(version)
    if subprocess.check_output(["git", "rev-parse", f"refs/tags/{tag}^{{commit}}"], text=True).strip() != sha:
        raise ValueError("The tag no longer points to the tested commit")
    # GitHub can implicitly create a missing tag on publication. Require the admin's tag.
    remote = subprocess.check_output(["gh", "api", f"repos/{REPOSITORY}/commits/refs/tags/{tag}", "--jq", ".sha"], text=True)
    if remote.strip() != sha:
        raise ValueError("The protected GitHub tag no longer points to the tested commit")
    subprocess.run(["git", "merge-base", "--is-ancestor", sha, "HEAD"], check=True)
    previous = json.loads(subprocess.check_output(["git", "show", f"{sha}:{FEED}"]))
    sequence = next_sequence(previous, version, tag)
    files = verify(directory / "release", version, sequence)
    new = json.loads(files["beta.json"].read_bytes())
    check_current(previous, new, json.loads(FEED.read_bytes()))
    check_current(previous, new, json.loads(download(f"{SITE}/updates/teams-beta.json")))
    pages = {}
    for path in [Path("README.md"), Path("site/index.html")]:
        content = links(path.read_text(), previous["release"]["version"], version)
        downloads = re.findall(re.escape(f"{REPO}/releases/download/{tag}/") + r'([^"\s)]+)', content)
        if len(downloads) != (6 if path.name == "README.md" else 5) or not set(downloads) <= files.keys():
            raise ValueError(f"Check download links in {path} before publishing")
        pages[path] = content
    if not (directory / "teams-demo.js").stat().st_size or not (directory / "teams-demo.wasm").stat().st_size:
        raise ValueError("Missing WebAssembly demo")
    publish(tag, sha, files)
    for path, content in pages.items():
        path.write_text(content)
    shutil.copyfile(files["beta.json"], FEED)
    shutil.copyfile(directory / "teams-demo.js", "site/teams-demo.js")
    shutil.copyfile(directory / "teams-demo.wasm", "site/teams-demo.wasm")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="operation", required=True)
    commands.add_parser("sequence").add_argument("--tag", required=True)
    check = commands.add_parser("verify")
    check.add_argument("--directory", type=Path, required=True)
    check.add_argument("--sequence", type=int, required=True)
    ship = commands.add_parser("publish")
    ship.add_argument("--directory", type=Path, required=True)
    ship.add_argument("--tag", required=True)
    ship.add_argument("--sha", required=True)
    commands.add_parser("live")
    args = parser.parse_args()
    if args.operation in ("sequence", "verify"):
        version = tomllib.loads(Path("ui-rune/Cargo.toml").read_text())["package"]["version"]
    if args.operation == "sequence":
        print(next_sequence(json.loads(FEED.read_bytes()), version, args.tag))
    elif args.operation == "verify":
        verify(args.directory, version, args.sequence)
    elif args.operation == "publish":
        promote(args.directory, args.tag, args.sha)
    else:
        check_live()
