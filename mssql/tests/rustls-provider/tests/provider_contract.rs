//! Downstream consumer contract tests for `mssql`'s `rustls-no-provider`
//! feature, built in an isolated workspace so `mssql`'s own dev-dependencies
//! (such as `azure_core`) cannot unify `aws-lc-rs` into the dependency graph.

#[cfg(not(feature = "legacy-rustls"))]
use mssql::{error::Error, AuthMethod};
use mssql::{Client, Config, EncryptionLevel};
#[cfg(not(feature = "legacy-rustls"))]
use std::time::Duration;
#[cfg(not(feature = "legacy-rustls"))]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::compat::TokioAsyncWriteCompatExt;

#[cfg(not(feature = "legacy-rustls"))]
const TDS_HEADER_BYTES: usize = 8;

#[cfg(not(any(feature = "aws-lc", feature = "ring", feature = "legacy-rustls")))]
#[test]
fn rustls_no_provider_graph_omits_crypto_backends() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = std::process::Command::new(cargo)
        .args([
            "tree",
            "--manifest-path",
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
            "--edges",
            "normal",
            "--prefix",
            "none",
        ])
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let tree = String::from_utf8_lossy(&output.stdout);
    let forbidden = ["aws-lc-rs", "aws-lc-sys", "ring", "openssl", "openssl-sys"];
    for line in tree.lines() {
        let Some(pkg) = line.split_whitespace().next() else {
            continue;
        };
        assert!(
            !forbidden.contains(&pkg),
            "forbidden crypto backend crate `{pkg}` present in rustls-no-provider normal graph:\n{tree}"
        );
    }
}

#[cfg(not(feature = "legacy-rustls"))]
#[tokio::test]
async fn missing_provider_returns_tls_error_for_strict_required_and_off() {
    assert!(
        mssql::rustls::crypto::CryptoProvider::get_default().is_none(),
        "process-wide CryptoProvider must not be installed in this test binary"
    );

    // 1. Strict connects directly to TLS before PRELOGIN and must fail on
    // missing provider without transmitting any bytes.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accept_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut received = Vec::new();
        let _ = tokio::time::timeout(
            Duration::from_millis(100),
            socket.read_to_end(&mut received),
        )
        .await;
        received
    });

    let mut config = Config::new();
    config.host("127.0.0.1");
    config.port(addr.port());
    config.encryption(EncryptionLevel::Strict);
    config.trust_cert();

    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let err = Client::connect(config, tcp.compat_write())
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::Tls(ref msg) if msg.contains("CryptoProvider")),
        "expected Error::Tls mentioning CryptoProvider, got {err:?}"
    );
    let strict_bytes = accept_task.await.unwrap();
    assert!(
        strict_bytes.is_empty(),
        "expected zero bytes transmitted on Strict without a provider, got {} bytes",
        strict_bytes.len()
    );

    // 2. Required and Off complete PRELOGIN, then resolve the TLS provider
    // before writing any TLS records or LOGIN7 credentials.
    for (level, server_enc) in [
        (EncryptionLevel::Required, 0x01u8),
        (EncryptionLevel::Off, 0x00u8),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut header = [0u8; TDS_HEADER_BYTES];
            socket.read_exact(&mut header).await.unwrap();
            let total_len = usize::from(u16::from_be_bytes([header[2], header[3]]));
            let mut body = vec![0u8; total_len - TDS_HEADER_BYTES];
            socket.read_exact(&mut body).await.unwrap();

            let response = [
                0x04, 0x01, 0x00, 0x0f, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x06, 0x00, 0x01, 0xff,
                server_enc,
            ];
            socket.write_all(&response).await.unwrap();
            socket.flush().await.unwrap();

            let mut trailing = Vec::new();
            socket.read_to_end(&mut trailing).await.unwrap();
            trailing
        });

        let mut config = Config::new();
        config.host("127.0.0.1");
        config.port(addr.port());
        config.encryption(level);
        config.trust_cert();
        config.authentication(AuthMethod::sql_server("sa", "TopSecret123!"));

        let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let err = Client::connect(config, tcp.compat_write())
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::Tls(ref msg) if msg.contains("CryptoProvider")),
            "{level:?}: expected Error::Tls mentioning CryptoProvider, got {err:?}"
        );

        let trailing = server_task.await.unwrap();
        assert!(
            trailing.is_empty(),
            "{level:?}: expected zero bytes after PRELOGIN, got {} bytes",
            trailing.len()
        );
    }
}

#[cfg(any(feature = "aws-lc", feature = "ring", feature = "legacy-rustls"))]
mod tls_provider_handshakes {
    use super::*;
    #[cfg(feature = "legacy-rustls")]
    use mssql::rustls::NamedGroup;
    #[cfg(not(feature = "legacy-rustls"))]
    use mssql::rustls::SupportedCipherSuite;
    use mssql::rustls::{
        crypto::CryptoProvider,
        pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
        ProtocolVersion, ServerConfig,
    };
    use std::sync::Arc;

    const CERT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docker/certs/mtls");

