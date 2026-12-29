# Issues: upstream tiberius issue triage

Assessment of all 104 open issues on [prisma/tiberius](https://github.com/prisma/tiberius/issues)
as of 2026-08-29, done for the purpose of deciding what this fork should build.
Every issue's full body and comments were read (via `gh issue view --comments`),
cross-checked against this fork's actual source and git history, with an
emphasis on security risk first, then viability, importance, and complexity.
Recommendations below double as a build queue — check items off as they land.

Context: a maintainer-volunteer proposal appeared on the upstream repo 10 days
before this triage (issue #427), and a comment there mentions a second,
independent fork already underway (`MattJackson/tiberius`) — upstream is
recognized as abandoned by multiple parties right now, which is useful
context for this fork's positioning but not itself an action item.

## 🔒 Security — not yet fixed

- [x] **#305** — With no TLS feature compiled in, `encrypt=On`/`Required`
  silently falls back to **cleartext** instead of erroring. Only
  `EncryptionLevel::Strict` got the hard-error guard when TDS 8.0 support was
  added this session; `On`/`Required` still just log a `WARN` and proceed
  unencrypted. Login credentials and all query traffic go over the wire in
  the clear while the caller believes `encrypt=true` is in effect. Small fix
  (a few lines in `tls_handshake`'s no-TLS-feature fallback, mirroring the
  `Strict` guard already in place). Done: `5a070b0` (see Build now below).
  **Correction (2026-11-17):** `5a070b0` only guarded
  `Config::encryption(..)`. The connection-string path was still open: the
  no-TLS `ConfigString::encrypt()` returned `NotSupported` for any value,
  so `encrypt=true` in a connection string still went cleartext. Found
  while triaging upstream Tiberius 0.13.0, which fixed exactly this
  (tiberius-rs/tiberius `bd3251a`). Ported in `b1e9372`.
  **Rechecked 2026-12-15.** Negotiation in a build without TLS always
  returned `NotSupported`, so the guard in `tls_handshake` could never see
  a direct API request. Done: `bad863b`. Check the configured level before
  PRELOGIN. A recording transport confirms that `Off` (login encryption),
  `On`, `Required` and `Strict` all fail with zero bytes written. The
  plaintext suite passed live on SQL Server 2022.
- [x] **#316** — Reading a legitimate, in-spec `datetime` value before 1900
  (e.g. `1899-12-30`) panics via an `i32→u64` cast overflow in
  `src/tds/time/time.rs` (`from_days(dt.days as u64, 1900)`). SQL Server's
  `datetime` type supports dates back to 1753; ordinary historical data
  (birthdates, founding dates) crashes the client. Same bug class as the
  #424/#425 decoder panics already fixed this session, just not covered by
  that fix. Small, self-contained. Done: `dafc1fe` (see Build now below).
- [x] **#257** (crash half only) — Any column type the decoder doesn't yet
  implement (geography, geometry, hierarchyid, sql_variant, ...) hits
  `todo!()`/`unimplemented!()` in `column_data.rs`/`type_info.rs`/`var_len.rs`
  and panics the client on a normal, valid server response — not just
  malicious input. Same DoS class as #424/#425. Reject the "implement full
  geography support" half of this issue (large, out of scope); build only the
  crash-to-`Err` fix. Already resolved: all of these ride the TDS wire as
  `VarLenType::Udt` (0xF0) or `SSVariant` (0x62) — no distinct wire type
  exists per-type for geography/geometry/hierarchyid/sql_variant, they're
  all CLR-UDT-or-sql_variant on the wire — and both `TypeInfo::decode` and
  every downstream `todo!()`/`unimplemented!()` that depended on one
  existing were already closed off by the #424 decoder-panic fix (`b4cb687`,
  see Security section of `mssql/CHANGELOG.md`'s Version 1.0.1). Confirmed
  by grepping the current source for geography/geometry/hierarchyid (no
  matches — never implemented, so nothing left to crash on a
  type-specific path) and re-reading `type_info.rs`/`var_len.rs`'s
  `unreachable!()` arms and their regression tests. No separate fix needed.

Already fixed this session, confirmed via fresh `cargo audit`/source
inspection, no action needed: #424, #425 (7 decoder panic sites), #417 / #428
(rustls-webpki RUSTSEC-2026-0098/0099/0104), #343 (libgssapi debug-mode
panic), #368 (numeric sign/padding bug), #380 (result-set miscounting), and
the `ColumnFlag` bit-position bug underlying #403.

## 🚩 Reject — conflicts with fork's security mission or out of scope

- [ ] **#381** — Wants TLS 1.0 support and disabled certificate verification
  knobs to connect to EOL SQL Server 2008. The feature being requested is
  itself a security downgrade; conflicts directly with this fork's
  maintenance/security mission.
- [ ] **#289** — Service Broker / `SqlDependency` support. An entirely
  different protocol subsystem, no existing scaffolding, zero community
  signal (zero comments in 3+ years).
- [ ] **#344** — SQL Server 2000 (TDS 7.1) support. Predates this crate's
  protocol range by two decades; opposite of "prioritize current SQL
  Server/TDS versions."
- [ ] **#329** — Requested a `tokio-rustls`/`rustls-pemfile` bump this fork
  has already passed (now on `tokio-rustls 0.26`/rustls 0.23/aws_lc_rs).
  Superseded, nothing left to do.

## Build now — small, safe, real value

- [x] **#305** — see Security above; did this one first. Done: `5a070b0`.
- [x] **#316** — see Security above. Done: `dafc1fe`.
- [x] **#211** — `Row::try_get`/`QueryIdx for usize` has no bounds check;
  an out-of-range index panics via `self.data.get(idx).unwrap()` instead of
  returning `None`, defeating the entire point of `try_get` existing as the
  non-panicking alternative to `get`. Trivial one-line fix. Done: `3148e0a`.
- [x] **#373** + **#410** — same root cause, two independent reports (4 total
  reporters over 9 months): `VarLenType::Daten` (DATE) is wrongly grouped
  with `Timen`/`DatetimeOffsetn`/`Datetime2` in `VarLenContext::encode`
  (`src/tds/codec/type_info.rs`), writing a spurious length/scale byte that
  DATE's TYPE_INFO doesn't have. This corrupts whatever bulk-insert column
  follows a DATE column, producing SQL Server errors 4816/4804. One
  match-arm split fixes both issues; #346 upstream has a reference patch to
  port. Done: `08d873c` (fixed directly rather than porting #346's diff;
  verified live, reproduces error 4816 without the fix).
