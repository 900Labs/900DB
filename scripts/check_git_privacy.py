#!/usr/bin/env python3
"""Check Git history, the index, and outbound text for privacy findings."""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import os
from pathlib import Path
import re
import socket
import stat
import subprocess
import sys
import unicodedata


# Reuse the working-tree scanner's patterns without importing candidate files.
# In particular, do not read an allowlist from the candidate checkout or index.
sys.dont_write_bytecode = True
try:
    scanner_spec = importlib.util.spec_from_file_location(
        "sensitive_scan", Path(__file__).with_name("scan-sensitive.py"),
    )
    scanner = importlib.util.module_from_spec(scanner_spec)
    scanner_spec.loader.exec_module(scanner)
    if not isinstance(scanner.PATTERNS, list) or not all(
        callable(helper) for helper in (
            scanner.text_findings, scanner.is_allowlisted, scanner.email_tld_is_filename,
        )
    ):
        raise ImportError
except Exception:
    print("git privacy check: could not load the sensitive-data scanner", file=sys.stderr)
    sys.exit(2)

OID = re.compile(rb"(?:[a-f0-9]{40}|[a-f0-9]{64})\Z")
IDENTITY = re.compile(r"([^<>]+) <([^<>]+)>\Z")
DATED_IDENTITY = re.compile(r"([^<>]+ <[^<>]+>) -?\d+ [+-]\d{4}\Z")
IDENTITY_TRAILER = re.compile(
    r"^\s*(?:author|committer|co-authored-by|signed-off-by|reviewed-by|"
    r"tested-by|reported-by|suggested-by|acked-by|helped-by|mentored-by):\s*(.*)$", re.I,
)
ORG_NAMES = {"900labs", "900 labs"}
NOREPLY_DOMAIN = "users.noreply.github.com"
ORG_NOREPLY = {f"{alias}@{NOREPLY_DOMAIN}" for alias in ("900labs", "265666979+900labs")}
NOREPLY = re.compile(
    r"(?:[0-9]+\+)?([a-z0-9](?:[a-z0-9-]{0,37}[a-z0-9])?)@" + re.escape(NOREPLY_DOMAIN),
    re.I,
)
PUBLIC_ADDRESSES = ORG_NOREPLY | {"hello@900labs.com", "security@900labs.com"}
TRACKED_CACHE_NAMES = {
    ".git", "__pycache__", ".cache", ".mypy_cache", ".pytest_cache", ".ruff_cache",
    ".venv-docs", ".ds_store",
}
PRIVATE_ROOTS = {"wiki", "internal-wiki", "fixtures/private"}
TEXT_CONTROL = re.compile(r"[\x00-\x08\x0b\x0e-\x1f\x7f-\x9f]")
PATH_START = r"(?<![\w./\\-])"
LOCAL_ROOT = (
    r"(?:Users|home|root|Volumes|mnt|media|(?:private/|var/)?tmp|"
    r"workspaces?|worktrees?|scratch|dev/shm|run/user|var/folders|private/var)"
)
WORD_START = r"(?<![^\W_])"
WORD_END = r"(?![^\W_])"
NAME_WORD = r"[^\W\d_]+(?:['’.\-][^\W\d_]+)*"


def unicode_personal_name(match: re.Match) -> bool:
    name = match["name"]
    return not name.isascii() and all(not word[0].islower() for word in name.split())


