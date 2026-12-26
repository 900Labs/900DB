#!/usr/bin/env python3
"""Check literal build markers in the unsigned local macOS app without logging matches."""

from __future__ import annotations

import getpass
import hashlib
import os
from pathlib import Path
import plistlib
import socket
import stat
import subprocess
import sys


EXECUTABLE = "db900db-desktop"
BINARY = "Contents/MacOS/" + EXECUTABLE
INFO = "Contents/Info.plist"
ICON = "Contents/Resources/900DB.icns"
LIMITS = {BINARY: 128 << 20, INFO: 64 << 10, ICON: 8 << 20}
CHUNK = 512 << 10


class Finding(Exception):
    pass


def markers() -> set[bytes]:
    home = Path.home()
    names = {getpass.getuser(), home.name, socket.gethostname().split(".")[0]}
    if sys.platform == "darwin":
        import pwd

        account = pwd.getpwuid(os.getuid())
        names.update((account.pw_name, account.pw_gecos.split(",")[0]))
        for key in ("ComputerName", "LocalHostName", "HostName"):
            result = subprocess.run(
                ["/usr/sbin/scutil", "--get", key], capture_output=True, text=True, timeout=5,
            )
            if result.returncode == 0:
                names.add(result.stdout.strip())

    # Avoid generic words in binary data. Home paths are checked independently.
    generic = {
        "900db", "admin", "administrator", "build", "builder", "codex", "default",
        "development", "docker", "guest", "localhost", "macbook", "runner", "system",
        "unknown", "worker",
    }
    values = {s for s in names if len(s) >= 5 and not s.isdecimal() and s.lower() not in generic}
    values.update({
        "/users/", "/home/", "/root/", "/volumes/", "/private/var/", "/var/folders/",
        "/tmp/", "/opt/homebrew/", "/applications/xcode.app/", "/.cargo/registry/",
        "internal-wiki", "wiki/",
    })
    for path in (home, Path(__file__).resolve().parents[1], Path.cwd(),
                 Path(os.environ.get("CARGO_HOME") or home / ".cargo"),
                 Path(os.environ.get("CARGO_TARGET_DIR") or "target")):
        for location in (path.absolute(), path.resolve()):
            if location != location.parent:
                values.add(location.as_posix() + "/")
    # Search bytes directly so an odd offset or invalid neighboring text cannot
    # hide a UTF-16 literal. Normalize ASCII case and separators on both sides.
    return {s.replace("\\", "/").encode(codec).lower() for s in values
            for codec in ("utf-8", "utf-16le", "utf-16be")}


def fingerprint(info: os.stat_result) -> tuple[int, ...]:
    # Reading the file can update its access time.
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def manifest(root: Path) -> dict[str, tuple[int, ...]]:
    """Only these directories and files are expected in a local app."""
    result = {}
    for folder, expected in {
        "": {"Contents"}, "Contents": {"MacOS", "Resources", "Info.plist"},
        "Contents/MacOS": {EXECUTABLE}, "Contents/Resources": {"900DB.icns"},
    }.items():
        directory = root / folder
        if not stat.S_ISDIR(directory.lstat().st_mode):
            raise ValueError
        with os.scandir(directory) as entries:
            for entry in entries:
                if entry.name not in expected:
                    raise ValueError
                expected.remove(entry.name)
        if expected:
            raise ValueError
    for name, limit in LIMITS.items():
        info = (root / name).lstat()
        if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
                or not 0 < info.st_size <= limit):
            raise ValueError
        if name == BINARY and os.name == "posix" and not info.st_mode & 0o111:
            raise ValueError
        result[name] = fingerprint(info)
    return result


def check_header(name: str, data: bytes, size: int) -> None:
    if name == INFO:
        info = plistlib.loads(data)
        if (info.get("CFBundleExecutable") != EXECUTABLE
                or info.get("CFBundleIdentifier") != "com.db900db.desktop"):
            raise ValueError
    if name == ICON and (data[:4] != b"icns" or int.from_bytes(data[4:8], "big") != size):
        raise ValueError
    # The native build has a 64-bit, little-endian Mach-O executable.
    if name == BINARY and (size < 32 or data[:4] != b"\xcf\xfa\xed\xfe"
                           or int.from_bytes(data[12:16], "little") != 2):
        raise ValueError


def scan(root: Path) -> str:
    if root.name != "900DB.app" or ".." in root.parts:
        raise ValueError
    needles = markers()
    overlap = max(map(len, needles)) - 1
    files = manifest(root)
    digest = hashlib.sha256()
    for name, info in files.items():
        with (root / name).open("rb") as stream:
            opened = os.fstat(stream.fileno())
            if fingerprint(opened) != info:
                raise ValueError
            remaining = opened.st_size
            tail = b""
            while remaining:
                block = stream.read(min(CHUNK, remaining))
                if not block:
                    raise ValueError
                data = tail + block.lower().replace(b"\\", b"/")
                if any(marker in data for marker in needles):
                    raise Finding
                if remaining == opened.st_size:
                    check_header(name, block, remaining)
                if name == BINARY:
                    digest.update(block)
                tail = data[-overlap:]
                remaining -= len(block)
            if stream.read(1):
                raise ValueError
    if manifest(root) != files:
        raise ValueError
    return digest.hexdigest()


def main(args: list[str]) -> int:
    try:
        path, = args
        digest = scan(Path(path))
    except Finding:
        print("app privacy: private marker found. Keep the bundle local.", file=sys.stderr)
        return 1
    except Exception:
        # Never include paths, raw matches, parser errors or native diagnostics.
        print("app privacy: check incomplete. Verify the local app layout and rebuild.", file=sys.stderr)
        return 2
    print(f"app privacy: ok (3 files, executable sha256={digest})")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
