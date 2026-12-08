use super::{load_ca_certs, CaCertEncoding};
use crate::{
    client::{
        config::{ClientCertSource, Config},
        TrustConfig,
    },
    error::{Error, IoErrorKind},
};
pub(crate) use async_native_tls::TlsStream;
use async_native_tls::{Certificate, Identity, TlsConnector};
use futures_util::io::{AsyncRead, AsyncWrite};
use native_tls_crate as native_tls;
use std::fs;
use tracing::{event, Level};

/// The mutual-TLS identity for `Config::client_certificate[_pkcs12]`.
/// Ported from upstream Tiberius 4a212e7.
fn load_identity(source: &ClientCertSource) -> crate::Result<Identity> {
    let read = |path: &std::path::Path, what: &str| {
        fs::read(path).map_err(|e| Error::Io {
            kind: IoErrorKind::InvalidData,
            message: format!("Could not read client {what} {}: {e}", path.display()),
        })
    };
    match source {
        ClientCertSource::CertAndKey { cert, key } => {
            // native-tls takes a PEM certificate and PKCS#8 PEM key.
            Ok(Identity::from_pkcs8(
                &read(cert, "certificate")?,
                &read(key, "private key")?,
            )?)
        }
        ClientCertSource::Pkcs12 { path, password } => Ok(Identity::from_pkcs12(
            &read(path, "PKCS#12 identity")?,
            password,
        )?),
    }
}

pub(crate) async fn create_tls_stream<S: AsyncRead + AsyncWrite + Unpin + Send>(
    config: &Config,
    stream: S,
) -> crate::Result<TlsStream<S>> {
    // Configure native-tls's own builder: only it exposes
    // `disable_built_in_roots`, which `trust_cert_ca*_only` needs
    // (upstream Tiberius issue #471). async-native-tls converts from it.
    let mut builder = native_tls::TlsConnector::builder();

    // TLS-TRUST-4: TLS 1.2 at least, and only Strict (TDS 8.0) may offer
    // 1.3. Below Strict the handshake is wrapped in TDS PRELOGIN packets,
    // which TLS 1.3 breaks.
    builder.min_protocol_version(Some(native_tls::Protocol::Tlsv12));
    if config.encryption != crate::EncryptionLevel::Strict {
        builder.max_protocol_version(Some(native_tls::Protocol::Tlsv12));
    }

    if config.encryption == crate::EncryptionLevel::Strict {
        // Request the `tds/8.0` ALPN protocol, as the rustls backend does.
        // Ported from upstream Tiberius dd6d913.
        builder.request_alpns(&[super::TDS_ALPN_PROTOCOL_NAME]);
    }

    if let Some(ca) = load_ca_certs(&config.trust)? {
        for block in &ca.blocks {
            let cert = match ca.encoding {
                CaCertEncoding::Pem => Certificate::from_pem(block)?,
                CaCertEncoding::Der => Certificate::from_der(block)?,
            };
            builder.add_root_certificate(cert);
        }
        if ca.only {
            // Only the configured CA(s): no system roots.
            event!(
                Level::DEBUG,
                "Trusting only the configured CA certificates."
            );
            builder.disable_built_in_roots(true);
        }
    }

    match &config.trust {
        TrustConfig::TrustAll => {
            event!(
                Level::WARN,
                "Trusting the server certificate without validation."
            );

            builder.danger_accept_invalid_certs(true);
            builder.danger_accept_invalid_hostnames(true);
            builder.use_sni(false);
        }
        TrustConfig::Default => {
            event!(Level::DEBUG, "Using default trust configuration.");
        }
        _ => (),
    }

    let domain = config
        .host_name_in_certificate
        .as_deref()
        .unwrap_or_else(|| config.get_host());

    if let Some(source) = &config.client_cert {
        event!(
            Level::DEBUG,
            "Presenting a client certificate for mutual TLS."
        );
        builder.identity(load_identity(source)?);
    }

    Ok(TlsConnector::from(builder).connect(domain, stream).await?)
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("docker/certs/mtls")
            .join(name)
    }

    #[test]
    fn pkcs12_identity_loads_and_a_wrong_password_fails() {
        let ok = ClientCertSource::Pkcs12 {
            path: fixture("client.p12"),
            password: zeroize::Zeroizing::new("test-password".into()),
        };
        assert!(load_identity(&ok).is_ok());

        let bad = ClientCertSource::Pkcs12 {
            path: fixture("client.p12"),
            password: zeroize::Zeroizing::new("wrong".into()),
        };
        assert!(load_identity(&bad).is_err());
    }
}

#[cfg(test)]
mod pem_identity_tests {
    use super::*;

    #[test]
    fn pem_certificate_and_pkcs8_key_load() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docker/certs/mtls");
        let source = ClientCertSource::CertAndKey {
            cert: dir.join("client.pem"),
            key: dir.join("client.key"),
        };
        assert!(load_identity(&source).is_ok());
    }
}

/// TLS-TRUST-4: what each encryption level offers, read from the ClientHello.
#[cfg(test)]
mod client_hello_tests {
    use super::*;
    use crate::client::tls_stream::client_hello::{parse, Offer, Recorder};

    async fn offer(level: crate::EncryptionLevel) -> Offer {
        let mut config = Config::new();
        config.host("localhost");
        config.encryption(level);
        let recorder = Recorder::default();
        let wire = recorder.0.clone();
        assert!(create_tls_stream(&config, recorder).await.is_err());
        let wire = wire.lock().unwrap();
        parse(&wire)
    }

    #[tokio::test]
    async fn below_strict_offers_only_tls_1_2_and_no_alpn() {
        for level in [
            crate::EncryptionLevel::Off,
            crate::EncryptionLevel::Required,
        ] {
            let offer = offer(level).await;
            assert_eq!(vec![0x0303], offer.versions, "{level:?}: {offer:?}");
            assert!(offer.alpn.is_empty(), "{level:?}: {offer:?}");
        }
    }

    #[tokio::test]
    async fn strict_asks_for_tds_8_alpn() {
        let offer = offer(crate::EncryptionLevel::Strict).await;
        assert_eq!(vec![b"tds/8.0".to_vec()], offer.alpn, "{offer:?}");
        assert!(offer.versions.contains(&0x0303), "{offer:?}");
        assert!(offer.versions.iter().all(|v| *v >= 0x0303), "{offer:?}");
        // Secure Transport (macOS) stops at TLS 1.2; elsewhere 1.3 may be
        // offered too, which Strict allows.
    }
}
