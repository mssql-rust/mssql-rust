# Bulk insert encoding

How a Rust value becomes a column value in a bulk insert. SQL Server doesn't
reliably reject a badly encoded value: it can store a wrong one and report
success. The crate has to get this right on its own.

The key words MUST, MUST NOT, SHOULD and MAY follow RFC 2119 and RFC 8174.
Requirements are cited by ID (for example `BULK-1`).

## Requirements

- **BULK-1. Use the column's width.** An integer or float MUST be written in
  the width the column declares, never in the width of the Rust type.
- **BULK-2. Widen exactly or fail.** A narrower value MUST be converted with a
  checked, exact conversion that keeps its sign. A wider value MAY be accepted
  when it fits exactly. Any other value MUST return `Error::BulkInput` before
  its row is sent.
- **BULK-3. Nullability doesn't change conversion.** `NULL` and `NOT NULL`
  columns of the same type MUST accept the same values and store the same
  result.
- **BULK-4. Round time fractions.** This declares the rounding that
  [`RCA-P-2`](../../../spec/rust-checked-arithmetic/index.md) requires. A
  fraction finer than the column's scale MUST be rounded to nearest, as SQL
  Server's own conversion does, and carry into the next second or day. A carry
  past the type's range MUST be an error. Check that the input is valid
  for its source type before rounding and that the result fits its target
  type afterwards. In particular, a valid `datetime2` late on 1752-12-31
  can round into the first `datetime` tick on 1753-01-01.
- **BULK-5. Declare the real type.** The `INSERT BULK` column list MUST name
  the column's actual type, including `smalldatetime` as distinct from
  `datetime`.
- **BULK-6. Table-valued parameters.** BULK-1 to BULK-4 also apply to the
  columns of a table-valued parameter.
- **BULK-7. Tests.** Live tests MUST cover each supported pair of value type
  and column type, for both `NULL` and `NOT NULL`, with negative, boundary and
  out-of-range values, and MUST read the stored value back.
- **BULK-8. Fixed point.** After exact rescaling, the digits of a numeric
  or decimal value MUST fit the declared precision. Money is an i64 count
  of ten-thousandths (i32 for smallmoney). Numeric inputs round half away
  from zero to four places. Legacy f64 bindings MUST recover the same input
  from the scaled count. Above 2^53 scaled units only an exact multiple
  of one ten-thousandth is accepted. Reject non-finite values, overflow
  and precision loss before sending. Prefer Money or Numeric for new code.
- **BULK-9. Offset dates.** Both UTC and local dates MUST be within
  0001-01-01 through 9999-12-31 before and after rounding. Offsets are
  whole minutes in -840..=840. Return Error::BulkInput for violations.
  BULK-8 and BULK-9 also apply to table-valued parameters.
- **BULK-10. Preserve variant values.** In bulk inserts and table-valued
  parameters, only a null input MAY produce a null `sql_variant`. A
  non-null input without a supported variant base type, including a
  vector, MUST return `Error::Conversion` before the row is sent.
- **BULK-11. Large objects.** For `xml`, the bulk column list MUST
  declare `xml` and bulk COLMETADATA MUST describe the UTF-16 payload
  as `nvarchar(max)`. Empty XML MUST have just one PLP terminator.
  For `text`, `ntext` and `image`, a table-valued parameter MUST send
  `varchar(max)`, `nvarchar(max)` and `varbinary(max)`, respectively,
  preserving the character columns' collations. The bulk row's text
  pointer and timestamp MUST NOT appear in a table-valued parameter.

## Verification on 2026-12-29

On SQL Server 2022 (16.0.4335.5), the [code page tests](../../tests/bulk_conversion.rs)
checked BULK-7 for nullable and required `char`, `varchar`, `varchar(max)`
and `text`. Bulk inserts and table-valued parameters rejected character
substitutions in Japanese CP932 and unrepresentable text in Chinese CP936.
They then accepted valid rows on the same connection. The five-byte
CP936 case stored two Chinese characters and a one-byte euro sign.

The [parameter tests](../../tests/varchar_parameters.rs) compared all 130
single-byte and 23,940 double-byte CP936 characters with SQL Server's
`nvarchar` conversion. Rebinding that text reproduced the original bytes.
The CP932 test checked that U+00A5, U+203E and U+2212 fail to encode
while U+005C, U+007E and U+FF0D retain their values.

The exhaustive CP932 comparison decoded 9,800 assigned byte sequences
to 9,402 distinct characters. Rebinding the text matched SQL Server's
preferred encoding for each character, including the 398 alternate
sequences. The bulk and table-valued parameter tests covered all four
single-byte private-use characters, the first and last double-byte
private-use characters, and a standalone 0xA0 immediately after a
character whose second byte is also 0xA0.

