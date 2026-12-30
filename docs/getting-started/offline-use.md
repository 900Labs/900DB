# Offline and low-bandwidth use

900DB is designed to work without a 900DB service.

## Available offline

- Opening and querying a local SQLite file.
- Restoring the local query draft without executing it.
- Viewing up to 100 saved [Activity](../user-guide/activity-history.md) entries and clearing the list.
- Settings as it exists today: activity count/cap/clear, a local-storage sentence, and the draft sentence. There is no theme, locale, or low-resource editor.
- Viewing installed help in the preview app or after `make help-embed` in a source build. The package includes [keyboard shortcuts](../user-guide/keyboard-accessibility.md) and [data handling](../reference/data-handling.md).

A remote database naturally requires a route to that database. “Offline” does not mean remote data is cached or available without the server.

## No hidden retry or replay

When a remote connection is lost, 900DB will preserve tabs and drafts, mark results stale, and wait for user action or an explicitly configured reconnect. It will never queue or replay a query, mutation, schema change, import, or export after reconnect.

## Offline help package

The documentation ships as a static offline site built from the tracked `docs/` tree with a pinned, hash-locked toolchain (`make docs`). After the strict build, an automated verification (`scripts/verify-offline-docs.py`, re-runnable via `make docs-verify`) fails the build if any page references a remote script, stylesheet, font, image, or any other asset outside the package; search works from a bundled local index, not a search service. Building the package requires the pinned toolchain setup only; the build itself performs no network access.

Opening this offline help inside the 900DB application works in development builds: `make help-embed` builds the package and embeds it into the application assets, and the `help.open_local` command (Help menu → "Open local help", `F1`) opens it in a separate application window that loads only those bundled local assets. Within help, a link such as [Filter rows](../user-guide/browse-data.md#filter-rows) opens the relevant section. The window blocks external navigation. When the package is not embedded, the command is disabled with the reason "Help package is not installed." The experimental Apple Silicon app includes offline help and local search.

## Online actions

External documentation and future update checks are user-initiated and visibly marked. Core help has no remote scripts, fonts, trackers, or required CDN assets.

See the [network egress ledger](../reference/network-egress.md).

