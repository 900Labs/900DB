#!/usr/bin/env bash
# Bootstrap the pinned offline documentation toolchain (SPRINT-019 / M0-14).
#
# Creates the gitignored .venv-docs/ virtualenv at the repository root and
# installs the exact toolchain pinned in requirements-docs.txt using
# pip --require-hashes: every distribution must match a published sha256
# digest or the install aborts (fail closed).
#
# Network use: this script downloads pinned Python packages from PyPI at
# toolchain-setup time only. It never uploads repository content, and the
# mkdocs build itself (make docs) performs no network access.
#
# Usage: scripts/setup-docs-toolchain.sh   (from the repository root or anywhere)
# Exit:  0 toolchain ready in .venv-docs/, 1 any setup failure.
#
# This gate is a safety aid, not an authorization boundary (see AGENTS.md).

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"
venv_dir="$repo_root/.venv-docs"
lockfile="$repo_root/requirements-docs.txt"

if [[ ! -f "$lockfile" ]]; then
  echo "docs-toolchain: FAIL - pinned lockfile not found: requirements-docs.txt" >&2
  echo "  refusing to install an unpinned toolchain (fail closed)" >&2
  exit 1
fi
if ! command -v python3 >/dev/null 2>&1; then
  echo "docs-toolchain: FAIL - python3 not found on PATH" >&2
  exit 1
fi

if [[ ! -x "$venv_dir/bin/python" ]]; then
  echo "docs-toolchain: creating virtualenv (.venv-docs/, gitignored)"
  python3 -m venv "$venv_dir"
fi

# --require-hashes makes any digest mismatch fatal; --no-input and a disabled
# version check keep the run non-interactive and free of extra requests.
echo "docs-toolchain: installing pinned hashed toolchain from requirements-docs.txt"
"$venv_dir/bin/python" -m pip install \
  --disable-pip-version-check \
  --no-input \
  --require-hashes \
  -r "$lockfile"

# Fail closed if the pinned entrypoint is not usable afterwards.
"$venv_dir/bin/mkdocs" --version >/dev/null

# Project-relative path in the report (not absolute) for the boundary gate.
echo "docs-toolchain: ok ($("${venv_dir}/bin/mkdocs" --version 2>/dev/null | head -n1 | cut -d' ' -f1-3), venv: .venv-docs/)"