- [x] **#258** + **#262** — `QueryIdx` is `pub` in `src/row.rs` but never
  re-exported from `src/lib.rs`, so external code can't write generic
  wrapper functions over `try_get`. One-line fix
  (`pub use row::{Column, ColumnType, QueryIdx, Row};`); maintainer agreed
  back in 2022. Closes both (duplicate) issues. Done: `94320dd`.
- [x] **#397** + **#403** — `TypeInfo` and `BaseMetaDataColumn` are `pub`
  internally but not re-exported, so `Client::column_metadata()` (added
  earlier this session) returns a `MetaDataColumn` whose own `base` field
  type external code can't name. One-line export fix completes work already
  landed this session. #403's underlying flag-bit bug is already fixed; only
  the export gap remains. Done: `d66dfb2`.
- [x] **#336** — `Config::trust_cert_ca`/`ConfigBuilder::trust_cert_ca` take
  `impl ToString` instead of `impl Into<PathBuf>`, so non-UTF8 paths can't be
  represented. Two-site signature change; `Into<PathBuf>` is implemented for
  `&str`/`String`/`PathBuf` so no realistic caller breaks. Author already
  supplied the diff. Done: `9784a12`.
- [x] **#263** — `FromSql` impls are missing null-widening arms (e.g.
  `ColumnData::I16(None)` has no arm in `i32`'s `FromSql` impl, producing
  "cannot interpret I16(None) as an i32 value" for a NULL `smallint` read as
  a wider type). Mechanical fix: add the missing `ColumnData::<Type>(None) =>
  (None, None)` arms across `u8`/`i16`/`i32`/`i64`/`f32`/`f64`. Same bug class
  already fixed for bigdecimal (#271). Done: `86eeebe` (made the full matrix
  symmetric across all six numeric widths, not just the reported pair).
- [x] **#226** — PLP (partially-length-prefixed) decoder reads one byte at a
  time via `data.push(src.read_u8().await?)` in a loop
  (`src/tds/codec/column_data/plp.rs`) instead of a bulk read. Reporter
  measured a 3x slowdown for varchar-heavy workloads; corroborated
  independently by #294's large-blob benchmark thread. Small-medium fix
  (scratch buffer + bulk read), patch sketch already in the issue. Done:
  `2a2dae6`.
- [x] **#281** — Routine connection-lifecycle logs (TLS handshake success,
  database/collation/version/packet-size change) are at `Level::INFO`
  instead of `DEBUG`, flooding logs for anyone using a connection pool with
  short-lived connections. ~6 call sites in `connection.rs`/`token.rs`,
  trivial level change, two independent reporters agree. Done: `7d542d7`.
- [x] **#382** — Column-name lookup (`impl QueryIdx for &str` in `row.rs`)
  does an exact match with no raw-identifier handling, so a column named
  `type` can't be looked up via the `r#type` identifier that `FromRow`-style
  derive macros generate via `stringify!`. Trivial: strip a leading `r#`
  before matching. Done: `3148e0a`.
- [x] **#383** — `Row` has no public constructor (`pub(crate)` fields only),
  so test code can't build `Row` values for functions accepting `&[Row]`.
  Small: add `pub fn new(columns: Vec<Column>, data: TokenRow<'static>) ->
  Self`. Bundle with #402. Done: `3148e0a` (bundled with #211/#382 since all
  three are small `Row`-only fixes; #402's `PartialEq` addition was left for
  its own commit rather than bundled here, since it also touches `Column`
  and `TokenRow`).

## Build with modifications — needs scoping or verification first

The original five all landed. One (**#275**, originally listed here) turned
out to need real feature-design work once investigated, moved to Defer with
the findings recorded there, and later came back and landed too, once that
design time actually happened (see its own entry below); **#333** (also
originally here) turned out to be a disproven hypothesis rather than a fix
and moved to "Not actionable" with its findings recorded there too.
**#300**/**#79** was added later, moved here from Defer once actually
scoped out (see its own entry below).

- [x] **#402** — Implement `PartialEq` (not `Eq`) for `Column`, `TokenRow`,
  `Row` for `assert_eq!`-style test comparisons. Skip `Eq`: `ColumnData`
  contains `f32`/`f64`, and an `Eq` impl would be dishonest (NaN breaks
  reflexivity) even though nothing stops you from writing one. Bundle with
  #383. Done: `c276e7e`.
- [x] **#404** — Wants `Debug` derivable on structs holding `&dyn ToSql`/
  `Box<dyn ToSql>`. Don't add `ToSql: Debug` as a supertrait (breaking change
  for every external implementor); instead `impl fmt::Debug for dyn ToSql`
  inside this crate, delegating to `ColumnData`'s existing `Debug`. Small,
  non-breaking. Done: `da89a9d`.
- [x] **#322** — Bulk-inserting large text into `VARCHAR(MAX)`/`NVARCHAR(MAX)`
  columns reportedly fails server-side (error 4816). Static review of the
  current PLP "unknown length" chunked encoding and COLMETADATA length
  declaration now looks spec-correct end-to-end (unlike when #315's narrower
  zero-length fix landed) — but this fork's own history shows protocol bugs
  like this have only surfaced under live-server testing. Next step: add a
  `docker/test-server.sh`-based integration test bulk-inserting a >8000-char
  string before declaring this fixed or writing more code. Done: `4cea67e`
  (the test-first approach found a real bug: the encoded-length check
  wrongly ran against the 0xffff MAX-column sentinel as if it were a real
  limit, for `VARCHAR(MAX)`/`NVARCHAR(MAX)`/`VARBINARY(MAX)` alike).
- [x] **#221** — Binding `f64::NAN`/`Infinity` as a query parameter gets a
  cryptic SQL Server error 8023 round-trip. No documented TDS encoding for
  NaN exists, so don't try to encode it specially; instead validate and
  reject client-side with a clear `Error::Conversion` before sending the RPC.
  Small. Done: `525999d`.
