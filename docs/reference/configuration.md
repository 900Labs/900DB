# Configuration reference

> **Pre-release.** Settings today is a small dialog. Most keys below are planned.

## Settings today (development builds)

File → **Settings…** (or the command palette) opens a local-only dialog. Opening it does not connect and does not check for updates. Three sections:

- **Activity:** count of saved entries, the 100-entry limit and **Clear all activity…**. Clearing Activity keeps your draft.
- **Storage:** "Drafts and Activity can contain SQL. Exports go to the folder you choose."
- **Drafts:** the shared draft, automatic restore without execution and when unsaved edits can be lost. See [SQLite workspace limits](capability-matrix.md#sqlite-workspace).

There is no theme, locale, low-resource, TLS, or connection-profile editor in this dialog. SQLite uses a fixed 500 ms busy timeout for lock waits. Settings has no statement timer. See [SQLite controls](capability-matrix.md#sqlite-operation-controls).

The [SQLite result limits](capability-matrix.md#sqlite-result-limits) are fixed in this build. Each Browse page and Query batch holds up to 100 rows or an estimated 512 KiB. A Query preview can span multiple batches, up to 1,000 rows or an estimated 8 MiB.

## Planned configuration

Later configuration is expected to split into:

- App preferences: theme, locale, reduced motion, low-resource mode, history policy, and local help preference.
- Connection metadata: engine, endpoint, default namespace, TLS policy, timeouts, and read-only intent.
- Credential references: opaque identifiers resolved only by the native core.
- Recoverable drafts/session state: local and explicitly marked not executed after restore.

The project will not accept arbitrary driver paths, dynamic native libraries, shell commands, or executable plugin configuration in MVP.

## Proposed resource defaults

- Bounded two-batch IPC channel; individual batch no more than 100–200 rows and a defined byte ceiling.
- Global operation concurrency no greater than the lesser of four and the logical CPU count.
- Short connection and busy/lock timeouts with explicit user retry.
- Low-resource mode: 50-row page, no speculative prefetch, reduced cache/concurrency/editor work.

Every setting needs a safe default, input validation, migration behavior, and reset path. Settings that weaken TLS or enable writes require stronger labeling and are profile/session-scoped, not global accidents.
