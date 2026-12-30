# Documentation standard

Documentation is a versioned release component.

## Rules

- Lead with the user outcome, then prerequisites, steps, expected result, failure/recovery, and safety notes.
- Distinguish planned, experimental, supported, best effort, and unsupported behavior.
- Name the database engine/version when behavior differs.
- Never require a video, account, external service, or online page to complete a core workflow.
- Use synthetic examples and redacted endpoints.
- Explain the cost of counts, exports, DDL, weak TLS, and elevated privileges before the user acts.
- Keep SQL/JSON copyable and state the target dialect.
- Provide alt text and avoid image-only instruction.
- Use logical direction and locale-safe examples; code remains LTR.

## Release form

The static asset checker inspects inline styles on elements, CSS imports in style blocks and stylesheets, and video posters. It rejects a document-wide base URL because that would change how relative assets resolve. Use paths relative to the page or stylesheet and check the built site with `make docs-verify`. Run the [offline browser test](test-strategy.md#layers) to check page scripts and search.

The documentation builds from tracked Markdown (`docs/` + `mkdocs.yml`) into a static offline site with a pinned, hash-locked toolchain (`requirements-docs.txt`, installed by `scripts/setup-docs-toolchain.sh` into the gitignored `.venv-docs/`). The build runs in strict mode (`make docs`), so any broken link or warning fails the build. The offline site ships with a bundled client-side search index and makes zero external runtime requests: no remote scripts, fonts, trackers, or CDN assets (syntax highlighting is disabled for this reason), and content links to external pages are navigation-only.

## Verification

Local gates check the built package, not just the source: `make docs` strict-builds `site/` and then `scripts/verify-offline-docs.py` fails closed on any remote or unresolvable asset reference; `make docs-verify` re-runs that check standalone. `scripts/check-documented-commands.py` asserts the "Menus and commands" page covers every command id in the native registry and references no unknown id. Markdown style, internal relative links, and forbidden private markers/paths are covered by the repository boundary gates (`make verify`). A new user must complete installation, first connection, browse, query, export, and troubleshooting from the candidate docs without team assistance.

Build 2 of the experimental Apple Silicon app includes offline help and local search. Choose **Help → Open local help** or press `F1`. For source builds, run `make help-embed` before building the app. A build without the package disables the command and explains why.

English is canonical initially. A translation becomes released only with a named reviewer, source revision, core-flow completeness, and RTL QA where applicable. PR-based translation must not require a hosted translation account.

