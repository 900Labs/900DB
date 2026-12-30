# Changelog

All notable changes to 900DB will be documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project intends to use [Semantic Versioning](https://semver.org/) once distributable builds exist. Nothing here is released: all entries describe unreleased development builds of a pre-release project.

## Unreleased

### Added

- [Installation guidance for experimental previews](docs/getting-started/install-and-verify.md#experimental-sqlite-previews), including unsigned macOS download warnings, checksum verification and the source option.

- A [release version check](docs/development/releases.md#package-versions) for npm, Rust and Tauri. The npm macOS package command also checks the full prerelease version, numeric version, build number and executable deployment target.

- An optional macOS WebView page zoom test and a screen-reader checklist for the SQLite workspace.
- A disposable SQLite inventory and a first-run guide covering source setup, paging, a read-only query and CSV export.
- Initial product and architecture specification.
- Public documentation, governance, support, privacy, and security scaffolds.
- Local source archive checks for required build inputs and excluded files.
- A Chromium check for offline help navigation and search. The home page now uses a heading that the navigation script can select.
- Pinned Tauri 2 / Svelte 5 / Rust workspace skeleton, connector contract, operation supervisor, read-only SQLite adapter library, and CSV/NDJSON export encoders.
- Development-build SQLite workbench (unreleased): connect read-only, browse tables/views/columns, bounded typed queries with cancel, spreadsheet-safe CSV and typed NDJSON export through the operating system's save dialog, seven-menu keyboard-accessible shell, command palette (`Mod+K`), navigator/result context menus, and an offline help window embedded from the local documentation build.
- Native session-elevation and mutation gate behind the IPC surface (unreleased): per-session read-write elevation without create-on-typo, byte-exact statement confirmation, single-statement write classification, typed-verb confirmation for destructive statements, and blocking OS confirmation dialogs for elevation and every mutation.
- Native session close: Disconnect and Close Session now close the engine session (elevation dies with it) before the interface resets.
- Reviewed write-mode user flow in development builds (unreleased): Run classifies each statement natively first. Read queries execute directly. A single data-write/schema-change statement opens a modal review dialog (exact statement, engine, classification, destructive warning, autocommit note, typed primary verb for destructive statements) followed by the native confirmation dialog. Admin, unrecognized, and multi-statement input is refused with nothing executed. Database-menu, palette, and status-bar toggle commands elevate a session (`db.request_change_session`) or return it to safe mode (`db.leave_change_session`); the status-bar badge is a keyboard-reachable toggle reflecting the mode the native core reports.

### Security

- The npm build for a local macOS app remaps Rust source paths and checks the finished app for known local path and identity markers. A failed or incomplete check stops the command.

- CSV and NDJSON exports refuse destinations used by open SQLite databases, the local workspace database and their journal, WAL and shared-memory files.

- Updated the JavaScript build, lint and test dependencies and their lockfile.
- CSV export now catches formula-like text after line feeds, vertical tabs, form feeds and mixed Unicode whitespace or byte order marks. It preserves the original whitespace and leaves negative numbers unchanged.
- CSV and NDJSON exports now create a separate temporary file for each operation. Existing `.part` files stay untouched. The writer syncs completed data and checks cancellation before replacing the selected destination.

- Documentation checks now stop on missing tools and read errors. Sensitive-data checks include project fixtures and lockfiles. The fixture runner restricts published ports to loopback and keeps TLS ownership changes inside the container.
- Updated Tauri and its JavaScript API and CLI to 2.13.0. The Linux desktop stack now uses the corrected [GLib bindings](https://rustsec.org/advisories/RUSTSEC-2024-0429.html). The Rust lockfile also includes fixes for [Rustix extended attributes](https://rustsec.org/advisories/RUSTSEC-2026-0486.html) and [Tokio file descriptors](https://rustsec.org/advisories/RUSTSEC-2026-0386.html).
- Updated the desktop build to `serde_json` 1.0.157, `url` 2.5.9 and `cookie` 0.18.3. The JSON update includes a [nesting limit fix](https://rustsec.org/advisories/RUSTSEC-2026-0650.html) for the parser used by the desktop command interface.

### Changed

- Closing the main window or choosing Quit on macOS now waits for pending SQL draft saves. If a save fails, the default choice keeps the editor open.

- SQLite Settings and offline help explain which Activity entries and draft edits survive a restart, what clearing removes and when unsaved text can be lost.
- SQLite now warns when the navigator omits names or declared types, even when no names fit. Browse flags incomplete column choices. Expanding a view preserves its kind. The offline guide explains the schema limits.
- Keyboard navigation in the schema tree now distinguishes dots in table names from dots in column names.
- SQLite export help explains which SQL runs, how CSV and NDJSON represent values and when an export can exceed the preview. Oversized TEXT and BLOB errors now suggest selecting a smaller value.
- SQLite Browse and Query show how wide rows affect page and preview sizes. Offline help lists the row limits and estimated byte limits for pages, batches and previews.
- The capability matrix now distinguishes manual SQLite cancellation from the 500 ms lock wait. There is no automatic statement deadline.
- You can now request cancellation while a reviewed SQLite write runs. The status bar shows the request until the write finishes or the request fails. Activity distinguishes an interrupted statement from a lock failure or a completed write.
- SQLite sessions now use a 500 ms busy timeout instead of the driver's five-second default. When another connection holds a lock, reads and reviewed writes can report the conflict sooner.
- Opening another object during a Browse read keeps the current page available to Cancel. Clearing Activity during that read keeps its statement out of the list even if the page finishes later.
- Cancel can now interrupt a slow SQLite Browse page or streaming export. The status bar shows the request until the operation reports its outcome. If the page or file finished first, the app still reports completion.
- A delayed Cancel for a SQLite Browse page, export or reviewed write can no longer interrupt the next operation on the same connection. The original operation may still finish before Cancel arrives.

- When a Query preview and Browse page overlap, Cancel now targets the visible tab. You can still cancel a lone background query from Browse.
- Cancel can interrupt a slow SQLite Query while the first or a later batch is running. Rows already shown stay visible. A competing schema lookup or mode change may ask you to retry once the query stops.

- SQLite discovery includes tables and views such as `sqliteSales` while keeping the reserved `sqlite_` prefix hidden.
- Links in installed help can open sections on another bundled page.
- Browse paging and Run now share availability rules across controls, menus, the palette and shortcuts. Filter focuses an enabled field.
- Activity records a single outcome when a Query preview ends, including failures on later batches.

- SQLite Browse now continues from the last row shown when wide rows fill a page before 100 rows. A row too large to fit triggers an error with guidance to select fewer columns.

- Ctrl+Home now reaches the first data cell in Query and Browse on macOS after switching tabs with a scrolled result.
- Keyboard focus recovers after opening or disconnecting a database. The Query tab reports completed reads and export outcomes to assistive technology.
- Activity can scroll from the keyboard without hiding the workspace on small screens. At narrow widths the database navigator moves above the workspace.

- Menus and the schema tree use reactive element references to keep keyboard focus working without development console warnings.
- Grid copy and inspection follow the clicked cell in the visible tab. Browse resets the grid on each page. Invalid rows and binary cells show **Unavailable**, and a changed column order stops the query preview.
- Menus and dialogs keep keyboard focus on the active controls. The opening screen supports the skip link and F6. The SQL editor has an accessible name.
- **Copy object name** describes the unqualified name copied from the navigator. Activity refreshes after a successful Browse page and shows its generated SQL.

- The SQLite adapter and workspace store now share [SQLite 3.55.0](https://www.sqlite.org/releaselog/3_55_0.html), up from 3.46.0. The upgrade includes a [fix for opening untrusted databases with a write-ahead log](https://rustsec.org/advisories/RUSTSEC-2026-0459.html).
- SQLite schema lookups no longer take over cancellation of a query or export. Session mode changes keep the database connection and its interrupt handle in sync.
- Local workspace recovery preserves the metadata database together with its SQLite journal, write-ahead log and shared-memory files when present.
- SQLite previews keep fetched rows at the size limit or after a later batch fails. Clearing a result, blanking a query and switching Browse objects discard obsolete replies. Failed column loads leave the schema tree usable.
- SQLite errors now give guidance without repeating SQL, database paths or trigger messages. Credential redaction also covers spaced assignments, quoted keys and values, and URI passwords containing `@`.
- SQLite write reviews are bound to their original session and exact SQL. Reopening or switching databases closes the previous session and clears its pending review. Run from Browse brings the Query workspace into view.
- SQLite Query and Export accept `EXPLAIN` only for supported reads. Reviewed writes with `RETURNING` are refused before changing rows. An insert with any `ON CONFLICT … DO UPDATE` clause requires typing `INSERT` to confirm.
- Custom IPC commands are now permission-gated: the app defines its command ACL at build time, the main window holds exactly the generated per-command grants, and the help window holds no command grants at all.
- Export no longer accepts a renderer-supplied file path: the save dialog runs inside the native command, and cancelling it is reported as a distinct non-error outcome. Export input is classified natively, so only single-statement read-only queries can be exported on any session mode.
- Query, export, and mutation operations now run through the core supervisor (mode, lane, and concurrency rules enforced on the live path), and cancellation drives both the engine interrupt and a cooperative export cancel flag.
- Engine errors on the export path are normalized and redacted by the SQLite adapter before crossing the boundary.
- Help-window navigation accepts app-local origins only (the development origin solely in debug builds) and confines navigable paths to `/help` pages (not the main app shell). Percent-encoded traversal is refused.

- Opening a SQLite file no longer accepts a renderer-supplied path: the native open dialog runs inside the connect command, and cancelling it is a distinct non-error outcome (same shape as export).
- Query results now include engine column names and a truncation flag. The results grid uses those columns, not the selected object's schema. A visible notice appears when the native row/byte ceiling cut the result short.
- Selecting a navigator object prefills a quoted `SELECT` only when the editor is empty or still holds the previous auto-prefill, so a restored draft is not overwritten or persisted over.
- File → Export and Database → Disconnect run the same actions as the existing export and close-session commands. The advertised Open / Run / Cancel / Export accelerators are bound.
- Object discovery is names-only and supervised on the metadata lane. Columns load when a navigator branch is expanded (`describe_object`). Supervisor errors use a redacted Display, not a Debug dump. Offline help no longer emits Edit-on-GitHub links.
- A dedicated Browse tab loads pages of up to 100 rows with adapter-quoted identifiers, bound equality filters, enum sort, and explicitly unstable offset paging. Open object / Data → Browse opens that tab instead of only prefilling SQL.
- The query editor pulls preview rows in 100-row windows up to 1,000 rows or an estimated 8 MiB and does not inject `LIMIT` into user SQL.
- The results grid is virtualized so the live DOM stays within the 3,000-node budget.
- Local query drafts restore on startup and never auto-run. Activity lists the last 100 executed statements. Settings shows the live history count, the 100-entry cap, Clear all activity…, a local-storage sentence, and the draft-restore sentence.
- Blank query (`Mod+T` / `Mod+W`) clears the one query workspace (discard confirm if the editor has text). Close tab is a hidden alias. Clear result clears the grid only.
- Query preview paints the first 100-row batch as soon as it arrives, then appends later batches. Status shows Loading more… while the pull continues.
- Result cells copy as display, raw, or typed text. Raw binary is refused. Raw and typed copies stop at 64 KiB.
- Inspect value opens a renderer modal for the focused cell (Data menu, grid context menu, command palette). No new IPC. Present in this working tree; not a packaged feature.
- Long result cells show the first 160 Unicode code points followed by an ellipsis. Hover keeps row height fixed. Inspect and copy use the original value. Grid rendering follows the viewport as it resizes or scrolls. Short workspaces scroll to keep results reachable.
- The query editor and the main workspace show a 2px `:focus-visible` ring.
- The start screen names Mod+O and the Query empty state names Mod+Enter. Editing or clearing a restored draft, running it, or completing its export dismisses the restored notice. Canceling the save dialog keeps the notice for an untouched draft.

### Not yet implemented

- Saved connection profiles and a preferences editor beyond the current Settings dialog (activity, storage sentence, draft sentence).
- Session/profile recovery across launches (the query draft restores; connections do not).
- PostgreSQL, MySQL, and MongoDB adapters.
- Packaged installers, a supported OS/hardware matrix, and **physical** qualification-hardware evidence. Assumed/simulated profiles exist for planning only. This development machine is not that evidence.
- Browse page, selection, or filter export. Export query SQL is disabled on the Browse tab.
