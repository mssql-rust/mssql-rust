use crate::{
    client::{
        config::{ClientCertSource, Config},
        TrustConfig,
    },
    error::IoErrorKind,
    Error,
};
use futures_util::io::{AsyncRead, AsyncWrite};
use std::{
    fs, io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
#[cfg(feature = "rustls")]
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::{
    rustls::{
        client::{
            danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
            WantsClientCert,
        },
        crypto::CryptoProvider,
        pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, ServerName, UnixTime},
        ClientConfig, ConfigBuilder, DigitallySignedStruct, Error as RustlsError, RootCertStore,
        SignatureScheme, WantsVerifier,
    },
    TlsConnector,
};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use tracing::{event, Level};

impl From<tokio_rustls::rustls::Error> for Error {
    fn from(e: tokio_rustls::rustls::Error) -> Self {
        crate::Error::Tls(e.to_string())
    }
}

/// The platform trust store, tolerating individual load/parse errors (they
/// are logged). May be empty, e.g. in a container without a CA bundle.
fn native_root_store() -> RootCertStore {
    platform_roots(rustls_native_certs::load_native_certs())
}

#[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
fn platform_roots(loaded: rustls_native_certs::CertificateResult) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let mut valid_count = 0;
    let mut invalid_count = 0;

    for err in &loaded.errors {
        event!(Level::WARN, "error loading a platform certificate: {}", err);
    }

    for cert in loaded.certs {
        match roots.add(cert) {
            Ok(_) => valid_count += 1,
            Err(err) => {
                event!(Level::DEBUG, "certificate parsing failed: {:?}", err);
                invalid_count += 1
            }
        }
    }
    event!(
        Level::TRACE,
        "native roots: {} valid and {} invalid certs",
        valid_count,
        invalid_count
    );
    roots
}

/// The CA certificate(s) in a `.pem`/`.crt` (every certificate in it; this
/// used to reject a file with more than one) or `.der` file.
fn read_ca_file(path: &std::path::Path) -> crate::Result<Vec<CertificateDer<'static>>> {
    let buf = fs::read(path).map_err(|e| Error::Io {
        kind: IoErrorKind::InvalidData,
        message: format!("Could not read CA certificate {}: {e}", path.display()),
    })?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let certs: Vec<CertificateDer<'static>> = match ext.as_str() {
        "pem" | "crt" => CertificateDer::pem_slice_iter(&buf)
            .collect::<Result<_, _>>()
            .map_err(|e| Error::Io {
                kind: IoErrorKind::InvalidData,
                message: format!("Failed to parse PEM certificate: {e}"),
            })?,
        "der" => vec![CertificateDer::from(buf)],
        _ => {
            return Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                message: "Provided CA certificate with unsupported file-extension! Supported types are pem, crt and der.".to_string(),
            })
        }
    };
    if certs.is_empty() {
        return Err(Error::Io {
            kind: IoErrorKind::InvalidInput,
            message: format!(
                "CA certificate file {} contains no certificates",
                path.display()
            ),
        });
    }
    Ok(certs)
}

/// `certs`, on top of the platform roots when `with_native_roots` (the
/// additive `trust_cert_ca`/`trust_cert_ca_bundle`), or alone (the pinning
/// `trust_cert_ca_only`).
fn ca_root_store(
    certs: Vec<CertificateDer<'static>>,
    with_native_roots: bool,
) -> crate::Result<RootCertStore> {
    let mut roots = if with_native_roots {
        native_root_store()
    } else {
        RootCertStore::empty()
    };
    for cert in certs {
        roots.add(cert)?;
    }
    Ok(roots)
}

/// Reads the client certificate chain and private key for mutual TLS
/// (`Config::client_certificate`). Ported from upstream Tiberius 4a212e7.
fn load_client_auth(
    source: &ClientCertSource,
) -> crate::Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let (cert, key) = match source {
        ClientCertSource::CertAndKey { cert, key } => (cert, key),
        // `client_config` hands a resolver to rustls without calling this.
        ClientCertSource::RustlsResolver(_) => {
            return Err(Error::Tls(
                "a client certificate resolver has no files to read".into(),
            ))
        }
        #[cfg(any(feature = "native-tls", feature = "vendored-openssl"))]
        ClientCertSource::Pkcs12 { .. } => {
            return Err(Error::Tls(
                "the rustls backend doesn't support PKCS#12 client certificates; pass \
                 separate certificate and key files to `Config::client_certificate`"
                    .into(),
            ))
        }
    };

    let read = |path: &std::path::Path, what: &str| {
        fs::read(path).map_err(|e| Error::Io {
            kind: IoErrorKind::InvalidData,
            message: format!("Could not read client {what} {}: {e}", path.display()),
        })
    };
    let ext = |path: &std::path::Path| {
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default()
    };
    let invalid = |message: String| Error::Io {
        kind: IoErrorKind::InvalidData,
        message,
    };

    let cert_buf = read(cert, "certificate")?;
    let chain: Vec<CertificateDer<'static>> = match ext(cert).as_str() {
        "pem" | "crt" => CertificateDer::pem_slice_iter(&cert_buf)
            .collect::<Result<_, _>>()
            .map_err(|e| invalid(format!("Failed to parse PEM client certificate: {e}")))?,
        "der" => vec![CertificateDer::from(cert_buf)],
        _ => {
            return Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                message: "Client certificate must be a .pem, .crt or .der file".into(),
            })
        }
    };
    if chain.is_empty() {
        return Err(invalid(format!(
            "Client certificate file {} contains no certificates",
            cert.display()
        )));
    }

    let key_buf = read(key, "private key")?;
    let key = match ext(key).as_str() {
        "pem" | "key" => PrivateKeyDer::from_pem_slice(&key_buf)
            .map_err(|e| invalid(format!("Failed to parse PEM private key: {e}")))?,
        "der" => PrivateKeyDer::try_from(key_buf)
            .map_err(|e| invalid(format!("Failed to parse DER private key: {e}")))?,
        _ => {
            return Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                message: "Client private key must be a .pem, .key or .der file".into(),
            })
        }
    };

    Ok((chain, key))
}

