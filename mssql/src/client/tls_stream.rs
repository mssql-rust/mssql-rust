use crate::Config;
use futures_util::io::{AsyncRead, AsyncWrite};

/// The ALPN protocol identifier SQL Server uses to recognize a TDS 8.0
/// ("strict" encryption) connection during the TLS handshake. Requesting
/// it is optional - SQL Server infers TDS 8.0 purely from receiving a TLS
/// ClientHello before any TDS bytes at all (see
/// [`crate::EncryptionLevel::Strict`]). All three backends request it.
///
/// Gated so it's only compiled where a backend that uses it is the active
/// one: rustls wins the backend priority order (`rustls` /
/// `rustls-no-provider` > `vendored-openssl` > `native-tls`, see #308)
/// whenever it's enabled, and `native-tls` only when neither of the others is.
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
pub(crate) const TDS_ALPN_PROTOCOL_NAME: &str = "tds/8.0";

/// Reads the first ClientHello a TLS backend writes, for tests that check
/// what each encryption level offers (TLS-TRUST-4).
/// Compiled only with the backends whose tests use it: `cfg_if!` below picks
/// rustls first, so with every feature on neither of them is built.
#[cfg(all(
    test,
    not(feature = "rustls-no-provider"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]
pub(crate) mod client_hello {
    use futures_util::io::{AsyncRead, AsyncWrite};
    use std::{
        io,
        pin::Pin,
        sync::{Arc, Mutex},
        task::{Context, Poll},
    };

    /// A transport that keeps what is written and is at end of stream, so a
    /// handshake sends its ClientHello and then fails.
    #[derive(Default)]
    pub(crate) struct Recorder(pub(crate) Arc<Mutex<Vec<u8>>>);

    impl AsyncRead for Recorder {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(0))
        }
    }

    impl AsyncWrite for Recorder {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// The TLS versions (from `supported_versions`, else `legacy_version`)
    /// and ALPN protocols a ClientHello offers.
    #[derive(Debug, Default, PartialEq)]
    pub(crate) struct Offer {
        pub(crate) versions: Vec<u16>,
        pub(crate) alpn: Vec<Vec<u8>>,
    }

    pub(crate) fn parse(wire: &[u8]) -> Offer {
        struct Reader<'a>(&'a [u8]);
        impl<'a> Reader<'a> {
            fn take(&mut self, n: usize) -> &'a [u8] {
                let (head, tail) = self.0.split_at(n);
                self.0 = tail;
                head
            }
            fn u8(&mut self) -> usize {
                usize::from(self.take(1)[0])
            }
            fn u16(&mut self) -> usize {
                let b = self.take(2);
                usize::from(u16::from_be_bytes([b[0], b[1]]))
            }
            fn vec8(&mut self) -> &'a [u8] {
                let n = self.u8();
                self.take(n)
            }
            fn vec16(&mut self) -> &'a [u8] {
                let n = self.u16();
                self.take(n)
            }
        }

        let mut r = Reader(wire);
        assert_eq!(0x16, r.u8(), "not a handshake record");
        r.take(2);
        let mut record = Reader(r.vec16());
        assert_eq!(1, record.u8(), "not a ClientHello");
        record.take(3);
        let legacy = record.u16() as u16;
        record.take(32);
        let n = record.u8();
        record.take(n);
        let n = record.u16();
        record.take(n);
        let n = record.u8();
        record.take(n);

        let mut offer = Offer::default();
        if !record.0.is_empty() {
            let mut extensions = Reader(record.vec16());
            while !extensions.0.is_empty() {
                let ty = extensions.u16();
                let mut data = Reader(extensions.vec16());
                match ty {
                    0x002b => {
                        let mut list = Reader(data.vec8());
                        while !list.0.is_empty() {
                            offer.versions.push(list.u16() as u16);
                        }
                    }
                    0x0010 => {
                        let mut list = Reader(data.vec16());
                        while !list.0.is_empty() {
                            offer.alpn.push(list.vec8().to_vec());
                        }
                    }
                    _ => {}
                }
            }
        }
        if offer.versions.is_empty() {
            offer.versions.push(legacy);
        }
        // GREASE values (0x?a?a) aren't versions.
        offer.versions.retain(|v| v & 0x0f0f != 0x0a0a);
        offer
    }
}

/// Splits a byte buffer holding one or more concatenated PEM-encoded X.509
/// certificates (a "CA bundle", e.g. curl's `ca-bundle.crt`) into the
/// individual `-----BEGIN CERTIFICATE----- ... -----END CERTIFICATE-----`
/// blocks, each still including its own BEGIN/END markers - the form
/// `native-tls`'s and `vendored-openssl`'s `Certificate::from_pem` each
/// expect (unlike rustls, whose `pki_types::pem::PemObject::pem_slice_iter`
/// natively iterates a multi-certificate PEM buffer, so it needs no
/// equivalent helper).
///
/// Only matches the `CERTIFICATE` PEM label specifically, not any
/// `-----BEGIN` marker, so a bundle file that also happens to contain
/// other PEM block types (private keys, CRLs, etc.) doesn't get
/// misinterpreted as certificate data.
// Matches exactly the condition under which `native_tls_stream`/
// `opentls_tls_stream` (this function's only callers) are the active
// backend module below - i.e. rustls is not enabled, since rustls takes
// priority whenever more than one TLS feature is enabled at once (see the
// `cfg_if!` below). Gating on the bare feature flags instead (`native-tls`
// or `vendored-openssl`) would make this dead code whenever rustls is
// additionally enabled, since Cargo's additive `--features` means
// `--features=rustls` alone still leaves the default `native-tls` feature
// on too.
#[cfg(all(
    not(feature = "rustls-no-provider"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]
