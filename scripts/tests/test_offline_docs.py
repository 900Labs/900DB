import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


CHECKER = Path(__file__).resolve().parents[1] / "verify-offline-docs.py"


class OfflineDocsTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.site = Path(scratch.name) / "site"
        self.write("search/search_index.json", "{}")
        self.write("assets/theme.css", "body { color: black; }")
        self.write("assets/icon.svg", "<svg/>")

    def write(self, name, content):
        file = self.site / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(content, encoding="utf-8")

    def run_checker(self):
        return subprocess.run(
            [sys.executable, str(CHECKER), str(self.site)],
            capture_output=True,
            text=True,
            check=False,
        )

    def assert_violation(self, result, location, message, target):
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        diagnostic = f"  site/{location} {message}: {target}"
        self.assertEqual(result.stdout.splitlines().count(diagnostic), 1, result.stdout)

    def test_style_attributes_are_checked_on_asset_elements(self):
        for element in (
            '<img src="/assets/icon.svg" style="background-image: url({})">',
            '<link rel="stylesheet" href="/assets/theme.css" style="background-image: url({})">',
            '<source src="/assets/icon.svg" style="background-image: url({})" />',
        ):
            for url, message in (
                ("https://example.invalid/icon.svg", "remote asset reference"),
                ("missing.svg", "asset not found inside the site"),
            ):
                with self.subTest(element=element, url=url):
                    self.write("pages/index.html", f"<!doctype html>\n{element.format(url)}")
                    self.assert_violation(
                        self.run_checker(), "pages/index.html:2", message, url
                    )

    def test_style_block_checks_quoted_and_url_imports(self):
        self.write(
            "pages/index.html",
            '<style\n media="screen">\n'
            '@import /* theme */ "https://example.invalid/theme.css" screen;\n'
            '@import url("/missing.css");\n'
            'body { background-image: url("//example.invalid/icon.svg"); }\n'
            '</style>\n',
        )
        result = self.run_checker()
        self.assert_violation(
            result, "pages/index.html:3", "remote asset reference", "https://example.invalid/theme.css"
        )
        self.assert_violation(
            result, "pages/index.html:4", "asset not found inside the site", "/missing.css"
        )
        self.assert_violation(
            result, "pages/index.html:5", "remote asset reference", "//example.invalid/icon.svg"
        )

    def test_standalone_css_reports_each_import_once(self):
        self.write("pages/index.html", '<link rel="stylesheet" href="/assets/theme.css">')
        self.write(
            "assets/theme.css",
            '@import"missing.css";\n'
            '@import url("https://example.invalid/theme.css");\n'
            '@import "../../outside.css";\n',
        )
        result = self.run_checker()
        self.assert_violation(
            result, "assets/theme.css:1", "asset not found inside the site", "missing.css"
        )
        self.assert_violation(
            result, "assets/theme.css:2", "remote asset reference", "https://example.invalid/theme.css"
        )
        self.assert_violation(
            result, "assets/theme.css:3", "asset resolves outside the site directory", "../../outside.css"
        )

    def test_css_url_escapes_are_checked(self):
        self.write("pages/index.html", '<link rel="stylesheet" href="/assets/theme.css">')
        self.write(
            "assets/theme.css",
            r"@import url(https://offline.invalid/sheet\(test\).css);" "\n"
            r"@import url(sheet\28 test\29 .css);" "\n",
        )
        result = self.run_checker()
        self.assert_violation(
            result,
            "assets/theme.css:1",
            "remote asset reference",
            r"https://offline.invalid/sheet\(test\).css",
        )
        self.assert_violation(
            result,
            "assets/theme.css:2",
            "asset reference has an unsupported escape",
            r"sheet\28 test\29 .css",
        )

    def test_base_href_is_rejected(self):
        self.write(
            "pages/index.html",
            '<head><base href="/assets/"></head>\n'
            '<img src="/assets/icon.svg">\n',
        )
        result = self.run_checker()
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(
            "site/pages/index.html:1 base href is unsupported in offline documentation",
            result.stdout,
        )

    def test_video_poster_is_checked(self):
        for poster, message in (
            ("https://offline.invalid/poster.svg", "remote asset reference"),
            ("missing.svg", "asset not found inside the site"),
        ):
            with self.subTest(poster=poster):
                self.write("pages/index.html", f'<video poster="{poster}"></video>')
                self.assert_violation(
                    self.run_checker(), "pages/index.html:1", message, poster
                )

    def test_styles_accept_resolved_local_references(self):
        self.write(
            "pages/index.html",
            '<link rel="stylesheet" href="/assets/theme.css" style="background-image: url(/assets/icon.svg)">\n'
            '<img src="/assets/icon.svg" style="background-image: url(../assets/icon.svg?rev=1#mark)">\n'
            '<style>@import "../assets/base.css";</style>\n'
            '<video poster="/assets/icon.svg"></video>\n'
            '<a href="https://example.invalid/help">More help</a>\n',
        )
        self.write(
            "assets/theme.css",
            "@import url('/assets/base.css');\n"
            "body { background-image: url(/assets/icon.svg); }\n",
        )
        self.write(
            "assets/base.css",
            '/* url(https://example.invalid/illustration.svg) */\n'
            'p::before { content: "url(https://example.invalid/example.svg)"; }\n',
        )
        result = self.run_checker()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("zero remote or unresolvable asset references", result.stdout)