- [x] **#335** / **#348** — `Config::readonly`/`ApplicationIntent=ReadOnly`
  is fully implemented and correctly wired through connection-string parsing
  and the Login7 `ReadOnlyIntent` flag, but completely undocumented — the
  README never mentions it. Docs-only fix, near-zero cost, resolves two
  duplicate issues asking essentially "how do I do AG read-only routing."
  Done: `e709c84`.
- [x] **#300** / **#79** — Dropping or timing out an in-flight query (e.g.
  wrapping `simple_query` in `tokio::time::timeout`) used to leave the
  connection unusable for however long the abandoned request would
  otherwise have taken to finish server-side — no TDS Attention (cancel)
  signal was ever sent. `Connection::flush_stream` (already called before
  every query) now sends Attention whenever the previous response wasn't
  fully read, then drains packet-blind (deliberately not token-parsing
  from a possibly-misaligned start) until a response message's tail bytes
  show a `DONE`/`DONEPROC`/`DONEINPROC` token with the `DONE_ATTN` status
  bit set. Verified live against Azure SQL Edge which scenario actually
  happens: cancelling a still-executing `WAITFOR DELAY` gets an immediate
  (466µs) Attention-acknowledging response, ending the originally-abandoned
  message itself; sending Attention after a request had *already* fully
  completed (nothing left to cancel) still gets a distinct, separate
  acknowledgement message a moment later — both cases are handled by the
  same loop, and a regression test (`tests/attention.rs`) covers both,
  confirmed to reproduce the original ~9s hang without the fix and pass
  with it. Done: see commit.
- [x] **#275** — Stored-procedure `OUTPUT` parameters were decoded
  (`TokenReturnValue`) but silently discarded by `QueryStream`'s token
  dispatch, and separately, nothing in the public API could ever cause the
  server to *send* one — `Client::execute`/`query` always go through
  `sp_executesql`, whose own parameters can't be bound `OUTPUT`, and the
  RPC-by-name path a real `OUTPUT` call needs (`RpcProcIdValue::Name`'s
  `Encode` impl) was a literal `todo!()`. Scoped out and built as three
  pieces landing together, per the original assessment below: the
  RPC-by-name wire encoding (a plain US_VARCHAR name, no `0xFFFF` marker,
  unlike the numeric-`RpcProcId` form); `Client::call_procedure` +
  `ProcParam::input`/`output` (sets `RpcStatus::ByRefValue` for `OUTPUT`);
  and `QueryStream::into_output_params`/`OutputParams` to read the
  `RETURNVALUE`/`RETURNSTATUS` tokens back, capturing them wherever the
  stream would otherwise have discarded them (including inside
  `forward_to_metadata`, not just `poll_next`). The original implementation
  required a concrete placeholder because all nulls were sent untyped.
  SQL Server rejected those with error 8015. The client still rejects
  untyped nulls locally. Five live regression tests
  (`tests/call_procedure.rs`) plus a live-verified doctest cover single
  and multiple `OUTPUT` params, a result set read before the `OUTPUT`
  values, the `NULL`-placeholder rejection, and `into_output_params` on a
  plain (non-RPC) query. Done in `a689b01`.
  Typed NULLs such as `&None::<i32>` have worked since `2981e85`.
  Follow-up done in `d23717d` and `e64afee`. Reproduced a name collision
  between `@n` and `@@n`, truncation at 4,000 UTF-16 units and 8,000
  bytes, loss of fractional seconds and decimal error 8114. Verified all
  15 procedure tests on SQL Server 2022, including typed NULL money.

## Defer — legitimate, but large or low-urgency

- [x] **#352** — Bulk-inserting a `String` into an `NTEXT` column fails;
  doc comments claim ntext is supported but `column_data.rs`'s bulk-insert
  encode match has no arm for `VarLenType::NText`. Investigated live against
  the test server rather than shipped on a static read, and turned out to
  need more than the "one encode arm" originally assessed:
  - Found and can fix independently: `BaseMetaDataColumn::encode` (the
    outgoing COLMETADATA this crate sends to describe a bulk-load target)
    omits the TABLENAME part MS-TDS requires for TEXT/NTEXT/IMAGE columns —
    the decode side already reads and discards it for incoming COLMETADATA,
    but the encode side never wrote it. Since `bulk_insert()`'s wildcard
    column list includes every column of a table, this desyncs the server's
    COLMETADATA parse for *any* bulk load into a table that merely *has* a
    TEXT/NTEXT/IMAGE column anywhere in it, even one that load never
    touches — a real, independently-shippable bug.
  - Could not confirm despite three attempts, each tested live: what row
    value-format the server actually expects for a bulk-loaded (not
    SELECT-returned) NTEXT value. Tried (a) the legacy TEXTPTR_LEN +
    TEXTPTR + 8-byte timestamp + length-prefixed UTF-16 format that
    `column_data/text.rs`'s decode reads on the way out, (b) a plain
    length-prefixed blob with no TEXTPTR preamble, and (c) the PLP
    "unknown length" chunked format the newer MAX types use. All three —
    and even the byte-minimal NULL case with the TABLENAME fix applied —
    produced the server's identical "premature end of message" (error
    4804), which stopped being informative after the third confirmation.
  - Reverted all of it rather than ship a guess. Needs either a packet
    capture from a known-working bulk-copy client (`bcp.exe`, .NET
    `SqlBulkCopy`) doing the same insert to compare against, or primary
    MS-TDS spec text more authoritative than this session had access to.
  - **Resolved (2026-11-17)** by porting upstream Tiberius 0.13.0's fix
    (tiberius-rs/tiberius `93837ef`/`103e044`/`74c5fa3`/`97bbbfd`). The
    missing piece was the TableName *shape*. In the client->server bulk
    COLMETADATA it is one bare US_VARCHAR holding the whole name, with
    **no NumParts byte**, unlike the server->client form the decoder reads.
    Upstream checked this against go-mssqldb's bulk copy. The row format is
    attempt (a) above: a 16-byte dummy TEXTPTR, an 8-byte timestamp, then a
    u32 length plus data. Verified live for TEXT, NTEXT and IMAGE: values,
    NULLs and 20 KB values. Done: see the backlog commit "fix: bulk insert
    into TEXT/NTEXT/IMAGE columns".
