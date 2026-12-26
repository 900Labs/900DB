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
DISCOVERY = (ROOT / "src-tauri/tests/data/sqlite-discovery.json").read_text(encoding="utf-8")
WORKSPACE = (ROOT / "src-tauri/tests/data/sqlite-workspace.json").read_text(encoding="utf-8")
CONTROLS = json.loads(MANIFEST)


class SQLiteCapabilityTests(unittest.TestCase):
    def check(self, docs=DOCS, manifest=MANIFEST, limits=LIMITS, export=EXPORT, discovery=DISCOVERY, workspace=WORKSPACE):
        with tempfile.TemporaryDirectory() as tmp:
            matrix = Path(tmp) / "matrix.md"
            data = Path(tmp) / "controls.json"
            results = Path(tmp) / "limits.json"
            properties = Path(tmp) / "export.json"
            storage = Path(tmp) / "workspace.json"
            storage.write_text(workspace, encoding="utf-8")
            navigator = Path(tmp) / "discovery.json"
            navigator.write_text(discovery, encoding="utf-8")
            properties.write_text(export, encoding="utf-8")
            matrix.write_text(docs, encoding="utf-8")
            data.write_text(manifest, encoding="utf-8")
            results.write_text(limits, encoding="utf-8")
            return subprocess.run(
                [sys.executable, CHECK, "--docs", matrix, "--manifest", data,
                 "--limits", results, "--export", properties, "--discovery", navigator, "--workspace", storage],
                capture_output=True, text=True, timeout=10,
            )

    def test_published_tables_match_the_manifests(self):
        result = self.check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_workspace_rejects_false_claims_even_with_matching_manifest(self):
        data = json.loads(WORKSPACE)
        for old, new, changes in (
            ("100 saved entries", "101 saved entries", {"history_entries": 101}),
            ("newest first", "oldest first", {"history_order": "oldest_first"}),
            ("Clearing Activity keeps", "Clearing Activity deletes", {"clear_preserves_draft": False}),
            ("one saved draft", "two saved drafts", {"draft_slots": 2}),
            ("64 KiB as text", "128 KiB as text", {"draft_max_bytes": 131072}),
            ("never runs automatically", "always runs automatically", {"restore_executes": True}),
        ):
            with self.subTest(field=old):
                self.assertIn(old, DOCS)
                claimed = DOCS.replace(old, new)
                self.assertEqual(self.check(claimed).returncode, 1)
                self.assertEqual(self.check(claimed, workspace=json.dumps(data | changes)).returncode, 1)

    def test_workspace_requires_unambiguous_table_and_best_effort_note(self):
        for old, new in (
            ("## SQLite workspace", "## SQLite workspace\n\n## SQLite workspace"),
            ("| Shell feature |", "| Future feature |"),
            ("show the saved Activity count", "show a cloud count"),
            ("Saving is best effort.", "Saving is guaranteed."),
            ("shared across SQLite files", "stored per file"),
            ("macOS Quit wait", "Quit on every platform wait"),
            ("offer to keep editing", "discard all edits"),
            ("A force quit can still lose edits.", "Every force quit saves your draft."),
            ("| Draft restore on startup |", "| Draft restore on startup | Disabled |\n| Draft restore on startup |"),
            ("| Settings dialog |", "| More drafts | Unlimited |\n| Settings dialog |"),
        ):
            with self.subTest(old=old):
                self.assertIn(old, DOCS)
                self.assertEqual(self.check(DOCS.replace(old, new)).returncode, 1)
        self.assertEqual(self.check(DOCS + "\n| Local activity history + clear | Unlimited |").returncode, 1)

    def test_workspace_requires_the_exact_typed_manifest(self):
        data = json.loads(WORKSPACE)
        for invalid in (
            "[]", "{}", WORKSPACE.replace("{", '{"draft_slots": 1,', 1),
            json.dumps(dict(data, sqlite_version="0.0.0")),
            json.dumps(dict(data, restore_executes=0)),
            json.dumps(dict(data, draft_slots=True)),
            json.dumps(dict(data, history_entries=100.0)),
            json.dumps(dict(data, draft_max_bytes=65537)),
            json.dumps(dict(data, per_file=False)),
        ):
            with self.subTest(manifest=invalid):
                self.assertEqual(self.check(workspace=invalid).returncode, 1)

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

    def test_rejects_unsupported_discovery_even_with_matching_manifest_changes(self):
        data = json.loads(DISCOVERY)
        for old, new, changes in (
            ("views in main", "views in all schemas", {"schema": "all"}),
            ("First 10,000", "First 10,001", {"object_limit": 10001}),
            ("First 1,024", "First 1,025", {"column_limit": 1025}),
            ("Nonempty, up to 256", "Nonempty, up to 257", {"name_max_bytes": 257}),
            ("Up to 256 UTF-8 bytes, longer", "Up to 257 UTF-8 bytes, longer", {"declared_type_max_bytes": 257}),
            ("literal prefix `sqlite_`", "pattern `sqlite_%`", {"reserved_prefix": "sqlite_%"}),
            ("loaded on demand", "loaded on connect", {"columns_on_demand": False}),
        ):
            with self.subTest(changes=changes):
                self.assertIn(old, DOCS)
                claimed = DOCS.replace(old, new)
                self.assertEqual(self.check(claimed).returncode, 1)
                result = self.check(claimed, discovery=json.dumps(data | changes))
                self.assertEqual(result.returncode, 1)
                self.assertIn("discovery manifest", result.stderr)

    def test_rejects_ambiguous_or_incomplete_discovery_claims(self):
        for old, new in (
            ("[Navigator limits](#sqlite-schema-discovery)", "All objects visible"),
            ("[Column metadata](#sqlite-schema-discovery)", "[Columns](#sqlite-result-limits)"),
            ("native definitions planned", "native definitions available"),
            ("## SQLite schema discovery", ""),
            ("## SQLite schema discovery", "## SQLite schema discovery\n\n## SQLite schema discovery"),
            ("## SQLite schema discovery", "## SQLITE   Schema Discovery ##\n\n## SQLite schema discovery"),
            ("tables and views", "tables, indexes and views"),
            ("ordered by name", "ordered by creation date"),
            ("regardless of ASCII case", "case-sensitive"),
            ("Nonempty, up to", "Up to"),
            ("UTF-8 bytes", "characters"),
            ("longer types hidden", "longer types shortened"),
            ("| Incomplete metadata | Warn even when all names are omitted |\n", ""),
            ("apply before the name length checks", "apply after the name length checks"),
            ("Skipped names leave gaps.", "Skipped names are replaced."),
            ("Hiding a type keeps the column visible.", "Hiding a type removes the column."),
            ("## SQLite operation controls", "All columns are always shown.\n\n## SQLite operation controls"),
            ("| Import |", "|Navigator|MVP|MVP|No limits|MVP|\n| Import |"),
            ("| Import |", "| Object limits | MVP | MVP | Unbounded | MVP |\n| Import |"),
            ("| Import |", "| Scope | MVP | MVP | All schemas | MVP |\n| Import |"),
            ("| Import |", "|Extra|MVP|MVP|50,000 objects|MVP|\n| Import |"),
        ):
            with self.subTest(old=old, new=new):
                self.assertIn(old, DOCS)
                self.assertEqual(self.check(DOCS.replace(old, new)).returncode, 1)
        for extra in (
            "| columns | Unlimited |",
            "| Reserved   names | All visible |",
            "| Declared types | All visible |",
            "| Lazy object discovery | MVP | MVP | All schemas | MVP |",
            "| Structure/native definition inspection | MVP | MVP | All definitions | MVP |",
        ):
            with self.subTest(extra=extra):
                self.assertEqual(self.check(DOCS + "\n" + extra).returncode, 1)

    def test_rejects_invalid_discovery_manifest(self):
        data = json.loads(DISCOVERY)
        for bad in (
            "[]", "{}", DISCOVERY.replace("{", '{"object_limit": 1,', 1),
            json.dumps(dict(data, sqlite_version="0.0.0")),
            json.dumps(dict(data, unknown=True)),
            json.dumps({key: value for key, value in data.items() if key != "schema"}),
            json.dumps(dict(data, columns_on_demand=1)),
            json.dumps(dict(data, object_limit=10000.0)),
            json.dumps(dict(data, column_limit=1024.0)),
            json.dumps(dict(data, name_max_bytes=256.0)),
            json.dumps(dict(data, declared_type_max_bytes=256.0)),
        ):
            with self.subTest(discovery=bad):
                self.assertEqual(self.check(discovery=bad).returncode, 1)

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
