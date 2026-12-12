<!-- SYNTHETIC FIXTURE for scripts/scan-sensitive.py (category: credential-uri). -->
<!-- Planted trigger only. Contains NO real credential. Values synthetic. -->
<!-- The planted password does NOT contain the "synthetic" token so it is not a -->
<!-- placeholder; the host is non-RFC-2606 so the scanner trips. -->
<!-- Expected: scan MUST report credential-uri with the URI MASKED; raw value absent. -->

# Synthetic credential-URI fixture

A planted scheme://user:pass@host credential URI (synthetic, non-safe host):

- Connection string: postgres://synthuser:synthpass9K2m@dbhost-synth.demo:5432/db
