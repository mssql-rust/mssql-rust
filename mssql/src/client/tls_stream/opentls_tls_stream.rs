use super::{load_ca_certs, CaCertEncoding};
use crate::{
    client::{
        config::{ClientCertSource, Config},
        TrustConfig,
    },
    error::{Error, IoErrorKind},
};
use futures_util::io::{AsyncRead, AsyncWrite};
pub(crate) use opentls::async_io::{TlsConnector, TlsStream};
use opentls::Certificate;
use std::fs;
use tracing::{event, Level};

/// The mutual-TLS identity for `Config::client_certificate_pkcs12`. Only
/// PKCS#12 is supported by this backend. Ported from upstream Tiberius
/// 4a212e7.
fn load_identity(source: &ClientCertSource) -> crate::Result<opentls::Identity> {
    match source {
        ClientCertSource::Pkcs12 { path, password } => {
            let buf = fs::read(path).map_err(|e| Error::Io {
                kind: IoErrorKind::InvalidData,
                message: format!("Could not read PKCS#12 identity {}: {e}", path.display()),
            })?;
            Ok(opentls::Identity::from_pkcs12(&buf, password)?)
        }
        ClientCertSource::CertAndKey { .. } => Err(Error::Tls(
            "the vendored-openssl backend only supports PKCS#12 client certificates; use \
             `Config::client_certificate_pkcs12`"
                .into(),
        )),
    }
}

pub(crate) async fn create_tls_stream<S: AsyncRead + AsyncWrite + Unpin + Send>(
    config: &Config,
    stream: S,
) -> crate::Result<TlsStream<S>> {
    // Configure opentls's synchronous builder: only it exposes
    // `disable_built_in_roots`, which `trust_cert_ca*_only` needs
    // (upstream Tiberius issue #471). The async connector converts from it.
    let mut builder = opentls::sync_io::TlsConnector::builder();

    if config.encryption == crate::EncryptionLevel::Strict {
        // Not fatal: SQL Server infers TDS 8.0 purely from the TLS
        // handshake happening before any TDS bytes, independent of ALPN
        // (see `EncryptionLevel::Strict`'s doc comment).
        event!(
            Level::WARN,
            "vendored-openssl does not support requesting the TDS 8.0 ALPN protocol; proceeding without it. SQL Server will still recognize TDS 8.0 from the handshake ordering alone."
        );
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
