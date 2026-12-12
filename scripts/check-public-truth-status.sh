#!/usr/bin/env bash
# Public-docs truth-status gate (SPRINT-005 / M0-03).
#
# Enforces the public-boundary "Public truth categories" (STD-PUBLIC-001) and
# R-009 ("Docs drift / planned behavior shown as shipped") for the M0 phase, in
# which NO 900DB capability is shipped/supported yet — everything is planned or
# pre-release. It scans the public documentation set for three honesty defects
# and exits non-zero on any real one; exit 0 on the clean tree.
#
# The three checks:
#   A. INTERNAL-MARKER LEAK — a private-wiki classification marker appearing in
#      a public doc (e.g. "classification: internal", "INTERNAL ONLY",
#      "confidential", "do not distribute"). The internal wiki carries these in
#      its YAML front matter; they must never reach public docs.
#   B. SUPPORT OVERCLAIM — a present-tense assertion that a 900DB capability IS
#      supported, with no conditional/pre-release qualifier on the same line.
#      At M0 no capability has fixture evidence, so a bare "900DB supports X" or
#      "X is supported" (present tense, unqualified) is an overclaim.
#   C. MISSING PRE-RELEASE LABEL — when a capability claim is made, the scanned
#      set must carry at least one pre-release sentinel somewhere (the project
#      is "specification and planning" / "not yet implemented" / "planned" /
#      "pre-release" / "unreleased"). The real tree is saturated with these.
#
# HEURISTIC (documented, calibrated so the real public tree passes):
#   * A claim is one of two present-tense shapes:
#       (1) "900DB ... supports|supporting <capability>"
#       (2) "<subject> is|are [now|fully|officially|currently|already] supported"
#     These are the shapes a real overclaim takes. "support" as a noun ("support
#     bundle", "community support", "zoom support", "security support"), category
#     LABELS ("**Supported:** <definition>", table cell "Supported/tested"), and
#     future/conditional verbs ("will support", "planned MVP support", "can be
#     supported") are deliberately NOT claim shapes.
#   * A claim line is excused (dropped) when it contains any SAFE qualifier:
#     not / cannot / whether / only after / until / where / when / before /
#     after / once / if / planned / proposed / intended / will / not yet. These
#     are the conditional framings the honest pre-release docs already use
#     ("supported only after smoke tests", "whether rollback is supported",
#     "not called supported until ... passes").
#   * The marker set intentionally omits bare "proprietary"/"private" (those
#     appear in legitimate public text like "proprietary developer service") and
#     targets only unambiguous internal-classification markers.
#
# This gate is a safety aid, not an authorization boundary (see AGENTS.md).
#
# Usage:
#   scripts/check-public-truth-status.sh            # scan the public doc set
#   scripts/check-public-truth-status.sh <path>...  # scan the given file(s)/dir(s)
#       (the second form is used by the overclaim fixture under scripts/fixtures/)
# Exit: 0 honest/clean, 1 overclaim/leak/missing-label, 2 incomplete scan.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"
cd "$repo_root"

if ! command -v rg >/dev/null 2>&1; then
  echo "truth-status: ripgrep (rg) is required" >&2
  exit 2
fi

