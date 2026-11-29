#!/usr/bin/env bash
# Regenerates every certificate in this directory: a throwaway test CA, a
# `localhost` server certificate, and a client certificate for mutual TLS.
#
# The CA key is deleted after signing, so renewing means running this again
# and committing all the files it writes. ca.pem changes each time.
#
# The leaf certificates are valid for 397 days. macOS rejects TLS server
# certificates valid for longer ("The validity period in the certificate
# exceeds the maximum allowed"), which made the native-tls tests fail there.
#
# Usage: ./generate.sh   (from any directory)

set -euo pipefail

cd "$(dirname "$0")"

DAYS=397
PASSWORD=test-password
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 3650 \
  -subj "/CN=mssql-test-mtls-ca" \
  -addext "basicConstraints=critical,CA:TRUE" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -keyout "$work/ca.key" -out ca.pem

# leaf NAME SUBJECT EXTENSIONS
leaf() {
  openssl req -newkey rsa:2048 -nodes -sha256 -subj "$2" \
    -keyout "$1.key" -out "$work/$1.csr"
  printf '%s\n' "$3" > "$work/$1.ext"
  openssl x509 -req -in "$work/$1.csr" -sha256 -days "$DAYS" \
    -CA ca.pem -CAkey "$work/ca.key" -set_serial "0x$(openssl rand -hex 16)" \
    -extfile "$work/$1.ext" -out "$1.pem"
  openssl pkcs12 -export -inkey "$1.key" -in "$1.pem" \
    -passout "pass:$PASSWORD" -out "$1.p12"
}

leaf server "/CN=localhost" "basicConstraints=CA:FALSE
keyUsage=critical,digitalSignature,keyEncipherment
extendedKeyUsage=serverAuth
subjectAltName=DNS:localhost"

leaf client "/CN=mssql-test-client" "basicConstraints=CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=clientAuth"

openssl x509 -in server.pem -noout -enddate
