//! TLS behaviour that SQL Server itself can't be configured to exercise here,
//! verified against a local rustls server. TDS 8.0 Strict encryption does
//! the TLS handshake directly on the TCP stream, so a plain TLS server can
//! check:
//!
//! - that the Strict handshake is raw TLS asking for the `tds/8.0` ALPN
//!   protocol, not TLS records framed in TDS PRELOGIN packets;
//! - client-certificate (mutual TLS) authentication, `Config::client_certificate`
//!   (ported from upstream Tiberius 4a212e7).
//!
//! Fixtures are throwaway, test-only certificates in docker/certs/mtls/ (the
//! CA key was deleted after signing).

use mssql::{Config, EncryptionLevel};
use std::{sync::Arc, time::Duration};
use tokio::{io::AsyncReadExt, net::TcpListener, sync::oneshot};
use tokio_rustls::rustls::{
    self,
    pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
    server::WebPkiClientVerifier,
    RootCertStore, ServerConfig,
};
use tokio_util::compat::TokioAsyncWriteCompatExt;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docker/certs/mtls");

#[derive(Debug)]
struct Seen {
    alpn: Option<Vec<u8>>,
    group: Option<rustls::NamedGroup>,
    client_cert: Option<CertificateDer<'static>>,
    handshake: Result<(), String>,
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

async fn serve_once(require_client_cert: bool) -> (u16, oneshot::Receiver<Seen>) {
    let chain: Vec<_> = CertificateDer::pem_file_iter(format!("{DIR}/server.pem"))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_file(format!("{DIR}/server.key")).unwrap();

    let builder = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap();
    let builder = if require_client_cert {
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_file(format!("{DIR}/ca.pem")).unwrap())
            .unwrap();
        let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
            .build()
            .unwrap();
        builder.with_client_cert_verifier(verifier)
    } else {
        builder.with_no_client_auth()
    };
    let mut server = builder.with_single_cert(chain, key).unwrap();
    server.alpn_protocols = vec![b"tds/8.0".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = oneshot::channel();

    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let seen = match acceptor.accept(sock).await {
            Ok(mut tls) => {
                let (_, conn) = tls.get_ref();
                let seen = Seen {
                    alpn: conn.alpn_protocol().map(<[u8]>::to_vec),
                    group: conn.negotiated_key_exchange_group().map(|g| g.name()),
                    client_cert: conn.peer_certificates().and_then(|c| c.first().cloned()),
                    handshake: Ok(()),
                };
                // The client's next bytes are its PRELOGIN, inside TLS.
                let mut byte = [0u8; 1];
                let _ = tokio::time::timeout(Duration::from_secs(2), tls.read(&mut byte)).await;
                seen
            }
            Err(e) => Seen {
                alpn: None,
                group: None,
                client_cert: None,
                handshake: Err(e.to_string()),
            },
        };
        let _ = tx.send(seen);
    });

    (port, rx)
}

async fn connect_strict(port: u16, client_cert: bool) -> mssql::Result<()> {
    let mut config = Config::new();
    config.host("localhost");
    config.port(port);
    config.encryption(EncryptionLevel::Strict);
    config.trust_cert_ca(format!("{DIR}/ca.pem"));
    config.handshake_timeout(Some(Duration::from_secs(5)));
    if client_cert {
        config.client_certificate(format!("{DIR}/client.pem"), format!("{DIR}/client.key"));
    }
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    // Our server isn't SQL Server, so this always fails after the
    // handshake; only what the server saw matters here.
    mssql::Client::connect(config, tcp.compat_write())
        .await
        .map(drop)
}

fn cn(cert: &CertificateDer<'_>) -> bool {
    cert.windows(b"mssql-test-client".len())
        .any(|w| w == b"mssql-test-client")
}

#[tokio::test]
async fn strict_handshake_is_raw_tls_with_tds8_alpn() {
    let (port, seen) = serve_once(false).await;
    let _ = connect_strict(port, false).await;
    let seen = seen.await.unwrap();
    assert_eq!(seen.handshake, Ok(()), "{seen:?}");
    assert_eq!(seen.alpn.as_deref(), Some(&b"tds/8.0"[..]));
    assert!(seen.client_cert.is_none());
}

