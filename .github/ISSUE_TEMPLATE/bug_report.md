---
name: Bug report
about: Something in the mssql crate doesn't work as documented
labels: bug
---

<!--
Security issues: please don't file them here. Report them privately, as
SECURITY.md describes.
-->

## What happened

<!-- What you did, what you expected, and what happened instead. Paste the
full error (and a backtrace or `RUST_LOG=mssql=debug` output if you have
one). -->

## Reproduction

<!-- The smallest code that shows the problem: ideally a `main.rs` or a test
against a fresh database, with the SQL to create any tables it needs. -->

```rust

```

## Environment

- `mssql` version:
- Feature flags (from `Cargo.toml`, including `default-features = false` if set):
- Async runtime (Tokio, async-std, smol) and its version:
- Rust version (`rustc --version`):
- Client OS and architecture:
- SQL Server version (`SELECT @@VERSION`), or Azure SQL / Azure SQL Edge:
- Authentication method (SQL login, Windows/Integrated, Azure AD):
- Encryption / TLS settings (for example `Encrypt=strict`, `TrustServerCertificate=true`):
