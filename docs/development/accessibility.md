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