/// With no provider installed by the application, the client's default
/// (aws-lc-rs) offers the post-quantum hybrid, and a server that supports it
/// picks it. Without rustls's `prefer-post-quantum` feature the hybrid is
/// offered last and the handshake silently settles on X25519; see
/// spec/post-quantum-cryptography.
#[tokio::test]
async fn default_provider_negotiates_the_post_quantum_hybrid() {
    use tracing::{span, Event, Metadata, Subscriber};

    #[derive(Default)]
    struct Metrics(std::sync::Mutex<Vec<(String, String)>>);

    impl Subscriber for Metrics {
        fn enabled(&self, meta: &Metadata<'_>) -> bool {
            meta.is_event()
        }
        fn event(&self, event: &Event<'_>) {
            if event
                .metadata()
                .fields()
                .field("monotonic_counter.mssql.tls.handshakes")
                .is_some()
            {
                // TLS lifecycle events are DEBUG (LOG-5).
                assert_eq!(*event.metadata().level(), tracing::Level::DEBUG);
                event.record(
                    &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                        if field.name() != "message" {
                            self.0
                                .lock()
                                .unwrap()
                                .push((field.name().to_owned(), format!("{value:?}")));
                        }
                    },
                );
            }
        }
        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            unreachable!()
        }
        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
        fn enter(&self, _: &span::Id) {}
        fn exit(&self, _: &span::Id) {}
    }

    let _silent = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let metrics = Arc::new(Metrics::default());
    let _guard = tracing::subscriber::set_default(metrics.clone());
    let (port, seen) = serve_once(false).await;
    let _ = connect_strict(port, false).await;
    let seen = seen.await.unwrap();
    assert_eq!(seen.handshake, Ok(()), "{seen:?}");
    assert_eq!(
        seen.group,
        Some(rustls::NamedGroup::X25519MLKEM768),
        "{seen:?}"
    );
    let fields = metrics.0.lock().unwrap();
    assert_eq!(fields.len(), 2);
    assert!(fields.contains(&("monotonic_counter.mssql.tls.handshakes".into(), "1".into())));
    assert!(fields.contains(&("tls.key_exchange_group".into(), format!("{:?}", seen.group))));
}

#[tokio::test]
async fn client_certificate_is_presented_for_mutual_tls() {
    let (port, seen) = serve_once(true).await;
    let _ = connect_strict(port, true).await;
    let seen = seen.await.unwrap();
    assert_eq!(seen.handshake, Ok(()), "{seen:?}");
    assert!(seen.client_cert.as_ref().is_some_and(|c| cn(c)), "{seen:?}");
}

#[tokio::test]
async fn a_server_requiring_a_client_certificate_rejects_its_absence() {
    let (port, seen) = serve_once(true).await;
    assert!(connect_strict(port, false).await.is_err());
    let seen = seen.await.unwrap();
    assert!(seen.handshake.is_err(), "{seen:?}");
}

#[tokio::test]
async fn unreadable_client_certificate_files_are_errors() {
    let mut config = Config::new();
    config.host("localhost");
    config.port(1);
    config.encryption(EncryptionLevel::Strict);
    config.client_certificate("/nonexistent/client.pem", "/nonexistent/client.key");
    let (port, _seen) = serve_once(false).await;
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let err = mssql::Client::connect(config, tcp.compat_write())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("client certificate"), "{err}");
}

// --- CA trust: trust_cert_ca adds to the system roots; trust_cert_ca_only
// pins to the given CA. The local server's certificate is signed by the
// test CA, which no system store contains.

enum Trust {
    Default,
    Ca(String),
    CaOnly(String),
    BundleOnly(Vec<u8>),
}

async fn handshake_with(trust: Trust) -> Seen {
    let (port, seen) = serve_once(false).await;
    let mut config = Config::new();
    config.host("localhost");
    config.port(port);
    config.encryption(EncryptionLevel::Strict);
    config.handshake_timeout(Some(Duration::from_secs(5)));
    match trust {
        Trust::Default => {}
        Trust::Ca(path) => config.trust_cert_ca(path),
        Trust::CaOnly(path) => config.trust_cert_ca_only(path),
        Trust::BundleOnly(bundle) => config.trust_cert_ca_bundle_only(bundle),
    }
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let _ = mssql::Client::connect(config, tcp.compat_write()).await;
    seen.await.unwrap()
}

