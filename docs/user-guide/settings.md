# Settings

> **Pre-release SQLite development builds.** Settings is the small dialog below. Theme, locale, and low-resource controls are not in this build.

Settings (`app.settings`; File menu or the command palette) opens a local-only dialog. Opening it performs no connection and no update check. It contains only what is real today; there are deliberately no placeholder controls for features that do not exist yet.

## Activity

- The count shows saved [Activity](activity-history.md) entries. The 100 most recent saved entries are shared across databases in the [SQLite workspace](../reference/capability-matrix.md#sqlite-workspace). A Query preview adds at most one entry, when it finishes.
- **Clear all activity…**: the same registry action as the panel's Clear, with the same inline confirmation ("Clear all activity?"; `Escape` or Cancel aborts with nothing cleared).

## Storage

Drafts and Activity can contain SQL. Exports go to the folder you choose.

## Drafts

The editor uses one draft across databases. On restart, the last saved text reopens when you connect. Check the database before pressing **Run**. Clearing Activity leaves your draft in place.

Keep a separate copy of important edits. The app waits about half a second after typing before attempting a save. Quitting too soon, exceeding 64 KiB of UTF-8 text or a storage failure can leave an older draft on disk.

The dialog is modal: focus is trapped inside while it is open, `Escape` closes it (an open inline confirmation consumes `Escape` first), and focus returns to the element that opened it.
