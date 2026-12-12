# 900DB local engine fixtures (M0-10)

Deterministic, digest-pinned local containers for PostgreSQL 16, MySQL 8, and
MariaDB 11.4 with synthetic seed data, a SELECT-only role, TLS where enabled
below, and clean teardown. SQLite needs no container. **MongoDB is deferred to
M3**: the image is absent locally and image downloads require explicit owner
approval, which has not been requested.

## No-download policy

Use this harness with a local Docker daemon. It never pulls images.
`orchestrate.py verify` compares each local image's `RepoDigests` against
`fixtures/manifest.json`. If Docker is unavailable, the command exits with a
diagnostic. Missing images and digest mismatches fail the preflight:

```
image missing/drifted — owner approval required before any download; pulling is prohibited.
```

`up` re-runs `verify` and starts new containers by digest reference
(`image@sha256:...`) with `--pull never`.

## Fixed host port map

All three ports bind to IPv4 loopback on the Docker host. Use `127.0.0.1`
for host-side connections.

| engine        | host port | container port |
|---------------|-----------|----------------|
| postgres-16   | 55432     | 5432           |
| mysql-8       | 53306     | 3306           |
| mariadb-11-4  | 53307     | 3306           |

## Running

```sh
python3 fixtures/orchestrate.py verify          # digest gate (all three)
python3 fixtures/orchestrate.py up postgres-16  # also enables TLS, see below
python3 fixtures/orchestrate.py smoke postgres-16
python3 fixtures/orchestrate.py status
python3 fixtures/orchestrate.py down postgres-16
python3 fixtures/orchestrate.py down-all        # containers + named volumes
```

`up` mounts `seed.sql` and `roles.sql` as
`/docker-entrypoint-initdb.d/01-seed.sql` and `02-roles.sql` (numeric prefixes
pin the execution order for every engine entrypoint). Data lives in a named
volume `900db-fixture-<engine>-data` that `down`/`down-all` removes, so the
next `up` reseeds deterministically. Container names are
`900db-fixture-<engine>`. Reuse requires the exact loopback binding with all-port
publication disabled. The runner also checks the effective bindings of running
containers. Use `down <engine>` to remove an incompatible container and its
synthetic data volume before recreating it with `up`.

`smoke` uses only clients inside the container (`docker exec`), so no host
client dependencies exist. Readiness requires a TCP service response and the
expected seed row count.

## Synthetic credentials

All credentials are deliberate **disposable synthetic test-container
constants**, not real secrets: `synthetic-fixture-password` (superuser/root)
and `synthetic-fixture-readonly-password` (the `synthetic_readonly` role).
They exist only inside throwaway local containers, are allowlisted in
`scripts/org-allowlist.txt` as deliberate, and must never be reused for
anything real.

## Seed data

`fixtures/engines/<engine>/seed.sql` creates `synthetic_widgets` (typed
columns: integer, varchar, boolean, timestamp, binary payload) with exactly
**100 fixed literal rows** (`synthetic-widget-0001` … `synthetic-widget-0100`,
timestamps on a fixed minute ladder from `2026-01-01 00:00:00`), plus the view
`synthetic_widget_counts`. PostgreSQL additionally seeds `synthetic_jsonb`
(10 fixed JSONB documents) to pin typed-value coverage. No randomness, no PII,
no engine-local paths — every value is a literal.

`roles.sql` creates `synthetic_readonly` with SELECT-only grants in
engine-native syntax. The smoke test proves the restriction: an `INSERT` as
`synthetic_readonly` must fail with a permission-denied error.

## TLS posture

| engine        | TLS     | notes |
|---------------|---------|-------|
| postgres-16   | enabled | `fixtures/tls/gen-tls.sh` generates a disposable test CA (`CN=synthetic-fixture-ca`) and server cert (`CN=synthetic-postgres`, SAN `DNS:localhost,IP:127.0.0.1`, 3650-day validity). `up postgres-16` copies only the CA certificate, server certificate and server key into the container. PostgreSQL owns the copies, and the server key has mode `0600`. The smoke checks TLS on the readonly session using the test CA and `sslmode=verify-full`. |
| mysql-8       | deferred | MySQL containers auto-generate self-signed certs at first start; pinning deterministic CA-signed certs requires a custom server config/entrypoint. Deferred to keep the M0 harness minimal — honestly deferred, not faked. |
| mariadb-11-4  | deferred | Same as mysql-8. Revisit in M2/M3 when adapter TLS fixtures land. |

The generated certificates are throwaway test material: fixed subjects, local
generation, never committed (gitignored; only `gen-tls.sh` is tracked).
The CA private key stays on the host. Docker does not change the host files'
ownership or modes.

Use the runner's `down postgres-16` command for teardown. Removing just the
PostgreSQL container leaves the volume's TLS settings pointing at copies that
were stored in the removed container. In that case, `down postgres-16` removes
the leftover synthetic volume so `up postgres-16` can reseed and configure TLS.

## Tests

The runner's unit tests mock Docker and use synthetic TLS placeholders.

```sh
python3 -m unittest discover -s fixtures
```

## Files

- `manifest.json` — the digest-pinned image manifest (captured 2026-08-14).
- `engines/<engine>/seed.sql` — deterministic synthetic schema + data.
- `engines/<engine>/roles.sql` — the SELECT-only `synthetic_readonly` role.
- `tls/gen-tls.sh` — deterministic test PKI generator (openssl).
- `orchestrate.py` — the orchestrator (python3 stdlib only).
