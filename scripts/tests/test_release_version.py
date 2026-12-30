"""Synthetic release manifests and macOS property lists. Works without a macOS SDK."""

from contextlib import redirect_stderr
import io
import json
from pathlib import Path
import plistlib
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_release_version as versions


RELEASE = "1.2.3-beta.2"
STALE = "1.2.3-beta.1"


class ReleaseVersionTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.tauri = self.root / "src-tauri"
        self.tauri.mkdir()
        self.app = self.root / "900DB.app"
        self.built = self.app / "Contents" / "Info.plist"
        self.built.parent.mkdir(parents=True)
        self.source = self.tauri / "Info.plist"
        self.info = {"CFBundleShortVersionString": "1.2.3", "DB900DBReleaseVersion": RELEASE}
        self.bundle = dict(self.info, CFBundleVersion="17", LSMinimumSystemVersion="11.0",
                           CFBundleIdentifier="com.db900db.desktop",
                           CFBundleExecutable="db900db-desktop")
        self.source.write_bytes(plistlib.dumps(self.info))
        self.built.write_bytes(plistlib.dumps(self.bundle, fmt=plistlib.FMT_BINARY))
        self.config = {"version": RELEASE, "identifier": "com.db900db.desktop",
                       "bundle": {"macOS": {"bundleVersion": "17", "minimumSystemVersion": "11.0"}}}
        self.write("src-tauri/tauri.conf.json", self.config)
        self.write("package.json", {"version": RELEASE})
        self.write("package-lock.json", {"version": RELEASE, "packages": {"": {"version": RELEASE}}})

        self.lock = self.root / "Cargo.lock"
        self.members = ["db900db-core", "db900db-desktop"]
        self.lock.write_text("".join(
            f'[[package]]\nname = "{name}"\nversion = "{RELEASE}"\n' for name in self.members
        ), encoding="utf-8")
        cargo = patch.object(versions.subprocess, "run")
        self.addCleanup(cargo.stop)
        self.result = cargo.start().return_value
        self.metadata(RELEASE)
        tool = patch.object(versions.subprocess, "check_output", return_value="    minos 11.0.0\n")
        self.addCleanup(tool.stop)
        self.tool = tool.start()

    def metadata(self, core_version):
        self.result.stdout = json.dumps({
            "workspace_members": self.members,
            "packages": [{"name": self.members[0], "version": core_version},
                         {"name": self.members[1], "version": RELEASE}],
        }).encode()

    def write(self, name, data):
        (self.root / name).write_text(json.dumps(data), encoding="utf-8")

    def test_source_and_built_app(self):
        versions.check(self.root)
        versions.check(self.root, self.app)

    def test_npm_lock_root_and_package(self):
        for top, member in [(STALE, RELEASE), (RELEASE, STALE)]:
            with self.subTest(top=top, member=member):
                self.write("package-lock.json", {"version": top, "packages": {"": {"version": member}}})
                with self.assertRaisesRegex(versions.Mismatch, "package-lock"):
                    versions.check(self.root)

    def test_stale_cargo_member(self):
        self.metadata(STALE)
        with self.assertRaisesRegex(versions.Mismatch, "Cargo workspace"):
            versions.check(self.root)

    def test_stale_missing_or_duplicate_cargo_lock_entry(self):
        lock = self.lock.read_text(encoding="utf-8")
        for text in [lock.replace(RELEASE, STALE, 1), lock.split("[[package]]", 1)[1], lock + lock]:
            self.lock.write_text(text, encoding="utf-8")
            with self.assertRaisesRegex(versions.Mismatch, "Cargo.lock"):
                versions.check(self.root)

    def test_tauri_and_mac_build(self):
        self.write("src-tauri/tauri.conf.json", dict(self.config, version=STALE))
        with self.assertRaisesRegex(versions.Mismatch, "tauri.conf"):
            versions.check(self.root)
        for build in [3, RELEASE, "1.2.3.4", ""]:
            self.config["bundle"]["macOS"]["bundleVersion"] = build
            self.write("src-tauri/tauri.conf.json", self.config)
            with self.assertRaisesRegex(versions.Mismatch, "bundleVersion"):
                versions.check(self.root)

    def test_executable_deployment_target(self):
        with patch.object(versions.sys, "platform", "darwin"):
            versions.check(self.root, self.app)
            for report in ["", "    minos 10.13\n", "minos 11.0\nminos 12.0\n"]:
                self.tool.return_value = report
                with self.assertRaisesRegex(versions.Mismatch, "Mach-O"):
                    versions.check(self.root, self.app)

    def test_invalid_deployment_target(self):
        for minimum in [None, "11.0-alpha", ""]:
            self.config["bundle"]["macOS"]["minimumSystemVersion"] = minimum
            self.write("src-tauri/tauri.conf.json", self.config)
            with self.assertRaisesRegex(versions.Mismatch, "minimumSystemVersion"):
                versions.check(self.root)

    def test_source_plist_versions_and_overrides(self):
        for key in self.bundle:
            with self.subTest(field=key):
                self.source.write_bytes(plistlib.dumps({**self.info, key: STALE}))
                with self.assertRaisesRegex(versions.Mismatch, "source " + key):
                    versions.check(self.root)

    def test_built_plist_rejects_each_wrong_or_missing_field(self):
        for key in self.bundle:
            wrong = {**self.bundle, key: STALE}
            missing = self.bundle.copy()
            del missing[key]
            for data in [wrong, missing]:
                with self.subTest(field=key, missing=key not in data):
                    self.built.write_bytes(plistlib.dumps(data))
                    with self.assertRaisesRegex(versions.Mismatch, "built " + key):
                        versions.check(self.root, self.app)

    def test_incomplete_check_does_not_disclose_path_or_input(self):
        self.built.write_bytes(b"synthetic-private-marker")
        errors = io.StringIO()
        with patch.object(versions, "ROOT", self.root), redirect_stderr(errors):
            self.assertEqual(versions.main(["--app", str(self.app)]), 2)
        self.assertIn("incomplete", errors.getvalue())
        for marker in ["synthetic-private-marker", str(self.root), "Traceback"]:
            self.assertNotIn(marker, errors.getvalue())