if [[ $# -gt 0 ]]; then
  targets=("$@")
else
  if [[ ! -d docs ]]; then
    echo "truth-status: public documentation directory is missing: docs" >&2
    exit 2
  fi
  documents=(README.md ROADMAP.md CHANGELOG.md COMPATIBILITY.md SUPPORT.md CONTRIBUTING.md SECURITY.md
             GOVERNANCE.md PRIVACY.md CODE_OF_CONDUCT.md MAINTAINERS.md TRADEMARKS.md)
  # The release source archive omits checkout-specific agent instructions.
  if [[ -e AGENTS.md || -L AGENTS.md ]]; then
    documents+=(AGENTS.md)
  fi
  for document in "${documents[@]}"; do
    if [[ ! -f "$document" ]]; then
      printf 'truth-status: expected a public document: %s\n' "$document" >&2
      exit 2
    fi
  done
  targets=(docs "${documents[@]}")
fi

scan_args=()
for t in "${targets[@]}"; do
  if [[ ! -f "$t" && ! -d "$t" ]]; then
    printf 'truth-status: expected a public document or directory: %s\n' "$t" >&2
    exit 2
  fi
  # Ripgrep treats the literal path '-' as stdin even after '--'.
  if [[ "$t" == '-' ]]; then
    t='./-'
  fi
  scan_args+=("$t")
done

# An otherwise clean scan must have inspected document content. Avoid -q,
# which lets a match suppress a read failure elsewhere in the input.
scan_options=(--hidden --no-ignore --glob '!.git' --color never --no-heading)
if rg --no-config "${scan_options[@]}" -- '[^[:space:]]' "${scan_args[@]}" >/dev/null; then
  :
else
  status=$?
  if [[ $status -eq 1 ]]; then
    echo "truth-status: no public document content to scan" >&2
  else
    printf 'truth-status: document scan failed (rg exit %s)\n' "$status" >&2
  fi
  exit 2
fi

# Preserve stdout for matches and distinguish normal misses from scanner errors.
search() {
  local check="$1" status
  shift
  if rg --no-config "$@"; then
    return 0
  else
    status=$?
    if [[ $status -eq 1 ]]; then
      return 0
    fi
    printf 'truth-status: %s scan failed (rg exit %s)\n' "$check" "$status" >&2
    return 2
  fi
}

# --- patterns ---------------------------------------------------------------
# Present-tense support overclaim about a 900DB capability (claim shapes).
CLAIM_RE='900db[^\n.]{0,80}[[:space:]](supports|supporting)[[:space:]]|\b(is|are)[[:space:]]+(now[[:space:]]+|fully[[:space:]]+|officially[[:space:]]+|currently[[:space:]]+|already[[:space:]]+)?supported\b'

# Conditional / pre-release qualifiers that excuse a claim on the same line.
SAFE_RE='not[[:space:]]|cannot|can'\''t|whether|only[[:space:]]+after|until|where|when[[:space:]]|before|after|once[[:space:]]|if[[:space:]]|planned|proposed|intended|will[[:space:]]|not[[:space:]]+yet|future|post-mvp|post[[:space:]]+mvp'

# Internal-classification markers that must never appear in public docs.
MARKER_RE='classification:[[:space:]]*internal|internal[[:space:]]+only|confidential|do[[:space:]]+not[[:space:]]+distribute|not[[:space:]]+for[[:space:]]+distribution|need-to-know|restricted[[:space:]]+distribution'

# Pre-release sentinels (any one satisfies the labelling requirement).
SENTINEL_RE='specification[[:space:]]+and[[:space:]]+planning|not[[:space:]]+(been[[:space:]]+)?released|not[[:space:]]+yet[[:space:]]+implemented|pre-release|prerelease|unreleased|planned[[:space:]]+(mvp[[:space:]]+)?support|planned[[:space:]]+and[[:space:]]+release-gated|proposed|development[[:space:]]+build'

# Stale "nothing exists" underclaims — a development build exists; these
# phrases deny it. Legitimate "not yet implemented" for a named future
# feature is fine; only the whole-product denials are flagged.
UNDERCLAIM_RE='no application functionality exists yet|is not yet implemented or released|900DB is not yet implemented[^.]|Once implementation starts'

fail=0
report=""

# --- Check A: internal-classification marker leak ---------------------------
marker_hits="$(search marker "${scan_options[@]}" -n -i -o -- "$MARKER_RE" "${scan_args[@]}")"
if [[ -n "$marker_hits" ]]; then
  report+="internal-classification marker leaked in public docs:"$'\n'
  report+="$(printf '%s\n' "$marker_hits" | sed 's/^/  /')"$'\n'
  fail=1
fi

# --- Check B: support overclaim (raw claims minus safe-qualified lines) -----
raw_claims="$(search claim "${scan_options[@]}" -i --no-line-number -- "$CLAIM_RE" "${scan_args[@]}")"
if [[ -n "$raw_claims" ]]; then
  # Drop HTML comment lines (<!-- ... -->): they are author notes, never
  # rendered public content, so they cannot be a user-visible overclaim.
  non_comment="$(search comment-filter -v -- '<!--' - <<< "$raw_claims")"
  # Drop lines that carry a conditional/pre-release qualifier on the same line.
  overclaims="$(search qualifier-filter -v -i -- "$SAFE_RE" - <<< "$non_comment")"
  if [[ -n "$overclaims" ]]; then
    report+="supported-capability overclaim (present-tense claim lacks pre-release/conditional qualifier; at M0 no capability is supported):"$'\n'
    report+="$(printf '%s\n' "$overclaims" | sed 's/^/  /')"$'\n'
    fail=1
  fi
fi

# --- Check C: pre-release labelling where a capability claim is made ---------
if [[ -n "$raw_claims" ]]; then
  if rg --no-config "${scan_options[@]}" -i -- "$SENTINEL_RE" "${scan_args[@]}" >/dev/null; then
    :
  else
    status=$?
    if [[ $status -ne 1 ]]; then
      printf 'truth-status: sentinel scan failed (rg exit %s)\n' "$status" >&2
      exit 2
    fi
    report+="capability claim present but no pre-release sentinel anywhere in the scanned docs (add a 'planned'/'pre-release'/'not yet implemented' label)"$'\n'
    fail=1
  fi
fi

# --- Check D: stale whole-product underclaim --------------------------------
underclaim_hits="$(search underclaim "${scan_options[@]}" -i --no-line-number -- "$UNDERCLAIM_RE" "${scan_args[@]}")"
if [[ -n "$underclaim_hits" ]]; then
  report+="stale underclaim (denies the existing development build):"$'\n'
  report+="$(printf '%s\n' "$underclaim_hits" | sed 's/^/  /')"$'\n'
  fail=1
fi

if [[ "$fail" -ne 0 ]]; then
  printf '%s' "$report" >&2
  echo "truth-status: FAIL (public docs not honestly pre-release-framed)" >&2
  exit 1
fi

echo "truth-status: ok (public docs honestly pre-release-framed; no overclaim or marker leak)"
