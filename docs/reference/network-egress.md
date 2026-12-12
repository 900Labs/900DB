# Network egress ledger

900DB's privacy promise is enforced through an explicit ledger. Every new network destination requires product, privacy, security, documentation, and test review.

## Planned MVP ledger

| Destination | Purpose | Trigger | Default | Data sent |
|---|---|---|---|---|
| User-entered PostgreSQL endpoint | Database operation | Explicit connect/query | Off until user action | Protocol authentication, query/parameters selected by user |
| User-entered MySQL endpoint | Database operation | Explicit connect/query | Off until user action | Protocol authentication, query/parameters selected by user |
| User-selected SQLite file | Local file I/O, not network | Explicit open | Off until user action | No network data |
| User-entered MongoDB/SRV endpoint | Database operation and required DNS | Explicit connect/query | Off until user action | Protocol authentication, typed operation selected by user |
| External documentation link | Open public help page in system browser | Explicit click | Off | Browser request; no database context appended |
| Help window (bundled offline docs) | In-app help display (development builds) | Explicit open of installed help | Local bundled assets only; no network | None; navigation to non-app origins blocked by design |
| Release metadata/update endpoint | Future manual update check | Explicit action, post-MVP | Off | App version/platform only if approved |

The installed help window loads only bundled local assets; its navigation handler blocks every non-app origin by design, so displaying help causes no network request.

The command palette (development builds) adds no destination to this ledger: opening, filtering, and navigating it reads only cached local state (registered commands, cached Navigator objects, installed help titles), and executing an entry dispatches the same local command paths. A help entry opens the same bundled local help window described above. There is no network request.

Context menus (development builds, tree objects and grid cells) add no destination either: opening or navigating one reads only cached local state through the same command availability rules, copy actions stay inside the renderer (clipboard only, no IPC, no network), and Refresh metadata performs only the existing explicit database discovery for the already-connected session when invoked.

## Forbidden by default

- Analytics, telemetry, crash upload, remote logging, CDN scripts/assets/fonts, advertisements, license checks, account services, driver downloads, AI APIs, and automatic update checks.

The release privacy test launches the packaged app with networking captured, uses SQLite, opens local help, and exports data. It fails on any unexpected DNS or outbound request. A separate test allows only the exact user-configured database endpoint.

