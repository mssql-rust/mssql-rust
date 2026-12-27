//! The vendored-openssl backend, on the `openssl` crate directly.
//!
//! `opentls` 0.2.1 can't do what TLS-TRUST-4 needs: its build script that
//! enables `max_protocol_version` is missing from the published crate, so
//! the cap is a no-op, and it doesn't expose ALPN. So the connector is built
//! here, and the handshake and records run on an `SslStream` over in-memory
//! buffers (`BioBuf`): OpenSSL reads and writes those synchronously, and
//! `TlsStream` moves the bytes between them and the async transport. No
//! `unsafe` is needed, and a whole handshake flight reaches the transport
//! as one write.

use super::{load_ca_certs, CaCertEncoding};
use crate::{
    client::{
        config::{ClientCertSource, Config},
        TrustConfig,
    },
    error::{Error, IoErrorKind},
};
use futures_util::{
    io::{AsyncRead, AsyncWrite},
    ready,
};
use openssl::{
    pkcs12::Pkcs12,
    ssl::{
        ErrorCode, SslConnector, SslConnectorBuilder, SslMethod, SslStream, SslVerifyMode,
        SslVersion,
    },
    x509::{store::X509StoreBuilder, X509VerifyResult, X509},
};
use std::{
    collections::VecDeque,
    fmt, fs,
    io::{self, Read, Write},
    pin::Pin,
    task::{Context, Poll},
};
use tracing::{event, Level};

fn tls_error(context: &str, e: impl fmt::Display) -> Error {
    Error::Tls(format!("{context}: {e}"))
}

/// The mutual-TLS identity for `Config::client_certificate_pkcs12`. Only
/// PKCS#12 is supported by this backend. Ported from upstream Tiberius
/// 4a212e7.
fn load_identity(
    source: &ClientCertSource,
    builder: &mut SslConnectorBuilder,
) -> crate::Result<()> {
    match source {
        ClientCertSource::Pkcs12 { path, password } => {
            let buf = fs::read(path).map_err(|e| Error::Io {
                kind: IoErrorKind::InvalidData,
                message: format!("Could not read PKCS#12 identity {}: {e}", path.display()),
            })?;
            let parsed = Pkcs12::from_der(&buf)
                .and_then(|p| p.parse2(password))
                .map_err(|e| tls_error("could not read the PKCS#12 identity", e))?;
            let (Some(cert), Some(key)) = (parsed.cert, parsed.pkey) else {
                return Err(Error::Tls(
                    "the PKCS#12 identity has no certificate or no private key".into(),
                ));
            };
            builder
                .set_certificate(&cert)
                .and_then(|()| builder.set_private_key(&key))
                .map_err(|e| tls_error("could not use the PKCS#12 identity", e))?;
            for extra in parsed.ca.iter().flatten().rev() {
                builder
                    .add_extra_chain_cert(extra.to_owned())
                    .map_err(|e| tls_error("could not use the PKCS#12 identity", e))?;
            }
            Ok(())
        }
        ClientCertSource::CertAndKey { .. } => Err(Error::Tls(
            "the vendored-openssl backend only supports PKCS#12 client certificates; use \
             `Config::client_certificate_pkcs12`"
                .into(),
        )),
    }
}

