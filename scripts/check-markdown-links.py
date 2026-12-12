#!/usr/bin/env python3
"""Check local Markdown links without requiring a documentation toolchain."""

from __future__ import annotations

import argparse
import os
import re
import sys
from pathlib import Path
from urllib.parse import unquote


LINK = re.compile(r"\[[^\]]*\]\(([^)]+)\)")
SKIP_PREFIXES = ("http://", "https://", "mailto:", "#")

# Out-of-scope directories: vendored dependencies and build output. Their README
# links resolve against their own upstream repositories, not this one, so they
# are documented as out of scope ("node_modules/.kilo out of scope", SPRINT-004
# session). Mirrors the scanner's EXCLUDED_DIRS so both gates agree on scope.
SKIP_DIRS = {
    "node_modules",
    ".kilo",
    ".venv-docs",
    "target",
    "dist",
    "dist-ssr",
    "coverage",
    ".git",
    "site",
    "docs-offline",
}


def iter_markdown(root: Path, include_internal: bool):
    def fail(error: OSError) -> None:
        raise error

    for folder, dirs, files in os.walk(root, onerror=fail):
        base = Path(folder)
        dirs[:] = [name for name in dirs if name not in SKIP_DIRS]
        if base == root:
            # The compact wiki has its own linter and stores verbatim sources.
            private = {"wiki"} if include_internal else {"wiki", "internal-wiki"}
            dirs[:] = [name for name in dirs if name not in private]
        for name in files:
            if name.endswith(".md"):
                yield base / name


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--include-internal", action="store_true")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent
    failures: list[str] = []

    for source in iter_markdown(root, args.include_internal):
        if source.is_symlink():
            failures.append(f"{source.relative_to(root)}: expected a regular Markdown file")
            continue
        text = source.read_text(encoding="utf-8")
        for match in LINK.finditer(text):
            raw = match.group(1).strip()
            if raw.startswith("<") and raw.endswith(">"):
                raw = raw[1:-1]
            if not raw.strip():
                continue
            raw = raw.split(maxsplit=1)[0]
            if raw.startswith(SKIP_PREFIXES):
                continue
            path_text = unquote(raw.split("#", 1)[0])
            if not path_text:
                continue
            target = (source.parent / path_text).resolve()
            try:
                relative_target = target.relative_to(root)
            except ValueError:
                failures.append(f"{source.relative_to(root)}: link escapes repository: {raw}")
                continue
            private_target = relative_target.parts and relative_target.parts[0] in {"wiki", "internal-wiki"}
            if private_target and source.relative_to(root).parts[0] != "internal-wiki":
                failures.append(f"{source.relative_to(root)}: public link reaches a private wiki: {raw}")
            elif not target.exists():
                failures.append(f"{source.relative_to(root)}: missing target: {raw}")

    if failures:
        print("Markdown link check failed:", file=sys.stderr)
        for failure in failures:
            print(f"- {failure}", file=sys.stderr)
        return 1

    scope = "public and internal" if args.include_internal else "public"
    print(f"Markdown links ({scope}): ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