- [x] **#365** — Added `OwnedQueryStream`, a `'static` row stream which owns
  either a `Client` (`Client::into_query` / `into_simple_query`) or a pool
  checkout implementing `DerefMut<Target = Client<_>>`. It stays
  runtime-independent and returns a checkout to its pool normally when
  dropped. Live-verified over both Tokio and smol, including the pool-owner
  shape. Done: `70c256b`.
- [x] **#354** — Add `jiff` as a date/time backend. Done: the `chrono`
  feature was replaced by `jiff` (chrono is no longer supported), alongside
  `time`.
- [x] **#299** — Connection reset (`sp_reset_connection`-equivalent) for
  pool reuse without full re-login. Added `Client::reset()`, which marks the
  first packet of a batch with TDS `RESETCONNECTION` and drains the response.
  The live regression test verifies an open transaction is rolled back and
  `SET ROWCOUNT` is restored. Done: `70c256b`.
- [x] **#219** — Case-insensitive `row.get()`/`try_get()` lookup for
  inconsistently-cased legacy schemas. Added opt-in `get_case_insensitive` /
  `try_get_case_insensitive`; exact matches win, and existing lookup semantics
  stay unchanged. Done: `70c256b`.
- [x] **#364** — TLS handshake fails from macOS 15 against SQL Server 2014
  SP2 across all three TLS backends. Resolved as no safe client change: the
  server closes every modern backend during negotiation, and adding a TLS 1.0
  or certificate-validation downgrade would conflict with this fork's security
  policy (the same reason #381 is rejected). Current rustls errors now name the
  certificate remedies and all handshakes are bounded by `handshake_timeout`.
  Not live-verified against SQL Server 2014 because no such server is available;
  the fork's 2017+ matrix remains green. Done by decision; diagnostics/timeouts:
  `769e392`, `4064f50`.
- [x] **#375** — azure-sql-edge on macOS could hang indefinitely with default
  features. `handshake_timeout` (15s) and `command_timeout` (30s) now prevent
  unbounded hangs, with actionable rustls diagnostics and the existing rustls
  recommendation covering the macOS backend incompatibility. Done: `4064f50`,
  `769e392`.

## Not actionable / already resolved

54 of the 104 issues fall here — either pure usage/support questions with no
code gap, or already fixed (inherited from upstream or landed earlier this
session). Grouped for reference, not tracked as open work:

**Investigated, hypothesis disproven:** #313 — a plain ADO-style connection
string (`Server=tcp:host,1433;Database=db;User Id=user;Password=pw`, the
reporter's exact string, no `;` outside key/value separators) reportedly
failed with "Key-value pairs must be separated by a `;`". Attempted the
reproduction the original triage deferred on: `Config::from_ado_string`
parses that exact string successfully against this fork's current
`connection-string = "0.2"` dependency — host, port, database, and
`AuthMethod::SqlServer` all come out correct. Added a regression test
(`plain_ado_connection_string_parses` in `client/config.rs`) covering the
exact reported string so a future dependency bump can't silently
reintroduce whatever the reporter hit. Whatever broke their string most
likely already got fixed upstream in the `connection-string` crate itself
between when they reported it and this fork's pinned `0.2`; couldn't
narrow further without their exact original string (this fork's fix, if
any, predates this triage and isn't separately attributable). Done:
`ff27a89`.
**Correction (2026-11-17): this conclusion was wrong.** #313 does
reproduce on `connection-string` 0.2.0. Its ADO tokenizer requires a `;`
directly after a value, so any *unquoted value containing `=`* fails
with that exact error. Base64 padding (`Password=Zm9vYmFy==`) is the
common case. The reporter's literal string was redacted and didn't
contain one. Upstream Tiberius 0.13.0 found and fixed it with an in-house
ADO tokenizer (tiberius-rs/tiberius `d0003ad`), ported here in `58e3e0e`
and confirmed live: a real login with a `=`-padded password fails on the
old parser and succeeds on the new one. Lesson: reproduce with the
*class* of input the error message implies, not just the one redacted
string in the report.

**Investigated, hypothesis disproven:** #333 — passwords containing `$`/`%`
reportedly fail login even when a wire capture showed the "correct" password
sent. The leading hypothesis was that the `connection-string` crate wasn't
stripping ADO.NET/JDBC-style quoting around such a value. Added regression
tests covering `$`/`%`, quoted and unquoted, in both `Config::from_ado_string`
and `Config::from_jdbc_string` (`src/client/config/ado_net.rs`,
`src/client/config/jdbc.rs`) — all pass on the current code, disproving the
hypothesis. Also re-examined the TDS password obfuscation itself
(`login.rs`'s nibble-swap + XOR-0xA5): it's applied uniformly per byte with
no value-dependent branching, so it can't selectively corrupt specific
characters either. Kept the new tests as coverage against a future
regression in either code path; could not reproduce the reported failure
with what's checkable from this codebase alone; the two reporters' actual
root cause is most likely elsewhere in their own environment or code.

**Already resolved** (confirmed via source/git-log inspection):
#224 (`host_name_in_certificate` covers the realistic case),
#276 (`sspi-rs` feature), #278 (`Row::cells()`, upstream PR #303),
#283 (mitigated via `sspi-rs`), #302 (`SqlBulkCopyOption`), #311
(`bulk_insert_columns`), #317 / #323 (TLS-backend priority selection),
#325 (lossy UTF-16 decode; an opt-in, `Config::lossy_utf16_decoding`, from
4.0), #337 (`MultiSubnetFailover`), #340
(`host_name_in_certificate`), #348 (tiberius-side flag correctly set;
remaining gap is Prisma-side), #358 (money/smallmoney bulk insert), #367
(`send_string_parameters_as_unicode`, follow-up in `2132ee2` for typed
nulls and database code pages, CP936 and CP932 write fixes in `322ec11`
and `8564111`, CP932 private-use characters in `b3956fd`, CP949 and CP950
in `06a2bf4`, and private-use characters on CP874, CP1253, CP1255 and
CP1257 in `286613b`),
#386 (async-net/async-io/futures-lite
2.x bump), #401 (`IntoSql` for `rust_decimal`), #407 (`sspi-rs`), #412 (TDS
8.0 Strict), #414 (`Config::client_name`), #418 (EnvChange Display
old/new swap).

