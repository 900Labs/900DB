"""Synthetic unsigned bundles. No real app, GUI or build tools required."""

import hashlib
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_app_privacy as scanner


ACCOUNT = "fixtureoperator"
HOST = "fixturehost"
LOCAL = "/".join(("", "Users", ACCOUNT, ".cargo", "registry", "src", "test.rs"))


class AppPrivacyTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "900DB.app"
        self.exe = self.root / scanner.BINARY
        self.icon = self.root / scanner.ICON
        self.plist = self.root / scanner.INFO
        self.exe.parent.mkdir(parents=True)
        self.icon.parent.mkdir()
        header = b"\xcf\xfa\xed\xfe" + bytes(8) + b"\x02" + bytes(19)
        self.exe.write_bytes(header + b"cargo-registry/example/test.rs")
        self.exe.chmod(0o755)
        self.icon.write_bytes(b"icns" + (8).to_bytes(4, "big"))
        self.info = {
            "CFBundleIdentifier": "com.db900db.desktop",
            "CFBundleExecutable": "db900db-desktop",
        }
        self.plist.write_bytes(plistlib.dumps(self.info))

    def command(self, *args):
        return subprocess.run(
            [sys.executable, "-B", scanner.__file__, *args],
            text=True, capture_output=True, timeout=15,
        )

    def test_digest_and_redacted_failures(self):
        result = self.command(self.root)
        self.assertEqual(result.returncode, 0)
        self.assertIn(hashlib.sha256(self.exe.read_bytes()).hexdigest(), result.stdout)
        self.assertEqual(result.stderr, "")
        self.exe.write_bytes(self.exe.read_bytes() + LOCAL.encode())
        for status, args in [(1, [self.root]), (2, [self.root / ACCOUNT]), (2, [])]:
            with self.subTest(status=status):
                result = self.command(*args)
                self.assertEqual(result.returncode, status)
                self.assertEqual(result.stdout, "")
                self.assertTrue(result.stderr)
                for private in (ACCOUNT, str(self.root), "Traceback"):
                    self.assertNotIn(private, result.stderr)

    def test_split_markers_at_odd_offsets(self):
        # Split the path itself, including across a UTF-16 code unit.
        prefix = self.exe.read_bytes().ljust(scanner.CHUNK - 3, b"\xff")
        for codec in ("utf-8", "utf-16le", "utf-16be"):
            with self.subTest(codec=codec):
                self.exe.write_bytes(prefix + LOCAL.upper().encode(codec) + b"\xfe")
                with self.assertRaises(scanner.Finding):
                    scanner.scan(self.root)

    def test_identity_custom_cargo_path_and_other_build_roots(self):
        cargo = Path.cwd().anchor + "synthetic-store"
        with patch.object(scanner.getpass, "getuser", return_value=ACCOUNT), \
                patch.object(scanner.socket, "gethostname", return_value=HOST + ".invalid"), \
                patch.dict(os.environ, {"CARGO_HOME": cargo}):
            for marker in (ACCOUNT, HOST, str(Path.cwd()) + "/source", cargo + "/registry",
                           "/".join(("", "home", "user", "src")), LOCAL.replace("/", "\\"),
                           "/".join(("", "private", "tmp", "build")), "internal-wiki/entry",
                           "wiki/NOW.md", "wiki/log/entry"):
                with self.subTest(length=len(marker)):
                    self.plist.write_bytes(plistlib.dumps(dict(self.info, test=marker.upper())))
                    with self.assertRaises(scanner.Finding):
                        scanner.scan(self.root)

    def test_wrong_bundle_and_metadata(self):
        for other in (self.root.parent / "other.app", self.root / ".." / self.root.name):
            with self.assertRaises(ValueError):
                scanner.scan(other)
        self.plist.write_bytes(plistlib.dumps(dict(self.info, CFBundleExecutable="other")))
        with self.assertRaises(ValueError):
            scanner.scan(self.root)

    def test_icon_data_is_scanned(self):
        data = LOCAL.encode("utf-16be")
        self.icon.write_bytes(b"icns" + (8 + len(data)).to_bytes(4, "big") + data)
        with self.assertRaises(scanner.Finding):
            scanner.scan(self.root)

    def test_missing_extra_or_invalid_member(self):
        extra = self.root / "other"
        extra.mkdir()
        with self.assertRaises(ValueError):
            scanner.scan(self.root)
        extra.rmdir()
        for member in (self.exe, self.plist, self.icon):
            original = member.read_bytes()
            member.unlink()
            with self.assertRaises(ValueError):
                scanner.scan(self.root)
            for content in (b"", bytes(64)):
                member.write_bytes(content)
                self.assertEqual(self.command(self.root).returncode, 2)
            member.write_bytes(original)
            if member == self.exe:
                member.chmod(0o755)

    @unittest.skipIf(os.name == "nt", "local symlink permissions vary")
    def test_symlinks_and_special_files(self):
        for path in (self.exe, self.icon.parent, self.root):
            saved = self.root.parent / "saved"
            path.rename(saved)
            path.symlink_to(saved)
            with self.assertRaises(ValueError):
                scanner.scan(self.root)
            path.unlink()
            saved.rename(path)
        self.exe.unlink()
        os.mkfifo(self.exe)
        self.assertEqual(self.command(self.root).returncode, 2)

    def test_rejects_oversized_and_unreadable_files(self):
        with patch.dict(scanner.LIMITS, {scanner.BINARY: 1}):
            with self.assertRaises(ValueError):
                scanner.scan(self.root)
        with patch.object(Path, "open", side_effect=PermissionError):
            with self.assertRaises(PermissionError):
                scanner.scan(self.root)


if __name__ == "__main__":
    unittest.main()