The same tests compared all 17,366 assigned CP949 byte sequences and
19,850 assigned CP950 sequences with SQL Server. CP950 has 19,840
distinct characters. Rebinding the ten alternate sequences matched
SQL Server's preferred bytes. In particular, `仝` (U+4EDD) encoded as
`C969`. Web Big5 had produced `C6DF`, which SQL Server reads as U+F6EF.
Bulk and table-valued writes preserved the first and last double-byte
private-use characters in both code pages. After rejecting unmappable
characters, both paths stored and returned valid four-byte strings
in nullable and required `char`, `varchar`, `varchar(max)` and `text`.

On SQL Server 2022, the [bulk tests](../../tests/bulk.rs) compared all
256 bytes on each of the 12 single-byte code pages with the server's
`nvarchar` conversion. Tokio and smol both reproduced the original bytes
in `char`, `varchar`, `varchar(max)` and `text`. The parameter tests also
rebound every byte on CP874, CP1253, CP1255 and CP1257, including 23
private-use characters. For those four code pages, bulk and table-valued
parameters rejected an emoji and then preserved four-byte strings with
the first and last private-use characters in nullable and required columns.

The [UTF-8 tests](../../tests/utf8_collation.rs) checked BULK-7 on SQL
Server 2022 with UTF8_SUPPORT both on and off. Bulk inserts and
table-valued parameters rejected values one byte over the limit for
nullable and required `char(4)`, `varchar(4)` and `varchar(4001)`.
The last column appears as `nvarchar(max)` without UTF8_SUPPORT.
Both paths then returned exact-width values unchanged alongside two
emoji in `nvarchar(4)` and 8,004 bytes of UTF-8 in `varchar(max)`.

## Verification on 2026-12-28

On SQL Server 2025 CU11 (17.0.5065.9, Windows), the
[JSON and vector test](../../tests/json_vector.rs)
`json_and_vector_limits_in_bulk_and_tvp` checked both nullabilities
through both write paths for all eight combinations of UTF-8, JSON
and vector support. It read back documents larger than 8,000 bytes
in both encodings and vectors at the 1,998-element limit. With native
vector metadata, each path rejected a one-element vector in each
column and then accepted valid rows on the same connection.

On SQL Server 2022 CU28-GDR (16.0.4335.5), XML bulk metadata originally
failed with error 4816. The first `text` TVP row caused the following
required integer to arrive as NULL (515). After the BULK-11 fixes,
`xml_limits_in_bulk_and_tvp` and `legacy_lob_limits_in_bulk_and_tvp`
read back empty, non-ASCII and large values in nullable and required
columns. The tests include Cyrillic `text` with a non-default collation,
supplementary characters in `ntext`, and 65,536 bytes of `image`.
Four null large objects left the subsequent integer intact. An empty
XML parameter followed by another XML parameter round-tripped on both
Tokio and smol.

On SQL Server 2022 (16.0.4335.5) the driver originally accepted
day -53,691 for `datetime` and day 3,652,059 for `date` in bulk rows.
It also refused the last fraction of 1752 even when rounding into 1753.
The server's own conversion of `1752-12-31T23:59:59.9983334` gave
`1753-01-01T00:00:00`. One 100 ns tick earlier was out of range.

The integer and temporal tests in [bulk_conversion.rs](../../tests/bulk_conversion.rs)
exercise both nullable and required columns in bulk inserts and table-valued
parameters. They check integer widths, each legacy date type, `datetime2`
conversion to both legacy types, day and minute limits, midnight carries
and offsets of ±14 hours. Invalid rows are followed by valid rows and
exact readback on the same connection. These four tests passed
on SQL Server 2022 (16.0.4335.5) and SQL Server 2025 CU11 (17.0.5065.9).

On SQL Server 2022 (16.0.4335.5) and SQL Server 2025 CU11 (17.0.5065.9),
`numeric_limits_in_bulk_and_tvp` checked BULK-6 to BULK-8 for `Numeric`
with `decimal(38,38)` and `numeric(38,0)`. Both paths read back the exact
coefficient and scale for zero, ±1 and both 38-digit limits in nullable
and required columns. Both rejected ±10^38 in each column and accepted
the next valid rows.

On the same builds, `money_rounding_limits_in_bulk_and_tvp` checked
half-away-from-zero rounding, including carries past both endpoints of
`money` and `smallmoney`. `float_limits_in_bulk_and_tvp` checked finite
`f32` and `f64` extremes, exact widening and narrowing, and rejection of
inexact or out-of-range `real` values.