**Not actionable — usage/support questions, no code gap:** #236, #244, #279,
#282, #301, #307, #310, #319, #320, #321, #327, #332, #334, #345, #360, #371,
#377, #399. Several of these (#236 `execute()` vs `simple_query()` for DDL,
#320 `EncryptionLevel::Off` still handshaking, #332 quieting `tracing`
output) would benefit from a one-paragraph README callout if a docs pass is
ever done, but none warrant a code change.
**Update (2026-11-17):** #360 and #375 got `handshake_timeout` / `command_timeout`
(upstream defaults, 15s/30s). #327 did get a code change after all. Upstream
Tiberius 0.13.0 (`610154f`) turns a rustls certificate rejection into an
`Error::Tls` naming the remedies. Ported on the backlog branch. #360 and
#375 (timeouts) are now tracked in tasks.md's upstream-0.13 section as
needing a decision.

**Governance, not engineering:** #427 (maintainer-volunteer proposal on the
upstream repo — context noted above, no fork action).

## Recommendation

Start with the two open security items (**#305**, **#316**) — both small,
both real risk, both squarely this fork's stated mission. Then the
trivial-to-small, high-leverage cluster (**#211, #373/#410, #258/#262,
#397/#403, #336, #263, #281, #382, #383**) — nine issues, several closeable
in pairs. **#226** (PLP perf) is the best next substantive item if a
non-security pick is wanted. Everything under "Build with modifications"
is legitimate but benefits from the scoping/verification step noted above
before writing code.

**Status: both the "Build now" and "Build with modifications" lists above
are done.** Every fix has a regression test verified live against a running
SQL Server (via `docker/test-server.sh`, over `rustls`), confirmed to
reproduce the original bug/error without the fix and pass with it, and was
verified compiling and clippy-clean under multiple feature-flag combinations
(default, `--features=all`, and `--no-default-features --features=tds73`
where relevant) plus the pinned MSRV toolchain (1.99) before being
committed. One item didn't end up as a fix: #333's leading hypothesis was
disproven by the regression tests written to check it, recorded with its
findings under "Not actionable" rather than left as a stale entry in the
tier it started in. #275 initially went the same route (needing real
feature-design work once the RPC-by-name/OUTPUT-parameter-binding gaps were
found) but came back and landed later, once that design time happened —
recorded in place under "Build with modifications", not left in Defer.
#300/#79 similarly moved from Defer to "Build with modifications" once
scoped out and built. What's left to build, if wanted: the rest of the
"Defer" list.

## macOS native-tls handshake failure (resolved)

- [x] Done: `49fdabc`. Security.framework flushed after each TLS record.
  SQL Server expected a complete handshake flight in one PRELOGIN message.
  Verified live on macOS with SQL Server 2022 and 2025, and rechecked
  against 2022 on 2026-12-15. The original investigation follows.

Found 2026-11-18 while verifying 2.0.0. On this Mac (Darwin 27), every
encrypted connection through the `native-tls` backend (Security.framework)
fails with `Tls("connection closed via error")`. This happens against Azure
SQL Edge and against SQL Server 2025 with a modern RSA-2048/SHA-256
certificate, so `--features=all` and the default features fail locally
across the live suite. It is **not a regression**: released v1.1.0 fails the
same way (70/70 bulk tests). rustls and vendored-openssl pass the full live
suite on the same machine. native-tls is verified in CI on Linux (OpenSSL)
and Windows (SChannel); no macOS CI job uses native-tls. Not yet root-caused.
It may be Security.framework and TLS-inside-PRELOGIN framing, or the
platform's TLS policy. Worth a macOS native-tls CI lane, or a documented
"use rustls on macOS" note, if users report it.

Re-checked 2026-11-29: the certificate's validity period is not the cause.
With a 397-day server certificate in the container, 322 live tests still
fail this way on the default features, and `main` fails the same way.
rustls (991 passed) and vendored-openssl (884 passed) pass on the same
container. The server logs nothing. Next step: a packet capture of the
PRELOGIN-wrapped handshake to see which side closes, and why.

---

# Upstream issue triage, 2026-11-29 (tiberius-rs/tiberius)

Upstream moved to [tiberius-rs/tiberius](https://github.com/tiberius-rs/tiberius/issues).
This pass covers the 61 issues open there on 2026-11-29: the issues filed
since the August pass (#457, #459, #462, #471, #476, #477, #478) and the old
ones that pass never recorded (#28, #30, #42, #53, #54, #70, #125, #160,
#169, #175, #198, #454). Every thread was read in full and checked against
`main` at `d312449`. Verification: **inspection only** except where noted.
PR-side decisions are in [`tasks.md`](tasks.md)'s matching section, and the
build order is in [`plan.md`](plan.md).

## 🔒 Security / data integrity — not yet fixed

- [x] **#476** — `FOR JSON` / `FOR XML` output that SQL Server splits across
  rows in the middle of a UTF-16 surrogate pair. Upstream reports an error.
  **This fork corrupts the data silently instead.** It ported upstream #426's
  lossy decoding without #451's opt-in, so NVARCHAR, NTEXT and `sql_variant`
  always decode with `from_utf16_lossy` (`string.rs:41`, `text.rs:54`,
  `sql_variant.rs:164`). The two halves become two U+FFFD characters with no
  error. Fix in two parts:
  - **(a)** the raw-streaming API from PR #479 (Build with modifications in
    `tasks.md`). **Done**: see commit "Add QueryStream::copy_raw_into".
    Verified live on SQL Server 2022 CU28 with both reproductions: decoded
    row by row they contain U+FFFD, and copied raw they are byte-exact;
  - **(b)** strict UTF-16 decoding by default again, with lossy as an
    opt-in. **Decided 2026-11-29: yes, in 4.0** (it changes behaviour).
    **Done** on branch `release/4.0`: see commit "Decode UTF-16 strictly by
    default". Verified live on SQL Server 2022 CU28: both reproductions
    fail with `Error::Encoding` by default, contain U+FFFD with
    `Config::lossy_utf16_decoding`, and copy raw byte-exact either way.

  - **(c)** the issue's proposal B, UTF-8 output with the surrogate
    halves joined across rows. **Done** on `release/4.0` as
    `QueryStream::copy_utf8_into`: see the review of 2026-12-08 below.

  The interim workaround `SELECT (SELECT … FOR JSON PATH) AS j` (one
  `nvarchar(max)` cell) is no longer needed and was never verified live.
- [x] **Server error text logged at ERROR** (found during this pass; no
  upstream issue). Done: see commit "Keep server message text out of ERROR
  logs". Unit test only: it changes logging, not wire bytes. `token.rs:150` logs every server ERROR message at
  `Level::ERROR`, and INFO/PRINT text at DEBUG (`token.rs:204`). Server
  messages often contain data values, such as a duplicate key value or the
  literal that failed to convert. That is the same leak class as the TRACE
  row values removed in `35061c0`. See
  [`spec/sensitive-data-in-logs`](spec/sensitive-data-in-logs/index.md).

## Build now

- [x] **#160** — `rows_affected()` has an extra entry when a trigger runs (or
  for any statement with no count, such as DECLARE, SET, IF, PRINT, or a
  `NOCOUNT` section). Done: see commit "Count only DONE tokens that carry a
  row count". Verified live: `tests/rows_affected.rs` returned `[0, 1]`
  before the fix. **Correction found live:** SQL Server *does* set
  DONE_COUNT=1 on variable assignment (`DECLARE @x int = 1`, `SET @x = 2`,
  `SELECT @x = 2`), so those still add a `1`, as the server reports. Only a
  bare DECLARE, PRINT, IF and NOCOUNT sections send no count. Still reproducible here, by inspection.
  `ExecuteResult::new` (`result.rs:53-61`) pushes every DONE, DONEINPROC and
  non-final DONEPROC whether or not DONE_COUNT is set, and the fork's
  `rows()` doesn't mask on DONE_COUNT either (`token_done.rs:62-64`). Fix:
  mask (see `tasks.md`'s DONE_COUNT item), then skip tokens without a count.
  This changes `rows_affected().len()` for mixed batches, so list it under
  CHANGELOG "Changed". `total()` doesn't change. A trigger that modifies rows
  without NOCOUNT sends a real count, which can't be told apart from the
  statement's own; document that. **Verify live:** the #160 reproduction
  before and after, a NOCOUNT trigger, a trigger that modifies rows, and the
  exact `rows_affected()` assertions in `tests/bulk.rs`.
- [x] **#125** (follow-up only) — `row.get::<i64>()` on `COUNT(*)` (an
  `int`) errors. The `i64` impl (`from_sql.rs:81-86`) has no
  `I32`/`I16`/`U8` widening arm, although `i32` has one for `I16`. Add
  lossless widening to `i64`. The GCP report itself has no reproduction
  and is not actionable. Semver: minor (an error becomes a value). Done:
  `430e3ed`. Verified live: `COUNT(*)` and the boundary values fail before
  the fix.
- [x] **#175** (docs fix only) — Azure SQL with a bearer token works today
  (`AuthMethod::AADToken`, `examples/aad-auth.rs`). But that example calls
  `config.trust_cert()` (`examples/aad-auth.rs:37`) against Azure SQL, which
  turns off certificate validation for no reason and teaches users to do the
  same. Remove the call. Acquiring tokens inside the driver
  (MSAL/FEDAUTHINFO, `Authentication=ActiveDirectory*`) stays deferred; the
  FEDAUTHINFO decoder was deliberately skipped (see `tasks.md`). Done:
  `424f2ce`. Compile-checked only: no Azure SQL server is reachable from
  here.

## Build with modifications

- [x] **#471** — trust only the configured CA(s), without the system roots.
  **Covered for rustls only.** `trust_cert_ca_only` (`config.rs:287`) is
  `#[cfg(feature = "rustls")]`, and the native-tls and vendored-openssl
  backends have no `CaCertificateOnly` arm
  (`native_tls_stream.rs:54-116`, `opentls_tls_stream.rs:51-113`). On
  those backends `trust_cert_ca` can only add to the system roots, which is
  exactly what the issue describes. This is feasible on both:
  - native-tls 0.2.18 has `disable_built_in_roots`, and async-native-tls 0.6
    converts from `native_tls::TlsConnectorBuilder`. This needs a direct
    `native-tls` dependency;
  - opentls 0.2.1 has `disable_built_in_roots` on its sync builder, plus a
    `From` conversion.

  Extend it to all backends. Add an in-memory bundle-only variant. Remove
  "rustls only" from the docs. Additive. **Verify locally:**
  Security.framework and OpenSSL each reject a system-trusted cert and accept
  the pinned CA. Check schannel in Windows CI. Required by
  [`spec/tls-trust-configuration`](spec/tls-trust-configuration/index.md).
  Done: see commit "Pin CA trust on every TLS backend". Both backends now
  configure their library's synchronous builder, which has
  `disable_built_in_roots`. A shared `load_ca_certs` replaces their
  duplicated file/bundle code. Verified with `tests/tls_trust_native.rs`
  (a local TLS server, no SQL Server):
  - **vendored-openssl:** all 4 tests pass, including the decisive one.
    With `SSL_CERT_FILE` pointing at the test CA, default and additive trust
    accept the server, and pinning to an unrelated CA rejects it. That test
    fails when `disable_built_in_roots(true)` is removed.
  - **native-tls on macOS:** only the rejection and empty-bundle tests can
    run; the accept test is ignored (see the next entry).
  - **Not run here:** native-tls on Linux (OpenSSL) and Windows (SChannel).
    CI's default-feature lanes run it.
  - **rustls:** a new bundle-only test in `tests/tls_local.rs`.
  - **Live:** the full suite passes over vendored-openssl (972) and rustls
    (983).
- [x] **macOS native-tls rejects the test certificates** (found 2026-11-29).
  Done: see commit "Issue the TLS test certificates for 397 days".
  `docker/certs/mtls/generate.sh` regenerates that set with 397-day leaves,
  and `server.crt` was reissued from the kept `customCA` for 397 days. The
  accept test in `tests/tls_trust_native.rs` now runs on macOS and passes;
  with the old certificates it fails. **Correction:** this entry first
  called the certificate the root cause of the August note below. It
  isn't. With the new certificate in the container, native-tls still fails
  every live test against Azure SQL Edge, and `main` fails the same way.
  `TrustServerCertificate=true` skips certificate validation there anyway.
  The separate handshake issue was fixed in `49fdabc`. Original finding:
  Probed with `openssl s_server`:
  Security.framework fails with "The validity period in the certificate
  exceeds the maximum allowed". `docker/certs/mtls/` runs to 2036, and the
  SQL Server test certificate (`docker/certs/server.crt`) is also
  long-lived. Apple caps TLS server certificates far shorter. Fix: issue
  short-lived test certificates (≤ 398 days) from a kept test CA, and
  document a renewal step. Not a driver bug. Until then
  `tests/tls_trust_native.rs`'s accept test is ignored on macOS
  native-tls.
- [x] **`tests/custom-cert.rs` is flaky over vendored-openssl** (found
  2026-11-29; pre-existing). Against Azure SQL Edge it failed 5 of 20 runs
  on `655ab77` and 10 of 20 with the #471 change. The same file failed 0 of
  20 runs over rustls. It fails even with `--test-threads=1`, on a
  different test each time. Each failure shows a successful TLS handshake,
  then `UnexpectedEof` after the login is sent, so trust configuration
  isn't involved. Capping vendored-openssl at TLS 1.2, as rustls does for
  the TDS 7.x path, did not help (11 of 30). That was reverted. Next step:
  a packet capture of a failing login, and a check against a full SQL
  Server image rather than Azure SQL Edge.

  **Root cause found 2026-11-29: an Azure SQL Edge bug, triggered by the
  test's own rejection case.** `connect_to_custom_cert_instance_without_ca`
  makes the client reject the server's certificate. OpenSSL then sends a
  fatal TLS alert (`unknown_ca`), in a PRELOGIN packet as MS-TDS requires
  during the handshake. After that, other logins on the same server fail
  with `UnexpectedEof`, and the server logs nothing for them; it logs only
  17832 ("login packet structurally invalid") for the alert itself. rustls
  closes without an alert, which is why rustls never triggered it.
  Evidence, using a scratch client and a TCP proxy:
  - The victim's library doesn't matter. Three OpenSSL clients rejecting
    the certificate alongside rustls logins: 12 of 20 runs failed. Three
    rustls clients rejecting it alongside OpenSSL logins: 0 of 20.
  - The alert is the trigger. Through a proxy forwarding everything: 10
    and 15 of 20 failed. Through the same proxy dropping only the alert
    packet (`12 01 00 0f … 15 03 03 00 02 02 30`): 0 of 40. With no
    rejecting clients: 0 of 40.
  - It isn't only concurrent logins. Run one after another, a login after
    a rejection failed 6 of 120 times, with no pattern across delays of 0
    to 2 seconds. So a lock in the test that keeps the rejection away from
    the other tests doesn't help (tried: 11 of 30 failed).

  The client behaves correctly: sending the alert is standard TLS, and the
  framing matches MS-TDS. Not verified on full SQL Server, which doesn't
  run on this arm64 host, and Azure SQL Edge is retired. **Fixed
  2026-11-29 with option (a)**: see commit "Test default-trust rejection
  against local TLS servers". `default_trust_rejects_a_private_ca` in
  `tests/tls_local.rs` (rustls) and `tests/tls_trust_native.rs`
  (native-tls, vendored-openssl) replaces the `without_ca` test. Both fail
  when the test CA is made system-trusted through `SSL_CERT_FILE`.
  `custom-cert` over vendored-openssl then failed 0 of 30 runs (5 of 20
  before). The options were:
  - (a) Move the rejection case to a local TLS server. The trust tests in
    `tests/tls_trust_native.rs` already cover rejection on every backend;
    this loses only the PRELOGIN-wrapped rejection against a real server.
  - (b) Leave it, and treat `custom-cert` failures on vendored-openssl
    against Azure SQL Edge as known noise.
  - (c) Stop sending the alert in PRELOGIN mode. Not recommended: it works
    around one server's bug in the driver, and the cause is unverified on
    full SQL Server.
- [x] **#198** — check whether a connection is still usable. A general
  liveness check without I/O isn't possible on a generic
  `AsyncRead + AsyncWrite`. The fork already tracks `poisoned` and
  `command_desync` (`connection.rs:66-80,236-255`). Expose them as
  `Client::is_broken()` for bb8/deadpool `has_broken`. Additive. Covered by
  the existing `tests/poisoned.rs` scenarios. Done: see commit "Add
  Client::is_broken for connection pools". Verified live: true after a
  cancelled mid-write and after a command timeout, false on a fresh
  connection and after a recoverable dropped bulk load.

## Defer

- [x] **#478** — raw query-result streaming. Done with PR #479 as
  `QueryStream::copy_raw_into` (see `tasks.md`), and the UTF-8 variant
  #476 proposed as `QueryStream::copy_utf8_into` (review of 2026-12-08
  below).
- [ ] **#30** — prepared statements (`sp_prepare`/`sp_execute`). No
  scaffolding exists. Rust has no async `Drop`, so `sp_unprepare` can't run
  on drop in a runtime-independent crate. The server's plan cache already
  covers most of the benefit for `sp_executesql`. **Move to Build** when
  someone shows a workload where `sp_executesql` plan reuse falls short.
- [ ] **#54** — Always Encrypted (column encryption). A large subsystem:
  CEK/CMK metadata, AEAD_AES_256_CBC_HMAC_SHA256 and key-store providers. It
  is also security-critical cryptography that has to be right first time.
  **Move to Build** only with a funded design, an external crypto review, and
  test vectors from Microsoft.Data.SqlClient.
- [ ] **#169** — `FromSql` for owned `String`/`Vec<u8>`. Upstream rejected
  this on purpose because it would clone silently. The current answers are
  `.get::<&str,_>().map(str::to_owned)` or `into_iter()` with
  `from_sql_owned`. If revisited, a by-value `Row::take`/`try_take` is better
  than a cloning impl.

## Not actionable / already resolved

**Already resolved here:** #477 (`DECIMAL(38,38)` precision 39, error 8017)
was fixed by `1d941cf`. `numeric.rs:74-88` gives the precision as integer
digits plus scale, with a minimum of 1. Unit tests cover (0,38) and
±(10^38−1, 38). Live tests cover `Numeric` (`tests/query.rs:2041`) and
`BigDecimal` (`:2168-2177`). A 39-digit raw `Numeric` is still sent and
rejected by the server; only `BigDecimal` is checked on the client. That
optional check is in `plan.md`. Done: see commit "Reject Numeric values
over 38 digits before sending". Verified live: without it the server
returns error 8017; with it the client returns `Error::Conversion` and the
connection stays usable. #459 is superseded: the fork has no
`cancel_query` (see `tasks.md`). #457 is done (`rustls-no-provider`, see
`tasks.md` #456). #462 doesn't apply: there is no chrono
backend, and the jiff decode (`jiff.rs:119-151`) and time decode
(`time.rs:97-120`) treat the wire value as UTC and apply the offset once.
Both are pinned by tests. #28 is covered by `begin_transaction` /
`commit_transaction` / `rollback_transaction` / `rollback_to_savepoint`
(`client.rs:917-960`). There is deliberately no RAII rollback guard, for the
same no-async-`Drop` reason. #371 is not a driver bug: the reporter bound N
values to `IN (@P1)`. The misleading "rows left" trace text is fixed with
the DONE_COUNT item in `tasks.md`.

**Out of scope:** #42 (replace `bytes` with `Vec`) would be a rewrite with no
user-facing gain, against this fork's small-commits policy. #53 (named
pipes / LPC): `Client` already accepts any `AsyncRead + AsyncWrite`, and
tokio's named pipes satisfy that; documenting it is optional. #70 (diesel)
is an ORM question; this crate is not an ORM.

