# Exports

> **Pre-release SQLite development builds.** There is one export scope today. There is no separate export screen.

## Scope today

**Export query SQL** (the Query toolbar button, File → **Export query SQL…**, Data → **Export query SQL…**, `Mod+Shift+E`, or the grid context-menu item on the Query tab) reruns the SQL currently in the Query editor as CSV or NDJSON. You pick the destination in the operating-system save dialog. Cancelling that dialog writes nothing and is not an error.

The file can contain more rows than the preview. If the editor changes after you press **Run**, export uses the new SQL even if the grid still shows the old result. A new read can also see changes to the database. Review the editor before you save. To export fewer rows, put a filter or `LIMIT` in the SQL itself.

Export ignores cell selections and Browse filters. On the Browse tab the commands are disabled with "Export from Browse is not available." Page, selection and filter export are planned. See [SQLite export limits](../reference/capability-matrix.md#sqlite-export).

The native core classifies the SQL before opening the save dialog. Export accepts a single read-only statement in either session mode. To export an `EXPLAIN` or `EXPLAIN QUERY PLAN` result, the statement being explained must itself be an allowed read. 900DB does not run an automatic count solely to estimate an export.

## Formats

**CSV** writes UTF-8 fields in query column order without a header row. NULL and empty text both produce an empty field. See the [three-row sample](../getting-started/first-connection.md#save-the-results).

**NDJSON** writes one JSON array per row. Each element includes a type tag, so duplicate column names keep their positions and NULL stays distinct from empty text. Integers use decimal strings to preserve all 64 bits. SQLite returns values as stored. A date stored as text stays text, and a number stored as REAL cannot recover decimal precision already lost.

For example, run `SELECT NULL, '', '=2+2';` and export it in each format.

CSV

```text
,,'=2+2
```

NDJSON

```json
[{"kind":"null"},{"kind":"text","value":""},{"kind":"text","value":"=2+2"}]
```

CSV export adds an apostrophe to the start of text that could be interpreted as a spreadsheet formula. It checks for `=`, `+`, `-` and `@` even after a mix of Unicode whitespace and byte order marks (U+FEFF). This includes line feeds, vertical tabs and form feeds. A leading tab or carriage return also triggers protection on its own.

The apostrophe goes before the original whitespace. For example, the text `-2` becomes `'-2`, while the number `-2` stays numeric. Some spreadsheet importers display the apostrophe. This also applies to base64 text for BLOBs. For example, `X'FBFF'` becomes `'+/8=` in CSV. NDJSON retains the original base64 `+/8=` and byte length. The desktop app does not offer raw CSV.

### When a value cannot be copied exactly

Invalid UTF-8 in a TEXT value becomes a display marker in both formats. NDJSON tags it as `opaque`. The original bytes cannot be reconstructed from the marker.

Each TEXT or BLOB can contain up to 65,536 bytes before encoding. A larger value stops the export and leaves any previous destination intact. Select fewer columns or smaller values, then start a new export. The preview's page and batch limits do not apply to the file.

Canonical Extended JSON for MongoDB is planned. There is no MongoDB adapter in this repository.

## File safety

Choose a fresh filename in a folder you trust. A read-only session can still write an export file. If the file already exists, check the filename and folder in the operating system’s overwrite warning. A successful export replaces the selected file.

On macOS, choosing **Cancel** in the replacement warning can return you to the Save dialog. Choose a different name to keep both files, or click **Cancel** in Save to stop the export. Look for **Export cancelled.** before leaving the workspace.

900DB refuses to replace any SQLite database open in this app instance, the workspace database or their `-journal`, `-wal` and `-shm` files. It checks the destination again just before saving the completed file. If you see `[export_protected_destination]`, choose a different name. Closed databases and files open only in other apps can still be overwritten.

900DB creates a new, randomly named temporary file in the same folder for each export. An existing file such as `report.csv.part` is left alone when you export to `report.csv`. After writing all rows, 900DB flushes the data, asks the filesystem to sync the file and checks for cancellation before renaming it into place. The rename is atomic on filesystems that provide that guarantee.

After choosing a destination, press `Mod+.` with Query visible to stop a long export. The status bar shows **Export cancellation requested.** while the app waits for the outcome. A delayed request cannot stop a later export to the same file. To dismiss the save dialog itself, use its **Cancel** button.

A failure or cancellation detected before the rename leaves the previous destination in place. Once the rename starts, a late cancellation can still result in a completed export. 900DB tries to remove its own temporary file on failure or cancellation. A crash or a permissions change can leave a temporary file containing exported data. Its name starts with `.900db-` and ends in `.part`. Your file manager may hide it. Treat any leftover as private. See [export errors](../reference/troubleshooting.md#export-file-errors).

If you see `[export_io]`, check the [destination and available space](../reference/troubleshooting.md#export-file-errors). A replacement needs room for the entire new export alongside the old file. Keep the old file while you free space or choose another folder. Freeing space does not restart the export. Check the SQL in the editor, choose **Export query SQL** again and confirm the destination.

Full database dumps and backup/restore are outside MVP.