/// Turns a certificate-validation failure during the TLS handshake into an
/// `Error::Tls` that names the remedies (upstream issue #327). tokio-rustls
/// wraps the `rustls::Error` in an `io::Error`, and its raw message ("invalid
/// peer certificate ... UnsupportedCertVersion") never says what to do.
/// Every other I/O error passes through unchanged. Ported from upstream
/// Tiberius (tiberius-rs/tiberius 610154f).
fn map_handshake_error(err: io::Error, trust: &TrustConfig) -> Error {
    // Under TrustAll the verifier never rejects a certificate. A caller's
    // verifier made its own decision, and the hint's remedies would conflict
    // with it.
    if !matches!(
        trust,
        TrustConfig::TrustAll | TrustConfig::RustlsVerifier(_)
    ) {
        if let Some(RustlsError::InvalidCertificate(cert_err)) =
            err.get_ref().and_then(|e| e.downcast_ref::<RustlsError>())
        {
            let hint = if cert_err.to_string().contains("UnsupportedCertVersion") {
                " The server presented a certificate with an X.509 version rustls \
                 doesn't accept, which often happens with the self-signed certificate \
                 SQL Server generates for itself."
            } else {
                ""
            };

            return Error::Tls(format!(
                "the server's certificate was rejected during the TLS handshake: \
                 {cert_err}.{hint} To connect anyway: (1) trust its CA with \
                 `Config::trust_cert_ca(path)` or `trust_cert_ca_bundle(bytes)`; \
                 (2) skip validation with `Config::trust_cert()` (accepts any \
                 certificate; only safe on a trusted network); or (3) build mssql \
                 with the `native-tls` backend, which is more lenient with legacy \
                 certificates. SQL Server performs a TLS handshake during login even \
                 with `Encrypt=false`, so this can happen regardless of that setting."
            ));
        }
    }

    Error::from(err)
}

pub(crate) struct TlsStream<S: AsyncRead + AsyncWrite + Unpin + Send>(
    Compat<tokio_rustls::client::TlsStream<Compat<S>>>,
);

#[derive(Debug)]
struct NoCertVerifier;

impl ServerCertVerifier for NoCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::ECDSA_NISTP521_SHA512,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::ED25519,
            SignatureScheme::ED448,
        ]
    }
}

fn get_server_name(config: &Config) -> crate::Result<ServerName<'static>> {
    let host = config
        .host_name_in_certificate
        .as_deref()
        .unwrap_or_else(|| config.get_host());

    match (ServerName::try_from(host), &config.trust) {
        (Ok(sn), _) => Ok(sn.to_owned()),
        (Err(_), TrustConfig::TrustAll) => {
            Ok(ServerName::try_from("placeholder.domain.com").unwrap())
        }
        (Err(e), _) => Err(crate::Error::Tls(e.to_string())),
    }
}

