# Changes

## mssql (fork of Tiberius)

`mssql` is a fork of [Tiberius](https://github.com/prisma/tiberius), forked at
its v0.12.3 release. Many thanks to the Tiberius team and community for the
work this fork builds on. See the README for details on the fork's goals:
ongoing maintenance, security updates, and support for current SQL Server and
TDS protocol versions, favoring small, focused changes over large rewrites.

Changes below this point are entries from Tiberius's own changelog, kept for
history. New entries for `mssql` will be added above this section going
forward.

## Unreleased

## Version 7.0.0

Released 2027-01-01.

Upgrade if you connect to a named instance through SQL Server Browser: any
host could answer the query and choose the port.

### Changed (breaking)

- A JDBC string whose `serverName`, `portNumber` or `instanceName` properties
  disagree with each other or with the URL now fails to parse. These
  properties were ignored.

### Security

- A SQL Server Browser reply is now accepted only from the address that was
  queried, and only if it names the requested instance. Any host could answer
  before, and choose the port to connect to. A Browser that replies from a
  different address, as a multi-homed or clustered server may, now times out:
  give the port in the `Config` instead.

### Fixed

- A statement that the server reports as failed, without sending an error
  message, is now an error. It looked like success.
- JDBC strings can name the server with the `serverName`, `portNumber` and
  `instanceName` properties, and a warning counts the ignored ones.
- A connection string with both an instance name and a port connects to the
  port without asking SQL Server Browser.
- The default service principal name for integrated authentication uses the
  port that SQL Server Browser returned, instead of 1433.
- `varchar` data with SQL collation sort order 201 is decoded as code page 949
  (Korean), not 950.
- A string parameter over 1 GiB is declared as `nvarchar(max)`. It was declared
  as `ntext(max)`, which is not a type.
- With `native-tls` or `vendored-openssl`, a CA certificate bundle that is cut
  off in a certificate is an error. The certificates before the cut were used.

### Changed

- The event reporting each rustls handshake is at `DEBUG` level, not `INFO`.
- docs.rs now documents the `rustls` settings.
- `once_cell` is no longer a dependency of the library.
- `docker/test-server.sh` keeps a server that stops by itself until `down`, so
  that its log can be read.

## Version 6.0.0

Released 2026-12-31.

Upgrade if you build a `Config` from a connection string. A keyword repeated
under two spellings could leave certificate validation off, and
`Trusted_Connection` was ignored.

### Changed (breaking)

- ADO.NET and JDBC strings with an `Authentication` value other than
  `SqlPassword` or `NotSpecified` now fail to parse. The keyword was ignored.
  For Entra ID, remove it and set `AuthMethod::aad_token` on the `Config`.
- A string with `Trusted_Connection=true` now needs an integrated backend, as
  `IntegratedSecurity=true` does, and fails to parse without one. For a SQL
  login, remove it.

### Security

- In ADO.NET strings, the last of several spellings of a keyword now wins.
  Before, a fixed order chose, so
  `TrustServerCertificate=true;Trust Server Certificate=false` left
  certificate validation off. JDBC strings that give two spellings different
  values now fail to parse.
- `Trusted_Connection` is read as `IntegratedSecurity`. It was ignored, so a
  string asking for an integrated login made a SQL login.

## Version 5.0.1

Released 2026-12-29.

### Fixed

- Decode truncated UTF-16 surrogate pairs in server `ERROR` and `INFO`
  (`PRINT`) messages lossily instead of failing with a protocol error,
  preserving the server error code and rows returned after `PRINT`
  (upstream Tiberius #485).
- Enforce UTF-8 byte limits on bulk inserts and table-valued parameters
  even when UTF8_SUPPORT is off, including for 4-part table names and
  tables with read-only computed UTF-8 columns. A five-byte value such
  as `😀x` now fails locally for a UTF-8 `varchar(4)` or `char(4)`
  column.
- Preserve 23 private-use characters in Thai CP874, Greek CP1253,
  Hebrew CP1255 and Baltic CP1257. Reads now return the original
  characters even with lossy decoding enabled. Query parameters,
  bulk inserts and table-valued parameters preserve their bytes.
- Preserve Windows character mappings in Korean CP949 and Traditional
  Chinese CP950 across reads, query parameters, bulk inserts and
  table-valued parameters. In CP950, `仝` now uses the same bytes as
  SQL Server. Writes reject web Big5 characters that would change value.
- Preserve the four single-byte and 1,880 double-byte private-use
  characters in Japanese CP932 across reads, query parameters, bulk
  inserts and table-valued parameters.
- Reject the yen sign (U+00A5), overline (U+203E) and minus sign (U+2212)
  when writing Japanese code page 932. They previously changed silently
  into a backslash, tilde and fullwidth hyphen-minus, respectively.
- Preserve SQL Server code page 936 in query parameters, bulk inserts,
  table-valued parameters and reads. The euro sign uses one byte.
  Windows private-use characters round-trip, and writes reject characters
  that would require GB18030 or come back as a different character.
- With `send_string_parameters_as_unicode(false)`, bind null strings as
  `varchar(max)` and encode values using the database collation reported
  by SQL Server. Follow database changes through `USE` and connection reset.
- Reject invalid collation lengths in SQL Server environment changes
  before they can affect parameter encoding.
- Preserve large text and binary `OUTPUT` values and fractional seconds
  when the placeholder is short or has whole-second precision. Decimal
  outputs now allow 38 digits at the placeholder's scale.
- Distinguish stored-procedure output parameters such as `@n` and `@@n`
  in `OutputParams::get` and `try_get`. Looking up `n` still finds `@n`.
- Reject incomplete UTF-16 code units in raw copies and decoded values.
  A code unit can still span multiple chunks of a large value.
- Reject decimal and numeric column sizes that cannot hold the declared
  precision, and values that exceed the column's byte limit.
- Check `text`, `ntext` and `image` byte counts against the declared
  column size and the driver's limit before reading data. This also
  covers raw and UTF-8 copies of `ntext`.
- Reject invalid scalar column widths, out-of-range time scales and
  integer, float, money or legacy datetime values whose widths disagree
  with the column metadata.
- Report nullable `smalldatetime` as `ColumnType::Datetime4` and preserve
  `ColumnData::SmallDateTime(None)` for nulls in bitmap-compressed rows.
- Reject `sql_variant` values that exceed the column's declared size or
  the text or binary limit of the underlying type.
- Fix bulk inserts into `xml` columns and prevent empty XML values from
  shifting the next field in a request.
- Preserve `text`, `ntext` and `image` values and subsequent columns in
  table-valued parameters.
- Reject non-null vectors sent to `sql_variant` columns in bulk inserts
  and table-valued parameters. They could silently become SQL `NULL`.
- Reject invalid dates and times in raw parameters, bulk rows, table-valued
  parameters and server responses. When converting `datetime2` to `datetime`,
  allow rounding from the end of 1752 into the first tick of 1753.
- Reject decimal and numeric values that exceed the precision declared by
  SQL Server, including values inside `sql_variant`.
- Reject oversized text and binary lengths before reading the payload.
  This covers short values that exceed the column size and large values
  whose declared total exceeds the driver's limit.

## Version 5.0.0

Released 2026-12-27.

### Changed (breaking)

- Update direct users of the driver's public BigDecimal conversions to
  `bigdecimal` 0.4. On Unix with `sspi-rs`, update callers that convert
  `sspi::Error` to `sspi` 0.24.

- Replace `i128::from(n)` and `u128::from(n)` for a `Numeric` with
  `i128::try_from(n)?` and `u128::try_from(n)?`. Replace integer `.into()`
  calls with `.try_into()?`. Both return `mssql::error::Error::Conversion` for
  nonzero fractional parts. The unsigned conversion also rejects negative
  values. For intentional truncation toward zero,
  use `n.int_part()` and check the sign with `u128::try_from` if needed.
- ADO.NET and JDBC strings requesting integrated security now fail to
  parse without a supported backend. For SQL logins remove
  `IntegratedSecurity=true` or set it to `false`. For explicit Windows
  authentication enable `winauth` on Windows or `sspi-rs` on Unix and
  supply both a nonempty username and password. For the
  current user's credentials omit both and enable `winauth` on Windows
  or `integrated-auth-gssapi` on Unix.

### Added

- A successful rustls handshake emits the tracing counter
  `monotonic_counter.mssql.tls.handshakes` with the negotiated key exchange
  group. See [TLS configuration](README.md#encryption-tlsssl).

### Fixed

- Reject inconsistent PLP lengths, nonfinite floats on decode and in
  serde, and `datetimeoffset` values whose UTC or local date is outside
  years 1 through 9999. This prevents a JSON round trip from silently
  changing a nonfinite float to NULL.
- ADO.NET and JDBC reject unrecognized `ApplicationIntent` values.
  A zero port fails during parsing or programmatic connection setup.
- Bulk request debug output omits row contents. Money conversion errors
  identify the target type without printing the amount.
- `into_row` and `into_first_result` release unwanted rows while draining
  the response and still return errors from later results.
- The vendored OpenSSL backend reports failures to add configured roots.
- An interrupted bulk write leaves the connection broken. Both `send`
  and `finalize` reject reuse of that request.
- An encoding error before the first packet no longer sends an Attention
  on the next request.
- The `time` and `jiff` adapters retain nanoseconds until column conversion.
  Sub-tick inputs can have scale 9 in memory and in serde. Bulk and TVP
  values round once to the target scale. RPC and `sql_variant` round
  nanosecond inputs to scale 7.
- `f64::from(Numeric)` rounds the entire decimal once, including for 1.14.
- Local SQL Server helpers and Compose bind the test login to IPv4
  loopback. Recreate old test containers that publish on other addresses.

## Version 4.3.1

Released 2026-12-26.

### Changed

- Updated `uuid` to `1.30`, `tokio` to `1.55`, `jiff` to `1.1.1`, `rustls`
  to `0.23.49`, and `openssl` to `0.10.83`.

### Fixed

- Silenced Rust 1.101 Clippy `redundant_field_names` diagnostics on
  `pin_project_lite::pin_project!` wire-reader expansions.

## Version 4.3.0

Released 2026-12-25.

### Fixed

- Bulk insert and table-valued parameters preserve exact large `f64` money
  values. Bindings that lose precision now return `Error::BulkInput`.
  Use `ColumnData::Money` or `Numeric` for exact fixed-point input.
- Decimal values that exceed the column precision after rescaling and
  `datetimeoffset` values whose local date falls outside years 1 through
  9999 now fail before the row is sent.
- ADO connection strings reject empty hosts, empty or repeated instance
  names and invalid ports. Omitting the server still uses the default.
- String parameters use the `nvarchar(4000)` limit in UTF-16 code units.

### Changed

- The minimum supported Rust version is now 1.99 under the N−2 policy.

## Version 4.2.0

Released 2026-12-23.

### Security

- Cancelling two or more requests in a row no longer makes later queries
  return the results of earlier ones. A request that was dropped while it
  waited for the server to acknowledge an earlier cancel lost track of that
  acknowledgement, so every later response on the connection was read one
  request late, while `Client::is_broken()` stayed `false`. With a
  connection pool, one caller could receive another caller's rows. The wait
  now resumes on the next request, and a connection that can't be
  resynchronized reports itself as broken.
- With the `serde` feature, `Numeric`, `DateTime`, `SmallDateTime`, `Date`,
  `Time`, `DateTime2` and `DateTimeOffset` now refuse out-of-range values
  when deserialized. They used to accept them and could panic later, when the
  value was displayed, converted or sent. The serialized form is unchanged.
- `Debug` for `Client` prints the length of the receive buffer instead of its
  contents, which could include row data.

### Fixed

- Bulk insert converts integers and floats to the column's width. A narrower
  negative integer, or an `f32` for a `float` column, was stored as a
  different number in a nullable column, with no error: `-7i32` became
  `4294967289` in a `bigint NULL` column. Any integer that fits the column is
  now accepted, for `NULL` and `NOT NULL` columns and in table-valued
  parameters; anything else is `Error::BulkInput`. An `f64` goes into a
  `real` column only if `f32` holds it exactly.
- Bulk insert rounds fractions of a second to nearest, as SQL Server does,
  instead of truncating them. A `time` that would round up to midnight is an
  error.
- Bulk insert accepts `SmallDateTime`, `DateTime` and `DateTime2` for
  `datetime` and `smalldatetime` columns, `NULL` or `NOT NULL`.
- Dropping a bulk insert before `finalize` no longer fails the next request
  with server error 4022.
- A NaN or infinite float is refused before sending in `call_procedure`,
  table-valued parameters and bulk insert too, not only in `query` and
  `execute`.
- A bulk-inserted string of 4 GiB or more returns an error instead of
  panicking.

### Added

- Connection strings accept `Address`, `Addr` and `Network Address` for the
  server, `Encrypt=Mandatory` and `Encrypt=Optional`, the spaced spellings
  `Trust Server Certificate`, `Application Intent`, `Multi Subnet Failover`
  and `Host Name In Certificate`, any letter case in the `tcp:` prefix, and
  spaces around the host and port. `Address=db` used to connect to
  `localhost`.
- `Config::from_ado_string` logs a warning with the number of keywords that
  have no effect. It doesn't name them, because part of an unquoted password
  can look like a keyword.

## Version 4.1.0

Released 2026-12-20.

### Added

- Added the `rustls-no-provider` feature flag, enabling the `rustls` TLS
  backend without compiling `aws-lc-rs` or `aws-lc-sys` (upstream Tiberius
  #456, #457). Callers supply a `CryptoProvider` per connection via
  `Config::rustls_crypto_provider` or process-wide via
  `mssql::rustls::crypto::CryptoProvider::install_default()` before connecting;
  connecting without a configured provider fails with `Error::Tls`. The
  existing `rustls` feature retains its `aws-lc-rs` fallback and
  post-quantum `X25519MLKEM768` preference.

## Version 4.0.3

Released 2026-12-15.

### Security

- Builds without a TLS backend now reject `Config::encryption` requests
  for `On`, `Required` and `Off` (login-only TLS) before sending PRELOGIN,
  and also fail before sending LOGIN7 credentials if the server's PRELOGIN
  response requires encryption. Previously these settings could result in a
  plaintext login. `Strict` was already rejected. The no-TLS default remains
  `NotSupported`.
- Builds with a TLS backend now reject server PRELOGIN downgrades to `Off`
  or `NotSupported` when `EncryptionLevel::Required` was requested, and to
  `NotSupported` when `EncryptionLevel::Off` (login-only TLS) was requested.

### Fixed

- Nullable `smallmoney` columns now report `ColumnType::Money4`, matching
  non-nullable `smallmoney` (upstream Tiberius #481). Callers matching
  `ColumnType::Money` for both types should include `Money4` too. Both
  still decode as exact `ColumnData::Money` values. Invalid MONEYN
  metadata widths now return `Error::Protocol`.

## Version 4.0.2

Released 2026-12-10.

### Changed

- The crate is now licensed `MIT OR Apache-2.0 OR CECILL-B`: CeCILL-B
  (`LICENSE-CECILL-B.txt`) is a third option beside the MIT and Apache-2.0
  licenses inherited from Tiberius, which are unchanged.

## Version 4.0.1

Released 2026-12-09.

### Changed

- Dependencies: `windows-sys` 0.61 → 0.101 (`winauth`), `openssl-probe`
  0.1 → 0.2 (`vendored-openssl`) and `pretty-hex` 0.4 → 0.5. With
  `vendored-openssl`, every certificate directory that `openssl-probe`
  finds on the host is now trusted, not only the first.

## Version 4.0.0

Released 2026-12-08.

### Changed

- The rustls TLS backend now uses the `aws-lc-rs` provider instead of `ring`.
  This is the fallback when the application installs no process-wide
  `CryptoProvider` and sets no `Config::rustls_crypto_provider`. The crate
  also enables rustls's `prefer-post-quantum` feature, so the post-quantum
  hybrid `X25519MLKEM768` key exchange is offered first and negotiated with
  servers that support it; without that feature it was offered last and
  X25519 was negotiated. The feature is process-wide, so an application's
  own aws-lc-rs provider prefers the hybrid too. The `ring` crate leaves
  the dependency tree.
- Routine TLS events (starting the handshake, which trust configuration is
  used) are logged at DEBUG instead of INFO, so applications that open many
  connections no longer get them at their default log level. Skipping
  certificate validation is still a WARN.
- `ExecuteResult::rows_affected()` now lists only statements for which SQL
  Server reported a row count. Before, every DONE token added an entry, so
  `PRINT` (including a `PRINT` inside a trigger), `IF`, a `DECLARE` without
  an initial value, and statements under `SET NOCOUNT ON` added bogus
  entries: an insert into a table with a printing trigger returned `[0, 1]`
  instead of `[1]` (upstream Tiberius issue #160). Code that indexes
  `rows_affected()` by statement position in a mixed batch should check its
  assumptions. Two caveats: SQL Server counts a variable assignment as one
  row, and a trigger that changes rows without `SET NOCOUNT ON` reports its
  own count. `total()` is unaffected except where a count-less token carried
  a non-zero value. Ported the DONE_COUNT check from upstream `3e6afc3` /
  #467.

### Changed (breaking)

- `Query::MAX_PARAMETERS` is now `2098` (down from `2100`), matching the usable
  user-parameter limit of `sp_executesql` (which reserves two RPC slots for
  `@stmt` and `@params`). Direct stored-procedure calls can still bind up to
  `ProcParam::MAX_PARAMETERS` (`2100`). Migration: divide chunk sizes against
  `Query::MAX_PARAMETERS` (e.g. `Query::MAX_PARAMETERS / 3 == 699`, down from
  `700`).
- `QueryItem`, `ColumnType`, `TypeInfo`, `AuthMethod`, `EncryptionLevel`
  and `Error` are now `#[non_exhaustive]`, so later releases can add
  stream items, SQL Server types (SQL Server 2025's `json` and `vector`),
  authentication methods, encryption levels and errors without another
  major release (spec/public-enum-evolution). Migration: add a wildcard
  arm (`_ => ...`) to every `match` on these enums outside this crate.
  Matching a single variant with `if let` or `matches!` needs no change.
- `nchar`, `nvarchar` and `ntext` values, and `sql_variant` values holding
  them, are decoded strictly again: an unpaired UTF-16 surrogate is now
  `Error::Encoding` instead of U+FFFD. That includes `FOR JSON` and
  `FOR XML` output that SQL Server splits across rows inside a surrogate
  pair, which was corrupted without an error (upstream Tiberius #476).
  Read that output with `QueryStream::copy_utf8_into` or
  `copy_raw_into` (see "Added"). For legacy rows
  holding lone surrogates, `Config::lossy_utf16_decoding(true)` (and
  `ConfigBuilder`'s) restores the old replacement, now as an explicit
  choice. From upstream Tiberius #451. Verified live on SQL Server 2022
  with #476's reproductions.
- `money` and `smallmoney` values decode to the new `ColumnData::Money`,
  which holds the exact scaled integer (ten-thousandths), instead of
  `ColumnData::F64`. `row.get::<f64>()` still works, with the same
  rounding as before. `Numeric`, `Decimal` and `BigDecimal` now read money
  exactly: `f64` cannot tell `900719925474099.0001` from `.0002`.
  `ColumnData::Money` also writes back exactly through bulk insert
  (including `sql_variant` columns), table-valued parameters and RPC
  parameters, where it is sent as `money`. Migration: code matching
  `ColumnData::F64` for money columns (from `get_column_data`, row
  iteration or serde) should match `ColumnData::Money`. A redesign of
  upstream Tiberius #461, without its `exact-money` Cargo feature, which
  would have changed `f64` reads for every crate in a build. Verified live
  on SQL Server 2022 at both types' extremes, including NBCROW NULLs and
  `sql_variant`.
- With the `rustls` feature, `Config` and `ConfigBuilder` are no longer
  `UnwindSafe` or `RefUnwindSafe`: they can now hold a caller's
  `ServerCertVerifier` and `ResolvesClientCert` (see "Added"), and those
  trait objects aren't. Migration: wrap a `Config` that crosses
  `catch_unwind` in `std::panic::AssertUnwindSafe`. Found with
  `cargo-semver-checks` against 3.0.0.

### Added

- SQL Server 2025's `json` and `vector` types. From upstream Tiberius #472,
  reworked:
  - `Config::json_support` and `Config::vector_support` (and
    `ConfigBuilder`'s), off by default, request the JSONSUPPORT and
    VECTORSUPPORT (version 1, `float32`) login features. With them, the
    server reports `ColumnType::Json` and `ColumnType::Vector`. Without
    them it sends both as text, as before.
  - `json` reads as a string (`row.get::<&str, _>()`) either way. The
    server sends it as UTF-8 when UTF8_SUPPORT was negotiated and as
    UTF-16 otherwise, so it is decoded by what the session negotiated,
    not by guessing from the bytes.
  - The new `mssql::vector::Vector` holds `float32` elements.
    `Vector::new` and `TryFrom<Vec<f32>>` reject an empty vector, NaN
    and infinities. `row.get::<Vector, _>()` reads the binary and the
    JSON-array text form; `&Vector` borrows the binary form. A `Vector`
    parameter is sent in binary when vectors were negotiated and as text
    otherwise. Sent as text, a vector function such as `VECTOR_DISTANCE`
    needs `CAST(@P1 AS vector(n))`.
  - Bulk inserts write `json` columns as `nvarchar(max)`, because SQL
    Server rejects the `json` type from a bulk-load client. A `vector`
    with the wrong number of elements is a `BulkInput` error before
    anything is sent.
  - Every length and element count is checked, unlike the upstream PR.

  Verified live on SQL Server 2025 CU11 (17.0.5065.9) with every
  combination of the three login features (`tests/json_vector.rs`).
  Each test skips on older servers.
- `ProcParam::MAX_PARAMETERS` (`2100`) documents SQL Server's direct
  stored-procedure RPC parameter limit separately from
  `Query::MAX_PARAMETERS` (`2098`).
- `Config::service_principal_name` (and `ConfigBuilder`'s, plus
  `Config::get_service_principal_name`) sets the SPN that Kerberos and NTLM
  authentication use, instead of `MSSQLSvc/{host}:{port}`, for servers
  registered under another name (an alias or a load balancer). An empty or
  blank value, or one containing NUL, is an error. It's deliberately not a
  connection-string key: the SPN chooses which service's Kerberos ticket is
  sent to the connected host. The SPN in use is logged at DEBUG. From
  upstream Tiberius #458; its external-authentication trait is not
  included.
- `Config::rustls_server_cert_verifier`, `Config::rustls_client_cert_resolver`
  and `Config::rustls_crypto_provider` (and `ConfigBuilder`'s) take a
  caller's rustls certificate verifier, client-certificate resolver and
  crypto provider. The rustls crate is re-exported as `mssql::rustls` for
  their types. The crate still builds the `ClientConfig`, so TLS 1.3 is
  still offered only for `EncryptionLevel::Strict` and Strict still sends
  the `tds/8.0` ALPN protocol. A verifier is a trust source: combining it
  with `trust_cert`, a `trust_cert_ca*` setter, `trust_webpki_roots` or a
  connection string's `TrustServerCertificate*` key panics, as those do
  with each other. A resolver and `client_certificate` panic the same way.
  This is a redesign of upstream Tiberius #463, which took a whole
  `ClientConfig` and could enable TLS 1.3 on the TDS 7.x handshake, which
  breaks it. rustls backend only. The rustls types are now part of the
  public API, so a rustls major release will need an `mssql` major
  release.
- `QueryStream::copy_raw_into` writes a one-column result's values to an
  `AsyncWrite` as their raw payload bytes: UTF-16LE for `nchar`/`nvarchar`/
  `ntext`, unchanged for `binary`/`varbinary`. SQL Server can split `FOR
  JSON`/`FOR XML` output across rows between the halves of a surrogate
  pair; decoded row by row, each half becomes U+FFFD with no error, so the
  document is silently corrupted. Copied raw, it is byte-exact (upstream
  Tiberius #479, the fix for issue #476). `char`/`varchar` columns, NULLs
  and more than one result set are errors. One value is held in memory at
  a time.
- `QueryStream::copy_utf8_into` does the same for `nchar`/`nvarchar`/`ntext`
  text, but writes UTF-8. A high surrogate that ends one row is held until
  the next row starts, so the halves are joined and nothing else is
  buffered: a `FOR JSON` document can go to a file or an HTTP response as
  it arrives, without decoding UTF-16 at the end. An unpaired surrogate is
  `Error::Encoding` even with `Config::lossy_utf16_decoding`. This is
  upstream Tiberius #476's proposal B, which #479 left out. Verified live on
  SQL Server 2022 and 2025 CU11 with #476's reproductions.
- `Client::simple_batch` runs a SQL batch and returns a `BatchStream` of
  everything the server sends back, in order: result sets and rows,
  `PRINT` and other informational messages (`BatchItem::Info`), the end
  of each statement (`BatchItem::Done`, with its row count when the
  server reported one, and the DONE error, more and inexact flags), and
  the errors of statements that failed while the batch went on
  (`BatchItem::Error`, not an `Err`). A procedure's statements are each
  counted once. `BatchItem` is `#[non_exhaustive]`. `TokenInfo` is now
  public, with getters (upstream Tiberius #468).
- `Config::utf8_support` (and `ConfigBuilder`'s, plus
  `Config::get_utf8_support`) requests the UTF8_SUPPORT feature extension
  at login. With it, a server that supports it (SQL Server 2019 and later)
  sends `char`/`varchar` columns in a `*_UTF8` collation as
  `ColumnType::BigVarChar` holding UTF-8, instead of converting them to
  `NVarchar`. Values read back the same either way. Off by default,
  because it changes the column types existing code sees. FedAuth and
  UTF8_SUPPORT now share one FeatureExt block in LOGIN7 (upstream Tiberius
  #475).
- `Client::is_broken()` returns `true` once the connection is known to be
  unusable: a request cancelled mid-write, or a command timeout or an
  unacknowledged cancel that left the response out of sync. It does no I/O,
  so a connection pool can call it from bb8's `has_broken` or deadpool's
  `recycle` to discard the connection instead of handing it out again
  (upstream Tiberius issue #198).
- `Config::trust_cert_ca_only` now works on the native-tls and
  vendored-openssl backends, not only rustls. It trusts the given CA
  certificate(s) and not the system trust store, so a server certificate
  from any other CA is rejected, even a publicly trusted one. Before, those
  two backends always added the system roots to `trust_cert_ca`, so CA
  pinning wasn't possible on them (upstream Tiberius issue #471).
- `Config::trust_cert_ca_bundle_only` (and `ConfigBuilder`'s), the
  in-memory form of `trust_cert_ca_only`, on every TLS backend. An empty
  bundle is an error.
- The `native-tls` feature now also depends on `native-tls` directly. It is
  the same crate and version that `async-native-tls` already pulled in;
  only its builder exposes the setting that drops the system roots.

### Fixed

- Reading a `json` or `vector` column from SQL Server 2025 could fail with
  `invalid or unsupported column type: 244`. A session that didn't
  negotiate JSONSUPPORT still receives the `json` type when the server
  reuses result metadata cached by a session that did, such as SqlClient
  6 or SSMS running the same query text. Reproduced on 2025 CU11 with a
  temporary table. Both types are now decoded whatever was negotiated.
- A bulk insert into a `json` column with `Config::utf8_support` on
  garbled non-ASCII text. The server describes such a column as
  `varchar(max)` with no collation, so the `INSERT BULK` statement
  declared none, and the server read the UTF-8 bytes in the database's
  code page. A `varchar(max)` the catalog lists no collation for is now
  sent as `nvarchar(max)`.
- On macOS, the native-tls backend (the default) couldn't complete the TLS
  handshake with SQL Server below `EncryptionLevel::Strict`: every
  connection failed with `connection closed via error`. Security.framework
  flushes after each TLS record, and each flush became its own TDS PRELOGIN
  message, which SQL Server rejects. Each handshake flight is now sent as
  one PRELOGIN packet, whatever the TLS library flushes.
- The native-tls backend now requires TLS 1.2 or later, and offers TLS 1.3
  only for `EncryptionLevel::Strict`, as the rustls backend already did
  (TLS-TRUST-4). Below Strict the handshake is wrapped in TDS packets,
  which TLS 1.3 breaks.
- The vendored-openssl backend now uses the `openssl` crate directly
  instead of `opentls`'s connector. It requires TLS 1.2, offers TLS 1.3
  only for `EncryptionLevel::Strict` (opentls's version cap had no
  effect), and asks for the `tds/8.0` ALPN protocol on Strict instead of
  warning that it can't. CA certificates are found with `openssl-probe`
  without setting the process's `SSL_CERT_FILE`/`SSL_CERT_DIR`.
- `Query::execute`, `Query::query`, `Client::execute`, `Client::query`,
  and `Client::call_procedure` now reject excess bound parameters locally
  with `Error::Conversion` before sending anything on the wire.
- `QueryStream::columns` now preserves stored-procedure `OUTPUT` parameters
  and `RETURN` status tokens encountered while scanning past trailing tokens
  for the next result set.
- Legacy `DATETIME` parameter writes (`tds73` disabled) now round to the
  nearest 1/300-second SQL Server tick (carrying across midnight, and
  rejecting a carry past `9999-12-31` with `Error::Conversion`) instead of
  truncating downward on read-then-write round-trips.
- `DATETIMEOFFSET` parameter writes (`time` and `jiff`) now reject sub-minute
  UTC offsets and offsets outside `-14:00..=+14:00` with `Error::Conversion`
  instead of truncating seconds and shifting the local time.
- Reading `SMALLDATETIME` into `time::PrimitiveDateTime` or
  `jiff::civil::DateTime` now works with `tds73` disabled, matching the
  documented mapping.
- Windows authentication on Windows (`winauth`) uses SSPI's `Negotiate`
  package instead of NTLM, for both `AuthMethod::Integrated` and
  `AuthMethod::windows`: Kerberos when the server's SPN is registered,
  NTLM otherwise, as ODBC and ADO.NET do. A named account goes through
  SSPI too, rather than an NTLMv2 implementation in Rust. The login
  exchanges tokens until SSPI completes the context, at most 16 rounds,
  and the negotiated package is logged at DEBUG. Where an SPN is
  registered to the wrong account, a login that used to fall back to NTLM
  now fails, as it does with Microsoft's drivers. The `winauth` 0.0.5
  crate is replaced by `windows-sys`, which drops `winapi`, `rand` 0.7 and
  `md5`. The two `unreachable!()` arms on the server's SSPI answer are
  gone. From upstream Tiberius #465, with its FFI defects fixed:
  `CompleteAuthToken` read a freed buffer, the server's token was cast to
  `*mut`, identity strings had no NUL terminator, an absent domain was a
  dangling pointer, and the exchange had no round cap.
- A `Numeric` parameter with more than 38 digits is now a
  `Error::Conversion` before anything is sent. `Numeric::new_with_scale`
  limits only the scale, so an `i128` value such as `10^38` or `i128::MAX`
  gave 39 digits, which SQL Server rejects with error 8017 ("invalid
  precision or scale"). `BigDecimal` values were already checked.
- On Windows without the `winauth` feature, `IntegratedSecurity=true` (or
  `SSPI`) in a connection string with `integrated-auth-gssapi` or `sspi-rs`
  enabled is now an error. Before, it silently fell back to SQL Server
  authentication, with empty credentials if none were given. Those two
  backends work only on Unix. The same build no longer has 5 `dead_code`
  warnings from SSPI code compiled with no backend to call it.
- Cleaning up after an abandoned query is more robust. This happens on the
  next request, which sends Attention and drains the rest of the old
  response.
  - It no longer waits forever when the server's acknowledgement ends the
    abandoned response and arrives split, with most of the final DONE token
    already read. The bytes already read now count toward the
    acknowledgement (upstream Tiberius #469's approach).
  - A connection that closes before the acknowledgement is now an
    `UnexpectedEof` error instead of a silent success.
  - The drain is bounded by `Config::command_timeout`. When it expires the
    connection is marked unusable, as after any timed-out command.
- `examples/aad-auth.rs` no longer calls `trust_cert()`, which turned off
  certificate validation against Azure SQL for no reason. It now sets
  `EncryptionLevel::Required` explicitly and validates the certificate.
- `row.get::<i64>()` now reads `tinyint`, `smallint` and `int` columns,
  widening them losslessly. Reading `COUNT(*)`, which is an `int`, as
  `i64` used to fail with a conversion error (upstream Tiberius issue #125).
  Narrowing conversions still fail.
- Text in a `*_UTF8` collation (SQL Server 2019 and later) is now decoded
  as UTF-8. It was decoded with the collation's legacy code page, so
  non-ASCII text came back garbled with no error. This showed up in
  `sql_variant` values, and will affect `varchar` columns once the client
  requests UTF-8 support. `Collation::encoding()` now returns UTF-8 for these
  collations. Ported from upstream Tiberius #473; thanks to its author.
- TRACE output for DONE tokens no longer says "(N rows left)". It now
  says "row count N", and only when the server marked the count valid. The
  old wording described a count of rows affected or returned as rows
  remaining, which misled the reporter of upstream issue #371.
- Server error messages are no longer logged at the ERROR level. The text of
  a server message can include data values, such as a duplicate key or a
  value that failed to convert. The ERROR event now records only the error
  code, state, class and line. The message text is logged at DEBUG, and the
  full message is still returned in `Error::Server`.
- Bulk inserts now declare `NCHAR(n)` and `NVARCHAR(n)` widths in UTF-16
  code units. Previously, `NCHAR(4000)` was declared as `NCHAR(8000)`,
  which SQL Server rejected, and bounded `NVARCHAR` columns wider than
  2,000 code units were declared as `NVARCHAR(MAX)`.
- Stable Rust can now build the crate with `--all-features`. The nightly
  attributes for documentation badges are enabled only in docs.rs builds.
- TRACE events for query rows and stored-procedure output parameters now
  record the token kind and column count or parameter ordinal. Previously
  these events included the returned data values.
- Binding a `BigDecimal` whose precision or scale exceeds 38 now returns
  `Error::Conversion` before sending the parameter. Negative scales still
  expand exactly to scale zero when the result fits.
- Bulk inserts into `TIME(n)` and `DATETIMEOFFSET(n)` now use the column's
  fractional-second scale in both the SQL declaration and each row. Widening
  preserves the time exactly. Narrowing drops excess fractional digits, as
  for `DATETIME2(n)`. The date and UTC offset are preserved.
- Decimal parameter precision now counts fractional places without adding a
  digit for the leading zero. SQL Server now accepts `DECIMAL(38,38)` parameters.
- Reading a SQL decimal into `rust_decimal::Decimal` now removes trailing
  fractional zeros when needed to fit the 96-bit coefficient. Values that
  would require rounding still return a conversion error.

## Version 3.0.0

Released 2026-11-24.

This is a **major** release: it contains the breaking changes below. Review
them before upgrading from 2.x.

### Changed (breaking)

- `ColumnData` is now `#[non_exhaustive]` and has a new `#[doc(hidden)]`
  variant, `Invalid(Cow<'static, str>)`. Downstream code that matches
  `ColumnData` exhaustively (without a wildcard arm) no longer compiles. This
  is a breaking change, hence the major version bump (2.x to 3.0.0).
  `Invalid` is never sent: `ToSql` /
  `IntoSql` cannot return an error, so a failed conversion yields `Invalid`
  carrying the message, and `Client::execute`, `query`, `into_query`,
  `call_procedure` (including table-valued parameter rows), `Query` and bulk
  insert `send` reject it with `Error::Conversion` before anything is written
  (RCA-P-1, RCA-IN-7).
- `ExecuteResult::total` now returns `Result<u64>` and fails with
  `Error::Conversion` when the affected-row total does not fit a `u64`,
  instead of reporting `u64::MAX` (rust-checked-arithmetic RCA-IN-6). Use
  `checked_total` (new) for an `Option`.
- Conversions that used to wrap, truncate, or substitute a fallback now fail
  with `Error::Conversion` or `Error::Protocol`: a two-byte-length column
  type longer than 65 534 bytes is rejected instead of becoming `(max)`, and
  out-of-range dates are rejected instead of panicking (see Fixed). Code that
  relied on the old lenient behavior must handle the new errors.
- The optional `jiff` dependency is now `jiff` 1.x (minimum 1.0.1). jiff 1.0
  renamed `Zoned` to `ZonedDateTime` and `Timestamp::to_zoned` to
  `to_zoned_datetime`; the `FromSql`/`ToSql` implementations and the
  `mssql::time::jiff` re-export follow, so `jiff::ZonedDateTime` is the type
  that maps to `datetimeoffset`. Types from `jiff` 0.2 no longer implement the
  traits.

### Fixed

- Writing a date before 0001-01-01 (or a `datetimeoffset` whose UTC instant is
  outside 0001-01-01..9999-12-31) through the `time` or `jiff` `ToSql`
  /`IntoSql` conversions no longer panics: the parameter is rejected with
  `Error::Conversion` ("date out of range for SQL Server date
  (0001-01-01..9999-12-31)") when the statement is sent; no date is clamped.
  Without `tds73`, `PrimitiveDateTime`/`civil::DateTime` before 1753-01-01 or
  after 9999-12-31 are rejected the same way instead of being sent unvalidated.
  `OffsetDateTime` uses `checked_to_offset`, so the minimum `time` version is
  now 0.3.35.
- The login driver version is packed at compile time; a pre-release or build
  suffix (`-rc1`, `+meta`) is stripped instead of zeroing that part, and a
  malformed crate version fails the build rather than packing zero bits
  (RCA-IN-3, RCA-ENF-7).
- Encoding a two-byte-length column type (`NVARCHAR`, `VARCHAR`, `VARBINARY`,
  `CHAR`, `NCHAR`, `BINARY`) whose length is above 65 534 bytes now fails with
  `Error::Conversion` naming `type_length`, instead of silently declaring the
  column `(max)`. The driver's own `(max)` length (`u32::MAX`) is unchanged
  (RCA-IN-2).

### Performance

- Copy packet and column payloads into `BytesMut` in one operation instead of
  extending the destination one byte at a time (upstream Tiberius #470).

### Fixed (tooling)

- Cargo dependency updates can run again: the stable toolchain override now
  uses Rust's supported `rust-toolchain.toml` format instead of the deprecated
  one-line `rust-toolchain` file that Dependabot refuses to parse.

## Version 2.1.0

Released 2026-11-20.

### Added

- `Row::get_column_data` exposes a cell's raw `ColumnData` for callers that do
  not know its type in advance (upstream #304).
- `Row::get_case_insensitive` and `Row::try_get_case_insensitive` provide an
  opt-in lookup for inconsistently-cased legacy schemas (upstream #219).
- `Client::reset` restores a pooled connection to its login-time state through
  the TDS `RESETCONNECTION` packet status (upstream #299).
- `OwnedQueryStream` and `Client::into_query` / `into_simple_query` provide a
  `'static` stream of rows which owns its client or pool checkout, so repository
  methods can return streaming results (upstream #365).

### Security

- Hold the transitive `rustls-webpki` dependency at 0.103.13 or newer, the
  floor containing the RUSTSEC-2026-0104 fix.

## Version 2.0.0

A major release: see the BREAKING entries under "Changed" (async-std
removed, `encrypt` defaults to Required, default timeouts, additive CA trust
on rustls, `AADToken` holds `Zeroizing<String>`, MSRV 1.98, `chrono`
replaced by `jiff`). Much of it is ported from upstream Tiberius 0.13 work;
many thanks to the Tiberius team.

### Added (tooling)

- Benchmarks with criterion: `benches/offline.rs` (no server needed) and
  `benches/live.rs` (opt-in through `MSSQL_TEST_CONNECTION_STRING`). See
  CONTRIBUTING, "Benchmarks".
- Coverage with cargo-tarpaulin: `tarpaulin.toml` (offline) and
  `tarpaulin-live.toml` (with the live suite). Baseline with
  rustls + tds73 + decimal/time/jiff/sql-browser/serde: 46.6% of lines
  offline and 71.9% with the live suite against Azure SQL Edge.
- CI `coverage` job: the live coverage run against SQL Server 2022, with the
  percentage in the job summary and the reports uploaded as an artifact.
  It doesn't gate on a threshold.

Much of this cycle ports hardening and fixes from upstream Tiberius 0.13.0
([tiberius-rs/tiberius](https://github.com/tiberius-rs/tiberius), released
2026-09-24). Many thanks to the Tiberius team, especially Matthew Jackson.
See `tasks.md`'s "Upstream Tiberius 0.13.0" section for the full triage.

### Security

- A malicious or broken server (or, for the TLS pre-login and SQL Browser
  cases, anyone able to inject packets) could panic, hang or exhaust the
  memory of the client. Each of these is now an error:
  - a non-pre-login packet or a short length during the TLS handshake;
  - a 1–2 byte SQL Browser (SSRP) UDP reply;
  - a decimal/numeric precision or scale out of range, or a 16-byte
    magnitude above `i128::MAX`;
  - an ENVCHANGE packet size outside 512..=32767 (8 caused an infinite
    loop);
  - a ROW token before any COLMETADATA;
  - PLP/TEXT/NTEXT/IMAGE lengths up to `u64::MAX` reserved or zero-filled
    before any data arrived (now grown in bounded 64 KiB windows, with PLP
    capped at 2^31 - 1 bytes);
  - out-of-range `date`/`time`/`smalldatetime`/`datetime2`/`datetimeoffset`
    values read as jiff or `time` types;
  - column types `INSERT BULK` can't declare.
- With no TLS feature compiled in, `encrypt=true`/`yes`/`strict` in a
  connection string silently connected in plaintext. It is now an
  `Error::Tls` (upstream #305).
- The AAD bearer token was printed by `{:?}` on `Config`/`AuthMethod`, was
  never zeroized, and was sent through a non-zeroizing buffer. The LOGIN7
  and token buffers could also reallocate, leaving copies of credentials in
  freed memory. All fixed; see the BREAKING note below.

### Fixed

- TDS 8.0 Strict (`EncryptionLevel::Strict`, `encrypt=strict`) now does a raw
  TLS handshake. Before, the handshake records were wrapped in TDS
  PRELOGIN packets, which a real TDS 8.0 server can't parse.
- `DECIMAL(38,38)` (scale equal to the maximum precision) panicked on
  read. Reading a wide `DECIMAL(38, s)` into `rust_decimal::Decimal` now
  converts fallibly instead of panicking.
- Connection strings: an unquoted value containing `=` (e.g. a base64
  password `Password=Zm9vYmFy==`) failed to parse (upstream #313). The
  ADO.NET parser is now in-house and ADO.NET-aligned. Doubled quotes
  unescape, whitespace inside quotes is kept, and junk after `}` is an
  error.
- `INSERT BULK` now declares each character column's `COLLATE`, so text
  bulk-loaded into a column whose collation differs from the database
  default is no longer stored corrupted.
- Bulk insert: a row that failed to encode partway no longer desyncs the
  stream, and `]` in an ORDER-hint column name is now escaped.
- Bulk insert of money/smallmoney: a NaN, infinite or out-of-range `f64`
  is an error instead of being silently saturated (NaN was stored as 0).
  `Numeric` values are encoded exactly. NOT NULL money columns can now be
  bulk-inserted at all.
- Bulk insert into `text`/`ntext`/`image` columns works. Before, it failed
  with error 4804, and so did any bulk insert into a table that merely had
  such a column.
- No panic when the OS trust store is empty or one platform certificate
  fails to load (rustls). Setting both `TrustServerCertificate=true` and
  `TrustServerCertificateCA` in a connection string is now an error rather
  than a panic.
- Reserved COLMETADATA flag bits and DONE status bits from newer servers
  no longer fail the result set.
- A request cancelled mid-write (a dropped `query`/`execute` future, a
  `select!` or `timeout` firing during a large send) used to leave a torn
  message on the wire. The next use then appended to it, and the server
  dropped the connection. That next use now fails immediately with a clear
  "partly written request" error; open a new connection.
- `char`/`varchar`/`text` data in legacy CP437 and CP850 collations (e.g.
  `SQL_Latin1_General_CP437_BIN`, `SQL_1xCompat_CP850_CI_AS`) can now be read
  and bulk-inserted. Before, both failed with "unsupported encoding".
- native-tls now requests the `tds/8.0` ALPN protocol for
  `EncryptionLevel::Strict`, as rustls already did, instead of logging a
  warning that it couldn't.
- rustls: a rejected server certificate is now an `Error::Tls` explaining
  the remedies (`trust_cert_ca`, `trust_cert`, native-tls) instead of an
  opaque I/O error (upstream #327).
- `ApplicationIntent=readonly` (any letter case, as ADO.NET accepts) now
  requests read-only intent. Before, only the exact spelling `ReadOnly` did.
- A `smallint` column can be read as `i32` (lossless widening).
- `row.get("r#name")` now prefers a column literally named `r#name` before
  falling back to `name`.
- `FOR BROWSE` queries (and other browse-mode results) no longer fail with
  "invalid token type a4": COLINFO and TABNAME tokens are skipped.
- ERROR, INFO and LOGINACK tokens are parsed within their declared length,
  so a length that disagrees with the fields no longer desyncs every later
  token. An odd-length ORDER token is an error.
- An RPC parameter name longer than 255 UTF-16 code units, or a procedure
  name longer than 65535, is an error. Before, the length wrapped or was
  truncated and the request was malformed.
- `examples/aad-auth.rs` requested the wrong token scope; Azure SQL needs
  `https://database.windows.net/.default`.

### Added

- Client-certificate (mutual TLS) authentication:
  `Config::client_certificate(cert, key)` on rustls (PEM/DER) and
  native-tls (PEM), and `Config::client_certificate_pkcs12(path, password)`
  on native-tls and vendored-openssl. The password is zeroized and redacted
  from `Debug`. Also on `ConfigBuilder`.
- Table-valued parameters for `call_procedure`:
  `ProcParam::table("@rows", "dbo.MyType", rows)`, with rows as `TokenRow`s
  in the table type's column order. The client fetches the type's columns
  from the server first. Unlike upstream's version there's no derive macro,
  and the type name is validated and bracket-quoted rather than interpolated
  into SQL.
- Transaction Manager requests: `Client::begin_transaction`,
  `begin_transaction_with_isolation(IsolationLevel)`, `commit_transaction`,
  `rollback_transaction`, `save_transaction(name)` and (fork addition)
  `rollback_to_savepoint(name)`, plus the `IsolationLevel` enum.
- NULL parameters of `bool`, the integer and float types and `Uuid` are
  sent typed rather than as the untyped NULLTYPE, so `call_procedure`
  accepts them as `OUTPUT` placeholders (`&None::<i32>`).
- CLR UDT columns (`geography`, `geometry`, `hierarchyid`, user-defined CLR
  types) can be read; their values are the raw serialized bytes as
  `ColumnData::Binary`. Before, they failed with "unsupported column type".
- `sql_variant` columns can be read. Each value comes back as the
  `ColumnData` of its base type (int as `I32`, nvarchar as `String`, and so
  on), and NULL as `String(None)`. Before, any `sql_variant` column, including
  `SELECT SERVERPROPERTY(..)`, failed with "unsupported column type". Bulk
  insert into a `sql_variant` column works too, with each value stored as
  its own base type.
- `Config::lossy_codepage_decoding` / `ConfigBuilder::lossy_codepage_decoding`
  (default `false`): decode `char`/`varchar`/`text` leniently, so invalid
  sequences become U+FFFD instead of returning `Error::Encoding`. Encoding
  stays strict either way.
- `Row::builder()` / `RowBuilder`, which adds each column's name, type and
  value together, for building `Row` fixtures in tests (upstream #383).
  Complements the existing `Row::new`.

### Changed

- BREAKING: async-std support is removed. async-std is discontinued
  (RUSTSEC-2025-0052), and its maintainers recommend smol. The
  `sql-browser-async-std` feature is gone: use `sql-browser-smol`, which has
  the same `TcpStream::connect_named` API. `Client` itself still works over
  any futures-rs `AsyncRead + AsyncWrite`. Upstream Tiberius 0.13 made the
  same change.
- BREAKING (rustls): `trust_cert_ca` / `trust_cert_ca_bundle` (and
  `TrustServerCertificateCA=`) now *add* the CA to the system trust store,
  as they already did on native-tls and vendored-openssl and as documented.
  On rustls they used to *replace* it, so a server with a publicly trusted
  certificate was rejected. If you relied on that pinning, switch to the new
  `Config::trust_cert_ca_only(path)` (rustls only). Also, on every backend,
  every certificate in a PEM CA file is now trusted (rustls rejected
  multi-cert files, and native-tls/openssl used only the first), and an
  empty CA file or bundle is an error.
- rustls negotiates TLS 1.3 as well as 1.2 for TDS 8.0 Strict connections,
  instead of being pinned to TLS 1.2. Other encryption levels use the TDS 7.x
  handshake, which supports TLS only up to 1.2, so they stay on 1.2 (offering
  1.3 there breaks against a server that allows it). Verified live: Strict on
  SQL Server 2025 negotiates TLS 1.3 and TDS 8.0.
- BREAKING: a connection string without an `encrypt` key now means
  `encrypt=true` (Required) when a TLS backend is compiled in, matching
  modern ADO.NET and `Config::new()`'s own default. Before, it meant `Off`
  (only the login encrypted). Pass `encrypt=false` explicitly for the old
  behaviour. No-TLS builds are unchanged (`NotSupported`). Ported from
  upstream Tiberius 3e6afc3.
- BREAKING: connections now time out by default instead of potentially
  hanging forever (upstream issues #375, #360; ported from upstream
  Tiberius 2c63330). This matches ADO.NET's two settings:
  - `Config::handshake_timeout` (default 15s) bounds PRELOGIN, TLS and
    login. Each stage is logged at DEBUG.
  - `Config::command_timeout` (default 30s) bounds each server round-trip
    while reading results. It resets on every token, so it measures a
    stalled server, not total query time. When it fires, the read fails
    with `Io` `TimedOut`, and the connection is unusable afterwards.
  A statement that runs longer than 30s before the server answers (a long
  `WAITFOR`, a big sort, a slow procedure) now fails unless you raise
  `command_timeout` or pass `None`. Both have `ConfigBuilder` setters.
  Adds the runtime-agnostic `futures-timer` dependency.
- rustls: a `CryptoProvider` installed process-wide by the application
  (`CryptoProvider::install_default`, e.g. aws-lc-rs or a FIPS provider) is
  now used. ring remains the default when none is installed.
- `bulk_insert*` and `column_metadata` now reject a table or column name
  that can't be a legitimate identifier before building SQL from it:
  control characters, an unbalanced `]` or `)`, an unterminated `[`, a
  top-level space, comma or `;`, or text spliced after a closing `]`/`)`.
  Normal, bracket-quoted, multi-part and `#`/`##` temp names are unaffected.
  This is defense-in-depth only. Don't pass untrusted names.
- BREAKING: `AuthMethod::AADToken` now holds `zeroize::Zeroizing<String>`
  instead of `String`, and its `Debug` shows `<HIDDEN>`. Construct it with
  `AuthMethod::aad_token(..)`, which is unchanged.

- BREAKING: the minimum supported Rust version is now 1.98 (current stable
  1.100 minus two).
- BREAKING: the `chrono` feature was removed and replaced by a `jiff`
  feature (`jiff` 0.2). Mappings: `date` <-> `jiff::civil::Date`, `time` <->
  `jiff::civil::Time`, `datetime`/`datetime2`/`smalldatetime` <->
  `jiff::civil::DateTime`, `datetimeoffset` <-> `jiff::Timestamp` (UTC
  instant) or `jiff::Zoned` (fixed offset kept). Unlike the old chrono
  `DateTime<Utc>` reader, `Timestamp` treats the wire date/time of a
  `datetimeoffset` as UTC (as TDS defines it) and does not subtract the
  offset again.
- GitHub Actions pins bumped (codeql-action 4.39.1, crates-io-auth-action
  1.0.6, setup-docker-action 5.6.0, dtolnay/rust-toolchain).


## Version 1.1.0

### Changed

- Dependencies updated: `thiserror` 2, `asynchronous-codec` 0.7, `pretty-hex`
  0.4, `uuid` 1.28, `zeroize` 1.9.1; the optional `libgssapi` 0.11 and `sspi`
  0.23 (the `integrated-auth-gssapi` and `sspi-rs` features); and the internal
  `runtimes-macro` proc-macro moved to `syn` 3 / `darling` 0.24. The
  `async-std`-based dev-only runtime in the test harness moved to `smol`. No
  public API change.

### Added

- `Client::call_procedure`, `ProcParam`, `QueryStream::into_output_params`
  and `OutputParams` - call a stored procedure by name with `OUTPUT`
  parameters and read back its `RETURN` value, closing three gaps that
  together made this impossible before ([prisma/tiberius#275](https://github.com/prisma/tiberius/issues/275)):
  the RPC-by-name wire path (`RpcProcIdValue::Name`'s `Encode` impl) was a
  literal `todo!()`; nothing in the public API could set the `ByRefValue`
  ("this is `OUTPUT`") flag on a parameter; and the already-decoded
  `RETURNVALUE`/`RETURNSTATUS` tokens were silently discarded by
  `QueryStream`'s token dispatch. An `OUTPUT` parameter's placeholder value
  must be a concrete, non-`NULL` value of the right type (e.g. `&0i32`, not
  `&None::<i32>`) - confirmed live that SQL Server rejects an untyped
  `NULL` bound as `OUTPUT` outright, since (unlike `execute`/`query`'s
  `sp_executesql` wrapper) there's no separate type-declaration string for
  it to learn the type from otherwise; checked client-side with a clear
  error before anything is sent, rather than round-tripping to SQL
  Server's own far less obvious one.

### Fixed

- Cancelling (dropping) an in-flight query - e.g. wrapping `simple_query`
  or `query` in `tokio::time::timeout` - used to leave the connection
  unusable for however long the abandoned request would otherwise have
  taken to finish server-side, since nothing ever told the server to stop
  ([prisma/tiberius#300](https://github.com/prisma/tiberius/issues/300) /
  [#79](https://github.com/prisma/tiberius/issues/79)). `flush_stream`
  (already called before every query) now sends a TDS Attention (cancel)
  signal whenever the previous response wasn't fully read, and waits for
  the server's acknowledgement before considering the connection clean
  again - correctly handling the case where the original request had
  already fully completed by the time Attention arrived (a distinct,
  later acknowledgement message, verified live) as well as the case
  where it was genuinely still executing (an immediate one).
- Binding a `Numeric`/`Decimal` query parameter (e.g. via `bulk_insert`)
  whose scale didn't match the target column's declared scale hit a
  `todo!()` panic in `ColumnData::encode` instead of either converting or
  erroring. Now rescaled losslessly when possible (e.g. a whole-number
  value into a `DECIMAL(_, 2)` column just appends zero digits); when the
  value actually has more decimal places than the column allows, this
  returns `Error::BulkInput` instead of silently truncating or panicking.
  Found by source review, not a report; client-triggered, not
  server-controlled, so not the same DoS class as the decoder panics
  above.

## Version 1.0.2

### Fixed

- `VarLenContext::encode` panicked with `todo!()` when asked to encode a
  `VarLenType::SSVariant` or `VarLenType::Udt` column (e.g. via
  `bulk_insert` with a hand-built `TypeInfo`) — the encode-side
  counterpart of `TypeInfo::decode`'s `SSVariant`/`Udt` fix in 1.0.1.
  Client-triggered, not server-controlled, so not the same DoS class;
  present upstream too. Now returns `Error::Protocol`.

## Version 1.0.1

### Security

Three more sites in the same denial-of-service class as the "seven sites"
fix for prisma/tiberius#424 (v1.0.0's Security section above), found by an
internal security review's fuzzing harness rather than upstream:

- `TypeInfo::decode` panicked with `todo!()` on a COLMETADATA column of
  type `SSVariant` (`sql_variant`, 0x62) or `Udt` (a CLR user-defined
  type, 0xF0) — both real, on-the-wire type bytes a conforming server can
  send; `VarLenType::try_from` already accepted them, so nothing
  malformed was needed to reach the panic.
- `TokenEnvChange::decode` used a bare `assert!(len == 8)` — live in
  release builds, unlike `debug_assert!` — on the transaction descriptor
  length in a `BeginTransaction`/`EnlistDTCTransaction` ENVCHANGE token;
  255 of the 256 possible byte values triggered it.
- `column_data::int::decode` panicked with `unimplemented!()` on any
  `Intn` length byte other than 0, 1, 2, 4, or 8.

All three now return `Error::Protocol` instead. Fixing the first also
closed off three further `todo!()`/`unimplemented!()` sites downstream
(`BaseMetaDataColumn::null_value`'s and `column_data::var_len::decode`'s
`Udt`/`SSVariant` arms, and `ColumnData::decode`'s catch-all for
`VarLenSizedPrecision`) that depended on a `TypeInfo` carrying one of
these type tags ever existing — traced the full call graph to confirm
each is now genuinely unreachable, not just untested, and left them as
`unreachable!()` rather than silently deleting the arms.

## Version 1.0.0

### Added

- `Config::builder()` / `ConfigBuilder`, a chainable alternative to
  `Config::new()` plus setters — purely additive, every existing setter is
  unchanged.
- `Config::packet_size` — request a non-default TDS packet size
  (512–32767), with client-side range validation.
- `Config::multi_subnet_failover` — race a connection attempt against every
  address a SQL Server Always On availability group listener resolves to,
  concurrently, instead of trying them one at a time.
- `Config::client_name`, `Config::host_name_in_certificate`,
  `Config::send_string_parameters_as_unicode` — LOGIN7 workstation name,
  certificate hostname override for proxies/load balancers, and an escape
  hatch to send `&str`/`String` parameters as `VARCHAR` instead of always
  `NVARCHAR`.
- `Config::trust_cert_ca_bundle` — trust a CA certificate from bytes
  already in memory (a secret manager, an embedded asset), not just a file
  path.
- `rustls-webpki-roots` feature and `Config::trust_webpki_roots` — validate
  against Mozilla's bundled root CA list instead of the OS trust store,
  for containers that don't ship one.
- `EncryptionLevel::Strict` — TDS 8.0 "Strict" encryption, moving the TLS
  handshake before PRELOGIN (SQL Server 2022+ or Azure SQL).
- `sspi-rs` feature — a pure-Rust NTLM backend for `AuthMethod::Windows` on
  Unix, without needing a real Kerberos ticket cache (unlike
  `integrated-auth-gssapi`).
- `Client::bulk_insert_columns` and `Client::bulk_insert_with_options` —
  bulk-insert into a specific column list (in any order), with
  `SqlBulkCopyOptions` (`TABLOCK`, `KEEP_NULLS`, `CHECK_CONSTRAINTS`,
  `FIRE_TRIGGERS`, preserving identity values) and an `ORDER` hint,
  mirroring .NET's `SqlBulkCopy`. `bulk_insert` is now a thin wrapper
  around `bulk_insert_with_options`.
- `Client::column_metadata` — inspect a table's columns (name, type,
  nullability, identity/computed) without touching row data.
- `FromSql`/`FromSqlOwned`/`ToSql`/`IntoSql` implementations for
  `ColumnData` itself, and `IntoSql` for `rust_decimal`'s `Decimal`
  (`ToSql` already existed).
- `From<Row> for TokenRow`, to re-insert a row read from one query as bulk
  insert or statement parameters without copying each cell by hand.
- `Query::placeholders`, `Query::bind_iter`, and `Query::MAX_PARAMETERS` —
  build a SQL `IN (...)` placeholder list, bind an iterator of values in
  order, and the server's 2100-parameter-per-statement limit.
- Zeroizing of SQL Server and Windows/NTLM passwords in memory
  (`SqlServerAuth`/`WindowsAuth` now hold `Zeroizing<String>`), and of the
  LOGIN7 packet buffer after it's sent on the wire.
- `docker/test-server.sh`, a podman/docker helper for running the
  integration test suite against a local SQL Server container.
- `QueryIdx`, `TypeInfo`, and `BaseMetaDataColumn` exported from the crate
  root — all three were already `pub` internally but unreachable from
  outside the crate, blocking generic wrappers over `Row::try_get` and
  full use of `Client::column_metadata`'s return type.
- `Row::new` — a public constructor, for building `Row` fixtures in tests
  without a live connection.
- `PartialEq` for `Column`, `TokenRow`, and `Row`, for `assert_eq!`-style
  test comparisons (deliberately not `Eq`: `ColumnData` can hold `f32`/
  `f64`, and NaN breaks `Eq`'s reflexivity contract).
- `impl Debug for dyn ToSql`, so a struct holding a `&dyn ToSql`/
  `Box<dyn ToSql>` field (e.g. a query builder) can derive `Debug`.
- `serde` feature — optional `Serialize`/`Deserialize` for the query
  result types (`Row`, `Column`, `ColumnType`, `ColumnData`, `TokenRow`,
  `Numeric`, and the `time`/`xml` types), so results can be shipped over
  the network as JSON. Off by default.

### Changed

- `bulk_insert`'s identity/computed-column exclusion now correctly checks
  `usUpdateable` as the 2-bit value MS-TDS defines it as (0 = read-only,
  1 = read/write, 2 = unknown), rather than checking one bit of it in
  isolation — several `ColumnFlag` bit positions were also off by 1–2 bits
  against the MS-TDS spec (`Identity`, `Computed`, `FixedLenClrType`,
  `SparseColumnSet`, `Encrypted`, and the two `Updateable` bits).
- Selecting a non-default TLS backend (`rustls` or `vendored-openssl`)
  without `--no-default-features` no longer fails to compile with a
  duplicate-symbol error; exactly one backend now compiles in, at priority
  `rustls` > `vendored-openssl` > `native-tls`.
- `QueryStream::into_results` no longer miscounts result sets when a
  multi-statement batch includes an empty one.
- Column names that are SQL Server reserved words or contain spaces no
  longer break `bulk_insert`'s generated `INSERT BULK`/`SELECT TOP 0`
  statement text (bracket-quoted now, with `]` doubled per SQL Server's
  own escaping rule).
- Minimum Supported Rust Version policy: current stable minus two minor
  releases, checked in CI against the pinned version in `rust-version`.
- `Config::trust_cert_ca`/`ConfigBuilder::trust_cert_ca` now take
  `impl Into<PathBuf>` instead of `impl ToString`, so a path built from
  non-UTF8 bytes can be passed directly; every existing `&str`/`String`
  caller keeps compiling unchanged.
- Column-name lookup (`row.get("name")`/`try_get`) now strips a leading
  `r#` raw-identifier prefix before matching, so a column literally named
  `type` can be found via the `r#type` identifier a `FromRow`-style derive
  macro generates for a Rust keyword.
- Routine connection-lifecycle logs (TLS handshake, database/collation/
  packet-size change, login-ack version, feature-ack, server info
  messages) moved from `INFO` to `DEBUG`, so they no longer flood logs for
  short-lived pooled connections.
- PLP-encoded values (`VARCHAR(MAX)`/`NVARCHAR(MAX)`/`VARBINARY(MAX)` and
  similar) are now bulk-read instead of one byte at a time, for a
  measurable throughput improvement on large text/blob columns.

### Fixed

- Two protocol-encoding bugs found via live-server testing rather than unit
  tests alone: a panic when bulk-inserting into a `money`/`smallmoney`
  column, and RPC parameters with an overridden type (e.g. sending a
  `&str`/`String` as `VARCHAR` instead of `NVARCHAR`) corrupting the wire
  stream by omitting the `TYPE_INFO` header.
- The NTLM/GSSAPI continuation packet now uses the SSPI packet type (0x11)
  instead of LOGIN7's (0x10), across all three call sites that send one
  (`winauth` Integrated and Windows auth, and Unix GSSAPI Integrated auth).
- `PacketSize` and `Database` `ENVCHANGE` `Display` output no longer swaps
  the old and new values (MS-TDS 2.2.7.10 puts the new value first).
- Sign and padding in `Numeric`'s string formatting for negative values.
- Malformed UTF-16 in a row value is now replaced rather than causing a
  decode error.
- `DateTime2` can now be converted to `Datetimen` for `bulk_insert`.
- `Row::try_get`/`get` no longer panic on an out-of-range `usize` index;
  `try_get` now returns the same `Error::Conversion` a missing column name
  already did, and `get` (which unwraps `try_get`) documents that as its
  panic condition rather than an out-of-bounds slice access.
- A `DATE` column's `TYPE_INFO` no longer has a spurious length/scale byte
  written for it, which used to shift every subsequent column's
  `TYPE_INFO` in the same `COLMETADATA` token by one byte and corrupt
  `bulk_insert` whenever a `DATE` column wasn't last.
- `FromSql` null-widening is now symmetric across all six numeric widths
  (`u8`/`i16`/`i32`/`i64`/`f32`/`f64`): reading a NULL column as a
  different-width Rust type (e.g. a NULL `smallint` as `i32`) no longer
  fails with "cannot interpret ... as an ... value" unless a previous fix
  happened to add that specific pair.
- Bulk-inserting a value whose encoded length exceeds 65535 bytes into a
  `VARCHAR(MAX)`/`NVARCHAR(MAX)`/`VARBINARY(MAX)` column no longer fails
  with a nonsensical "exceed column limit 65535" — that check was
  comparing against the wire's MAX-column sentinel as if it were a real
  limit.
- Binding a non-finite (`NAN`/`INFINITY`) `f32`/`f64` query parameter is
  now rejected client-side with a clear error, instead of round-tripping
  to the server for a cryptic error 8023.

### Security

Two denial-of-service fixes reported by North Echo Security Research
against upstream Tiberius, both cherry-picked here:

- Seven sites in the TDS decoder responded to unexpected but
  server-controlled bytes with `panic!`, `unimplemented!`, or `.unwrap()`
  instead of returning `Err` — a malicious, compromised, or
  protocol-confused server could crash the client process
  (prisma/tiberius#424).
- `PreloginMessage::negotiated_encryption` panicked, rather than returning
  an error, when the client requested `EncryptionLevel::On` and the server
  refused with `Off`/`NotSupported` during PRELOGIN, before authentication
  and before TLS is established (prisma/tiberius#425).

Two more, found in this fork's own issue triage rather than reported
upstream:

- With no TLS feature (`rustls`/`native-tls`/`vendored-openssl`) compiled
  in, requesting `EncryptionLevel::On`/`Required` used to silently connect
  in cleartext instead of erroring — leaking the login credentials and all
  query traffic on the wire while the caller believed `encrypt=true` was
  in effect. Only `Strict` had a hard-error guard for this case; `On`/
  `Required` now get the same treatment (`Off`/`NotSupported` still
  proceed, since cleartext is what was actually requested/negotiated
  there).
- Decoding a legacy `datetime` value before 1900 (a negative day offset
  from 1900-01-01, valid back to SQL Server's minimum of 1753-01-01) used
  to panic with an integer overflow — ordinary, in-range data (a
  birthdate, a founding date) could crash the client, the same DoS class
  as the two decoder panics above.

Dependency updates and `cargo audit` findings are tracked in
`.cargo/audit.toml`; GitHub Dependabot is enabled for both scheduled
version updates and security updates.

## Version 0.12.3
- feat: improve column type accuracy (#347)
- fix: encoding of zero-length values for large varlen columns (#315)
- update tokio_rustls (#306)
- Allow iterating over the cells in a row. (#303)
- Send ReadOnlyIntent when ApplicationIntent=ReadOnly specified (#297)
- Replace encoding with encoding_rs (#285)
- Disable chrono's oldtime feature (#284)

## Version 0.12.2

- Update connection-string crate to 0.2 (#286)

## Version 0.12.1

- fix: bigdecimal conversion overflow (#271)
- Reduce futures crate dependency footprint (#270)

## Version 0.12.0

- BREAKING: Correctly convert DateTimeOffset to/from database (#269)
  Please read the [issue](https://github.com/prisma/tiberius/issues/260)
  carefully before upgrading.

## Version 0.11.8

- feat: improve column type info (#347)

## Version 0.11.7

- chore: Update connection string to 0.2 (#286)

## Version 0.11.6

- fix: bigdecimal conversion overflow (#271)

## Version 0.11.5

- Close connection explicitly (#268)

## Version 0.11.4

- Fix buffer overrun on finalize (#266)
- Correctly parse (local) server name (#259)

## Version 0.11.3

- Cleanup TokenRow public API (#255)
- Fix null values in NBC rows (#253)

## Version 0.11.2

- Fix error ordering (#248)

## Version 0.11.1

- Don't load native roots for trust-all config (#243)
- Propagate errors correctly (#247)

## Version 0.11.0

- BREAKING: bigdecimal crate upgraded to 0.3 major and has to be of
  the same major in other crates using Tiberius.
- Handle negative scale from a BigDecimal (#240)

## Version 0.10.0

- BREAKING: uuid crate upgraded to 1.0 major and has to be of the same
  major in other crates using Tiberius.

## Version 0.9.5

- Add fractional seconds precision for datetime2 (#235)

## Version 0.9.4

- Fix SQL Browser response parsing error (#229)
- Bulk uploads (#227)

## Version 0.9.3

- Enable SSL if using vendored-openssl feature (#225)

## Version 0.9.2

- Allow statically linking against OpenSSL (#222)

## Version 0.9.1

- Support AAD token authentication (#215)

## Version 0.9.0

- (BREAKING) support rustls, switch between native-tls and rustls.
  the feature flag vendored-openssl is gone. instead if needing vendored TLS,
  use feature flag rustls

## Version 0.8.0

- (BREAKING) fix: correctly decode null integers (#209)

## Version 0.7.3

- Fixing an accidentally renamed time module, that would've been a breaking change.

## Version 0.7.2

- Dynamic query interface (#196)
- Support for `time` 0.3.x (#201)
- Additional option to add custom-ca to root certificates (#203, thx @lostiniceland)

## Version 0.7.1

- Support all pre-login tokens

## Version 0.7.0

- Remove async-std from deps if using tokio
- show TokioAsyncWriteCompatExt in Client docs (#183)
- Upgrade to Rust edition 2021 (#180)

## Version 0.6.5

- Constrain UUID features and optionalize winauth dependency (smaller binaries)

## Version 0.6.4

- Use bundled bigint from bigdecimal

## Version 0.6.3

- Bignum/bigint compilation problems fixed.

## Version 0.6.2

- Improvement on waker calls. We used to wake the runtime too often, this should improve performance.

## Version 0.6.1

- SQL Browser for the smol runtime.

## Version 0.6.0

- Refactor stream handling to something more rusty (#166). This is a breaking
  change, if relying on the asynchronous stream handling of QueryResult. Please
  refer to the updated documentation.

## Version 0.5.16

- Allow setting application name per connection (#161)

## Version 0.5.15

- Split column decoding into modules (speeding up TEXT/NTEXT/IMAGE decoding a lot) (#153)

## Version 0.5.14

- Handle collations for CHAR and TEXT values (#153)

## Version 0.5.13

- Add Config parsing for "Integrated Security" (two words)
- Unified bitflag setup
- Correct default ports
- Update to enumflags2 0.7

## Version 0.5.12

- Warnings should not affect metadata fetching (#139)

## Version 0.5.11

- Fixing of all clippy warnings. This might have some performance benefits and
might also fix some weird bugs in environments where we can't guarantee the
evaluation order. (#136)
- Add info of LCID and sort id to colation errors (#138)

## Version 0.5.10

- Remove a rogue `dbg!`

## Version 0.5.9

- Set the `app_name` in LOGIN7 to `tiberius`. This allows connecting to servers
  that expect the value to not be empty (see issue #127).

## Version 0.5.8

- Try out all resolved IP addresses (#124)

## Version 0.5.7

- Set server name in the login packet (#122)

## Version 0.5.6

-  Fix for handling nullable values (#119 #121)

## Version 0.5.5 and 0.4.21

Catastropichal build failures with feature flags fixed.

## Version 0.5.4 and 0.4.20

Removed the tls feature flag to simplify dependencies. This means you will
always get a TLS-enabled build, and can disable it on runtime. This also means
we don't always compile async-std if wanting to use tokio, and so forth.

Fixes certain issues with vendored OpenSSL on macOS platforms too.

## Version 0.5.3

Changed futures-codec2 to asynchronous-codec, due to former was yanked.

## Versions 0.5.2 and 0.4.19

Introducing working TLS support on macOS platforms.

Please read the issue:

https://github.com/prisma/tiberius/issues/65

## Version 0.5.1

Internally upgrade bytes to 1.0. Should have no visible change to the apis.

## Version 0.5.0

If using Tiberius with Tokio and SQL Browser, this PR will upgrade Tokio to 1.0.

0.4 branch will be updated for a short while if needed and until the ecosystem
has completely settled on Tokio 1.0.

## Version 0.4.18

- Allow `databaseName` in connection string to define the database (#108)
- Implement reader functions for standard string data (#107)
- Fix a time conversion error (#106)

## Version 0.4.17

- Fixing error swallowing with `simple_query` and MARS (#105)
- Fixing transaction descriptor reading (#105)
- Fixing envchange token reads (#105)

## Version 0.4.16

- Handle all MARS results properly (#102)

## Version 0.4.14

- Support alternatively `BigNumber` when dealing with numeric values.
- Document feature flags

## Version 0.4.13

- Realizing UTF-16 works just fine with SQL Server. Reverting the UCS2, but
  still keeping the faster writes.

## Version 0.4.12

*SKIP this, go directly to 0.4.13*

- A typo fix in README (#94)
- Faster string writes with better length handling. UCS2 for writes (#95).

## Version 0.4.11

- Allow disabling TLS in connection string (#89)
- Use connection-string for ado.net parsing (#91)
- Handle JDBC connection strings (#92)

## Version 0.4.10

- Handling nullable int values, fix for #78 (#80)
- Reflect tweaks to upstream libgssapi crate (#81)
- Skip default features in libgssapi (for macOS support)
- Handle env change Routing request (#87)

## Version 0.4.9

- BREAKING: `AuthMethod::WindowsIntegrated` renamed to `AuthMethod::Integrated`.
- Use GSSAPI for IntegratedSecurity on Unix platforms
- Fix module docs for examples
- Make `packet_id` wrapping explicit
- Add DNS feature to Tokio

## Version 0.4.8

- BREAKING: `ColumnData::I8(i8)` is now `ColumnData::U8(u8)` due to misunderstanding how `tinyint` works. (#71)
- Skip any received `done_rows` amounts and avoid creating extra resultsets (#67)
- Actually run the chrono tests (#72)
- Fix GUID byte ordering (#69)
- Fix null time/datetime2/datetimeoffset handling (#73)
- Null image data should be `Binary`, not `String`

## Version 0.4.7

- Pass hostname to TLS handshake, allowing usage with AzureSQL using
  `TrustServerCertificate=no`
  ([#62](https://github.com/prisma/tiberius/pull/62))

## Version 0.4.5

- Documenting type conversions and re-exporting chrono types
  ([#60](https://github.com/prisma/tiberius/pull/60))

## Version 0.4.4

- Fixing multi-part table names in `IMAGE`, `TEXT` and `NTEXT` column metadata
  ([#58](https://github.com/prisma/tiberius/pull/58))

## Version 0.4.3

- Starting transactions with `simple_query` now works without crashing
  ([#55](https://github.com/prisma/tiberius/pull/55))

## Version 0.4.2

- Fixing old and wrong `ExecuteResult` docs
- Adding `rows_affected` method to `ExecuteResult`

## Version 0.4.1

- Add all feature flags for docs.rs build

## Version 0.4.0

- A complete rewrite from 0.3.0
- Not bound to Tokio anymore, independent of the runtime
- Support for many more types
- Async/await, futures 0.3
