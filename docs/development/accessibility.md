# Accessibility engineering standard

900DB targets WCAG 2.2 AA and native platform accessibility APIs through correct web semantics.

## Required patterns

- Object navigation follows the WAI-ARIA tree pattern with focus/selection distinction, hierarchy, expansion, and type-ahead.
- Interactive results follow the grid pattern with correct logical row/column indices under virtualization.
- Read-only data uses simpler table semantics where possible.
- Modal dialogs name/describe themselves, contain focus, support safe dismissal, and return focus to the invoker.
- Asynchronous query/export/connection state uses concise live announcements without announcing each row.

## Test matrix

- Keyboard-only completion of add connection, tree browse, query, export, and recovery.
- VoiceOver on macOS, NVDA on Windows, and Orca on supported Linux where practical.
- 200% text zoom and effective 400% reflow checks.
- Forced colors/high contrast, dark/light, reduced motion.
- 1024×700 core workflows without global horizontal scroll.
- Automated accessibility scan with zero serious/critical findings on every critical screen, followed by manual review.
- Pseudo-localization, RTL chrome, LTR SQL/JSON, and bidi-isolated dynamic database values.

No automated tool alone establishes conformance. Release evidence names the screen, platform, assistive technology, result, reviewer, and date.

## Native workspace checks

Use a disposable profile and the [sample inventory](../getting-started/first-connection.md). Keep the session read-only. Record the build, OS, reader, WebView and starting zoom. Restore the original reader and zoom settings afterward.

1. With the platform screen reader running, tab to **Open SQLite Database**. Open the picker and cancel. Check that focus returns to the opener. Reopen it and select the sample.
2. Use F6 to reach the object tree. Listen for **items** and its state. Press Enter and check the Browse grid name, headers, first cell and movement between rows.
3. Focus the SQL editor and run the three-row sample query with Command+Enter on macOS or Ctrl+Enter on Windows and Linux. Listen for a single completion message with the count while focus stays in the editor. Check the result grid name and cell values separately. Record what you heard separately from what the accessibility tree exposed.
4. Open the command palette and dismiss it with Escape. Check focus returns to the previous control. Use a disposable table wide and tall enough to scroll in both directions. Open the same rows in Query and Browse. In each grid press Ctrl+End and leave the last data cell focused. Switch tabs and tab back into each grid. Confirm that the last cell still has focus, then press Ctrl+Home once. Check that the first data cell has focus and is visible in each grid.
5. Where page zoom is available, repeat at 200% and 400% with Activity open. Check that the tabs, focused cells and controls remain reachable without horizontal scrolling of the whole window. Record unavailable zoom controls explicitly. Test text scaling separately.

The [macOS WebView test](test-strategy.md#macos-webview-page-zoom) checks page layout in an isolated WebView. A passing run leaves the native keyboard and spoken checks above open.