PATTERNS = [
    *(rule for rule in scanner.PATTERNS if rule[0] != "local-path"),
    # The offline URL-boundary test uses one fixed OS path as a negative control.
    ("local-path", re.compile(
        PATH_START + rf"(?:/{LOCAL_ROOT}/[\w.%+~-]"
        r"|(?:[A-Z]:|%TEMP%|%TMP%|%USERPROFILE%|%LOCALAPPDATA%)[\\/]+[\w.%+~-]"
        r"|file:(?://localhost/+|/{3,})(?!etc/hostname(?=$|[\s\"'`]))[\w.%+~/-])", re.I,
    ), None),
    ("email", re.compile(
        r"(?<![\w.%+@-])[0-9]+@[A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?"
        r"\.(?P<tld>[A-Za-z]{2,})(?![\w.-])",
    ), lambda match: not scanner.email_tld_is_filename(match["tld"])),
    ("personal-name", re.compile(
        r"(?<![\w-])(?i:author|signed-off-by|co-authored-by|maintainer|reviewer|reporter|copyright)"
        rf"[ \t]*[:=][ \t]*(?P<name>{NAME_WORD}(?:[ \t]+{NAME_WORD}){{0,3}})",
    ), unicode_personal_name),
    ("machine-host", re.compile(
        WORD_START + r"[\w][\w-]*-(?:MacBook(?:-(?:Air|Pro))?|iMac|Mac-(?:Mini|Studio|Pro))"
        + WORD_END + "|" + WORD_START
        + r"(?:DESKTOP|LAPTOP|WIN)-(?=[A-Z0-9]*\d)[A-Z0-9]{5,}" + WORD_END, re.I,
    ), None),
    ("machine-host", re.compile(r"(?<![\\\w])\\\\[\w][\w-]*\\+[\w-]", re.I), None),
]


def local_markers() -> list[tuple[str, re.Pattern, None]]:
    generic = {
        "900db", "admin", "administrator", "appuser", "codex", "default",
        "development", "docker", "guest", "localhost", "unknown", "runner",
        "system", "worker",
    }
    candidates = []
    try:
        candidates.append(("machine-host", socket.gethostname().split(".", 1)[0]))
    except OSError:
        pass
    try:
        candidates.append(("local-identity", Path.home().name))
    except RuntimeError:
        pass
    return [
        (category, re.compile(WORD_START + re.escape(value) + WORD_END, re.I), None)
        for category, value in candidates
        if len(value) >= 5 and value.casefold() not in generic and not value.isdecimal()
    ]

# The exact synthetic controls and reviewed PNG assets, pinned by SHA-256 and
# path. Modified content at the same path loses the exception.
PINNED_ASSETS = {
    "scripts/fixtures/scanner/pos-credential-uri.md":
        "a6dfd6f7bbf65482b658341360066c3463d90c62ad5516f3fff5ddba875b1753",
    "scripts/fixtures/scanner/pos-email.md":
        "925bbb8abf71aa0ef6a1ea72a619cb51847d6278ddddc108f6567572244d7248",
    "scripts/fixtures/scanner/pos-local-path.md":
        "439dd3ead5435a5d564ae228d60fc7120fe499077bab038a5237a33899014a26",
    "scripts/fixtures/scanner/pos-machine-host.md":
        "779960b9c8adfe2a1b98b66c7a23b2a7a8d157df142bf273a51ea3e86a47ffc5",
    "scripts/fixtures/scanner/pos-personal-name.md":
        "a47b809f429c2a0c339ccf3baae3a5b77496083288b1bf969cf30a141605c493",
    "scripts/fixtures/scanner/pos-private-host-10.md":
        "003d7f00f75a087a77b3aacec414bfb990d7f5789ed7d371fd30c35ae1a67aef",
    "scripts/fixtures/scanner/pos-private-host-172.md":
        "e8fe9103f1050f2ef9681683077e77ab8b58a6b95899616ddc54295caba66a65",
    "scripts/fixtures/scanner/pos-private-host-192.md":
        "21b940e074b1a69bfe3003b0e5c0c5d2faeeeca03714eba270f9cebc7f5dee2e",
    "scripts/fixtures/scanner/pos-private-host-linklocal.md":
        "5f845d24bb789ea70bc703d45244d33fd7ca3b18cd60f5e7342bdd27c29d8c22",
    "scripts/fixtures/scanner/pos-private-host-suffix.md":
        "c5464e2675e9b9ff255c32e9e626e09624559cc36af7ccbbc0f3151717045a45",
    "scripts/fixtures/scanner/pos-secret.md":
        "00f4c1d4554f22313f4555bd0c84dc8bcb7103f30974800f1513690c04fa15f7",
    "src-tauri/icons/128x128.png":
        "459b2ff740797e9c98ea4f178f51387ef2d216832ee23e48e78e46b3d3ab0261",
    "src-tauri/icons/128x128@2x.png":
        "a0d3e60063980fcbcf2785c7522000ff48d0c65e4a9fba92ff39bfad50a55e43",
    "src-tauri/icons/32x32.png":
        "163fba0296b13d29ea797db14e798dd8cbf48b2149ae2b8299c851d4995569d1",
    "src-tauri/icons/icon.png":
        "f2714710d28a210cbc0c2235718945f2e6af2b3a9929aebd6f3afebc6ee21674",
}