    fn server_cert_chain() -> Vec<CertificateDer<'static>> {
        CertificateDer::pem_file_iter(format!("{CERT_DIR}/server.pem"))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn server_key() -> PrivateKeyDer<'static> {
        PrivateKeyDer::from_pem_file(format!("{CERT_DIR}/server.key")).unwrap()
    }

    fn active_backend_provider() -> Arc<CryptoProvider> {
        #[cfg(any(feature = "aws-lc", feature = "legacy-rustls"))]
        {
            Arc::new(mssql::rustls::crypto::aws_lc_rs::default_provider())
        }
        #[cfg(all(
            feature = "ring",
            not(any(feature = "aws-lc", feature = "legacy-rustls"))
        ))]
        {
            // Explicitly testing a caller supplying `ring` under `rustls-no-provider`.
            #[allow(deprecated)]
            Arc::new(mssql::rustls::crypto::ring::default_provider())
        }
    }

    struct HandshakeObserved {
        protocol: Option<ProtocolVersion>,
        alpn: Option<Vec<u8>>,
        #[cfg(not(feature = "legacy-rustls"))]
        suite: Option<SupportedCipherSuite>,
        #[cfg(feature = "legacy-rustls")]
        kx_group: Option<NamedGroup>,
    }

    async fn run_strict_handshake_against_local_acceptor(
        server_provider: Arc<CryptoProvider>,
        configure_client: impl FnOnce(&mut Config),
    ) -> HandshakeObserved {
        let mut server_config = ServerConfig::builder_with_provider(server_provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(server_cert_chain(), server_key())
            .unwrap();
        server_config.alpn_protocols = vec![b"tds/8.0".to_vec()];
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_config));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(tcp).await.expect("TLS handshake succeeded");
            let (_, conn) = tls.get_ref();
            HandshakeObserved {
                protocol: conn.protocol_version(),
                alpn: conn.alpn_protocol().map(|p| p.to_vec()),
                #[cfg(not(feature = "legacy-rustls"))]
                suite: conn.negotiated_cipher_suite(),
                #[cfg(feature = "legacy-rustls")]
                kx_group: conn.negotiated_key_exchange_group().map(|g| g.name()),
            }
        });

        let mut config = Config::new();
        config.host("127.0.0.1");
        config.port(addr.port());
        config.host_name_in_certificate("localhost");
        config.encryption(EncryptionLevel::Strict);
        config.trust_cert_ca_only(format!("{CERT_DIR}/ca.pem"));
        configure_client(&mut config);

        let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        // Server closes cleanly after recording TLS parameters; PRELOGIN write/read returns an error after TLS succeeds.
        let _ = Client::connect(config, tcp.compat_write()).await;

        server_task.await.unwrap()
    }

    #[cfg(all(
        any(feature = "aws-lc", feature = "ring"),
        not(feature = "legacy-rustls")
    ))]
    #[tokio::test]
    async fn per_connection_provider_handshakes_without_global_default() {
        assert!(
            CryptoProvider::get_default().is_none(),
            "global default provider must stay unset in parent process"
        );

        let mut custom = (*active_backend_provider()).clone();
        custom
            .cipher_suites
            .retain(|cs| cs.suite() == mssql::rustls::CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
        assert_eq!(custom.cipher_suites.len(), 1);
        let expected_suite = custom.cipher_suites[0];
        let custom = Arc::new(custom);

        let observed =
            run_strict_handshake_against_local_acceptor(active_backend_provider(), |config| {
                config.rustls_crypto_provider(custom);
            })
            .await;

        assert_eq!(observed.protocol, Some(ProtocolVersion::TLSv1_3));
        assert_eq!(observed.alpn.as_deref(), Some(b"tds/8.0".as_slice()));
        assert_eq!(observed.suite, Some(expected_suite));
    }

    #[cfg(all(
        any(feature = "aws-lc", feature = "ring"),
        not(feature = "legacy-rustls")
    ))]
    #[test]
    fn installed_process_provider_handshakes() {
        const CHILD: &str = "MSSQL_PROVIDER_CONTRACT_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("installed_process_provider_handshakes")
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "child failed:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "child did not execute test: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            return;
        }

        let provider = (*active_backend_provider()).clone();
        provider.install_default().unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let observed =
                run_strict_handshake_against_local_acceptor(active_backend_provider(), |_| {})
                    .await;

            assert_eq!(observed.protocol, Some(ProtocolVersion::TLSv1_3));
            assert_eq!(observed.alpn.as_deref(), Some(b"tds/8.0".as_slice()));

            if let Ok(conn_str) = std::env::var("MSSQL_TEST_CONNECTION_STRING") {
                let config = Config::from_ado_string(&conn_str).unwrap();
                let tcp = tokio::net::TcpStream::connect(config.get_addr())
                    .await
                    .unwrap();
                tcp.set_nodelay(true).unwrap();
                let mut client = Client::connect(config, tcp.compat_write()).await.unwrap();
                let row = client
                    .query("SELECT @P1", &[&42i32])
                    .await
                    .unwrap()
                    .into_row()
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(Some(42i32), row.get(0));
            }
        });
    }

    #[cfg(feature = "legacy-rustls")]
    #[tokio::test]
    async fn legacy_rustls_feature_falls_back_to_aws_lc_with_post_quantum() {
        let observed =
            run_strict_handshake_against_local_acceptor(active_backend_provider(), |_| {}).await;

        assert_eq!(observed.protocol, Some(ProtocolVersion::TLSv1_3));
        assert_eq!(observed.alpn.as_deref(), Some(b"tds/8.0".as_slice()));
        assert_eq!(observed.kx_group, Some(NamedGroup::X25519MLKEM768));
    }
}
