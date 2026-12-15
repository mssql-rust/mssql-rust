# Feature flags

Read from `mssql/Cargo.toml`'s `[features]` table directly. If this ever
disagrees with the crate's own [`README.md`](../../mssql/README.md#feature-flags),
trust `Cargo.toml` — it's the thing that actually governs what compiles.

| Flag | Description | Default |
| --- | --- | --- |
| `tds73` | Date/time types added in TDS 7.3. Disable only if talking to SQL Server 2005, which predates 7.3. | enabled |
| `native-tls` | TLS via the operating system's own library (OpenSSL/Schannel/Security Framework). | enabled |
| `winauth` | Windows authentication through SSPI `Negotiate` (via `windows-sys`): Kerberos when the server's SPN is registered, NTLM otherwise. `cfg(windows)`-gated. Backs `AuthMethod::windows` and `AuthMethod::Integrated` on Windows. | enabled |
| `rustls` | TLS via rustls with an AWS-LC fallback. Supports TLS 1.3 with Strict encryption on macOS. | disabled |
| `rustls-no-provider` | TLS via rustls without pulling in `aws-lc-rs`/`aws-lc-sys`. Supply a `CryptoProvider` via `Config::rustls_crypto_provider` or `CryptoProvider::install_default()`. | disabled |
| `vendored-openssl` | Statically links a vendored OpenSSL build instead of the OS's. | disabled |
| `rustls-webpki-roots` | Validate server certificates against Mozilla's bundled root CA list instead of the OS trust store — useful in minimal containers with no system store. Implies `rustls`. | disabled |
| `jiff` | Read/write date-time columns using `jiff`'s types (the recommended date/time backend for new code). | disabled |
| `time` | Read/write date-time columns using the `time` crate's types (an alternative to `jiff`). | disabled |
| `rust_decimal` | Read/write `numeric`/`decimal` columns using `rust_decimal`'s `Decimal`. | disabled |
| `bigdecimal` | Read/write `numeric`/`decimal` columns using `bigdecimal`'s `BigDecimal`. | disabled |
| `sql-browser-tokio` | SQL Browser for Tokio's `TcpStream`. | disabled |
| `sql-browser-smol` | SQL Browser for smol's `TcpStream`. | disabled |
| `integrated-auth-gssapi` | Integrated auth (log in as the current user) via a real Kerberos ticket cache (GSSAPI), Unix only. | disabled |
| `sspi-rs` | Pure-Rust NTLM for `AuthMethod::windows` on Unix, with explicit credentials, no Kerberos ticket cache needed. | disabled |
| `serde` | `Serialize`/`Deserialize` for the query result types (`Row`, `Column`, `ColumnType`, `ColumnData`, `TokenRow`, `Numeric`, and the `time`/`xml` types), so a result set can be shipped over the network as JSON. | disabled |
| `docs` | Enables feature badges when docs.rs builds the API reference. To render them locally, run `cargo +nightly rustdoc --lib --features all,docs -- --cfg docsrs`. | disabled |
| `all` | Meta-feature used by CI with native TLS: `jiff`, `time`, `tds73`, both `sql-browser-*`, `integrated-auth-gssapi`, `sspi-rs`, `rust_decimal`, `bigdecimal`, `native-tls`, `serde`. This is what CI's `--features=all` job and `cargo clippy`/`cargo test` in CONTRIBUTING.md build against. Note it does *not* include `rustls`, `rustls-no-provider`, `vendored-openssl`, `rustls-webpki-roots`, or `winauth` — those are exercised by CI's separate `--no-default-features --features=...` jobs instead. | not default; opt in explicitly |

## Notes

- `default = ["tds73", "winauth", "native-tls"]` — this is what you get with
  a plain `cargo add mssql` and no `--features`/`--no-default-features`.
- Because Cargo features are additive, selecting `rustls`,
  `rustls-no-provider`, or `vendored-openssl` on top of the defaults pulls
  in `native-tls` too (it's still default-on) — this crate resolves the
  conflict at compile time by picking one actual `TlsStream` implementation,
  at priority `rustls` / `rustls-no-provider` > `vendored-openssl` >
  `native-tls`, rather than failing to build. See `references/concepts.md`
  in this skill.
- `integrated-auth-gssapi` needs the GSSAPI/Kerberos headers installed on
  the build machine (`libkrb5-dev` on Debian/Ubuntu, `krb5-devel` on
  CentOS/Arch); `sspi-rs` needs nothing beyond the pure-Rust `sspi` crate.