/// The rustls `ClientConfig` for `config`. The crate always builds it, also
/// from a caller's verifier, resolver or provider, so the TLS versions and
/// ALPN stay under its control (TLS-TRUST-4/5).
fn client_config(config: &Config) -> crate::Result<ClientConfig> {
    // `Config::rustls_crypto_provider`, else a process-wide provider if
    // the application installed one (`CryptoProvider::install_default`),
    // e.g. aws-lc-rs, ring, or a FIPS provider; otherwise fall back to
    // aws-lc-rs when the `rustls` feature is enabled, or return an error
    // under `rustls-no-provider` alone. Ported from upstream Tiberius
    // 7235f4c / PR #456.
    let provider = match config
        .rustls_crypto_provider
        .clone()
        .or_else(|| CryptoProvider::get_default().cloned())
    {
        Some(provider) => provider,
        #[cfg(feature = "rustls")]
        None => Arc::new(aws_lc_rs::default_provider()),
        #[cfg(not(feature = "rustls"))]
        None => {
            return Err(crate::Error::Tls(
                "no rustls CryptoProvider configured; set Config::rustls_crypto_provider, \
                 call CryptoProvider::install_default() before connecting with \
                 `rustls-no-provider`, or enable the `rustls` feature for the AWS-LC fallback"
                    .into(),
            ));
        }
    };

    // TDS 8.0 Strict (TLS directly on TCP) may negotiate TLS 1.2 or 1.3.
    // The older TDS 7.x handshake (TLS records wrapped in PRELOGIN
    // packets, for every other encryption level) supports TLS only up to
    // 1.2, per Microsoft's TDS 8.0 compatibility table. Verified live: a
    // SQL Server 2022 allowing TLS 1.3 negotiates it on the TDS 7.x path
    // and the connection then breaks with "received corrupt message of
    // type InvalidContentType". So offer 1.3 only for Strict.
    let versions: &[&'static tokio_rustls::rustls::SupportedProtocolVersion] =
        if config.encryption == crate::EncryptionLevel::Strict {
            tokio_rustls::rustls::DEFAULT_VERSIONS
        } else {
            &[&tokio_rustls::rustls::version::TLS12]
        };
    let builder = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(|e| crate::Error::Tls(e.to_string()))?;

    let wants_client_cert: ConfigBuilder<ClientConfig, WantsClientCert> = match &config.trust {
        // trust_cert_ca / trust_cert_ca_bundle add to the system roots,
        // as on native-tls and vendored-openssl (and as documented).
        // They used to *replace* them here. trust_cert_ca_only keeps
        // that pinning behaviour, explicitly.
        TrustConfig::CaCertificateLocation(path) => {
            builder.with_root_certificates(ca_root_store(read_ca_file(path)?, true)?)
        }
        TrustConfig::CaCertificateOnly(path) => {
            builder.with_root_certificates(ca_root_store(read_ca_file(path)?, false)?)
        }
        TrustConfig::CaCertificateBundle(bundle) | TrustConfig::CaCertificateBundleOnly(bundle) => {
            let with_native_roots = matches!(&config.trust, TrustConfig::CaCertificateBundle(_));
            let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(bundle)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| crate::Error::Io {
                    kind: IoErrorKind::InvalidData,
                    message: format!("Failed to parse PEM certificate bundle: {e}"),
                })?;
            if certs.is_empty() {
                return Err(crate::Error::Io {
                    kind: IoErrorKind::InvalidInput,
                    message: "Provided CA certificate bundle contains no certificates".to_string(),
                });
            }
            builder.with_root_certificates(ca_root_store(certs, with_native_roots)?)
        }
        TrustConfig::TrustAll => {
            event!(
                Level::WARN,
                "Trusting the server certificate without validation."
            );
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(NoCertVerifier))
        }
        TrustConfig::RustlsVerifier(verifier) => {
            event!(Level::DEBUG, "Using the caller's certificate verifier.");
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::clone(verifier))
        }
        TrustConfig::Default => {
            event!(Level::DEBUG, "Using default trust configuration.");
            builder.with_native_roots()?
        }
        #[cfg(feature = "rustls-webpki-roots")]
        TrustConfig::WebPkiRoots => {
            event!(Level::DEBUG, "Using webpki-roots trust configuration.");
            builder.with_webpki_roots()
        }
    };

    let mut client_config = match &config.client_cert {
        Some(ClientCertSource::RustlsResolver(resolver)) => {
            event!(
                Level::DEBUG,
                "Using the caller's client certificate resolver for mutual TLS."
            );
            wants_client_cert.with_client_cert_resolver(Arc::clone(resolver))
        }
        Some(source) => {
            event!(
                Level::DEBUG,
                "Presenting a client certificate for mutual TLS."
            );
            let (chain, key) = load_client_auth(source)?;
            wants_client_cert
                .with_client_auth_cert(chain, key)
                .map_err(|e| crate::Error::Tls(e.to_string()))?
        }
        None => wants_client_cert.with_no_client_auth(),
    };

    if config.encryption == crate::EncryptionLevel::Strict {
        client_config
            .alpn_protocols
            .push(super::TDS_ALPN_PROTOCOL_NAME.as_bytes().to_vec());
    }

    Ok(client_config)
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> TlsStream<S> {
    pub(super) async fn new(config: &Config, stream: S) -> crate::Result<Self> {
        event!(Level::DEBUG, "Performing a TLS handshake");

        let connector = TlsConnector::from(Arc::new(client_config(config)?));

        let tls_stream = connector
            .connect(get_server_name(config)?, stream.compat())
            .await
            .map_err(|e| map_handshake_error(e, &config.trust))?;

        // One measurement per completed handshake, including classical
        // fallback and resumptions where no fresh group is available.
        let group = tls_stream
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(|g| g.name());
        event!(
            Level::DEBUG,
            monotonic_counter.mssql.tls.handshakes = 1_u64,
            tls.key_exchange_group = ?group,
            "TLS handshake complete"
        );
        Ok(TlsStream(tls_stream.compat()))
    }

    pub(crate) fn get_mut(&mut self) -> &mut S {
        self.0.get_mut().get_mut().0.get_mut()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> AsyncRead for TlsStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let inner = Pin::get_mut(self);
        Pin::new(&mut inner.0).poll_read(cx, buf)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> AsyncWrite for TlsStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let inner = Pin::get_mut(self);
        Pin::new(&mut inner.0).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let inner = Pin::get_mut(self);
        Pin::new(&mut inner.0).poll_flush(cx)
    }

    fn poll_close(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let inner = Pin::get_mut(self);
        Pin::new(&mut inner.0).poll_close(cx)
    }
}

// An empty platform store is fine for additive trust if an explicit
// certificate is supplied. Default trust needs at least one valid root.
fn require_platform_roots(roots: RootCertStore) -> crate::Result<RootCertStore> {
    if roots.is_empty() {
        return Err(crate::Error::Tls(
            "no CA certificates found in the platform trust store; install the system \
             CA bundle, or use trust_cert_ca / trust_cert_ca_bundle / trust_webpki_roots"
                .into(),
        ));
    }
    Ok(roots)
}

trait ConfigBuilderExt {
    fn with_native_roots(self) -> crate::Result<ConfigBuilder<ClientConfig, WantsClientCert>>;

