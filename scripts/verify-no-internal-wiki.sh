#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

if ! command -v rg >/dev/null 2>&1; then
  echo "error: ripgrep (rg) is required for the wiki boundary" >&2
  exit 2
fi
if [[ ! -f .gitignore ]]; then
  echo "error: expected a .gitignore file for the wiki boundary" >&2
  exit 2
fi

check_git=false
if [[ -e .git || -L .git ]]; then
  if [[ "$(git rev-parse --is-inside-work-tree)" != true ]]; then
    echo "error: cannot verify wiki tracking in this Git checkout" >&2
    exit 2
  fi
  check_git=true
fi

for private_dir in wiki internal-wiki; do
  if rg --no-config -xF -- "/$private_dir/" .gitignore >/dev/null; then
    :
  else
    status=$?
    if [[ $status -eq 1 ]]; then
      echo "error: .gitignore must exclude /$private_dir/" >&2
      exit 1
    fi
    printf 'error: .gitignore scan failed (rg exit %s)\n' "$status" >&2
    exit 2
  fi
  if [[ "$check_git" == true ]]; then
    if ! tracked="$(git ls-files -- "$private_dir")"; then
      printf 'error: cannot verify tracking for %s\n' "$private_dir" >&2
      exit 2
    fi
    if [[ -n "$tracked" ]]; then
      echo "error: $private_dir must be ignored and untracked" >&2
      exit 1
    fi
    status=0
    git check-ignore -q -- "$private_dir/.boundary-check" || status=$?
    case "$status" in
      0) ;;
      1) echo "error: $private_dir must be ignored and untracked" >&2; exit 1 ;;
      *) printf 'error: cannot verify Git ignore rules for %s\n' "$private_dir" >&2; exit 2 ;;
    esac
  fi
done

if [[ ! -d docs ]]; then
  echo "error: public documentation directory is missing: docs" >&2
  exit 2
fi

documents=(README.md ROADMAP.md CHANGELOG.md COMPATIBILITY.md SUPPORT.md CONTRIBUTING.md SECURITY.md
           GOVERNANCE.md PRIVACY.md CODE_OF_CONDUCT.md MAINTAINERS.md TRADEMARKS.md)
if [[ -e AGENTS.md || -L AGENTS.md ]]; then
  documents+=(AGENTS.md)
fi
for document in "${documents[@]}"; do
  if [[ ! -f "$document" ]]; then
    printf 'error: expected a public document: %s\n' "$document" >&2
    exit 2
  fi
done

python3 - docs "${documents[@]}" <<'PY'
import os
from pathlib import Path
import sys

private_dirs = [Path(name).resolve() for name in ("wiki", "internal-wiki")]


def reject_private_link(link):
    if link.is_symlink():
        target = link.resolve()
        if any(root == target or root in target.parents for root in private_dirs):
            raise SystemExit(f"error: public documentation symlink reaches a private wiki: {link}")


def fail_walk(error):
    raise SystemExit(f"error: cannot inspect public documentation symlinks: {error}")


for path in sys.argv[1:]:
    reject_private_link(Path(path))
for directory, dirs, files in os.walk("docs", onerror=fail_walk):
    for name in dirs + files:
        reject_private_link(Path(directory, name))
PY

scan_options=(--no-config --hidden --no-ignore --glob '!.git')
# Check all files even after the first match, so read errors surface.
status=0
rg "${scan_options[@]}" -- '[^[:space:]]' docs "${documents[@]}" >/dev/null || status=$?
case "$status" in
  0) ;;
  1) echo "error: no public document content to scan" >&2; exit 2 ;;
  *) printf 'error: public documentation scan failed (rg exit %s)\n' "$status" >&2; exit 2 ;;
esac

status=0
rg "${scan_options[@]}" -i -- 'classification:[[:space:]]*internal|INTERNAL ONLY' docs "${documents[@]}" >/dev/null || status=$?
case "$status" in
  0) echo "error: internal classification marker found in public documentation" >&2; exit 1 ;;
  1) ;;
  *) printf 'error: internal marker scan failed (rg exit %s)\n' "$status" >&2; exit 2 ;;
esac

echo "internal wiki boundary: ok"
