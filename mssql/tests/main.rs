//! The integration tests, as one test binary: one link step instead of one
//! per file, which is most of the build time of `cargo test`.
//!
//! Each file in `tests/` is a module here. Most need a live SQL Server
//! through `MSSQL_TEST_CONNECTION_STRING`; `serde`, `tls_local`,
//! `tls_trust_native` and `test_server_script` don't. Run one file's tests
//! with a filter, e.g. `cargo test --test main raw_copy::`.
//!
//! `tls_trust_native_system_roots.rs` stays a binary of its own: it sets
//! `SSL_CERT_FILE`, which changes trust for the whole process.

#[cfg(all(
    not(feature = "rustls-no-provider"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]
#[path = "support/tls_trust_native.rs"]
mod tls_trust_support;

// The local fixture uses SQL authentication. CI can select a different
// backend through MSSQL_TEST_CONNECTION_STRING.
const LOCAL_SQL_LOGIN: &str =
    "server=tcp:localhost,1433;user=SA;password=<YourStrong@Passw0rd>;TrustServerCertificate=true";

/// Says that a test returned early and checked nothing. libtest still counts
/// it as passed and captures `eprintln!`, so this writes to stderr directly,
/// where the line shows in every run's log.
fn skipped(reason: impl std::fmt::Display) {
    use std::io::Write;

    let thread = std::thread::current();
    let test = thread.name().unwrap_or("?");
    let _ = writeln!(std::io::stderr(), "SKIPPED {test}: {reason}");
}

mod attention;
mod batch;
mod bulk;
mod bulk_conversion;
mod call_procedure;
#[path = "custom-cert.rs"]
mod custom_cert;
mod deadlocks;
mod json_vector;
mod login_errors;
mod lossy_codepage;
mod money;
#[cfg(feature = "sql-browser-smol")]
#[path = "named-instance-smol.rs"]
mod named_instance_smol;
#[cfg(feature = "sql-browser-tokio")]
#[path = "named-instance-tokio.rs"]
mod named_instance_tokio;
mod poisoned;
mod query;
mod raw_copy;
mod reset;
mod rows_affected;
#[cfg(feature = "rustls")]
mod rustls_components;
#[cfg(feature = "serde")]
#[path = "serde.rs"]
mod serde_tests;
mod special_char_password;
mod strict;
mod test_server_script;
mod timeouts;
#[cfg(feature = "rustls")]
mod tls_local;
mod tls_trust_native;
mod transactions;
mod utf8_collation;
mod varchar_parameters;
mod windows_auth;