    #[cfg(feature = "rustls-webpki-roots")]
    fn with_webpki_roots(self) -> ConfigBuilder<ClientConfig, WantsClientCert>;
}

impl ConfigBuilderExt for ConfigBuilder<ClientConfig, WantsVerifier> {
    // Used to `.expect()` the platform cert load, which in rustls-native-certs
    // 0.8 panics if *any* error occurred (e.g. one unreadable file under
    // SSL_CERT_DIR), and to `assert!` a non-empty store, which panicked on
    // every connect in a container without CA certificates. Partial load
    // errors are now logged and tolerated, and an empty store is a TLS error
    // (fails closed). Ported from upstream Tiberius afdf8b3 / 5885e11 / 3e6afc3.
    fn with_native_roots(self) -> crate::Result<ConfigBuilder<ClientConfig, WantsClientCert>> {
        Ok(self.with_root_certificates(require_platform_roots(native_root_store())?))
    }

    #[cfg(feature = "rustls-webpki-roots")]
    fn with_webpki_roots(self) -> ConfigBuilder<ClientConfig, WantsClientCert> {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

        self.with_root_certificates(roots)
    }
}

#[cfg(test)]
mod handshake_error_tests {
    use super::*;
    use tokio_rustls::rustls::{CertificateError, OtherError};

