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

    def test_all_platforms_and_missing_signature_fail_closed(self):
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
        release.manifest()
        manifest = json.loads((release.ASSETS / "latest.json").read_text())
        self.assertEqual(manifest["version"], "0.3.0")
        self.assertEqual(set(manifest["platforms"]), set(release.PLATFORMS))
        self.assertEqual(len(list(release.ASSETS.glob("*"))), 9)
        (release.ASSETS / "PasteAtlas-v0.3.0-darwin-x86_64.app.tar.gz.sig").unlink()
        with self.assertRaises(ValueError):
            release.manifest()


if __name__ == "__main__":
    unittest.main()
