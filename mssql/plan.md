# Plan: what to build next, and in which release

This file orders the open work from [`tasks.md`](tasks.md) (upstream pull
requests) and [`issues.md`](issues.md) (upstream issues) into releases. Those
two files hold each item's full assessment and evidence. This file holds only
the order, the release each item belongs to, and why. Last revised
2026-12-28, after the upstream triage of that date. Check items off here
**and** in the source file when they land.

Priority rule, as everywhere in this fork: security and data integrity
first, then correctness, then features. Within a tier, smaller items come
first.

## 3.x minor releases (non-breaking)

### 3.1 — data integrity and the small correctness fixes

1. [x] **Server error text out of ERROR logs** (issues.md, found
   2026-11-29). Done: see commit "Keep server message text out of ERROR logs". Make `token.rs:150` and `:204` conform to
   [`spec/sensitive-data-in-logs`](spec/sensitive-data-in-logs/index.md).
2. [x] **#473 — UTF-8 collations decoded as UTF-8.** Done: see commit
   "Decode UTF-8 collations as UTF-8". Today they decode as
   Windows-1252 mojibake with no error. Live test on SQL Server 2019+.
3. [x] **DONE_COUNT mask + #160 `rows_affected` extra entries + #371 trace
   text.** Done: see commit "Count only DONE tokens that carry a row count". All three are in the same two files (`token_done.rs`,
   `result.rs`), so land them as one change. List the change in
   `rows_affected().len()` under CHANGELOG "Changed".
4. [x] **#125 — `i64` widening from `I32`/`I16`/`U8`.** Done: `430e3ed`.
5. [x] **#175 — remove `trust_cert()` from `examples/aad-auth.rs`.** Done:
   `424f2ce`.
6. [x] **#471 — `trust_cert_ca_only` on native-tls and vendored-openssl,
   plus an in-memory bundle-only variant.** Done: see commit "Pin CA trust
   on every TLS backend". Brings all three backends into
   line with
   [`spec/tls-trust-configuration`](spec/tls-trust-configuration/index.md).
