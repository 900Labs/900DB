# MongoDB

> **No adapter in this repository.** Planned MVP support. MongoDB is a native document workflow, not a relational compatibility layer.

## Connection

- Structured direct and `mongodb://` / `mongodb+srv://` parsing with password redaction.
- Authentication source and replica-set/direct options where supported.
- Verified TLS defaults; no implicit `tlsInsecure`, invalid-certificate, or invalid-hostname modes.

## Discovery

Permission-respecting database, collection/view, collection options/validator, collation, and index discovery. Field shapes appear only after a bounded user-requested sample and are labeled with sample size and time. They are inferred, not authoritative.

## Browse and query

- Document list plus structured inspector.
- Canonical Extended JSON across the IPC/export boundary for lossless BSON.
- `_id` keyset paging when compatible; unsupported sorts/views are labeled unstable rather than pretending stable pagination.
- Typed `find` and aggregation workbench in MVP.
- No JavaScript evaluation, `$where`, `$function`, `mapReduce`, `$out`, `$merge`, or arbitrary raw commands in MVP.
- Eligible operations use `maxTimeMS`; cursor fetching stops cleanly rather than aborting driver futures blindly.

Multi-document transaction UI and visual document editing are post-MVP, gated by topology/capability detection.

