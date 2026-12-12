"""Public documentation links and commit message hygiene."""

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]


class PublicFilesTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.script = self.root / "scripts/check-markdown-links.py"
        self.script.parent.mkdir()
        shutil.copyfile(ROOT / "scripts" / self.script.name, self.script)

    def check_links(self, *args):
        return subprocess.run([sys.executable, self.script, *args], capture_output=True, text=True)

    def test_build_output_is_skipped_but_public_links_to_private_files_are_rejected(self):
        for folder in (".venv-docs", "wiki", "internal-wiki"):
            path = self.root / folder
            path.mkdir()
            (path / "test.md").write_text("[broken](gone.md)", encoding="utf-8")
        self.assertEqual(self.check_links().returncode, 0)
        self.assertIn("internal-wiki/test.md", self.check_links("--include-internal").stderr)
        for link in ("[doc](%77iki/test.md)", "![image](internal-wiki/test.md)"):
            (self.root / "README.md").write_text(link, encoding="utf-8")
            result = self.check_links()
            self.assertEqual(result.returncode, 1)
            self.assertIn("public link reaches a private wiki", result.stderr)

    def test_remove_agent_trailers_and_keep_human_credit(self):
        path = self.root / "message"
        credit = "Co-authored-by: Contributor <contributor@example.invalid>\n"
        agent = "cursoragent" + "@" + "cursor.com"
        path.write_text("Test subject\n\n" + credit + f"Signed-off-by: Tool <{agent}>\n"
                        + "Co-authored-by: Cursor\nMade with Cursor\n", encoding="utf-8")
        subprocess.run(["sh", ROOT / ".githooks/commit-msg", path], check=True)
        self.assertEqual(path.read_text(encoding="utf-8"), "Test subject\n\n" + credit)
