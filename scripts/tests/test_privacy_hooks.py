"""Exercise the installed hooks against a disposable, local-only Git remote."""

from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]


class PrivacyHooksTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.remote = self.root / "destination.git"
        self.git("init", "--quiet", "--initial-branch=main")
        self.git("init", "--quiet", "--bare", str(self.remote))
        self.git("config", "user.name", "900Labs")
        self.git("config", "user.email", "900Labs" + "@users.noreply.github.com")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "core.hooksPath", ".githooks")
        for path in ("scripts/check_git_privacy.py", "scripts/scan-sensitive.py",
                     "scripts/org-allowlist.txt", ".githooks/pre-push", "Makefile"):
            (self.root / path).parent.mkdir(exist_ok=True)
            shutil.copy2(ROOT / path, self.root / path)
        self.source = self.root / "notes"
        self.source.write_text("synthetic", encoding="utf-8")
        self.git("add", "notes")
        self.git("commit", "-qm", "Initial example")

    def git(self, *args, ok=True):
        result = subprocess.run(["git", *args], cwd=self.root, capture_output=True)
        self.assertEqual(result.returncode == 0, ok, "unexpected Git outcome")
        return result.stdout.strip()

    def test_pre_commit_checks_index_even_after_working_file_is_clean(self):
        shutil.copy2(ROOT / ".githooks/pre-commit", self.root / ".githooks/pre-commit")
        parent = self.git("rev-parse", "HEAD")
        self.source.write_text("LAPTOP" + "-EXAMPLE99", encoding="utf-8")
        self.git("add", "notes")
        self.source.write_text("ordinary", encoding="utf-8")
        self.git("commit", "-qm", "Reject the staged content", ok=False)
        self.assertEqual(parent, self.git("rev-parse", "HEAD"))
        self.git("add", "notes")
        self.git("commit", "-qm", "Clean contents")

    def test_push_refuses_deleted_bytecode_in_both_new_and_existing_refs(self):
        self.git("push", str(self.remote), "HEAD:refs/heads/main")
        base = self.git("rev-parse", "HEAD")
        # Simulate importing commits from a clone that had no pre-commit hook.
        cache = self.root / "cache.pyc"
        cache.write_bytes(b"\x00" + b"/Users" + b"/fixture/module.py")
        self.git("add", cache.name)
        self.git("commit", "-qm", "Accidental generated output")
        self.git("rm", "-q", cache.name)
        self.git("commit", "-qm", "Remove generated output")
        for branch in ("main", "new"):
            self.git("push", str(self.remote), "HEAD:refs/heads/" + branch, ok=False)
        self.assertEqual(self.git("--git-dir", str(self.remote), "show-ref"),
                         base + b" refs/heads/main")

    def test_push_checks_every_destination_and_can_advance_a_clean_ref(self):
        unsafe_ref = "refs/heads/work/" + "LAPTOP" + "-EXAMPLE99"
        self.git("push", str(self.remote), "HEAD:refs/heads/main", "HEAD:" + unsafe_ref, ok=False)
        self.assertEqual(self.git("--git-dir", str(self.remote), "for-each-ref"), b"")
        self.git("push", str(self.remote), "HEAD:refs/heads/main")
        self.git("commit", "--allow-empty", "-qm", "Second example")
        self.git("push", str(self.remote), "HEAD:refs/heads/main")
        self.assertEqual(self.git("--git-dir", str(self.remote), "rev-parse", "refs/heads/main"),
                         self.git("rev-parse", "HEAD"))

    def test_pr_gate_checks_draft_and_commit_range(self):
        base = self.git("rev-parse", "HEAD").decode()
        self.git("commit", "--allow-empty", "-qm", "Documentation update")
        draft = self.root / "draft"

        def check():
            return subprocess.run(
                ["make", "privacy-pr", "BASE=" + base, "PR_TEXT=draft"],
                cwd=self.root, capture_output=True,
            )

        self.assertNotEqual(check().returncode, 0)
        draft.write_text("   \n", encoding="utf-8")
        self.assertNotEqual(check().returncode, 0)
        marker = b"DESKTOP" + b"-EXAMPLE99"
        draft.write_bytes(b"Update guide\n\nRecorded on " + marker)
        result = check()
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn(marker, result.stdout + result.stderr)
        draft.write_text("Update guide\n\nChecked with synthetic data.", encoding="utf-8")
        self.assertEqual(check().returncode, 0)