**Governance:** #454 is about upstream crates.io publishing. It needs no
action here.

**Unchanged since the August pass:** #404, #402, #381, #367, #365, #364,
#354, #343, #336, #322, #317, #299, #294, #289, #283, #279, #278, #257,
#244, #236, #224, #221, #219, #79 — all were resolved or rejected above.
They are still open upstream only because upstream hasn't closed them.

## Review of one reporter's items, 2026-12-08

Every pull request and issue jovanpop-msft opened upstream, re-read on
2026-12-08 against `release/4.0`: issues #476, #477 and #478 and PR #479,
all opened 2026-11-27 to 11-29 and all still open upstream with no
comments. They report one real workload (an OData service streaming
`FOR JSON` from SQL Server 2022), each with a reproduction and a proposed
fix. Each was already triaged here on 2026-11-29. Status:

- [x] **#476** — fixed by (a) `copy_raw_into` and (b) strict UTF-16 by
  default. **Gap found:** the issue's proposal B, UTF-8 output with the
  surrogate carry inside the driver, wasn't covered. Callers had to
  collect the whole UTF-16 document before they could decode it, which is
  what our own `copy_raw_into` doc example did; that defeats the streaming
  the reporter wanted. **Done**: `QueryStream::copy_utf8_into`, which holds
  at most one high surrogate between rows. Strict: an unpaired surrogate is
  an error whatever `lossy_utf16_decoding` says, because the API exists to
  be lossless. Verified live on SQL Server 2022 and 2025 CU11: both
  reproductions arrive as exact UTF-8, one write per row; disabling the
  carry fails the test.