#[tokio::test]
async fn trust_cert_ca_and_trust_cert_ca_only_accept_the_right_ca() {
    for trust in [
        Trust::Ca(format!("{DIR}/ca.pem")),
        Trust::CaOnly(format!("{DIR}/ca.pem")),
    ] {
        let seen = handshake_with(trust).await;
        assert_eq!(seen.handshake, Ok(()), "{seen:?}");
    }
}

#[tokio::test]
async fn every_certificate_in_a_ca_file_is_trusted() {
    // An unrelated CA first, then the right one. rustls used to reject any
    // file with more than one certificate.
    let unrelated = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/docker/certs/customCA.crt"
    ))
    .unwrap();
    let right = std::fs::read_to_string(format!("{DIR}/ca.pem")).unwrap();
    let path = std::env::temp_dir().join(format!("mssql-two-cas-{}.pem", std::process::id()));
    std::fs::write(&path, format!("{unrelated}\n{right}")).unwrap();

    let seen = handshake_with(Trust::Ca(path.display().to_string())).await;
    let _ = std::fs::remove_file(&path);
    assert_eq!(seen.handshake, Ok(()), "{seen:?}");
}

/// With no trust setting, a certificate from a CA outside the system roots
/// is rejected. This was `custom-cert.rs`'s `without_ca` test, run against
/// SQL Server; see `tls_trust_native.rs` for why it moved here.
#[tokio::test]
async fn default_trust_rejects_a_private_ca() {
    let seen = handshake_with(Trust::Default).await;
    assert!(seen.handshake.is_err(), "{seen:?}");
}

#[tokio::test]
async fn pinning_to_a_different_ca_rejects_the_server() {
    let other = concat!(env!("CARGO_MANIFEST_DIR"), "/docker/certs/customCA.crt");
    let seen = handshake_with(Trust::CaOnly(other.to_string())).await;
    assert!(seen.handshake.is_err(), "{seen:?}");
}

#[tokio::test]
async fn a_pinned_in_memory_bundle_accepts_only_its_own_ca() {
    let right = std::fs::read(format!("{DIR}/ca.pem")).unwrap();
    let seen = handshake_with(Trust::BundleOnly(right)).await;
    assert_eq!(seen.handshake, Ok(()), "{seen:?}");

    let other = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/docker/certs/customCA.crt"
    ))
    .unwrap();
    let seen = handshake_with(Trust::BundleOnly(other)).await;
    assert!(seen.handshake.is_err(), "{seen:?}");
}

// --- Caller-supplied rustls components (upstream #463, redesigned),
// through the public `mssql::rustls` re-export.

/// Always offers the test client certificate.
#[derive(Debug)]
struct FixedResolver(Arc<mssql::rustls::sign::CertifiedKey>);

impl mssql::rustls::client::ResolvesClientCert for FixedResolver {
    fn resolve(
        &self,
        _: &[&[u8]],
        _: &[mssql::rustls::SignatureScheme],
    ) -> Option<Arc<mssql::rustls::sign::CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }

    fn has_certs(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn a_callers_verifier_and_resolver_are_used_on_strict() {
    let chain: Vec<_> = CertificateDer::pem_file_iter(format!("{DIR}/client.pem"))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_file(format!("{DIR}/client.key")).unwrap();
    let certified = mssql::rustls::sign::CertifiedKey::from_der(chain, key, &provider()).unwrap();

    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_file(format!("{DIR}/ca.pem")).unwrap())
        .unwrap();
    let verifier = mssql::rustls::client::WebPkiServerVerifier::builder_with_provider(
        Arc::new(roots),
        provider(),
    )
    .build()
    .unwrap();

    let (port, seen) = serve_once(true).await;
    let mut config = Config::new();
    config.host("localhost");
    config.port(port);
    config.encryption(EncryptionLevel::Strict);
    config.handshake_timeout(Some(Duration::from_secs(5)));
    config.rustls_server_cert_verifier(verifier);
    config.rustls_client_cert_resolver(Arc::new(FixedResolver(Arc::new(certified))));
    config.rustls_crypto_provider(provider());
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let _ = mssql::Client::connect(config, tcp.compat_write()).await;

    let seen = seen.await.unwrap();
    assert_eq!(seen.handshake, Ok(()), "{seen:?}");
    assert_eq!(seen.alpn.as_deref(), Some(&b"tds/8.0"[..]));
    assert!(seen.client_cert.as_ref().is_some_and(|c| cn(c)), "{seen:?}");
}
