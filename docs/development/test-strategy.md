# Test strategy

900DB treats fixtures and observable outcomes as the basis of support claims.

## Layers

| Layer | Purpose | Cadence |
|---|---|---|
| Pure core/unit | Parsers, policy, redaction, values, migrations, format writers | Every pull request |
| Adapter contract | Same capability suite against disposable real engines | Touched engine on PR; full matrix nightly/RC |
| Component/IPC | Renderer states and versioned native boundary | Every pull request |
| Desktop E2E | Install/launch/connect/browse/query/cancel/export/recovery | Critical smoke on PR; full nightly/RC |
| Non-functional | Performance, accessibility, privacy traffic, packages, upgrades, supply chain | Nightly and release candidate |

Mocks may test error branches but do not prove an engine capability.

Run `npm run test:browser` to build the renderer and check its results workspace in headless Chromium. Install the matching browser once with `npx --no-install playwright-core install --only-shell chromium`. The tests serve built assets from disk and supply synthetic responses for native commands. They exercise pointer and keyboard targeting, virtual scrolling, malformed replies and shortcut handling inside dialogs.

The browser suite runs axe-core locally on the opening screen, Query editor and results, command palette, Settings, grid context menu, value inspector, Browse, populated Activity panel and statement review. Any reported violation fails the test. Incomplete checks still need human review.

With Activity open, tests exercise forced colors and reduced motion at 512 × 350 and 256 × 175 CSS pixels and at 1024 × 700 with doubled root text. They check tab visibility, pointer target sizes and keyboard access to the last result cell. Test screen readers and native WebView zoom separately on each target platform.

After `make docs`, run `node --test tests/browser/offline-help.mjs` to open each generated help page in Chromium, follow a local search result and check that the **Filter rows** link brings its heading into view. The native `help_window` suite also checks which origins, paths and section links the desktop window accepts. This check serves files from the built site, blocks external requests and reports script errors.

## Packaged offline SQLite walkthrough

Use a fresh profile on an isolated test machine with no route to the internet. Record the package digest and installation method. Prepare the [sample inventory](../getting-started/first-connection.md) before the test and record its digest.

