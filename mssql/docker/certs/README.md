Certificate generation
----------------------

These are throwaway, test-only certificates. Nothing trusts them outside
the tests.

### SQL Server container (`server.*`, `customCA.*`)

The test SQL Server image uses `server.crt` and `server.key`, signed by
`customCA.crt`. To create them from scratch:

    ./generate-ca.sh
    ./generate-signed-cert.sh server 397

The first script creates the signing certificate if there is none. The
second creates a certificate with the given name and validity in days,
signed by `customCA.crt`. Rebuild the image afterwards
(`../test-server.sh down && ../test-server.sh up`).

### Local TLS test servers (`mtls/`)

`tests/tls_local.rs`, `tests/tls_trust_native.rs` and the TLS backend
unit tests use `mtls/`. Run `mtls/generate.sh` to regenerate the whole set.
Its CA key is deleted after signing, so `mtls/ca.pem` changes each time.

### Validity and renewal

Leaf certificates are issued for 397 days. macOS rejects TLS server
certificates valid for longer ("The validity period in the certificate
exceeds the maximum allowed"), so longer-lived ones fail the native-tls
tests there.

Current expiry dates:

- `customCA.crt`: 2027-11-14. Renew everything before this date. To renew
  the CA, delete `customCA.*` and run both commands above.
- `server.crt`: 2027-12-31. It can't be used after its CA expires.
- `mtls/`: leaves 2027-12-31, CA 2036.

Check a date with `openssl x509 -in server.crt -noout -enddate`.
