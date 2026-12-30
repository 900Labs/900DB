# Local development setup

> **Experimental SQLite preview.** These steps build the desktop app from source. For the optional unsigned and unnotarized Mac disk image, see [Install and verify](../getting-started/install-and-verify.md).

## Run from source

You need Git, Rust via rustup, Node.js 22.22.0 or later in the 22.x series and npm 10.9.0 or later in the 10.x series. The repository pins Rust 1.92.0, Rustfmt and Clippy. Use Python 3.10 or later with SQLite support for the sample.

Install the [Tauri 2 desktop prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS first. These include Xcode Command Line Tools on macOS, Microsoft C++ Build Tools and WebView2 on Windows, or your distribution's development libraries including WebKitGTK on Linux. On Linux, also read the [offline preparation notes](#linux-build-dependencies).

If you already have the source, open a terminal in the folder containing `package.json` and skip the clone step.

```sh
git clone https://github.com/900Labs/900DB.git
cd 900DB
```

Install the locked dependencies, create a disposable database and start the desktop app. On Windows, use `py -3` if that is how you run Python.

```sh
npm ci
python3 scripts/create-sample.py
npm run tauri dev
```

The sample command prints a path under `exports/` relative to the project folder. Keep it handy for the file picker. Skip that command if you have a disposable SQLite copy.

The first build downloads dependencies and compiles Rust. Leave the terminal running. Wait for the **900DB** window with **Open SQLite Database**, then follow [First connection](../getting-started/first-connection.md). The localhost URL in the terminal serves assets to the desktop window. A browser tab cannot open a native session.

For optional in-app help, run `make help-embed` before starting the app. The first help build downloads the [pinned Python toolchain](#documentation-toolchain). Press `F1` or choose **Help → Open local help**. Without this step, help stays disabled.

When finished, disconnect and close the app. If the server is still running, press Ctrl+C in the terminal. See [startup troubleshooting](../reference/troubleshooting.md#starting-the-desktop-preview) if the window did not appear.

## Verify the checkout

Contributors also need Bash, Make, Python 3.10 or later with SQLite support and ripgrep (`rg`) on `PATH`. From the project root after `npm ci`, run

```sh
rg --version
make verify
```

This builds the renderer and Rust workspace, runs the test suites, checks TypeScript and validates the public source tree. Run `npm run lint` and `make docs` separately. The desktop runtime needs no account or hosted service.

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

## Local data and permissions

Only the main window can invoke the native database commands. File selection, export destinations and write confirmations use operating-system dialogs. The app keeps preferences, the query draft and up to 100 Activity entries in a separate SQLite store in the application data directory. Removing the sample does not clear these records. If persistence is unavailable, you can still open a database and run queries. A request made before startup finishes may be refused. See [troubleshooting](../reference/troubleshooting.md).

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