/// The `SslConnector` for `config`: versions and ALPN (TLS-TRUST-4), trust
/// roots and the client identity.
fn connector(config: &Config) -> crate::Result<SslConnector> {
    let err = |e| tls_error("could not configure OpenSSL", e);
    let mut builder = SslConnector::builder(SslMethod::tls_client()).map_err(err)?;

    // TLS 1.2 at least, and only Strict (TDS 8.0) may offer 1.3: below
    // Strict the handshake is wrapped in TDS PRELOGIN packets, which TLS 1.3
    // breaks. Strict asks for the `tds/8.0` ALPN protocol.
    builder
        .set_min_proto_version(Some(SslVersion::TLS1_2))
        .map_err(err)?;
    if config.encryption == crate::EncryptionLevel::Strict {
        let name = super::TDS_ALPN_PROTOCOL_NAME.as_bytes();
        let mut wire = vec![u8::try_from(name.len()).expect("a short ALPN name")];
        wire.extend_from_slice(name);
        builder.set_alpn_protos(&wire).map_err(err)?;
    } else {
        builder
            .set_max_proto_version(Some(SslVersion::TLS1_2))
            .map_err(err)?;
    }

    // The vendored OpenSSL's compiled-in certificate paths rarely exist on
    // the host, so add the system's, as opentls did, but without setting
    // process environment variables.
    // openssl-probe 0.2 can report several certificate directories.
    let probe = openssl_probe::probe();
    if let Some(file) = probe.cert_file.as_deref() {
        builder
            .load_verify_locations(Some(file), None)
            .map_err(err)?;
    }
    for dir in &probe.cert_dir {
        builder
            .load_verify_locations(None, Some(dir))
            .map_err(err)?;
    }

    if let Some(ca) = load_ca_certs(&config.trust)? {
        if ca.only {
            // Only the configured CA(s): no system roots.
            event!(
                Level::DEBUG,
                "Trusting only the configured CA certificates."
            );
            builder.set_cert_store(X509StoreBuilder::new().map_err(err)?.build());
        }
        for block in &ca.blocks {
            let cert = match ca.encoding {
                CaCertEncoding::Pem => X509::from_pem(block),
                CaCertEncoding::Der => X509::from_der(block),
            }
            .map_err(|e| tls_error("could not read a CA certificate", e))?;
            // Vendored OpenSSL accepts an existing certificate. Any error
            // here means the requested trust store could not be configured.
            builder
                .cert_store_mut()
                .add_cert(cert)
                .map_err(|e| tls_error("could not add a CA certificate", e))?;
        }
    }

    if let Some(source) = &config.client_cert {
        event!(
            Level::DEBUG,
            "Presenting a client certificate for mutual TLS."
        );
        load_identity(source, &mut builder)?;
    }

    Ok(builder.build())
}

