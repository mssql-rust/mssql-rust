# Public enum evolution

How the `mssql` crate's public enums may change without surprising
downstream code. TDS and SQL Server keep adding types, tokens and options
(SQL Server 2025 added `json` and `vector`). Every exhaustive public enum
that mirrors the protocol therefore turns a routine protocol addition into
a major release.

The key words MUST, MUST NOT, SHOULD and MAY follow RFC 2119 and RFC 8174.
Requirements are cited by ID (for example `ENUM-2`).

## Requirements

- **ENUM-1. Protocol-mirroring enums are non-exhaustive.** A public enum
  whose variants follow the protocol, the server's type system, or a
  growing stream of result items MUST be `#[non_exhaustive]`. That covers
  data types, column types, type info, stream items, batch items, DONE
  status and auth methods. A new enum of this kind MUST be
  `#[non_exhaustive]` from its first release.
- **ENUM-2. Making an enum non-exhaustive is itself breaking.** It MUST
  happen only in a major release, and the CHANGELOG MUST list it under
  "Changed (breaking)" with the migration (add a wildcard arm).
- **ENUM-3. Adding a variant to an exhaustive public enum is breaking.**
  It MUST wait for a major release. Adding a variant to a
  `#[non_exhaustive]` enum is a minor change, but the CHANGELOG MUST still
  say what code that falls through to the wildcard arm will now see.
- **ENUM-4. Struct-like payloads.** A variant payload that may grow (for
  example DONE status bits next to a row count) SHOULD be a
  `#[non_exhaustive]` struct with accessors, not a bare tuple.
- **ENUM-5. Crate-internal enums are exempt.** Enums not reachable from the
  public API (`ReceivedToken`, anything under the private `tds` module that
  isn't re-exported) may change freely.
- **ENUM-6. Fieldless value-set enums may stay exhaustive** when the set is
  closed by definition and callers are expected to match on it in full.
  Record that decision in the enum's doc comment. An enum the protocol has
  already extended once is not closed: `EncryptionLevel` gained `Strict`
  with TDS 8.0.

## Conformance on 2026-11-30

- Conforms: `ColumnData` (`#[non_exhaustive]` since 3.0.0), and
  `BatchItem` (`#[non_exhaustive]` from its first release, upstream #468).
- Conforms from 4.0 (`release/4.0`): `QueryItem`, `ColumnType`,
  `TypeInfo`, `AuthMethod` (whose variants already depend on enabled
  features), `EncryptionLevel` and `Error`.
- Exhaustive on purpose under ENUM-6, recorded in their doc comments:
  `SortOrder`, `TypeLength` and `IsolationLevel`.
- Not applicable: `SqlBulkCopyOption` and `ColumnFlag` are bit flags used
  through `BitFlags`, not matched. `DoneStatus`, `FixedLenType` and
  `VarLenType` are not re-exported, so code outside the crate cannot name
  them (the latter two appear only as `TypeInfo` payloads).
