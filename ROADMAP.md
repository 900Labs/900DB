# Roadmap

900DB is an **unreleased development build**. You can [try SQLite from source](README.md#try-the-preview) with a disposable copy of a database. There is no installer to download yet.

## Next target for v0.1.0-alpha.1

The first experimental prerelease targets **SQLite on Apple Silicon Macs**. The plan is to offer a source archive with SHA-256 checksums. An optional disk image would be **unsigned and unnotarized**. If macOS blocks it, leave security settings in place and use the [source instructions](docs/development/local-setup.md).

### What we need to verify

1. **Prepare the preview.** Build from the reviewed source archive, include offline help and check the exact files for private data. Record the version, checksums, test environment, known issues and untested configurations in the [prerelease notes](docs/development/releases.md#experimental-prereleases).
2. **Exercise SQLite.** Use a disposable [sample inventory](docs/getting-started/first-connection.md). Open it read-only, inspect tables, browse rows, run and cancel queries, then check CSV and NDJSON exports. Test draft recovery after quitting and reopening.
3. **Test installation and first use.** Track clean-account installation, removal, reinstallation and network activity separately from local build tests. Observe where new users get stuck. Check keyboard navigation, VoiceOver and zoom.
4. **Measure on available machines.** Report [performance results](docs/development/performance-budget.md) with their limits. Older hardware testing and platform signing remain [stable release requirements](docs/development/releases.md#candidate-gates).

The alpha has no scheduled release date. Windows, Linux and other database engines remain outside this first release.

## SQLite development today

The app starts each session read-only. You can inspect values, browse a table in pages and run one SQL statement at a time. Writes require explicit elevation and confirmation. **Export query SQL** runs the current read query again. It does not export a Browse page or grid selection.

The SQLite milestone remains open. Installer testing and measurements on physical qualification machines are still required. See the [capability matrix](docs/reference/capability-matrix.md) for current limits.

## Full MVP 0.1

- SQLite vertical slice: inspect, browse, query, cancel, export.
- PostgreSQL and MySQL parity for the shared capability contract.
- MongoDB-native document browsing and typed find/aggregation workflow.
- Read-only-by-default sessions and deliberate DDL execution.
- OS credential-store integration and verified TLS defaults.
- Streaming CSV and typed JSON/NDJSON export.
- Keyboard-first, WCAG-oriented desktop workflows and local offline help.
- Signed cross-platform packages, checksums, SBOM, provenance, and recovery guidance.

## Post-MVP

- Safe single-record editing with stable identity and conflict detection.
- Visual simple schema operations with exact native DDL preview.
- CSV/JSON import with mapping, preview, batching, and error reports.
- Explain plans, completion, formatting, snippets, and saved local workspaces.
- SSH tunneling and additional authentication modes after dedicated threat modeling.
- More translations reviewed by native-language contributors.

## Later exploration

- Schema diagrams, compare, and generated migration plans.
- Engine-native backup and restore assistance with verified recovery semantics.
- Additional engines and a reviewed, sandboxed extension system.
- Optional self-hosted collaboration that never becomes required for desktop use.
- Local-model assistance with explicit resource and data-flow disclosure.

## Not planned for MVP

- Accounts, cloud sync, live collaboration, dashboards, scheduled reports, plugins, auto-update, AI query generation, universal visual schema design, database backup/restore, or broad server administration.
