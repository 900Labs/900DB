# Performance budget

For [experimental prereleases](releases.md#experimental-prereleases), measure on available machines and report the build, OS, processor, memory, storage and test conditions. Record missed budgets and untested hardware explicitly. Development and previews can continue while older machines are unavailable.

Stable releases and hardware support claims require measurements on the physical qualification targets below.

## Qualification profile

Before any support claim, record the exact **physical** machine. Planning uses the assumed classes in [system requirements](../getting-started/system-requirements.md). Those classes are not measured evidence. Target class: x64 dual-core around 1.6 GHz, 4 GiB RAM (Windows/Linux), integrated graphics, 1024×768 or 1366×768 display, and both SSD/HDD-class storage where practical. Tests use release builds and synthetic local fixtures.

## Initial budgets

These are targets to validate during M0; lowering them requires an explicit decision and public wording change.

| Metric | Target |
|---|---|
| Cold launch p95 over 10 runs | ≤5 s SSD; ≤8 s HDD |
| Idle after 60 s, no connection | ≤180 MiB RSS; ≤1% mean CPU |
| SQLite 100k fixture: schema/tree | ≤1.5 s |
| SQLite first 100 rows p95 | ≤2 s |
| Next local page p95 | ≤300 ms |
| 1M-row export memory growth | ≤80 MiB over idle |
| Cancel response in local UI | ≤2 s to visible request; terminal state remains honest |
| Live grid DOM nodes | ≤3,000 |
| SQLite Browse page | Up to 100 rows or an estimated 512 KiB |
| Compressed app payload | target ≤30 MiB excluding optional offline WebView runtime |
| Regression | p95 no worse than 10% without approved exception |

Network/server execution time is separated from client connect, decode, IPC, and render time.

## Reproduce the SQLite Browse benchmark

From a development checkout on macOS or Linux with the project dependencies installed, build the release-mode native worker and the production renderer. Install the matching Chromium headless shell once.

```sh
cargo build --locked --release -p db900db-desktop --example browse_bench
npm run build
npx --no-install playwright-core install --only-shell chromium
mkdir -p target/browse-bench
node scripts/benchmark-browse.mjs > target/browse-bench/baseline.json
```

The script creates a temporary 100,000-row SQLite file. Chromium drives the Browse controls, and a local test transport calls the native SQLite implementation. The default run takes 40 samples each for page 1, page 2 and repeat visits to page 1,000. It also records the first arrival at the deep page. Each visit checks the returned IDs, page size, visible first cell and grid node count.

The JSON report includes raw timings and nearest-rank p95. Compare native command latency, time to a hit-testable row, and time after two animation frames as separate measurements. The worker and Chromium use fresh processes for each run. File creation can warm the OS cache. Resident memory is sampled for the native worker and Chromium process tree. Summing browser-process RSS can count shared pages more than once.

Save the report alongside the machine, build and run conditions when comparing changes. The hardware qualification gates require measurements on their specified targets.

### Attribute Browse memory growth

After building the benchmark above, run the comparisons one at a time from the repository root on macOS with the command-line developer tools and a graphical session. Use a new report filename for each repeat. Each run starts fresh processes and creates an identical, disposable 100,000-row SQLite file.

```sh
xcrun swiftc -O scripts/browse-webview-host.swift -o target/browse-bench/browse-webview-host
node scripts/compare-browse-rss.mjs --arm chromium-binding --collect-chromium-gc > target/browse-bench/binding.json
node scripts/compare-browse-rss.mjs --arm chromium-text --collect-chromium-gc > target/browse-bench/text.json
node scripts/compare-browse-rss.mjs --arm chromium-http --collect-chromium-gc > target/browse-bench/chromium-http.json
node scripts/compare-browse-rss.mjs --arm webkit-http --wk-host target/browse-bench/browse-webview-host > target/browse-bench/webkit-http.json
node scripts/compare-browse-rss.mjs --arm chromium-http --device-scale-factor 2 --collect-chromium-gc > target/browse-bench/chromium-http-dpr2.json
node scripts/compare-browse-rss.mjs --arm chromium-http-payload --device-scale-factor 2 --collect-chromium-gc > target/browse-bench/chromium-http-payload-dpr2.json
node scripts/compare-browse-rss.mjs --arm webkit-http-payload --wk-host target/browse-bench/browse-webview-host > target/browse-bench/webkit-http-payload.json
node scripts/browse-payload-control.mjs --transport object --chromium-diagnostics > target/browse-bench/payload-object.json
node scripts/browse-payload-control.mjs --transport text --chromium-diagnostics > target/browse-bench/payload-text.json
```

The binding arms compare Playwright's structured object transfer with JSON text parsed in the page. The HTTP arms share the same loopback JSON and control routes. Each fixed-document control decodes and discards real Browse replies in the same page sequence. The shared verifier still checks every row ID. The controls can finish faster because they skip the production view updates.

The viewport is 1024 × 700 CSS pixels. WKWebView runs in a visible window at the display's device pixel ratio. Chromium renders headlessly and defaults to DPR 1. The Chromium DPR 2 runs test sensitivity to pixel density and align with WKWebView reports that record DPR 2.

Compare RSS changes from the connected baseline to the sampled peak and the ten-second idle endpoint. Inspect the content process, host, helpers, Node driver, and native worker separately. Process RSS sums can count shared pages more than once. The reports record the WKWebView helper PIDs the host identifies and macOS physical footprint where available at checkpoints. Forced Chromium garbage collection and its before-and-after snapshots follow the primary observation window. These runs exercise a development harness. Packaged Tauri IPC and hardware qualification require their own measurements.

## Measure disconnected idle and input

Use a fresh profile and a visible packaged release build. Record the OS, app revision, window dimensions and display scale. Keep the app in front and avoid concurrent builds. Repeat with a fresh process and profile. Alternate the order when comparing builds.

1. Identify the host and its WebView helpers as in the [export procedure](#measure-sqlite-export-memory). Sample each process at the same intervals and check that its identity stays the same. Record the actual sample gaps. Exclude test tools.
2. Once the main window and helpers are ready, leave the app disconnected and untouched for 60 seconds. Report the median of the summed RSS readings over the final two seconds. Compare with 180 MiB. Report each process separately too. Shared pages can count more than once.
3. For the same minute, add the changes in user and system CPU time for all those processes. Convert the counters to seconds, divide by elapsed seconds and multiply by 100. One fully occupied core is 100%. Compare the mean with 1%.
4. To investigate a footprint peak, use a separate phase for each action. Before using accessibility automation, open the command palette with the keyboard. Leave the search field focused, then dismiss the palette. In a fresh session, inspect the disconnected window, open a disposable database, focus the SQL editor, type a query, open Save and cancel. Hold each state for at least five seconds.
5. For each phase record peak and final readings, including the GPU process where available. Check whether a rise starts before Save, persists while a field has focus or falls after focus moves. Verify cancellation, unchanged source data, empty Activity and no output files.

Keep physical footprint separate from RSS. A helper's footprint alone cannot identify a graphics allocation. A diagnostic build with a single input can test whether focus reproduces a peak. Keep these controls separate from the stock app's budget results.

The packaged app caches up to 500 page titles and local paths for the command palette at build time. The main window can open the palette without loading the full search index. The help window keeps the full index for offline search. The development server still checks for installed help at startup.

### Investigate native host variation

Keep a time series for each process. Compare the first two seconds with the final two and inspect abrupt changes in between. Record the time from launch to the first sample, the executable digest, launch order and whether the same installed copy was reused. Run each comparison with a new profile. A fresh profile and a freshly built executable test different effects.

For macOS diagnostics, compare host RSS against the internal, external, reusable and compressed memory counters from the same task. Record physical footprint separately. Check the accounting on the OS under test using a disposable process that reads a known file mapping and writes the same number of anonymous pages. A drop in RSS alone does not establish that the app freed private allocations. Region statistics can include shared backing beyond the process working set.

Use one monotonic time base for all samplers. Check the clock offset before and after the run. Cross-check process identity and RSS, and compare measurements immediately before and after a change. Retain numeric summaries without mapping names, addresses or memory contents. Repeat the visible, untouched minute before judging the idle target. Report short or background diagnostics separately.

## Measure SQLite export memory

Use an unmodified packaged release build with a fresh profile and a disposable [sample inventory](../getting-started/first-connection.md). Export the [million-row query](test-strategy.md#slow-browse-and-export-in-the-desktop-app) through **Export query SQL** and the native Save panel. Give each file a new name. Skip the preview.

1. Identify the app process and the WebView helpers it owns. On macOS, include WebContent, GPU and Networking. Recheck ownership around each export. If a process disappears or changes, repeat the run with verified attribution. Keep the driver, sampler and unrelated browser processes out of the totals.
2. Sample resident memory often enough to observe several writes to each temporary file. Aim for 10 ms between samples and record actual gaps. Sum the processes at each sample before finding the peak. Summing separate process peaks can overstate simultaneous use. Shared pages can also count more than once.
3. Record idle RSS after 60 seconds with no connection. Open the inventory read-only and record a second baseline after 10 seconds. Use the median of the final two seconds for each baseline. Keep the same baselines across repeated exports.
4. Export CSV, NDJSON, NDJSON and CSV in that order. Repeat in a fresh session with the formats reversed. Measure from editor and format setup through 10 seconds after each result. Also record the peak while the temporary file contains data and the final idle level after 60 seconds.
5. Compare peak RSS growth with the 80 MiB target. Report both the change from disconnected idle and the change from connected idle. Record absolute peak and idle RSS as well. If the OS provides a separate physical footprint counter, report it alongside RSS. Keep the metrics separate.
6. Repeat the same preparation and cancel Save before writing. Compare this control with the export peaks to help distinguish UI costs from streaming. For every completed export, compare all one million rows, types and byte counts with an independently generated file. Check the source digest, Activity and output folder after each run and after quitting. Cancelled saves should leave no file.

The writer allocation test covers part of the workload. Qualification requires whole-app evidence on the physical target. Sampled peaks can miss short spikes.

## Design consequences

- System WebView rather than bundled Chromium.
- One main window and bounded concurrency.
- Lazy object expansion and bounded LRU metadata cache.
- Virtualized result/document views.
- No automatic count, full-table preload, indexer, or speculative prefetch.
- Streaming export and bounded batch IPC.
- No Monaco editor or heavy component suite without a measured exception.

## Low-resource mode

Low-resource mode uses a 50-row initial page, no speculative prefetch, lower cache/concurrency budgets, reduced live linting/completion, and non-essential animation disabled. It preserves correctness, accessibility, cancel/recovery controls, and every safety warning.

Performance-affecting pull requests publish before/after benchmark evidence. Baselines expire after relevant runtime/driver changes or 90 days.

