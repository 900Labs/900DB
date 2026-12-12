#!/usr/bin/env python3
"""Offline verification gate for the built documentation site (SPRINT-019 / M0-14).

Checks the asset-loading positions below in the built documentation package.
Each checked reference must resolve to a file inside the site directory or be
inline (`data:` URI / fragment). Remote references fail verification.

Checked asset vectors:
  * HTML  : <script src>, <link rel=stylesheet|icon|shortcut icon|preload|
            apple-touch-icon|mask-icon|manifest href>, <img src|srcset>,
            <source src|srcset>, <video src|poster>, <audio|track|embed src>,
            <iframe src>, <object data>, inline style attributes, and <style>
            elements. Reject <base href> because it changes URL resolution.
  * CSS   : literal url(...) references and quoted @import targets in inline
            styles, <style> elements, and built .css files.

Explicitly ALLOWED: content hyperlinks (<a href="https://...">). External
links are navigation the user may choose to follow; they are never fetched to
render the page. This mirrors the documentation contract (external links
supplement, never load at runtime). JS file *contents* are not scanned because
the generated search index legitimately embeds page prose that quotes URLs.

Also required (fail closed when missing): a local client-side search index.
The pinned mkdocs 1.6.1 toolchain emits `search/search_index.json` consumed by
the worker-based `search/main.js` (older toolchains emitted
`search/search_index.js`); either layout is accepted and everything the search
needs must already be inside the site.

Usage:
  python3 scripts/verify-offline-docs.py [SITE_DIR]     (default: site)

  SITE_DIR may be a directory outside the repository (used by the throwaway
  negative-proof copies); violation paths are then reported relative to
  SITE_DIR, otherwise relative to the repository root.

Exit:  0 offline-clean site, 1 any violation / unusable input (fail closed).
This gate is a safety aid, not an authorization boundary (see AGENTS.md).
"""

from __future__ import annotations

import argparse
import re
import sys
from collections.abc import Iterator
from html.parser import HTMLParser
from pathlib import Path
from typing import Optional

# <link rel> tokens that make the browser fetch the referenced resource
# (including resource hints: prefetch/prerender/modulepreload/preconnect/
# dns-prefetch would all trigger an external request at load time).
ASSET_LINK_RELS = frozenset(
    {
        "stylesheet",
        "icon",
        "shortcut icon",
        "apple-touch-icon",
        "apple-touch-icon-precomposed",
        "mask-icon",
        "preload",
        "modulepreload",
        "prefetch",
        "prerender",
        "preconnect",
        "dns-prefetch",
        "manifest",
    }
)

# Elements whose src/data attribute is fetched as a subresource.
ASSET_ATTR_TAGS = frozenset(
    {"script", "img", "source", "video", "audio", "track", "embed", "iframe", "object"}
)

# Any scheme other than data: (http:, https:, ftp:, protocol-relative //, ...)
REMOTE_RE = re.compile(r"^(?:[a-z][a-z0-9+.\-]*:|//)", re.IGNORECASE)

# Match CSS references while skipping comments and ordinary string literals.
# The url(...) alternative also handles imports written in that form.
CSS_COMMENT = r"/\*(?:[^*]|\*(?!/))*(?:\*/|\Z)"
CSS_STRING = r"""(?:"(?:\\.|[^"\\\r\n\f])*"|'(?:\\.|[^'\\\r\n\f])*')"""
# A hex escape consumes up to six digits and one optional CSS whitespace.
CSS_HEX_ESCAPE = r"(?:[0-9a-f]{6}|[0-9a-f]{1,5}(?![0-9a-f]))[ \t\r\n\f]?"
CSS_ESCAPE = rf"\\(?:{CSS_HEX_ESCAPE}|[^0-9a-f\r\n\f])"
CSS_BARE_URL = rf"""(?:{CSS_ESCAPE}|[^ \t\r\n\f'"()\\])+"""
CSS_REFERENCE_RE = re.compile(
    rf"{CSS_COMMENT}|"
    rf"(?<![\w-])url\(\s*(?P<url>{CSS_STRING}|{CSS_BARE_URL})\s*\)|"
    rf"@import(?:\s|{CSS_COMMENT})*(?P<import_target>{CSS_STRING})|"
    rf"{CSS_STRING}",
    re.IGNORECASE | re.DOTALL,
)

