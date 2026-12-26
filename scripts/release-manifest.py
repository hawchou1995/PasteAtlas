"""Fail-closed release staging for the three currently supported platform builds."""
import datetime
import json
import os
import pathlib
import re
import shutil
import sys
import tomllib
from urllib.parse import quote

ROOT = pathlib.Path(__file__).resolve().parents[1]
ASSETS = ROOT / "release-assets"
OFFICIAL_REPO = "https://github.com/hawchou1995/Paste3000"
ENDPOINT = f"{OFFICIAL_REPO}/releases/latest/download/latest.json"
BASE = f"{OFFICIAL_REPO}/releases/download"
PLATFORMS = {"windows-x86_64": ".exe", "darwin-x86_64": ".app.tar.gz", "darwin-aarch64": ".app.tar.gz"}


def verify_tag():
    tag = os.environ["RELEASE_TAG"]
    version = json.loads((ROOT / "package.json").read_text(encoding="utf-8"))["version"]
    if not re.fullmatch(r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", tag) or tag != "v" + version:
        raise ValueError("release tag must exactly match the stable package version")
    cargo_version = tomllib.loads((ROOT / "src-tauri" / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    lock_versions = [package["version"] for package in tomllib.loads((ROOT / "src-tauri" / "Cargo.lock").read_text(encoding="utf-8"))["package"] if package["name"] == "PasteAtlas" and "source" not in package]
    if cargo_version != version or lock_versions != [version]:
        raise ValueError("package.json, Cargo.toml and Cargo.lock versions are not synchronized")
    return tag


def prepare_signing():
    key = os.environ.get("PASTEATLAS_UPDATE_PUBKEY", "").strip()
    if not key or not os.environ.get("TAURI_SIGNING_PRIVATE_KEY", "").strip():
        raise ValueError("Paste3000 release signing key pair is not configured")
    # Public trust root only. Private key stays in the build step's environment.
    config = {"bundle": {"createUpdaterArtifacts": True}, "plugins": {"updater": {"pubkey": key, "endpoints": [ENDPOINT]}}}
    (ROOT / "src-tauri" / "tauri.release.generated.json").write_text(json.dumps(config), encoding="utf-8")


def exactly_one(directory, pattern):
    matches = sorted(directory.glob(pattern))
    if len(matches) != 1 or not matches[0].is_file() or not matches[0].stat().st_size:
        raise ValueError(f"expected one nonempty {pattern} in {directory}")
    return matches[0]


def asset_base(tag, platform):
    return f"Paste3000-{tag}-{platform}"


def stage():
    tag = verify_tag()
    platform = os.environ["RELEASE_PLATFORM"]
    extension = PLATFORMS[platform]
    bundle = ROOT / "src-tauri" / "target" / os.environ["RUST_TARGET"] / "release" / "bundle"
    target = bundle / ("nsis" if platform.startswith("windows-") else "macos")
    package = exactly_one(target, "*" + extension)
    signature = pathlib.Path(str(package) + ".sig")
    if not signature.is_file() or not signature.read_text(encoding="utf-8").strip():
        raise ValueError("missing updater signature")
    ASSETS.mkdir(exist_ok=True)
    destination = ASSETS / (asset_base(tag, platform) + extension)
    shutil.copyfile(package, destination)
    shutil.copyfile(signature, pathlib.Path(str(destination) + ".sig"))
    if platform.startswith("darwin-"):
        shutil.copyfile(exactly_one(bundle / "dmg", "*.dmg"), ASSETS / (asset_base(tag, platform) + ".dmg"))


def manifest():
    tag = verify_tag()
    result = {"version": tag[1:], "pub_date": datetime.datetime.now(datetime.timezone.utc).isoformat(), "platforms": {}}
    for platform, extension in PLATFORMS.items():
        name = asset_base(tag, platform) + extension
        package = exactly_one(ASSETS, name)
        signature = exactly_one(ASSETS, name + ".sig").read_text(encoding="utf-8").strip()
        if not signature:
            raise ValueError(f"empty updater signature: {name}")
        if platform.startswith("darwin-"):
            exactly_one(ASSETS, asset_base(tag, platform) + ".dmg")
        url = f"{BASE}/{tag}/{quote(package.name)}"
        if not url.startswith(f"{OFFICIAL_REPO}/releases/download/{tag}/"):
            raise ValueError(f"release asset URL is outside the official Paste3000 repository: {url}")
        result["platforms"][platform] = {"signature": signature, "url": url}
    (ASSETS / "latest.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    {"verify-tag": verify_tag, "prepare-signing": prepare_signing, "stage": stage, "manifest": manifest}[sys.argv[1]]()
