import io
import json
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import call, patch

import orchestrate


def result(code=0, stdout="", stderr=""):
    return subprocess.CompletedProcess([], code, stdout, stderr)


class OrchestrateTests(unittest.TestCase):
    def setUp(self):
        run_patch = patch.object(
            orchestrate.subprocess, "run", side_effect=AssertionError("unexpected subprocess")
        )
        self.run = run_patch.start()
        self.addCleanup(run_patch.stop)
        self.output = io.StringIO()
        output_context = redirect_stdout(self.output)
        output_context.__enter__()
        self.addCleanup(output_context.__exit__, None, None, None)
        self.engines = {
            engine: {"image": engine, "tag": "test", "digest": "test-digest"}
            for engine in orchestrate.HOST_PORT_MAP
        }

    def invoke(self, *args):
        with patch.object(orchestrate.sys, "argv", ["orchestrate.py", *args]), patch.object(
            orchestrate, "load_manifest", return_value=self.engines
        ):
            orchestrate.main()

    def test_missing_docker_cli_has_an_actionable_exit(self):
        self.run.side_effect = FileNotFoundError
        with self.assertRaisesRegex(SystemExit, "docker CLI not available; no download"):
            self.invoke("verify")

    def test_missing_drifted_or_unreadable_images_prevent_startup(self):
        cases = (
            (result(1, stderr="Error: No such image"), "not present locally"),
            (result(1, stderr="Unable to connect"), "check the local Docker daemon"),
            (result(stdout='[{"RepoDigests": ["test@other-digest"]}]'), "digest drift"),
            (result(stdout='[{"RepoDigests": [42]}]'), "cannot read RepoDigests"),
        )
        for reply, diagnostic in cases:
            with self.subTest(diagnostic=diagnostic):
                self.run.reset_mock(side_effect=True)
                self.run.return_value = reply
                self.output.truncate(0)
                self.output.seek(0)
                with self.assertRaisesRegex(SystemExit, "pulling is prohibited"):
                    self.invoke("up", "postgres-16")
                self.assertIn(diagnostic, self.output.getvalue())
                self.assertEqual(self.run.call_args_list, [
                    call(["docker", "image", "inspect", f"{engine}:test"],
                         capture_output=True, text=True, check=False)
                    for engine in self.engines
                ])

    def test_valid_local_image_passes_preflight(self):
        self.run.side_effect = None
        self.run.return_value = result(stdout='[{"RepoDigests": ["test@test-digest"]}]')
        self.invoke("verify")
        self.assertEqual(self.output.getvalue().count("PASS"), len(self.engines))

    def test_new_containers_publish_only_on_loopback_and_never_pull(self):
        for engine, (host_port, container_port) in orchestrate.HOST_PORT_MAP.items():
            with self.subTest(engine=engine), patch.object(
                orchestrate, "docker", return_value=result()
            ) as docker:
                cfg = self.engines[engine]
                orchestrate.run_container(engine, cfg)
                invocation = docker.call_args.args
                self.assertEqual(invocation[0], "run")
                publish = invocation.index("-p")
                self.assertEqual(invocation[publish + 1], f"127.0.0.1:{host_port}:{container_port}")
                pull = invocation.index("--pull")
                self.assertEqual(invocation[pull + 1], "never")
                self.assertEqual(invocation[-1], orchestrate.image_reference(cfg))
                self.assertFalse(any("/tls:" in arg for arg in invocation))

    def container_config(self, host_ip, mount=None, *, publish_all=False, effective_ports=None):
        return result(stdout=json.dumps([{
            "State": {"Status": "exited" if effective_ports is None else "running"},
            "HostConfig": {
                "NetworkMode": "default",
                "PortBindings": {"5432/tcp": [{"HostIp": host_ip, "HostPort": "55432"}]},
                "PublishAllPorts": publish_all,
            },
            "Mounts": [{"Destination": mount}] if mount else [],
            "NetworkSettings": {"Ports": effective_ports},
        }]))

    def test_legacy_or_tls_mounted_container_is_not_restarted(self):
        engine = "postgres-16"
        name = orchestrate.container_name(engine)
        cases = (
            (self.container_config(""), "expected 127.0.0.1:55432 binding"),
            (self.container_config("127.0.0.1", "/etc"), "mount overlapping"),
        )
        for info, diagnostic in cases:
            with self.subTest(diagnostic=diagnostic), patch.object(
                orchestrate, "docker", side_effect=[result(stdout=f"{name}\n"), info]
            ) as docker:
                with self.assertRaisesRegex(SystemExit, diagnostic):
                    orchestrate.run_container(engine, self.engines[engine])
                self.assertEqual(
                    [invocation.args[0] for invocation in docker.call_args_list], ["ps", "container"]
                )

    def test_existing_loopback_container_can_restart(self):
        engine = "postgres-16"
        name = orchestrate.container_name(engine)
        running = self.container_config("127.0.0.1", effective_ports={
            "5432/tcp": [{"HostIp": "127.0.0.1", "HostPort": "55432"}],
            "5433/tcp": None,
        })
        with patch.object(orchestrate, "docker", side_effect=[
            result(stdout=f"{name}\n"), self.container_config("127.0.0.1"), result(),
            running,
        ]) as docker:
            orchestrate.run_container(engine, self.engines[engine])
        self.assertEqual(docker.call_args_list[2:], [
            call("start", name), call("container", "inspect", name),
        ])

    def test_stopped_container_with_publish_all_is_not_started(self):
        engine = "postgres-16"
        name = orchestrate.container_name(engine)
        info = self.container_config("127.0.0.1", publish_all=True)
        with patch.object(orchestrate, "docker", side_effect=[result(stdout=f"{name}\n"), info]) as docker:
            with self.assertRaisesRegex(SystemExit, "expected 127.0.0.1:55432 binding"):
                orchestrate.run_container(engine, self.engines[engine])
        self.assertEqual(docker.call_args, call("container", "inspect", name))
        self.assertEqual(docker.call_count, 2)

    def test_running_container_with_extra_effective_binding_is_not_reused(self):
        engine = "postgres-16"
        name = orchestrate.container_name(engine)
        info = self.container_config("127.0.0.1", effective_ports={
            "5432/tcp": [{"HostIp": "127.0.0.1", "HostPort": "55432"}],
            "5433/tcp": [{"HostIp": "127.0.0.1", "HostPort": "55433"}],
        })
        with patch.object(orchestrate, "docker", side_effect=[result(stdout=f"{name}\n"), info]) as docker:
            with self.assertRaisesRegex(SystemExit, "expected 127.0.0.1:55432 binding"):
                orchestrate.run_container(engine, self.engines[engine])
        self.assertEqual(docker.call_args, call("container", "inspect", name))
        self.assertEqual(docker.call_count, 2)

    def test_readiness_waits_for_tcp_and_the_complete_seed(self):
        with patch.object(
            orchestrate, "docker", side_effect=[result(1), result(), result()]
        ) as docker, patch.object(
            orchestrate, "exec_sql", side_effect=[result(stdout="99\n"), result(stdout="100\n")]
        ) as sql, patch.object(orchestrate.time, "monotonic", side_effect=[0, 1, 2, 3]), patch.object(
            orchestrate.time, "sleep"
        ) as sleep:
            orchestrate.wait_ready("postgres-16")
        ping = call(
            "exec", orchestrate.container_name("postgres-16"),
            "pg_isready", "-h", "127.0.0.1", "-U", "postgres", "-q", check=False,
        )
        self.assertEqual(docker.call_args_list, [ping] * 3)
        marker = call("postgres-16", "SELECT COUNT(*) FROM synthetic_widgets")
        self.assertEqual(sql.call_args_list, [marker] * 2)
        self.assertEqual(sleep.call_count, 2)

    def test_tls_copies_only_required_files_and_checks_activation(self):
        with tempfile.TemporaryDirectory() as workdir:
            fixtures_dir = Path(workdir)
            tls_dir = fixtures_dir / "tls"
            tls_dir.mkdir()
            pki_files = {
                name: tls_dir / name for name in (
                    *orchestrate.POSTGRES_TLS_FILES, "synthetic-fixture-ca.key",
                )
            }
            for path in pki_files.values():
                path.write_text("synthetic TLS placeholder", encoding="utf-8")
            initial_modes = {name: path.stat().st_mode for name, path in pki_files.items()}
            with patch.object(orchestrate, "FIXTURES_DIR", fixtures_dir), patch.object(
                orchestrate, "docker", return_value=result()
            ) as docker, patch.object(
                orchestrate, "exec_sql", return_value=result(stdout="on\n")
            ) as sql, patch.object(
                orchestrate.time, "sleep"
            ):
                orchestrate.enable_postgres_tls()
            self.assertEqual({name: path.stat().st_mode for name, path in pki_files.items()}, initial_modes)
        name = orchestrate.container_name("postgres-16")
        targets = [str(orchestrate.POSTGRES_TLS_DIR / file) for file in orchestrate.POSTGRES_TLS_FILES]
        expected_copies = [
            call("cp", str(pki_files[file]), f"{name}:{target}")
            for file, target in zip(orchestrate.POSTGRES_TLS_FILES, targets)
        ]
        copies = [invocation for invocation in docker.call_args_list if invocation.args[0] == "cp"]
        self.assertEqual(copies, expected_copies)
        root = ["exec", "--user", "0:0", name]
        self.assertIn(call(*root, "chown", "postgres:postgres", *targets), docker.call_args_list)
        self.assertIn(call(*root, "chmod", "0600", targets[-1]), docker.call_args_list)
        self.assertIn(f"ALTER SYSTEM SET ssl_key_file = '{targets[-1]}'", docker.call_args.args)
        self.assertIn("SELECT pg_reload_conf()", docker.call_args.args)
        sql.assert_called_once_with("postgres-16", "SHOW ssl")

    def test_tls_missing_ca_does_not_configure_postgres_if_generation_is_incomplete(self):
        with tempfile.TemporaryDirectory() as workdir:
            fixtures_dir = Path(workdir)
            tls_dir = fixtures_dir / "tls"
            tls_dir.mkdir()
            for filename in orchestrate.POSTGRES_TLS_FILES[1:]:
                (tls_dir / filename).write_text("synthetic TLS placeholder", encoding="utf-8")
            self.run.side_effect = None
            self.run.return_value = result()
            with patch.object(orchestrate, "FIXTURES_DIR", fixtures_dir), patch.object(
                orchestrate, "docker"
            ) as docker:
                with self.assertRaisesRegex(SystemExit, "did not produce the CA cert"):
                    orchestrate.enable_postgres_tls()
            self.run.assert_called_once_with(["bash", str(tls_dir / "gen-tls.sh")], check=True)
            docker.assert_not_called()

    def test_readonly_postgres_uses_hostname_and_ca_verification(self):
        with patch.object(orchestrate, "docker", return_value=result()) as docker:
            orchestrate.exec_sql("postgres-16", "SELECT 1", as_readonly=True)
        uri = docker.call_args.args[3]
        self.assertIn("@localhost:5432/", uri)
        self.assertIn(f"sslmode=verify-full&sslrootcert={orchestrate.POSTGRES_TLS_DIR}", uri)
