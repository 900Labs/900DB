#!/usr/bin/env bash
# Embed the built offline documentation package into the renderer's public
# assets (SPRINT-020 / M1 packet 13, first slice).
#
# Copies the strict-built, offline-verified mkdocs site (site/, produced by
# `make docs`) to public/help/ so the Vite dev server serves it at /help/ and
# `vite build` bundles it into dist/help/ — the assets the in-app help window
# (help_open) loads. Both directories are generated and gitignored.
#
# Fail-closed: when the built site is absent (or has no index.html), exit
# non-zero with an actionable message. No network access or uploads.
#
# Usage:
#   scripts/embed-help.sh [--src DIR] [--dest DIR]
#     --src   built docs site directory   (default: site)
#     --dest  embed destination directory (default: public/help)
#
# Exit: 0 embedded; 1 missing/invalid source or bad arguments (fail closed).

set -euo pipefail

SRC="site"
DEST="public/help"

usage() {
  echo "usage: $0 [--src DIR] [--dest DIR]" >&2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --src)
      if [[ $# -lt 2 ]]; then
        echo "embed-help.sh: FAIL - --src requires a value" >&2
        usage
        exit 1
      fi
      SRC="$2"
      shift 2
      ;;
    --dest)
      if [[ $# -lt 2 ]]; then
        echo "embed-help.sh: FAIL - --dest requires a value" >&2
        usage
        exit 1
      fi
      DEST="$2"
      shift 2
      ;;
    *)
      echo "embed-help.sh: FAIL - unknown argument: $1" >&2
      usage
      exit 1
      ;;
  esac
done

if [[ -z "$DEST" || "$DEST" == "/" ]]; then
  echo "embed-help.sh: FAIL - refusing unsafe --dest: '$DEST'" >&2
  exit 1
fi

if [[ ! -d "$SRC" ]]; then
  echo "embed-help.sh: FAIL - built docs site not found: $SRC" >&2
  echo "  build it first: make docs" >&2
  exit 1
fi

if [[ ! -f "$SRC/index.html" ]]; then
  echo "embed-help.sh: FAIL - built docs site has no index.html: $SRC" >&2
  echo "  rebuild it: make docs" >&2
  exit 1
fi

# Idempotent: replace any previous embed wholesale (rm -rf dest, then cp -R).
mkdir -p "$(dirname "$DEST")"
rm -rf "$DEST"
cp -R "$SRC" "$DEST"

echo "embed-help.sh: ok - embedded $SRC -> $DEST"
