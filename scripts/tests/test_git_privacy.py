import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]
CHECK = SCRIPTS / "check_git_privacy.py"
NOREPLY_DOMAIN = "users.noreply.github.com"
ORG_EMAIL = f"265666979+900Labs@{NOREPLY_DOMAIN}"
ORG_LEGACY_EMAIL = f"900Labs@{NOREPLY_DOMAIN}"
PRIVATE_EMAIL = "harper.quill@" + "privacy-fixture.dev"
MACHINE = "-".join(("Fixture-Operator", "MacBook", "Pro"))
WIN_MACHINE = "DESKTOP" + "-F1X7UR3"
ACCOUNT = "fixtureoperator"
GIT_ENV = {
    **{key: value for key, value in os.environ.items() if not key.startswith("GIT_")},
    "GIT_AUTHOR_NAME": "900Labs",
    "GIT_AUTHOR_EMAIL": ORG_EMAIL,
    "GIT_COMMITTER_NAME": "900Labs",
    "GIT_COMMITTER_EMAIL": ORG_EMAIL,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_TERMINAL_PROMPT": "0",
}


@unittest.skipUnless(shutil.which("git"), "requires Git")
class GitPrivacyTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.git("init", "--quiet", "-b", "trunk")
        self.git("config", "core.hooksPath", os.devnull)
        self.write("README.md", "Clean fixture\n")
        self.base = self.commit("Start clean")

    def git(self, *args, data=None, env=None):
        return subprocess.run(
            ["git", *args], cwd=self.root, env={**GIT_ENV, **(env or {})},
            input=data, capture_output=True, check=True,
        ).stdout

    def write(self, name, data):
        file = self.root / name
        file.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(data, bytes):
            file.write_bytes(data)
        else:
            file.write_text(data, encoding="utf-8")
        return file

    def commit(self, message, **identity):
        self.git("add", "--all", "--")
        self.git("commit", "--quiet", "--allow-empty", "--no-gpg-sign", "-m", message, env=identity)
        return self.git("rev-parse", "HEAD").decode("ascii").strip()

    def scan(self, *args, cwd=None, env=None, entry=CHECK, hostname=None):
        command = [sys.executable, "-W", "error::DeprecationWarning"]
        if hostname is not None:
            command.extend((
                "-c",
                "import runpy, socket, sys; host = sys.argv.pop(1); "
                "socket.gethostname = lambda: host; sys.argv.pop(0); "
                "runpy.run_path(sys.argv[0], run_name='__main__')",
                hostname,
            ))
        return subprocess.run(
            [*command, entry, *args],
            cwd=cwd or self.root, env={**GIT_ENV, **(env or {})}, capture_output=True,
            text=True, timeout=15, check=False,
        )

    def assert_masked(self, result, *values):
        output = result.stdout + result.stderr
        for value in (str(self.root), *values):
            self.assertFalse(value in output, "untrusted fixture content leaked")

    def test_removed_cache_is_found_on_a_merge_side_outside_the_tip(self):
        self.git("checkout", "--quiet", "-b", "side")
        cache_name = "scripts/__pycache__/build.cpython-312.pyc"
        self.write(cache_name, b"\0" + str(self.root).encode() + b"/source.py")
        marked_commit = self.commit("Add generated output")
        (self.root / cache_name).unlink()
        self.commit("Remove generated output")
        self.git("checkout", "--quiet", "trunk")
        self.git("merge", "--quiet", "--no-ff", "--no-edit", "side")

        result = self.scan("--base", self.base)
        self.assertEqual(result.returncode, 1)
        self.assertIn("blocked-path", result.stdout)
        self.assertIn("non-text", result.stdout)
        self.assertIn(marked_commit, result.stdout)
        self.assert_masked(result, cache_name, "source.py")
        self.assertEqual(self.scan().returncode, 1)
        self.assertEqual(self.scan("--base", "HEAD").returncode, 0)
        self.assertEqual(self.scan("--head", self.base).returncode, 0)

    def test_trees_paths_blobs_and_ignored_scope_are_scanned_completely(self):
        unix_path = "/".join(("Users", ACCOUNT, "config.toml"))
        self.write(unix_path, "Tracked fixture\n")
        self.write("target/fixture.txt", WIN_MACHINE)
        self.write("wiki/personal-notes.md", "Marked as private\n")
        self.write("docs/host-data.txt", MACHINE)
        self.write("scripts/notes.txt", "Clean fixture\n")
        self.commit("Add artifacts")
        result = self.scan("--base", "HEAD", cwd=self.root / "scripts")
        self.assertEqual(result.returncode, 1)
        self.assertIn("local-path  file path", result.stdout)
        self.assertIn("machine-host  blob", result.stdout)
        self.assertIn("blocked-path", result.stdout)
        self.assert_masked(result, unix_path, "config.toml", WIN_MACHINE, MACHINE, "personal-notes")

    def test_index_scans_staged_bytes_and_never_uses_working_tree_rules(self):
        path = self.write("staged.txt", WIN_MACHINE)
        self.git("add", "--", path.name)
        path.write_text("Clean replacement", encoding="utf-8")
        self.assertEqual(self.scan("--index").returncode, 1)
        self.assertEqual(self.scan().returncode, 0)
        self.git("add", "--", path.name)
        path.write_text(MACHINE, encoding="utf-8")
        self.assertEqual(self.scan("--index").returncode, 0)
        self.assertEqual(self.scan().returncode, 0)

    def test_metadata_trailers_and_commit_messages_are_scanned_and_masked(self):
        personal_name = "Harper Quill"
        uid = f"82+fixture-contributor@{NOREPLY_DOMAIN}"
        self.commit(
            f"Public alias is supported\n\nSigned-off-by: fixture-contributor <{uid}>",
            GIT_AUTHOR_NAME="fixture-contributor", GIT_AUTHOR_EMAIL=uid,
            GIT_COMMITTER_EMAIL=ORG_LEGACY_EMAIL,
        )
        self.assertEqual(self.scan("--base", self.base).returncode, 0)
        self.write("scripts/org-allowlist.txt", "privacy-fixture.dev\n")
        self.commit(
            f"Move from {MACHINE}\n\nCo-authored-by: {personal_name} <{PRIVATE_EMAIL}>",
            GIT_AUTHOR_NAME=personal_name, GIT_AUTHOR_EMAIL=uid,
            GIT_COMMITTER_EMAIL=PRIVATE_EMAIL,
        )
        result = self.scan("--base", self.base)
        self.assertEqual(result.returncode, 1)
        for tag in ("commit-author", "commit-committer", "identity-trailer", "machine-host", "email"):
            self.assertIn(tag, result.stdout)
        self.assert_masked(result, personal_name, PRIVATE_EMAIL, MACHINE, uid)

    def test_pr_text_and_outbound_ref_are_scanned_with_no_raw_snippets(self):
        win_path = chr(92).join(("C:", "Users", ACCOUNT, "draft.md"))
        draft = self.write(f"{MACHINE}.md", f"PR title\n\nBrowse at {win_path}\n")
        result = self.scan("--pr-text", str(draft), "--ref-name", f"refs/heads/{WIN_MACHINE}")
        self.assertEqual(result.returncode, 1)
        self.assertIn("local-path  PR draft", result.stdout)
        self.assertIn("machine-host  outbound ref", result.stdout)
        self.assert_masked(result, MACHINE, WIN_MACHINE, win_path, "draft.md")

        draft.write_text(f"Signed-off-by: 900 Labs <{ORG_LEGACY_EMAIL}>\n", encoding="utf-8")
        self.assertEqual(self.scan("--pr-text", str(draft)).returncode, 0)
        draft.write_text("   \n", encoding="utf-8")
        self.assertEqual(self.scan("--pr-text", str(draft)).returncode, 2)
        self.assertEqual(self.scan("--pr-text", str(self.root / WIN_MACHINE)).returncode, 2)

    def test_absolute_temporary_worktree_drive_and_file_url_paths_are_detected(self):
        sample = "900db-privacy-trial"
        locations = [
            f"/{root}/{sample}/draft.md"
            for root in ("tmp", "private/tmp", "var/tmp", "workspace", "worktrees", "mnt")
        ] + [
            chr(92).join(("D:", "engineering", sample, "draft.md")),
            "/".join(("Z:", "Temp", sample, "draft.md")),
            f"file:{'/' * 3}scratch/{sample}/draft.md",
            "file:" + "/" * 3 + "/".join(("D:", "engineering", sample, "draft.md")),
            f"file://localhost/{sample}/draft.md",
        ]
        draft = self.write("draft.md", "\n".join(locations))
        result = self.scan("--pr-text", str(draft))
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.count("local-path  PR draft"), len(locations))
        self.assert_masked(result, sample, *locations)

    def test_relative_paths_public_urls_and_version_labels_are_clean(self):
        draft = self.write("draft.md", "\n".join((
            "Build file at ./workspace/samples/example.txt",
            "Nested example at fixtures/tmp/sample.md",
            "https://docs.example.org/tmp/sample.md",
            "https://docs.example.org/home/example.txt",
            "https://docs.example.org/guide/C:/build/example.txt",
            "https://docs.example.org/guide//workspace/example.txt",
            f"file:{'/' * 3}etc/hostname",
            "release/" + "1.2.3" + "@" + "deps.fixture.dev",
        )))
        self.assertEqual(self.scan("--pr-text", str(draft)).returncode, 0)

    def test_numeric_email_and_labelled_unicode_name_are_detected(self):
        email = "14855199" + "@" + "privacy-fixture.dev"
        nfd_name = "E" + "\u0301" + "lodie Nørgaard"
        self.write("notes.md", f"Contact {email}\nreviewer: {nfd_name}\n")
        self.commit("Include identifying material")
        result = self.scan("--base", self.base)
        self.assertEqual(result.returncode, 1)
        self.assertIn("email  blob", result.stdout)
        self.assertIn("personal-name  blob", result.stdout)
        self.assert_masked(result, email, nfd_name, "Nørgaard", "notes.md")

    def test_machine_and_operator_identifiers_can_be_found_with_name_separators(self):
        draft = self.write("draft.md", f"CLI output from {ACCOUNT}\n")
        host = "samplemachine"
        self.write(f"artifact_{ACCOUNT}_logs.txt", "Clean contents\n")
        self.git("add", "--", f"artifact_{ACCOUNT}_logs.txt")
        result = self.scan(
            "--index", "--pr-text", str(draft), "--ref-name", f"refs/heads/fix-{host}-logs",
            env={"HOME": str(self.root / ACCOUNT)}, hostname=host,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("local-identity  file path", result.stdout)
        self.assertIn("local-identity  PR draft", result.stdout)
        self.assertIn("machine-host  outbound ref", result.stdout)
        self.assert_masked(result, ACCOUNT, host)

    def test_missing_and_broken_helpers_fail_without_an_import_traceback(self):
        script = self.write(f"{MACHINE}/check_git_privacy.py", CHECK.read_bytes())
        helper = f"{MACHINE}/scan-sensitive.py"
        for contents in (None, f"invalid $ {WIN_MACHINE}\n", "PATTERNS = []\n"):
            with self.subTest(helper_present=contents is not None):
                if contents is not None:
                    self.write(helper, contents)
                result = self.scan(entry=script)
                self.assertEqual(result.returncode, 2)
                self.assertIn("could not load the sensitive-data scanner", result.stderr)
                self.assertNotIn("Traceback", result.stderr)
                self.assert_masked(result, MACHINE, WIN_MACHINE)

    def test_unknown_binary_and_non_utf8_block_both_index_and_commit(self):
        self.write("payload.bin", b"fixture\0payload")
        self.write("notes.md", b"this is not UTF-8: \xff")
        self.git("add", "--all")
        self.assertEqual(self.scan("--index").stdout.count("non-text"), 2)
        self.commit("Include unsupported bytes")
        result = self.scan("--base", self.base)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.count("non-text"), 2)
        self.assert_masked(result, "payload.bin", "notes.md")

    def test_png_and_positive_controls_are_pinned_to_path_and_content(self):
        control = "scripts/fixtures/scanner/pos-machine-host.md"
        known_bytes = (SCRIPTS.parent / control).read_bytes()
        png = "src-tauri/icons/32x32.png"
        known_png = (SCRIPTS.parent / png).read_bytes()
        self.write(control, known_bytes)
        self.write(png, known_png)
        self.commit("Add reviewed control and icon")
        self.assertEqual(self.scan("--base", self.base).returncode, 0)

        self.write("a-duplicate.md", known_bytes)
        self.write(png, known_png + b"\0")
        self.commit("Copy control and update icon")
        result = self.scan("--base", "HEAD")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.count("machine-host"), 1)
        self.assertIn("unreviewed-asset", result.stdout)

        self.write(control, known_bytes + WIN_MACHINE.encode())
        self.commit("Modify a pinned control")
        result = self.scan("--base", "HEAD")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.count("machine-host"), 2)
        self.assert_masked(result, WIN_MACHINE, control, "a-duplicate.md")

    def test_invalid_nonancestor_and_annotated_refs_fail_closed(self):
        result = self.scan("--head", WIN_MACHINE)
        self.assertEqual(result.returncode, 2)
        self.assert_masked(result, WIN_MACHINE)
        result = self.scan(f"--{WIN_MACHINE}")
        self.assertEqual(result.returncode, 2)
        self.assert_masked(result, WIN_MACHINE)

        self.git("checkout", "--quiet", "-b", "side")
        other = self.commit("Side commit")
        self.git("checkout", "--quiet", "trunk")
        self.commit("Trunk commit")
        result = self.scan("--base", other)
        self.assertEqual(result.returncode, 2)
        self.assertIn("ancestor", result.stderr)
        self.git("tag", "-a", "annotated", "-m", WIN_MACHINE)
        result = self.scan("--head", "annotated")
        self.assertEqual(result.returncode, 2)
        self.assert_masked(result, WIN_MACHINE)

    def test_replace_objects_and_grafts_cannot_hide_history(self):
        self.write("notes.md", WIN_MACHINE)
        marked_commit = self.commit("Add notes")
        self.write("notes.md", "Clean replacement")
        head = self.commit("Remove identifying notes")
        self.git("replace", marked_commit, self.base)
        self.write(".git/info/grafts", head + "\n")
        result = self.scan()
        self.assertEqual(result.returncode, 1)
        self.assertIn("machine-host", result.stdout)
        self.assert_masked(result, WIN_MACHINE)

    def test_shallow_history_is_rejected_even_with_a_local_base(self):
        self.commit("Leave a parent outside the clone")
        clone = self.root / "shallow"
        self.git("clone", "--quiet", "--depth=1", self.root.as_uri(), str(clone))
        result = self.scan("--base", "HEAD", cwd=clone)
        self.assertEqual(result.returncode, 2)
        self.assertIn("full Git history", result.stderr)
        self.assertEqual(self.scan("--index", cwd=clone).returncode, 0)

    def test_missing_blob_and_oversized_blob_fail_without_reviewing_raw_bytes(self):
        self.write("notes.md", "Presumed staged content")
        self.git("add", "--all")
        oid = self.git("rev-parse", ":notes.md").strip().decode("ascii")
        (self.root / ".git" / "objects" / oid[:2] / oid[2:]).unlink()
        result = self.scan("--index")
        self.assertEqual(result.returncode, 2)
        self.assertIn("missing", result.stderr)

        path = self.write("notes.md", "")
        with path.open("wb") as file:
            file.truncate(17 * 1024 * 1024)
        self.git("add", "--", path.name)
        result = self.scan("--index")
        self.assertEqual(result.returncode, 2)
        self.assertIn("size limit", result.stderr)

    def test_file_links_and_submodules_are_rejected_without_following_them(self):
        link = self.root / "linked.md"
        try:
            link.symlink_to(self.root / "README.md")
        except (NotImplementedError, OSError):
            self.skipTest("requires symlinks")
        self.git("add", "--all")
        self.git("update-index", "--add", "--cacheinfo", f"160000,{self.base},embedded")
        result = self.scan("--index")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.count("unsupported-file-mode"), 2)
        self.assert_masked(result, "linked.md", "embedded")


if __name__ == "__main__":
    unittest.main()
