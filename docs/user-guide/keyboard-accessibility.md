# Keyboard and accessibility

900DB targets WCAG 2.2 AA for the desktop UI and uses the platform accessibility tree.

## Shortcuts

`Mod` means Control on Windows/Linux and Command on macOS.

| Shortcut | Action | Status |
|---|---|---|
| `Mod+K` | Open the local command palette. | Today |
| `Mod+N` | New connection. | Planned |
| `Mod+O` | Open SQLite Database / Open SQLite database… | Today |
| `Mod+T` | Blank query (clears the one workspace). | Today |
| `Mod+W` | Blank query (same action as `Mod+T`). | Today |
| `F6` / `Shift+F6` | Cycle major regions. | Today |
| `F10` | Focus the File menu. | Today |
| `Mod+Enter` | Run the current statement. | Today |
| `Mod+.` | Request cancellation in the visible tab, or in the other tab if only that tab is busy. Holding the shortcut does not repeat the command. | Today |
| `Mod+F` | Find in the current editor/result. | Planned |
| `Mod+Shift+E` | Export query SQL (disabled on Browse). | Today |
| `Shift+F10` | Open the context menu for the focused target. | Today |
| `F1` | Open local help (`help.open_local`). | Today |
| Zoom in / out / reset | Interface zoom. | Planned |
| `Escape` | Dismiss the current transient UI when safe; it never silently cancels a query. | Today |

Application shortcuts such as `Mod+Enter` and `Mod+O` work in the SQL editor when the corresponding commands are enabled. While Browse is loading a page, `Mod+Enter` does nothing. A modal dialog takes control of the keyboard until you close it.

Use Left and Right Arrow to move between menu titles. Press Down Arrow to open a menu and Escape to close it. Clicking or moving focus outside closes the menu. Before connecting, `F6` cycles between the menu bar and **Open SQLite Database**. The skip link also works on the opening screen.

Once Browse is open, focus the selected workspace tab and use Left or Right Arrow, Home, or End to switch tabs. In a grid, click a cell or use the arrow keys to choose the value for copy and inspection. Scrolling the active cell out of the grid moves the tab stop to a visible header. Press Down Arrow to enter the visible rows again.

With focus in a populated grid, press **Ctrl+End** to reach the last data cell or **Ctrl+Home** to return to the first. On macOS you can also use **Command+End** and **Command+Home**. These shortcuts move within the current page or query result. After switching tabs, press Tab through the controls to re-enter the grid before using the shortcuts.

`Mod+T` and `Mod+W` stay inert while the command palette, the statement review dialog, the draft-discard confirmation, Settings, or Inspect value is open.

In a connected workspace, pressing F6 from navigation moves focus to **Disconnect**, the first focusable control in the main region. The **Skip to main content** link focuses the main region itself. The main region and the SQL editor each show a 2px outline when focused from the keyboard.

`F1` is inert when the help package is not embedded (Help menu → **Open local help**).

## Opening a database and reading results

When you open a database from the start screen, focus moves to the workspace. Press `F6` to cycle to the menu bar, then again to reach the database objects. Cancelling the file picker returns you to the control you used. After **Disconnect**, you can open another file from the keyboard.

A live region reports the row count once the full query result arrives, even if you have switched to Browse. A limited preview has its own message. Export completion and cancellation use the same live region as the row count. The summaries omit SQL, cell values and file paths.

To scroll through recent operations with the keyboard, open [Activity](activity-history.md) and press `Page Down` or `Page Up`.

## Context menu keyboard semantics

The context menu (development builds) follows the WAI-ARIA menu pattern:

- `Shift+F10` or the platform `ContextMenu` key on a focused tree item or grid cell opens the menu at that element; right-click opens it at the pointer.
- On open, focus moves to the first enabled item; the menu names its target using cached names only.
- `ArrowDown` / `ArrowUp` move between items with wraparound; `Home` / `End` jump to the first / last item.
- `Enter` or `Space` executes the focused item; a disabled item is inert and shows its reason.
- `Escape` closes the menu and restores focus to the tree item or cell that opened it; `Tab` also closes it. Clicking outside closes it the same way.

## Command palette keyboard semantics

The command palette dialog is keyboard-operable:

