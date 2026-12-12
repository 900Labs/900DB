#!/usr/bin/env bash
# SPRINT-016 M0-10 deterministic test PKI generator.
#
# Generates a DISPOSABLE test CA and a postgres server certificate with FIXED
# subjects (CN=synthetic-fixture-ca, CN=synthetic-postgres) and 3650-day
# validity. These are synthetic throwaway certificates for local fixture
# containers only: never used for anything real, never committed (generated
# artifacts are gitignored; only this script is tracked).
#
# Requires: openssl (3.x). No network access, no randomness in subjects or
# validity; key material is of course cryptographically random by necessity.

set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$DIR"

CA_KEY="synthetic-fixture-ca.key"
CA_CRT="synthetic-fixture-ca.crt"
SRV_KEY="synthetic-postgres.key"
SRV_CSR="synthetic-postgres.csr"
SRV_CRT="synthetic-postgres.crt"
SRV_EXT="synthetic-postgres.ext"

if [ ! -f "$CA_CRT" ]; then
    openssl req -x509 -newkey rsa:2048 -nodes -sha256 \
        -keyout "$CA_KEY" -out "$CA_CRT" -days 3650 \
        -subj "/CN=synthetic-fixture-ca" \
        -addext "basicConstraints=critical,CA:TRUE" \
        -addext "keyUsage=critical,keyCertSign,cRLSign"
else
    echo "existing $CA_CRT kept (delete fixtures/tls/* to regenerate)"
fi

printf 'basicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n' > "$SRV_EXT"

openssl req -newkey rsa:2048 -nodes -sha256 \
    -keyout "$SRV_KEY" -out "$SRV_CSR" \
    -subj "/CN=synthetic-postgres"

openssl x509 -req -sha256 \
    -in "$SRV_CSR" \
    -CA "$CA_CRT" -CAkey "$CA_KEY" -CAcreateserial \
    -out "$SRV_CRT" -days 3650 -extfile "$SRV_EXT"

chmod 600 "$CA_KEY" "$SRV_KEY"
chmod 644 "$CA_CRT" "$SRV_CRT"

echo "generated test PKI in $DIR:"
openssl x509 -in "$CA_CRT" -noout -subject -enddate
openssl x509 -in "$SRV_CRT" -noout -subject -enddate
