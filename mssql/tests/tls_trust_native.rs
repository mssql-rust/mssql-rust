//! `trust_cert_ca*` on the native-tls and vendored-openssl backends, against
//! a local TLS server that speaks no TDS. TDS 8.0 Strict encryption does the
//! TLS handshake directly on the TCP stream, so any TLS server works.
//!
//! The server's certificate is signed by the throwaway test CA in
//! docker/certs/mtls/, which no system trust store contains. Upstream
//! Tiberius issue #471: before this, `trust_cert_ca_only` existed for rustls
//! only, and these backends always trusted the system roots as well.
//! (rustls is covered by tests/tls_local.rs.)
#![cfg(all(
    not(feature = "rustls"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]

#[path = "support/tls_trust_native.rs"]
mod support;

use support::*;

// macOS rejects TLS server certificates valid for more than about a year
// ("The validity period in the certificate exceeds the maximum allowed"),
// before trust is even checked. docker/certs/mtls/generate.sh issues them
// for 397 days; rerun it when they expire.
#[tokio::test]
async fn every_ca_setting_accepts_the_server_signed_by_that_ca() {
    let (seen, _) = handshake_with(|c| c.trust_cert_ca(format!("{DIR}/ca.pem"))).await;
    assert_eq!(seen, Ok(()), "trust_cert_ca");
    let (seen, _) = handshake_with(|c| c.trust_cert_ca_bundle(ca_pem())).await;
    assert_eq!(seen, Ok(()), "trust_cert_ca_bundle");
    let (seen, _) = handshake_with(|c| c.trust_cert_ca_only(format!("{DIR}/ca.pem"))).await;
    assert_eq!(seen, Ok(()), "trust_cert_ca_only");
    let (seen, _) = handshake_with(|c| c.trust_cert_ca_bundle_only(ca_pem())).await;
    assert_eq!(seen, Ok(()), "trust_cert_ca_bundle_only");
}

/// With no trust setting, a certificate from a CA outside the system roots
/// is rejected.
///
/// This was `custom-cert.rs`'s `without_ca` test, run against the Azure SQL
/// Edge test server. When OpenSSL rejects a certificate it sends a TLS
/// alert, and Edge then drops other clients' logins, so that test made the
/// rest of `custom-cert.rs` flaky over vendored-openssl (issues.md).
#[tokio::test]
async fn default_trust_rejects_a_private_ca() {
    let (seen, client) = handshake_with(|_| {}).await;
    assert!(
        rejected(&seen, &client),
        "default trust: {seen:?} / {client}"
    );
    assert!(!client.is_empty(), "the client reports the rejection");
}

#[tokio::test]
async fn pinning_to_a_different_ca_rejects_the_server() {
    let (seen, client) = handshake_with(|c| c.trust_cert_ca_only(OTHER_CA)).await;
    assert!(
        rejected(&seen, &client),
        "trust_cert_ca_only: {seen:?} / {client}"
    );
    let other = std::fs::read(OTHER_CA).unwrap();
    let (seen, client) = handshake_with(|c| c.trust_cert_ca_bundle_only(other)).await;
    assert!(
        rejected(&seen, &client),
        "trust_cert_ca_bundle_only: {seen:?} / {client}"
    );
}

#[tokio::test]
async fn an_empty_pinned_bundle_is_an_error_not_an_empty_trust_set() {
    let (_, client) = handshake_with(|c| c.trust_cert_ca_bundle_only(Vec::new())).await;
    assert!(client.contains("contains no certificates"), "{client}");
}
