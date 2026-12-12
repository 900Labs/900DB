#!/usr/bin/env python3
"""SPRINT-016 M0-10 deterministic local fixture orchestrator (python3 stdlib only).

Subcommands: verify | up <engine> | smoke <engine> | down <engine> | down-all | status

No-download policy: this tool never pulls images. Use it with a local Docker
daemon. `verify` checks local image RepoDigests against fixtures/manifest.json.
`up` runs that preflight before using an image and publishes on IPv4 loopback.

Fixed host port map (published in every `up`):
    postgres-16   55432 -> 5432
    mysql-8       53306 -> 3306
    mariadb-11-4  53307 -> 3306

All credentials are deliberate synthetic disposable test-container constants
(see fixtures/README.md and scripts/org-allowlist.txt).
"""

import argparse
import json
import subprocess
import sys
import time
from pathlib import Path, PurePosixPath

FIXTURES_DIR = Path(__file__).resolve().parent
DEFAULT_MANIFEST = FIXTURES_DIR / "manifest.json"
POLICY_MESSAGE = (
    "image missing/drifted — owner approval required before any download; "
    "pulling is prohibited."
)

SYNTHETIC_ROOT_PASSWORD = "synthetic-fixture-password"
SYNTHETIC_READONLY_PASSWORD = "synthetic-fixture-readonly-password"
DATABASE_NAME = "synthetic_fixture"
SEED_ROW_COUNT = 100
HOST_BIND_ADDRESS = "127.0.0.1"
POSTGRES_TLS_DIR = PurePosixPath("/etc/900db-fixture-postgres-tls")
POSTGRES_TLS_FILES = (
    "synthetic-fixture-ca.crt",
    "synthetic-postgres.crt",
    "synthetic-postgres.key",
)

HOST_PORT_MAP = {
    "postgres-16": ("55432", "5432"),
    "mysql-8": ("53306", "3306"),
    "mariadb-11-4": ("53307", "3306"),
}


def container_name(engine: str) -> str:
    return f"900db-fixture-{engine}"


def volume_name(engine: str) -> str:
    return f"900db-fixture-{engine}-data"


def docker(*args: str, check: bool = True) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(
            ["docker", *args], capture_output=True, text=True, check=check
        )
    except FileNotFoundError:
        sys.exit("ERROR: docker CLI not available; no download will be attempted.")
    except subprocess.CalledProcessError as error:
        sys.exit(
            f"ERROR: docker {args[0]} failed (exit {error.returncode}); "
            "check the local Docker daemon and fixture state."
        )


def load_manifest(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))["engines"]


def image_reference(engine_cfg: dict) -> str:
    return f"{engine_cfg['image']}@{engine_cfg['digest']}"


def check_engine_digest(engine: str, cfg: dict) -> tuple[bool, str]:
    ref = f"{cfg['image']}:{cfg['tag']}"
    proc = docker("image", "inspect", ref, check=False)
    if proc.returncode != 0:
        detail = proc.stderr.lower()
        if "no such image" in detail or "no such object" in detail:
            return False, f"{engine}: image {ref} not present locally"
        return False, (
            f"{engine}: could not inspect {ref} (Docker exit {proc.returncode}); "
            "check the local Docker daemon and image."
        )
    try:
        repo_digests = json.loads(proc.stdout)[0]["RepoDigests"]
    except (json.JSONDecodeError, KeyError, IndexError, TypeError):
        return False, f"{engine}: cannot read RepoDigests for {ref}"
    if repo_digests is None:
        repo_digests = []
    if not isinstance(repo_digests, list) or not all(isinstance(d, str) for d in repo_digests):
        return False, f"{engine}: cannot read RepoDigests for {ref}"
    local = {d.split("@", 1)[1] for d in repo_digests if "@" in d}
    if cfg["digest"] in local:
        return True, f"{engine}: {ref} digest matches {cfg['digest']}"
    return False, (
        f"{engine}: image {ref} digest drift (local {sorted(local)}, "
        f"manifest {cfg['digest']})"
    )


def verify_all(engines: dict) -> None:
    failures = []
    for engine, cfg in engines.items():
        ok, message = check_engine_digest(engine, cfg)
        print(f"{'PASS' if ok else 'FAIL'}  {message}")
        if not ok:
            failures.append(engine)
    if failures:
        sys.exit(f"ERROR: {POLICY_MESSAGE} (engines: {', '.join(failures)})")


def engine_dir(engine: str) -> Path:
    return FIXTURES_DIR / "engines" / engine


