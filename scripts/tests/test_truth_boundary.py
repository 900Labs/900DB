"""Exercise the two documentation gates in an isolated source tree."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]
TRUTH = "check-public-truth-status.sh"
WIKI = "verify-no-internal-wiki.sh"
PUBLIC_DOCUMENTS = (
    "README.md", "ROADMAP.md", "CHANGELOG.md", "COMPATIBILITY.md", "SUPPORT.md",
    "CONTRIBUTING.md", "SECURITY.md", "GOVERNANCE.md", "PRIVACY.md",
    "CODE_OF_CONDUCT.md", "MAINTAINERS.md", "TRADEMARKS.md",
)
CLEAN = "This is an unreleased development build.\n"
MARKER = "classification" + ": " + "internal"
CLAIM = "PostgreSQL is " + "supported."


class TruthBoundaryTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.scripts = self.root / "scripts"
        self.scripts.mkdir()
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.docs = self.root / "docs"
        self.docs.mkdir()
        self.env = {**os.environ, "PATH": str(self.bin)}
        self.env.pop("RIPGREP_CONFIG_PATH", None)
        self.bash = shutil.which("bash")
        self.rg = shutil.which("rg")
        self.assertIsNotNone(self.bash, "Bash is required to exercise the gates")
        self.assertIsNotNone(self.rg, "ripgrep is required to exercise the gates")
        for tool in ("dirname", "sed"):
            self.bin.joinpath(tool).symlink_to(shutil.which(tool))
        self.bin.joinpath("python3").symlink_to(sys.executable)
        self.bin.joinpath("rg").symlink_to(self.rg)
        for script in (TRUTH, WIKI):
            shutil.copyfile(SCRIPTS / script, self.scripts / script)
        for document in PUBLIC_DOCUMENTS:
            self.write(document, CLEAN)
        self.write(".gitignore", "/wiki/\n/internal-wiki/\n")

    def write(self, name, contents):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents, encoding="utf-8")
        return path

    def run_gate(self, script, *arguments):
        return subprocess.run(
            [self.bash, str(self.scripts / script), *arguments],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )

    def assert_rejected(self, result, status, message):
        self.assertEqual(result.returncode, status, result)
        self.assertIn(message, result.stderr)
        self.assertNotIn(": ok", result.stdout)

    def test_clean_source_archive_without_git_or_agent_instructions(self):
        for script in (TRUTH, WIKI):
            with self.subTest(script=script):
                result = self.run_gate(script)
                self.assertEqual(result.returncode, 0, result)
                self.assertIn(": ok", result.stdout)

    def test_missing_ripgrep_fails_both_checks(self):
        self.bin.joinpath("rg").unlink()
        for script in (TRUTH, WIKI):
            with self.subTest(script=script):
                self.assert_rejected(self.run_gate(script), 2, "ripgrep (rg) is required")

    def test_missing_default_doc_fails_both_checks(self):
        self.root.joinpath("README.md").unlink()
        for script in (TRUTH, WIKI):
            with self.subTest(script=script):
                self.assert_rejected(self.run_gate(script), 2, "README.md")

    def test_explicit_paths_require_existing_content(self):
        self.write("-draft.md", CLEAN)
        self.write("-", CLEAN)
        self.write("blank.md", " \n\t")
        self.root.joinpath("empty").mkdir()
        for name in ("-draft.md", "-"):
            with self.subTest(name=name):
                result = self.run_gate(TRUTH, name)
                self.assertEqual(result.returncode, 0, result)

        for name in ("blank.md", "empty"):
            with self.subTest(name=name):
                self.assert_rejected(self.run_gate(TRUTH, name), 2, "no public document content")

        self.assert_rejected(self.run_gate(TRUTH, "-draft.md", "missing.md"), 2, "missing.md")

    def test_empty_public_document_set_fails_both_checks(self):
        for document in PUBLIC_DOCUMENTS:
            self.write(document, "")
        for script in (TRUTH, WIKI):
            with self.subTest(script=script):
                self.assert_rejected(self.run_gate(script), 2, "no public document content")

    def test_hidden_and_ignored_public_doc_markers_fail_both_checks(self):
        self.write("docs/.ignore", "ignored.md\n")
        self.env["RIPGREP_CONFIG_PATH"] = str(self.write("rg.conf", "--glob\n!*.md\n"))
        for name in ("docs/.hidden/draft.md", "docs/ignored.md"):
            with self.subTest(name=name):
                marker = self.write(name, f"{MARKER} MINIMAL_TEST_CONTENT\n")
                self.addCleanup(marker.unlink, missing_ok=True)
                truth = self.run_gate(TRUTH)
                self.assert_rejected(truth, 1, "marker leaked")
                self.assertIn(name, truth.stderr)
                self.assertNotIn("MINIMAL_TEST_CONTENT", truth.stderr)
                self.assert_rejected(self.run_gate(WIKI), 1, "marker found")
                marker.unlink()

    def test_truth_patterns_distinguish_violations_and_qualified_claims(self):
        controls = (
            (CLAIM + "\n", "supported-capability overclaim"),
            ("if the trial succeeds, " + CLAIM + "\n", "no pre-release sentinel"),
            ("No application functionality " + "exists yet.\n", "stale underclaim"),
        )
        for contents, expected in controls:
            with self.subTest(expected=expected):
                doc = self.write("handbook draft.md", contents)
                self.assert_rejected(self.run_gate(TRUTH, str(doc)), 1, expected)

        qualified = self.write("qualified.md", CLEAN + "If the trial succeeds, " + CLAIM + "\n")
        comment = self.write("comment.md", CLEAN + "<!-- " + CLAIM + " -->\n")
        result = self.run_gate(TRUTH, str(qualified), str(comment))
        self.assertEqual(result.returncode, 0, result)

    def test_ripgrep_failure_during_any_scan_fails_closed(self):
        self.bin.joinpath("rg").unlink()
        shim = self.write(
            "bin/rg",
            "#!/usr/bin/env python3\n"
            "import os, sys\n"
            "args = sys.argv[1:]\n"
            "pattern = args[args.index('--') + 1]\n"
            "if os.environ['SCAN_FAIL_PATTERN'] in pattern:\n"
            "    print('partial scan output')\n"
            "    print('synthetic scan error', file=sys.stderr)\n"
            "    sys.exit(2)\n"
            "os.execv(os.environ['REAL_RG'], [os.environ['REAL_RG'], *args])\n",
        )
        shim.chmod(0o755)
        self.env["REAL_RG"] = self.rg
        self.write("README.md", CLEAN + "If the trial succeeds, " + CLAIM + "\n")
        scans = (
            (TRUTH, "[^[:space:]]", "document scan failed"),
            (TRUTH, "classification", "marker scan failed"),
            (TRUTH, "supports|supporting", "claim scan failed"),
            (TRUTH, "<!--", "comment-filter scan failed"),
            (TRUTH, "|cannot|", "qualifier-filter scan failed"),
            (TRUTH, "and[[:space:]]+planning", "sentinel scan failed"),
            (TRUTH, "Once implementation", "underclaim scan failed"),
            (WIKI, "/wiki/", ".gitignore scan failed"),
            (WIKI, "[^[:space:]]", "public documentation scan failed"),
            (WIKI, "classification", "internal marker scan failed"),
        )
        for script, pattern, message in scans:
            with self.subTest(script=script, pattern=pattern):
                self.env["SCAN_FAIL_PATTERN"] = pattern
                result = self.run_gate(script)
                self.assert_rejected(result, 2, message)
                self.assertIn("synthetic scan error", result.stderr)

    def test_git_tracking_and_ignore_errors_fail_closed_in_a_checkout(self):
        self.write(".git", "synthetic checkout marker\n")
        shim = self.write(
            "bin/git",
            "#!/usr/bin/env python3\n"
            "import os, sys\n"
            "if sys.argv[1] == os.environ['FAILED_GIT_CHECK']:\n"
            "    sys.exit(128)\n"
            "if sys.argv[1] == 'rev-parse':\n"
            "    print('true')\n",
        )
        shim.chmod(0o755)
        for check, message in (("ls-files", "cannot verify tracking"),
                               ("check-ignore", "cannot verify Git ignore rules")):
            with self.subTest(check=check):
                self.env["FAILED_GIT_CHECK"] = check
                self.assert_rejected(self.run_gate(WIKI), 2, message)

    def test_both_wiki_ignores_are_required(self):
        for present, missing in (("wiki", "internal-wiki"), ("internal-wiki", "wiki")):
            with self.subTest(missing=missing):
                self.write(".gitignore", f"/{present}/\n")
                self.assert_rejected(self.run_gate(WIKI), 1, f".gitignore must exclude /{missing}/")

    def test_wiki_symlinks_are_rejected_before_marker_scan(self):
        for wiki in ("wiki", "internal-wiki"):
            with self.subTest(wiki=wiki):
                target = self.write(f"{wiki}/page.md", MARKER + "\n")
                link = self.docs / ".hidden.md"
                link.symlink_to(target)
                self.addCleanup(link.unlink, missing_ok=True)
                self.assert_rejected(self.run_gate(WIKI), 1, "symlink reaches a private wiki")
                link.unlink()


if __name__ == "__main__":
    unittest.main()
