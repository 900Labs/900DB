"""Exercise the sample generator in disposable working directories."""

from contextlib import closing
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "create-sample.py"


class SampleTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def generate(self, *, success=True):
        result = subprocess.run(
            [sys.executable, str(SCRIPT)], cwd=self.root, capture_output=True, text=True
        )
        if not success:
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "")
            self.assertIn("exports", result.stderr)
            self.assertNotIn(str(self.root), result.stderr)
            self.assertNotIn("Traceback", result.stderr)
            return
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertRegex(result.stdout, r"\Aexports/sample-[a-z0-9_]+/inventory\.sqlite\n\Z")
        path = self.root / result.stdout.strip()
        self.assertTrue(path.is_file())
        self.assertEqual(list(path.parent.iterdir()), [path])
        return path

    def test_inventory_and_walkthrough(self):
        path = self.generate()
        with closing(sqlite3.connect(path)) as db:
            self.assertEqual(db.execute("PRAGMA integrity_check").fetchone(), ("ok",))
            tables = db.execute("SELECT name FROM sqlite_master WHERE type='table'")
            self.assertEqual(tables.fetchall(), [("items",)])
            columns = db.execute("PRAGMA table_info(items)")
            self.assertEqual(
                [(c[1], c[2], c[5]) for c in columns],
                [("id", "INTEGER", 1), ("name", "TEXT", 0), ("quantity", "INTEGER", 0)],
            )
            query = "SELECT id, name, quantity FROM items ORDER BY id"
            self.assertEqual(
                db.execute(query + " LIMIT 3").fetchall(),
                [(1, "Item 001", 2), (2, "Item 002", 4), (3, "Item 003", 6)],
            )
            first = db.execute(query + " LIMIT 100").fetchall()
            second = db.execute(query + " LIMIT 100 OFFSET 100").fetchall()
            self.assertEqual((len(first), len(second)), (100, 50))
            self.assertEqual(
                first + second, [(i, f"Item {i:03d}", i * 2) for i in range(1, 151)]
            )

    def test_rerun_preserves_existing_files(self):
        previous = self.generate()
        original = previous.read_bytes()
        source = self.root / "exports" / "inventory.sqlite"
        source.write_bytes(b"existing file")
        current = self.generate()
        self.assertNotEqual(current.parent, previous.parent)
        self.assertEqual(previous.read_bytes(), original)
        self.assertEqual(source.read_bytes(), b"existing file")

    def test_refuses_file_as_exports_directory(self):
        existing = self.root / "exports"
        existing.write_bytes(b"keep")
        self.generate(success=False)
        self.assertEqual(existing.read_bytes(), b"keep")

    def test_refuses_redirected_exports_directory(self):
        other = self.root / "other"
        other.mkdir()
        try:
            (self.root / "exports").symlink_to(other, target_is_directory=True)
        except (NotImplementedError, OSError):
            self.skipTest("Creating directory links is unavailable")
        self.generate(success=False)
        self.assertEqual(list(other.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