#[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
pub(crate) fn split_pem_certs(bundle: &[u8]) -> impl Iterator<Item = &[u8]> {
    const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
    const END: &[u8] = b"-----END CERTIFICATE-----";

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    let mut rest = bundle;

    std::iter::from_fn(move || {
        let start = find(rest, BEGIN)?;
        let after_begin = &rest[start + BEGIN.len()..];

        let Some(end_offset) = find(after_begin, END) else {
            // A BEGIN with no matching END: not a well-formed bundle: stop
            // rather than yield a truncated/garbage block.
            rest = &[];
            return None;
        };

        let block_end = start + BEGIN.len() + end_offset + END.len();
        let block = &rest[start..block_end];
        rest = &rest[block_end..];

        Some(block)
    })
}

/// How a [`CaCerts`] block is encoded.
#[cfg(all(
    not(feature = "rustls-no-provider"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaCertEncoding {
    Pem,
    Der,
}

/// The CA certificates a `trust_cert_ca*` setting names, read and split
/// once for the native-tls and vendored-openssl backends.
#[cfg(all(
    not(feature = "rustls-no-provider"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]
#[derive(Debug)]
pub(crate) struct CaCerts {
    /// One certificate per block, never empty.
    pub(crate) blocks: Vec<Vec<u8>>,
    pub(crate) encoding: CaCertEncoding,
    /// `true` for the `_only` settings: trust these certificates and not
    /// the system roots (spec/tls-trust-configuration TLS-TRUST-3).
    pub(crate) only: bool,
}

/// Reads the CA certificates for `trust`, or `None` when the setting names
/// none (`Default`, `TrustAll`). A file or bundle holding no certificate is
/// an error, not an empty trust set (TLS-TRUST-3).
#[cfg(all(
    not(feature = "rustls-no-provider"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]
pub(crate) fn load_ca_certs(trust: &crate::client::TrustConfig) -> crate::Result<Option<CaCerts>> {
    use crate::client::TrustConfig;
    use crate::error::{Error, IoErrorKind};

    // A certificate cut off before its end marker must not be dropped in
    // silence: that would trust fewer authorities than the bundle names.
    let pem_blocks = |buf: &[u8]| -> crate::Result<Vec<Vec<u8>>> {
        const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
        let blocks: Vec<Vec<u8>> = split_pem_certs(buf).map(<[u8]>::to_vec).collect();
        let begun = buf.windows(BEGIN.len()).filter(|w| *w == BEGIN).count();

        if begun != blocks.len() {
            return Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                message: "CA certificate bundle holds a certificate with no end marker".to_string(),
            });
        }
        Ok(blocks)
    };

    let (path, only) = match trust {
        TrustConfig::CaCertificateLocation(path) => (path, false),
        TrustConfig::CaCertificateOnly(path) => (path, true),
        TrustConfig::CaCertificateBundle(bundle) | TrustConfig::CaCertificateBundleOnly(bundle) => {
            let blocks = pem_blocks(bundle)?;
            if blocks.is_empty() {
                return Err(Error::Io {
                    kind: IoErrorKind::InvalidInput,
                    message: "Provided CA certificate bundle contains no certificates".to_string(),
                });
            }
            return Ok(Some(CaCerts {
                blocks,
                encoding: CaCertEncoding::Pem,
                only: matches!(trust, TrustConfig::CaCertificateBundleOnly(_)),
            }));
        }
        TrustConfig::TrustAll | TrustConfig::Default => return Ok(None),
    };

    let buf = std::fs::read(path).map_err(|e| Error::Io {
        kind: IoErrorKind::InvalidData,
        message: format!("Could not read CA certificate {}: {e}", path.display()),
    })?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let (blocks, encoding) = match ext.as_str() {
        // Every certificate in a PEM file is used.
        "pem" | "crt" => (pem_blocks(&buf)?, CaCertEncoding::Pem),
        // A DER file holds exactly one certificate.
        "der" => (vec![buf], CaCertEncoding::Der),
        _ => {
            return Err(Error::Io {
                kind: IoErrorKind::InvalidInput,
                message: "Provided CA certificate with unsupported file-extension! Supported types are pem, crt and der.".to_string(),
            })
        }
    };
    if blocks.is_empty() {
        return Err(Error::Io {
            kind: IoErrorKind::InvalidInput,
            message: format!(
                "CA certificate file {} contains no certificates",
                path.display()
            ),
        });
    }
    Ok(Some(CaCerts {
        blocks,
        encoding,
        only,
    }))
}

