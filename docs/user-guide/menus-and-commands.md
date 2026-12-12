# Menus and commands

> **Pre-release.** The registry below is the planned MVP inventory. Commands marked **Today** work in the unreleased SQLite development build. The rest stay **Planned**.

900DB uses one command system for menus, buttons, context menus, keyboard shortcuts, and the local command palette. An action is not safer or more powerful because you opened it from a different place.

## Main menus

The SQLite development build provides seven menus inside the application window.

`File | Edit | Database | Query | Data | View | Help`

On macOS, use the in-window **File** menu for **Settings**. The system menu bar can also show standard platform items. The seven 900DB menus are available in the window.

| Menu | Today (SQLite development build) | Planned |
|---|---|---|
| File | **Open SQLite database…**, **Close session**, **Export query SQL…**, **Settings…** | **New connection**, **Quit** |
| Edit | **Copy** (focused result cell or selected object name) | Undo/redo, cut, paste, select all |
| Database | **Disconnect**, **Refresh metadata**, **Request change session**, **Leave change session**, **Open object**, **Copy object name** | Connect/reconnect, profile edit/test/duplicate/remove, connection info, **Copy definition** |
| Query | **Blank query**, **Run current**, **Cancel**, **Clear result**, **Clear Activity** | Begin/commit/rollback |
| Data | **Browse**, page/filter/sort/reset, copy display/raw/typed, **Inspect value**, **Export query SQL…** | Browse-scoped export |
| View | **Command palette**, **Cycle focus**, **Context menu**, **Toggle activity** | Navigator/inspector chrome, find, zoom, reset layout |
| Help | **Open local help** (after `make help-embed`) | Shortcuts, privacy, diagnostics, About |

MVP does not place visual Create, Alter, Drop, Truncate, row/document editing, Import, Backup, Restore, shell, plugin, AI, or Run All actions in these menus. User-authored SQL mutations stay in the Query workflow behind the documented gates.

## Context actions

Right-click is only a shortcut. Every context action also has a menu or palette path. `Shift+F10` or the platform context-menu key opens the focused context menu.

Opening a menu, context menu, or command palette does not connect, expand metadata, count rows, sample documents, run a query, or contact an external service.

Development builds have two targets:

- Object menu: `object.open` (opens Browse), `object.copy_qualified_name`, `db.refresh_metadata`.
- Grid-cell menu: `edit.copy`, `data.copy_display`, `data.copy_raw`, `data.copy_typed`, `data.inspect_value`, `data.export_scope`.

**Export query SQL…** from a Query-tab cell reruns the Query editor SQL. The same item is disabled on Browse. See [Exports](exports.md).

Menus, the palette, and context menus list implemented commands only. Planned ids stay in the registry. `file.close_tab` (`Mod+W`) is a hidden alias of Blank query.

View → **Context menu** (`view.context_menu`) opens the same menu as `Shift+F10` when an object row or a result cell has focus. Otherwise the reason is "Focus an object or result cell first."

