# Troubleshooting

> **Pre-release.** The cases below match the SQLite development build. Engine-specific package commands and a diagnostic bundle are planned.

900DB aims to classify failures rather than display “Something went wrong.” Expected categories include DNS/network, timeout, TLS/certificate, authentication, authorization, missing database/file, syntax, constraint, lock/busy, cancellation, transaction-aborted, connection-lost, unsupported, and resource limit.

## Starting the desktop preview

- **Only a browser tab opened.** Run `npm run tauri dev` from the project root and wait for the desktop window. `npm run dev` starts only the interface server.
- **Port 1420 is in use.** If another preview is running, close it and stop its development server with Ctrl+C in its terminal. Retry once the port is free.
- **The build stops before launch.** Check the [native prerequisites and tool versions](../development/local-setup.md#run-from-source). Run `npm ci` in the folder containing `package-lock.json`. The initial setup needs network access.
- **The sample is missing.** Run `python3 scripts/create-sample.py` from the source folder. Use a Python installation with SQLite support and choose the file at the newly printed relative path.

## Development-build cases

### Cancelled Open SQLite Database

Cancelling the operating-system file dialog creates no session. The start screen stays put. That is not an error.

### SQLite errors in Query, Browse and Export

The message identifies the failed operation and ends with a label such as `[sqlite.query]`. SQLite can include your SQL, a file path or text from a trigger in its original error. 900DB replaces that text with guidance based on the error code.

- For `[limit.batch_bytes]` in Browse, a row is too large for one page. Use Query to select fewer columns or a shorter part of a large value.
- For `[sqlite.query]`, check the syntax and the table and column names in the active database. If a constraint rejected a change, check the values against the table rules.
- For `[sqlite.connection]`, check that the database file is still in place and that you have permission to open it. If the file could not be reopened read-only, the session keeps its previous mode. Disconnect to end write access.

The editor draft and local [query history](data-handling.md) can still contain the SQL you entered. Review them before sharing a screenshot.

### SQLite cannot read a file

If you see `[sqlite.corrupt]`, read the sentence before the label. **Check the file format** means SQLite could not recognize the database. Verify that you chose a SQLite file. **SQLite detected corruption** means SQLite found damage. Stop using that copy for changes. Preserve the file and any matching `-wal`, `-shm` or `-journal` files together. Open a separate, known-good backup in read-only mode to check your data. 900DB does not repair the file.

Damage can appear after the database opens. If a later page fails, Browse clears the grid. If Query says **Preview incomplete**, the displayed rows are only the batches received before the failure. A failed read during export leaves any previous destination in place. Check the message before using an existing file. After opening a healthy copy, run the query or export again explicitly.

### Export file errors

If the app reports `sqlite cell limit`, one TEXT or BLOB exceeded 65,536 bytes. Exclude the large column or select a smaller value, then export again. A smaller row count alone will not help if that value is still present. See [export formats](../user-guide/exports.md#formats).

For `[export_protected_destination]`, choose a new filename away from your database and workspace files. The app refused to replace a protected file. See [export file safety](../user-guide/exports.md).

For `[export_io]`, check that the destination folder still exists, that you can create and rename files there, and that enough free space remains for the new export alongside any previous version. Close applications holding the destination open or try a new name in a private folder.

If the drive filled up, free space or choose another drive. Check the SQL and format, then choose **Export query SQL** again. Restoring space does not restart the export. The new export runs the query again, so the results can change if the data has changed.

If an export was interrupted, check the selected folder for a `.900db-` temporary file. You may need to show hidden files. Only remove it after confirming that it belongs to your interrupted export and that no export is using it. See [file safety](../user-guide/exports.md).

### Elevation refused (file not writable)

If you toggle the session to read-write and the file cannot be opened for writing, the app reports that elevation failed, asks you to check the file's write permission, and keeps the session read-only.

### Busy or locked database

If you see `[sqlite.locked]`, another connection may be holding a lock. SQLite sessions use a 500 ms busy timeout. A read can be blocked by an exclusive lock. In write-ahead logging (WAL) mode you can often still read the last committed data while another writer is active.

If you see **Write cancellation requested.**, wait for the result. SQLite can report a lock failure or finish a reviewed write before cancellation takes effect. Check Activity and the affected rows before trying a write again.

After a failed request, releasing the lock does not run the SQL again. Once the other operation has finished, check your draft and choose **Run**. A write requires a fresh review and confirmation.

### Draft not saved: too large

A query draft larger than 64 KiB is refused with "Draft not saved: too large." The editor keeps all the text. Shorten it to 65,536 UTF-8 bytes or less and allow time for another save. The previous saved draft can return on restart.

### Missing draft or Activity history

Check [Settings](../user-guide/settings.md) for the number of saved entries. One workspace shares a single draft and the latest 100 saved Activity entries across databases. Clearing Activity keeps the draft. If saving fails during main window Close or macOS Quit, choose **Keep editing** and copy your SQL before trying again. Discarding pending changes leaves the last saved text on disk. It can reappear even if you cleared the editor.

If the editor reports that draft protection is unavailable, copy important SQL before closing. A crash, force quit or power loss can also interrupt a save.

900DB keeps your draft, preferences and Activity history in its own local database. If that database is damaged or its migration history has gaps, 900DB preserves the old files in the app data directory under `recovery/` and starts with an empty workspace. This process leaves the SQLite database you opened alone.

Keep the preserved `.db` file together with any matching `-wal`, `-shm` and `-journal` files. They can contain sensitive SQL, including changes missing from the main file. Work on a copy of the complete set if you need to inspect it. 900DB does not automatically restore or run statements from these files.

If 900DB reports that local state is unavailable, you can still query a database. Save any draft you need to keep before quitting. Close all 900DB instances and any tools using the app data directory. Check free disk space and folder permissions, leave the existing files in place, then start a single instance of 900DB.

### Help package is not installed

The experimental Apple Silicon app includes offline help. Press `F1` or choose **Help → Open local help**. If the command is disabled in this app, [check the download and version](../getting-started/install-and-verify.md) before reporting the issue. For a source build, run `make help-embed` from the project root and restart the development app.

## Safe diagnostic checklist

1. Confirm the active engine, profile label, and intended database/schema without posting the real endpoint publicly.
2. Copy the redacted error code and category, not the full connection string.
3. Reproduce with a synthetic/local fixture if possible.
4. Check the [version matrix](../databases/version-matrix.md).
5. Verify system time and private CA configuration for TLS failures.
6. Use a least-privileged test role to distinguish authentication from authorization.
7. Never attach production rows, dumps, credentials, certificate private keys, or unreviewed screenshots.

The future diagnostic-bundle action will show every included field before writing a local archive. It will never upload automatically.
