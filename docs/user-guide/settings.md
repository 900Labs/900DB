# Settings

> **Pre-release SQLite development builds.** Settings is the small dialog below. Theme, locale, and low-resource controls are not in this build.

Settings (`app.settings`; File menu or the command palette) opens a local-only dialog. Opening it performs no connection and no update check. It contains only what is real today; there are deliberately no placeholder controls for features that do not exist yet.

## Activity

- The count shows saved [Activity](activity-history.md) entries. Up to 100 entries are kept locally. A Query preview adds at most one entry, when it finishes.
- **Clear all activity…**: the same registry action as the panel's Clear, with the same inline confirmation ("Clear all activity?"; `Escape` or Cancel aborts with nothing cleared).

## Storage

Drafts and Activity can contain SQL. Exports go to the folder you choose.

## Drafts

A saved draft reopens on startup without running.

The dialog is modal: focus is trapped inside while it is open, `Escape` closes it (an open inline confirmation consumes `Escape` first), and focus returns to the element that opened it.