Copy stays in the renderer. See [Query workbench](query-workbench.md#copying-values) and [Inspecting a value](query-workbench.md#inspecting-a-value). Right-clicking column leaves, header cells, or empty areas leaves the platform menu alone.

## Command availability

Commands depend on the focused target, connection state, engine capability, session safety, transaction state, and active operation. An unavailable command provides a short reason when it is useful and safe, for example:

- Connect to a database first.
- Unavailable while this session is busy.
- Unavailable in a safe session.
- This capability is not verified for the connected engine/version.

A disabled button is not a security boundary. The native core rechecks every privileged operation, and database permissions remain authoritative.

## Command palette

`Mod+K` (or View → **Command palette**) opens a modal over registered commands, cached Navigator objects, and installed help titles.

- Typing filters by plain case-insensitive substring. An unavailable command shows its reason and cannot run.
- Selecting a cached object reveals it in the Navigator without re-querying the schema.
- Selecting a help title opens that local help page. The page path is checked natively.
- Opening, filtering, and navigating the palette does not query the database or the network.

See [Keyboard and accessibility](keyboard-accessibility.md) for shortcuts.

## Command reference

Every entry point resolves to one stable command id in the versioned native registry (`crates/core/src/commands.rs`). The delivery gate `scripts/check-documented-commands.py` asserts this page stays in sync with the registry. Accelerators are defaults, never the only path.

`query.run_current` is review-first: reads run directly; a single data-write/schema-change statement opens the review flow; admin, unrecognized, and multi-statement input is refused (see [Schema inspection and safety](schema-safety.md)).

`file.export_scope` and `db.disconnect` share the same native actions as `data.export_scope` and `file.close_session`. Bound accelerators: `Mod+O`, `Mod+Enter`, `Mod+.`, `Mod+Shift+E`, `Mod+T`, `Mod+W`. `Mod+T` / `Mod+W` stay inert while a modal (palette, review dialog, draft-discard, Settings, or Inspect value) is open.

### File

| Command id | Intent | Accelerator | Status |
| --- | --- | --- | --- |
| `file.new_connection` | Start a new connection profile | `Mod+N` | Planned |
| `file.open_sqlite` | Open a local SQLite database file | `Mod+O` | Today |
| `file.close_session` | Close the session | - | Today |
| `file.close_tab` | Blank the one query workspace (hidden File/palette alias of `query.new`) | `Mod+W` | Today |
| `file.export_scope` | Export the Query editor SQL after native classification | `Mod+Shift+E` | Today (disabled on Browse) |
| `app.settings` | Open application settings | - | Today |
| `app.quit` | Quit the application | - | Planned |

### Edit

| Command id | Intent | Accelerator | Status |
| --- | --- | --- | --- |
| `edit.undo` / `edit.redo` | Undo/redo in the focused editor | - | Planned |
| `edit.cut` | Cut the focused editor/value selection | - | Planned |
| `edit.copy` | Copy the focused editor/value/cell selection | - | Today (cell or object name) |
| `edit.paste` | Paste into the focused editor/value field | - | Planned |
| `edit.select_all` | Select all in the focused editor, grid, or page | - | Planned |

### Database

| Command id | Intent | Accelerator | Status |
| --- | --- | --- | --- |
| `db.connect` | Connect using a saved profile (reviewed) | - | Planned |
| `db.disconnect` | Disconnect the active connection/session | - | Today |
| `db.reconnect` | Reconnect explicitly (reviewed; never automatic) | - | Planned |
| `db.test_profile` | Test a draft profile without saving it | - | Planned |
| `db.edit_profile` | Edit a saved profile | - | Planned |
| `db.duplicate_profile` | Duplicate a saved profile | - | Planned |
| `db.remove_profile` | Remove a saved profile (reviewed) | - | Planned |
| `db.refresh_metadata` | Refresh navigator metadata for the focused branch | - | Today |
| `db.connection_info` | Show cached connection/session info | - | Planned |
| `db.request_change_session` | Request leaving safe mode for this session (reviewed) | - | Today |
| `db.leave_change_session` | Return the session to safe (read-only) mode | - | Today |
| `object.open` | Open the selected object | `Enter` | Today |
| `object.copy_qualified_name` | Copy the cached object name without adding a schema prefix | - | Today |
| `object.copy_definition` | Copy the object's native definition | - | Planned |

### Query

| Command id | Intent | Accelerator | Status |
| --- | --- | --- | --- |
| `query.new` | Blank the one query workspace | `Mod+T` | Today |
| `query.run_current` | Run the current native statement (reviewed) | `Mod+Enter` | Today |
| `query.cancel` | Request cancellation in the visible tab when both tabs are busy, otherwise in the only busy tab | `Mod+.` | Today |
| `query.clear_result` | Clear the displayed result | - | Today |
| `activity.clear_history` | Clear the local activity history | - | Today |
| `query.begin` | Begin an explicit transaction (reviewed) | - | Planned |
| `query.commit` | Commit the explicit transaction (reviewed) | - | Planned |
| `query.rollback` | Roll back the explicit transaction | - | Planned |

`activity.clear_history`: the Activity panel and Settings buttons ask "Clear all activity?" first. The Query menu and palette entries clear immediately and show a short status.

### Data

Filter and Sort move focus to the Browse controls. Choose **Apply** to load the results. The menu, palette and toolbar disable paging at the same boundaries.

| Command id | Intent | Accelerator | Status |
| --- | --- | --- | --- |
| `data.browse` | Browse the selected object's rows/documents | - | Today |
| `data.refresh_page` | Refresh the current result page | - | Today |
| `data.filter` | Focus the filter column, or its value if a column is selected | - | Today |
| `data.sort` | Focus the sort column selector | - | Today |
| `data.reset_view` | Reset filter/sort/view state | - | Today |
| `data.next_page` / `data.previous_page` | Move to an available page when idle | - | Today |
| `data.inspect_value` | Inspect the focused cell in a modal | - | Today (this tree; not packaged) |
| `data.copy_display` | Copy the value in display form | - | Today |
| `data.copy_raw` | Copy the value in raw form | - | Today |
| `data.copy_typed` | Copy the value in typed form | - | Today |
| `data.export_scope` | Export the Query editor SQL after native classification | `Mod+Shift+E` | Today (disabled on Browse) |

### View

| Command id | Intent | Accelerator | Status |
| --- | --- | --- | --- |
| `view.command_palette` | Open the local command palette | `Mod+K` | Today |
| `view.focus_cycle` | Cycle keyboard focus across regions | `F6` | Today |
| `view.context_menu` | Open the context menu for the focused object or result cell | `Shift+F10` | Today |
| `view.toggle_navigator` | Show/hide the navigator | - | Planned |
| `view.toggle_inspector` | Show/hide the inspector | - | Planned |
| `view.toggle_activity` | Show/hide the activity view | - | Today |
| `view.find` | Find in the focused editor, result, or tree | `Mod+F` | Planned |
| `view.zoom_in` / `view.zoom_out` / `view.zoom_reset` | Adjust interface zoom | - | Planned |
| `view.reset_layout` | Reset the saved layout | - | Planned |

### Help

| Command id | Intent | Accelerator | Status |
| --- | --- | --- | --- |
| `help.open_local` | Open the installed local help | `F1` | Today |
| `help.shortcuts` | Open the keyboard reference | - | Planned |
| `help.privacy` | Open privacy/network information | - | Planned |
| `help.diagnostics` | Open redacted diagnostics | - | Planned |
| `help.licenses_about` | Show licenses and about | - | Planned |