MAX_OBJECT_SIZE = 16 * 1024 * 1024
MAX_PRINTED_FINDINGS = 50
GIT = [
    "git", "--no-pager", "-c", "core.fsmonitor=false", "-c", "core.commitGraph=false",
]
GIT_ENV = {
    **{key: value for key, value in os.environ.items()
       if key != "GIT_SHALLOW_FILE" and not key.startswith("GIT_TRACE")},
    "GIT_NO_REPLACE_OBJECTS": "1",
    "GIT_GRAFT_FILE": os.devnull,
    "GIT_NO_LAZY_FETCH": "1",
    "GIT_ALLOW_PROTOCOL": "",
    "GIT_OPTIONAL_LOCKS": "0",
    "GIT_TRACE2": "0",
    "GIT_TRACE2_EVENT": "0",
    "GIT_TRACE2_PERF": "0",
}


class CheckError(Exception):
    """The check cannot complete. Error messages must be fixed strings."""


class PrivateArgumentParser(argparse.ArgumentParser):
    def error(self, _message: str) -> None:
        self.exit(2, "git privacy check: invalid arguments (see --help)\n")


def git(*args: str, ok: tuple[int, ...] = (0,)) -> subprocess.CompletedProcess:
    result = subprocess.run(
        [*GIT, *args], env=GIT_ENV, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=False,
    )
    if result.returncode not in ok:
        raise CheckError(f"Git {args[0]} could not read the requested scope")
    return result


def checked_oid(raw: bytes) -> str:
    if OID.fullmatch(raw) is None:
        raise CheckError("Git returned an invalid object identifier")
    return raw.decode("ascii")


def resolve(revision: str) -> str:
    return checked_oid(git("rev-parse", "--verify", "--end-of-options", revision).stdout.strip())


def read_object(process: subprocess.Popen, oid: str, kind: bytes) -> bytes:
    process.stdin.write(oid.encode("ascii") + b"\n")
    process.stdin.flush()
    info = process.stdout.readline().split()
    if len(info) != 3 or info[0] != oid.encode("ascii") or info[1] != kind:
        raise CheckError("Git object is missing or has an unsupported type")
    if not info[2].isdigit():
        raise CheckError("Git returned an invalid object length")
    size = int(info[2])
    if size > MAX_OBJECT_SIZE:
        raise CheckError("Git object exceeds the privacy check size limit")
    data = process.stdout.read(size)
    if len(data) != size or process.stdout.read(1) != b"\n":
        raise CheckError("Git object could not be read completely")
    return data


def decode_text(data: bytes) -> str | None:
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        return None
    return None if TEXT_CONTROL.search(text) else unicodedata.normalize("NFC", text)


def public_identity(value: str, patterns: list) -> str | None:
    match = IDENTITY.fullmatch(value)
    if match is None:
        return None
    name = match[1].casefold()
    email = match[2].casefold()
    if name in ORG_NAMES and email in ORG_NOREPLY:
        return email
    alias = NOREPLY.fullmatch(email)
    if alias and alias[1] == name and not any(
        scanner.text_findings([match[1]], allowed_match, patterns)
    ):
        return email
    return None


def allowed_match(value: str, category: str) -> bool:
    if category == "email" and value.casefold() in PUBLIC_ADDRESSES:
        return True
    return scanner.is_allowlisted(value, category, [])


