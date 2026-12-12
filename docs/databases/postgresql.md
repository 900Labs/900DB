# PostgreSQL

> **No adapter in this repository.** Planned MVP support. The tested version range is finalized by the release matrix.

## Connection

- Structured host, port, database, and authentication fields; pasted `postgresql://` and `postgres://` URIs are parsed and redacted.
- Remote default equivalent to `sslmode=verify-full`.
- Explicit private-CA/client-certificate configuration without silent downgrade.
- Unix-domain sockets where the platform driver path is tested.

## Discovery

Use permission-respecting `information_schema` plus `pg_catalog` and object OIDs for native definitions. Do not assume the `public` schema. Planned object types include schemas, tables, views, materialized/foreign tables, columns, keys/constraints, indexes, sequences, triggers, and native definitions where visible.

## Query behavior

- Native `$1…` bound values for generated operations.
- Lossless handling for `int8`, numeric/decimal, UUID, temporal values, `bytea`, JSONB, arrays, enums, domains, and opaque extension types.
- Driver cancellation token scoped to the exact operation.
- Explicit transactions pin one connection. After a statement error, the failed transaction state remains visible until rollback.

## Safety boundary

Server roles/privileges remain authoritative. Read-only intent may set a read-only session/transaction, but 900DB recommends a server-enforced read-only identity. Stored functions, triggers, comments, and view definitions are inspected as text and never executed merely by browsing.

