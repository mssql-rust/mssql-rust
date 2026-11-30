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

use mssql::{Config, EncryptionLevel};
use std::{io::Read, net::TcpListener, sync::mpsc, thread, time::Duration};
use tokio_util::compat::TokioAsyncWriteCompatExt;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docker/certs/mtls");
const OTHER_CA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docker/certs/customCA.crt");

/// Held by every test that depends on the system roots, because
/// `pinning_ignores_system_trusted_roots` changes them for the whole process
/// (through `SSL_CERT_FILE`) while it runs.
static SYSTEM_ROOTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The server side of one handshake, with the active backend's own library.
/// Reports whether the handshake succeeded.
fn serve_once() -> (u16, mpsc::Receiver<Result<(), String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (sock, _) = listener.accept().unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = tx.send(accept(sock));
    });
    (port, rx)
}

#[cfg(feature = "vendored-openssl")]
fn accept(sock: std::net::TcpStream) -> Result<(), String> {
    let p12 = std::fs::read(format!("{DIR}/server.p12")).unwrap();
    let identity = opentls::Identity::from_pkcs12(&p12, "test-password").unwrap();
    let acceptor = opentls::sync_io::TlsAcceptor::new(identity).unwrap();
    let mut tls = acceptor.accept(sock).map_err(|e| format!("{e:?}"))?;
    // The client's next bytes are its PRELOGIN, inside TLS.
    let _ = tls.read(&mut [0u8; 1]);
    Ok(())
}

#[cfg(not(feature = "vendored-openssl"))]
fn accept(sock: std::net::TcpStream) -> Result<(), String> {
    let cert = std::fs::read(format!("{DIR}/server.pem")).unwrap();
    let key = std::fs::read(format!("{DIR}/server.key")).unwrap();
    let identity = native_tls_crate::Identity::from_pkcs8(&cert, &key).unwrap();
    let acceptor = native_tls_crate::TlsAcceptor::new(identity).unwrap();
    let mut tls = acceptor.accept(sock).map_err(|e| format!("{e:?}"))?;
    let _ = tls.read(&mut [0u8; 1]);
    Ok(())
}

/// Connects with `trust` configured and returns what the server saw, plus
/// the client's own error (it always fails: the server isn't SQL Server).
async fn handshake_with(trust: impl FnOnce(&mut Config)) -> (Result<(), String>, String) {
    let (port, seen) = serve_once();
    let mut config = Config::new();
    config.host("localhost");
    config.port(port);
    config.encryption(EncryptionLevel::Strict);
    config.handshake_timeout(Some(Duration::from_secs(5)));
    trust(&mut config);
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let client = match mssql::Client::connect(config, tcp.compat_write()).await {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    };
    let server = seen
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| Err("no handshake".into()));
    (server, client)
}

/// Whether the client rejected the server's certificate. OpenSSL and
/// Security.framework check the chain during the handshake, so the server
/// sees it fail. Windows SChannel finishes the handshake first and rejects
/// the chain afterwards, so there only the client's error shows it.
fn rejected(seen: &Result<(), String>, client: &str) -> bool {
    seen.is_err() || (cfg!(windows) && client.contains("certificate"))
}

fn ca_pem() -> Vec<u8> {
    std::fs::read(format!("{DIR}/ca.pem")).unwrap()
}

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
    let _roots = SYSTEM_ROOTS.lock().await;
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

/// The test that proves the system roots are dropped. OpenSSL loads its
/// default ("system") roots from `SSL_CERT_FILE`, so pointing that at the
/// test CA makes the server system-trusted. Then:
/// - default trust accepts it (the setup works);
/// - additive `trust_cert_ca` with an unrelated CA still accepts it;
/// - pinned `trust_cert_ca_only` with that unrelated CA rejects it.
///
/// OpenSSL-based backends only: vendored-openssl, and native-tls where it
/// uses OpenSSL (not macOS Security.framework or Windows SChannel, which
/// ignore `SSL_CERT_FILE`).
#[cfg(any(
    feature = "vendored-openssl",
    not(any(target_vendor = "apple", target_os = "windows"))
))]
#[tokio::test]
async fn pinning_ignores_system_trusted_roots() {
    // A process-wide change: tests that depend on the system roots hold the
    // same lock, and the variable is removed again before it is released.
    let _roots = SYSTEM_ROOTS.lock().await;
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