def existing_container_state(engine: str, name: str) -> str:
    host_port, container_port = HOST_PORT_MAP[engine]
    expected_ports = {
        f"{container_port}/tcp": [{"HostIp": HOST_BIND_ADDRESS, "HostPort": host_port}],
    }
    proc = docker("container", "inspect", name)
    try:
        container = json.loads(proc.stdout)[0]
        config = container["HostConfig"]
        ports = config["PortBindings"]
        network_mode = config["NetworkMode"]
        publish_all = config["PublishAllPorts"]
        state = container["State"]["Status"]
        mounts = [PurePosixPath(mount["Destination"]) for mount in container["Mounts"]]
        effective_ports = expected_ports
        if state == "running":
            effective_ports = {
                port: bindings
                for port, bindings in container["NetworkSettings"]["Ports"].items()
                if bindings is not None
            }
    except (json.JSONDecodeError, KeyError, IndexError, TypeError, AttributeError):
        sys.exit(f"ERROR: cannot read the existing container configuration for {name}.")
    if (
        ports != expected_ports
        or network_mode == "host"
        or publish_all is not False
        or effective_ports != expected_ports
    ):
        sys.exit(
            f"ERROR: {name} does not publish only the expected {HOST_BIND_ADDRESS}:{host_port} binding. "
            f"Run down {engine} to remove the fixture container and its volume, then retry up."
        )
    if engine == "postgres-16" and any(
        POSTGRES_TLS_DIR.is_relative_to(path) or path.is_relative_to(POSTGRES_TLS_DIR)
        for path in mounts
    ):
        sys.exit(
            f"ERROR: {name} has a mount overlapping the container TLS directory. "
            f"Run down {engine} to remove the fixture container and its volume, then retry up."
        )
    return state


def run_container(engine: str, cfg: dict) -> None:
    name = container_name(engine)
    exists = docker("ps", "-a", "--filter", f"name={name}", "--format", "{{.Names}}")
    if name in exists.stdout.splitlines():
        state = existing_container_state(engine, name)
        if state != "running":
            docker("start", name)
            if existing_container_state(engine, name) != "running":
                sys.exit(f"ERROR: {name} did not stay running (container logs: docker logs {name}).")
            print(f"started existing container {name}")
        else:
            print(f"container {name} already running")
        return

    host_port, container_port = HOST_PORT_MAP[engine]
    edir = engine_dir(engine)
    seed = edir / "seed.sql"
    roles = edir / "roles.sql"
    for f in (seed, roles):
        if not f.is_file():
            sys.exit(f"ERROR: missing fixture file {f}")

    args = [
        "run", "-d", "--name", name,
        # Hard no-pull guarantee (reviewer F1): even if a digest drifted
        # between `verify` and `run`, docker must fail rather than fetch.
        "--pull", "never",
        "-p", f"{HOST_BIND_ADDRESS}:{host_port}:{container_port}",
        "-v", f"{seed}:/docker-entrypoint-initdb.d/01-seed.sql:ro",
        "-v", f"{roles}:/docker-entrypoint-initdb.d/02-roles.sql:ro",
    ]

    if engine == "postgres-16":
        args += [
            "-e", f"POSTGRES_PASSWORD={SYNTHETIC_ROOT_PASSWORD}",
            "-e", f"POSTGRES_DB={DATABASE_NAME}",
            "-v", f"{volume_name(engine)}:/var/lib/postgresql/data",
        ]
    elif engine == "mysql-8":
        args += [
            "-e", f"MYSQL_ROOT_PASSWORD={SYNTHETIC_ROOT_PASSWORD}",
            "-e", f"MYSQL_DATABASE={DATABASE_NAME}",
            "-v", f"{volume_name(engine)}:/var/lib/mysql",
        ]
    elif engine == "mariadb-11-4":
        args += [
            "-e", f"MARIADB_ROOT_PASSWORD={SYNTHETIC_ROOT_PASSWORD}",
            "-e", f"MARIADB_DATABASE={DATABASE_NAME}",
            "-v", f"{volume_name(engine)}:/var/lib/mysql",
        ]
    else:
        sys.exit(f"ERROR: unknown engine {engine}")

    args.append(image_reference(cfg))
    proc = docker(*args, check=False)
    if proc.returncode != 0:
        sys.exit(f"ERROR: docker run failed: {proc.stderr.strip()}")
    print(
        f"container {name} started ({HOST_BIND_ADDRESS}:{host_port}) "
        f"from {image_reference(cfg)}"
    )