#[cfg(all(
    test,
    not(feature = "rustls-no-provider"),
    any(feature = "native-tls", feature = "vendored-openssl")
))]
mod split_pem_certs_tests {
    use super::split_pem_certs;

    const ONE: &str = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    const TWO: &str = "-----BEGIN CERTIFICATE-----\nBBBB\n-----END CERTIFICATE-----\n";

    #[test]
    fn a_bundle_cut_off_in_a_certificate_is_an_error() {
        use crate::client::TrustConfig;

        for cut in [
            format!("{ONE}-----BEGIN CERTIFICATE-----\nBBBB\n"),
            format!("{ONE}-----BEGIN CERTIFICATE-----\nBBBB\n-----END CERTI"),
            format!("-----BEGIN CERTIFICATE-----\nBBBB\n{ONE}"),
        ] {
            let trust = TrustConfig::CaCertificateBundle(cut.clone().into_bytes());
            assert!(super::load_ca_certs(&trust).is_err(), "{cut}");
        }
        let trust = TrustConfig::CaCertificateBundle(format!("{ONE}{TWO}").into_bytes());
        assert!(super::load_ca_certs(&trust).is_ok());
    }

    #[test]
    fn empty_bundle_yields_nothing() {
        assert_eq!(0, split_pem_certs(b"").count());
    }

    #[test]
    fn non_pem_bundle_yields_nothing() {
        assert_eq!(0, split_pem_certs(b"not a certificate at all").count());
    }

    #[test]
    fn single_cert_bundle_yields_one_block() {
        let certs: Vec<_> = split_pem_certs(ONE.as_bytes()).collect();
        assert_eq!(1, certs.len());
        assert_eq!(ONE.trim_end().as_bytes(), certs[0]);
    }

    #[test]
    fn two_cert_bundle_yields_two_blocks_in_order() {
        let bundle = format!("{ONE}{TWO}");
        let certs: Vec<_> = split_pem_certs(bundle.as_bytes()).collect();

        assert_eq!(2, certs.len());
        assert_eq!(ONE.trim_end().as_bytes(), certs[0]);
        assert_eq!(TWO.trim_end().as_bytes(), certs[1]);
    }

    #[test]
    fn ignores_leading_and_trailing_junk_between_blocks() {
        let bundle = format!("# comment\n{ONE}\n\n{TWO}# trailing comment\n");
        let certs: Vec<_> = split_pem_certs(bundle.as_bytes()).collect();

        assert_eq!(2, certs.len());
        assert_eq!(ONE.trim_end().as_bytes(), certs[0]);
        assert_eq!(TWO.trim_end().as_bytes(), certs[1]);
    }

    #[test]
    fn ignores_non_certificate_pem_blocks() {
        let key = "-----BEGIN PRIVATE KEY-----\nCCCC\n-----END PRIVATE KEY-----\n";
        let bundle = format!("{key}{ONE}");
        let certs: Vec<_> = split_pem_certs(bundle.as_bytes()).collect();

        assert_eq!(1, certs.len());
        assert_eq!(ONE.trim_end().as_bytes(), certs[0]);
    }

    #[test]
    fn unterminated_block_is_dropped_rather_than_yielded_truncated() {
        let bundle = format!("{ONE}-----BEGIN CERTIFICATE-----\nno end marker");
        let certs: Vec<_> = split_pem_certs(bundle.as_bytes()).collect();

        assert_eq!(1, certs.len());
        assert_eq!(ONE.trim_end().as_bytes(), certs[0]);
    }
}

// With `rustls` and `vendored-openssl` both on (as under `--all-features`),
// rustls is the backend and the OpenSSL connector, the only user of
// `openssl-probe`, is not compiled. Mark the dependency used so cargo's
// `unused_dependencies` lint stays quiet.
#[cfg(all(feature = "rustls-no-provider", feature = "vendored-openssl"))]
use openssl_probe as _;

cfg_if::cfg_if! {
    if #[cfg(feature = "rustls-no-provider")] {
        mod rustls_tls_stream;

        pub(crate) use rustls_tls_stream::TlsStream;

        pub(crate) async fn create_tls_stream<S: AsyncRead + AsyncWrite + Unpin + Send>(
            config: &Config,
            stream: S,
        ) -> crate::Result<TlsStream<S>> {
            TlsStream::new(config, stream).await
        }
    } else if #[cfg(feature = "vendored-openssl")] {
        mod opentls_tls_stream;

        pub(crate) use opentls_tls_stream::TlsStream;

        pub(crate) async fn create_tls_stream<S: AsyncRead + AsyncWrite + Unpin + Send>(
            config: &Config,
            stream: S,
        ) -> crate::Result<TlsStream<S>> {
            opentls_tls_stream::create_tls_stream(config, stream).await
        }
    } else if #[cfg(feature = "native-tls")] {
        mod native_tls_stream;

        pub(crate) use native_tls_stream::TlsStream;

        pub(crate) async fn create_tls_stream<S: AsyncRead + AsyncWrite + Unpin + Send>(
            config: &Config,
            stream: S,
        ) -> crate::Result<TlsStream<S>> {
            native_tls_stream::create_tls_stream(config, stream).await
        }
    }
}