    fn cert_io_error(cert_err: CertificateError) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            RustlsError::InvalidCertificate(cert_err),
        )
    }

    pub(super) fn temporary_file(name: &str, contents: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("mssql-rustls-{}-{name}", std::process::id()));
        std::fs::write(&path, contents).unwrap();
        path
    }

    // webpki's UnsupportedCertVersion reaches rustls as
    // `CertificateError::Other(..)` whose Debug text is that name.
    #[derive(Debug)]
    struct UnsupportedCertVersion;
    impl std::fmt::Display for UnsupportedCertVersion {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("UnsupportedCertVersion")
        }
    }
    impl std::error::Error for UnsupportedCertVersion {}

    #[test]
    fn certificate_failures_become_actionable_tls_errors() {
        let other = CertificateError::Other(OtherError(Arc::new(UnsupportedCertVersion)));
        let msg = map_handshake_error(cert_io_error(other), &TrustConfig::Default).to_string();
        for needle in [
            "trust_cert_ca",
            "trust_cert()",
            "native-tls",
            "X.509 version",
        ] {
            assert!(msg.contains(needle), "{needle}: {msg}");
        }

        let err = map_handshake_error(
            cert_io_error(CertificateError::UnknownIssuer),
            &TrustConfig::Default,
        );
        assert!(matches!(err, Error::Tls(_)), "{err:?}");
        assert!(!err.to_string().contains("X.509 version"));
    }

    #[test]
    fn other_io_errors_pass_through() {
        let err = map_handshake_error(
            io::Error::new(io::ErrorKind::ConnectionReset, "reset"),
            &TrustConfig::Default,
        );
        assert!(matches!(err, Error::Io { .. }), "{err:?}");

        let err = map_handshake_error(
            cert_io_error(CertificateError::UnknownIssuer),
            &TrustConfig::TrustAll,
        );
        assert!(matches!(err, Error::Io { .. }), "{err:?}");
    }

    // trust_cert_ca adds the CA to the platform roots; trust_cert_ca_only
    // trusts it alone.
    #[test]
    fn ca_trust_is_additive_unless_pinned() {
        let ca = read_ca_file(&std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/docker/certs/mtls/ca.pem"
        )))
        .unwrap();
        let native = native_root_store().len();

        let additive = ca_root_store(ca.clone(), true).unwrap();
        assert_eq!(additive.len(), native + 1);
        let pinned = ca_root_store(ca, false).unwrap();
        assert_eq!(pinned.len(), 1);
        // A hermetic container or an instrumented test process may have no
        // discoverable platform roots. The size delta above still proves the
        // configured CA is added rather than replacing whatever was found.
    }

    #[test]
    fn certificate_file_errors_are_typed_and_actionable() {
        let missing = std::path::Path::new("/definitely/missing/mssql-ca.pem");
        assert!(matches!(read_ca_file(missing), Err(Error::Io { .. })));

        let unsupported = temporary_file("ca.txt", b"certificate");
        assert!(matches!(
            read_ca_file(&unsupported),
            Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                ..
            })
        ));

        let empty = temporary_file("empty.pem", b"");
        assert!(matches!(
            read_ca_file(&empty),
            Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                ..
            })
        ));

        let malformed = temporary_file("malformed.pem", b"-----BEGIN CERTIFICATE-----\n!");
        assert!(matches!(
            read_ca_file(&malformed),
            Err(Error::Io {
                kind: IoErrorKind::InvalidData,
                ..
            })
        ));

        let der = temporary_file("opaque.der", &[1, 2, 3]);
        assert_eq!(read_ca_file(&der).unwrap().len(), 1);
        assert!(ca_root_store(read_ca_file(&der).unwrap(), false).is_err());
    }

    #[test]
    fn client_auth_rejects_missing_empty_and_wrongly_named_files() {
        let source = |cert, key| ClientCertSource::CertAndKey { cert, key };
        let missing = std::path::PathBuf::from("/definitely/missing/client.pem");
        assert!(matches!(
            load_client_auth(&source(missing, "key.pem".into())),
            Err(Error::Io { .. })
        ));

        let wrong_cert = temporary_file("client.txt", b"certificate");
        assert!(matches!(
            load_client_auth(&source(wrong_cert, "key.pem".into())),
            Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                ..
            })
        ));

        let empty_cert = temporary_file("client-empty.pem", b"");
        assert!(matches!(
            load_client_auth(&source(empty_cert, "key.pem".into())),
            Err(Error::Io {
                kind: IoErrorKind::InvalidData,
                ..
            })
        ));

        let malformed_cert = temporary_file(
            "client-malformed.pem",
            b"-----BEGIN CERTIFICATE-----\n!\n-----END CERTIFICATE-----\n",
        );
        assert!(matches!(
            load_client_auth(&source(malformed_cert, "key.pem".into())),
            Err(Error::Io {
                kind: IoErrorKind::InvalidData,
                ..
            })
        ));

        let cert = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/docker/certs/mtls/client.pem"
        ));
        let wrong_key = temporary_file("client-key.txt", b"key");
        assert!(matches!(
            load_client_auth(&source(cert.clone(), wrong_key)),
            Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                ..
            })
        ));
        assert!(matches!(
            load_client_auth(&source(
                cert.clone(),
                "/definitely/missing/client.key".into()
            )),
            Err(Error::Io { .. })
        ));

        let malformed_key = temporary_file("client-bad.key", b"not a key");
        assert!(matches!(
            load_client_auth(&source(cert.clone(), malformed_key)),
            Err(Error::Io {
                kind: IoErrorKind::InvalidData,
                ..
            })
        ));
        let malformed_der = temporary_file("client-bad.der", b"not a key");
        assert!(matches!(
            load_client_auth(&source(cert, malformed_der)),
            Err(Error::Io {
                kind: IoErrorKind::InvalidData,
                ..
            })
        ));
    }

    #[test]
    fn server_name_validation_only_allows_placeholders_when_trust_is_disabled() {
        let mut config = Config::new();
        config.host("not a valid DNS name");
        assert!(matches!(get_server_name(&config), Err(Error::Tls(_))));

        config.trust_cert();
        assert_eq!(
            get_server_name(&config).unwrap().to_str(),
            "placeholder.domain.com"
        );

        config.host_name_in_certificate("sql.example.com");
        assert_eq!(
            get_server_name(&config).unwrap().to_str(),
            "sql.example.com"
        );
    }

    #[test]
    fn rustls_errors_convert_to_public_tls_errors() {
        let error: Error = RustlsError::General("handshake failed".into()).into();
        assert!(matches!(error, Error::Tls(message) if message.contains("handshake failed")));
    }

    #[cfg(not(feature = "rustls"))]
    #[test]
    fn missing_crypto_provider_returns_actionable_tls_error() {
        // Without a per-connection or process-wide provider (assuming no
        // prior install_default in this test binary), `rustls-no-provider`
        // returns an actionable TLS error instead of falling back to AWS-LC.
        if CryptoProvider::get_default().is_none() {
            let err = match client_config(&Config::new()) {
                Ok(_) => panic!("expected Error::Tls when no CryptoProvider is configured"),
                Err(err) => err,
            };
            assert!(
                matches!(err, Error::Tls(ref msg) if msg.contains("rustls_crypto_provider") && msg.contains("CryptoProvider::install_default()")),
                "{err:?}"
            );
        }
    }

    #[cfg(feature = "rustls")]
    #[tokio::test]
    async fn certificate_bundle_errors_are_rejected_before_network_io() {
        for (bundle, expected_kind) in [
            (&b""[..], IoErrorKind::InvalidInput),
            (
                &b"-----BEGIN CERTIFICATE-----\n!\n-----END CERTIFICATE-----\n"[..],
                IoErrorKind::InvalidData,
            ),
        ] {
            let mut config = Config::new();
            config.trust_cert_ca_bundle(bundle);
            let stream = futures_util::io::Cursor::new(Vec::<u8>::new());
            let error = match TlsStream::new(&config, stream).await {
                Ok(_) => panic!("invalid CA bundle unexpectedly reached a TLS connection"),
                Err(error) => error,
            };
            assert!(matches!(
                error,
                Error::Io { kind, .. } if kind == expected_kind
            ));
        }
    }
}

