# Local development setup

> **Pre-release development builds.** A pinned, cleanly building workspace exists (Tauri 2 + Svelte 5/TypeScript/Vite renderer + Rust workspace, including the SQLite adapter and export encoders). An unreleased development build of the SQLite workbench runs from this tree: read-only connect, lazy object tree, a 100-row Browse tab (bound filter/sort, unstable offset), preview-pulled queries with cancel, CSV/NDJSON export through the native save dialog, menus, palette, context menus, offline help, the natively gated write path with OS confirmation dialogs, local drafts and activity history, display/raw/typed cell copy, and an Inspect value modal in this working tree. Packaged builds, the other engines, and qualification targets are planned, not present.

## Bootstrap

Pinned toolchain (verified locally on macOS):

- Rust 1.92.0 (pinned via `rust-toolchain.toml`, channel `1.92.0`, components `rustfmt`, `clippy`).
- Node `>=22.22.0 <23`, npm `>=10.9.0 <11` (pinned via `package.json` `engines` and `package-lock.json`).
- Tauri 2.13.0 for the Rust runtime, JavaScript API and npm CLI, with Svelte 5, Vite and TypeScript.
- The verification scripts require Git, Bash, Make, Python 3.10 or later and ripgrep (`rg`) on `PATH`. Check with `rg --version` before running the documentation checks.

One bootstrap and one verification command (run from the repository root):

```sh
npm ci                 # install the locked renderer and tooling dependencies
make verify            # build + test + typecheck, then run the public boundary gates
```

Equivalent per-layer commands: `npm run build`, `npm run test`, `npm run typecheck`, `npm run lint`, `cargo build --workspace`, `cargo test --workspace`, and `make docs`. No cloud account, hosted service, or network egress at runtime is required.

Run `make boundary-public` for the public checks alone, including synthetic regression tests. The documentation and sensitive-data scans distinguish a finding (exit 1) from an incomplete scan (exit 2). Fix a missing tool or unreadable input and rerun the check. See [local source archives](releases.md#local-source-archives) to verify a committed snapshot separately.

## Git privacy checks

The hooks run Python from the working tree. Use a trusted checkout. Review changes to the hooks, Makefile, privacy checker, scanner and any approved test or asset hashes independently before running them. Never execute a proposed change from an untrusted branch to decide whether that change is safe. If you already have hooks, integrate the checks with them. To install into an empty default hooks directory from the repository root, run

```sh
for hook in commit-msg pre-commit pre-push; do
  cp -n ".githooks/$hook" ".git/hooks/$hook" || exit 1
done
```

Check that all three installed files are executable and match the reviewed versions. Repeat the review after hook updates. The pre-commit hook scans staged files. The pre-push hook checks the outgoing committed files, metadata and destination ref, including commits whose contents were later removed. It checks full ancestry for a new ref. For updates it requires the previous remote tip locally as an ancestor. Fetch missing history before retrying.

The checker accepts a GitHub alias with its matching noreply address or the project identity. It blocks unrecognized binary data, file links, incomplete history, annotated tags and objects over 16 MiB. The approved icons and synthetic scanner inputs are identified by their paths and content hashes. Expect a manual review when those change.

Before each pull request or edit, run `make privacy-pr` on the branch with `BASE` set to the merge base and `PR_TEXT` set to the file containing the exact title and body. Review any images, logs and attachments separately. The contributor guide covers the full procedure.

Run `make test-boundary` for the privacy regressions. They use local Git repositories and a disposable destination to check staged content, earlier commits, PR text and whether a refused push leaves the destination unchanged.

## Running the development build

```sh
npm run tauri dev      # dev window at http://localhost:1420 (Vite dev server, local only)
```

The development build talks only to the native core over the app's permission-gated IPC commands (main window only). Export destinations are chosen in the OS save dialog; elevation and mutation confirmations are native OS dialogs. Local persistence (preferences, the query draft, and the capped executed-statement history) lives in a separate SQLite metadata database under the OS application-data directory; if that store cannot be opened, persistence is skipped (sessions and queries are unaffected) and the very first IPC invoke that races application startup is refused rather than succeeding half-way. To include the offline help package in the dev build, run `make help-embed` first (see below); without it the help menu item stays disabled with the reason "Help package is not installed."

## Linux build dependencies

On x86-64 and ARM64 Linux, [Tauri CLI 2.13](https://tauri.app/release/@tauri-apps/cli/v2.13.0/) can download a GStreamer plugin when starting development or building Debian and RPM packages with an empty tools cache. Prepare the cache before working offline. The desktop app leaves the `asset://` protocol disabled.

The bundle configuration explicitly lists the previous desktop formats so CLI upgrades cannot silently add new ones. Linux packaging still needs testing on each target distribution.

## Documentation toolchain

The offline documentation package builds with a pinned Python toolchain (mkdocs 1.6.1 plus transitive dependencies), version- and sha256-locked in `requirements-docs.txt`:

```sh
./scripts/setup-docs-toolchain.sh   # create .venv-docs/ (gitignored) and install the hashed toolchain
make docs                           # strict build into site/ + offline verification
make docs-verify                    # standalone offline verification of an existing site/
make help-embed                     # docs + embed site/ into public/help/ (gitignored) for in-app help
```

The setup script refuses to continue if the lockfile is missing or any downloaded distribution does not match its pinned hash. Downloads happen at toolchain setup time only; the mkdocs build itself is offline and uploads nothing.

`make help-embed` additionally embeds the verified package into `public/help/` (gitignored) so the development app serves it at `/help/` and `vite build` bundles it into the application for the installed help window (`F1`, Help menu → "Open local help"). It is deliberately not part of `make verify`: development builds without the embedded package stay valid, and the help command stays disabled with the reason "Help package is not installed."

The development stack is:

- Rust workspace with a repository-pinned stable toolchain, Rustfmt, and Clippy.
- Node.js, npm, and lockfile versions pinned by repository configuration.
- Svelte 5, TypeScript, Vite, and Tauri 2.
- Temporary SQLite files for application tests. Separate synthetic PostgreSQL, MySQL and MariaDB fixtures require a local Docker daemon and preloaded images. Their unit tests use mocks.
- Synthetic, license-cleared fixture data only.

