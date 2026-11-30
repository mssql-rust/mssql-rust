//! Shared by `tls_trust_native.rs` and `tls_trust_native_system_roots.rs`:
//! a local TLS server that speaks no TDS, and a client handshake against it.
#![allow(dead_code)]

use mssql::{Config, EncryptionLevel};
use std::{io::Read, net::TcpListener, sync::mpsc, thread, time::Duration};
use tokio_util::compat::TokioAsyncWriteCompatExt;

pub const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docker/certs/mtls");
pub const OTHER_CA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docker/certs/customCA.crt");

/// The server side of one handshake, with the active backend's own library.
/// Reports whether the handshake succeeded.
pub fn serve_once() -> (u16, mpsc::Receiver<Result<(), String>>) {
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
pub async fn handshake_with(trust: impl FnOnce(&mut Config)) -> (Result<(), String>, String) {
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
pub fn rejected(seen: &Result<(), String>, client: &str) -> bool {
    seen.is_err() || (cfg!(windows) && client.contains("certificate"))
}

pub fn ca_pem() -> Vec<u8> {
    std::fs::read(format!("{DIR}/ca.pem")).unwrap()
}