1. Before installing, check that the capture can detect a local test connection, a DNS lookup and a blocked outbound attempt. Use a separate control process and isolated test services. Keep the controls out of the app results.
2. Start monitoring before installation. Include the app, WebView helpers, resolver requests and blocked attempts. Record any gaps, including when a helper starts or exits. Keep unrelated traffic and private data out of the report.
3. Launch the installed app. Press F1 and check that **Documentation for 900DB** loads from the bundled help. Close help and use the native file picker to open the inventory read-only.
4. Follow [Create a first connection](../getting-started/first-connection.md#browse-two-pages). Check 100 rows starting at ID 1, then 50 starting at ID 101. Compare all three query rows. Save a new CSV with the native dialog and check the reported three rows and 42 bytes against the file, including the final CRLF.
5. Disconnect, quit and keep monitoring through shutdown. Verify that the input digest is unchanged. Repeat the controls and confirm that the capture stayed active.

Fail the check for any unexpected DNS lookup or outbound request, even if it was blocked. Investigate contact with a local resolver separately from a confirmed lookup. Missing coverage leaves the result inconclusive. Process restrictions and periodic socket samples alone cannot prove the [network egress requirement](../reference/network-egress.md).

## Native SQLite write confirmations

Use a stock build with a fresh profile and two disposable copies of the [sample inventory](../getting-started/first-connection.md). Give them the same filename in different directories. Record both paths privately and hash both files. Use the actual file picker and operating-system dialogs. Check the files from a separate read-only SQLite connection while each prompt is open and again after the result.

1. Open one copy. Check **read-only**, request write mode and decline. The mode and both files must stay unchanged. Request it again, check the filename and accept. The session should now show **read-write**.
2. Review `DELETE FROM items;` on the disposable copy. Check the exact SQL, engine, classification, autocommit note and destructive warning. Confirm must stay disabled with an empty or incorrect verb. Type `DELETE` and choose **Confirm**. Check the full path, SQL and warning in the native prompt, then **cancel**. Neither file should change. Activity should have no entry.
3. Review `UPDATE items SET id=2 WHERE id=1;`. Verify the full path and exact statement before accepting. Expect a constraint failure and one failed write in Activity. Compare both files with their original hashes.
4. Start a fresh review for `UPDATE items SET quantity=quantity+1 WHERE id=1;`. Confirm the path and SQL again. Expect one affected row. Only the first item in the selected file should change, from quantity 2 to 3.
5. Review `CREATE INDEX items_qty ON items(quantity);`. Check the destructive warning and typed `CREATE` requirement. Confirm the full path and SQL. Expect a schema change message without a row count. Verify the index in the selected file only.
6. Return to read-only mode, quit and reopen the same copy. Check that the restored draft has not run. Verify all 150 rows in each file, the index, the unchanged second file and the three Activity outcomes in order. Run `PRAGMA integrity_check` on both files from the separate connection.

Stop if the exact target or statement differs. Keep the [review and cancellation checks](../user-guide/schema-safety.md) separate from tests that simulate native approval.

## macOS WebView page zoom

On macOS with a graphical session and the Swift toolchain, run this optional test from the project root.

```sh
npm run build && xcrun swift tests/webkit/zoom.swift
```

The test opens a temporary background panel and loads the built renderer into a nonpersistent WKWebView with synthetic command replies. It sets WebKit page zoom to 100%, 200%, 400% and back to 100% in a 1024 × 700 view. Each step checks the CSS viewport, populated Activity panel, workspace tabs, available panel space and horizontal overflow. In Query and Browse it sends synthetic key events and checks focus and hit testing at the last and first cells of a 100-row, 90-column result.

Expect four PASS lines and a successful exit. A failure or timeout needs investigation. At each scale the test leaves both grids at their last cell, switches tabs, checks the retained tab stop, and sends Ctrl+Home. It requires the first data cell in each grid to receive focus and be visible. Repeat the sequence with real keyboard input in the desktop app. This test does not exercise Tauri shortcuts, real keyboard input or screen-reader speech. Follow the [native accessibility checks](accessibility.md#native-workspace-checks) on each target.

## SQLite cancellation across operations

Run `cargo test --locked -p db900db-desktop --test app_concurrency` with the file-backed SQLite fixtures. The tests pause the next operation on the same connection and deliver a delayed Cancel for its predecessor. Check the returned page IDs, exact CSV bytes, existing destination and sibling files, inserted rows, Activity and supervisor outcomes. Repeat with the matching ID to establish that interruption still works. The suite also covers the save dialog, duplicate IDs, equal IDs on separate sessions and collisions with Query preview IDs.

The native tests also cancel before dispatch and while a job is queued, fill the shared worker pool across sessions and check when a closed session releases its slot. In Chromium, delay the original reply after acknowledging Cancel. Check that the request remains visible in the status bar across tab changes. Deliver both a late success and an interruption in separate runs. A failed cancellation should allow another attempt.

### Slow Browse and export in the desktop app

Create a disposable SQLite file with this view before opening the file in the app.

```sql
CREATE VIEW slow_items AS
WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<3000000)
SELECT count(*) AS total FROM seq;
```

Open the view in Browse. During **Loading page…**, press `Mod+.` and check for the request in the status bar. Expect an interruption or the actual count if the page finished first. Run `SELECT 42` on the same connection.

Repeat with a second object available. Try opening that object during the page read. The first page must retain its Cancel target. Open the second object again after the first stops. In a separate run, clear Activity while the slow page is running. Let the page finish. Its rows should appear without restoring the cleared entry. Refresh and check that the new entry appears.

For the export, put the following SQL in the editor and choose **Export query SQL** with CSV selected.

```sql
WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<1000000)
SELECT i FROM seq;
```

Choose a disposable destination with known contents. After accepting the save dialog, press `Mod+.` while rows are streaming. On interruption, verify the previous bytes, sibling files and temporary file cleanup. On success, check all one million rows. Run `SELECT 43` in the same session. Repeat with larger limits if the work completed too soon. Measure the time to the visible request separately from the time to the final result.

## SQLite workspace persistence

Run `cargo test --locked -p db900db-desktop --test app_workspace` on synthetic SQLite files. Compare the saved rows and ordering before and after reopening the app core. Include 100 and 101 successful entries, clear, a separate draft, 65,536 and 65,537 UTF-8 bytes and failed writes to workspace storage.

Run `python3 scripts/check-sqlite-capabilities.py` to compare the [workspace claims](../reference/capability-matrix.md#sqlite-workspace) with `src-tauri/tests/data/sqlite-workspace.json`. This check runs in `make boundary-public`.

For a desktop check use a disposable app profile. Restart between steps. Compare Activity and the Settings count to the saved entries. Confirm that clearing Activity leaves the draft and that **Blank query** leaves Activity alone. Check an oversized edit and a failed save against the last committed draft. Verify that startup opens no connection, restored SQL stays editable, no result appears and no new entry is created until an explicit run. Use only disposable data for failure injection.

### Native Close and Quit

Use a fresh disposable profile with a known saved draft for each action. Close the main window and, separately on macOS, invoke the application’s native Quit. Try each immediately after editing, before the 500 ms delay expires. Check unchanged text, already saved text, an empty edit, exactly 65,536 UTF-8 bytes and one extra byte. A test that simply exits the process skips the native decision.

Induce a save failure in disposable workspace storage. Check that the warning focuses **Keep editing**, that cancel preserves the entire edit, and that shortening an oversized draft allows a new request to succeed. Test explicit discard separately. Reopen after each completed action and compare the editor with the saved bytes. Check Activity and the source database for unintended execution. Chromium exercises the decision UI with a simulated native request. It cannot verify the AppKit callbacks.

#### Check the macOS app bundle

In a clean checkout, run `make help-embed` and `npm run tauri -- build --bundles app --no-sign` after installing the build dependencies. Check the [app privacy result](releases.md#local-macos-app-privacy) and executable digest before using the release-mode bundle for local testing. Launch a new instance with a disposable home. Before editing, verify that the running executable matches the staged bundle and that its open workspace database is inside that home.

1. Open a synthetic SQLite file through the native picker. Check that the session is read-only and the editor shows the saved draft without results.
2. Enter different text and read it back from the editor. For a rapid trial, confirm the workspace still holds the old text immediately before pressing the window’s Close button or choosing **Quit** from the macOS application menu. Record the time from the edit to the action and to process exit. Repeat with a completed autosave as a control.
3. For a failed save, verify that **Keep editing** has focus. Confirm it preserves the full text, then shorten an oversized edit and try again. In a separate trial, discard the edit and check that the previous saved text remains.
4. After the process exits, inspect the saved draft. Relaunch the same bundle with the same disposable home. Verify that it starts disconnected. Reopen the sample and compare the editor with the expected text and stored UTF-8 bytes. Check that no results appeared, Activity stayed empty and the sample file is byte-identical.

Keep test bundles private. Repeat the rapid Close and Quit trials against the checked executable after a rebuild. `make verify` tests the wrapper and scanner with synthetic inputs, including a stale app, paths spanning read boundaries and a failed scan. The real bundle still requires the separate macOS build above.

An orderly Close or Quit does not establish recovery after a crash, forced exit or system shutdown. Test distribution signing and installation separately.

## SQLite schema discovery

Run `cargo test --locked -p db900db-desktop --test app_discovery` with the bundled engine. Check the last permitted entry and one more for objects and columns. Include multibyte names and declared types at 256 and 257 UTF-8 bytes. Check that `sqliteSales` is visible and `sqlite_sequence` is absent.

Run `python3 scripts/check-sqlite-capabilities.py` to compare the [schema discovery table](../reference/capability-matrix.md#sqlite-schema-discovery) with `src-tauri/tests/data/sqlite-discovery.json`. This check runs in `make boundary-public`.

For a desktop check, open a disposable file containing only a table with a 257-byte name. Look for an incomplete list warning. Compare it with an empty file. In a separate file, expand a table with both ordinary and oversized column names. Open Browse and check the warning and the Filter and Sort choices. Read the omitted column by name in Query and verify the source values remain unchanged.

## SQLite operation controls

Run `python3 scripts/check-sqlite-capabilities.py` to compare the [operation controls table](../reference/capability-matrix.md#sqlite-operation-controls) with `src-tauri/tests/data/sqlite-operation-controls.json`. This check runs in `make boundary-public`. Its negative cases include an unsupported statement deadline.

Run `cargo test --locked -p db900db-desktop --test app_concurrency sqlite_operation_controls_match_the_bundled_engine`. The test checks the linked SQLite version and the busy timeout in both session modes. It interrupts one read, then pauses the same scan for 550 ms without a competing connection. The scan must finish with the expected row and the session must remain usable. This distinguishes the lock wait from a 500 ms statement deadline. Review the execution path for other timers when updating the manifest.

## SQLite result limits

Run `python3 scripts/check-sqlite-capabilities.py` to compare the [result limits table](../reference/capability-matrix.md#sqlite-result-limits) with `src-tauri/tests/data/sqlite-result-limits.json`. This check also runs in `make boundary-public`.

Run `cargo test --locked -p db900db-desktop --test app_browse --test app_query` against the bundled engine. Check exact fits and one extra row or byte. Verify the IDs across page breaks, the final preview size and the signal that more rows exist. Include text that expands when escaped in JSON to distinguish the estimate from the serialized size.

## SQLite lock contention and recovery

Run `cargo test --locked -p db900db-desktop --test app_concurrency --test app_mutation`. Each lock test uses an independent connection to a disposable database. Check the configured 500 ms busy timeout on both read-only and elevated connections. Do not treat it as an elapsed-time guarantee.

- In rollback-journal mode, hold `BEGIN EXCLUSIVE` while a preview tries to read. The timeout case uses SQLite’s usual busy handler. For deterministic Cancel checks, a test callback pauses at an actual lock conflict during preparation or a later pull. Deliver a stale request followed by the matching request. Check the terminal error and Activity. A lock failure after a request to cancel is still a failure. Roll back, check the draft and expired tokens, then run a fresh preview.
- In WAL mode, have another connection start `BEGIN IMMEDIATE` and insert a row after the app reviews a write. Keep that transaction open through the app’s write failure. Compare the rows visible to both connections before and after the other writer commits. Reject reuse of the first approval. Review and confirm again, then check for exactly one new row from the app and matching Activity entries.

Repeat in the desktop app with and without **Cancel** during the wait. Check the visible error, the editor draft, Activity and the database itself. Verify that unlocking after failure triggers no replay. Record the time to the result separately from when the native command receives Cancel.

### Reviewed writes during a lock wait

Repeat the WAL test with a short lock. Use a disposable table with a primary key and choose distinct IDs for the competing writer and the app. After confirming the app’s write, press **Cancel** while the lock is held. Check for **Write cancellation requested.** in the status bar. Release the other writer’s lock before the busy timeout. Run controls without Cancel and with the lock held through the timeout.

Compare the result and Activity with a fresh read from the other connection. A confirmed interruption of this insert should leave only the original and peer rows. A lock error should record `failed`. If the app committed before cancellation took effect, expect `succeeded` and exactly one app row. Check for no automatic retry. Only if the app row is absent, review and confirm the insert again and check for exactly one new row. Run a read on the same session.

The concurrency tests pause inside SQLite during a multi-row insert, at a lock conflict and after a WAL commit. They check the exact rows, Activity and operation state. The browser tests delay native replies to check the pending announcement, retry after a failed Cancel request and isolation from later writes.

## SQLite Query cancellation

In the renderer tests, delay statement review, open a Browse object and delay its column lookup. Press `Mod+.` once with Browse visible. Release the replies and check that only the original Query starts. Repeat with both reads pending and switch tabs to check which request the menu, palette, toolbar and shortcut target. A held shortcut must not cancel the second operation after the first stops. Test actual SQLite interruption separately.

In the desktop app, run this read on a disposable SQLite session. Increase the row count in the query if the result arrives too quickly to press **Cancel**.

```sql
WITH RECURSIVE seq(n) AS (
  VALUES(1) UNION ALL SELECT n + 1 FROM seq WHERE n < 3000000
)
SELECT sum(n) FROM seq;
```

Cancel before the first result arrives. Expect an interruption message, an empty grid and a single cancelled Activity entry if execution began. Run `SELECT 42` on the same connection and check the returned value.

Repeat with the following statement. The first 100 rows fill a batch and the next row satisfies the lookahead. The second pull reaches the slow aggregate.

```sql
WITH RECURSIVE seq(n) AS (
  VALUES(1) UNION ALL SELECT n + 1 FROM seq WHERE n < 101
), slow(i) AS (
  VALUES(1) UNION ALL SELECT i + 1 FROM slow WHERE i < 3000000
)
SELECT n FROM seq UNION ALL SELECT sum(i) FROM slow;
```

Cancel while the second pull is running. The first 100 rows should stay visible. During a slow pull, try expanding a table or changing mode. A busy response should allow a retry once the query stops. Check Activity and run `SELECT 42` again. A successful entry means the query finished before cancellation took effect.

## Canonical workflow fixture

Before connecting, [measure disconnected idle and input](performance-budget.md#measure-disconnected-idle-and-input) in a separate fresh profile. Check CPU and RSS independently. If idle measurements vary, [compare the host time series across launches](performance-budget.md#investigate-native-host-variation).

For each supported engine/version, prove:

1. Connect with valid secure settings; classify DNS/TLS/auth/permission failures.
2. Enumerate permission-visible metadata containing Unicode and quoted identifiers.
3. Browse a 100,000-row/document dataset without full preload or count.
4. Preserve decimal, integer, binary, JSON/BSON, and temporal edge values.
5. Run a valid and invalid native query.
6. Cancel a deliberately slow operation and prove the connection is safe to reuse or discarded.
7. Enforce client safe mode and server least privilege.
8. Export 1,000,000 records. [Measure whole-app memory growth](performance-budget.md#measure-sqlite-export-memory), then test cancellation and partial-file cleanup separately.
9. Reconnect/restart without replay.

### Local Browse checks

Run `cargo test --locked -p db900db-desktop --test app_browse` for real SQLite paging. The wide-row fixture checks all 105 sorted IDs forward and backward, changes filters and sort direction, switches views and exercises a row larger than the page budget. Run `cargo test --locked -p db900db-sqlite --lib browse::tests` for eviction and offset reconstruction. The [100,000-row benchmark](performance-budget.md) checks every row on the ordinary path.

### Damaged SQLite files

Run `cargo test --locked -p db900db-desktop --test app_damaged`. The suite creates a disposable 180-row database and damages closed copies only. It distinguishes a text file (`SQLITE_NOTADB`) from a truncated database (`SQLITE_CORRUPT`) even though both share the [same error label](../reference/troubleshooting.md#sqlite-cannot-read-a-file). A separate copy opens normally and returns a complete first page before SQLite encounters a damaged table page.

Verify that a refused open preserves the working session. Check the failed second Browse page, the failed Query continuation, its retired token and the single failed Query entry in Activity. For CSV and NDJSON, compare the input, prior output, unrelated sibling and directory contents after each failure. Check both absent and existing destinations. Reopen the healthy control and compare all 180 rows and the exact export bytes.

The browser test uses simulated replies to check that a refused file switch retains the earlier grid, a failed page clears stale rows and a subsequent connection waits for an explicit read. In the desktop app also check the incomplete preview message and the actual files after recovery.

### Local export checks

Run `cargo test --locked -p db900db-export` for the streaming writer and `cargo test --locked -p db900db-desktop --test app_export --test app_concurrency` for the native SQLite path. The desktop tests use a save-dialog hook and real files in isolated directories. They verify output bytes, row counts, cancellation state, session reuse and every directory entry after an interrupted export. Check protected destinations in both formats, including another session, workspace storage and companion files. Repeat with a database opened during the export. Verify that a refusal leaves the protected files intact and that normal destinations still work. Run separate checks on each supported filesystem and on a volume with constrained space.

The CSV tests compare the exact bytes from the default encoder and the raw encoder with the same input. A native SQLite export checks embedded newlines, quotes, commas, mixed whitespace and byte order marks, plus negative numbers beside text that looks numeric. The test checks the reported row and byte counts against a single logical record. The NDJSON test compares the decoded values with the original query results.

Run `python3 scripts/check-sqlite-capabilities.py` to check the [SQLite export table](../reference/capability-matrix.md#sqlite-export) against `src-tauri/tests/data/sqlite-export.json`. The gate covers the two matrix links, six properties and the type qualification.

Compare the files for a 1,001-row query and a wide query that crosses the preview byte limit. Check each row in order, the reported counts, duplicate column labels, invalid UTF-8, NULL versus empty text and base64 starting with a plus sign. A 65,536-byte TEXT or BLOB should export. Add one byte to the second row, check that the prior file and its siblings survive and retry explicitly.

Run `node --test tests/browser/results-workspace.mjs` after building the renderer. Keep an older preview visible while editing the SQL. Check that the selected format and current SQL reach the export command. On a filtered Browse page, verify that export stays unavailable. Repeat with real SQLite files in the desktop app to check actual output.

### Native Save and overwrite confirmations

Use an unmodified packaged app, a fresh profile and a private folder containing only disposable test files. Repeat with CSV and NDJSON. Create a new [sample inventory](../getting-started/first-connection.md) for each trial. Record its digest. Prepare an existing report and an unrelated sibling such as `report.csv.part`, both with known contents.

1. Open the sample read-only. Enter `SELECT id, name, quantity FROM items ORDER BY id LIMIT 3;` in Query. Use **Export query SQL** without running a preview. Check the suggested filename and cancel Save. Expect **Export cancelled.** and no new file.
2. Export to a fresh name. Compare all three rows and the reported byte count against the file. Keep this file as the reference for that format.
3. Choose the existing report. Check the name and folder in the native overwrite warning and verify that the report is still intact. Decline replacement. If the Save dialog remains open, cancel that dialog too. Check the cancellation message and the original files.
4. Enter `SELECT zeroblob(4) UNION ALL SELECT zeroblob(65537);`. Confirm replacement of the disposable report. Expect a cell limit error on the second row. The previous report must remain intact.
5. Restore the three-row SQL. For the protection check only, select the open disposable inventory as the destination. Verify its identity before confirming replacement. Expect `[export_protected_destination]` and the original database digest.
6. Start a new export to the report. Confirm replacement and compare the completed file byte for byte with the fresh export. Check the row and byte counts again, then quit and recheck the files.

At each step verify the source, unrelated sibling and all directory entries, including hidden files. Check that no export added an Activity entry or left a temporary file. Record the platform and any dialog differences. Keep scripted picker tests and the separate disk-full check distinct from this evidence.

### Full export destination

Run this check manually on a disposable disk image with a hard size limit. Never fill the system drive or a shared volume. Keep the synthetic SQLite database, workspace and logs on a separate filesystem. Verify the mount, its backing image and the size limit before reserving any space. Stop if any check fails.

Use the [native Save procedure](#native-save-and-overwrite-confirmations) with the unmodified packaged app. Keep the same session open from the failed export through recovery. For an existing destination, verify its name, folder and original contents while the replacement warning is open. Choose **Replace** only for the disposable report.

1. Give the image enough room for the largest complete file. For example, use a 192 MiB image and the [million-row query](#slow-browse-and-export-in-the-desktop-app). Export CSV and typed NDJSON separately. Verify all rows, types and byte counts. Record each file’s digest and move the controls off the image.
2. For each format, test both a new filename and an existing file with known contents. Add an unrelated sibling such as `report.csv.part`. Record every entry in the output folder, including hidden files, and hash the source database.
3. Reserve space elsewhere on the image with a bounded file. Leave about 1 MiB free so streaming can start. Choose **Export query SQL**. Verify that the temporary file received part of the export and exhausted the available space. The alert should read `export write failed [export_io]` without a path or a success message.
4. Before releasing space, compare the directory and all original bytes. A new destination must still be absent. Check for stray temporary files and verify the source digest.
5. Release only the reservation. Check that the error stays visible and the export does not restart. Run `SELECT 42` on the same connection and check the returned value. Verify the directory is unchanged.
6. Restore the million-row SQL. Choose **Export query SQL** again. Require a new Save dialog and, for an existing report, another replacement warning. Compare the reported counts, complete output and sibling with the controls. Quit and recheck the files. In a fresh profile, Activity should contain only the successful `SELECT 42`. Detach the image and verify it is no longer mounted.

On filesystems that keep an open file’s blocks allocated after deletion, a read-only handle can preserve evidence of the failed write. Open it during streaming. After the error, compare the partial bytes with the start of the control and check available space. A separate one-byte write to a disposable probe on the same image should report `ENOSPC` while the image is full. Record that result separately from the app’s error. Close the handle before checking that the space was reclaimed.

Record the app build, filesystem and use of any picker hook. A missing folder, an injected write error and a per-file size limit exercise different failures. The general `[export_io]` label alone cannot establish that the volume was full.

## Security/privacy fixtures

- Credentials and secret variants never enter profile files, logs, errors, history, support bundles, or renderer snapshots.
- Wrong hostname, invalid/expired/untrusted certificates, and plaintext downgrade fail.
- HTML/script URLs, malicious object names/comments, deep documents, huge cells, bidi text, and hostile errors do not execute or exhaust resources.
- The default CSV writer prefixes formula-like text with an apostrophe. Check import behavior separately in each target spreadsheet application.
- Malformed/oversized IPC and unauthorized capability calls are rejected.
- Offline launch/SQLite/help/export emits no unexpected DNS/network traffic.

## Release discipline

Critical E2E tests cannot be quarantined at release. Flaky tests have an owner and expiry; retries cannot turn an unknown result into evidence. Record fixture digests, seeds, environment, and artifacts for failures. An independent reviewer reproduces release-critical acceptance from a clean checkout.

