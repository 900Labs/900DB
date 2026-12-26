# Architecture

## Decision summary

900DB is planned as a Tauri 2 desktop application with a Svelte 5/TypeScript/Vite renderer and a Rust native core. It has no hosted backend. The intended adapters are PostgreSQL, MySQL, SQLite, and MongoDB. This tree has the SQLite adapter only.

```text
Svelte renderer (untrusted presentation)
  └─ small, versioned, schema-validated Tauri IPC
      └─ Rust desktop boundary / operation supervisor
          ├─ policy: safe mode, permissions, limits, redaction
          ├─ PostgreSQL adapter → user-selected PostgreSQL endpoint
          ├─ MySQL adapter     → user-selected MySQL endpoint
          ├─ SQLite adapter    → user-selected local file
          ├─ MongoDB adapter   → user-selected MongoDB endpoint
          ├─ local metadata store → OS app-data directory
          ├─ secret resolver       → OS credential store
          └─ streaming exporter    → user-selected local file
```

## Repository boundaries (development tree)

```text
src/                          Svelte 5 / TypeScript renderer
src-tauri/                    Tauri commands, capabilities, window lifecycle
crates/core/                  domain policy, command registry, operation supervisor
crates/connectors/            shared adapter traits and wire values
crates/sqlite/                SQLite-native adapter (the only engine crate today)
crates/meta/                  local metadata store (preferences, draft, history)
crates/secrets/               OS credential-store spike (not wired into the app)
crates/export/                streaming format writers
fixtures/                     synthetic database fixtures
```

PostgreSQL, MySQL, and MongoDB adapter crates are **not** present. M2 is not authorized. The older `apps/desktop` / `crates/connector-*` map was a planning sketch and is not the source tree.

## Renderer boundary

The renderer handles view state and user interaction. It does not own drivers, raw credentials, unrestricted network or filesystem access, shell execution, native library loading, or arbitrary process control. Database values and metadata are untrusted strings/typed values, never HTML. After this tree, **Inspect value** is a renderer modal over a focused cell (shared copy helpers, no new IPC). A docked inspector is later work.

Tauri capabilities expose only named application commands. Remote navigation, popups, inline scripts, broad filesystem scopes, and renderer-initiated arbitrary sockets are disabled.

### Native window shutdown

Only the main window registers `watch_draft_shutdown` before loading its draft. The native shell defers a main-window Close or macOS Quit and sends a request number on that channel. Repeated requests share one decision, with Quit taking precedence. The renderer pauses editing, waits for the current save and flushes the latest edit. A failed save needs an explicit discard to proceed. `resolve_draft_shutdown` can answer only the current native request. Help has neither grant.

On macOS an AppKit delegate method defers Quit until the shell replies to the original request. Canceling keeps the editor open. The build compiles this small Objective-C source using the existing C toolchain. The shell checks that the method is absent before adding it. If the guard cannot be installed, setup stops before editing is available. The normal window-close handler remains separate. These checks cover orderly shutdown with a responsive editor. They cannot protect unsaved changes during a crash or force quit.

## Operations and backpressure

The core supervisor tracks operation IDs, generations, lanes, cancellation requests and terminal states. In the SQLite query editor, `start_query` returns a bounded batch. Each `next_batch` requires the previous reply's single-use `next_token` for the same session. It re-executes the SQL and skips delivered rows. This provides no snapshot guarantee if the data or row order changes. `execute_query` remains a one-shot read. Generated Browse pages use a separate command, `browse_page`.

SQLite Browse stops at 100 rows or an estimated 512 KiB. Each session remembers up to 64 page offsets for one generated query and its bound values. The next offset advances by the number of rows delivered. To revisit an older page, the adapter reconstructs missing boundaries in one scan, discarding earlier rows. A row too large to fit by itself causes a resource error. The pager retains no earlier result rows or live SQLite cursor. Each read can see changes made since the last page.

The native core limits each preview batch to 100 rows and an estimated 512 KiB. It counts the adapter's envelope estimates toward a preview limit of 1,000 rows or an estimated 8 MiB. Each batch adds 32 bytes of framing, 32 bytes per row and each cell's estimated cost. JSON escaping can increase the serialized size. These estimates do not cap process memory. `truncated` indicates that the engine found more rows. A null `next_token` ends the pull even when `truncated` is true. An exact fit can be complete. Empty batches never advance a preview.

A Query preview produces at most one Activity entry. The core waits for the final native batch, an error or confirmed cancellation. It retains a column signature to reject incompatible rows after a schema change. Query previews and Browse pages capture the Activity generation before dispatch. Clearing Activity advances it. The core checks that generation under the history lock so an older job cannot repopulate the list. An abandoned continuation adds no entry. Saving a history entry is best effort.

SQLite discovery sends table and view names and kinds first. The desktop core requests columns for a single object on demand. The adapter limits candidates and checks for one extra entry before reporting completeness. Object and column metadata carry separate omission flags. The navigator and Browse explain missing details without changing the SQL projection. These bounds cover metadata delivered to the renderer. SQLite can still read and sort a larger catalog internally.

The renderer accepts progress, failures and completion only for the current request. Clearing or blanking the editor's result stops further pulls. Browse pages, object descriptions and schema discovery also discard replies superseded by a newer request or session change. The user can change objects during a column lookup. Once a page has been dispatched, Browse keeps its cancellation target until the request settles.

Interactive concurrency is globally capped and normally limited to one active operation per connection/session. Exports bypass renderer row materialization and stream from adapter to a temporary file. Open-database and export destinations are chosen in native OS dialogs; the renderer does not transmit filesystem paths.

