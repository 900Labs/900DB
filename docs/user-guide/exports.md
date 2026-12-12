# Exports

> **Pre-release SQLite development builds.** There is one export scope today. There is no separate export screen.

## Scope today

**Export query SQL** (the Query toolbar button, File → **Export query SQL…**, Data → **Export query SQL…**, `Mod+Shift+E`, or the grid context-menu item on the Query tab) reruns the SQL currently in the Query editor as CSV or NDJSON. You pick the destination in the operating-system save dialog. Cancelling that dialog writes nothing and is not an error.

That is the only scope. Export does not use the Browse page, the current grid selection, or the Browse filter. On the Browse tab those commands are disabled with "Export from Browse is not available."

Page, selection, and filter export are planned.

The native core classifies the SQL before opening the save dialog. Export accepts a single read-only statement in either session mode. To export an `EXPLAIN` or `EXPLAIN QUERY PLAN` result, the statement being explained must itself be an allowed read. 900DB does not run an automatic count solely to estimate an export.

## Formats

- UTF-8 CSV for spreadsheets. The SQLite preview writes data rows in query column order without a header row. CSV may not preserve every native type. See the [three-row sample](../getting-started/first-connection.md#save-the-results).
- Typed NDJSON for lossless integers, decimals, binary, and time values.

CSV export adds an apostrophe to the start of text that could be interpreted as a spreadsheet formula. It checks for `=`, `+`, `-` and `@` even after a mix of Unicode whitespace and byte order marks (U+FEFF). This includes line feeds, vertical tabs and form feeds. A leading tab or carriage return also triggers protection on its own.

The apostrophe goes before the original whitespace. For example, the text `-2` becomes `'-2`, while the number `-2` stays numeric. Some spreadsheet importers display the apostrophe. Choose typed NDJSON to preserve the original values. The desktop app does not offer raw CSV.

Canonical Extended JSON for MongoDB is planned. There is no MongoDB adapter in this repository.

## File safety

Choose a folder you trust. If you select an existing file, the operating-system save dialog handles overwrite confirmation. A successful export replaces that file. Use a different name if you want to keep both versions.

900DB creates a new, randomly named temporary file in the same folder for each export. An existing file such as `report.csv.part` is left alone when you export to `report.csv`. After writing all rows, 900DB flushes the data, asks the filesystem to sync the file and checks for cancellation before renaming it into place. The rename is atomic on filesystems that provide that guarantee.

A failure or cancellation detected before the rename leaves the previous destination in place. Once the rename starts, a late cancellation can still result in a completed export. 900DB tries to remove its own temporary file on failure or cancellation. A crash or a permissions change can leave a temporary file containing exported data. Its name starts with `.900db-` and ends in `.part`. Your file manager may hide it. Treat any leftover as private. See [export errors](../reference/troubleshooting.md#export-file-errors).

Full database dumps and backup/restore are outside MVP.
