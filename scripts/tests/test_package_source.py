"""Verify the publication policy against a tiny, disposable Git tree."""

from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import package_source as package

MANIFEST = (SCRIPTS / "package-allowlist.txt").read_text(encoding="utf-8")


class ManifestTests(unittest.TestCase):
    def test_require_build_inputs(self):
        for entry in ("src-tauri/capabilities/", "src-tauri/Info.plist", "package-lock.json", "Cargo.lock",
                      "requirements-docs.txt", "index.html", "src/", "crates/",
                      ".githooks/pre-push", ".githooks/pre-commit", "scripts/"):
            with self.subTest(entry=entry), self.assertRaisesRegex(ValueError, "missing required"):
                package.Policy(MANIFEST.replace(f"ALLOW: {entry}\n", ""))

    def test_reject_unsafe_rules(self):
        for entry in ("wiki/", "internal-wiki/file", "./wiki/", "/wiki/",
                      "docs/../wiki/", "docs//file", "AGENTS.md", "*", "src/*.pem",
                      "fixtures/private/", "src/.env.test", "src/target/"):
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                package.Policy(MANIFEST + "\nALLOW: " + entry)
        for bad in (SCRIPTS / "fixtures/allowlist").glob("bad-*.txt"):
            with self.subTest(fixture=bad.name), self.assertRaises(ValueError):
                package.Policy(bad.read_text(encoding="utf-8"))

    def test_exclusions_override_allowed_subtrees(self):
        for rule in ("__pycache__/", "*.pyc", "*.pyo"):
            with self.subTest(rule=rule), self.assertRaisesRegex(ValueError, "exclusion missing"):
                package.Policy(MANIFEST.replace(f"DENY: {rule}\n", ""))
        policy = package.Policy(MANIFEST)
        for name in ("wiki/private", "internal-wiki/notes", "AGENTS.md", "fixtures/private/x",
                     "fixtures/tls/test.key", "src/leak.PEM", "crates/app/target/tmp.txt",
                     "docs/.env", "docs/.venv-docs/x", "scripts/__pycache__/file.pyc",
                     "scripts/module.pyc", "scripts/module.pyo"):
            self.assertFalse(policy.includes(name), name)
        self.assertTrue(policy.includes("src-tauri/tests/fixtures/loose-csp.json"))

    def test_database_sidecars_stay_out_of_both_git_and_source_archives(self):
        policy = package.Policy(MANIFEST)
        ignores = (SCRIPTS.parent / ".gitignore").read_text(encoding="utf-8").splitlines()
        for extension in ("db", "sqlite", "sqlite3"):
            for suffix in ("", "-wal", "-shm", "-journal"):
                ending = f".{extension}{suffix}"
                with self.subTest(ending=ending):
                    self.assertFalse(policy.includes("fixtures/local" + ending))
                    self.assertIn("*" + ending, ignores)


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.tar = self.root / "source.tar"
        self.git("init", "--quiet")
        for name in package.REQUIRED_FILES:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(MANIFEST if name == package.MANIFEST else "original", encoding="utf-8")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, text=True).strip()

    def tree(self):
        self.git("add", "--", ".")
        return self.git("write-tree")

    def test_only_selected_blobs_are_archived(self):
        for name in ("AGENTS.md", "src/sample.sqlite", "docs/test.txt"):
            (self.root / name).write_text("synthetic", encoding="utf-8")
        tree = self.tree()
        (self.root / "src/main.ts").write_text("changed", encoding="utf-8")
        (self.root / "docs/untracked.md").touch()
        package.archive(self.root, self.tar, tree)
        with tarfile.open(self.tar) as result:
            files = {member.name for member in result if member.isfile()}
            self.assertEqual(files, package.REQUIRED_FILES | {"docs/test.txt"})
            self.assertEqual(result.extractfile("src/main.ts").read(), b"original")
        with self.assertRaises(FileExistsError):
            package.archive(self.root, self.tar, tree)

    def test_symlink_is_rejected(self):
        (self.root / "src/link").symlink_to("../AGENTS.md")
        with self.assertRaisesRegex(ValueError, "regular Git files"):
            package.archive(self.root, self.tar, self.tree())
        self.assertFalse(self.tar.exists())

    def test_missing_and_export_ignored_inputs_are_rejected(self):
        (self.root / ".gitattributes").write_text("index.html export-ignore\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "omitted selected"):
            package.archive(self.root, self.tar, self.tree())
        (self.root / "Cargo.lock").unlink()
        with self.assertRaisesRegex(ValueError, "missing required"):
            package.archive(self.root, self.tar, self.tree())
        self.assertFalse(self.tar.exists())