- `ArrowDown` / `ArrowUp` move between entries with wraparound; `Home` / `End` jump to the first / last entry; focus stays in the search field.
- `Enter` executes the highlighted entry (an unavailable command is inert); `Escape` closes the palette and returns focus to the element that opened it; `Tab` also closes the palette.
- The active entry is exposed via `aria-activedescendant`. An unmatched search shows "No matches."

## Statement review dialog keyboard semantics

The review dialog opens when Run classifies a single data-write or schema-change statement (`role="dialog"`, labelled "Review native statement"):

- The dialog takes focus on open; `Tab` / `Shift+Tab` stay inside (exact-statement field, typed-verb input when required, action buttons).
- `Escape` always cancels. Nothing is invoked. The Cancel button does the same.
- The destructive warning is announced (`role="alert"`). Confirm stays disabled until the typed word matches (trimmed, case-insensitive).
- On close, focus returns to the previous control if it is still available. Otherwise it returns to the SQL editor.
- If another dialog or menu is open when review becomes ready, nothing executes. Close the other surface and run the statement again to review it.
- While the dialog is open, global accelerators (`F1`, `Mod+K`, `F6`) stay inert.
- The status-bar session-mode toggle is a button with `aria-pressed`. It is in the status-bar tab order and absent while disconnected.

## Draft-discard confirmation keyboard semantics

The draft-discard confirmation opens when **Blank query** (`Mod+T` or `Mod+W`) runs while the editor has text (`role="dialog"`, labelled "Discard query draft"):

- Focus opens on **Cancel**. `Tab` / `Shift+Tab` cycle only between Cancel and Discard.
- `Escape` always cancels. The editor text, result, and stored draft stay.
- While the dialog is open, `F1`, `Mod+K`, `F6`, `Mod+T`, and `Mod+W` stay inert.
- On close, focus returns to the element that opened the flow.

## Activity panel keyboard semantics

The Activity panel is a labelled landmark, not a modal:

- Focus moves into the panel when it opens. `Tab` and arrow keys keep document order.
- `Escape` does not close the panel. Close it with the status-bar **Activity** button (`aria-pressed`), the View menu item, or the palette.
- The panel never covers the status strip or the banner.
- While "Clear all activity?" is showing, `Escape` cancels that confirmation only.
- The list refreshes when a Query preview settles or a Browse page loads, without polling. Rows expose the full statement text to assistive technology even when it is visually truncated.

## Settings dialog keyboard semantics

Settings (`role="dialog"`, labelled "Settings"):

- The dialog takes focus on open; `Tab` / `Shift+Tab` stay inside.
- `Escape` closes the dialog. While "Clear all activity?" is showing, `Escape` cancels that confirmation instead.
- While the dialog is open, `F1`, `Mod+K`, and `F6` stay inert.

## Value inspector keyboard semantics

On a focused result cell, **Inspect value** (`data.inspect_value`) opens a dialog labelled with the column name and the row number, counting from 1.

- The dialog takes focus on open; `Tab` / `Shift+Tab` stay inside, including the read-only display, raw, and typed fields so they can be scrolled and selected.
- `Escape` or **Close** returns focus to the result cell.
- While the dialog is open, `F1`, `Mod+K`, `F6`, `Mod+T`, and `Mod+W` stay inert.
- The three copy buttons are ordinary buttons (`Tab`, `Enter` / `Space`). Their outcome is a status line inside the dialog.

See [Menus and commands](menus-and-commands.md) for the menu taxonomy and availability rules.

## Accessibility targets for release

- Full keyboard operation with no traps and visible, unobscured focus.
- No state conveyed by color alone.
- Text contrast at least 4.5:1 and meaningful non-text/focus contrast at least 3:1.
- Minimum 24×24 CSS pixel pointer target; product target 32×32 for toolbars.
- System text scaling, forced colors/high contrast, reduced motion, and 200% zoom support.
- Correct WAI-ARIA grid, tree, and dialog patterns where native semantics are not available.
- Virtualized rows expose correct logical row/column positions to screen readers.
- SQL, JSON, identifiers, and code remain left-to-right in right-to-left locales.

Automated accessibility scans cannot establish conformance alone. Release review includes keyboard-only and screen-reader passes on supported platforms.
