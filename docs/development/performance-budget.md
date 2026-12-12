# Performance budget

“Runs on old machines” is a release gate, not a marketing adjective.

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
| Default browse page | 100 rows; never over 1,000 visible page rows |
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

