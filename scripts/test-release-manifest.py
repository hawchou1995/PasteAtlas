"""Synthetic release policy tests; never create a real package or signing key."""
import importlib.util
import json
import pathlib
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("release_manifest", pathlib.Path(__file__).with_name("release-manifest.py"))
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)

OFFICIAL_REPO = "https://github.com/hawchou1995/Paste3000"
LEGACY_REPO = "https://github.com/hawchou1995/PasteAtlas"


class ReleaseManifestTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.addCleanup(patch.stopall)
        patch.object(release, "ROOT", self.root).start()
        patch.object(release, "ASSETS", self.root / "release-assets").start()
        patch.dict("os.environ", {"RELEASE_TAG": "v0.3.0"}).start()
        (self.root / "package.json").write_text('{"version":"0.3.0"}')
        (self.root / "src-tauri").mkdir()
        (self.root / "src-tauri" / "Cargo.toml").write_text('[package]\nversion="0.3.0"')
        (self.root / "src-tauri" / "Cargo.lock").write_text('[[package]]\nname="PasteAtlas"\nversion="0.3.0"')

    def stage_all_platforms(self):
        for platform, extension in release.PLATFORMS.items():
            bundle = self.root / "src-tauri" / "target" / platform / "release" / "bundle"
            directory = bundle / ("nsis" if platform.startswith("windows") else "macos")
            directory.mkdir(parents=True)
            (directory / ("fixture" + extension)).write_text("synthetic package")
            (directory / ("fixture" + extension + ".sig")).write_text("synthetic signature")
            if platform.startswith("darwin"):
                (bundle / "dmg").mkdir()
                (bundle / "dmg" / "fixture.dmg").write_text("synthetic DMG")
            with patch.dict("os.environ", {"RELEASE_PLATFORM": platform, "RUST_TARGET": platform}):
                release.stage()

    def test_tag_and_version_validation(self):
        self.assertEqual(release.verify_tag(), "v0.3.0")
        for tag in ["v0.3.1", "v0.3.0-beta.1", "main"]:
            with patch.dict("os.environ", {"RELEASE_TAG": tag}):
                with self.assertRaises(ValueError):
                    release.verify_tag()
        (self.root / "src-tauri" / "Cargo.lock").write_text('[[package]]\nname="PasteAtlas"\nversion="0.2.0"')
        with self.assertRaises(ValueError):
            release.verify_tag()

    def test_missing_keys_fail_closed(self):
        with patch.dict("os.environ", {"PASTEATLAS_UPDATE_PUBKEY": "", "TAURI_SIGNING_PRIVATE_KEY": ""}):
            with self.assertRaises(ValueError):
                release.prepare_signing()
        self.assertFalse((self.root / "src-tauri" / "tauri.release.generated.json").exists())

    def test_signing_config_uses_paste3000_endpoint(self):
        env = {"PASTEATLAS_UPDATE_PUBKEY": "synthetic-public-key", "TAURI_SIGNING_PRIVATE_KEY": "synthetic-private-key"}
        with patch.dict("os.environ", env):
            release.prepare_signing()
        text = (self.root / "src-tauri" / "tauri.release.generated.json").read_text()
        config = json.loads(text)
        self.assertEqual(config["plugins"]["updater"]["pubkey"], "synthetic-public-key")
        self.assertEqual(config["plugins"]["updater"]["endpoints"], [OFFICIAL_REPO + "/releases/latest/download/latest.json"])
        self.assertNotIn(LEGACY_REPO, text)

    def test_manifest_uses_paste3000_assets_and_urls(self):
        self.stage_all_platforms()
        release.manifest()
        manifest_text = (release.ASSETS / "latest.json").read_text()
        manifest = json.loads(manifest_text)
        self.assertEqual(manifest["version"], "0.3.0")
        self.assertEqual(set(manifest["platforms"]), set(release.PLATFORMS))
        self.assertNotIn("PasteAtlas", manifest_text)
        for platform, extension in release.PLATFORMS.items():
            asset = f"Paste3000-v0.3.0-{platform}{extension}"
            self.assertTrue((release.ASSETS / asset).is_file())
            self.assertEqual(manifest["platforms"][platform]["signature"], "synthetic signature")
            self.assertEqual(manifest["platforms"][platform]["url"], f"{OFFICIAL_REPO}/releases/download/v0.3.0/{asset}")
        self.assertEqual(len(list(release.ASSETS.glob("*"))), 9)
        (release.ASSETS / "Paste3000-v0.3.0-darwin-x86_64.app.tar.gz.sig").unlink()
        with self.assertRaises(ValueError):
            release.manifest()

    def test_manifest_rejects_legacy_or_foreign_repo_urls(self):
        self.stage_all_platforms()
        for base in [LEGACY_REPO + "/releases/download", "https://example.com/hawchou1995/Paste3000/releases/download"]:
            with patch.object(release, "BASE", base):
                with self.assertRaises(ValueError):
                    release.manifest()
        self.assertFalse((release.ASSETS / "latest.json").exists())


if __name__ == "__main__":
    unittest.main()
