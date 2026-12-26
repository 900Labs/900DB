# Query workbench

> **Pre-release SQLite development builds.** One statement, one workspace. Other engines and real tabs are planned.

Type SQL in the editor, press **Run** (`Mod+Enter`), and read a bounded preview. The editor is a plain textarea. Selecting a navigator object prefills a quoted `SELECT` only when the editor is empty or still holds the previous auto-prefill, so a restored draft is not overwritten.

Before the first run, the result area shows **No results yet. Run the editor with Mod+Enter.** If the query completes with zero rows, it shows **No rows returned.**

An untouched draft restored from the last session also shows **Draft restored. It has not been run.** Editing or clearing the draft, running it, or completing an export dismisses this notice. Canceling the export save dialog keeps the notice for an untouched draft.

## Run and cancel

- **Run** (`Mod+Enter`, Query → **Run current**) sends the editor text as one statement. While an operation is pending, including a Browse page, Run and Export are unavailable. The shortcut does nothing until you press it again after the operation finishes.
- Using **Run current** from Browse brings Query into view. If you start a write review from a Browse cell, `Escape` dismisses it and returns focus to the SQL editor.
- **Cancel** (`Mod+.`) requests cancellation of the current query, Browse read, export or reviewed write. If a Query preview and a Browse page are both pending, the app sends the request to the visible tab. If only one tab is busy, you can request cancellation from either tab.
- Cancelling a statement check or a Browse column lookup prevents that read from starting. You can interrupt a slow Query while waiting for the first rows or for another batch. Rows already delivered by that query stay visible.
- For a Browse page, an export or a reviewed write, the status bar shows when you request cancellation. Wait for the result to see whether it stopped. If the request fails while the operation is still running, try **Cancel** again.
- A delayed request cannot stop the next operation, even if it runs the same SQL. A reviewed write can finish before cancellation takes effect. Check the result and the affected rows before you retry. If a column lookup or mode change reports that the session is busy, retry it once the session is idle.
- The first rows appear as soon as they arrive. **Loading more…** means the app is fetching another batch. Each batch holds up to 100 rows or an estimated 512 KiB. The [preview limits](../reference/capability-matrix.md#sqlite-result-limits) apply across batches. The preview stops at 1,000 rows or an estimated 8 MiB. The app does not add `LIMIT` to your SQL.
- If another row cannot fit, the grid keeps the rows already shown and says more exist. A result that fits exactly is complete. If the first row exceeds the batch limit, select fewer columns. If a later batch fails, the grid keeps the partial result and shows the error. Press **Run** to start a new preview when you are ready.
- Each batch reruns the read and skips the rows already shown. Use a stable `ORDER BY` when order matters. Changes to the data between batches can change which rows appear. If the returned column names or their order change, the preview stops and keeps the earlier rows. Run the query again to refresh.
- A row with the wrong number of fields and a cell with invalid binary data show **Unavailable**. You can move past these cells with the arrow keys. You cannot inspect or copy their values.
- The grid renders the visible rows and columns plus a small margin. In a short window, or after expanding the SQL editor, scroll the workspace down to reach results.
- A long cell preview shows the first 160 Unicode code points followed by an ellipsis (…). Hover keeps the row height fixed. **Inspect value** and copy commands use the underlying value.

## Writes

**Run** classifies the statement first. A read runs immediately. A single data-write or schema-change statement opens the review dialog, then an operating-system confirm. Admin, unrecognized, and multi-statement input is refused with nothing executed. See [Schema inspection and safety](schema-safety.md).

Safe mode and confirmations reduce mistakes. Database permissions remain the authority.

## Blank query and Clear result

This build has one query workspace, not a stack of tabs.

- **Blank query** (Query menu, `Mod+T`, and `Mod+W`) blanks the editor, clears the result and requests an immediate save of the empty draft. If the editor has text, they ask **Discard the current query draft?** first. **Discard** proceeds. **Cancel** or `Escape` leaves the editor, result, and stored draft unchanged.
- **Clear result** (Query menu and palette) clears the grid and its status messages. The editor text and the stored draft stay. It is enabled only while a result exists; otherwise the reason is "Run a query first."
- Both actions stop further preview requests and discard pending replies. Use **Cancel** to request that SQLite interrupt a running statement.

None of these run SQL or write activity history. They work without a connection because the draft exists without a session.

## History and recovery

History is local and user-controlled. Drafts and history can contain the exact SQL you typed, including secrets in that text. A restart may restore a draft, always marked **not executed**. Reconnect never replays a query. See [local state recovery](../reference/troubleshooting.md#missing-draft-or-activity-history) if your draft or Activity history is missing.

One draft is shared across all database files in the [SQLite workspace](../reference/capability-matrix.md#sqlite-workspace). On startup the editor loads the last saved text when you connect. Results stay empty. Check the active database before you press **Run**.

The app normally waits about 500 ms after typing stops before saving. Closing the main window or choosing **Quit** on macOS skips that delay and waits for pending edits to save. This includes an empty draft. Neither action runs SQL.

If you see **Draft not saved**, the editor still holds your changes.

- **Keep editing** or `Escape` cancels the request. Copy your SQL somewhere safe. If you disconnected, open a database to see the editor again. For a draft over 65,536 UTF-8 bytes, shorten the text before trying again.
- **Discard unsaved changes and close** continues with the requested Close or Quit. The previous saved draft can return on restart, even if you tried to blank it.

Keep a separate copy of important SQL. A crash or force quit can lose pending edits. Clearing [Activity](activity-history.md) leaves the draft alone.

## Copying values

On a focused result cell (Query or Browse), the grid context menu, the Data menu, and the command palette offer three copy forms. Copying does not query the database. The outcome is a short status line, not a log entry.

| Form | Menu label | What is copied | Use it when |
|---|---|---|---|
| Display | **Copy** / **Copy display value** (`edit.copy`, `data.copy_display`) | The full presentation form (`NULL` shows as "NULL", binary as "binary\<N B\>"), even when the grid shortens the cell. | You want the complete display text. |
| Raw | **Copy raw value** (`data.copy_raw`) | Unformatted engine text. TEXT as-is, numbers as canonical text, **NULL as the empty string**. | You want the literal text. |
| Typed | **Copy typed value** (`data.copy_typed`) | Tagged JSON of the value, including binary. | You need the type preserved. |

Refusals instead of a misleading clipboard:

- Raw copy of a **binary** value: "Binary values are not copied as raw text."
- Raw or typed copy larger than 64 KiB: "Value is too large to copy."
- No focused result cell: "Focus a result cell first."

## Inspecting a value

**Inspect value** (`data.inspect_value`) is a development-build modal in this working tree. It is not packaged. Open it from the Data menu, the grid context menu, or the command palette after you focus a Query or Browse cell. The reason without a cell is "Focus a result cell first." No new IPC.

The dialog title names the column and the row, counting from 1. Its Display field contains the full presentation text, including anything omitted from the grid preview.

- **Display**: the full presentation text, read-only and scrollable. Values render as text only. URLs stay plain text.
- **Size**: under Display. Ordinary values show character count and UTF-8 bytes of the displayed form. Binary values show decoded byte length instead. Every size line ends with "Values are bounded by the native cell ceiling (64 KiB)." Values arrive already bounded, so the dialog does not claim truncation.
- **Raw**: canonical text (NULL shows "null" here; raw *copy* is still the empty string).
- **Binary** (instead of Raw, when the cell is binary): decoded byte length and a hex preview of the first 4096 bytes, 16 per line. Streamed binary (no inline bytes) shows that the hex preview is unavailable.
- **Typed**: the same tagged JSON that **Copy typed value** copies.
- **Copy** buttons reuse the copy forms and refusals above. The outcome is a status line inside the dialog.

Inspecting does not query the database, run SQL, or record history. A docked inspector is later work. This build uses a modal so the same window stays usable at small sizes.
