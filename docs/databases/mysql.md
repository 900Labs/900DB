# MySQL

> **No adapter in this repository.** Planned MVP support. MariaDB is not called supported until its separate fixture matrix passes.

## Connection

- Structured host, port, default database, and authentication fields; pasted `mysql://` URIs are parsed and redacted.
- Remote default equivalent to `VERIFY_IDENTITY`.
- `VERIFY_CA`, encrypted-but-unverified, or plaintext modes, if allowed at all, are explicit weaker choices with warnings. No silent fallback.

## Discovery

Use permission-respecting `INFORMATION_SCHEMA` views and native `SHOW CREATE` where allowed. Planned metadata includes schemas, base tables/views, columns, keys/constraints, foreign keys, indexes, storage engine, and collation.

## Query behavior

- Native prepared parameters for generated operations.
- Preserve unsigned large integers, decimals, temporal values, binary values, and JSON without JavaScript-number coercion.
- Cancellation uses the executing connection ID and a dedicated control connection to request `KILL QUERY` when authorized. If state is uncertain, discard rather than reuse the operation connection.

## DDL warning

Many MySQL DDL and administrative statements cause implicit commit. 900DB must show that consequence before execution and must never imply a rollback guarantee based on PostgreSQL behavior.

`LOAD DATA LOCAL INFILE`, `INTO OUTFILE`, `LOAD_FILE`, and similar server/client filesystem paths are outside MVP.