# Comma-separated `url [descriptor]` pairs (srcset).
SRCSET_ITEM_RE = re.compile(r"^\S+$")

COMMAND_ID_HINT = "verify-offline-docs.py"


def css_references(css: str) -> Iterator[tuple[str, int]]:
    """Yield each URL and its character offset in the CSS."""
    for match in CSS_REFERENCE_RE.finditer(css):
        target = match["url"] or match["import_target"]
        if target is None:
            continue
        if target[0] in "'\"":
            target = target[1:-1]
        if target := target.strip():
            yield target, match.start()


class AssetCollector(HTMLParser):
    """Collect asset references and their source line numbers from one page."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.assets: list[tuple[str, int]] = []  # (raw url, line)
        self.base_href_lines: list[int] = []
        self._in_style = False

    # -- helpers ---------------------------------------------------------
    @staticmethod
    def _rel_tokens(attrs: list[tuple[str, Optional[str]]]) -> list[str]:
        for key, value in attrs:
            if key == "rel":
                return (value or "").lower().split()
        return []

    def _add(self, url: str) -> None:
        url = (url or "").strip()
        if url:
            self.assets.append((url, self.getpos()[0]))

    def _add_srcset(self, value: Optional[str]) -> None:
        for part in (value or "").split(","):
            url = part.strip().split(" ")[0]
            self._add(url)

    # -- parser callbacks --------------------------------------------------
    def handle_starttag(self, tag: str, attrs: list[tuple[str, Optional[str]]]) -> None:
        attr_map = {k: v for k, v in attrs}
        if style_attr := attr_map.get("style"):
            for url, _ in css_references(style_attr):
                self._add(url)

        if tag == "base" and "href" in attr_map:
            self.base_href_lines.append(self.getpos()[0])

        if tag == "link":
            rel_tokens = self._rel_tokens(attrs)
            joined = " ".join(rel_tokens)
            is_asset = any(r in ASSET_LINK_RELS for r in rel_tokens) or (
                joined in ASSET_LINK_RELS
            )
            if is_asset:
                self._add(attr_map.get("href", ""))
            return

        if tag in ASSET_ATTR_TAGS:
            if tag == "object":
                self._add(attr_map.get("data", ""))
            else:
                self._add(attr_map.get("src", ""))
            if tag == "video":
                self._add(attr_map.get("poster", ""))
            if tag in ("img", "source"):
                self._add_srcset(attr_map.get("srcset"))
                self._add_srcset(attr_map.get("imagesrcset"))
            return

        if tag == "style":
            self._in_style = True

    def handle_endtag(self, tag: str) -> None:
        if tag == "style":
            self._in_style = False

    def handle_data(self, data: str) -> None:
        if self._in_style:
            first_line = self.getpos()[0]
            for url, offset in css_references(data):
                self.assets.append((url, first_line + data.count("\n", 0, offset)))


def strip_query_fragment(url: str) -> str:
    """Drop `?query` and `#fragment` for on-disk resolution."""
    for sep in ("#", "?"):
        url = url.split(sep, 1)[0]
    return url


def classify(
    raw: str,
    base_dir: Path,
    site_root: Path,
) -> Optional[str]:
    """Return a violation message for one asset reference, or None if clean."""
    url = raw.strip().strip("'\"")
    if not url:
        return "empty asset reference"
    if url.startswith("#"):
        return None  # in-page fragment
    if url.startswith("data:"):
        return None  # inline data URI
    if REMOTE_RE.match(url):
        return f"remote asset reference: {url}"
    # Browser URL resolution can differ from filesystem handling of escapes.
    if "\\" in url:
        return f"asset reference has an unsupported escape: {url}"
    # Local path: resolve against the referencing file (or site root for
    # absolute paths) and require the file to exist inside the site.
    path_part = strip_query_fragment(url)
    if not path_part:
        return None  # only a fragment/query on the page itself
    if path_part.startswith("/"):
        resolved = (site_root / path_part.lstrip("/")).resolve()
    else:
        resolved = (base_dir / path_part).resolve()
    try:
        resolved.relative_to(site_root)
    except ValueError:
        return f"asset resolves outside the site directory: {url}"
    if not resolved.is_file():
        return f"asset not found inside the site: {url}"
    return None


def scan_html(path: Path, site_root: Path) -> tuple[list[str], int]:
    collector = AssetCollector()
    try:
        collector.feed(path.read_text(encoding="utf-8", errors="replace"))
        collector.close()
    except Exception as exc:  # unreadable/unparseable page: fail closed
        return [f":1 failed to parse HTML: {exc}"], 0
    problems = [
        f":{line} base href is unsupported in offline documentation"
        for line in collector.base_href_lines
    ]
    base_dir = path.parent
    for url, line in collector.assets:
        message = classify(url, base_dir, site_root)
        if message:
            problems.append(f":{line} {message}")
    return problems, len(collector.assets)


def scan_css(path: Path, site_root: Path) -> tuple[list[str], int]:
    problems: list[str] = []
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except Exception as exc:
        return [f":1 failed to read CSS: {exc}"], 0
    count = 0
    for url, offset in css_references(text):
        count += 1
        if message := classify(url, path.parent, site_root):
            line = text.count("\n", 0, offset) + 1
            problems.append(f":{line} {message}")
    return problems, count


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        prog=COMMAND_ID_HINT,
        description="Verify a built mkdocs site makes zero external runtime requests.",
    )
    parser.add_argument(
        "site_dir",
        nargs="?",
        default="site",
        help="built site directory (default: site)",
    )
    args = parser.parse_args()

    script_root = Path(__file__).resolve().parent.parent
    site_root = Path(args.site_dir).resolve()

    def report_path(target: Path) -> str:
        """Project-relative when inside the repo; site-relative otherwise."""
        try:
            return target.relative_to(script_root).as_posix()
        except ValueError:
            return site_root.name + "/" + target.relative_to(site_root).as_posix()

    if not site_root.is_dir():
        print(f"{COMMAND_ID_HINT}: FAIL - site directory not found: {args.site_dir}")
        print("  build it first (make docs)", file=sys.stderr)
        return 1

    html_files = sorted(site_root.rglob("*.html"))
    css_files = sorted(site_root.rglob("*.css"))
    if not html_files:
        print(f"{COMMAND_ID_HINT}: FAIL - no HTML pages under {args.site_dir} (fail closed)")
        return 1

    violations: list[str] = []
    assets_checked = 0
    for path in html_files:
        problems, count = scan_html(path, site_root)
        assets_checked += count
        for problem in problems:
            violations.append(f"{report_path(path)}{problem}")
    for path in css_files:
        problems, count = scan_css(path, site_root)
        assets_checked += count
        for problem in problems:
            violations.append(f"{report_path(path)}{problem}")

    # Local client-side search must be present (either emitted layout).
    index_candidates = [
        site_root / "search" / "search_index.json",
        site_root / "search" / "search_index.js",
    ]
    index_found = [p for p in index_candidates if p.is_file() and p.stat().st_size > 0]
    if not index_found:
        violations.append(
            f"{report_path(site_root)}/search/ - local search index missing "
            "(expected search/search_index.json or search/search_index.js, non-empty)"
        )

    if violations:
        print(f"{COMMAND_ID_HINT}: FAIL - offline verification found {len(violations)} violation(s):")
        for v in violations:
            print(f"  {v}")
        print("  the offline package must reference no remote asset; fix the source", file=sys.stderr)
        print("  docs/theme config and rebuild (make docs)", file=sys.stderr)
        return 1

    print(
        f"{COMMAND_ID_HINT}: ok - "
        f"{len(html_files)} HTML pages, {len(css_files)} CSS files, "
        f"{assets_checked} asset references scanned; "
        f"local search index present; zero remote or unresolvable asset references"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
