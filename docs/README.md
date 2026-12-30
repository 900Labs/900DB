# Documentation for 900DB

See the [v0.1.0-alpha.1 release page](https://github.com/900Labs/900DB/releases/tag/v0.1.0-alpha.1) for experimental SQLite downloads and known limitations on Apple Silicon Macs. These guides also describe development builds and planned features. Treat a feature as planned unless the guide documents its implementation.

## Start here

[Verify the preview](getting-started/install-and-verify.md) or [run SQLite from source](development/local-setup.md#run-from-source) and [try the sample database](getting-started/first-connection.md). The walkthrough covers Browse, Query and CSV export.

- [Why 900DB](product/why-900db.md)
- [System requirements and support tiers](getting-started/system-requirements.md)
- [Install and verify](getting-started/install-and-verify.md)
- [Create a first connection](getting-started/first-connection.md)
- [Offline use](getting-started/offline-use.md)

## User guide

- [Connections](user-guide/connections.md)
- [Menus and commands](user-guide/menus-and-commands.md)
- [Browse data and documents](user-guide/browse-data.md)
- [Query workbench](user-guide/query-workbench.md)
- [Schema safety](user-guide/schema-safety.md)
- [Exports](user-guide/exports.md)
- [Activity and history](user-guide/activity-history.md)
- [Settings](user-guide/settings.md)
- [Keyboard and accessibility](user-guide/keyboard-accessibility.md)

## Database guides

- [PostgreSQL](databases/postgresql.md)
- [MySQL](databases/mysql.md)
- [SQLite](databases/sqlite.md)
- [MongoDB](databases/mongodb.md)
- [Version and driver matrix](databases/version-matrix.md)

## Reference

- [Capability matrix](reference/capability-matrix.md)
- [Network egress ledger](reference/network-egress.md)
- [Data handling](reference/data-handling.md)
- [Configuration](reference/configuration.md)
- [Troubleshooting](reference/troubleshooting.md)
- [Release artifacts](reference/release-artifacts.md)

## Contributors and maintainers

- [Local setup](development/local-setup.md)
- [Architecture](development/architecture.md)
- [Adapter contract](development/adapter-contract.md)
- [Test strategy](development/test-strategy.md)
- [Performance budget](development/performance-budget.md)
- [Accessibility](development/accessibility.md)
- [Security architecture](development/security.md)
- [Documentation standard](development/documentation.md)
- [Release process](development/releases.md)
- [Architecture decisions](development/adr/README.md)

Top-level policies ship next to this documentation tree in the repository root: `CONTRIBUTING.md`, `GOVERNANCE.md`, `PRIVACY.md`, `SECURITY.md`, and `SUPPORT.md`. They are outside the offline documentation package; read them in the repository.

## Documentation contract

- Public claims must be supported by a release-tested capability and version matrix.
- A feature under development is labeled planned or experimental.
- Examples use synthetic data and redacted endpoints.
- Core help is versioned and shipped for offline use.
- External links supplement rather than replace essential instructions.
- User-facing behavior and documentation change together.