class PrivacyCheck:
    def __init__(self, process: subprocess.Popen):
        self.process = process
        self.patterns = PATTERNS + local_markers()
        self.findings = 0
        self.trees_seen: set[str] = set()
        self.entries_seen: set[tuple[bytes, str, bytes]] = set()
        self.blob_findings: dict[str, tuple[str, dict[str, int | None]]] = {}

    def report(self, category: str, location: str, line: int | None = None) -> None:
        # Only trusted field labels, validated object IDs, and line numbers.
        self.findings += 1
        if self.findings <= MAX_PRINTED_FINDINGS:
            line_label = f" line {line}" if line else ""
            print(f"{category}  {location}{line_label}  <MASKED>")

    def scan_text(self, text: str, location: str, *, identity_trailers: bool = False) -> None:
        for number, line in enumerate(text.splitlines(), 1):
            address = None
            if identity_trailers:
                trailer = IDENTITY_TRAILER.fullmatch(line)
                if trailer:
                    address = public_identity(trailer[1], self.patterns)
                if trailer and address is None:
                    self.report("identity-trailer", location, number)
            for category, _, _ in scanner.text_findings(
                [line],
                lambda value, category: (
                    (category == "email" and value.casefold() == address)
                    or allowed_match(value, category)
                ),
                self.patterns,
            ):
                self.report(category, location, number)

    def commit(self, oid: str) -> str:
        data = read_object(self.process, oid, b"commit")
        raw_headers, separator, raw_message = data.partition(b"\n\n")
        headers = decode_text(raw_headers)
        if not separator or headers is None:
            raise CheckError("commit metadata could not be read as UTF-8")
        tree, _, other_headers = headers.partition("\n")
        if not tree.startswith("tree "):
            raise CheckError("commit metadata has no tree identifier")
        tree_oid = checked_oid(tree[5:].encode("utf-8"))

        seen = set()
        for header in other_headers.split("\n"):
            key, _, content = header.partition(" ")
            location = f"commit header {oid}"
            if key in {"author", "committer"}:
                if key in seen:
                    raise CheckError("Git commit has duplicate identity headers")
                seen.add(key)
                identity = DATED_IDENTITY.fullmatch(content)
                if identity is None or public_identity(identity[1], self.patterns) is None:
                    self.report(f"commit-{key}", f"commit {oid}")
            elif key != "parent":
                self.scan_text(header, location)
        if seen != {"author", "committer"}:
            raise CheckError("Git commit is missing an identity header")

        message = decode_text(raw_message)
        if message is None:
            self.report("non-text", f"commit message {oid}")
        else:
            self.scan_text(message, f"commit message {oid}", identity_trailers=True)
        return tree_oid

    def snapshot(self, raw_entries: bytes, source: str, *, index: bool = False) -> None:
        for record in raw_entries.split(b"\0"):
            if not record:
                continue
            fields, separator, path = record.partition(b"\t")
            parts = fields.split()
            if not separator or not path or len(parts) != 3:
                raise CheckError("Git returned a malformed snapshot entry")
            if index:
                mode, raw_oid, stage = parts
                if stage != b"0":
                    raise CheckError("Git index has unresolved entries")
            else:
                mode, _, raw_oid = parts
            oid = checked_oid(raw_oid)
            entry = (mode, oid, path)
            if entry not in self.entries_seen:
                self.entries_seen.add(entry)
                self.entry(mode, oid, path, source)

    def entry(self, mode: bytes, oid: str, raw_path: bytes, source: str) -> None:
        path = decode_text(raw_path)
        path_location = f"file path ({source}, object {oid})"
        if path is None or not path.isprintable():
            self.report("invalid-path", path_location)
        else:
            self.scan_text("/" + path, path_location)
            lower = path.casefold()
            parts = lower.split("/")
            if (
                any(part in {"", ".", ".."} or part.rstrip(" .") in TRACKED_CACHE_NAMES
                    for part in parts)
                or any(part.endswith((".pyc", ".pyo")) for part in parts)
                or any(lower == root or lower.startswith(root + "/") for root in PRIVATE_ROOTS)
            ):
                self.report("blocked-path", path_location)

        if mode == b"040000":
            return
        if mode not in {b"100644", b"100755"}:
            self.report("unsupported-file-mode", path_location)
            return
        content_location = f"blob ({source}, object {oid})"
        if oid not in self.blob_findings:
            data = read_object(self.process, oid, b"blob")
            text = decode_text(data)
            findings: dict[str, int | None] = {}
            if text is None:
                findings["non-text"] = None
            else:
                for category, number, _ in scanner.text_findings(
                    text.splitlines(), allowed_match, self.patterns,
                ):
                    findings.setdefault(category, number)
            self.blob_findings[oid] = (hashlib.sha256(data).hexdigest(), findings)
        digest, findings = self.blob_findings[oid]
        if PINNED_ASSETS.get(path) == digest:
            return
        if path is not None and path.casefold().endswith(".png"):
            self.report("unreviewed-asset", content_location)
        for category, line in findings.items():
            self.report(category, content_location, line)

    def history(self, revision: str, base_revision: str | None) -> None:
        if git("rev-parse", "--is-shallow-repository").stdout != b"false\n":
            raise CheckError("full Git history is required")
        head = resolve(revision)
        if git("cat-file", "-t", head).stdout != b"commit\n":
            raise CheckError("head must identify a commit directly")

        commits = [head]
        if base_revision is None:
            scope = [head]
        else:
            base = resolve(base_revision)
            if git("cat-file", "-t", base).stdout != b"commit\n":
                raise CheckError("base must identify a commit directly")
            if git("merge-base", "--is-ancestor", base, head, ok=(0, 1)).returncode != 0:
                raise CheckError("base must be an ancestor of head")
            scope = [head, "^" + base]
        for raw_oid in git("rev-list", "--topo-order", *scope, "--").stdout.splitlines():
            oid = checked_oid(raw_oid)
            if oid != head:
                commits.append(oid)

        for commit in commits:
            tree = self.commit(commit)
            if tree not in self.trees_seen:
                self.trees_seen.add(tree)
                entries = git("ls-tree", "--full-tree", "-r", "-t", "-z", tree).stdout
                self.snapshot(entries, f"commit {commit}")


