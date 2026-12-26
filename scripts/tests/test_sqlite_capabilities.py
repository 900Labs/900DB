"""Mutate disposable copies of the public SQLite capability claims and manifests."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
CHECK = ROOT / "scripts/check-sqlite-capabilities.py"
DOCS = (ROOT / "docs/reference/capability-matrix.md").read_text(encoding="utf-8")
MANIFEST = (ROOT / "src-tauri/tests/data/sqlite-operation-controls.json").read_text(encoding="utf-8")
LIMITS = (ROOT / "src-tauri/tests/data/sqlite-result-limits.json").read_text(encoding="utf-8")
EXPORT = (ROOT / "src-tauri/tests/data/sqlite-export.json").read_text(encoding="utf-8")
CONTROLS = json.loads(MANIFEST)


class SQLiteCapabilityTests(unittest.TestCase):
    def check(self, docs=DOCS, manifest=MANIFEST, limits=LIMITS, export=EXPORT):
        with tempfile.TemporaryDirectory() as tmp:
            matrix = Path(tmp) / "matrix.md"
            data = Path(tmp) / "controls.json"
            results = Path(tmp) / "limits.json"
            properties = Path(tmp) / "export.json"
            properties.write_text(export, encoding="utf-8")
            matrix.write_text(docs, encoding="utf-8")
            data.write_text(manifest, encoding="utf-8")
            results.write_text(limits, encoding="utf-8")
            return subprocess.run(
                [sys.executable, CHECK, "--docs", matrix, "--manifest", data,
                 "--limits", results, "--export", properties],
                capture_output=True, text=True, timeout=10,
            )

    def test_published_tables_match_the_manifests(self):
        result = self.check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_busy_wait_is_not_a_statement_deadline(self):
        ms = CONTROLS["busy_timeout_ms"]
        claimed = DOCS.replace("Automatic statement deadline | None", f"Automatic statement deadline | {ms} ms")
        self.assertNotEqual(claimed, DOCS)
        for manifest in (MANIFEST, json.dumps(dict(CONTROLS, statement_timeout_ms=ms))):
            with self.subTest(manifest=manifest):
                result = self.check(claimed, manifest)
                self.assertEqual(result.returncode, 1)
                self.assertIn("deadline", result.stderr)

    def test_rejects_stale_ambiguous_or_incomplete_claims(self):
        for old, new in (
            (CONTROLS["sqlite_version"], "0.0.0"),
            ("MySQL | SQLite", "SQLite | MySQL"),
            ("[SQLite controls](#sqlite-operation-controls)", "Dev builds"),
            ("| Operation controls |", "| Operation cancel/timeout | MVP | MVP | Dev builds | MVP |\n| Operation controls |"),
            ("| Native SQL workbench | MVP | MVP |", "| Native SQL workbench | MVP | MVP | 500 ms statement timeout"),
            ("## SQLite operation controls", "## SQLite operation controls  \n\n## SQLite operation controls"),
            ("| Manual cancellation | Best effort |", ""),
            ("Best effort", "Guaranteed"),
            ("ms for lock waits", "s for lock waits"),
            ("Automatic statement deadline | None |", "Automatic statement deadline | None |\n| Busy timeout | 5 s |"),
        ):
            with self.subTest(old=old):
                self.assertIn(old, DOCS)
                self.assertEqual(self.check(DOCS.replace(old, new)).returncode, 1)

    def test_rejects_stale_or_ambiguous_result_claims(self):
        for old, new in (
            ("[Browse limits](#sqlite-result-limits)", "200 rows"),
            ("[Query limits](#sqlite-result-limits)", "8 MiB serialized JSON"),
            ("| Operation controls |", "| Preview | MVP | MVP | 5,000 rows | MVP |\n| Operation controls |"),
            ("| Operation controls |", "| Preview | MVP | MVP | 16 MiB | MVP |\n| Operation controls |"),
            ("## SQLite result limits", ""),
            ("## SQLite result limits", "## SQLite result limits\n\n## SQLite result limits"),
            ("| Browse page | 100 |", "| Browse page | 101 |"),
            ("| Query batch | 100 | 512 KiB |", ""),
            ("| Query preview | 1,000 | 8 MiB |", "| Query preview | 1,000 | 8 MB |"),
            ("Estimated size", "Maximum serialized size"),
            ("Serialized JSON can be larger.", "Serialized JSON cannot be larger."),
        ):
            with self.subTest(old=old, new=new):
                self.assertIn(old, DOCS)
                self.assertEqual(self.check(DOCS.replace(old, new)).returncode, 1)
        for extra in (
            "| Query preview | 2,000 | 16 MiB |",
            "| Table/document browse | MVP | MVP | Dev builds (1,000 rows) | MVP |",
        ):
            with self.subTest(extra=extra):
                self.assertEqual(self.check(extra + "\n\n" + DOCS).returncode, 1)

    def test_rejects_invalid_or_stale_result_manifest(self):
        data = json.loads(LIMITS)
        for bad in (
            "[]", "{}", LIMITS.replace("{", '{"query_batch_rows": 99,', 1),
            json.dumps(dict(data, sqlite_version="0.0.0")),
            json.dumps(dict(data, unexpected=True)),
            json.dumps(dict(data, browse_page_rows=True)),
            json.dumps(dict(data, query_batch_rows=100.0)),
            json.dumps(dict(data, query_preview_rows=0)),
            json.dumps(dict(data, browse_page_estimated_bytes=524289)),
            json.dumps(dict(data, query_batch_estimated_bytes=1048576)),
            json.dumps(dict(data, query_preview_estimated_bytes=8388608.0)),
        ):
            with self.subTest(limits=bad):
                self.assertEqual(self.check(limits=bad).returncode, 1)

    def test_rejects_unsupported_export_even_with_matching_manifest_changes(self):
        data = json.loads(EXPORT)
        for old, new, changes in (
            ("Current Query editor SQL", "Last executed SQL", {"source": "last_query"}),
            ("even beyond the preview limits", "preview only", {"preview_limited": True}),
            ("| Unavailable |", "| Browse page |", {"browse_page": True}),
            ("| Unavailable |", "| Selection |", {"selection": True}),
            ("| Unavailable |", "| Browse filter |", {"browse_filter": True}),
            ("No header", "With header", {"csv_header": True}),
            ("formula protection enabled", "raw CSV", {"csv_formula_protection": False}),
            ("One array of tagged values per row, in column order", "Named objects", {"ndjson_rows": "objects"}),
            ("Opaque display marker in both formats", "Original bytes", {"invalid_utf8_text": "preserved"}),
            ("64 KiB per value", "128 KiB per value", {"max_text_bytes": 131072, "max_blob_bytes": 131072}),
        ):
            with self.subTest(changes=changes):
                self.assertIn(old, DOCS)
                claimed = DOCS.replace(old, new)
                self.assertEqual(self.check(claimed).returncode, 1)
                self.assertEqual(self.check(claimed, export=json.dumps(data | changes)).returncode, 1)

    def test_rejects_ambiguous_or_incomplete_export_claims(self):
        for old, new in (
            ("[Export scope and formats](#sqlite-export)", "CSV and NDJSON"),
            ("[Planned only](#sqlite-export)", "Dev builds"),
            ("## SQLite export", "## SQLite export\n\n## SQLite export"),
            ("| Export property |", "| Property |"),
            ("| CSV | No header, formula protection enabled |\n", ""),
            ("| NDJSON |", "| NDJSON | Lossless timestamps |\n| NDJSON |"),
            ("does not infer decimal or timestamp types", "preserves declared decimal and timestamp types"),
            ("| Import |", "|Selection export|MVP|MVP|Dev builds|MVP|\n| Import |"),
        ):
            with self.subTest(old=old):
                self.assertIn(old, DOCS)
                self.assertEqual(self.check(DOCS.replace(old, new)).returncode, 1)
        for extra in ("| CSV | Raw |", "| Browse page / selection / filter export | MVP | MVP | Dev builds | MVP |"):
            with self.subTest(extra=extra):
                self.assertEqual(self.check(DOCS + "\n" + extra).returncode, 1)

    def test_rejects_invalid_export_manifest(self):
        data = json.loads(EXPORT)
        for bad in (
            "[]", "{}", EXPORT.replace("{", '{"source": "preview",', 1),
            json.dumps(dict(data, sqlite_version="0.0.0")),
            json.dumps(dict(data, unknown=True)),
            json.dumps(dict(data, csv_header=0)),
            json.dumps(dict(data, csv_formula_protection=1)),
            json.dumps(dict(data, max_text_bytes=65536.0)),
            json.dumps(dict(data, max_blob_bytes=65537)),
        ):
            with self.subTest(export=bad):
                self.assertEqual(self.check(export=bad).returncode, 1)

    def test_rejects_invalid_manifest_even_if_the_table_is_correct(self):
        for bad in (
            "{", "{}", "[]",
            MANIFEST.replace("{", '{"statement_timeout_ms": 500,', 1),
            json.dumps(dict(CONTROLS, manual_cancel="guaranteed")),
            json.dumps(dict(CONTROLS, busy_timeout_ms=True)),
            json.dumps(dict(CONTROLS, busy_timeout_ms=0)),
            json.dumps(dict(CONTROLS, unexpected=True)),
        ):
            with self.subTest(manifest=bad):
                self.assertEqual(self.check(manifest=bad).returncode, 1)
