<!-- SYNTHETIC FIXTURE for scripts/scan-sensitive.py (category: secret). -->
<!-- Planted triggers only. Contains NO real secret/token/key. Values synthetic. -->
<!-- NOTE: planted values intentionally avoid the literal token "synthetic" so the -->
<!-- scanner's placeholder heuristic does NOT excuse them; they must trip. -->
<!-- Expected: scan MUST report secret for EACH shape with the value MASKED; raw absent. -->

# Synthetic secret fixture (PEM + token shapes)

Planted secret shapes (synthetic, non-placeholder):

- PEM private key header:
  -----BEGIN RSA PRIVATE KEY-----
- GitHub token: ghp_AAAA1111BBBB2222CCCC3333DDDD4444EEEE5555
- Stripe key: sk-synthkey1234567890abcdefghij
- Slack token: xoxb-synthbot-1234567890abcdef
- AWS key id: AKIASYNTH12345678901
- Password assignment: password=synthpass9K2mXy
- API key assignment: api_key: synthkeyABCDE1234567890+==
