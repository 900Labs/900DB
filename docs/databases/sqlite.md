# SQLite

> **Development build.** The Rust core bundles SQLite 3.55.0 for both local database files and workspace storage. Updating the operating system's SQLite library does not change this version.

The development tests open a file created with SQLite 3.35.5, check Browse and Query results, then update and reopen a disposable copy. This covers one legacy file format example. Packaged builds and operating systems still need qualification.

## What this build does

- **Open SQLite Database** uses the operating-system file dialog. The path stays native. Cancelling the dialog creates no session. The app does not create a missing file.
- Every session starts read-only. The status-bar toggle can elevate after an operating-system confirm, or return the session to safe mode. If the file is not writable, elevation fails and the session stays read-only.
- The navigator lists tables and views on connect and loads columns when you expand a branch. It hides the reserved `sqlite_` prefix but includes names such as `sqliteSales`.
- Browse loads up to 100 rows or an estimated 512 KiB per page with a bound equality filter, column sort, and unstable offset paging. No `COUNT(*)`.
- Query runs one statement. Reads pull up to 100 rows or an estimated 512 KiB per batch. The [preview limits](../reference/capability-matrix.md#sqlite-result-limits) are 1,000 rows or an estimated 8 MiB. Writes go through classification and two confirms.
- Export reruns the current Query editor SQL as CSV or NDJSON beyond the preview limits. [SQLite export details](../reference/capability-matrix.md#sqlite-export) cover unsupported scopes, value mapping and per-cell limits. [Export safeguards](../user-guide/exports.md) protect open databases and workspace storage.
- Saved drafts reopen without running. [Activity](../user-guide/activity-history.md) keeps up to 100 entries locally.

`:memory:` sessions and extension loading are not offered in this build.

## Open modes

- Native file picker. No implicit creation when you meant to open an existing file.
- Read-only open using SQLite's read-only flags when selected.
- No extension loading in MVP.

## Discovery

This build lists table and view names from `sqlite_master` (excluding `sqlite_%` names) and loads columns with `PRAGMA table_xinfo` when a navigator branch is expanded. It does not walk `database_list`, `table_list`, foreign-key/index pragmas, or `sqlite_schema.sql`. `object.copy_definition` stays planned.

## Query behavior

- Read-only and read-write sessions set a 500 ms busy timeout. SQLite can wait briefly for another connection to release a lock. A short conflict can clear while the original operation is still running.
- **Cancel** asks SQLite to interrupt an active operation through `sqlite3_interrupt()`. A statement can finish before the request takes effect.
- Clear `SQLITE_BUSY`, `LOCKED`, `READONLY`, `CANTOPEN`, constraint, and interruption errors.
- The timeout applies to SQLite lock waits. It sets no deadline for a query or the whole operation. SQLite can also report a lock conflict immediately. See [busy database recovery](../reference/troubleshooting.md).

## File safety

Opening a SQLite file can modify journals/WAL when read-write. The UI shows read-only versus read-write state. A live WAL database is not backed up by copying one file; future backup support must use SQLite's supported backup mechanism and prove restore.
