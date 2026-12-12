#!/usr/bin/env bash
# Keep the boundary command and source builder on the same manifest parser.
set -euo pipefail
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec python3 "$script_dir/package_source.py" "$@"