def exec_sql(engine: str, sql: str, as_readonly: bool = False) -> subprocess.CompletedProcess:
    name = container_name(engine)
    if engine == "postgres-16":
        if as_readonly:
            uri = (
                f"postgresql://synthetic_readonly:{SYNTHETIC_READONLY_PASSWORD}"
                f"@localhost:5432/{DATABASE_NAME}"
                "?sslmode=verify-full"
                f"&sslrootcert={POSTGRES_TLS_DIR / POSTGRES_TLS_FILES[0]}"
            )
            return docker("exec", name, "psql", uri, "-v", "ON_ERROR_STOP=1", "-tAc", sql, check=False)
        return docker(
            "exec", name, "psql", "-U", "postgres", "-d", DATABASE_NAME,
            "-v", "ON_ERROR_STOP=1", "-tAc", sql, check=False,
        )
    client = "mysql" if engine == "mysql-8" else "mariadb"
    user = "synthetic_readonly" if as_readonly else "root"
    password = SYNTHETIC_READONLY_PASSWORD if as_readonly else SYNTHETIC_ROOT_PASSWORD
    return docker(
        "exec", name, client, f"-u{user}", f"-p{password}",
        DATABASE_NAME, "-N", "-B", "-e", sql, check=False,
    )


def wait_ready(engine: str) -> None:
    name = container_name(engine)
    deadline = time.monotonic() + 180
    if engine == "postgres-16":
        ping = ["pg_isready", "-h", HOST_BIND_ADDRESS, "-U", "postgres", "-q"]
    else:
        client = "mysqladmin" if engine == "mysql-8" else "mariadb-admin"
        ping = [
            client, "ping", "-h", HOST_BIND_ADDRESS, "-uroot",
            f"-p{SYNTHETIC_ROOT_PASSWORD}", "--silent",
        ]
    print(f"waiting for {name} readiness ...")
    while time.monotonic() < deadline:
        if docker("exec", name, *ping, check=False).returncode == 0:
            marker = exec_sql(engine, "SELECT COUNT(*) FROM synthetic_widgets")
            if marker.returncode == 0 and marker.stdout.strip() == str(SEED_ROW_COUNT):
                print(f"{name} ready (seed present)")
                return
        time.sleep(2)
    sys.exit(f"ERROR: {name} not ready within 180s (container logs: docker logs {name})")


def enable_postgres_tls() -> None:
    name = container_name("postgres-16")
    tls_dir = FIXTURES_DIR / "tls"
    files = [tls_dir / filename for filename in POSTGRES_TLS_FILES]
    if not all(path.is_file() for path in files):
        gen = tls_dir / "gen-tls.sh"
        print("test PKI absent; generating locally with", gen)
        try:
            subprocess.run(["bash", str(gen)], check=True)
        except (FileNotFoundError, subprocess.CalledProcessError):
            sys.exit("ERROR: could not generate fixture TLS files; check Bash and OpenSSL.")
    if not all(path.is_file() for path in files):
        sys.exit("ERROR: fixture TLS generation did not produce the CA cert, server cert and key.")

    # Copy only the files needed by Postgres. The CA private key stays on the
    # host, and ownership and mode changes apply only to container-local files.
    root = ["exec", "--user", "0:0", name]
    docker(
        *root, "install", "-d", "-o", "postgres", "-g", "postgres", "-m", "0700",
        str(POSTGRES_TLS_DIR),
    )
    targets = [str(POSTGRES_TLS_DIR / path.name) for path in files]
    for path, target in zip(files, targets):
        docker("cp", str(path), f"{name}:{target}")
    _, server_crt, server_key = targets
    docker(*root, "chown", "postgres:postgres", *targets)
    docker(*root, "chmod", "0600", server_key)
    proc = docker(
        "exec", name, "psql", "-U", "postgres", "-d", DATABASE_NAME,
        "-v", "ON_ERROR_STOP=1",
        "-c", f"ALTER SYSTEM SET ssl_cert_file = '{server_crt}'",
        "-c", f"ALTER SYSTEM SET ssl_key_file = '{server_key}'",
        "-c", "ALTER SYSTEM SET ssl = 'on'",
        "-c", "SELECT pg_reload_conf()",
        check=False,
    )
    if proc.returncode != 0:
        sys.exit(f"ERROR: enabling postgres TLS failed: {proc.stderr.strip()}")
    time.sleep(1)
    tls = exec_sql("postgres-16", "SHOW ssl")
    if tls.returncode != 0 or tls.stdout.strip() != "on":
        sys.exit(
            "ERROR: postgres TLS did not activate "
            f"(SHOW ssl -> {(tls.stdout or tls.stderr).strip()!r}; logs: docker logs {name})"
        )
    print("postgres TLS enabled (CA-signed server cert, ssl=on)")


def assert_check(label: str, ok: bool, detail: str = "") -> None:
    print(f"{'PASS' if ok else 'FAIL'}  {label}" + (f" — {detail}" if detail and not ok else ""))
    if not ok:
        sys.exit(f"ERROR: smoke check failed: {label}")


