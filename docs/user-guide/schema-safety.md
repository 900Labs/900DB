# Schema inspection and safety

> **Pre-release SQLite development builds.** The reviewed write flow is real here. Packaged releases, the other engines, and a fuller inspection surface remain planned. A universal drag-and-drop schema designer is outside MVP.

## Inspect

900DB exposes engine-supported structure in development builds for SQLite: tables and views with their columns. The planned MVP surface adds schemas/databases, indexes, keys/constraints, and native definitions where the connected principal may see them. MongoDB validators and sampled field shapes will be clearly distinguished.

## Safe mode is the default

Every connection starts read-only. Read-only is enforced natively (the SQLite connection itself is opened read-only), not just in the interface: a disabled button is a convenience, never a security boundary. The database file's own permissions remain the authority. If the file is not writable, elevation fails and the session stays read-only.

## The reviewed write flow (development builds, SQLite)

Pressing Run never executes a statement directly. The statement is first classified by the native core (never by the interface alone), then one of four things happens:

1. **A read query** (`SELECT`, `VALUES`, or a `WITH` query ending in either form) runs with a bounded, cancellable preview. `EXPLAIN` and `EXPLAIN QUERY PLAN` are available for those same reads. The workbench refuses plans for writes, schema changes, and connection commands in either session mode.
2. **A single data-write or schema-change statement** opens the **review dialog** (below).
3. **Multiple statements in one run** are refused: exactly one native statement per run. The input is never split.
4. **Connection-level or unrecognized statements** (`PRAGMA`, `ATTACH`, transactions, anything the classifier cannot confidently scan) are refused. Nothing is executed. Unknown statements take the strictest barrier.

### The review dialog

The dialog shows:

- the **exact statement text**, byte-for-byte as it will be sent, never trimmed, reformatted, or silently shortened (a destructive statement with an always-true `WHERE` looks harmless only until you read the exact text);
- the **engine** (SQLite) and the **classification** (data write or schema change);
- a **destructive warning** for schema changes, `REPLACE`, `INSERT OR REPLACE`, `UPDATE` or `DELETE` without a top-level `WHERE`, and inserts with any `ON CONFLICT … DO UPDATE` clause;
- a note that the statement runs in **autocommit mode**. This build has no transaction UI, and the number of affected rows is not known in advance.

For destructive statements you must also **type the statement's primary verb** before Confirm unlocks. For an insert that can update a conflicting row, type `INSERT`, even when an earlier conflict clause says `DO NOTHING`. The native core verifies the word again.

Each review belongs to the SQLite session where you pressed Run. If you switch databases or reopen the same file, press Run again to review the draft in the new session.

The **native confirmation dialog** shows the target database path and the exact SQL. Check both before accepting. Canceling either dialog leaves the database and draft untouched.

If the session changes mode while the native write confirmation is open, 900DB refuses the pending write even if the session returns to write mode. Check the current mode and press **Run** to review the statement again. A write canceled while awaiting confirmation or during statement preparation leaves no Activity entry.

After you confirm, you can press **Cancel** (`Mod+.`) while SQLite runs the write. The status bar shows **Write cancellation requested.** while the request is pending. It applies only to this attempt. If the request fails and the write is still running, you can press **Cancel** again.

Wait for the result. SQLite can finish a write or report a lock error before cancellation takes effect. Cancel cannot undo a committed change. Check [Activity](activity-history.md) and the affected rows before trying again. Each retry requires a fresh review and confirmation.

### Enabling write mode

While the session is read-only, the review dialog offers **Enable write mode…**. The first operating-system warning identifies the file by name. Accepting it enables writes for this session. It does not approve a statement. If two files have the same name, check the full path in the separate statement confirmation before proceeding.

- Database → "Request change session" (or the read-only status-bar toggle) asks the native core to reopen the connection read-write; an **operating-system warning dialog** is the confirmation. Elevation never persists: closing the session, disconnecting, or opening a new connection always starts read-only again.
- Database → "Leave change session" (or the read-write status-bar toggle) returns the session to read-only.
- The status bar always shows the live mode (`read-only` / `read-write`) and doubles as the keyboard-reachable toggle.

### After a change

Data writes report the engine's affected-row count. Schema changes report no row count (the engine does not define one for DDL); re-inspect the schema explicitly (Database → Refresh metadata) to observe the result. Errors come from the native core redacted and actionable. They never echo your statement text.

The workbench refuses writes that return result columns, including `INSERT`, `UPDATE`, and `DELETE` with `RETURNING`. After you confirm one of these statements, Activity records a failed attempt and the database keeps its original rows. To make the change, review a write without `RETURNING`. You can then run a separate read to inspect the result.

MySQL DDL may cause implicit commit. PostgreSQL transaction behavior depends on the operation. SQLite has one concurrent writer and many schema changes require table reconstruction. MongoDB collections do not have relational schemas unless a validator defines one. 900DB does not call an action reversible unless the engine-specific evidence proves it.

An export is not a database backup. Use and test the database engine's own backup process before irreversible work.