def read_pr_text(path: Path) -> str | None:
    # Do not open a device, stream, or symlink as a draft.
    if not stat.S_ISREG(path.lstat().st_mode):
        raise CheckError("the PR draft must be a regular file")
    flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_NOFOLLOW", 0)
    with os.fdopen(os.open(path, flags), "rb") as draft:
        if not stat.S_ISREG(os.fstat(draft.fileno()).st_mode):
            raise CheckError("the PR draft must be a regular file")
        data = draft.read(MAX_OBJECT_SIZE + 1)
    if len(data) > MAX_OBJECT_SIZE:
        raise CheckError("PR draft exceeds the privacy check size limit")
    text = decode_text(data)
    if text is not None and not text.removeprefix("\ufeff").strip():
        raise CheckError("PR draft is empty")
    return text


def main(argv: list[str] | None = None) -> int:
    parser = PrivateArgumentParser(description=__doc__, allow_abbrev=False)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--head", metavar="REV", help="commit to scan (default: HEAD)")
    mode.add_argument("--index", action="store_true", help="scan the Git index without history")
    parser.add_argument("--base", metavar="REV", help="exclude this ancestor's history")
    parser.add_argument("--pr-text", type=Path, metavar="FILE", help="scan a draft PR title and body")
    parser.add_argument("--ref-name", action="append", default=[], metavar="REF",
                        help="scan an outbound branch or tag name (repeatable)")
    args = parser.parse_args(argv)
    if args.index and args.base is not None:
        parser.error("incompatible scopes")

    try:
        with subprocess.Popen(
            [*GIT, "cat-file", "--batch"], env=GIT_ENV, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        ) as process:
            check = PrivacyCheck(process)
            try:
                if args.index:
                    entries = git("ls-files", "--stage", "--full-name", "-z", "--", ":/").stdout
                    check.snapshot(entries, "index", index=True)
                else:
                    check.history(args.head if args.head is not None else "HEAD", args.base)
                for ref in args.ref_name:
                    text = decode_text(os.fsencode(ref))
                    if text is None:
                        check.report("non-text", "outbound ref")
                    else:
                        check.scan_text("/" + text, "outbound ref")
                if args.pr_text is not None:
                    text = read_pr_text(args.pr_text)
                    if text is None:
                        check.report("non-text", "PR draft")
                    else:
                        check.scan_text(text, "PR draft", identity_trailers=True)
            except BaseException:
                process.kill()
                raise
            else:
                process.stdin.close()
                if process.wait():
                    raise CheckError("Git object reader failed")
    except CheckError as error:
        print(f"git privacy check: {error}", file=sys.stderr)
        return 2
    except (OSError, ValueError, UnicodeError):
        print("git privacy check: could not read the requested Git scope or PR draft",
              file=sys.stderr)
        return 2

    if check.findings:
        print(f"git privacy check: {check.findings} finding(s)", file=sys.stderr)
        return 1
    print("git privacy check: ok", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