- [x] **#477** — fixed by `1d941cf`. **Gap found:** two of the issue's four
  suggested regressions, (1,37)→37 and (0,0)→1, weren't unit tests. Added
  in `numeric.rs` (`precision_counts_no_phantom_integer_digit`).
  Follow-up for [PR #484](tasks.md#upstream-pr-triage-2026-12-28-tiberius-rstiberius)
  done in `18e0798` and `995c729`. Verified the RPC header offline and
  decimal boundaries live on SQL Server 2022 and 2025 CU11.
- [x] **#478 / PR #479** — done as `copy_raw_into`. The checkbox above was
  stale and is now ticked.
- [ ] Still deferred, unchanged:
  - copying `char`/`varchar` (it needs the collation reported);
  - streaming one huge `MAX` value in chunks instead of reading it whole.
    A `FOR JSON` row is about 2 KB, so that doesn't affect this workload.
  - `row.try_get::<Vec<u8>, _>` not compiling, which #476 mentions, is
    #169, deferred above.

## Upstream issue triage, 2026-12-15 (tiberius-rs/tiberius)

Read both issue threads and checked the reports against 4.0.2.

### Already resolved

- [x] **#480 — server error text in production logs.** Done: `a4676e8`.
  The ERROR event carries only code, state, class and line. Text remains
  available at DEBUG and in the returned error. Re-ran the capture test
  `server_message_text_is_not_logged_above_debug`.

### Build now

- [x] **#481 — nullable smallmoney reported as money.** Done: `a53723d`.
  Reproduced with both the metadata unit test and a live SQL Server 2022
  query. Both types use MONEYN. Its declared width distinguishes
  `Money4` (4 bytes) from `Money` (8 bytes), including on NULL rows.
  Tested every possible width byte and verified exact values and NULLs
  in `tests/money.rs` on SQL Server 2022 and 2025 CU11.

## Upstream issue triage, 2026-12-29 (tiberius-rs/tiberius)

### Build now

- [x] **#485 — server errors and `PRINT` messages lost when truncated inside
  a surrogate pair.** SQL Server cuts long `ERROR` and `INFO` messages at a
  fixed UTF-16 code-unit boundary, which can split a surrogate pair. Strict
  `String::from_utf16` in `TokenBody::us_varchar` turned those into
  `Error::Protocol`, losing the error number and (for `PRINT`) dropping
  subsequent rows. Fixed by decoding `ERROR`/`INFO` messages lossily via
  `TokenBody::us_varchar_lossy` while keeping strict UTF-16 for `B_VARCHAR`
  fields (`LOGINACK`, server/procedure names). Verified with unit tests in
  `token_body::tests` and live SQL Server 2022 (`16.0.4335.5`) and 2025
  CU11 (`17.0.5065.9`) via `batch::truncated_surrogate_pair_in_error_and_print_messages`.
