# Tasks: upstream tiberius PR triage

Assessment of all open pull requests on [prisma/tiberius](https://github.com/prisma/tiberius/pulls)
as of 2026-08-29, done for the purpose of deciding what this fork should build.
Every PR's full diff was read (not just its description) with an emphasis on
security risk, viability, importance, and complexity. Recommendations below
double as a build queue — check items off as they land.

Already merged into this fork before this triage (for reference, not tracked
here as open work): #429, #426, #423, #419, #390, #298 (reimplemented — the
original would have broken the default build), plus direct fixes for issues
#425, #424, #418, #358, and the Config gaps mirroring bridge PR
[mssql-tiberius-bridge#50](https://github.com/saurabh500/mssql-tiberius-bridge/pull/50).

## 🚩 Reject — security or supply-chain concerns

- [ ] **#132** — named pipes example. Repoints the crate's *production*
  `tokio`/`tokio-util` dependencies at an unpinned git branch on a random
  contributor's fork. Also functionally obsolete (named pipes are in stable
  tokio now).
- [ ] **#405** — "Remove extras". Silently flips the default TLS backend
  native-tls→rustls and deletes native-tls/vendored-openssl as options
  entirely, no version bump, bundled into a 51-file/1400-line diff mixing
  four unrelated concerns. Breaks existing native-tls/vendored-openssl users
  on upgrade with no fallback.
- [ ] **#328** — named RPC + TVP support. Adds an *ungated* proc-macro
  dependency (`tvp-macro`) to plain `[dependencies]` (same mistake as #298).
  Builds a raw multi-statement batch by string-interpolating a caller-supplied
  type name (`DECLARE @P AS {db_type}`) with no quoting — SQL-injection-shaped.
  Self-admittedly incomplete TVP type coverage; conflicts with upstream.
  The named-RPC-by-name fix alone (today `RpcProcIdValue::Name` just panics)
  is worth extracting separately, without the TVP/tvp-macro portion.
- [ ] **#357** — draft, superseded by #378, adds an unnecessary ungated
  `futures` dependency for something `futures-util` (already a dep) does.

## Build now — small, safe, real value

- [x] **#411** — Zeroize SQL auth password buffers. Direct credential-handling
  hardening, clean, tested, tiny new dependency (`zeroize`). Done: `0827801`.
- [x] **#351** — Fix SSPI header type (0x10→0x11) for the NTLM continuation
  packet. One-line, spec-cited fix to a real auth wire-format bug. Applied to
  all three of this fork's SSPI-continuation call sites (winauth Integrated,
  winauth Windows, unix GSSAPI Integrated), not just the one upstream's diff
  touched. Done: see commit.
- [x] **#430** — Renew expired test cert + add podman/docker test-server
  script. Unblocks running the integration suite at all; zero source risk.
  (Supersedes the overlapping cert-fix in #405, and #241/#389, both already
  superseded by CI work already done in this fork.) The cert-renewal half was
  already moot -- this fork's cert (regenerated in `ea6bb6a`) is valid until
  2031 -- so only `docker/test-server.sh` was added, ported to this fork's
  `mssql`/`MSSQL_TEST_*` naming. Running it against a live server (Azure SQL
  Edge via rustls) validated 276 integration/bulk tests and, in the process,
  found and fixed two real bugs the unit tests alone had missed: see
  `9314a44` (money/smallmoney bulk_insert Display) and `f70bf1a` (RPC
  TYPE_INFO header for the ANSI-string-encoding feature).
- [x] **#385** — Fix `QueryStream::into_results` miscounting empty result
  sets in a multi-statement batch. Verified by hand-tracing the logic; real
  correctness bug. Added a regression test (confirmed it fails on the old
  code, passes on the fix, live). Done: `d346db2`.
- [x] **#314** — `ColumnData` `FromSql`/`ToSql`/`IntoSql` impls. Verified
  compiling and clippy-clean in an isolated worktree. Done: `622372d`.
- [x] **#359** — Bulk insert for a specified column list. Well-tested,
  additive, addresses upstream issue #311. Verified live (8 new + 80
  existing bulk tests). Done: `3c0e3e1`.