On SQL Server 2022 (16.0.4335.5), `money_input_limits_in_bulk_and_tvp`
also checked exact `Money` counts and legacy `f64` inputs for both widths.
It read back the endpoints, rejected out-of-range and inexact inputs,
and checked that non-finite values fail during parameter validation.

On the same 2022 build, both paths also read back the following values
in nullable and required columns.

- `char`, `varchar`, `nchar`, `nvarchar`, `binary` and `varbinary` at
  zero, one and two units of a two-unit limit. The tests check padding
  and reject three units. A euro sign takes one byte in Windows-1252
  and a supplementary character takes two UTF-16 code units.
- The three `MAX` types at 0, 8,000, 8,002 and 65,536 bytes.
- Both bit values, the smallest and largest GUID bit patterns and a
  GUID with distinct bytes.

The BULK-10 regression test reproduced a non-null vector encoded as the
four-byte null length. It checks that rejection writes no bytes and
that a null vector still encodes as a null variant. See
[sql_variant.rs](../../src/tds/codec/column_data/sql_variant.rs).

On SQL Server 2022 (16.0.4335.5), `variant_limits_in_bulk_and_tvp`
rejected a vector and oversized strings and binary values through both
paths. It then read back every supported base type in nullable and
required columns, including 8,000-byte strings and binary values.
BULK-7 remains partial for other type pairs.

## Verification on 2026-12-27

The earlier BULK-4 and BULK-6 assessment missed precision loss before
column conversion ([December 26 audit](../../../docs/audits/2026-12-26.md), C-3).
On SQL Server 2022 (16.0.4335.5), `adapter_nanoseconds_round_once_in_bulk_and_tvp`
read back 0 ns for 50 ns at scale 7 before the fix and 100 ns after.
It checks both adapters, both nullabilities and scales 6 and 7 through
bulk insert and table-valued parameters. At scale 6, 499 ns rounds to 0
and 500 ns to 1 microsecond.

## Verification on 2026-12-29

Verified on both SQL Server 2022 (16.0.4335.5) and SQL Server 2025 CU11
(17.0.5065.9) with `--features all`:

- `#475` UTF-8 bulk and TVP limits (`utf8_collation::`, including
  `utf8_limits_in_bulk_and_tvp` and `bulk_insert_skips_computed_utf8_columns`)
  and native SQL Server 2025 types (`json_vector::` with
  `MSSQL_REQUIRE_NATIVE_TYPES=1`) passed on 2025 CU11 with `UTF8_SUPPORT`
  both on and off.
- `BULK-11` schema-typed `xml(schema_collection)` (`schema_typed_xml_in_bulk_and_tvp`)
  round-tripped `NULL`, Unicode/surrogate pairs, and multi-chunk (> 8 KB)
  XML values through both bulk insert and table-valued parameters on
  2022 and 2025 CU11.
- `BULK-7` remaining type pairs passed through both bulk insert and
  table-valued parameters on 2022 and 2025 CU11:
  - all 7 remaining single-byte code pages (CP437, CP850, CP1250,
    CP1251, CP1254, CP1256, CP1258) across `char(4)`, `varchar(4)`,
    `varchar(max)` and `text` (`remaining_single_byte_code_pages_in_bulk_and_tvp`);
  - numeric rescaling (`decimal(5,2)`, `numeric(4,1)`), rejecting lossy
    narrowing and post-rescaling precision overflow
    (`numeric_rescaling_limits_in_bulk_and_tvp`);
  - `rust_decimal` and `bigdecimal` adapters (`decimal_and_bigdecimal_adapters_in_bulk_and_tvp`);
  - `time` and `jiff` temporal adapters across `date`, `time`,
    `datetime2`, `datetimeoffset`, `datetime` and `smalldatetime`
    (`temporal_adapters_in_bulk_and_tvp`);
  - explicit `NULL` round-trips across all nullable column types
    (`explicit_null_round_trip_in_bulk_and_tvp`).

## Conformance on 2026-12-29

- BULK-1 to BULK-6, BULK-8 to BULK-11: conform. The conversions are in
  `src/tds/codec/column_data/column_type.rs`.
- BULK-7: **conforms.** `tests/bulk_conversion.rs`, `tests/utf8_collation.rs`,
  and `tests/json_vector.rs` cover all supported SQL Server column types,
  code pages, and Rust adapters (including `rust_decimal`, `bigdecimal`,
  `time`, and `jiff`) across bulk insert and table-valued parameters on
  SQL Server 2022 (16.0.4335.5) and SQL Server 2025 CU11 (17.0.5065.9).

Evidence: [audit of 2026-12-22](../../../docs/audits/2026-12-22.md), A-2 to
A-4.
