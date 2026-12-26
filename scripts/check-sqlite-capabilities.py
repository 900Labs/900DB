#!/usr/bin/env python3
"""Compare SQLite capability tables with manifests exercised by regression tests."""

import argparse
import json
from pathlib import Path
import re
import sys


ROOT = Path(__file__).resolve().parents[1]
ENGINE_HEADER = "| Capability | PostgreSQL | MySQL | SQLite | MongoDB |\n|---|---:|---:|---:|---:|"
WORKSPACE = "## SQLite workspace"
WORKSPACE_HEADER = "| Shell feature | Status in this tree |\n|---|---|"
WORKSPACE_NOTE = (
    "Activity and the draft are shared across SQLite files in one local workspace. "
    "Saving is best effort. A failed save can leave the previous draft in place. "
    "Main window Close and macOS Quit wait for pending edits and offer to keep editing "
    "if saving fails. A force quit can still lose edits."
)
DISCOVERY = "## SQLite schema discovery"
DISCOVERY_CELLS = {
    "Lazy object discovery": "Dev builds ([Navigator limits](#sqlite-schema-discovery))",
    "Structure/native definition inspection":
        "Dev builds ([Column metadata](#sqlite-schema-discovery)), native definitions planned",
}
EXPORT = "## SQLite export"
EXPORT_CELLS = {
    "CSV and typed NDJSON export": "Dev builds ([Export scope and formats](#sqlite-export))",
    "Browse page / selection / filter export": "[Planned only](#sqlite-export)",
}
CONTROLS = "## SQLite operation controls"
LINK = "[SQLite controls](#sqlite-operation-controls)"
LIMITS = "## SQLite result limits"
RESULT_CELLS = {
    "Table/document browse": "Dev builds ([Browse limits](#sqlite-result-limits), bound filter/sort, unstable offset)",
    "Native SQL workbench": "Dev builds ([Query limits](#sqlite-result-limits))",
}
RESULTS = (
    ("browse_page", "Browse page", "KiB", 1024),
    ("query_batch", "Query batch", "KiB", 1024),
    ("query_preview", "Query preview", "MiB", 1024 * 1024),
)


def unique_fields(pairs):
    if len(dict(pairs)) != len(pairs):
        raise ValueError("duplicate SQLite manifest field")
    return dict(pairs)


def result_table(manifest, version):
    data = json.loads(manifest, object_pairs_hook=unique_fields)
    fields = {f"{key}_{suffix}" for key, *_ in RESULTS for suffix in ("rows", "estimated_bytes")}
    if not isinstance(data, dict) or set(data) != fields | {"sqlite_version"}:
        raise ValueError("unexpected or missing SQLite result limit fields")
    if data["sqlite_version"] != version:
        raise ValueError("SQLite versions differ between manifests")
    if any(type(data[field]) is not int or data[field] <= 0 for field in fields):
        raise ValueError("SQLite row and estimated byte limits must be positive integers")

    table = ["| Result | Maximum rows | Estimated size |", "|---|---:|---:|"]
    for key, label, unit, scale in RESULTS:
        rows = data[f"{key}_rows"]
        size, remainder = divmod(data[f"{key}_estimated_bytes"], scale)
        if remainder:
            raise ValueError(f"{label} estimated size cannot be expressed in whole {unit}")
        table.append(f"| {label} | {rows:,} | {size} {unit} |")
    return "\n".join(table)


def verified_manifest(manifest, expected, scope):
    # Require the combinations exercised by the fixtures, including exact JSON
    # types because False == 0 and True == 1 in Python.
    data = json.loads(manifest, object_pairs_hook=unique_fields)
    if data != expected or any(type(data[key]) is not type(value) for key, value in expected.items()):
        raise ValueError(f"SQLite {scope} manifest differs from the verified capabilities")
    return data


