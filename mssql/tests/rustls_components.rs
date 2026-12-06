//! A caller's rustls certificate verifier against a real SQL Server, through
//! the public `mssql::rustls` re-export (upstream #463, redesigned). The TDS
//! 7.x login wraps its TLS 1.2 handshake in PRELOGIN packets, which a local
//! TLS server can't check; `tls_local.rs` covers Strict and the
//! client-certificate resolver.

use mssql::{
    rustls::{
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::{aws_lc_rs, CryptoProvider},
        pki_types::{CertificateDer, ServerName, UnixTime},
        CertificateError, DigitallySignedStruct, Error as RustlsError, SignatureScheme,
    },
    Config, EncryptionLevel,
};
use once_cell::sync::Lazy;
use std::{
    env,
    sync::{Arc, Mutex},
};
use tokio_util::compat::TokioAsyncWriteCompatExt;

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| {
        "server=tcp:localhost,1433;user=SA;password=<YourStrong@Passw0rd>;IntegratedSecurity=true;TrustServerCertificate=true".to_owned()
    })
});

/// The test connection string without its trust key, which a verifier
/// can't be combined with.
fn config_without_trust() -> Config {
    let without: Vec<&str> = CONN_STR
        .split(';')
        .filter(|part| {
            !part
                .trim()
                .to_ascii_lowercase()
                .starts_with("trustservercertificate")
        })
        .collect();
    Config::from_ado_string(&without.join(";")).unwrap()
}

/// Accepts whatever certificate the server presents, when `accept`, and
/// records it with the name it was checked against.
///
/// It doesn't verify the handshake signatures, which a real verifier must.
/// rustls's helpers for that parse the certificate with webpki, which
/// rejects the X.509 v1 certificate SQL Server generates for itself
/// (`UnsupportedCertVersion`). This test only shows that the caller's
/// verifier is the one consulted.
#[derive(Debug)]
struct RecordingVerifier {
    accept: bool,
    provider: Arc<CryptoProvider>,
    seen: Mutex<Vec<(String, usize)>>,
}

impl RecordingVerifier {
    fn new(accept: bool) -> Arc<Self> {
        Arc::new(Self {
            accept,
            provider: Arc::new(aws_lc_rs::default_provider()),
            seen: Mutex::new(Vec::new()),
        })
    }
}

impl ServerCertVerifier for RecordingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        let name = server_name.to_str().into_owned();
        self.seen.lock().unwrap().push((name, end_entity.len()));
        if self.accept {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(RustlsError::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

async fn connect(
    config: Config,
) -> mssql::Result<mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>> {
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    mssql::Client::connect(config, tcp.compat_write()).await
}

#[tokio::test]
async fn the_callers_verifier_decides_on_the_tds7_login() -> mssql::Result<()> {
    let verifier = RecordingVerifier::new(true);
    let mut config = config_without_trust();
    config.encryption(EncryptionLevel::Required);
    config.rustls_server_cert_verifier(verifier.clone());
    let host = config.get_addr().rsplit_once(':').unwrap().0.to_owned();

    let mut conn = connect(config).await?;
    let row = conn
        .simple_query(
            "SELECT encrypt_option FROM sys.dm_exec_connections WHERE session_id = @@SPID",
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(row.get::<&str, _>(0), Some("TRUE"));

    let seen = verifier.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].0, host);
    assert!(seen[0].1 > 0);

    // The same server, rejected by the verifier.
    let mut config = config_without_trust();
    config.encryption(EncryptionLevel::Required);
    config.rustls_server_cert_verifier(RecordingVerifier::new(false));
    let Err(err) = connect(config).await else {
        panic!("the verifier rejects it");
    };
    assert!(
        err.to_string().contains("ApplicationVerificationFailure"),
        "{err}"
    );
    Ok(())
}
