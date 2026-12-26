#!/usr/bin/env python3
"""Compare the SQLite operation tables with the manifest exercised by native tests."""

import argparse
import json
from pathlib import Path
import re
import sys


ROOT = Path(__file__).resolve().parents[1]
ENGINE_HEADER = "| Capability | PostgreSQL | MySQL | SQLite | MongoDB |\n|---|---:|---:|---:|---:|"
CONTROLS = "## SQLite operation controls"
LINK = "[SQLite controls](#sqlite-operation-controls)"


def unique_fields(pairs):
    if len(dict(pairs)) != len(pairs):
        raise ValueError("duplicate operation manifest field")
    return dict(pairs)


def check(manifest, docs):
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
    headings = [line.strip().casefold() for line in docs.splitlines()]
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

    # A second row elsewhere must not reintroduce a combined or conflicting claim.
    labels = [line.strip().strip("|").split("|")[0].strip() for line in docs.splitlines() if "|" in line]
    claims = [label for label in labels if re.search(r"cancel|timeout|deadline|operation controls", label, re.I)]
    if claims != ["Operation controls", "Manual cancellation", "Busy timeout", "Automatic statement deadline"]:
        raise ValueError("unexpected or repeated SQLite operation claim")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--docs", type=Path, default=ROOT / "docs/reference/capability-matrix.md")
    parser.add_argument("--manifest", type=Path, default=ROOT / "src-tauri/tests/data/sqlite-operation-controls.json")
    args = parser.parse_args()
    try:
        check(args.manifest.read_text(encoding="utf-8"), args.docs.read_text(encoding="utf-8"))
    except OSError:
        sys.exit("check-sqlite-capabilities.py: cannot read the manifest or capability matrix")
    except ValueError as exc:
        sys.exit(f"check-sqlite-capabilities.py: {exc}")
    print("check-sqlite-capabilities.py: ok - SQLite version, manual cancellation, lock wait and statement deadline")


if __name__ == "__main__":
    main()
