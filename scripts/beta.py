"""Validate, publish and promote one Teams beta. Run from the repository root."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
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
    return subprocess.check_output(["curl", "--proto", "=https", "-fsSL", "--retry", "4", "--max-time", "180", url])


def verify(directory, version, sequence):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

    feed = json.loads((directory / "beta.json").read_bytes())
    release = feed["release"]
    if (feed["schema"], feed["app"], feed["artifact"], feed["channel"], feed["sequence"],
        release["version"], release["rollout_percent"]) != (1, "teams-rune", "desktop", "beta", sequence, version, 100):
        raise ValueError("Unexpected signed beta identity, sequence or version")
    if set(release["targets"]) != TARGETS.keys():
        raise ValueError("Unexpected update targets")
    public = Ed25519PublicKey.from_public_bytes(PUBLIC_KEY.read_bytes())
    files = {name: directory / name for name in ["SHA256SUMS", "beta.json"]}
    for target, pattern in TARGETS.items():
        name = pattern.format(version)
        file = files[name] = directory / name
        entry = release["targets"][target]
        size = file.stat().st_size
        sha = digest(file)
        if (entry["url"], entry["size"], entry["sha256"]) != (f"{REPO}/releases/download/v{version}/{name}", size, sha):
            raise ValueError(f"Update URL, length or checksum mismatch for {name}")
        message = f"rune-update-v1\0target\0teams-rune\0desktop\0beta\0{sequence}\0{version}\0{target}\0{size}\0sha256:{sha}\0"
        public.verify(base64.b64decode(entry["signature"], validate=True), message.encode())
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
    if len(matches) > 1 or (matches and not matches[0]["prerelease"]):
        raise ValueError(f"Unexpected release already present for {tag}")
    return matches[0] if matches else None


def publish(tag, sha, files):
    item = github_release(tag)
    if item is None:
        notes = (f"[Downloads and installation]({REPO}#download) · "
                 f"[Checksums]({REPO}/releases/download/{tag}/SHA256SUMS)\n\n"
                 "The macOS builds are signed ad hoc and lack notarization. The Windows preview is unsigned.")
        subprocess.run(["gh", "release", "create", tag, "--repo", REPOSITORY, "--verify-tag", "--target", sha, "--prerelease",
                        "--draft", "--title", f"Teams {tag}", "--notes", notes], check=True)
        item = github_release(tag)
    if not item:
        raise ValueError(f"GitHub did not return the new draft for {tag}")
    missing = missing_assets(item["assets"], files)
    if item["draft"]:
        if missing:
            subprocess.run(["gh", "release", "upload", tag, "--repo", REPOSITORY, *missing], check=True)
        item = github_release(tag)
        if not item or not item["draft"] or missing_assets(item["assets"], files):
            raise ValueError(f"Incomplete draft for {tag}. Check uploads and rerun the publish job.")
        subprocess.run(["gh", "api", "-X", "PATCH", f"{API}/{item['id']}", "-F", "draft=false",
                        "-F", "prerelease=true", "-f", "make_latest=false", "--silent"], check=True)
    elif missing:
        raise ValueError(f"Published release {tag} is incomplete. Refusing to modify it.")
    for name, file in files.items():
        data = download(f"{REPO}/releases/download/{tag}/{name}")
        if hashlib.sha256(data).hexdigest() != digest(file):
            raise ValueError(f"The public download for {name} differs from the verified package")


def links(text, old, new):
    for prefix in (f"{REPO}/releases/tag/v", f"{REPO}/releases/download/v", "[v", ">v"):
        text = re.sub(re.escape(prefix + old) + r'(?=/|\)|"| prerelease\]|</a>)', prefix + new, text)
    return text.replace(f"/v{new}/Teams-{old}-", f"/v{new}/Teams-{new}-")


def promote(directory, tag, sha):
    version = tag.removeprefix("v")
    version_tuple(version)
    if subprocess.check_output(["git", "rev-parse", f"refs/tags/{tag}^{{commit}}"], text=True).strip() != sha:
        raise ValueError("The tag no longer points to the tested commit")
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
    if not (directory / "teams-demo.js").stat().st_size:
        raise ValueError("Missing WebAssembly demo")
    publish(tag, sha, files)
    for path, content in pages.items():
        path.write_text(content)
    shutil.copyfile(files["beta.json"], FEED)
    shutil.copyfile(directory / "teams-demo.js", "site/teams-demo.js")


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
    version = tomllib.loads(Path("ui-rune/Cargo.toml").read_text())["package"]["version"]
    if args.operation == "sequence":
        print(next_sequence(json.loads(FEED.read_bytes()), version, args.tag))
    elif args.operation == "verify":
        verify(args.directory, version, args.sequence)
    elif args.operation == "publish":
        promote(args.directory, args.tag, args.sha)
    else:
        for name in ["index.html", "teams-demo.js", "updates/teams-beta.json", "updates/beta.json"]:
            if download(SITE + "/" + ("" if name == "index.html" else name)) != (Path("site") / name).read_bytes():
                raise ValueError(f"The live {name} differs from the release")
