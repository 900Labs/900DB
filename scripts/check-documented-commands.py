#!/usr/bin/env python3
"""Command-documentation coverage gate (SPRINT-019 / M0-14).

Asserts that every command id shipped in the authoritative native command
registry is documented on the public "Menus and commands" page, and that the
page references no command id that does not exist in the registry.

The registry is parsed DIRECTLY from `crates/core/src/commands.rs` (M0-12);
this script never reads or maintains a copied id list. Parsing is fail-closed:
the `MVP_COMMANDS` static slice must be found exactly once, every `id:` line
inside it must match the strict `namespace.name` shape, and ids must be unique
and non-empty. Any ambiguity (restructured registry, duplicated id, malformed
id line, missing region markers) aborts with exit 1 instead of silently
checking less.

The docs side recognizes a command id when it appears as a backtick-quoted
token (`file.open_sqlite`). Backticks are the page's convention for literal
ids and keep prose dotted abbreviations out of scope.

Usage:
  python3 scripts/check-documented-commands.py
  python3 scripts/check-documented-commands.py \
      --registry PATH --docs PATH      # throwaway-copy negative proofs

Exit:  0 every shipped command documented, page references no unknown id,
       1 any coverage gap, unknown reference, or parse ambiguity (fail closed).
This gate is a safety aid, not an authorization boundary (see AGENTS.md).
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

REGISTRY_START_RE = re.compile(r"^const MVP_COMMANDS(?::.*)?\s*=\s*&?\[")
REGISTRY_END_RE = re.compile(r"^\];\s*$")
ID_LINE_RE = re.compile(r'^\s*id:\s*"([^"]+)"\s*,?\s*$')
STRICT_ID_RE = re.compile(r"^[a-z][a-z0-9_]*\.[a-z][a-z0-9_]*$")
ANY_ID_FIELD_RE = re.compile(r"^\s*id\s*:")
# Backtick-quoted dotted tokens on the documentation page.
DOCS_ID_RE = re.compile(r"`([a-z][a-z0-9_]*\.[a-z][a-z0-9_]*)`")

COMMAND_ID_HINT = "check-documented-commands.py"


def parse_registry(source: str) -> list[str]:
    """Extract command ids from the MVP_COMMANDS static slice; fail closed."""
    lines = source.splitlines()
    start_idx = [i for i, l in enumerate(lines) if REGISTRY_START_RE.match(l)]
    if len(start_idx) != 1:
        raise ValueError(
            f"expected exactly one `const MVP_COMMANDS ... = [` marker, found {len(start_idx)}; "
            "registry layout changed - update this parser deliberately"
        )
    ids: list[str] = []
    for line in lines[start_idx[0] + 1 :]:
        if REGISTRY_END_RE.match(line):
            break
        if not ANY_ID_FIELD_RE.match(line):
            continue
        match = ID_LINE_RE.match(line)
        if not match:
            raise ValueError(
                f"unparseable id field (not a plain string literal): {line.strip()!r}"
            )
        command_id = match.group(1)
        if not STRICT_ID_RE.match(command_id):
            raise ValueError(f"command id is not namespace.name shaped: {command_id!r}")
        ids.append(command_id)
    else:
        raise ValueError("MVP_COMMANDS region start found but no closing `];` line")
    if not ids:
        raise ValueError("no command ids parsed from the registry (fail closed)")
    duplicates = {i for i in ids if ids.count(i) > 1}
    if duplicates:
        raise ValueError(f"duplicate command ids in registry: {sorted(duplicates)}")
    return ids


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        prog=COMMAND_ID_HINT,
        description="Assert every registry command id is documented, and no unknown id is referenced.",
    )
    parser.add_argument(
        "--registry",
        default="crates/core/src/commands.rs",
        help="path to the authoritative Rust command registry",
    )
    parser.add_argument(
        "--docs",
        default="docs/user-guide/menus-and-commands.md",
        help="path to the documented-commands page",
    )
    args = parser.parse_args()

    registry_path = Path(args.registry)
    docs_path = Path(args.docs)
    if not registry_path.is_file():
        print(f"{COMMAND_ID_HINT}: FAIL - registry not found: {args.registry}")
        return 1
    if not docs_path.is_file():
        print(f"{COMMAND_ID_HINT}: FAIL - docs page not found: {args.docs}")
        return 1

    try:
        registry_ids = parse_registry(registry_path.read_text(encoding="utf-8"))
    except ValueError as exc:
        print(f"{COMMAND_ID_HINT}: FAIL - registry parse ambiguity: {exc}")
        return 1

    docs_text = docs_path.read_text(encoding="utf-8")
    referenced_ids = set(DOCS_ID_RE.findall(docs_text))
    registry_set = set(registry_ids)

    undocumented = sorted(registry_set - referenced_ids)
    unknown = sorted(referenced_ids - registry_set)

    problems: list[str] = []
    for i in undocumented:
        problems.append(f"registry command not documented on the page: {i}")
    for i in unknown:
        problems.append(f"page references unknown command id (not in registry): {i}")

    if problems:
        print(f"{COMMAND_ID_HINT}: FAIL - {len(problems)} problem(s):")
        for p in problems:
            print(f"  {p}")
        return 1

    print(
        f"{COMMAND_ID_HINT}: ok - {len(registry_ids)} registry command ids parsed from "
        f"{args.registry}; all documented on {args.docs}; no unknown ids referenced"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
