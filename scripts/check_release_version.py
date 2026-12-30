#!/usr/bin/env python3
"""Check release metadata in the source tree and optionally a built macOS app."""

import argparse
import json
from pathlib import Path
import plistlib
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
IDENTIFIER = "com.db900db.desktop"
EXECUTABLE = "db900db-desktop"


class Mismatch(Exception):
    """Report only the affected file or field, never its contents."""


def require(condition, label):
    if not condition:
        raise Mismatch(label)


def unique_fields(pairs):
    result = dict(pairs)
    require(len(pairs) == len(result), "duplicate JSON field")
    return result


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_fields)


def check_cargo(root, release):
    # Let Cargo resolve inherited fields without downloading dependencies.
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"],
        cwd=root, capture_output=True, timeout=60, check=True,
    )
    metadata = json.loads(result.stdout)
    members = {p["name"]: p["version"] for p in metadata["packages"]}
    require(EXECUTABLE in members and len(members) == len(metadata["workspace_members"])
            and all(version == release for version in members.values()), "Cargo workspace")

    # --no-deps ignores a stale lockfile. Compare the generated local records
    # directly, including duplicates. Cargo's normal locked build checks dependencies.
    lock = (root / "Cargo.lock").read_text(encoding="utf-8")
    records = re.findall(
        r'^\[\[package\]\]\nname = "(db900db-[^"\n]+)"\nversion = "([^"\n]+)"$',
        lock, re.MULTILINE,
    )
    require(sorted(records) == sorted(members.items()), "Cargo.lock")


def check_deployment(app, minimum):
    # A default plist can advertise an earlier system than the Mach-O loader accepts.
    output = subprocess.check_output(
        ["xcrun", "vtool", "-show-build", app / "Contents" / "MacOS" / EXECUTABLE],
        stderr=subprocess.PIPE, timeout=30, text=True,
    )
    versions = re.findall(r"^\s*minos\s+(\S+)", output, re.MULTILINE)

    def components(value):
        parts = [int(p) for p in value.split(".")]
        return parts + [0] * (3 - len(parts))

    require(versions and all(components(v) == components(minimum) for v in versions),
            "Mach-O deployment target")


def check(root, app=None):
    release = read_json(root / "package.json")["version"]
    marketing = re.split("[-+]", release, maxsplit=1)[0]
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", marketing), "marketing version")
    lock = read_json(root / "package-lock.json")
    require(lock["version"] == lock["packages"][""]["version"] == release, "package-lock.json")
    check_cargo(root, release)

    tauri = root / "src-tauri"
    config = read_json(tauri / "tauri.conf.json")
    require(config["version"] == release and config["identifier"] == IDENTIFIER, "tauri.conf.json")
    build = config["bundle"]["macOS"]["bundleVersion"]
    require(isinstance(build, str) and re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", build),
            "macOS bundleVersion")
    minimum = config["bundle"]["macOS"]["minimumSystemVersion"]
    require(isinstance(minimum, str) and re.fullmatch(r"[0-9]+(?:\.[0-9]+){1,2}", minimum),
            "macOS minimumSystemVersion")
    fields = {
        "LSMinimumSystemVersion": minimum,
        "CFBundleShortVersionString": marketing,
        "DB900DBReleaseVersion": release,
        "CFBundleVersion": build,
        "CFBundleIdentifier": IDENTIFIER,
        "CFBundleExecutable": EXECUTABLE,
    }
    source = plistlib.loads((tauri / "Info.plist").read_bytes())
    # Check overrides as well as the two fields the merge file must supply.
    for field, expected in fields.items():
        if field in source or field in ("CFBundleShortVersionString", "DB900DBReleaseVersion"):
            require(source.get(field) == expected, "source " + field)
    if app is not None:
        built = plistlib.loads((app / "Contents" / "Info.plist").read_bytes())
        for field, expected in fields.items():
            require(built.get(field) == expected, "built " + field)
        if sys.platform == "darwin":
            check_deployment(app, minimum)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, help="also check the Info.plist inside 900DB.app")
    args = parser.parse_args(argv)
    try:
        check(ROOT, args.app)
    except Mismatch as error:
        print(f"release version: mismatch in {error}", file=sys.stderr)
        return 1
    except Exception:
        print("release version: incomplete. Check Cargo, manifests and plist files.", file=sys.stderr)
        return 2
    print("release version: ok (source and app)" if args.app else "release version: ok (source)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