/// The caller-supplied rustls components (upstream #463, redesigned). The
/// crate still builds the `ClientConfig`, so the TLS versions and ALPN stay
/// its own (TLS-TRUST-4/5). Each handshake runs in memory against a rustls
/// server that allows TLS 1.2 and 1.3 and offers `tds/8.0`.
#[cfg(all(test, feature = "rustls"))]
mod component_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_rustls::rustls::{
        client::{ResolvesClientCert, WebPkiServerVerifier},
        server::WebPkiClientVerifier,
        sign::CertifiedKey,
        CertificateError, ClientConnection, ProtocolVersion, ServerConfig, ServerConnection,
    };

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docker/certs/mtls");

    fn chain(name: &str) -> Vec<CertificateDer<'static>> {
        CertificateDer::pem_file_iter(format!("{DIR}/{name}.pem"))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn key(name: &str) -> PrivateKeyDer<'static> {
        PrivateKeyDer::from_pem_file(format!("{DIR}/{name}.key")).unwrap()
    }

    fn test_roots() -> Arc<RootCertStore> {
        let mut roots = RootCertStore::empty();
        roots.add(chain("ca").remove(0)).unwrap();
        Arc::new(roots)
    }

    fn default_provider() -> Arc<CryptoProvider> {
        Arc::new(aws_lc_rs::default_provider())
    }

    #[test]
    fn the_fallback_provider_prefers_the_post_quantum_hybrid() {
        let mut config = config(crate::EncryptionLevel::Strict);
        config.trust_cert_ca_only(format!("{DIR}/ca.pem"));
        let client = client_config(&config).unwrap();
        let first = client.crypto_provider().kx_groups[0].name();
        assert_eq!(first, tokio_rustls::rustls::NamedGroup::X25519MLKEM768);

        let server = handshake(&config).unwrap();
        assert_eq!(
            server.negotiated_key_exchange_group().map(|g| g.name()),
            Some(tokio_rustls::rustls::NamedGroup::X25519MLKEM768)
        );
    }

    #[test]
    fn rustls_provider_precedence() {
        // install_default cannot be undone. Run this test alone in a
        // child process so other tests still exercise the fallback.
        const CHILD: &str = "MSSQL_TEST_PROVIDER_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("::rustls_provider_precedence")
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
            return;
        }

        let mut config = config(crate::EncryptionLevel::Strict);
        config.trust_cert_ca_only(format!("{DIR}/ca.pem"));
        aws_lc_rs::default_provider().install_default().unwrap();
        let installed = CryptoProvider::get_default().unwrap();
        let client = client_config(&config).unwrap();
        assert!(Arc::ptr_eq(client.crypto_provider(), installed));

        let explicit = default_provider();
        config.rustls_crypto_provider(explicit.clone());
        let client = client_config(&config).unwrap();
        assert!(Arc::ptr_eq(client.crypto_provider(), &explicit));
    }

    /// Verifies against the test CA, as `trust_cert_ca_only` would, and
    /// counts the certificates it was asked about.
    #[derive(Debug)]
    struct CountingVerifier {
        inner: Arc<WebPkiServerVerifier>,
        calls: AtomicUsize,
        reject: bool,
    }

    impl CountingVerifier {
        fn new(reject: bool) -> Arc<Self> {
            let inner =
                WebPkiServerVerifier::builder_with_provider(test_roots(), default_provider())
                    .build()
                    .unwrap();
            Arc::new(Self {
                inner,
                calls: AtomicUsize::new(0),
                reject,
            })
        }
    }

    impl ServerCertVerifier for CountingVerifier {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            intermediates: &[CertificateDer<'_>],
            server_name: &ServerName<'_>,
            ocsp_response: &[u8],
            now: UnixTime,
        ) -> Result<ServerCertVerified, RustlsError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.reject {
                return Err(RustlsError::InvalidCertificate(
                    CertificateError::ApplicationVerificationFailure,
                ));
            }
            self.inner.verify_server_cert(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                now,
            )
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, RustlsError> {
            self.inner.verify_tls12_signature(message, cert, dss)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, RustlsError> {
            self.inner.verify_tls13_signature(message, cert, dss)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.inner.supported_verify_schemes()
        }
    }

    /// Always offers the test client certificate.
    #[derive(Debug)]
    struct FixedResolver(Arc<CertifiedKey>);

    impl FixedResolver {
        fn new() -> Arc<Self> {
            let key = CertifiedKey::from_der(chain("client"), key("client"), &default_provider());
            Arc::new(Self(Arc::new(key.unwrap())))
        }
    }

    impl ResolvesClientCert for FixedResolver {
        fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
            Some(Arc::clone(&self.0))
        }

        fn has_certs(&self) -> bool {
            true
        }
    }

    fn server() -> ServerConnection {
        let client_verifier =
            WebPkiClientVerifier::builder_with_provider(test_roots(), default_provider())
                .allow_unauthenticated()
                .build()
                .unwrap();
        let mut config = ServerConfig::builder_with_provider(default_provider())
            .with_protocol_versions(tokio_rustls::rustls::ALL_VERSIONS)
            .unwrap()
            .with_client_cert_verifier(client_verifier)
            .with_single_cert(chain("server"), key("server"))
            .unwrap();
        config.alpn_protocols = vec![b"tds/8.0".to_vec()];
        ServerConnection::new(Arc::new(config)).unwrap()
    }

    /// Moves every pending TLS record one way.
    fn transfer(
        from: &mut impl std::ops::DerefMut<Target = tokio_rustls::rustls::ConnectionCommon<impl Sized>>,
        to: &mut impl std::ops::DerefMut<Target = tokio_rustls::rustls::ConnectionCommon<impl Sized>>,
    ) -> Result<bool, RustlsError> {
        let mut records = Vec::new();
        while from.wants_write() {
            from.write_tls(&mut records).unwrap();
        }
        let mut pending = &records[..];
        while !pending.is_empty() {
            to.read_tls(&mut pending).unwrap();
            to.process_new_packets()?;
        }
        Ok(!records.is_empty())
    }

    /// The handshake between `config`'s client and [`server`]: the server's
    /// view, or the first error either side hit.
    fn handshake(config: &Config) -> Result<ServerConnection, RustlsError> {
        let client_config =
            client_config(config).map_err(|e| RustlsError::General(e.to_string()))?;
        let mut client =
            ClientConnection::new(Arc::new(client_config), get_server_name(config).unwrap())?;
        let mut server = server();
        while client.is_handshaking() || server.is_handshaking() {
            let sent = transfer(&mut client, &mut server)?;
            let answered = transfer(&mut server, &mut client)?;
            assert!(sent || answered, "the handshake stalled");
        }
        Ok(server)
    }

    fn config(encryption: crate::EncryptionLevel) -> Config {
        let mut config = Config::new();
        config.host("localhost");
        config.encryption(encryption);
        config
    }

    #[test]
    fn default_trust_requires_at_least_one_parseable_platform_root() {
        let load = |certs| {
            let mut loaded = rustls_native_certs::CertificateResult::default();
            loaded.certs = certs;
            require_platform_roots(platform_roots(loaded))
        };
        let invalid = CertificateDer::from(vec![1, 2, 3]);
        assert!(matches!(load(vec![invalid.clone()]), Err(Error::Tls(_))));
        assert_eq!(load(vec![invalid, chain("ca").remove(0)]).unwrap().len(), 1);
    }

    #[test]
    fn builder_installs_both_certificate_callbacks() {
        let verifier = CountingVerifier::new(false);
        let config = Config::builder()
            .host("localhost")
            .rustls_server_cert_verifier(verifier.clone())
            .rustls_client_cert_resolver(FixedResolver::new())
            .build();
        assert!(format!("{config:?}").contains("RustlsResolver"));
        assert!(matches!(
            load_client_auth(config.client_cert.as_ref().unwrap()),
            Err(Error::Tls(_))
        ));
        let server = handshake(&config).unwrap();
        assert_eq!(verifier.calls.load(Ordering::SeqCst), 1);
        assert_eq!(server.peer_certificates().unwrap()[0], chain("client")[0]);
    }

    #[test]
    fn tls13_with_a_der_client_certificate_rejects_a_mismatched_key() {
        let path =
            super::handshake_error_tests::temporary_file("client.der", chain("client")[0].as_ref());
        let mut config = config(crate::EncryptionLevel::Strict);
        config.trust_cert();
        config.client_certificate(&path, format!("{DIR}/client.key"));
        let result = handshake(&config);
        config.client_certificate(&path, format!("{DIR}/server.key"));
        let mismatched = client_config(&config);
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            result.unwrap().protocol_version(),
            Some(ProtocolVersion::TLSv1_3)
        );
        assert!(matches!(mismatched, Err(Error::Tls(_))));
    }

    #[test]
    fn tls_versions_and_alpn_stay_the_crates() {
        for (encryption, version, alpn) in [
            (
                crate::EncryptionLevel::Required,
                ProtocolVersion::TLSv1_2,
                None,
            ),
            (
                crate::EncryptionLevel::Strict,
                ProtocolVersion::TLSv1_3,
                Some(&b"tds/8.0"[..]),
            ),
        ] {
            let verifier = CountingVerifier::new(false);
            let mut config = config(encryption);
            config.rustls_server_cert_verifier(verifier.clone());
            config.rustls_client_cert_resolver(FixedResolver::new());
            config.rustls_crypto_provider(default_provider());

            let server = handshake(&config).unwrap();
            assert_eq!(server.protocol_version(), Some(version), "{encryption:?}");
            assert_eq!(server.alpn_protocol(), alpn, "{encryption:?}");
            assert_eq!(verifier.calls.load(Ordering::SeqCst), 1, "{encryption:?}");
            let presented = server.peer_certificates().and_then(|c| c.first());
            assert_eq!(presented, chain("client").first(), "{encryption:?}");
        }
    }

    #[test]
    fn a_rejecting_verifier_fails_the_handshake() {
        let verifier = CountingVerifier::new(true);
        let mut config = config(crate::EncryptionLevel::Strict);
        config.rustls_server_cert_verifier(verifier.clone());
        let err = handshake(&config).unwrap_err();
        assert!(
            matches!(
                err,
                RustlsError::InvalidCertificate(CertificateError::ApplicationVerificationFailure)
            ),
            "{err:?}"
        );
        assert_eq!(verifier.calls.load(Ordering::SeqCst), 1);
    }

    /// The handshake error isn't rewritten with remedies that would
    /// conflict with the caller's verifier.
    #[test]
    fn a_verifier_rejection_gets_no_trust_hint() {
        let verifier: Arc<dyn ServerCertVerifier> = CountingVerifier::new(true);
        let err = io::Error::new(
            io::ErrorKind::InvalidData,
            RustlsError::InvalidCertificate(CertificateError::ApplicationVerificationFailure),
        );
        let msg = map_handshake_error(err, &TrustConfig::RustlsVerifier(verifier)).to_string();
        assert!(!msg.contains("trust_cert"), "{msg}");
    }

    #[test]
    fn the_configured_provider_is_used() {
        use tokio_rustls::rustls::crypto::aws_lc_rs::cipher_suite;
        let only_chacha = CryptoProvider {
            cipher_suites: vec![
                cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
                cipher_suite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
                cipher_suite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
            ],
            ..aws_lc_rs::default_provider()
        };
        for encryption in [
            crate::EncryptionLevel::Required,
            crate::EncryptionLevel::Strict,
        ] {
            let mut config = config(encryption);
            config.rustls_server_cert_verifier(CountingVerifier::new(false));
            config.rustls_crypto_provider(Arc::new(only_chacha.clone()));
            let server = handshake(&config).unwrap();
            let suite = server.negotiated_cipher_suite().unwrap().suite();
            assert!(
                format!("{suite:?}").contains("CHACHA20"),
                "{encryption:?}: {suite:?}"
            );
        }
    }

    /// A provider without TLS 1.2 can't serve the TDS 7.x handshake. The
    /// crate doesn't fall back to 1.3 for it.
    #[test]
    fn a_tls13_only_provider_is_an_error_below_strict() {
        use tokio_rustls::rustls::crypto::aws_lc_rs::cipher_suite;
        let tls13_only = CryptoProvider {
            cipher_suites: vec![cipher_suite::TLS13_AES_128_GCM_SHA256],
            ..aws_lc_rs::default_provider()
        };
        let mut config = config(crate::EncryptionLevel::Required);
        config.rustls_crypto_provider(Arc::new(tls13_only));
        assert!(matches!(client_config(&config), Err(Error::Tls(_))));
    }

    #[test]
    #[should_panic(expected = "mutually exclusive")]
    fn a_verifier_after_trust_cert_panics() {
        let mut config = Config::new();
        config.trust_cert();
        config.rustls_server_cert_verifier(Arc::new(NoCertVerifier));
    }

    #[test]
    #[should_panic(expected = "mutually exclusive")]
    fn trust_cert_ca_after_a_verifier_panics() {
        let mut config = Config::new();
        config.rustls_server_cert_verifier(Arc::new(NoCertVerifier));
        config.trust_cert_ca("ca.pem");
    }

    #[test]
    #[should_panic(expected = "mutually exclusive")]
    fn a_verifier_after_a_connection_string_trust_key_panics() {
        let mut config =
            Config::from_ado_string("server=tcp:localhost;TrustServerCertificate=true").unwrap();
        config.rustls_server_cert_verifier(Arc::new(NoCertVerifier));
    }

    #[test]
    #[should_panic(expected = "mutually exclusive")]
    fn a_resolver_after_client_certificate_panics() {
        let mut config = Config::new();
        config.client_certificate("client.pem", "client.key");
        config.rustls_client_cert_resolver(FixedResolver::new());
    }

    #[test]
    #[should_panic(expected = "mutually exclusive")]
    fn client_certificate_after_a_resolver_panics() {
        let mut config = Config::new();
        config.rustls_client_cert_resolver(FixedResolver::new());
        config.client_certificate("client.pem", "client.key");
    }

    #[test]
    fn a_connection_string_without_trust_keys_takes_a_verifier() {
        let mut config =
            Config::from_ado_string("server=tcp:localhost;TrustServerCertificate=false").unwrap();
        config.rustls_server_cert_verifier(CountingVerifier::new(false));
        assert!(matches!(config.trust, TrustConfig::RustlsVerifier(_)));
        assert!(format!("{config:?}").contains("RustlsVerifier"));
    }

    /// LOG-5: choosing a trust configuration is routine and logs at DEBUG;
    /// only skipping validation (`trust_cert`) is a WARN.
    #[test]
    fn trust_configuration_events_are_debug_except_trust_all() {
        use std::sync::Mutex;
        use tracing::{span, Event, Metadata, Subscriber};

        #[derive(Default)]
        struct Capture(Mutex<Vec<(Level, String)>>);

        impl Subscriber for Capture {
            fn enabled(&self, meta: &Metadata<'_>) -> bool {
                meta.is_event()
            }
            fn event(&self, event: &Event<'_>) {
                let level = *event.metadata().level();
                let mut seen = self.0.lock().unwrap();
                event.record(
                    &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                        if field.name() == "message" {
                            seen.push((level, format!("{value:?}")));
                        }
                    },
                );
            }
            fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
                unreachable!()
            }
            fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
            fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
            fn enter(&self, _: &span::Id) {}
            fn exit(&self, _: &span::Id) {}
        }

        fn events(config: &Config) -> Vec<(Level, String)> {
            // See connection.rs's result_token_traces_omit_data_values for
            // why a second, silent dispatcher is kept alive.
            let _silent = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
            let capture = Arc::new(Capture::default());
            let _guard = tracing::subscriber::set_default(capture.clone());
            client_config(config).unwrap();
            let seen = capture.0.lock().unwrap().clone();
            seen
        }

        let default = events(&Config::new());
        assert!(
            default.iter().any(|(level, m)| *level == Level::DEBUG
                && m.contains("Using default trust configuration")),
            "{default:?}"
        );

        let mut verifier = Config::new();
        verifier.rustls_server_cert_verifier(CountingVerifier::new(false));
        verifier.rustls_client_cert_resolver(FixedResolver::new());
        let verifier = events(&verifier);
        assert!(verifier
            .iter()
            .any(|(level, m)| *level == Level::DEBUG && m.contains("client certificate resolver")));
        let mut files = Config::new();
        files.client_certificate(format!("{DIR}/client.pem"), format!("{DIR}/client.key"));
        assert!(events(&files)
            .iter()
            .any(|(level, m)| *level == Level::DEBUG
                && m.contains("Presenting a client certificate")));
        assert!(
            verifier
                .iter()
                .any(|(level, m)| *level == Level::DEBUG
                    && m.contains("caller's certificate verifier")),
            "{verifier:?}"
        );

        for seen in [&default, &verifier] {
            assert!(
                seen.iter().all(|(level, _)| *level >= Level::DEBUG),
                "an event above DEBUG: {seen:?}"
            );
        }

        let mut trust_all = Config::new();
        trust_all.trust_cert();
        let trust_all = events(&trust_all);
        assert!(
            trust_all
                .iter()
                .any(|(level, m)| *level == Level::WARN && m.contains("without validation")),
            "{trust_all:?}"
        );
    }
}
