# SQLite

> **Development build.** The Rust core bundles SQLite 3.55.0 for both local database files and workspace storage. Updating the operating system's SQLite library does not change this version.

The development tests open a file created with SQLite 3.35.5, check Browse and Query results, then update and reopen a disposable copy. This covers one legacy file format example. Packaged builds and operating systems still need qualification.

## What this build does

- **Open SQLite Database** uses the operating-system file dialog. The path stays native. Cancelling the dialog creates no session. The app does not create a missing file.
- Every session starts read-only. The status-bar toggle can elevate after an operating-system confirm, or return the session to safe mode. If the file is not writable, elevation fails and the session stays read-only.
- The navigator lists tables and views on connect. Expanding a branch or opening Browse loads its columns. The [schema limits](../reference/capability-matrix.md#sqlite-schema-discovery) apply to the navigator and the column choices in Browse.
- Browse loads up to 100 rows or an estimated 512 KiB per page with a bound equality filter, column sort, and unstable offset paging. No `COUNT(*)`.
- Query runs one statement. Reads pull up to 100 rows or an estimated 512 KiB per batch. The [preview limits](../reference/capability-matrix.md#sqlite-result-limits) are 1,000 rows or an estimated 8 MiB. Writes go through classification and two confirms.
- Export reruns the current Query editor SQL as CSV or NDJSON beyond the preview limits. [SQLite export details](../reference/capability-matrix.md#sqlite-export) cover unsupported scopes, value mapping and per-cell limits. [Export safeguards](../user-guide/exports.md) protect open databases and workspace storage.
- The [local workspace](../reference/capability-matrix.md#sqlite-workspace) shares one saved draft and up to 100 [Activity](../user-guide/activity-history.md) entries across files. The draft reopens without running.

`:memory:` sessions and extension loading are not offered in this build.

## Open modes

- Native file picker. No implicit creation when you meant to open an existing file.
- Read-only open using SQLite's read-only flags when selected.
- No extension loading in MVP.

## Discovery

The navigator reads table and view names from the main database. It excludes names beginning with the reserved prefix `sqlite_`, ignoring ASCII case. The underscore is literal. For example, `sqliteSales` is eligible and `sqlite_sequence` is hidden.

The navigator considers up to 10,000 names in SQLite name order. Column details come from the first 1,024 entries returned by `table_xinfo`, which can include generated and hidden columns. An empty name or a name longer than 256 UTF-8 bytes is skipped without taking a replacement from beyond the limit. A declared type longer than 256 UTF-8 bytes leaves the column visible with its type blank.

Warnings indicate incomplete lists or missing type details. These display limits do not change the file or grant access to data. Browse and Query have separate [result limits](../reference/capability-matrix.md#sqlite-result-limits). Viewing the stored SQL definition and copying it with `object.copy_definition` remain planned.

## Query behavior

- Read-only and read-write sessions set a 500 ms busy timeout. SQLite can wait briefly for another connection to release a lock. A short conflict can clear while the original operation is still running.
- **Cancel** asks SQLite to interrupt an active operation through `sqlite3_interrupt()`. A statement can finish before the request takes effect.
- Clear `SQLITE_BUSY`, `LOCKED`, `READONLY`, `CANTOPEN`, constraint, and interruption errors.
- The timeout applies to SQLite lock waits. It sets no deadline for a query or the whole operation. SQLite can also report a lock conflict immediately. See [busy database recovery](../reference/troubleshooting.md).

## File safety

Opening a SQLite file can modify journals/WAL when read-write. The UI shows read-only versus read-write state. A live WAL database is not backed up by copying one file; future backup support must use SQLite's supported backup mechanism and prove restore.
