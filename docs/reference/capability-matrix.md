# Capability matrix

No capability is universal merely because it has a shared UI label.

Legend: **MVP** planned and release-gated; **Post** post-MVP; **N/A** not applicable; **No** deliberately unsupported; **Dev builds** implemented in the SQLite development build. Check the [release notes](release-artifacts.md#experimental-prereleases) for preview scope.

| Capability | PostgreSQL | MySQL | SQLite | MongoDB |
|---|---:|---:|---:|---:|
| Direct connection / open file | MVP | MVP | Dev builds (native open dialog) | MVP |
| Verified TLS/client certificate | MVP | MVP | N/A | MVP |
| SSH tunnel | Post | Post | N/A | Post |
| Lazy object discovery | MVP | MVP | Dev builds ([Navigator limits](#sqlite-schema-discovery)) | MVP |
| Structure/native definition inspection | MVP | MVP | Dev builds ([Column metadata](#sqlite-schema-discovery)), native definitions planned | MVP where authoritative |
| Table/document browse | MVP | MVP | Dev builds ([Browse limits](#sqlite-result-limits), bound filter/sort, unstable offset) | MVP |
| Native SQL workbench | MVP | MVP | Dev builds ([Query limits](#sqlite-result-limits)) | N/A |
| Blank query / Clear result | MVP | MVP | Dev builds (one workspace; Mod+W alias) | MVP |
| Typed find/aggregation workbench | N/A | N/A | N/A | MVP |
| Operation controls | MVP | MVP, best-effort control path | [SQLite controls](#sqlite-operation-controls) | MVP, bounded cursor/maxTime |
| Explicit transaction UI | MVP | MVP with implicit-commit warnings | MVP | Post |
| Gated user-authored writes | MVP after safety gate | MVP after safety gate | Dev builds (reviewed flow; see below) | Post |
| DDL/native schema operation | MVP after preview/confirm | MVP after preview/confirm | Dev builds (reviewed flow; see below) | Restricted in MVP |
| Visual row/document editing | Post | Post | Post | Post |
| Visual schema designer | Post | Post | Post | Post, engine-native |
| Cell copy (display / raw / typed) | MVP | MVP | Dev builds | MVP |
| Inspect value | MVP | MVP | Dev builds (modal) | MVP |
| CSV and typed NDJSON export | MVP | MVP | Dev builds ([Export scope and formats](#sqlite-export)) | MVP, canonical Extended JSON |
| Browse page / selection / filter export | MVP | MVP | [Planned only](#sqlite-export) | MVP |
| Import | Post | Post | Post | Post |
| Backup/restore | Future, engine-native | Future, engine-native | Future, SQLite API | Future, engine-native |

## SQLite schema discovery

| Navigator metadata | SQLite development build |
|---|---|
| Objects | First 10,000 tables and views in main, ordered by name |
| Reserved names | Exclude the literal prefix `sqlite_` regardless of ASCII case |
| Columns | First 1,024 per object, loaded on demand |
| Object and column names | Nonempty, up to 256 UTF-8 bytes |
| Declared types | Up to 256 UTF-8 bytes, longer types hidden |
| Incomplete metadata | Warn even when all names are omitted |

The object and column limits apply before the name length checks. Skipped names leave gaps. Hiding a type keeps the column visible.

## SQLite operation controls

SQLite development builds use bundled SQLite 3.55.0.

| Control | SQLite development build |
|---|---|
| Manual cancellation | Best effort |
| Busy timeout | 500 ms for lock waits |
| Automatic statement deadline | None |

A query can keep running after 500 ms. The busy timeout limits the time SQLite spends sleeping while it retries a lock. SQLite can also report a lock conflict immediately.

Press **Cancel** (`Mod+.`) to ask 900DB to stop a Query, Browse page, export or reviewed write. Wait for the result. A lock error can still occur, and a write can commit before cancellation takes effect. Check the affected rows before retrying. See [SQLite lock recovery](troubleshooting.md).

## SQLite result limits

| Result | Maximum rows | Estimated size |
|---|---:|---:|
| Browse page | 100 | 512 KiB |
| Query batch | 100 | 512 KiB |
| Query preview | 1,000 | 8 MiB |

These limits use the estimated size of the rows and their framing. Serialized JSON can be larger.

A wide row can fill a page or batch before it reaches the row limit. Browse continues from the last row shown. Query counts each batch toward the preview limit. An exact fit is complete if no more rows exist. Exports follow [separate rules](../user-guide/exports.md).

## SQLite export

| Export property | SQLite development build |
|---|---|
| Source | Current Query editor SQL, even beyond the preview limits |
| Browse page, selection or Browse filter | Unavailable |
| CSV | No header, formula protection enabled |
| NDJSON | One array of tagged values per row, in column order |
| Invalid UTF-8 TEXT | Opaque display marker in both formats |
| TEXT or BLOB | Up to 64 KiB per value, larger values stop the export |

SQLite returns storage classes. The exporter does not infer decimal or timestamp types.

Choose the destination in the native save dialog. The app protects open SQLite databases and workspace files. See [export formats and examples](../user-guide/exports.md#formats).

The schema discovery rules, operation controls, result limits and export properties above have manifests and regression tests. Other capabilities still need verification before stable release.

## SQLite workspace

The rows below are shell features of the SQLite development build. They are not evidence that PostgreSQL, MySQL, or MongoDB run in this tree.

| Shell feature | Status in this tree |
|---|---|
| Installed in-app offline help | Included in the experimental Apple Silicon app. Source builds require `make help-embed` for help. |
| Command palette (`Mod+K`) | Dev builds over the SQLite shell. |
| Target-specific context menus | Dev builds on navigator objects and result cells. |
| Session mode toggle + elevation/leave | Dev builds, SQLite only. |
| Local activity history + clear | Dev builds keep up to 100 saved entries, newest first. Clearing Activity keeps the draft. |
| Settings dialog | Dev builds show the saved Activity count, clear action and local storage details. |
| Draft restore on startup | Dev builds restore one saved draft of up to 64 KiB as text. It never runs automatically. |

Activity and the draft are shared across SQLite files in one local workspace. Saving is best effort. A failed save can leave the previous draft in place. Main window Close and macOS Quit wait for pending edits and offer to keep editing if saving fails. A force quit can still lose edits.

The installed in-app offline help (Help menu → **Open local help**, `F1`) opens the embedded offline documentation package in a separate window. When the package is not embedded the command is disabled with the reason "Help package is not installed."

The command palette (`Mod+K`, View → **Command palette**) lists registered commands (with availability reasons), cached Navigator objects, and installed help titles from local cached state only. Per-engine behavior still follows the connected engine. Today that engine is SQLite.

Target-specific context menus cover two targets. Navigator objects: **Open object**, **Copy object name**, **Refresh metadata**. Result cells: **Copy** / **Copy display value**, **Copy raw value**, **Copy typed value**, **Inspect value**, **Export query SQL…**. They open by right-click or `Shift+F10` / the platform context-menu key. Opening a menu does not query the database. **Export query SQL…** is disabled on the Browse tab; see [Exports](../user-guide/exports.md). Menus and the palette list implemented commands only.

The reviewed write flow is implemented for SQLite: sessions start read-only; the Database menu, the palette, and the status-bar mode toggle can elevate a session (`db.request_change_session`) or return it to safe mode (`db.leave_change_session`), with an operating-system confirmation dialog for elevation. Run is review-first: read queries execute directly; a single data-write/schema-change statement opens a modal review dialog showing the exact statement, engine, classification, destructive warning, autocommit note, and (for destructive statements) a typed primary verb, followed by a second native confirmation dialog; admin, unrecognized, and multi-statement input is refused with nothing executed. Classification, elevation, byte-exact confirmation, and the typed verb are enforced natively (see [Schema inspection and safety](../user-guide/schema-safety.md)).

[Activity](../user-guide/activity-history.md) records the final outcome of each completed Query preview, including a failure after earlier rows arrived. A preview stopped at its size limit can succeed. Saving history and drafts depends on local storage. Saved drafts reopen without running. [Settings](../user-guide/settings.md) shows the entry count and lets you clear the list.
