<!-- SYNTHETIC FIXTURE for scripts/scan-sensitive.py (private-host: RFC1918 172.16/12). -->
<!-- Planted triggers only. Contains NO real host. Values synthetic. -->
<!-- Covers both edges of the /12 block (lowest and highest valid subnets). -->
<!-- Discriminating on its own: this file MUST trip with a MASKED report. -->
<!-- (Regression guard: the pre-P1 regex silently did NOT trip 172.16-31.x.x.) -->

# Synthetic private-host fixture — RFC1918 172.16/12

Planted 172.16/12 hosts (synthetic), covering both block edges:

- Low edge host: 172.16.0.1
- High edge host: 172.31.255.255
