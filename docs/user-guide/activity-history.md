# Activity and history

> **Experimental SQLite preview.** Activity can save SQL locally. Use disposable data and keep secrets out of statements.

The Activity panel (`view.toggle_activity`; View menu, the command palette, or the "Activity" button in the status bar) shows recent database operations on this machine. It is hidden by default and requires a connected session (otherwise it shows the reason "Connect to a database to see activity."). It is a normal part of the layout: it never covers the status bar or the connection banner, focus moves into it when it opens, and `Escape` does not close it (close it with the same toggle that opened it).

Use `Page Down` and `Page Up` to scroll while the panel has focus. Press `Tab` to reach **Clear…** and `Shift+Tab` to return to the list. Choosing **Clear…** moves focus to **Cancel**. Press `Escape` to keep the entries and return to **Clear…**.

## What is recorded

Cancelling before the first Query request is admitted adds no entry. Once a preview starts, Activity can save its exact SQL even if it fails or you cancel it. Avoid putting secrets in SQL. The entry appears when the preview finishes, fails or is cancelled. A preview that ends at a row or size limit can still succeed. If a later batch fails, Activity shows `failed` even if Query still displays rows from an earlier batch. Clearing the result or leaving the session can leave an unfinished preview without an entry.

A successful Browse page adds its generated `SELECT`, including after filtering, sorting or refreshing. If you clear Activity during the read, the rows still appear and the entry stays out of the list. Reviewed writes that reach the SQLite adapter also share the same 100 entries, so paging through a large table can push older statements out of the list. Exports and schema lookups leave no entries.

| Column | Meaning |
|---|---|
| Statement | The SQL submitted for the operation. Hover over the shortened text to see it in full. Assistive technology can also read the full text. |
| Kind | `read`, `data write`, or `schema change` (from the native classifier) |
| Outcome | `succeeded`, `failed`, or `cancelled` |
| Time | Local time when the outcome was recorded |

Statements rejected before a preview starts leave no entry. For writes, declining a review, omitting a required typed verb or cancelling before the adapter starts the statement also leaves no entry. If you clear Activity during a write, the pending entry stays out of the list.

If SQLite interrupts a write, Activity shows `cancelled`. If the write commits despite a Cancel request, Activity shows `succeeded`. A lock error still shows `failed`. Check the affected rows before retrying. For example, a write with `RETURNING` records `failed` because the adapter refuses it before it changes any rows. Activity stays on this machine.

## Bounds and control

- The list shows the **100 most recent saved entries**, newest first. All databases in one [SQLite workspace](../reference/capability-matrix.md#sqlite-workspace) share this list. After 101 successful saves, entries 101 through 2 remain. Adding an entry and removing the oldest happen in one transaction.
- Activity and the Settings entry count refresh when opened, when a Query operation finishes, when a Browse page loads or when history is cleared. No background polling runs.
- **Clear** (`activity.clear_history`) is reachable from the panel's Clear button, the Settings dialog's Clear-all button, the Query menu, and the command palette. The panel and Settings buttons ask for inline confirmation first. `Escape` or Cancel keeps the entries. The Query menu and palette entries clear immediately with a transient status message. A successful clear removes the saved list across restarts. It leaves the draft and database content alone. Earlier Query previews and Browse reads can finish without reappearing. [Recovery copies](../reference/data-handling.md) can retain older SQL.
- History is best effort. A failure to save an entry leaves the database operation unaffected. If the local metadata store could not be opened, the panel reports that Activity is unavailable.

See [Settings](settings.md) for the same clear action with the live entry count, and [Query workbench](query-workbench.md) for how drafts restore without ever executing.