def discovery_table(manifest, version):
    data = verified_manifest(manifest, {
        "sqlite_version": version,
        "schema": "main",
        "object_limit": 10000,
        "column_limit": 1024,
        "name_max_bytes": 256,
        "declared_type_max_bytes": 256,
        "reserved_prefix": "sqlite_",
        "columns_on_demand": True,
    }, "discovery")

    return (
        "| Navigator metadata | SQLite development build |\n"
        "|---|---|\n"
        f"| Objects | First {data['object_limit']:,} tables and views in {data['schema']}, ordered by name |\n"
        f"| Reserved names | Exclude the literal prefix `{data['reserved_prefix']}` regardless of ASCII case |\n"
        f"| Columns | First {data['column_limit']:,} per object, loaded on demand |\n"
        f"| Object and column names | Nonempty, up to {data['name_max_bytes']} UTF-8 bytes |\n"
        f"| Declared types | Up to {data['declared_type_max_bytes']} UTF-8 bytes, longer types hidden |\n"
        "| Incomplete metadata | Warn even when all names are omitted |"
    )


def export_table(manifest, version):
    data = verified_manifest(manifest, {
        "sqlite_version": version,
        "source": "query_editor",
        "preview_limited": False,
        "browse_page": False,
        "selection": False,
        "browse_filter": False,
        "csv_header": False,
        "csv_formula_protection": True,
        "ndjson_rows": "tagged_arrays",
        "invalid_utf8_text": "opaque",
        "max_text_bytes": 64 * 1024,
        "max_blob_bytes": 64 * 1024,
    }, "export")

    return (
        "| Export property | SQLite development build |\n"
        "|---|---|\n"
        "| Source | Current Query editor SQL, even beyond the preview limits |\n"
        "| Browse page, selection or Browse filter | Unavailable |\n"
        "| CSV | No header, formula protection enabled |\n"
        "| NDJSON | One array of tagged values per row, in column order |\n"
        "| Invalid UTF-8 TEXT | Opaque display marker in both formats |\n"
        f"| TEXT or BLOB | Up to {data['max_text_bytes'] // 1024} KiB per value, larger values stop the export |"
    )


def check_workspace(manifest, version, blocks, headings, labels):
    data = verified_manifest(manifest, {
        "sqlite_version": version,
        "history_entries": 100,
        "history_order": "newest_first",
        "clear_preserves_draft": True,
        "draft_slots": 1,
        "draft_max_bytes": 64 * 1024,
        "restore_executes": False,
    }, "workspace")
    expected = [
        f"| Local activity history + clear | Dev builds keep up to {data['history_entries']} saved entries, "
        "newest first. Clearing Activity keeps the draft. |",
        "| Settings dialog | Dev builds show the saved Activity count, clear action and local storage details. |",
        "| Draft restore on startup | Dev builds restore one saved draft of up to "
        f"{data['draft_max_bytes'] // 1024} KiB as text. It never runs automatically. |",
    ]
    tables = [block for block in blocks if block.startswith(WORKSPACE_HEADER + "\n")]
    if WORKSPACE not in blocks or headings.count(WORKSPACE.casefold()) != 1 or len(tables) != 1:
        raise ValueError("expected one SQLite workspace section and shell feature table")
    table = tables[0]
    start = blocks.index(table)
    if start != blocks.index(WORKSPACE) + 2 or blocks[start + 1:start + 2] != [WORKSPACE_NOTE]:
        raise ValueError("SQLite workspace table or persistence qualification is missing")
    rows = table.splitlines()[2:]
    for row in expected:
        label = row.split("|")[1].strip().casefold()
        if row not in rows or labels.count(label) != 1:
            raise ValueError(f"missing, repeated or unsupported SQLite workspace claim for {label}")
    for row in rows:
        if row.count("|") != 3 or (row not in expected and re.search(r"\b(?:activity|history|drafts?)\b", row, re.I)):
            raise ValueError("ambiguous SQLite workspace row or additional persistence claim")


