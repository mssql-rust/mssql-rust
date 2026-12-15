//! `trust_cert_ca_only` drops the system roots, on the OpenSSL-based
//! backends. See `tls_trust_native.rs` for the setup.
//!
//! A test binary of its own, so a process of its own: setting
//! `SSL_CERT_FILE` changes the system roots for the whole process, and
//! native-tls reads them once per process and keeps them. In the same
//! binary as `default_trust_rejects_a_private_ca`, this test made that one
//! trust the test CA whenever it ran first.
//!
//! OpenSSL-based backends on Unix only: vendored-openssl, and native-tls
//! where it uses OpenSSL. macOS Security.framework and Windows SChannel
//! ignore `SSL_CERT_FILE`, and vendored OpenSSL on Windows doesn't take
//! its default roots from it either.
#![cfg(all(
    not(feature = "rustls-no-provider"),
    unix,
    any(
        feature = "vendored-openssl",
        all(feature = "native-tls", not(target_vendor = "apple"))
    )
))]

#[path = "support/tls_trust_native.rs"]
mod support;

use support::*;

/// The test that proves the system roots are dropped. OpenSSL loads its
/// default ("system") roots from `SSL_CERT_FILE`, so pointing that at the
/// test CA makes the server system-trusted. Then:
/// - default trust accepts it (the setup works);
/// - additive `trust_cert_ca` with an unrelated CA still accepts it;
/// - pinned `trust_cert_ca_only` with that unrelated CA rejects it.
///
#[tokio::test]
async fn pinning_ignores_system_trusted_roots() {
    std::env::set_var("SSL_CERT_FILE", format!("{DIR}/ca.pem"));

    let (seen, client) = handshake_with(|_| {}).await;
    assert_eq!(seen, Ok(()), "default trust with SSL_CERT_FILE: {client}");
    let (seen, client) = handshake_with(|c| c.trust_cert_ca(OTHER_CA)).await;
    assert_eq!(seen, Ok(()), "additive trust keeps system roots: {client}");
    let (seen, client) = handshake_with(|c| c.trust_cert_ca_only(OTHER_CA)).await;
    std::env::remove_var("SSL_CERT_FILE");
    assert!(
        rejected(&seen, &client),
        "pinned trust must drop system roots: {client}"
    );
}
