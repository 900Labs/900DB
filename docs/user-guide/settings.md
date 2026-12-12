# Settings

> **Pre-release SQLite development builds.** Settings is the small dialog below. Theme, locale, and low-resource controls are not in this build.

Settings (`app.settings`; File menu or the command palette) opens a local-only dialog. Opening it performs no connection and no update check. It contains only what is real today; there are deliberately no placeholder controls for features that do not exist yet.

## Activity

- A live count of executed statements kept locally (see [Activity and history](activity-history.md)).
- The cap statement: the most recent 100 executed statements are kept locally.
- **Clear all activity…**: the same registry action as the panel's Clear, with the same inline confirmation ("Clear all activity?"; `Escape` or Cancel aborts with nothing cleared).

## Storage

All 900DB data stays on this machine. Nothing is sent anywhere.

## Drafts

Your query draft is restored on startup and never executed automatically.

The dialog is modal: focus is trapped inside while it is open, `Escape` closes it (an open inline confirmation consumes `Escape` first), and focus returns to the element that opened it.