- [x] **#331** — `Row` → `TokenRow` conversion. Implemented as `From<Row> for
  TokenRow` (the PR's `Into<TokenRow> for Row` fails this fork's own `-D
  warnings` clippy gate: `from_over_into`). Verified live. Done: `b98bfc2`.

## Build with modifications — needs rework first

- [x] **Column-name bracket-escaping** (consolidates #296, #387, #388, and
  #398's bracketing piece). All four fix the same real bug (keyword/space
  column names break `bulk_insert`'s `INSERT BULK`/`SELECT TOP 0` text), with
  varying completeness: only **#387** escapes an embedded `]` correctly
  (SQL Server needs `]`→`]]`), only **#388** ships tests. Took #387's fix +
  #388's tests as one combined change. Verified live (confirmed the test
  fails without the fix, passes with it). Done: `2f33e33`.
- [x] **#413** — TDS 8.0 Strict encryption + `hostname_in_certificate`.
  Resolved the flagged open question: confirmed against Microsoft's
  current TDS 8.0 docs that Strict's PRELOGIN exchange happens *inside*
  an already-established TLS session, so the server ignores the
  ENCRYPTION byte value entirely — reusing `Required`'s wire value (as
  the PR did) is correct, not a placeholder. `hostname_in_certificate`/
  `client_name` Config fields already existed from earlier
  bridge-PR-mirroring work this session; only their connection-string
  parsing was missing, now added. TLS-before-PRELOGIN flow, ALPN
  (rustls), `encrypt=strict` parsing, unit tests. Live-verified the
  client-side failure path against a non-TDS-8.0 server (311 tests);
  positively testing a successful Strict connection needs SQL Server
  2022+/Azure SQL, and the only such image runnable here crashes under
  this arm64 host's QEMU emulation (confirmed by trying it). Done:
  `124b558`.
- [x] **#308** — Fix duplicate-`TlsStream`-symbol compile error when
  selecting a non-default TLS backend. Real, reproducible bug confirmed
  against this fork's current `tls_stream.rs`. Reapplied just the
  `tls_stream.rs`/`Cargo.toml` hunks (its chrono hunks were already applied
  here). Verified live (292 tests over rustls). Done: `64845fd`.
- [x] **#398** — `column_metadata()` + `bulk_insert_columns`. Fixed all
  7 wrong `ColumnFlag` bit positions per MS-TDS 2.2.7.4 (not just the 4
  originally flagged), fixed `bulk_insert_columns`'s filter accordingly
  (`usUpdateable` is a 2-bit value, not two flags), and added the public
  `column_metadata()` method. 12 new unit tests (verified 7 fail against
  the pre-fix bit numbering) + a live regression test for identity/computed
  column exclusion. Verified live (294 tests over rustls). Done: `e7eb6e4`,
  `7e7c40e`.
- [x] **#378** — MultiSubnetFailover. Added `Config::multi_subnet_failover`
  (+ connection-string parsing) and the concurrent-address-race refactor
  of `connect_named` for all three sql-browser backends. Config plumbing
  covered by 7 new unit tests; the connect_named race behavior itself
  can't be live-tested here (needs a real Always On listener or at least
  a Windows SQL Browser service) — verified by inspection that the
  default (non-failover) path is a mechanical, unchanged extraction of
  the pre-existing sequential loop. Done: `499f8fb`.
- [x] **#312** — SqlBulkCopyOptions / bulk insert improvements. Added
  `bulk_insert_with_options` using `enumflags2` (not a second bitflags
  dependency), fixed `KeepIdentity` to actually work (upstream defined it
  but never used it — the TDS protocol has no such WITH keyword, so it
  now controls the existing identity-column filter instead), fixed all
  4 clippy issues, and didn't carry over the PR's unrelated deletion of a
  column_data.rs test assertion (reimplemented from scratch, so there was
  nothing to restore). Live testing caught and fixed a real bug of my own
  (an empty, invalid `WITH ()` clause when only KeepIdentity was set).
  Verified live (300 tests over rustls). Done: `e03c090`.
- [x] **#400** — `packet_size` config for LOGIN7. Added
  `Config::packet_size` with the client-side range validation
  (512–32767) that was missing upstream — this matters beyond
  documentation, since the wire-framing code does an unchecked
  `packet_size - HEADER_BYTES` subtraction. 7 unit tests + a live
  connect test. Done: `6fd94b7`.
- [x] **#376** — `Decimal::into_sql`. Cherry-picked just the decimal hunk
  (dropped the unrelated log-level/already-superseded CI changes).
  Regression test confirmed it fails to compile without the fix. Verified
  live (305 tests over rustls). Done: `37248c6`.
- [x] **#366** — `ConfigBuilder`. Reimplemented as a pure addition — every
  existing `Config::new()` setter untouched, `ConfigBuilder` just forwards
  to them with `&mut Self` chaining, covering every setter including the
  ones added this session (client_name, host_name_in_certificate,
  send_string_parameters_as_unicode, multi_subnet_failover, packet_size).
  Verified live (305 tests over rustls, unaffected). Done: `7e8f9c6`.
- [x] **#408** — SSPI NTLM without Kerberos (Unix). Added `sspi-rs`
  feature. Fixed all 3 flagged issues: added unit tests for the
  (previously fully untested, for any backend) connection-string dispatch
  and for `WindowsAuth` zeroizing; deduplicated the dispatch to check its
  guard condition once instead of once per backend; changed
  `WindowsAuth.password` to `Zeroizing<String>`. Also fixed a
  `PacketHeader::sspi` vs `login` bug matching #351. Verified compiling
  clean across every feature combo including a real Windows cross-compile
  check (`--target x86_64-pc-windows-msvc`), and live for the unaffected
  SQL-auth path (305 tests). **Not verified**: the actual NTLM wire
  handshake — no NTLM-capable SQL Server is reachable from this
  environment (same gap the original PR had). Done: `6a815c7`.
- [x] **#290** — CA certificate bundle support. Reimplemented from scratch
  against current `rustls_tls_stream.rs` (0.23/aws_lc_rs/pki_types), plus
  native-tls and vendored-openssl via a new shared PEM-splitting helper
  (matching the CERTIFICATE label specifically, unlike the PR's any-BEGIN
  approach). 7 unit tests + 2 live tests (including a real multi-cert
  bundle) — verified live over both rustls and vendored-openssl (310
  tests each). Done: `01ccaa2`.
- [x] **#330** — webpki-roots support (avoid relying on native/OS cert
  store). Reimplemented from scratch against current rustls internals
  (0.23/pki_types) — the PR targeted an even older, already-removed API
  than #290 did. New `rustls-webpki-roots` feature + `Config::
  trust_webpki_roots()`. 4 unit tests + a live test proving the test
  server's self-signed cert is correctly rejected (311 tests total).
  Added to the CI Linux live-database matrix. Done: `11a2707`.

## Defer — not wrong, just low priority or already covered

- [x] **#304** — `Row::get_column_data`. Added the direct dynamic-value
  accessor now shipped upstream, including malformed-row error handling rather
  than an indexing panic. Done: `70c256b`.
- [x] **#388** — column-name space fix. Superseded by the combined
  #387+#388-tests fix above. Done: `2f33e33`.
- [x] **#416** — optional serde `Serialize`/`Deserialize` feature.
  Reimplemented as a pure addition, cherry-picking just the `cfg_attr`
  derives + `tests/serde.rs` (skipped its unrelated `rustls-pemfile` hunk,
  already absent from this fork's Cargo.toml). Built despite the PR still
  being draft upstream (checked 2026-08-30, unchanged since 2026-04-25) —
  the approach itself (derive-based, off-by-default via `dep:serde` +
  `uuid/serde`) held up on review. Verified: 17 new round-trip tests +
  the existing 215 lib tests, clean `clippy -D warnings` under both default
  and `all` features. Done: see commit.

## Already superseded — no action needed

- **#389** (bump `actions/cache` to v4) — fork's CI is already on a
  SHA-pinned v5.0.5.
- **#241** (Podman for macOS CI) — fork's CI already uses the pinned
  official `docker/setup-docker-action`.

## Suggested build order

1. #411, #351, #430, #385, #314 — all low-risk, high-confidence, do first.
2. #413 (after the PRELOGIN wire-byte check) and the combined
   #387+#388 bracket-escaping fix.
3. Work down the "needs rework" tier as time allows: #308, #398, #378, #312,
   #400, #376, #366, #408, #290, #330.
4. Skip #132, #405, #328, and #357 entirely as submitted.

---

# Upstream Tiberius 0.13.0: triage of merged work

Upstream moved to [tiberius-rs/tiberius](https://github.com/tiberius-rs/tiberius)
(`prisma/tiberius` now redirects there) and revived in September 2026. It
merged PRs #438–#453 (about 160 commits, about 32k changed lines, mostly by
Matthew Jackson) and released **v0.13.0** on 2026-09-24. Many thanks to the
Tiberius team. Triaged 2026-11-17 against this fork's `main` at `4e04999`.
Every commit's diff was read, not just the PR descriptions, and each fix
was checked against the fork's current source: is the fork still
vulnerable, and at which file and line. Much of #441/#442 is community PRs
this fork had already built independently (see the first half of this
file), often in a stricter form. Upstream's own hardening work is the
valuable part. Work landed on branch `upstream/tiberius-0.13-sync`.

## Done: ported, each crediting upstream in its commit message

- [x] **No-TLS `encrypt=true` in a connection string went cleartext**
  (`bd3251a`, `7fd75bb`; issue #305, which `5a070b0` only half-fixed).
  Done: `b1e9372`. Unit tests only (parse-time).
- [x] **TLS pre-login `assert_eq!` / length underflow; SSRP `&buf[3..len]`
  on a 1–2 byte UDP reply.** Both were remote panics, the first before
  certificate validation (`3e6afc3`, `fafa78a`). Done: `88dde68`.
- [x] **Numeric: `DECIMAL(38,38)` panicked on legitimate data; unvalidated
  server precision/scale; i128 overflow; `abs()` on `i128::MIN`;
  big-endian swap** (`7d13e22`, `b0cf775`, `3e6afc3`, `7803134`, `7906d55`),
  plus a fork-only fallible `rust_decimal` conversion. Done: `1b7bcdc`.
  Verified live: the new test panicked on the old code.
- [x] **ENVCHANGE PacketSize outside 512..=32767** (size 8 caused an
  infinite loop) **and ROW before COLMETADATA `unwrap()`** (`bf96855`,
  `3e6afc3`). Done: `68345bd`.
- [x] **PLP/TEXT/IMAGE allocations driven by server lengths**: u64
  `with_capacity`, zero-filling a u32 chunk, an unbounded chunk count
  (`3e6afc3`, `8255d35`). Done: `73d0eae`.
- [x] **Out-of-range date/time wire values panicked** (jiff backend:
  fork-specific; time backend: `0e977bf`, `3e6afc3`, `7803134`). Done:
  `58f2ada`.
- [x] **AAD token printed by `{:?}` on `Config`, never zeroized, sent via
  the non-zeroizing path; LOGIN7/token buffers reallocated, leaving
  credential copies behind** (`3e6afc3`, `3f47d87`, `35f2fe6`, `d290aea`).
  BREAKING: `AADToken(Zeroizing<String>)`. Also fixes the aad-auth example's
  wrong token scope. Done: `2c50da8`.
- [x] **rustls `load_native_certs().expect` / empty-store `assert!`;
  conflicting trust settings in a connection string panicked**
  (`afdf8b3`, `5885e11`, `a1abc80`). Done: `a9418c7`.
- [x] **Bulk insert: partial-row rollback** (`991702f`); **COLMETADATA
  Display `unreachable!()`** (`3e6afc3`); **reserved flag bits**
  (`e59a57f`); fork-only **ORDER-hint `]` escaping**. Done: `ffeb011`.
  Verified live: both new bulk tests fail on the old code.
- [x] **#313: in-house ADO.NET tokenizer** (`d0003ad`): `=` in an unquoted
  value now works. Corrects issues.md's "doesn't reproduce". Done:
  `58e3e0e`. Verified live with real logins.
- [x] **INSERT BULK `COLLATE`**: silent text corruption for columns whose
  collation isn't the database default (`75d7afc`). Done: `3bcc05a`.
  Verified live (Cyrillic into a CP1252 database).

## Build next: real value, small to medium, no API decisions needed

- [x] **Bulk TEXT/NTEXT (fork #352 / error 4804)**. Done on the backlog
  branch; the table name is passed via `encode_bulk_col_metadata`, so no
  public field change was needed.: upstream found the
  format: TableName as a bare US_VARCHAR, no NumParts (`103e044`, with
  `93837ef`, `74c5fa3`), plus the String→Text/NText encode arm from
  `97bbbfd`. Semver: `BaseMetaDataColumn` has pub fields, so carry the
  table name without a struct-literal break, or note it. Verify live. Then
  restore the TEXT column in `bulk_text_keeps_a_non_default_column_collation`.
- [x] **Money hardening** (done on the backlog branch): NaN/inf/out-of-range money saturates silently;
  no Numeric→Money arm; NOT NULL money columns (`FixedLen`) can't be
  bulk-inserted (`302cfe4`, `e0a65d8`, `1d91e18`, `8510d35`).
- [x] **Token-body desync** (done on the backlog branch): ERROR/INFO/LOGINACK parsed straight off the
  stream instead of within their declared Length; ORDER odd length
  (`bf96855`).
- [x] **RPC name lengths** (done on the backlog branch): proc name `as u16` truncation (`acaa4a4`) and
  the param-name `u8` counter, which overflows past 255 UTF-16 units. That
  second one is unfixed upstream too, and `ProcParam` names are
  caller-supplied.
- [x] **Poisoned connection after a cancelled multi-packet write** (done on the
  backlog branch; scoped to in-flight writes, since a bulk load dropped
  between rows was verified to be recoverable)
  (`3e6afc3`/`3f47d87` `connection.rs`, `bulk_load.rs`): new field and
  plumbing. Complements this fork's Attention-on-drop (`60bde67`).
- [x] **Bulk identifier validation** (done on the backlog branch; also allows `$`) (`7a86677`, `3f47d87`): reject
  control characters and unbalanced `]` in caller-supplied table/column
  names. Wire it into `fetch_column_metadata` once, not per entry point.
- [x] **Tolerate COLINFO / TABNAME tokens** (done on the backlog branch) (`FOR BROWSE`) by skipping by
  length. Don't port upstream's decoders (`8b6e080`, `617dc43`).
- [x] **CI, urgent**: This fork's Gitleaks job failed on every PR ("License
  key is required" for an organization). Run the gitleaks CLI directly
  with a verified SHA-256, and add `.gitleaks.toml` allowlisting
  `mssql/docker/certs/` (`47331db`, `1039eb0`, `b448f43`). Also:
  `apt-get update` before `apt install` (`55be39e`), a Linux SQL Server
  readiness wait (`169091d`), and a cargo-deny job using this fork's own
  ignore list (`f823a1b`). The macOS lane currently fails in
  `setup-docker-action`; a clean retry after deleting the failed Lima VM fixed
  that transient failure. All Linux, Windows, coverage, cargo-deny and both
  macOS feature lanes passed in CI run 44418658198. Done: `eaf2884`,
  `26a652e`, `ac45b36`.
- [x] **Legacy CP437/CP850 collations** (done on the backlog branch, including
  the opt-in lossy code-page decoding) (currently "unsupported
  encoding") and opt-in lossy code-page decoding (`30f7b36`, `cbacb58`,
  `35605c9`). Then port upstream's CP437/CP850 bulk live test from
  `75d7afc`.
  Follow-up for CP936 and CP932 in `322ec11` and `8564111`. Verified
  strict writes and readback through query parameters, bulk inserts and
  table-valued parameters on SQL Server 2022.
  CP932 private-use support followed in `b3956fd`. All 9,800 assigned
  sequences decoded correctly and rebound with SQL Server's preferred bytes.
  CP949 and CP950 followed in `06a2bf4`. Verified all 17,366 CP949
  sequences and 19,850 CP950 sequences on SQL Server 2022.
  CP874, CP1253, CP1255 and CP1257 followed in `286613b`. Checked all
  3,072 single-byte mappings on SQL Server 2022 with Tokio and smol.
- [x] **Small items**: ~~rustls handshake diagnostics for #327 (`610154f`)~~ (done);
  ~~connection-string docs and error hints for #333 (`0dec9cb`)~~ (done; the hint
  is in the ADO parser's error);
  ~~`Row::builder()` for #383 (`30b059c`)~~ (done); ~~case-insensitive
  `ApplicationIntent` and non-null `I16`→`i32` widening (`97bbbfd`); exact
  column match before the `r#` fallback (`bf25ac6`)~~ (done); ~~native-tls ALPN
  `tds/8.0` for Strict (`dd6d913`; async-native-tls 0.6 has
  `request_alpns`)~~ (done); ~~honour a process-installed rustls `CryptoProvider`
  with a **ring** fallback (`7235f4c`)~~ (done); ~~`rustls-webpki` floor (`4ab275b`)~~
  (done);
  ~~unit tests for `PacketHeader` (`0fb4067`), `into_results` (`38896ba`)
  and FeatureExtAck (`931223f`)~~ (done). The `rustls-webpki` floor is a
  direct dependency declaration at the RUSTSEC-2026-0104 fixed version.
  Done: `70c256b`.

