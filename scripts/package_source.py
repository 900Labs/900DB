"""Verify the source allowlist, or build a local source tar from committed files."""

from __future__ import annotations

import argparse
import fnmatch
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = "scripts/package-allowlist.txt"
REQUIRED_DENY = {
    "/internal-wiki/", "/wiki/", "AGENTS.md", ".git/", ".kilo/", ".venv-docs/",
    "target/", "node_modules/", "dist/", "logs/", "fixtures/private/",
    "__pycache__/", "*.pyc", "*.pyo",
    "*.pem", "*.key", "*.p12", "*.pfx", ".env", ".env.*",
    *(f"*.{ext}{suffix}" for ext in ("db", "sqlite", "sqlite3")
      for suffix in ("", "-wal", "-shm", "-journal")),
}
REQUIRED_FILES = {
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "package.json",
    "package-lock.json", "requirements-docs.txt", "Makefile", MANIFEST,
    "index.html", "src/main.ts", "src/App.svelte", "vite.config.ts",
    "tsconfig.json", "svelte.config.js", "mkdocs.yml", "docs/README.md",
    ".gitignore", "scripts/verify-package-allowlist.sh", "scripts/package_source.py",
    "scripts/tauri.mjs", "scripts/check_app_privacy.py",
    "scripts/tests/tauri.test.mjs", "scripts/tests/test_app_privacy.py",
    "scripts/check_git_privacy.py", "scripts/scan-sensitive.py", "scripts/org-allowlist.txt",
    ".githooks/pre-commit", ".githooks/pre-push", ".githooks/commit-msg",
    "src-tauri/src/main.rs", "src-tauri/icons/icon.png",
    "src-tauri/build.rs", "src-tauri/Cargo.toml", "src-tauri/tauri.conf.json",
    "src-tauri/capabilities/default.json", "src-tauri/Info.plist",
    "scripts/check_release_version.py", "scripts/tests/test_release_version.py",
    *(f"crates/{crate}/Cargo.toml" for crate in
      ("core", "connectors", "sqlite", "export", "secrets", "meta")),
}


def check_path(name: str) -> None:
    if (any(part in {"", ".", ".."} for part in name.split("/"))
            or "\\" in name or ":" in name or not name.isprintable()):
        raise ValueError("invalid or non-canonical package path")


def denied(name: str, rules: set[str]) -> bool:
    # A slash anchors a rule at the root. Single components such as target/
    # and filename patterns also protect files nested in allowed subtrees.
    name = name.casefold()
    parts = name.split("/")
    for rule in rules:
        token = rule.strip("/").casefold()
        if "/" in rule.rstrip("/"):
            if name == token or (rule.endswith("/") and name.startswith(token + "/")):
                return True
        elif rule.endswith("/"):
            if token in parts:
                return True
        elif any(fnmatch.fnmatchcase(part, token) for part in parts):
            return True
    return False


class Policy:
    def __init__(self, text: str):
        self.allow: set[str] = set()
        self.deny: set[str] = set()
        for number, line in enumerate(text.splitlines(), 1):
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            directive, _, value = line.partition(":")
            value = value.strip()
            if directive not in {"ALLOW", "DENY"} or not value:
                raise ValueError(f"invalid manifest directive on line {number}")
            if directive == "ALLOW":
                check_path(value.removesuffix("/"))
                if any(c in value for c in "*?[]"):
                    raise ValueError(f"expected a literal ALLOW path on line {number}")
                self.allow.add(value)
            else:
                check_path(value.removeprefix("/").removesuffix("/"))
                self.deny.add(value)

        if not REQUIRED_DENY <= self.deny:
            raise ValueError("required exclusion missing from DENY set")
        for value in self.allow:
            if denied(value.removesuffix("/"), self.deny):
                raise ValueError("forbidden path in ALLOW set")
        self.check_required({name for name in REQUIRED_FILES if self.includes(name)})

    def includes(self, name: str) -> bool:
        check_path(name)
        return (name in self.allow or any(
            name.startswith(path) for path in self.allow if path.endswith("/")
        )) and not denied(name, self.deny)

    @staticmethod
    def check_required(files: set[str]) -> None:
        missing = REQUIRED_FILES - files
        if missing:
            raise ValueError("missing required inputs: " + ", ".join(sorted(missing)))


def archive(root: Path, output: Path, tree: str = "HEAD") -> int:
    # Read policy and blobs from the same immutable tree. Neither untracked
    # files nor working-copy replacements are candidates for the tar.
    if not (root / ".git").exists():
        raise ValueError("archive creation requires the project Git checkout")

    def git(*args: str) -> bytes:
        return subprocess.check_output(["git", *args], cwd=root)

    revision = git("rev-parse", "--verify", tree + "^{tree}").decode().strip()
    policy = Policy(git("show", f"{revision}:{MANIFEST}").decode())
    paths = set()
    for entry in git("ls-tree", "-rz", revision).split(b"\0"):
        if not entry:
            continue
        meta, raw = entry.split(b"\t", 1)
        name = raw.decode()
        if policy.includes(name):
            if meta.split()[0] not in {b"100644", b"100755"}:
                raise ValueError("only regular Git files may enter the archive")
            paths.add(name)
    policy.check_required(paths)

    # Git honors export-ignore attributes. Compare the finished tar to the
    # selection so an omitted input or an unexpected member fails the build.
    with tempfile.TemporaryFile() as staging:
        subprocess.run(["git", "--literal-pathspecs", "archive", "--format=tar",
                        revision, "--", *sorted(paths)], cwd=root, stdout=staging, check=True)
        staging.seek(0)
        expected = paths.copy()
        with tarfile.open(fileobj=staging, mode="r:") as package:
            for member in package:
                check_path(member.name)
                if member.isdir() and any(p.startswith(member.name + "/") for p in paths):
                    continue
                if not member.isfile() or member.name not in expected:
                    raise ValueError("unexpected source archive member")
                expected.remove(member.name)
        if expected:
            raise ValueError("source archive omitted selected files")
        staging.seek(0)
        with output.open("xb") as destination:
            shutil.copyfileobj(staging, destination)
    return len(paths)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("manifest", type=Path, nargs="?")
    mode.add_argument("--archive", type=Path, metavar="FILE", help="create a new tar from HEAD")
    args = parser.parse_args()
    try:
        if args.archive:
            print(f"source archive: ok ({archive(ROOT, args.archive)} files)")
        else:
            Policy((args.manifest or ROOT / MANIFEST).read_text(encoding="utf-8"))
            Policy.check_required({name for name in REQUIRED_FILES if (ROOT / name).is_file()})
            print("package-allowlist: ok")
    except (ValueError, OSError, tarfile.TarError, subprocess.CalledProcessError) as error:
        # Keep machine paths and Git command arguments out of diagnostics.
        reason = str(error) if type(error) is ValueError else type(error).__name__
        print(f"package-allowlist: FAIL ({reason})", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
