<!-- SYNTHETIC NEGATIVE FIXTURE for scripts/scan-sensitive.py. -->
<!-- Contains ONLY safe/placeholder/org-allowlisted values. -->
<!-- Expected: scan MUST report NOTHING (exit 0). -->

# Synthetic clean (negative) fixture

This file deliberately uses only values the scanner treats as safe:

- Reserved doc hosts (RFC-2606): example.com, host.invalid, example.invalid
- Org identity (allowlisted): 900 Labs, 900labs.com
- Placeholder slots: password=changeme, token=<MASKED>, api_key: ${PLACEHOLDER}
- Canonical example password: hunter2
- Synthetic-marked test value (project convention): hunter2-synthetic