## Needs a decision first: behaviour change or new API surface

- [x] **`handshake_timeout` / `command_timeout`** (#375/#360, `2c63330`).
  **Decided 2026-11-17: use upstream's design and defaults** (15s/30s,
  poison-on-timeout). Done on branch `upstream/tiberius-0.13-decisions`.
  Upstream defaults them to 15s/30s (BREAKING) and poisons the connection
  on timeout. Here: take the handshake timeout (`None` default, or 15s with
  a CHANGELOG note), and implement a command timeout through the existing
  Attention path rather than poisoning. **Decide** the defaults.
- [x] **TLS trust semantics** (`2f3c4a9`, `5885e11`). **Decided 2026-11-17:
  additive everywhere, plus a rustls `trust_cert_ca_only` for pinning.** Done on
  `upstream/tiberius-0.13-decisions`, along with multi-cert files and empty-file errors. The rustls
  `trust_cert_ca` rejects multi-cert files and *replaces* the roots, while
  native-tls/openssl *add* to them, and the docs claim "in addition to"
  for all three. An empty bundle silently adds nothing on
  native-tls/openssl. **Decide**: additive everywhere (widens trust) or
  replace everywhere and fix the docs. Port multi-cert and empty-bundle
  errors either way. Skip upstream's 1380-line rewrite.
