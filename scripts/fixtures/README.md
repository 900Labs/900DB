# Boundary-gate fixtures (SPRINT-005 / M0-03)

Every file in this tree is **SYNTHETIC**. It contains NO real personal
information, machine identity, local path, secret, host, or internal-wiki
material. Planted values use RFC-2606 reserved hosts (`example.com`,
`host.invalid`) where a host is needed for *safe* examples, and clearly fake
non-safe values (synthetic Windows-style hostnames, private-range IPs, and
`*.local` names) where a trigger is needed to prove a gate fires.

Only the designated positive scanner samples are excluded from default and
directory scans. The scanner checks other fixture files, including database
seeds and desktop test inputs. Each positive fixture is exercised
by passing the **file explicitly** (`--path <file>`), which overrides the
exclusion by design.

## Layout

- `scanner/pos-*.md` — one planted positive per scanner detection category
  (local-path, email, personal-name, machine-host, private-host,
  credential-uri, secret/PEM/token). Private-host is split into one positive
  per sub-category (`pos-private-host-10/192/172/linklocal/suffix.md`) so each
  RFC1918 block and the link-local/internal-suffix arms are independently
  discriminating (regression guard for the P1 fix: 192.168/16 and 172.16/12
  must trip on their own). Each MUST trip with a MASKED report; the raw planted
  value MUST be absent from the output.
- `scanner/neg-clean.md` — clean negative fixture; MUST NOT trip.
- `allowlist/bad-allowlist*.txt` — release-allowlist manifests that would let a
  forbidden path into a release; `verify-package-allowlist.sh` MUST reject them.
  The good manifest is `../../package-allowlist.txt` (passes).
- `truth-status/overclaim.md` — claims a capability is "supported" with no
  pre-release framing; `check-public-truth-status.sh` MUST reject it.
- `truth-status/underclaim.md` — denies that any application functionality
  exists; the gate MUST reject it.
- `truth-status/truthful.md` — pre-release framed; the gate MUST accept it.

See the sprint verification record for the exact commands and actual output.