pub(crate) async fn create_tls_stream<S: AsyncRead + AsyncWrite + Unpin + Send>(
    config: &Config,
    stream: S,
) -> crate::Result<TlsStream<S>> {
    let connector = connector(config)?;
    let err = |e| tls_error("could not configure OpenSSL", e);
    let mut ssl = connector.configure().map_err(err)?;

    match &config.trust {
        TrustConfig::TrustAll => {
            event!(
                Level::WARN,
                "Trusting the server certificate without validation."
            );
            ssl.set_verify(SslVerifyMode::NONE);
            ssl.set_verify_hostname(false);
            ssl.set_use_server_name_indication(false);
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
    let ssl = ssl.into_ssl(domain).map_err(err)?;
    let ssl = SslStream::new(ssl, BioBuf::default()).map_err(err)?;
    let mut tls = TlsStream { inner: stream, ssl };

    let handshake = futures_util::future::poll_fn(|cx| {
        ready!(tls.poll_ssl(cx, |ssl| ssl.connect()))?;
        ready!(tls.poll_send(cx))?;
        Pin::new(&mut tls.inner).poll_flush(cx)
    })
    .await;
    if let Err(e) = handshake {
        let verify = tls.ssl.ssl().verify_result();
        return Err(if verify == X509VerifyResult::OK {
            tls_error("the TLS handshake failed", e)
        } else {
            Error::Tls(format!(
                "the server's certificate was rejected during the TLS handshake: {}",
                verify.error_string()
            ))
        });
    }
    Ok(tls)
}

/// The in-memory transport OpenSSL reads and writes: ciphertext from the
/// server waits in `incoming`, ciphertext for it in `outgoing`. Reading
/// with nothing buffered is `WouldBlock`, which OpenSSL reports as
/// `WANT_READ`.
#[derive(Debug, Default)]
struct BioBuf {
    incoming: VecDeque<u8>,
    outgoing: Vec<u8>,
    eof: bool,
}

impl Read for BioBuf {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.incoming.is_empty() && !self.eof {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.incoming.read(buf)
    }
}

impl Write for BioBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.outgoing.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A TLS session over the async transport `S`.
pub(crate) struct TlsStream<S> {
    inner: S,
    ssl: SslStream<BioBuf>,
}

impl<S> fmt::Debug for TlsStream<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsStream").finish_non_exhaustive()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> TlsStream<S> {
    pub(crate) fn get_mut(&mut self) -> &mut S {
        &mut self.inner
    }

    /// Writes all buffered ciphertext to the transport.
    fn poll_send(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let outgoing = &mut self.ssl.get_mut().outgoing;
        while !outgoing.is_empty() {
            let written = ready!(Pin::new(&mut self.inner).poll_write(cx, outgoing))?;
            if written == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            outgoing.drain(..written);
        }
        Poll::Ready(Ok(()))
    }

    /// Reads what the transport has into the buffer for OpenSSL.
    fn poll_receive(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut buf = [0u8; 16 * 1024];
        let read = ready!(Pin::new(&mut self.inner).poll_read(cx, &mut buf))?;
        let bio = self.ssl.get_mut();
        if read == 0 {
            bio.eof = true;
        } else {
            bio.incoming.extend(&buf[..read]);
        }
        Poll::Ready(Ok(()))
    }

    /// Runs an OpenSSL operation until it needs no more transport I/O. Each
    /// operation can be retried after `WANT_READ`/`WANT_WRITE`, so a
    /// `Pending` here repeats it on the next poll.
    fn poll_ssl<T>(
        &mut self,
        cx: &mut Context<'_>,
        mut op: impl FnMut(&mut SslStream<BioBuf>) -> Result<T, openssl::ssl::Error>,
    ) -> Poll<io::Result<T>> {
        loop {
            match op(&mut self.ssl) {
                Ok(value) => return Poll::Ready(Ok(value)),
                Err(e) if e.code() == ErrorCode::WANT_READ => {
                    // The peer is waiting for what we wrote: send it first.
                    ready!(self.poll_send(cx))?;
                    ready!(Pin::new(&mut self.inner).poll_flush(cx))?;
                    if self.ssl.get_ref().eof {
                        return Poll::Ready(Err(io::ErrorKind::UnexpectedEof.into()));
                    }
                    ready!(self.poll_receive(cx))?;
                }
                Err(e) if e.code() == ErrorCode::WANT_WRITE => {
                    ready!(self.poll_send(cx))?;
                }
                Err(e) => {
                    return Poll::Ready(Err(match e.into_io_error() {
                        Ok(io) => io,
                        Err(e) => io::Error::other(e),
                    }))
                }
            }
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for TlsStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // Anything OpenSSL wrote while reading (a TLS 1.3 key update, say)
        // goes out when it can; it doesn't hold up the read.
        if let Poll::Ready(Err(e)) = this.poll_send(cx) {
            return Poll::Ready(Err(e));
        }
        this.poll_ssl(cx, |ssl| match ssl.ssl_read(buf) {
            // close_notify, or the transport ended: end of stream.
            Err(e) if e.code() == ErrorCode::ZERO_RETURN => Ok(0),
            Err(e) if e.code() == ErrorCode::SYSCALL && e.io_error().is_none() => Ok(0),
            other => other,
        })
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for TlsStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // Send the last write's ciphertext before taking more.
        ready!(this.poll_send(cx))?;
        let written = ready!(this.poll_ssl(cx, |ssl| ssl.ssl_write(buf)))?;
        // `buf` is encrypted and buffered now; if the transport isn't ready,
        // poll_flush (or the next write) sends it.
        if let Poll::Ready(Err(e)) = this.poll_send(cx) {
            return Poll::Ready(Err(e));
        }
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_send(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_close(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        // Best effort close_notify; the transport is closed either way.
        let _ = this.ssl.shutdown();
        ready!(this.poll_send(cx))?;
        Pin::new(&mut this.inner).poll_close(cx)
    }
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
    fn vendored_store_accepts_duplicate_roots() {
        let cert = X509::from_pem(&std::fs::read(fixture("ca.pem")).unwrap()).unwrap();
        let mut store = X509StoreBuilder::new().unwrap();
        store.add_cert(cert.clone()).unwrap();
        store.add_cert(cert).unwrap();
    }

    #[test]
    fn pkcs12_identity_loads_and_a_wrong_password_fails() {
        let ok = ClientCertSource::Pkcs12 {
            path: fixture("client.p12"),
            password: zeroize::Zeroizing::new("test-password".into()),
        };
        let mut builder = SslConnector::builder(SslMethod::tls_client()).unwrap();
        assert!(load_identity(&ok, &mut builder).is_ok());

        let bad = ClientCertSource::Pkcs12 {
            path: fixture("client.p12"),
            password: zeroize::Zeroizing::new("wrong".into()),
        };
        assert!(load_identity(&bad, &mut builder).is_err());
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
    async fn strict_asks_for_tds_8_alpn_and_offers_tls_1_3() {
        let offer = offer(crate::EncryptionLevel::Strict).await;
        assert_eq!(vec![b"tds/8.0".to_vec()], offer.alpn, "{offer:?}");
        assert!(offer.versions.contains(&0x0303), "{offer:?}");
        assert!(offer.versions.iter().all(|v| *v >= 0x0303), "{offer:?}");
        assert!(offer.versions.contains(&0x0304), "{offer:?}");
    }
}