7. [x] **`flush_stream` hardening** (tasks.md #460/#469 entry). Done: see
   commit "Harden the post-cancel drain":
   - seed the DONE_ATTN tail from `buf` before truncating it;
   - return an error when the transport closes before the ack;
   - put a deadline on the drain.

   Add a server-free mock test of the two-message drain.
8. [x] **Windows gssapi-without-winauth** (tasks.md #474 entry). Done: see
   commit "Reject integrated security on Windows without winauth":
   - narrow the over-broad cfg gates that cause 5 `dead_code` warnings;
   - make `IntegratedSecurity=true` an error, not a silent fallback to SQL
     auth.

   Add that feature combination to the clippy matrix.
9. [x] **#198 — `Client::is_broken()`.** Done: see commit "Add
   Client::is_broken for connection pools".
10. [x] *(optional)* Client-side check that a raw `Numeric` has at most 38
    digits (issues.md #477 note). Done: see commit "Reject Numeric values
    over 38 digits before sending".
11. [x] **Short-lived test certificates**, so native-tls tests run on macOS
    (issues.md, found 2026-11-29). Done: see commit "Issue the TLS test
    certificates for 397 days". Renew by 2027-11-14, when `customCA.crt`
    expires (see `docker/certs/README.md`). The older macOS native-tls
    failure against SQL Server was a separate handshake framing bug.
    Done: `49fdabc`, verified live on macOS.
12. [x] **Investigate the vendored-openssl `custom-cert` flake** (issues.md,
    found 2026-11-29). Investigated: an Azure SQL Edge bug, triggered by the
    TLS alert OpenSSL sends when the test rejects the certificate. Fixed by
    moving that rejection test to local TLS servers (option a): see commit
    "Test default-trust rejection against local TLS servers".

### 3.2 — new additive APIs

1. [x] **#475 — opt-in UTF8_SUPPORT.** Needs #473. Its single FeatureExt
   writer is the base #472 builds on later. Done: see commit "Add opt-in
   UTF8_SUPPORT". Verified live on Azure SQL Edge (2019 engine).
2. [x] **#468 — `Client::simple_batch` / `BatchStream`**, with the changes
   listed in tasks.md. `BatchItem` is `#[non_exhaustive]` from the start.
   Done: see commit "Add Client::simple_batch".
3. [x] **#479 — raw query-result streaming** (`copy_raw_into`). This is the
   fix for #476 corruption that requires no breaking change. Done: see
   commit "Add QueryStream::copy_raw_into".
4. [x] **#463, redesigned — custom rustls verifier / provider / client-cert
   resolver.** It must meet
   [`spec/tls-trust-configuration`](spec/tls-trust-configuration/index.md):
   mutually exclusive with the `trust_*` setters, and the crate keeps
   control of TLS versions and ALPN. Done: see commit "Add caller-supplied
   rustls verifier, resolver and provider".
5. [x] **#458 SPN override — `Config::service_principal_name`.** API only,
   with no connection-string key. Done: see commit "Add
   Config::service_principal_name". Not verified against a KDC.

### 3.3 — Windows authentication

1. [x] **#465 — SSPI Negotiate over `windows-sys`.** Built: see commit
   "Replace winauth with SSPI Negotiate". Compile-checked for Windows here;
   runtime verification is CI's Windows job, which runs on pull requests
   only. Fix the five FFI
   defects listed in tasks.md first. It replaces `winauth` 0.0.5. It needs
   a Windows machine or CI to verify; it can't be verified on this macOS
   host. CHANGELOG "Changed": a misregistered SPN now fails instead of
   falling back to NTLM. **Decided 2026-11-29: a bug fix, not breaking**,
   so it stays in 3.3 and the CHANGELOG lists it under "Fixed".

## 4.0 — the next breaking window

Group these so users take one migration, not several.

1. [x] **Mark the growing public enums `#[non_exhaustive]`:** `QueryItem`,
   `ColumnType`, `TypeInfo`. This is required by
   [`spec/public-enum-evolution`](spec/public-enum-evolution/index.md), and
   it is what lets the items below, and later ones, land without another
   major release.
   **Done** on branch `release/4.0`, which holds the 4.0 work so the 3.x
   branch stays releasable. `AuthMethod`, `EncryptionLevel` and `Error`
   are included too, so users take one migration.
2. [x] **Strict UTF-16 decoding by default** (issues.md #476 b).
   **Decided 2026-11-29: yes.** Port upstream #451's opt-in so lossy
   decoding becomes the explicit choice. Silent U+FFFD substitution conflicts with
   this fork's no-silent-wrong-answer stance (the RCA spec's RCA-P-2,
   applied to text). **Done** on `release/4.0` as
   `Config::lossy_utf16_decoding`, verified live.
3. [x] **#461, redesigned — `ColumnData::Money` exact variant.** **Done**
   on `release/4.0`, verified live (`tests/money.rs`).
4. [x] **#472 — SQL Server 2025 `json` and `vector`.** It needs #475 in
   place and a runnable 2025 image (17.0 CU11+). Fix the RCA defects
   listed in tasks.md. Done: see commit "feat(types): add SQL Server
   2025 json and vector (upstream #472)". Verified live on SQL Server 2025
   CU11 (17.0.5065.9).
5. [x] **#476 proposal B — `QueryStream::copy_utf8_into`** (issues.md
   review of 2026-12-08). Additive, so it could go in a 3.x minor; it lands
   here because it builds on 4.0's strict UTF-16 default. Verified live on
   SQL Server 2022 and 2025 CU11.

## After 4.0.2

1. [x] **#305 — reject encryption requests without a TLS backend** before
   sending PRELOGIN. Done: `bad863b`, tested with a recording transport
   and the plaintext suite on SQL Server 2022.
2. [x] **#481 — distinguish nullable smallmoney from money.** Done:
   `a53723d`, verified with decoder tests and live on SQL Server 2022
   and 2025 CU11.
3. [x] **Fresh dependency resolution.** Done: `cfc9328` and `002223e`.
   Restored test builds and checked the refreshed graph with cargo-deny.
4. [x] **#456 / #457 — allow applications to supply the rustls provider.**
   Added `rustls-no-provider`, keeping `rustls` (`aws-lc-rs` +
   `prefer-post-quantum`) and backend priority intact. Done: see commit
   "feat(tls): add provider-neutral rustls-no-provider feature (upstream
   #456, #457)". Verified via `cargo tree` (zero crypto backends),
   `tests/rustls-provider` contracts (`default`, `aws-lc`, `ring`,
   `legacy-rustls`), MSRV 1.99, `cargo deny check`, and live SQL Server
   2022 CU27 (`16.0.4315.2`) and SQL Server 2025 CU11 (`17.0.5065.9`,
   2026-12-20: `default` 2/2, `aws-lc` 3/3, `ring` 3/3, `legacy-rustls`
   1/1).
   - [x] Verify provider precedence through the driver. Done: `2b866f5`.

## After 4.1.0: audit of 2026-12-22

From [`docs/audits/2026-12-22.md`](../docs/audits/2026-12-22.md). Fixed and
listed under "Unreleased" in the CHANGELOG: A-1 to A-6 and A-8 to A-10, except
as noted here.

- [x] **A-7, coverage to 99%.** Done: verified in `Cargo tests` run
  `51933362728` (`4ce0e50`) — SQL Server 2022 reached 8,692/8,770 production
  lines (99.11%) and 1,182/1,190 functions (99.33%); SQL Server 2025 CU11
  (`MSSQL_REQUIRE_NATIVE_TYPES=1`) reached 8,693/8,770 production lines
  (99.12%) and 1,182/1,190 functions (99.33%).
- [x] **A-8, scheduled `Strict` and fuzz runs.** Done in `3337392`.
  SQL Server 2025 uses a separate TLS configuration and a localhost leaf
  for live Strict checks. The security workflow already runs `token_stream`
  fuzzing on PRs, pushes to main and its weekly schedule.
- [x] **A-11, integrated security without a backend.** Done in `4f76c86`
  for 5.0 (C-4). ADO.NET and JDBC now reject the request. SQL logins
  must omit the setting or set it to false. Verified on Unix.
- [ ] **A-11, empty SSPI reply.** The Unix Kerberos path never sends one.
  Changing it needs a KDC to verify.

## Next breaking window

- [x] **C-6, exact integer conversions in 5.0.** Done in `8f21e5b`.
  Use `i128::try_from(n)?` or `u128::try_from(n)?` for a `Numeric`.
  See the [migration notes](CHANGELOG.md#version-500) for explicit truncation.
- [x] **A-6, unknown ADO.NET keywords.** Retain compatibility in 5.0.
  Done in `34bd0df`. Warn by count only and validate recognized settings.
- [x] **#464 — update sspi.** Done in `d0139f7` for 5.0 alongside the
  public `bigdecimal` 0.3 → 0.4 transition.

## After 5.0.0

- [x] **#484 / #477, maximum decimal precision.** Done in `18e0798` and
  `995c729`. The RPC fix was already present. Verified the exact header,
  rejected oversized coefficients on decode and exercised bulk and TVP limits
  on SQL Server 2022 and 2025 CU11.
- [x] **C-7 follow-up, reject oversized lengths at the header.** Done in
  `7b507e2`. Verified short and PLP framing offline and readback on both servers.
- [x] **BULK-7, finite float extremes and money rounding ties.** Done in
  `37d486e`. Verified through bulk inserts and table-valued parameters on
  SQL Server 2022 and 2025 CU11.
- [x] **BULK-7, integer narrowing and temporal ranges.** Done in
  `3431bb6`. Verified nullable and required columns through bulk insert
  and table-valued parameters on SQL Server 2022 and 2025 CU11.
- [x] **SS25-6, test login readiness.** Done in `fa2d276`. Reproduced
  a login failure after the log message on SQL Server 2022. Verified
  fresh startup and reuse, and simulated retries in the CI wait loops.
- [x] **BULK-7, raw money and floating-point inputs.** Done in
  `9787d82`. Verified both money widths and exact counts on SQL Server 2022.
- [x] **BULK-7, text, binary, bit and GUIDs.** Done in `9f6361d`.
  Verified padding, overlength rejection, MAX framing and exact readback
  on SQL Server 2022.
- [x] **BULK-7 and BULK-10, `sql_variant` base types.** Done in
  `6c703bd`. Reproduced silent NULL encoding for a vector. Verified
  rejection and readback of supported types on SQL Server 2022.
- [x] **BULK-7 and BULK-11, large objects.** Done in `94a0017`. Fixed
  bulk XML metadata, empty XML framing and legacy LOB columns in TVPs.
  Verified the [live boundary matrix](spec/bulk-insert-encoding/index.md)
  on SQL Server 2022 with both nullabilities.
- [x] **BULK-7, SQL Server 2025 types.** Done in `64dd853`. Verified
  large JSON documents and 1,998-element vectors in nullable and required
  bulk and TVP columns on SQL Server 2025 CU11 with all eight combinations
  of UTF-8, JSON and vector support.
- [x] **RCA-IN-6, `sql_variant` lengths.** Done in `e214a45`. Checked
  the column and base type limits before reading values. Verified empty,
  padded and full-width strings and binary data on SQL Server 2022.
- [x] **Nullable `smalldatetime`.** Done in `ae0c7d9`. Verified the same
  typed null in ROW and NBCROW and distinct public column types for
  nullable `datetime` and `smalldatetime` on SQL Server 2022.
- [x] **RCA-IN-6, scalar metadata and row widths.** Done in `49da07c`.
  Checked all 256 possible width and scale bytes offline and verified
  valid results with the SQL Server 2022 suite.
- [x] **RCA-IN-6, legacy large objects.** Done in `742132c`. Checked
  `text`, `ntext` and `image` lengths before reading the payload. Verified
  multi-packet copies and bulk and TVP readback on SQL Server 2022.
- [x] **RCA-IN-6, decimal storage widths.** Done in `5b603eb`. Tested
  all width bytes offline and precision boundaries from 1 through 38
  on SQL Server 2022, including null and full-scale values.
- [x] **RCA-IN-6, UTF-16 framing.** Done in `d4b19eb`. Verified raw and
  decoded reads reject incomplete units and accept units spanning chunks.
  The live raw-copy suite passed on SQL Server 2022.
- [x] **#275 follow-up, stored procedure outputs.** Done in `d23717d`
  and `e64afee`. Distinguish names with multiple leading at signs and
  preserve large strings, binary data, fractional seconds and decimal
  precision. Verified on SQL Server 2022 with and without TDS 7.3 types.
- [x] **COV-3, legacy text decoding.** Done in `dae2311`. Covered
  missing collation metadata and verified distinct `text` and `ntext`
  decoding. The SQL Server 2022 production coverage gate passed.
- [x] **#367 follow-up, VARCHAR query parameters.** Done in `2132ee2`.
  Preserve the database code page across login, `USE` and reset. Verified
  typed nulls, Windows-1251, Windows-1252 and UTF-8 on SQL Server 2022.
  Checked malformed collation lengths offline in both ENVCHANGE fields.
- [x] **BULK-7 and #367, legacy Chinese and Japanese code pages.** Done
  in `322ec11` and `8564111`. Verified all CP936 character mappings and
  rejection of three CP932 substitutions on SQL Server 2022. Both bulk
  and table-valued sends accepted valid rows after the rejected inputs.
- [x] **BULK-7 and #367, CP932 private-use characters.** Done in
  `b3956fd`. Verified all 9,800 assigned byte sequences against SQL
  Server 2022 and checked the 9,402 distinct characters offline.
- [x] **BULK-7 and #367, Korean CP949 and Traditional Chinese CP950.**
  Done in `06a2bf4`. Compared all assigned sequences with SQL Server
  2022 and verified bulk and table-valued writes after invalid inputs.
- [x] **BULK-7 and #367, single-byte Windows private-use characters.**
  Done in `286613b`. Verified all 256 bytes on each of 12 single-byte
  code pages against SQL Server 2022, including the 23 private-use
  characters on CP874, CP1253, CP1255 and CP1257.
- [x] **BULK-7 and #475, UTF-8 byte limits.** Done in `d0a6bc5` and
  2026-12-29 follow-up (4-part table names, read-only computed columns,
  offline unit tests). Verified local rejection and readback for nullable
  and required `char(4)`, `varchar(4)` and `varchar(4001)` in bulk inserts
  and table-valued parameters with UTF8_SUPPORT on and off on SQL Server
  2022 (`16.0.4335.5`) and SQL Server 2025 CU11 (`17.0.5065.9`).
- [x] **BULK-7 and BULK-11 completion.** Verified schema-typed
  `xml(schema_collection)`, all 7 remaining single-byte code pages,
  numeric rescaling, `rust_decimal`/`bigdecimal` and `time`/`jiff`
  adapters, and explicit `NULL` round-trips in bulk insert and TVP on
  SQL Server 2022 (`16.0.4335.5`) and SQL Server 2025 CU11 (`17.0.5065.9`).
- [x] **#485, truncated surrogate pairs in `ERROR` and `INFO` (`PRINT`)
  messages.** Decoded `TokenError`/`TokenInfo` messages lossily via
  `TokenBody::us_varchar_lossy`. Verified offline and live on SQL Server
  2022 (`16.0.4335.5`) and SQL Server 2025 CU11 (`17.0.5065.9`).

## Waiting on a condition (re-check each pass)

| Item | Moves to Build when |
| --- | --- |
| #458 external-auth trait | #465's internal SSPI loop has landed **and** someone asks for a pluggable provider |
| #483 caller-supplied Kerberos token | a KDC and domain-joined SQL Server are available to verify the exchange, including the server's final response |
| #30 prepared statements | someone shows a workload where `sp_executesql` plan reuse falls short |
| #54 Always Encrypted | a funded design, an external crypto review, and Microsoft test vectors exist |
| #169 owned `FromSql` | revisit as `Row::take` only if asked again |
| #175 in-driver AAD token acquisition | a FEDAUTHINFO decoder can be written to the checked-arithmetic spec, and someone asks |

## Environment gaps that block verification

These block live verification, not the code. An item may land with
inspection-only verification **only** if the entry says so explicitly.

- ~~**SQL Server 2025 on this arm64 host.**~~ Resolved 2026-12-08: the
  Linux image still won't run here, but SQL Server 2025 CU11 for Windows
  runs in a QEMU VM (`bin/install-windows-server-2025-…-qemu.sh`), with a
  certificate from the repo's test CA. #472 and live Strict + TLS 1.3
  were verified against it; see
  [`spec/sql-server-2025-testing`](spec/sql-server-2025-testing/index.md).
- **Windows target / Windows host.** Needed for #465. CI's Windows lane
  covers NTLM-in-SPNEGO only.
- **Kerberos KDC and a domain-joined SQL Server.** Needed for #458's SPN
  override and #465's Kerberos path. Nothing available covers this today.
- **Entra ID (Azure AD) server.** Needed for FedAuth combined with
  UTF8_SUPPORT (#475), which otherwise gets byte-level tests only.
