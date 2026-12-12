# Activity and history

> **Pre-release SQLite development builds.** Packaged behavior is planned, not present.

The Activity panel (`view.toggle_activity`; View menu, the command palette, or the "Activity" button in the status bar) shows recent database operations on this machine. It is hidden by default and requires a connected session (otherwise it shows the reason "Connect to a database to see activity."). It is a normal part of the layout: it never covers the status bar or the connection banner, focus moves into it when it opens, and `Escape` does not close it (close it with the same toggle that opened it).

Use `Page Down` and `Page Up` to scroll while the panel has focus. Press `Tab` to reach **Clear…** and `Shift+Tab` to return to the list. Choosing **Clear…** moves focus to **Cancel**. Press `Escape` to keep the entries and return to **Clear…**.

## What is recorded

Activity records successful reads and reviewed writes that reach the SQLite adapter. Each successful Browse page adds its generated `SELECT`, including pages loaded after filtering, sorting or refreshing. These reads share the same 100 entries as Query, so paging through a large table can push older statements out of history. Each entry includes the statement kind and its outcome (`succeeded` or `failed`).

| Column | Meaning |
|---|---|
| Statement | The SQL submitted for the operation. Hover over the shortened text to see it in full. Assistive technology can also read the full text. |
| Kind | `read`, `data write`, or `schema change` (from the native classifier) |
| Outcome | `succeeded` or `failed` |
| Time | Local time when the outcome was recorded |

Declining a review, omitting a required typed verb, or submitting a read that fails leaves no entry. Canceling a write while it awaits confirmation or while SQLite prepares the statement also leaves no entry. Activity records the outcomes of other confirmed write attempts. For example, a write with `RETURNING` records `failed` because the adapter refuses it before it changes any rows. Activity stays on this machine.

## Bounds and control

- The list keeps the **most recent 100 entries** locally. Adding a new entry and evicting the oldest happen in the same transaction.
- Activity and the Settings entry count refresh when opened, when a Query operation finishes, when a Browse page loads or when history is cleared. No background polling runs.
- **Clear** (`activity.clear_history`) is reachable from the panel's Clear button, the Settings dialog's Clear-all button, the Query menu, and the command palette. The panel and Settings buttons ask a small inline confirmation ("Clear all activity?") first. `Escape` or Cancel aborts with nothing cleared. The Query menu and palette entries clear immediately with a transient status message. Clearing removes only this local list. It touches no database content.
- If the local metadata store could not be opened (for example, an unreadable data directory), history is unavailable: sessions and queries are unaffected, and the panel states that instead of showing a fake empty list.

See [Settings](settings.md) for the same clear action with the live entry count, and [Query workbench](query-workbench.md) for how drafts restore without ever executing.