- [x] **Connection-string `encrypt` default `Required`** (`3e6afc3`).
  **Decided 2026-11-17: yes.** Done on `upstream/tiberius-0.13-decisions`. It
  matches modern ADO.NET. BREAKING; this fork defaults to `Off`.
- [x] **Lift the rustls TLS 1.2-only pin** (decided 2026-11-17: yes; done on
  `upstream/tiberius-0.13-decisions`).
  **Live result (SQL Server 2022 and 2025, Docker Desktop + Rosetta):** TLS 1.3
  must be Strict-only. The TDS 7.x path breaks with InvalidContentType when 1.3
  is offered, so it stays on 1.2. Strict negotiates TLS 1.3 + TDS 8.0 on 2025.
  2022 on Linux refuses Strict with error 17821, even with a certificate that
  2025 accepts. It matters for TDS 8.0 Strict.
  The pin exists for macOS CI KeyUpdate EOFs, so re-test there first.
- [x] **Larger additive features**, each built from this fork's
  source with its own review:
  - SQL_VARIANT decode/encode (`ee4450b`, `dd19eeb`, `b0cf775`). **Decode
    done** on `upstream/tiberius-0.13-decisions`, with the fixed-length size
    check and checked numeric magnitude. Encode (bulk insert into
    sql_variant) is **done** too. It needed a real collation: upstream's
    all-zero one is rejected with error 8001.
  - CLR UDT columns as `Binary` (`7c1075c`). **Done** on
    `upstream/tiberius-0.13-decisions`, non-breaking (the UDT_INFO names are
    read and dropped; no `TypeInfo::Udt`). The live test is skipped on Azure
    SQL Edge (no CLR) and runs on the full SQL Server images in CI.
  - Typed NULL scalar parameters (`73e79d4`). **Done** on
    `upstream/tiberius-0.13-decisions` in `2981e85`, verified live.
    Rechecked the typed NULLs including money in `e64afee` on SQL Server
    2022. See [issue #275](issues.md) for the output parameter fixes.
  - Client-certificate (mTLS) auth (`4a212e7`). **Done** on
    `upstream/tiberius-0.13-decisions`, verified against a local rustls server
    requiring client certificates. Building that server also exposed and fixed
    a Strict-mode framing bug (raw TLS, not PRELOGIN-wrapped).
  - Transaction Manager requests (`8338bb8`). **Done** on
    `upstream/tiberius-0.13-decisions`, with a name-length fix upstream
    lacks (sent in bytes) and `rollback_to_savepoint`.
  - Table-valued parameters (`73e79d4`): **Done** on
    `upstream/tiberius-0.13-decisions` as `ProcParam::table`, with no macro
    and a validated, bracket-quoted type name instead of
    `format!("DECLARE @P AS {db_type}")` interpolation (#328's objection).
- [x] **Drop async-std** (`d1f7e18`): **decided 2026-11-17: dropped**, on
  `upstream/tiberius-0.13-decisions`; smol replaces it, in the test harness too: it is unmaintained, and Unreleased
  is already a breaking window.

## Skip

- `secrecy::SecretString` migration (`bacc70b`, `7084c9e`): breaking for no
  gain over this fork's `Zeroizing<String>` plus redacted `Debug`.
- `tiberius-macros` as an **ungated** proc-macro dependency (`ed9b1dd`),
  and the `Command`/`CommandStream` API, which duplicates `call_procedure`.
- ALTMETADATA/ALTROW (COMPUTE BY was removed in SQL Server 2012).
  SESSIONSTATE (`491b3b7`) and FEDAUTHINFO (`8234ac4`) decoders: unused
  here, and both have unchecked server-driven allocations or adds.
- PRELOGIN INSTOPT/TRACEID (`27d4b2a`), a default `gethostname`
  workstation name (adds `libc` and unsafe FFI), and `docsrs` cfg hygiene.
- Upstream-only CI lanes, comment trims, rustfmt-only and rename-only
  commits.

---

# Post-0.13 upstream follow-up (work in progress)

Audit started 2026-11-20 after the 2.1.0 release. This section is an explicit
handoff, not a claim that every open diff below has completed the full triage
checklist. The fork's own GitHub repository had no open pull requests or
issues, and its exact `main` commit was green in the full 37-job matrix.

## Landed in this pass

- [x] **#470 — copy packet payloads in one operation.** Replaced iterator-led
  byte appends with `BytesMut::extend_from_slice` in packet, connection, codec,
  string and binary value paths. Wire bytes are unchanged. Added a multi-packet
  codec regression test; verified with 451 all-feature library tests, fmt and
  all-feature clippy with warnings denied. Done: `aa2c1a8`.
- [x] **Dependabot Cargo update repair (fork-only).** Weekly Cargo updates were
  failing before dependency resolution because Dependabot no longer accepts a
  one-line `rust-toolchain` file. Converted it to the equivalent supported
  `rust-toolchain.toml` (`stable` remains selected). Verified on Rust 1.100.0
  with Cargo metadata, fmt, all-feature clippy and 450 all-feature library
  tests. Done: `10ae9fc`.

## Already superseded here

- **#460 / #469 — Attention acknowledgement across messages.** This fork's
  `flush_stream` already drains packet-blind across response-message boundaries
  until a trailing `DONE_ATTN`, including the separate acknowledgement message
  observed on SQL Server, and has both live cancellation scenarios plus
  server-free tail detection tests. The upstream patches target its separate
  public `cancel_query` path and do not port directly.
- **#464 — `sspi` 0.23.** This fork already requires `sspi = "0.23.1"`.
- **#456 (installed-provider half).** This fork already honours a process-wide
  rustls `CryptoProvider`, with a Ring fallback. The PR's distinct
  provider-neutral feature remains under review below.

## Review next

Every item below got a full-diff review on 2026-11-29. Its decision is
recorded in the "Upstream triage, 2026-11-29" section that follows. The
entries stay here unchecked as the record of the first pass.

- [x] **#456 — provider-neutral rustls feature.** Full-diff review
  completed and implemented as `rustls-no-provider` (see 2026-12-15
  entry below). Updated README, skills, crate/site `llms.json`, and CI
  (`clippy`, `msrv`, and `rustls-provider-contract` job).
- [ ] **#458 — per-login external authentication + SPN override.** Full diff
  read. Additive and well isolated with a scripted TDS server, but the actual
  Kerberos exchange was not live-tested upstream. Re-review the empty-token and
  completion semantics alongside #465 before choosing one authentication API.
- [x] **#461 — opt-in exact MONEY/SMALLMONEY decoding.** Done as the redesign
  below. Review started but the
  whole diff still needs a clean pass. The default-off approach avoids changing
  existing `f64` reads; verify every fixed/nullable null placeholder and live
  round-trips at both range extremes before building.
- [x] **#463 — caller-supplied rustls `ClientConfig`.** Done as the redesign
  below. Full diff read. Additive
  and useful, but explicitly bypasses this crate's trust/client-certificate
  settings. Document that precedence prominently and verify Required + Strict
  handshakes (including injected `tds/8.0` ALPN) before landing.
- [x] **#465 — Windows SSPI Negotiate.** Built (see the Build entry). Review started but the whole Windows
  FFI/test diff still needs a clean pass. It replaces `winauth` with direct
  `windows-sys` unsafe calls and needs real Kerberos and NTLM live verification
  on Windows, including named credentials and token cleanup.
- [ ] **#467 / #468 — affected-row and full batch streams.** Both full diffs
  read. #467 adds a breaking `QueryItem` variant and therefore waits for a major
  release. #468 is additive (`BatchStream`) and is the better near-term API;
  verify continued batches after server errors and statement/DONE ordering live
  before choosing it.
- [ ] **#455 — upstream dev-to-main release pipeline.** Upstream-repository CI
  design, not a source port. This fork already has its own full matrix and OIDC
  trusted publishing; compare only for isolated CI improvements.

## Dependency follow-up

- [x] Re-run the repaired weekly Cargo update locally. Done: `cfc9328`,
  `002223e` (2026-12-15). The ignored lockfile picked up 40 compatible
  updates including p521 0.14.1. Fixed the clean test build, checked
  cargo-deny and cargo-audit, and removed obsolete audit exceptions.
  The earlier non-writing
  `cargo update --dry-run` found 12 compatible lockfile updates (`bytes`,
  `clap`, `clap_lex`, `jiff`, `jiff-core`, `jiff-static`, `rand`, `regex`,
  `regex-automata`, `regex-syntax`, `uuid`, `zeroize`).
- [x] The site dependency audit was clean: `npm outdated --json` returned an
  empty object.

---

# Upstream triage, 2026-11-29 (tiberius-rs/tiberius)

All 16 open pull requests on
[tiberius-rs/tiberius](https://github.com/tiberius-rs/tiberius/pulls), #455 to
#479, as of 2026-11-29. This includes the seven "Review next" items above and
five new ones (#472, #473, #474, #475, #479). Every diff was read in full and
checked against this fork's `main` at `d312449`. Verification: **inspection
only** unless an entry says otherwise. No live server was run in this pass;
each entry names the live check it needs. Line references are to `d312449`.
The ordering and release grouping are in [`plan.md`](plan.md). Issue-side
findings are in [`issues.md`](issues.md)'s matching section.

## Build now

- [x] **#473 — decode `*_UTF8` collations as UTF-8.** Done: see commit
  "Decode UTF-8 collations as UTF-8". Verified live (Azure SQL Edge, 2019
  engine): the `sql_variant` test returned mojibake before the fix. The fork has the bug.
  `Collation::encoding()`/`codec()` (`src/tds/collation.rs:49-81`) never test
  the fUTF8 bit (bit 26, hand-checked against MS-TDS). VARCHAR and
  `sql_variant` in a UTF-8 collation therefore decode as Windows-1252
  mojibake. Nothing reports an error. UTF-8 collations have sort id 0, so the
  CP437/CP850 sort-id paths are unaffected. No new dependencies, no casts. The
  hunk should apply almost verbatim. Port its tests to `MSSQL_TEST_*`.
  **Verify live** on SQL Server 2019+ (the 2022 image): the test fails before
  the fix and passes after, and the CP437/CP850 tests still pass. Semver:
  bug fix (`Collation::encoding()` returns a different value), CHANGELOG
  "Fixed".
- [x] **`TokenDone::rows()` DONE_COUNT mask** (from #467 and upstream
  `3e6afc3`; fork-only gap). `token_done.rs:62-64` returns `done_rows` even
  when DONE_COUNT is clear. Upstream masks it. Port `row_count() ->
  Option<u64>` and #467's "zero vs. missing count" unit test. This is the
  first half of issue #160's fix (see `issues.md`). Also rename the
  misleading `"(N rows left)"` trace text (`token_done.rs:84,89`), which
  caused issue #371, to a row count printed only when DONE_COUNT is set.
  Done: see commit "Count only DONE tokens that carry a row count". Verified
  live.

## Build with modifications

- [x] **#475 — opt-in UTF8_SUPPORT FeatureExt (0x0A).** Done: see commit
  "Add opt-in UTF8_SUPPORT". Reimplemented: LOGIN7 now writes one
  FeatureExt block (the pointer, the FedAuth and UTF8_SUPPORT entries, one
  terminator), `encoded_len_upper_bound` reserves the framing whenever
  either is requested, and the FEATUREEXTACK decoder accepts 0x0A (length
  must be 1). Wire format re-checked against MS-TDS 2.2.6.4 (FeatureData is
  one byte, bit 0). Verified live on Azure SQL Edge (2019 engine): the
  column type is `NVarchar` with the option off and `BigVarChar` with it
  on; values and bulk-inserted values read back unchanged, stored as
  UTF-8. FedAuth together with UTF8_SUPPORT is checked at byte level only
  (no Entra ID server). Land it after #473.
  Follow-up in `2132ee2` for issue #367. Verified the server-side bytes
  of bound `varchar(max)` parameters in a UTF-8 database on SQL Server
  2022. Results arrived as `BigVarChar` with UTF8_SUPPORT and `NVarchar`
  without it.
  Bulk and table-valued parameter follow-up in `d0a6bc5`. Checked that
  UTF-8 byte limits survive conversion of result metadata to `nvarchar`
  and `nvarchar(max)` on SQL Server 2022. The driver consults the catalog
  for ambiguous columns before writing.
  The PR includes #473's commit. The wire format matches MS-TDS §2.2.6.4:
  id 0x0A, length 1, value 0x01. Reimplement rather than port, because the
  fork's LOGIN7 encoder has moved on. FeatureExt is written only inside the
  FedAuth branch (`login.rs:473-523`), and `encoded_len_upper_bound`
  (`login.rs:307-345`) reserves the framing only for FedAuth.
  Under-reserving would trip the `debug_assert` and break the guarantee that
  the credential buffer is never reallocated. The PR's unchecked `+=` and
  `as u16/u32` also violate RCA. Build one "FeatureExt entries plus a single
  terminator" writer that #472 can reuse. Add the 0x0A arm to
  `token_feature_ext_ack.rs:28-55`, which rejects unknown ids today.
  **Verify live** on 2019+: column types, round trips and bulk insert with
  the option on and off. FedAuth together with UTF8_SUPPORT can be checked
  only at byte level (no Entra server); say so. Semver: additive `Config`
  method, off by default, so minor.
- [x] **#468 — `Client::simple_batch` → `BatchStream`.** Done: see commit
  "Add Client::simple_batch". All five fixes below are in. The DONE flags
  are getters on a `BatchDone` struct rather than enum fields, so more can
  be added. Verified live on SQL Server 2022 CU28 (not on Azure SQL
  Edge), covering every case listed under "Verify live":
  - error 8134 lets the batch go on, and error 245 aborts it;
  - a procedure's statements are counted once each;
  - a trigger's PRINT arrives before the statement's count;
  - `NOCOUNT` gives no counts;
  - after dropping the stream mid-result, the connection works.

  The connection is reused after each case. Adopt this as the
  fork's API for per-statement counts, PRINT/INFO and mid-batch errors. It
  supersedes #467. It streams without buffering and reports
  `rows: Option<u64>` only when DONE_COUNT is set. It returns errors in
  server order and skips DONEPROC to avoid double counting. Fix before
  landing:
  - mark `BatchItem` `#[non_exhaustive]`;
  - carry the DONE status bits: DONE_ERROR, DONE_SRVERROR, DONE_INEXACT and
    DONE_MORE;
  - re-export `TokenInfo`. Today it is unnameable, with `pub(crate)` fields
    at `token_info.rs:5-16`;
  - replace `QueryItem::Row(_) => unreachable!()` with code that doesn't
    panic;
  - reuse `start_simple_query` (`client.rs:305`) instead of duplicating the
    send.

  **Verify live:** the PR's PRINT/INSERT/SELECT/`1/0`/RAISERROR/UPDATE
  ordering test, `EXEC proc` inside a batch (DONEPROC vs. DONEINPROC counts),
  a batch-aborting severity-16+ error, `SET NOCOUNT ON`, a trigger, drop
  part-way through (Attention plus drain), and connection reuse after each.
  Semver: additive, so minor.
- [x] **#479 (+ issue #478) — raw query-result streaming.** Done: see
  commit "Add QueryStream::copy_raw_into". Every port issue below is
  handled:
  - checked arithmetic, no `as` casts;
  - wired into `query`, `simple_query`, `Query::query` and
    `call_procedure`;
  - no reference to `cancel_query`, and no ALTROW guard;
  - named `copy_raw_into`;
  - the #476 test asserts U+FFFD on the normal path.

  `char`/`varchar` are not accepted: their bytes are in a code page the
  API doesn't report. Adding them, with the collation, is a later minor
  change. `OwnedQueryStream` doesn't offer it, since it builds a new token
  stream per read. Verified live on SQL Server 2022 CU28 (not on Azure SQL
  Edge):
  - both #476 reproductions, byte-exact;
  - text and binary payloads, including `ntext`, `nchar` padding and
    empty values;
  - NULL, a second result set, `varchar`, two columns, no result set, a
    mid-stream server error and an already-read stream, each rejected,
    then connection reuse;
  - a writer slower than the command timeout, which doesn't trip it.

  The tests fail with raw mode disabled. Original entry: the fork needs
  this more than upstream does. It decodes NVARCHAR/NTEXT/`sql_variant`
  lossily with no opt-out (`string.rs:41`, `text.rs:54`). A `FOR JSON`/`FOR
  XML` document split mid-surrogate-pair across rows (#476) is therefore
  silently corrupted, not rejected. The PR's design is sound: a query-local
  flag in `TokenStream` reads ROW/NBCROW raw before string decoding. Port
  issues:
  - plain `+=` and `as` casts (RCA);
  - `read_bytes_into` takes 3 arguments here, not 4;
  - it must also be wired into `call_procedure` (`client.rs:447`);
  - `OwnedQueryStream` builds a new `TokenStream` per read (`query.rs:124`),
    so the flag lives there;
  - its docs point at a `cancel_query` the fork doesn't have;
  - its ALTROW guard is dead code here;
  - no collation is exposed for CHAR/VARCHAR bytes;
  - `into_stream` returns a byte count. Name it `copy_raw_into` or similar;
  - the #476 regression must assert U+FFFD corruption on the normal path,
    not an error.

  It still buffers one whole value: up to 2 GiB of PLP, or 4 GiB of NTEXT,
  because the NTEXT `byte_len` is uncapped, the same as the normal path at
  `text.rs:38`. Streaming PLP chunks straight to the writer is a follow-up.
  **Verify live:** the #476 JSON/XML reproductions, byte-exact; NULL and
  second-result-set rejection, then connection reuse; command timeout with a
  slow writer. Semver: additive, so minor.
- [x] **#479 follow-up (#476 proposal B) — `QueryStream::copy_utf8_into`.**
  Found in the 2026-12-08 review of jovanpop-msft's reports (issues.md).
  It writes `nchar`/`nvarchar`/`ntext` values as UTF-8 and holds a
  trailing high surrogate until the next row, so a split pair is joined
  without buffering the document. It shares `copy_raw_into`'s loop and
  checks. Strict even under `lossy_utf16_decoding`; an odd byte count is
  a protocol error. Unit tests split the text at every pair of positions;
  live tests on SQL Server 2022 and 2025 CU11 cover both #476
  reproductions, a 2000-row document compared with the raw copy, and the
  rejections. Semver: additive.
- [x] **#463 — caller-supplied rustls `ClientConfig`.** Done: see commit
  "Add caller-supplied rustls verifier, resolver and provider". The live
  run is on SQL Server 2022 (Required, TDS 7.x); Strict is verified against
  the local rustls server only. Don't take the API
  as written. Two blocking defects:
  - **TLS versions.** A caller's `ClientConfig::builder()` enables TLS 1.3,
    which breaks the TDS 7.x PRELOGIN-wrapped handshake. That was verified
    live; see `rustls_tls_stream.rs:313-325`. rustls 0.23 keeps `versions`
    private, so the fork can neither narrow nor detect it.
  - **Silent trust override.** It silently ignores `trust_cert*`,
    `client_certificate*` and connection-string `TrustServerCertificate`,
    even though every other trust setter panics on conflict
    (`config.rs:248-343`).

  Instead, the fork keeps building `ClientConfig` and accepts an
  `Arc<dyn ServerCertVerifier>`, an optional `Arc<CryptoProvider>` and an
  optional `Arc<dyn ResolvesClientCert>`. These are mutually exclusive with
  the `trust_*`/`client_certificate*` setters, with the same panic. See
  [`spec/tls-trust-configuration`](spec/tls-trust-configuration/index.md).
  **Verify:** in-memory duplex handshakes (Required negotiates 1.2; Strict
  negotiates 1.3 with `tds/8.0`), a conflict-panic test, and a live
  custom-verifier run. Semver: minor, but it exposes rustls 0.23 types
  publicly, so a rustls major bump becomes a mssql major bump. Document
  that.
- [x] **#465 — Windows SSPI Negotiate, replacing `winauth` with
  `windows-sys`.** Built with the five FFI fixes below: see commit "Replace
  winauth with SSPI Negotiate". Checked here: clippy and Rust 1.98 for
  `x86_64-pc-windows-msvc` (default features; the rustls and
  vendored-openssl legs need a Windows C toolchain), and the Windows-only
  unit tests type-checked. Not run here: those unit tests, and the new
  `tests/windows_auth.rs` named-account and wrong-password tests, which
  CI's Windows job runs with a local account it creates. The design is right. It matches ODBC/ADO.NET and removes
  `winauth` 0.0.5, along with `winapi`, `rand 0.7` and `md5`. It would also
  remove the fork's two `None => unreachable!()` arms on server input
  (`connection.rs:614,769`). FFI defects to fix:
  - **use-after-free:** `FreeContextBuffer` runs before
    `CompleteAuthToken`, which still points at the freed buffer;
  - the input token `&[u8]` is cast to `*mut`;
  - identity strings have no NUL terminator, and an absent domain is passed
    as an empty `Vec`'s dangling pointer;
  - no round cap (take #458's 16);
  - the negotiated package is never logged or checked, so NTLM fallback is
    silent.

  Behaviour change: where an SPN is misregistered, logins that used to fall
  back to NTLM now fail. **Decided 2026-11-29: a bug fix, not breaking**; it
  goes in the CHANGELOG under "Fixed", in a minor release.
  **Not verifiable here:** this host has no Windows target or Kerberos.
  Windows CI (`test.yml:247`, a workgroup NTLM-in-SPNEGO runner) covers the
  NTLM and empty-answer path; add a named-account and a wrong-password test
  there. Kerberos needs a domain. Check `windows-sys` 0.61 against MSRV 1.98.
- [x] **#458 (SPN override only) — `Config::service_principal_name`.** Done:
  see commit "Add Config::service_principal_name". Unit tests cover the
  default, the override, the rejections and that ADO.NET `Server SPN` and
  JDBC `serverSpn` are ignored. `Context::spn` stays gated; `Config::spn`
  is the ungated, tested source. Still not live-verified (no KDC).
  Separate it from the external-auth trait, which is deferred below. Offer it
  as an API only, **never as a connection-string key**: whoever controls the
  SPN chooses which service's Kerberos ticket goes to the connected host.
  Reject empty values and values containing NUL, and log the value at DEBUG.
  `Context::spn` is cfg-gated (`context.rs:125-131`) and must be ungated.
  Not live-verifiable here (no KDC).
- [x] **#461 — exact MONEY/SMALLMONEY, redesigned.** **Done** on branch
  `release/4.0`: see commit "Decode money exactly as ColumnData::Money".
  Every check below passed live on SQL Server 2022 CU28 (`tests/money.rs`).
  Don't port the
  `exact-money` Cargo feature. Features unify, so any crate in the graph
  enabling it makes `row.get::<f64>()` fail at runtime on money columns in
  every other crate. Since 3.0.0 `ColumnData` is `#[non_exhaustive]`, so add
  a `Money` variant holding the exact scaled `i64`:
  - `f64: FromSql` keeps today's arithmetic;
  - `Numeric`/`Decimal`/`BigDecimal` accept it exactly;
  - it needs bulk/TVP/RPC encode arms.

  The PR's placeholder coverage is complete for the fork's four sites
  (`token_col_metadata.rs:165,168,186,216`) and its `(high << 32) | low` is
  exact. It misses `sql_variant` money (`sql_variant.rs:114`). It bundles an
  unrelated nullable-SMALLMONEY → `Money4` `ColumnType` change. Its `as`
  casts fail `deny(clippy::as_conversions)`. The new variant changes what
  `get_column_data`/serde return for money columns, so it goes in **4.0**.
  **Verify live:** both types at their extremes, 900719925474099.0001/.0002,
  NBCROW nulls, `sql_variant`, bulk/TVP write-back.

## Defer

- [x] **#472 — SQL Server 2025 `json` and `vector`.** Done: see commit
  "feat(types): add SQL Server 2025 json and vector (upstream #472)".
  Built in the 4.0 window, as the condition below said; reimplemented against this fork rather than
  patched. Every defect listed here is fixed:
  - lengths and element counts are checked;
  - `Vector::new` rejects NaN, infinities and an empty vector;
  - `json` is decoded by the negotiated UTF8_SUPPORT, not by sniffing.
    Verified: the server sends UTF-8 with it and UTF-16 without.

  `for_negotiated` applies in `call_procedure` too. Bulk loads send
  `json` as `nvarchar(max)`. Verified live on SQL Server 2025 CU11
  (17.0.5065.9) with every combination of UTF8_SUPPORT, JSONSUPPORT and
  VECTORSUPPORT (`tests/json_vector.rs`). The original notes follow. No new dependencies,
  no unsafe, and server-driven sizes are bounded by the fork's PLP cap.
  Defects:
  - `encoded_len() as u16` is written before the dimension check, so it
    truncates, then errors after a partial write;
  - the PLP chunk length `bytes.len() as u32` silently truncates above 4 GiB;
  - `dims as u16` and an unchecked `HEADER + len * 4` (RCA);
  - `Vector::new` accepts NaN/inf, which `Display` then emits as non-JSON;
  - JSON decode sniffs "second byte is 0" for UTF-16, which MS-TDS doesn't
    document. Probably the server sends UTF-16 only because UTF8_SUPPORT
    wasn't requested, so build #475 first.

  Also needs `for_negotiated` in `call_procedure` (`client.rs:416`).
  **Breaking here:** `ColumnType` (`row.rs:36`) and `TypeInfo`
  (`type_info.rs:28`) are exhaustive public enums. **Move to Build** in the
  4.0 window, after #475, once a SQL Server 2025 (17.0 CU11+) image runs on
  this host or in CI. #413's entry records the ARM/QEMU crash that may block
  this.
- [x] **#456 (+ issue #457) — provider-neutral rustls.** Updated 2026-12-07:
  `a8a0647` and `0c08132` switched the `rustls` backend from `ring` to
  `aws-lc-rs` (with `prefer-post-quantum` for `X25519MLKEM768`), and
  `deny.toml` now bans `ring`. A process-installed or per-`Config` provider
  is already honoured (`rustls_tls_stream.rs`, `Config::rustls_crypto_provider`).
  What remains is a provider-neutral feature that also drops `aws-lc-rs`,
  for `aws-lc-fips`, `rustls-openssl` or `symcrypt` users. Porting it
  means renaming `feature = "rustls"` gates, including
  the backend-priority gates (`tls_stream.rs`). **Done**: see the
  2026-12-15 entry below.
- [ ] **#458 (external-auth trait).** `ExternalAuth`/`AuthFuture` would be
  a lasting public trait commitment. As written it sends follow-up tokens as
  0x10, not 0x11 (contrary to this fork's #351 fix). It filters empty tokens,
  which hangs NTLM-in-SPNEGO; #465 found that live. It trusts a
  caller-reported `is_complete()` and was tested only against a scripted
  server. **Move to Build** after #465's internal SSPI loop lands and someone
  asks for a pluggable provider. Then it becomes a thin adapter over that
  loop.
- [ ] **#467 — `QueryItem::RowsAffected`.** Superseded by #468, and
  reject-worthy as written:
  - it adds a variant to the exhaustive `QueryItem` (`query.rs:489`), which
    is a major-version break;
  - `forward_to_metadata` buffers every pre-rowset count in an unbounded
    `VecDeque<u64>` (a `WHILE…INSERT` loop without NOCOUNT grows memory
    without limit before `query()` returns);
  - it probably double counts DONEPROC.

  Keep only its DONE_COUNT mask (Build now, above). Mark `QueryItem`
  `#[non_exhaustive]` in 4.0 so a variant can be added later.

## Already superseded here

- **#474** — GSSAPI arm not gated on unix. The fork's `cfg_if!` block
  (`config.rs:948-970`) is gated on unix throughout. Verified by
  `cargo check --target x86_64-pc-windows-msvc --no-default-features` with
  `tds73,integrated-auth-gssapi` and with `…,winauth`. Follow-up from that
  check: on Windows with gssapi and without winauth, 5 `dead_code` warnings
  come from over-broad gates (`connection.rs:21,271,1395`, `token.rs:83`),
  and `IntegratedSecurity=true` silently falls back to SQL auth with empty
  credentials (`config.rs:973`). It should return an error. Tracked in
  [`plan.md`](plan.md). Done: see commit "Reject integrated security on
  Windows without winauth". The gates now name the platforms with a
  backend; CI's clippy job checks the library for the Windows target with
  `integrated-auth-gssapi` and with `sspi-rs`. The new error's unit test
  runs only on Windows, so it was checked by inspection here. On Unix,
  `IntegratedSecurity=true` with no usable backend still falls back to SQL
  auth: the test connection string and existing users rely on it.
- **#460 / #469 (+ issue #459)** — re-checked. #460's 2026-11-22 update is
  only a comment; its head is still `f177f879`. The fork has no
  `cancel_query`, and `flush_stream` (`connection.rs:461-513`) loops until a
  DONE_ATTN tail. Hardening found while tracing, tracked in `plan.md`:
  - `self.buf.truncate(0)` (`:465`) runs before the tail is seeded, so an
    ack that ends the in-flight message in a short final packet could be
    missed and hang. #469's `keep_tail` shows the fix;
  - a transport closed before the ack returns `Ok(())` (`:508`);
  - the drain has no deadline.

  All three done: see commit "Harden the post-cancel drain". Server-free
  tests use a scripted transport, and each fails on the old code.
- **#470** — ported in `aa2c1a8`; still open upstream.
- **#464** — the fork already requires `sspi = "0.23.1"`.
- **#455** — upstream's own dev→main release pipeline. This fork already
  publishes through OIDC trusted publishing (`publish.yml`). No
  CI hunk was worth taking.

## Upstream PR triage, 2026-12-15 (tiberius-rs/tiberius)

Reviewed the new PRs and rechecked the changed dependency and provider
proposals against 4.0.2.

### Reject

- [ ] **#482 — skip TLS when one peer sends OFF and the other NOT_SUP.**
  In particular, a caller requesting `EncryptionLevel::Off` still expects
  login encryption. Skipping the handshake here would silently expose
  credentials. Keep plaintext an explicit choice. Reviewing this path
  also exposed the separate no-backend API bug in issue #305, fixed in
  `bad863b` with a zero-write test and live plaintext verification.

### Build with modifications

- [x] **#456 / #457 — provider-neutral rustls.** Added
  `rustls-no-provider`, removing `aws_lc_rs` from `tokio-rustls` default
  features and moving `tokio-rustls/aws_lc_rs` + `rustls_`
  (`prefer-post-quantum`) onto `rustls = ["rustls-no-provider", ...]`.
  Updated TLS-availability, priority, and component API gates to
  `feature = "rustls-no-provider"`. `client_config` resolves
  `Config::rustls_crypto_provider` -> `CryptoProvider::get_default()` ->
  `aws_lc_rs` (`rustls`) or `Error::Tls` (`rustls-no-provider` alone).
  Added excluded downstream workspace `tests/rustls-provider/` to prevent
  `azure_core` dev-dependency unification from masking `aws-lc-rs` and to
  keep `ring` out of `mssql/Cargo.lock` (`deny.toml`).
  - [x] Verify existing provider selection. Done: `2b866f5`.
  - [x] Verify `rustls-no-provider` graph and provider contracts. Done: see
    commit "feat(tls): add provider-neutral rustls-no-provider feature
    (upstream #456, #457)". Checked `cargo tree` (zero crypto backends),
    isolated contract tests under `RUSTFLAGS="-Dwarnings"` (`default`,
    `aws-lc`, `ring`, `legacy-rustls`), MSRV `1.98`, `clippy`, `cargo deny
    check`, `cargo audit`, and live SQL Server 2022 CU27 (`16.0.4315.2`,
    both `aws-lc` and `ring` via `rustls-no-provider` plus `native-tls`,
    `rustls`, `vendored-openssl` suites), and live SQL Server 2025 CU11
    (`17.0.5065.9`, 2026-12-20: `tests/rustls-provider` `default` 2/2,
    `aws-lc` 3/3, `ring` 3/3, `legacy-rustls` 1/1).

### Defer

- [x] **#464 — sspi 0.24.** Done in `d0139f7` for 5.0.
  The revised PR targets 0.24 for pkcs1
  compatibility. A scratch build passed on Rust 1.98 and 1.100.1, but
  `impl From<sspi::Error> for Error` exposes the version on Unix with
  `sspi-rs`. A downstream crate using that conversion with sspi 0.23.1
  compiled against 4.0.2. With the proposed bump, Cargo could not even
  resolve the two exact picky prereleases together. This is why the change waited for 5.0.
  No live authentication test was run for this experiment.
- [ ] **#483 — precomputed Kerberos token.** The one-shot AP-REQ path
  copies the token and skips processing the final SSPI response via
  `flush_done`. It cannot handle a continuation and does not implement
  #458's provider interface. Revisit with a KDC and a domain-joined
  server to verify completion, replay handling and failure responses.
  Keep token bytes out of logs and avoid retaining extra copies.

## Upstream PR triage, 2026-12-28 (tiberius-rs/tiberius)

### Already superseded here

- [x] **[#484](https://github.com/tiberius-rs/tiberius/pull/484), scale-38
  fractions (issue #477).** Read the full draft diff. The fork already
  omits the leading zero at every positive scale (`1d941cf`). Retain the
  smaller declarations at lower scales. The new RPC test passed before
  any driver changes. Done in `18e0798` and `995c729`. Checked the type
  name, width and precision bytes offline and read back both signed limits
  on SQL Server 2022 and 2025 CU11. The separate decoder fix rejects a
  coefficient wider than its declared precision in columns and `sql_variant`.

## Handoff, 2026-12-29

- [x] **#475, UTF-8 bulk and table-valued parameter limits.** Done in
  `d0a6bc5`. SQL Server 2022 passed the default and `--features all`
  suites, including doctests. Smoke, all three Clippy configurations,
  Rust 1.99 and 614 no-default-feature library tests passed. Live
  production coverage reached 99.06% of lines and 99.29% of functions
  with the known Tokio `start_index` warning.
- [ ] **Verify #475 on SQL Server 2025 CU11.** The local Windows VM
  had not reached readiness when the run ended. With the
  [SQL Server 2025 fixture](spec/sql-server-2025-testing/index.md)
  connected, run the following from `mssql/` to include native JSON
  and vector cases that share the write metadata path.

  ```sh
  MSSQL_REQUIRE_NATIVE_TYPES=1 cargo test --locked --test main -- --include-ignored utf8_collation:: json_vector::
  ```

  Check that both UTF8_SUPPORT settings reject oversized writes before
  sending and preserve adjacent Unicode and MAX values. Record the build
  and results in the [BULK-7 verification notes](spec/bulk-insert-encoding/index.md)
  and their matching README. The remaining Kerberos work in
  [plan.md](plan.md) still needs a KDC and a domain-joined SQL Server.
