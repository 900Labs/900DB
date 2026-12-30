# 900DB

> **Experimental SQLite preview for Apple Silicon Macs.** Check the [v0.1.0-alpha.1 release page](https://github.com/900Labs/900DB/releases/tag/v0.1.0-alpha.1) for downloads and known limits. The optional disk image is **unsigned and unnotarized**. Use only disposable copies of databases.

900DB is a local-first visual database workbench from [900 Labs](https://www.900labs.com), part of [900 Open](https://www.900labs.com/impact/). SQLite is the only working engine in this preview. The app works offline, requires no account or hosted service, and has no telemetry.

## What works today

- Open a SQLite file using the native file picker (`Mod+O`). Each session starts read-only.
- Inspect tables, views, and columns. Browse up to 100 rows at a time with an equality filter and column sorting.
- Run one SQL statement at a time (`Mod+Enter`). Read previews stop at 1,000 rows or an estimated 8 MiB and can be cancelled. Writes require explicit session elevation, statement review, and native confirmation.
- Copy or inspect result values. **Export query SQL** (`Mod+Shift+E`) reruns the current read-only SQL in the Query editor and streams CSV or NDJSON to a file chosen in the native save dialog. Choose a new filename to avoid replacing an existing file.
- Restore local query drafts without running them and review recent activity. Open the command palette with `Mod+K`, cycle regions with `F6`, or press `F1` for offline help. The preview app includes help. For a source build, run `make help-embed` first.

The [capability matrix](docs/reference/capability-matrix.md) records development-build behavior and planned capabilities. The [roadmap](ROADMAP.md) covers future work, including PostgreSQL, MySQL, and MongoDB.

## Try the preview

[Check the file and its SHA-256 checksum](docs/getting-started/install-and-verify.md) before opening it. If macOS displays a security warning, stop and leave protections enabled. Platform and hardware qualification is pending.

[Run the desktop app from source](docs/development/local-setup.md#run-from-source), then [open a sample database](docs/getting-started/first-connection.md) to browse 150 items, run a query and export three rows to CSV. You can try the whole walkthrough without using your own data.

See the [documentation index](docs/README.md), [compatibility policy](COMPATIBILITY.md), and [privacy model](PRIVACY.md).

## Architecture

The app uses Tauri 2, a Svelte and TypeScript renderer, and a Rust core with a native SQLite adapter. The core owns filesystem access and database paths and delivers results in bounded batches. See the [architecture overview](docs/development/architecture.md), [desktop stack decision](docs/development/adr/0001-desktop-stack.md), and [project goals](docs/product/why-900db.md).

## Contributing and support

See [CONTRIBUTING.md](CONTRIBUTING.md) for contributions and [SUPPORT.md](SUPPORT.md) for bug reports and feature requests. To report a security issue privately, follow [SECURITY.md](SECURITY.md). The [governance policy](GOVERNANCE.md) describes how the project is maintained.

## License

The code and documentation are licensed under the [Apache License 2.0](LICENSE) unless otherwise noted. See [NOTICE](NOTICE) for attribution and [TRADEMARKS.md](TRADEMARKS.md) for use of the 900DB and 900 Labs marks.