def smoke(engine: str) -> None:
    name = container_name(engine)
    wait_ready(engine)

    count = exec_sql(engine, "SELECT COUNT(*) FROM synthetic_widgets", as_readonly=True)
    assert_check(
        f"{engine}: row count of synthetic_widgets == {SEED_ROW_COUNT} as synthetic_readonly",
        count.returncode == 0 and count.stdout.strip() == str(SEED_ROW_COUNT),
        (count.stderr or count.stdout).strip()[-200:],
    )

    select = exec_sql(
        engine,
        "SELECT widget_name FROM synthetic_widgets WHERE widget_id = 1",
        as_readonly=True,
    )
    assert_check(
        f"{engine}: SELECT works as synthetic_readonly",
        select.returncode == 0 and select.stdout.strip() == "synthetic-widget-0001",
        (select.stderr or select.stdout).strip()[-200:],
    )

    view = exec_sql(
        engine, "SELECT SUM(widget_count) FROM synthetic_widget_counts", as_readonly=True
    )
    assert_check(
        f"{engine}: view synthetic_widget_counts readable",
        view.returncode == 0 and view.stdout.strip() == str(SEED_ROW_COUNT),
        (view.stderr or view.stdout).strip()[-200:],
    )

    if engine == "postgres-16":
        blob = "'\\x00'"
        stamp = "TIMESTAMP '2026-01-01 01:40:00'"
        write_sql = (
            "INSERT INTO synthetic_widgets VALUES "
            f"(101, 'synthetic-widget-0101', 101, TRUE, {stamp}, {blob})"
        )
    elif engine == "mysql-8":
        write_sql = (
            "INSERT INTO synthetic_widgets VALUES "
            "(101, 'synthetic-widget-0101', 101, 1, '2026-01-01 01:40:00', X'00')"
        )
    else:
        write_sql = (
            "INSERT INTO synthetic_widgets VALUES "
            "(101, 'synthetic-widget-0101', 101, 1, '2026-01-01 01:40:00', X'00')"
        )
    write = exec_sql(engine, write_sql, as_readonly=True)
    refused = write.returncode != 0 and "denied" in (write.stderr or "").lower()
    assert_check(
        f"{engine}: WRITE refused as synthetic_readonly (permission error)",
        refused,
        f"rc={write.returncode} stderr={ (write.stderr or '').strip()[-200:] }",
    )
    denial = next(
        (ln for ln in (write.stderr or "").splitlines() if "denied" in ln.lower()),
        "",
    )
    print(f"write-refused proof: {denial}")

    if engine == "postgres-16":
        tls = exec_sql(
            "postgres-16",
            "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
            as_readonly=True,
        )
        assert_check(
            "postgres-16: readonly session uses TLS (sslmode=verify-full)",
            tls.returncode == 0 and tls.stdout.strip() == "t",
            (tls.stderr or tls.stdout).strip()[-200:],
        )

    print(f"SMOKE PASS: {name}")


def teardown(engine: str) -> None:
    name = container_name(engine)
    docker("rm", "-f", name, check=False)
    docker("volume", "rm", "-f", volume_name(engine), check=False)
    print(f"torn down {name} (+ volume {volume_name(engine)})")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--manifest", type=Path, default=DEFAULT_MANIFEST,
        help=f"manifest path (default: {DEFAULT_MANIFEST})",
    )
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("verify")
    for name in ("up", "smoke", "down"):
        p = sub.add_parser(name)
        p.add_argument("engine", choices=sorted(HOST_PORT_MAP))
    sub.add_parser("down-all")
    sub.add_parser("status")
    args = parser.parse_args()

    engines = load_manifest(args.manifest)
    unknown = set(engines) ^ set(HOST_PORT_MAP)
    if unknown:
        sys.exit(f"ERROR: manifest/port-map mismatch for {sorted(unknown)}")

    if args.command == "verify":
        verify_all(engines)
    elif args.command == "up":
        verify_all(engines)
        run_container(args.engine, engines[args.engine])
        if args.engine == "postgres-16":
            wait_ready("postgres-16")
            enable_postgres_tls()
    elif args.command == "smoke":
        smoke(args.engine)
    elif args.command == "down":
        teardown(args.engine)
    elif args.command == "down-all":
        for engine in sorted(engines):
            teardown(engine)
    elif args.command == "status":
        containers = docker(
            "ps", "-a", "--filter", "name=900db-fixture-",
            "--format", "{{.Names}}\t{{.Status}}",
        ).stdout.rstrip("\n")
        print("containers:")
        print(containers if containers else "  (none)")
        volumes = docker(
            "volume", "ls", "--filter", "name=900db-fixture-",
            "--format", "{{.Name}}",
        ).stdout.rstrip("\n")
        print("volumes:")
        print(volumes if volumes else "  (none)")


if __name__ == "__main__":
    main()