def check(manifest, limits, export, discovery, workspace, docs):
    data = json.loads(manifest, object_pairs_hook=unique_fields)
    fields = {"sqlite_version", "manual_cancel", "busy_timeout_ms", "statement_timeout_ms"}
    if not isinstance(data, dict) or set(data) != fields:
        raise ValueError("expected exactly the four SQLite operation manifest fields")
    version = data["sqlite_version"]
    busy = data["busy_timeout_ms"]
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("invalid bundled SQLite version")
    if type(busy) is not int or busy <= 0:
        raise ValueError("busy_timeout_ms must be a positive integer")
    if data["manual_cancel"] != "best_effort" or data["statement_timeout_ms"] is not None:
        raise ValueError("only best-effort cancellation and no automatic deadline are verified")

    # Require the fixed Markdown layout so a moved column or extra claim fails closed.
    blocks = re.split(r"\n[ \t]*\n", docs.strip())
    matrices = [block for block in blocks if block.startswith(ENGINE_HEADER + "\n")]
    headings = [" ".join(line.casefold().split()).rstrip("#").rstrip() for line in docs.splitlines()]
    if len(matrices) != 1 or CONTROLS not in blocks or headings.count(CONTROLS.casefold()) != 1:
        raise ValueError("expected one engine matrix and one SQLite operation controls section")
    rows = [line.removeprefix("|").removesuffix("|").split("|") for line in matrices[0].splitlines()[2:]]
    if any(len(row) != 5 for row in rows):
        raise ValueError("ambiguous SQLite column in the engine matrix")
    cells = {row[0].strip(): row[3].strip() for row in rows}
    if cells.get("Operation controls") != LINK:
        raise ValueError("the SQLite operation cell must link to the checked controls")

    if any(re.search(r"cancel|timeout|deadline", row[3], re.I) for row in rows):
        raise ValueError("put SQLite operation claims in the dedicated controls table")

    if any(cells.get(label) != cell for label, cell in DISCOVERY_CELLS.items()):
        raise ValueError("the SQLite discovery cells must link to the checked Navigator metadata")
    for row in rows:
        if row[0].strip() not in DISCOVERY_CELLS and re.search(
            r"\b(?:discovery|navigator|metadata|native definitions?|declared types?|reserved names?|"
            r"(?:object|column|schema) limits?|reserved prefix|all schemas)\b"
            r"|\d\s*(?:objects?|columns?|tables?|views?)\b", f"{row[0]} {row[3]}", re.I,
        ):
            raise ValueError("put SQLite discovery claims in the dedicated Navigator table")
    if DISCOVERY not in blocks or headings.count(DISCOVERY.casefold()) != 1:
        raise ValueError("expected one SQLite schema discovery section")
    start = blocks.index(DISCOVERY) + 1
    navigator = discovery_table(discovery, version)
    expected = [
        navigator,
        "The object and column limits apply before the name length checks. "
        "Skipped names leave gaps. Hiding a type keeps the column visible.",
    ]
    end = start + len(expected)
    if blocks[start:end] != expected or (end < len(blocks) and not blocks[end].startswith("## ")):
        raise ValueError("SQLite discovery scope, limits or visibility differ from the verified claims")

    start = blocks.index(CONTROLS) + 1
    expected = [
        f"SQLite development builds use bundled SQLite {version}.",
        "| Control | SQLite development build |\n"
        "|---|---|\n"
        "| Manual cancellation | Best effort |\n"
        f"| Busy timeout | {busy} ms for lock waits |\n"
        "| Automatic statement deadline | None |",
    ]
    if blocks[start:start + 2] != expected or docs.count("SQLite development builds use bundled SQLite ") != 1:
        raise ValueError("SQLite version, cancellation, lock wait or statement deadline differs from the manifest")

    if any(cells.get(label) != cell for label, cell in RESULT_CELLS.items()):
        raise ValueError("the SQLite Browse and Query cells must link to the checked result limits")
    if any(re.search(r"\d\s*(?:rows?|bytes?|[kmgt]i?b)\b", row[3], re.I) for row in rows):
        raise ValueError("put SQLite row and byte limits in the dedicated result table")
    if LIMITS not in blocks or headings.count(LIMITS.casefold()) != 1:
        raise ValueError("expected one SQLite result limits section")
    start = blocks.index(LIMITS) + 1
    expected = [
        result_table(limits, version),
        "These limits use the estimated size of the rows and their framing. Serialized JSON can be larger.",
    ]
    if blocks[start:start + 2] != expected:
        raise ValueError("SQLite result limits must match the manifest and describe estimated sizes")

    if any(cells.get(label) != cell for label, cell in EXPORT_CELLS.items()):
        raise ValueError("the SQLite export cells must link to the checked scope and formats")
    for row in rows:
        if row[0].strip() not in EXPORT_CELLS and re.search(r"\b(?:export\w*|csv|ndjson)\b", f"{row[0]} {row[3]}", re.I):
            raise ValueError("put SQLite export claims in the dedicated export table")
    if EXPORT not in blocks or headings.count(EXPORT.casefold()) != 1:
        raise ValueError("expected one SQLite export section")
    start = blocks.index(EXPORT) + 1
    table = export_table(export, version)
    expected = [
        table,
        "SQLite returns storage classes. The exporter does not infer decimal or timestamp types.",
    ]
    if blocks[start:start + 2] != expected:
        raise ValueError("SQLite export scope, formats or value mapping differ from the verified claims")

    # A second row elsewhere must not reintroduce a combined or conflicting claim.
    labels = [line.strip().strip("|").split("|")[0].strip() for line in docs.splitlines() if "|" in line]
    claims = [label for label in labels if re.search(r"cancel|timeout|deadline|operation controls", label, re.I)]
    if claims != ["Operation controls", "Manual cancellation", "Busy timeout", "Automatic statement deadline"]:
        raise ValueError("unexpected or repeated SQLite operation claim")
    folded = [" ".join(label.casefold().split()) for label in labels]
    check_workspace(workspace, version, blocks, headings, folded)
    for scope, links, checked in (("discovery", DISCOVERY_CELLS, navigator), ("export", EXPORT_CELLS, table)):
        properties = [line.split("|")[1].strip() for line in checked.splitlines()[2:]]
        for label in [*links, *properties]:
            if folded.count(label.casefold()) != 1:
                raise ValueError(f"missing or repeated SQLite {scope} claim for {label}")
    required = list(RESULT_CELLS) + [title for _, title, _, _ in RESULTS]
    for label in required:
        if folded.count(label.casefold()) != 1:
            raise ValueError(f"missing or repeated SQLite result claim for {label}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--docs", type=Path, default=ROOT / "docs/reference/capability-matrix.md")
    parser.add_argument("--manifest", type=Path, default=ROOT / "src-tauri/tests/data/sqlite-operation-controls.json")
    parser.add_argument("--limits", type=Path, default=ROOT / "src-tauri/tests/data/sqlite-result-limits.json")
    parser.add_argument("--export", type=Path, default=ROOT / "src-tauri/tests/data/sqlite-export.json")
    parser.add_argument("--discovery", type=Path, default=ROOT / "src-tauri/tests/data/sqlite-discovery.json")
    parser.add_argument("--workspace", type=Path, default=ROOT / "src-tauri/tests/data/sqlite-workspace.json")
    args = parser.parse_args()
    try:
        check(
            args.manifest.read_text(encoding="utf-8"),
            args.limits.read_text(encoding="utf-8"),
            args.export.read_text(encoding="utf-8"),
            args.discovery.read_text(encoding="utf-8"),
            args.workspace.read_text(encoding="utf-8"),
            args.docs.read_text(encoding="utf-8"),
        )
    except OSError:
        sys.exit("check-sqlite-capabilities.py: cannot read a manifest or capability matrix")
    except ValueError as exc:
        sys.exit(f"check-sqlite-capabilities.py: {exc}")
    print("check-sqlite-capabilities.py: ok - SQLite version, discovery, controls, results, export and workspace")


if __name__ == "__main__":
    main()
