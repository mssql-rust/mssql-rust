---
name: mssql-skill
description: Help someone write Rust code against the `mssql` crate (a maintained fork of Tiberius, a native async TDS client for Microsoft SQL Server) - connecting, Config/connection strings, TLS backends and TDS 8.0 Strict, authentication (SQL login, Windows/SSPI, Kerberos, Azure AD), queries, bulk insert, stored procedures, transactions, feature flags and troubleshooting. Use whenever a task involves talking to SQL Server from Rust with this crate. Not for maintaining the fork itself - see mssql-rust-maintainer-skill.
---

# mssql-skill - using the `mssql` crate

`mssql` is a native, asynchronous, runtime-independent TDS client for Microsoft
SQL Server, a maintenance-focused fork of [Tiberius](https://github.com/prisma/tiberius)
(forked at v0.12.3). It deliberately has no connection pool, no query builder
and no ORM (use bb8/mobc/deadpool for pooling). Source: the `mssql/` directory.
Maintaining the fork itself is the sibling `mssql-rust-maintainer-skill`.

```sh
cargo add mssql
```

## Connect (Tokio)

```rust
use mssql::{Client, Config, AuthMethod};
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncWriteCompatExt;

let mut config = Config::new();
config.host("localhost");
config.port(1433);
config.authentication(AuthMethod::sql_server("SA", "<password>"));
config.trust_cert();   // dev only; in production validate the server certificate

let tcp = TcpStream::connect(config.get_addr()).await?;
tcp.set_nodelay(true)?;
let mut client = Client::connect(config, tcp.compat_write()).await?;
let row = client.query("SELECT @P1", &[&-4i32]).await?.into_row().await?.unwrap();
assert_eq!(Some(-4i32), row.get(0));
```

`Client::connect` takes any `futures` `AsyncRead + AsyncWrite` socket, so the crate is
runtime independent: smol's `TcpStream` works directly (`examples/smol.rs`); Tokio's
needs `.compat_write()`. `Config` can also come from an ADO.NET or JDBC string
(`Config::from_ado_string` / `from_jdbc_string`) or `Config::builder()`.

## Core types

`Config` (connection settings, timeouts: handshake 15s, command 30s), `Client`
(`query`, `execute`, `bulk_insert*`, `call_procedure`, `column_metadata`,
`begin_transaction*`/`commit_transaction`/`rollback_transaction`/savepoints),
`Query` (dynamic binding, `Query::placeholders` for `IN` lists, 2100-parameter cap),
`Row` (`get` panics on mismatch, `try_get` returns `Result`), `ColumnData` with
`FromSql`/`ToSql`. Placeholders are `@P1`, `@P2`, ... Each value is nullable via `Option`.

## Feature flags (from `mssql/Cargo.toml`)

Default: `tds73`, `winauth`, `native-tls`. TLS: `native-tls`, `rustls`,
`rustls-webpki-roots` (implies rustls), `vendored-openssl`. Date/time: `jiff`, `time`
(the `chrono` feature was removed). Numbers: `rust_decimal`, `bigdecimal`. Named
instances: `sql-browser-tokio` / `sql-browser-smol`. Auth: `winauth` (Windows SSPI
Negotiate), `integrated-auth-gssapi` (Unix Kerberos), `sspi-rs` (pure-Rust NTLM on Unix).
Also `serde` (Serialize/Deserialize for rows and column data) and `all`.
Disable `tds73` only for SQL Server 2005 / TDS 7.2.
```toml
mssql = { version = "4", default-features = false, features = ["rustls", "tds73", "time"] }
```

## Examples (in `mssql/examples/`)

`tokio.rs`, `smol.rs`, `config_builder.rs`, `in_list.rs`, `bulk.rs`,
`bulk_insert_with_options.rs`, `call_procedure.rs` (OUTPUT params and RETURN value),
`strict_encryption.rs` (TDS 8.0), `windows_auth.rs`, `aad-auth.rs`,
`ca_certificate_bundle.rs`, `webpki_roots.rs`, `redirects.rs`, `serde_json.rs`.
Run one with `cd mssql && cargo run --example tokio`.

## Notes on recent behavior (unreleased on `release/4.0`; see `mssql/CHANGELOG.md`)

Public enums (`QueryItem`, `ColumnType`, `TypeInfo`, `AuthMethod`, `EncryptionLevel`,
`Error`) are `#[non_exhaustive]` - add a wildcard `_` arm to every `match`. UTF-16 text
is decoded strictly: an unpaired surrogate is `Error::Encoding`, not U+FFFD. Server
error text is kept out of ERROR logs. Check `CHANGELOG.md` "Unreleased" before assuming a
behavior; the current released version is in `mssql/Cargo.toml` (each release is tagged `vX.Y.Z`).

## Supported servers

SQL Server 2017/2019/2022/2025 tested in CI (2022+ and Azure also support TDS 8.0 Strict;
2025 adds the `json` and `vector` types);
2005-2016 should work. Azure SQL Database and Managed Instance are supported.

## Troubleshooting

- Certificate errors on a dev box: `config.trust_cert()` (never in production), or supply
  a CA (`ca_certificate_bundle.rs`) / pick a trust backend (`mssql/spec/tls-trust-configuration`).
- TCP refused: enable the TCP/IP protocol on Windows Developer/Express editions.
- Named instances need a `sql-browser-*` feature matching your runtime.
- A command timeout poisons the connection: discard it and reconnect.
- Docs: <https://docs.rs/mssql>, [`mssql/README.md`](../mssql/README.md), [`mssql/CHANGELOG.md`](../mssql/CHANGELOG.md), site <https://mssql-rust.github.io/>.

## Deeper references

| You want | Read |
| --- | --- |
| Core concepts (`Client`/`Config`/`Query`/`Row`/`ColumnData`, runtime independence, TLS backends, auth methods) | [`references/concepts.md`](references/concepts.md) |
| The full Cargo feature flag table | [`references/feature-flags.md`](references/feature-flags.md) |
| Worked examples in this repo's own code | [`references/examples.md`](references/examples.md) |
| The complete API reference | [docs.rs/mssql](https://docs.rs/mssql) |

Verify anything version-specific against docs.rs. If a question is about fixing a bug in this fork,
triaging an upstream PR or issue, or releasing, use `mssql-rust-maintainer-skill` instead. For general
TDS or SQL Server questions with no crate-specific angle, answer from general knowledge.
