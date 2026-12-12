<!-- SYNTHETIC FIXTURE for scripts/scan-sensitive.py (private-host: RFC1918 192.168/16). -->
<!-- Planted trigger only. Contains NO real host. Values synthetic. -->
<!-- This is the highest-value private-host leak for a DB tool. Discriminating -->
<!-- on its own: this file MUST trip with a MASKED report; raw value absent. -->
<!-- (Regression guard: the pre-P1 regex silently did NOT trip 192.168.x.x.) -->

# Synthetic private-host fixture — RFC1918 192.168/16

A planted LAN db node (synthetic):

- LAN db node: 192.168.50.22
