# TLS trust configuration

How the `mssql` crate decides which server certificates to trust, and which
TLS settings a caller may override. These rules exist because this fork's
mission is security maintenance. A trust setting that behaves differently
on different backends, or that something else can silently override, is a
vulnerability even when each line of code looks correct.

The key words MUST, MUST NOT, SHOULD and MAY follow RFC 2119 and RFC 8174.
Requirements are cited by ID (for example `TLS-TRUST-3`).

## Requirements

- **TLS-TRUST-1. One trust source per `Config`.** `trust_cert`,
  `trust_cert_ca`, `trust_cert_ca_only`, any bundle variant, and any
  caller-supplied verifier are mutually exclusive. Setting a second one
  MUST panic, as the existing setters do, or return an error. It MUST NOT
  silently replace or ignore the first. A connection-string
  `TrustServerCertificate*` key that conflicts with an API setting is a
  conflict too.
  Among the spellings of one key in a connection string, an ADO.NET string
  MUST use the last. A JDBC string, whose order is lost in parsing, MUST
  reject different values.
- **TLS-TRUST-2. Same meaning on every backend.** A trust setting MUST
  behave the same on rustls, native-tls and vendored-openssl. A backend that
  cannot provide the behaviour MUST NOT compile the setting (cfg-gate it)
  and MUST NOT silently fall back to a different behaviour. The docs MUST
  name which backends support each setting.
- **TLS-TRUST-3. Additive vs. pinned.** `trust_cert_ca*` adds to the
  system roots. `trust_cert_ca_only*` trusts only the configured CA(s),
  with no system roots. An empty or unparsable bundle MUST be an error, not
  an empty trust set and not a silent "add nothing".
- **TLS-TRUST-4. The crate controls protocol versions and ALPN.** TLS 1.3
  MUST be offered only for `EncryptionLevel::Strict` (TDS 8.0). Every other
  level uses the TDS 7.x PRELOGIN-wrapped handshake, which breaks on 1.3;
  that was verified live on SQL Server 2022. Strict MUST send exactly the
  `tds/8.0` ALPN protocol. No caller-supplied configuration may change
  either.
- **TLS-TRUST-5. Caller-supplied TLS components.** If the crate accepts
  caller-supplied rustls components (a certificate verifier, a
  `CryptoProvider`, a client-certificate resolver), it MUST still build the
  `ClientConfig` itself, so that TLS-TRUST-4 holds. Accepting a complete
  caller-built `ClientConfig` violates TLS-TRUST-4, because rustls 0.23
  doesn't let the crate inspect or narrow its versions.
- **TLS-TRUST-6. Disabling verification is explicit and loud.**
  `trust_cert()` (no verification) MUST stay a separate, explicitly named
  call. Examples and docs MUST NOT use it against a server that has a
  publicly valid certificate (for example Azure SQL).
- **TLS-TRUST-7. No downgrade for end-of-life servers.** The crate MUST
  NOT add TLS 1.0/1.1 support or a hostname-verification bypass to reach
  end-of-life SQL Server versions. See issues.md #381 and #364.
  `host_name_in_certificate` is the supported way to verify against a
  different name.
- **TLS-TRUST-8. Tests.** Each trust setting MUST have a test on every
  backend that supports it, showing that a certificate outside the
  configured trust is rejected. The pinned (`_only`) settings MUST also have
  a test showing that a certificate trusted only by the system store is
  rejected.
- **TLS-TRUST-9. Honor explicit encryption requests.** A build without a
  TLS backend MUST reject every `Config::encryption` level except
  `NotSupported` before sending PRELOGIN, and if `NotSupported` is configured
  and the server's PRELOGIN response demands encryption (`Off`, `On`, or
  `Required`), the driver MUST fail with `Error::Tls` before sending
  `LOGIN7`. `Off` requests an encrypted login. The no-backend default and
  connection-string opt-outs (`encrypt=false` or `encrypt=DANGER_PLAINTEXT`)
  select `NotSupported`.

## Conformance on 2026-11-29

Known gaps, each tracked as work rather than accepted:

- TLS-TRUST-2/3: conform. `trust_cert_ca_only` and
  `trust_cert_ca_bundle_only` work on every backend. Before, pinning was
  rustls-only (issues.md #471).
- TLS-TRUST-8: partial. The pinned settings are tested on rustls
  (`tests/tls_local.rs`) and on vendored-openssl, including rejection of a
  system-trusted certificate (`tests/tls_trust_native.rs`). native-tls
  runs that test only where it uses OpenSSL (Linux CI). Its accept test
  runs everywhere, macOS included, since the test certificates became
  short-lived. SChannel cannot be pointed at a test system store, so on
  Windows only the rejection tests run.
- TLS-TRUST-4: conforms on all three backends since 2026-12-08. rustls,
  native-tls and vendored-openssl require TLS 1.2, cap at 1.2 below
  Strict, and ask for `tds/8.0` on Strict. vendored-openssl now builds its
  connector on the `openssl` crate directly, because `opentls` 0.2.1 made
  `max_protocol_version` a no-op and didn't expose ALPN. The
  `client_hello_tests` in `native_tls_stream.rs` and
  `opentls_tls_stream.rs` read the ClientHello each level sends. On macOS,
  native-tls (Secure Transport) offers at most TLS 1.2 even on Strict.
  Live Strict (TDS 8.0) logins verified on 2026-12-08 against SQL Server
  2025 CU11 on Windows Server 2025, whose certificate now comes from the
  repo's test CA (`bin/install-windows-server-2025-…-qemu.sh`).
  `tests/strict.rs` passes on all three backends with the CA pinned and
  TDS 8.0 confirmed by the server. A relay reading the ServerHello showed
  TLS 1.3 for rustls and vendored-openssl, and TLS 1.2 for native-tls on
  macOS, as Secure Transport allows no more. Since 2026-12-27, CI's
  `cargo-test-linux` job sets `MSSQL_TEST_STRICT_CONNECTION_STRING` and
  runs `tests/strict.rs` on each SQL Server 2025 leg that builds a TLS
  backend.
- TLS-TRUST-6: conforms. `examples/aad-auth.rs` called `trust_cert()`
  against Azure SQL until `424f2ce` (issues.md #175).
- TLS-TRUST-5: conforms. `Config::rustls_server_cert_verifier`,
  `rustls_client_cert_resolver` and `rustls_crypto_provider` take the
  components, and the crate builds the `ClientConfig` from them. The
  verifier is a trust source under TLS-TRUST-1, and a resolver conflicts
  with `client_certificate`. In-memory handshakes check that Required
  negotiates TLS 1.2 without ALPN and Strict negotiates TLS 1.3 with
  `tds/8.0`. This redesigns upstream PR #463, which took a whole
  `ClientConfig`.
