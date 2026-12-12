# Roadmap

This roadmap describes product direction, not a delivery promise. The repository contains a working **unreleased development build** of the SQLite vertical slice. Packaged installers, the other engines, and physical qualification-hardware proof are still planned.

## Now: M1 SQLite slice (exit not met)

- Inspect value is in this working tree. Treat it as a development-build modal, not a packaged feature.
- Export is disabled on Browse. Query preview paints the first 100-row batch as soon as it arrives.
- Long grid previews show 160 Unicode code points and an ellipsis. Hover keeps the row height fixed. The query editor and main workspace use a 2px `:focus-visible` ring. Empty states name Mod+O and Mod+Enter.
- M1 exit stays blocked on real M0-11 evidence and packaged installers. This machine is not qualification.
- Do not start PostgreSQL/MySQL adapters. M2 is not authorized.

## MVP 0.1

- SQLite vertical slice: inspect, browse, query, cancel, export.
- PostgreSQL and MySQL parity for the shared capability contract.
- MongoDB-native document browsing and typed find/aggregation workflow.
- Read-only-by-default sessions and deliberate DDL execution.
- OS credential-store integration and verified TLS defaults.
- Streaming CSV and typed JSON/NDJSON export.
- Keyboard-first, WCAG-oriented desktop workflows and local offline help.
- Signed cross-platform packages, checksums, SBOM, provenance, and recovery guidance.

## Post-MVP

- Safe single-record editing with stable identity and conflict detection.
- Visual simple schema operations with exact native DDL preview.
- CSV/JSON import with mapping, preview, batching, and error reports.
- Explain plans, completion, formatting, snippets, and saved local workspaces.
- SSH tunneling and additional authentication modes after dedicated threat modeling.
- More translations reviewed by native-language contributors.

## Later exploration

- Schema diagrams, compare, and generated migration plans.
- Engine-native backup and restore assistance with verified recovery semantics.
- Additional engines and a reviewed, sandboxed extension system.
- Optional self-hosted collaboration that never becomes required for desktop use.
- Local-model assistance with explicit resource and data-flow disclosure.

## Not planned for MVP

- Accounts, cloud sync, live collaboration, dashboards, scheduled reports, plugins, auto-update, AI query generation, universal visual schema design, database backup/restore, or broad server administration.
