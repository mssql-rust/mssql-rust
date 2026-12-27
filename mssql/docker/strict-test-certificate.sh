#!/bin/sh
# Issue a localhost leaf using the repository's throwaway test CA and
# existing test key. Write only the public certificate to stdout.
set -eu
cd "$(dirname "$0")/certs"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/mssql-strict.XXXXXX")
trap 'rm -rf "$tmp"' EXIT INT TERM
cat >"$tmp/extensions" <<'EOF'
subjectAltName=DNS:localhost
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature,keyEncipherment
extendedKeyUsage=serverAuth
EOF
openssl req -new -key server.key -subj /CN=localhost -out "$tmp/request"
openssl x509 -req -in "$tmp/request" -CA customCA.crt -CAkey customCA.key \
  -passin file:passphrase.txt -set_serial "0x$(openssl rand -hex 16)" \
  -days 397 -extfile "$tmp/extensions" -out "$tmp/leaf"
openssl verify -CAfile customCA.crt -purpose sslserver -verify_hostname localhost "$tmp/leaf" >&2
cat "$tmp/leaf"
