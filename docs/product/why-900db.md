# Why 900DB

Database work should not require a subscription, a hosted account, reliable broadband, or a modern workstation.

900DB is planned as a local-first workbench for four database families: PostgreSQL, MySQL, SQLite, and MongoDB. Today the repository has a pre-release SQLite development build. The job is practical: open a database, understand what is there, inspect data, run an intentional query, make an authorized change when you mean to, and take a result with you.

## The 900 Open commitment

900 Labs describes 900 Open as open-source tooling for people priced out of subscription software or constrained by bandwidth, connectivity, and hardware. 900DB turns that into product rules:

- Core functionality remains free and open.
- The app starts and remains useful with the internet disconnected.
- A 900DB service is never required to reach the user's own database.
- Installers and offline documentation are downloadable and verifiable.
- Memory, startup, disk, and network budgets are release criteria.
- The app respects language direction, keyboard access, and assistive technology.
- Compatibility limitations are published with the behavior they describe.

“Built for emerging economies” does not mean a reduced product or a single imagined user. It means dropping avoidable cost and infrastructure assumptions.

## What makes it different

Existing open-source database clients already support many engines and features. 900DB's intended distinction is the combination of:

- No account or hosted workspace.
- No background telemetry or required driver download.
- A small system-WebView desktop shell and resource-bounded design.
- First-class offline help.
- Safe, read-only defaults and explicit engine capability boundaries.
- A fully free MongoDB path alongside the SQL engines.

900DB will not compete by listing every possible administration feature. It will earn trust by making a smaller set of common workflows predictable on modest machines.