The native core checks CSV and NDJSON destinations against open SQLite connections, the configured workspace database and their journal, WAL and shared-memory paths. It checks before creating the temporary file and again after syncing. A lock serializes the final check and rename with opening and registering database files in this app instance. The lock is released during streaming.

Each native export exclusively creates a randomized temporary file beside the destination. On Unix, access starts at owner read/write or more restrictive permissions. Before publication the writer flushes its buffer, calls `sync_all`, compares the temporary directory entry with the open file and checks the cancellation flag again. It publishes with a same-directory rename. A cancellation observed before publication aborts the export. A successful rename determines completion even if a cancellation request arrives later.

The writer checks file identity before cleanup and leaves an unrecognized entry alone. This assumes a trusted destination directory. The checks cannot prevent another process from changing the directory between a check and the filesystem operation. The writer does not sync the parent directory or guarantee recovery after power loss.

The SQLite session tracks interactive work and schema lookups separately. The Query editor sends a new per-session preview ID with every statement review. For a read, the core reserves that ID for a single start. Cancel can retire the reservation before the first pull is admitted. A newer review supersedes the unused reservation. The ID grants no write permission. A matching Cancel can retire a pending continuation or set the running batch’s cancellation flag. The core interrupts SQLite only while that batch owns the connection. A metadata lookup cannot replace the cancellation target.

Query preview pulls, Browse pages, query exports and reviewed writes run on blocking workers so the WebView can deliver Cancel during SQLite work. Before dispatch, each job reserves its session’s interactive lane and a slot in the same pool. The pool uses the supervisor limit of up to four jobs across sessions. A slot stays occupied until the queued job drops or the worker exits, even if the session closes sooner.

Schema lookups and mode changes can report a busy connection while a worker is active. The reverse also applies. If a valid preview continuation cannot start because the session or worker pool is busy, the core retires it and records a failed preview. The editor keeps the delivered rows until the user clears or replaces them.

Each `browse_page`, `export_query` and `execute_mutation` call carries a fresh `requestId` from one increasing sequence in the renderer. The native session remembers the highest ID it has accepted, even when later validation fails. It refuses zero, repeated or decreasing IDs and values above the largest JavaScript safe integer. A write still needs its separate session-bound review and native confirmation.

Cancel can reach the native handler before an asynchronous command starts. Each session remembers up to eight distinct future request IDs without advancing the sequence. A matching Browse, export or reviewed write request stops before dispatch. A valid write attempt consumes its single-use review even if Cancel arrived early or the pool is full. Accepting a request retires all pending cancellations up to that ID. A full list rejects a new entry so the user can retry. Closing the session clears the list.

The `cancel_operation` command requires the session and exactly one of `previewId` for Query or `requestId` for the other three commands. The two sets of IDs are independent. The core interrupts SQLite only when the matching operation owns the connection. Export reserves its operation before opening the save dialog. If a matching cancellation arrives during the dialog, the core checks it before starting file work. A completed rename or commit remains successful even if a cancellation request arrives late.

The native core publishes a mode change together with its replacement connection. Each operation takes its interrupt handle from the connection it actually uses. The write worker checks cancellation before and after the native confirmation dialog. It holds no session lock while the dialog is open. A pending write must still have the same write-mode approval when it reaches SQLite. The adapter checks for cancellation after preparation and before starting execution. Once a statement starts, interruption is best effort.

Activity records the SQLite outcome for each attempted write. An interruption records `cancelled`, a lock error records `failed` and a successful commit records `succeeded`. Cancelling before the statement runs leaves no entry. Clearing Activity while a write is pending suppresses its later entry.

## Engine boundary

900DB shares concepts such as profiles, objects, result batches, errors, operations, and exports. It does not expose a fake universal SQL dialect or ORM. Each adapter publishes negotiated capabilities after connection and owns identifier quoting, metadata SQL, cancellation, transaction state, native type mapping, and generated operations.

## Local storage

The app metadata database is separate from every user database. In this tree it stores preferences, a single query draft, and a capped executed-statement history. Atomic writes, migrations, corruption recovery, backup-before-migration, and downgrade behavior are tested. It does not store connection profiles. The draft and the last 100 saved Activity entries belong to the workspace across database connections. The renderer waits 500 ms after an edit before requesting a draft save. The native store refuses drafts over 65,536 UTF-8 bytes and keeps the previous text. History eviction and append share a transaction. Clearing history does not alter the draft.

When SQLite companion files exist, startup inspects a temporary copy first. This lets SQLite process any pending journal or WAL without changing the original files during the check. For a corrupt store or an invalid migration sequence, the core closes its handles and preserves the metadata database and its companion files under a shared name in `recovery/` before creating a fresh store. A newer schema still blocks a downgrade. See [local state recovery](../reference/troubleshooting.md#missing-draft-or-activity-history).

Recovery assumes exclusive use of the app data directory. Startup is serialized within one process. It compares the live files with the archive before removal and refuses to create a fresh database beside leftover companion files. These checks do not lock out other processes.

The OS credential-store crate is not wired. This build does not persist credentials. The intended model is opaque OS-store references, with a prompt rather than plaintext if a secure store is unusable.

## No separate worker process in MVP

MVP has no local HTTP server and no process per connection. A framed-stdio worker may be introduced post-MVP for isolated large jobs or future extensions after a threat/performance review.

See [ADR-0001](adr/0001-desktop-stack.md), the [adapter contract](adapter-contract.md), and [security architecture](security.md).

