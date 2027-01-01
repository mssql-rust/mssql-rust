mod ado_net;
mod ado_parser;
mod jdbc;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};

use super::AuthMethod;
use crate::EncryptionLevel;
use ado_net::*;
use jdbc::*;

/// A client certificate presented for mutual TLS; see
/// [`Config::client_certificate`].
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
#[derive(Clone)]
pub(crate) enum ClientCertSource {
    /// Certificate chain and private key files (PEM, or DER on rustls).
    CertAndKey { cert: PathBuf, key: PathBuf },
    /// A PKCS#12 bundle (native-tls and vendored-openssl only).
    #[cfg(any(feature = "native-tls", feature = "vendored-openssl"))]
    Pkcs12 {
        path: PathBuf,
        // Unread when rustls is also enabled: it wins backend selection and
        // rejects PKCS#12. The variant still exists in that build so feature
        // unification can't make `client_certificate_pkcs12` disappear.
        #[cfg_attr(feature = "rustls-no-provider", allow(dead_code))]
        password: zeroize::Zeroizing<String>,
    },
    /// A caller's rustls resolver; see [`Config::rustls_client_cert_resolver`].
    #[cfg(feature = "rustls-no-provider")]
    RustlsResolver(std::sync::Arc<dyn tokio_rustls::rustls::client::ResolvesClientCert>),
}

// Hand-written so the PKCS#12 password is never printed by `{:?}` on Config.
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
impl std::fmt::Debug for ClientCertSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CertAndKey { cert, key } => f
                .debug_struct("CertAndKey")
                .field("cert", cert)
                .field("key", key)
                .finish(),
            #[cfg(any(feature = "native-tls", feature = "vendored-openssl"))]
            Self::Pkcs12 { path, .. } => f
                .debug_struct("Pkcs12")
                .field("path", path)
                .field("password", &"<HIDDEN>")
                .finish(),
            #[cfg(feature = "rustls-no-provider")]
            Self::RustlsResolver(resolver) => {
                f.debug_tuple("RustlsResolver").field(resolver).finish()
            }
        }
    }
}

#[derive(Clone, Debug)]
/// The `Config` struct contains all configuration information
/// required for connecting to the database with a [`Client`](crate::Client).
/// It also provides the server address when connecting to a `TcpStream` via
/// the [`Config::get_addr`] method.
///
/// When using an [ADO.NET connection string], it can be
/// constructed using the [`Config::from_ado_string`] function.
///
/// [ADO.NET connection string]: https://docs.microsoft.com/en-us/dotnet/framework/data/adonet/connection-strings
pub struct Config {
    pub(crate) host: Option<String>,
    pub(crate) port: Option<u16>,
    pub(crate) database: Option<String>,
    pub(crate) instance_name: Option<String>,
    pub(crate) resolved_port: ResolvedPort,
    pub(crate) application_name: Option<String>,
    pub(crate) client_name: Option<String>,
    pub(crate) encryption: EncryptionLevel,
    pub(crate) trust: TrustConfig,
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    pub(crate) client_cert: Option<ClientCertSource>,
    #[cfg(feature = "rustls-no-provider")]
    pub(crate) rustls_crypto_provider:
        Option<std::sync::Arc<tokio_rustls::rustls::crypto::CryptoProvider>>,
    pub(crate) host_name_in_certificate: Option<String>,
    pub(crate) auth: AuthMethod,
    pub(crate) readonly: bool,
    pub(crate) send_string_parameters_as_unicode: bool,
    pub(crate) lossy_codepage_decoding: bool,
    pub(crate) lossy_utf16_decoding: bool,
    pub(crate) utf8_support: bool,
    pub(crate) json_support: bool,
    pub(crate) vector_support: bool,
    pub(crate) handshake_timeout: Option<std::time::Duration>,
    pub(crate) command_timeout: Option<std::time::Duration>,
    pub(crate) multi_subnet_failover: bool,
    pub(crate) packet_size: Option<u32>,
    pub(crate) service_principal_name: Option<String>,
}

/// The valid range for [`Config::packet_size`], per the TDS `LOGIN7`
/// packet's `PacketSize` field.
const PACKET_SIZE_RANGE: std::ops::RangeInclusive<u32> = 512..=32767;

/// ADO.NET's `Connect Timeout` default.
const DEFAULT_HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// ADO.NET's `CommandTimeout` default.
const DEFAULT_COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Clone, Debug)]
pub(crate) enum TrustConfig {
    #[allow(dead_code)]
    CaCertificateLocation(PathBuf),
    #[allow(dead_code)]
    CaCertificateBundle(Vec<u8>),
    /// Only this CA file, without the system roots.
    #[allow(dead_code)]
    CaCertificateOnly(PathBuf),
    /// Only this in-memory PEM bundle, without the system roots.
    #[allow(dead_code)]
    CaCertificateBundleOnly(Vec<u8>),
    #[cfg(feature = "rustls-webpki-roots")]
    WebPkiRoots,
    /// A caller's rustls verifier; see [`Config::rustls_server_cert_verifier`].
    #[cfg(feature = "rustls-no-provider")]
    RustlsVerifier(std::sync::Arc<dyn tokio_rustls::rustls::client::danger::ServerCertVerifier>),
    TrustAll,
    Default,
}

const TRUST_CONFLICT: &str = "'trust_cert', 'trust_cert_ca', 'trust_cert_ca_bundle', \
    'trust_cert_ca_only', 'trust_cert_ca_bundle_only', 'trust_webpki_roots' and \
    'rustls_server_cert_verifier' are mutually exclusive! Only use one.";

#[cfg(feature = "rustls-no-provider")]
const CLIENT_CERT_CONFLICT: &str = "'client_certificate' and 'rustls_client_cert_resolver' \
    are mutually exclusive! Only use one.";

impl Default for Config {
    fn default() -> Self {
        Self {
            host: None,
            port: None,
            database: None,
            instance_name: None,
            resolved_port: ResolvedPort::default(),
            application_name: None,
            client_name: None,
            #[cfg(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            ))]
            encryption: EncryptionLevel::Required,
            #[cfg(not(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            )))]
            encryption: EncryptionLevel::NotSupported,
            trust: TrustConfig::Default,
            #[cfg(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            ))]
            client_cert: None,
            #[cfg(feature = "rustls-no-provider")]
            rustls_crypto_provider: None,
            host_name_in_certificate: None,
            auth: AuthMethod::None,
            readonly: false,
            send_string_parameters_as_unicode: true,
            lossy_codepage_decoding: false,
            lossy_utf16_decoding: false,
            utf8_support: false,
            json_support: false,
            vector_support: false,
            handshake_timeout: Some(DEFAULT_HANDSHAKE_TIMEOUT),
            command_timeout: Some(DEFAULT_COMMAND_TIMEOUT),
            multi_subnet_failover: false,
            packet_size: None,
            service_principal_name: None,
        }
    }
}

impl Config {
    /// Create a new `Config` with the default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a new [`ConfigBuilder`], initialized with the default
    /// settings, offering the same options as `Config`'s own setters but
    /// through a chainable, `.build()`-terminated API. Equivalent to and
    /// interchangeable with calling `Config::new()` and its setters
    /// directly - use whichever style reads better for the call site.
    pub fn builder() -> ConfigBuilder {
        ConfigBuilder {
            inner: Self::default(),
        }
    }

    /// A host or ip address to connect to.
    ///
    /// - Defaults to `localhost`.
    pub fn host(&mut self, host: impl ToString) {
        self.resolved_port = ResolvedPort::default();
        self.host = Some(host.to_string());
    }

    /// The server port. Port zero is rejected before connection setup.
    ///
    /// - Defaults to `1433`.
    pub fn port(&mut self, port: u16) {
        self.resolved_port = ResolvedPort::default();
        self.port = Some(port);
    }

    pub(crate) fn validate_port(&self) -> crate::Result<()> {
        if self.port == Some(0) {
            return Err(crate::Error::Conversion(
                "Server port must be in 1..=65535".into(),
            ));
        }
        Ok(())
    }

    /// The database to connect to.
    ///
    /// - Defaults to `master`.
    pub fn database(&mut self, database: impl ToString) {
        self.database = Some(database.to_string())
    }

    /// The instance name as defined in the SQL Browser. Only available on
    /// Windows platforms.
    ///
    /// If specified, the port is replaced with the value returned from the
    /// browser.
    ///
    /// - Defaults to no name specified.
    pub fn instance_name(&mut self, name: impl ToString) {
        self.resolved_port = ResolvedPort::default();
        self.instance_name = Some(name.to_string());
    }

    /// Sets the application name to the connection, queryable with the
    /// `APP_NAME()` command.
    ///
    /// - Defaults to no name specified.
    pub fn application_name(&mut self, name: impl ToString) {
        self.application_name = Some(name.to_string());
    }

    /// Sets the client machine's hostname, sent in the LOGIN7 packet as the
    /// workstation name. Unrelated to [`host`], which is the address of the
    /// SQL Server to connect to.
    ///
    /// - Defaults to no name specified.
    ///
    /// [`host`]: #method.host
    pub fn client_name(&mut self, name: impl ToString) {
        self.client_name = Some(name.to_string());
    }

    /// Set the preferred encryption level.
    ///
    /// - With `tls` feature, defaults to `Required`.
    /// - Without a TLS backend, defaults to `NotSupported`. Connecting with
    ///   any other level fails before PRELOGIN, including `Off` (login-only TLS).
    pub fn encryption(&mut self, encryption: EncryptionLevel) {
        self.encryption = encryption;
    }

    /// Sets the one trust source (TLS-TRUST-1).
    fn set_trust(&mut self, trust: TrustConfig) {
        if !matches!(&self.trust, TrustConfig::Default) {
            panic!("{TRUST_CONFLICT}");
        }
        self.trust = trust;
    }

    /// If set, the server certificate will not be validated and it is accepted
    /// as-is.
    ///
    /// On production setting, the certificate should be added to the local key
    /// storage (or use `trust_cert_ca`/`trust_cert_ca_bundle` instead), using this setting is potentially dangerous.
    ///
    /// # Panics
    /// Will panic in case `trust_cert_ca` or `trust_cert_ca_bundle` was called before.
    ///
    /// - Defaults to `default`, meaning server certificate is validated against system-truststore.
    pub fn trust_cert(&mut self) {
        self.set_trust(TrustConfig::TrustAll);
    }

    /// If set, the server certificate will be validated against the given CA certificate file, in
    /// addition to the system-truststore, on every TLS backend. Every certificate in a
    /// `.pem`/`.crt` file is trusted; a `.der` file holds one.
    /// Useful when using self-signed certificates on the server without having to disable the
    /// trust-chain. Use `Config::trust_cert_ca_only` to trust only this CA (pinning).
    ///
    /// On rustls this used to replace the system roots rather than add to
    /// them, unlike the other backends and these docs.
    ///
    /// # Panics
    /// Will panic in case `trust_cert` or `trust_cert_ca_bundle` was called before.
    ///
    /// - Defaults to validating the server certificate is validated against system's certificate storage.
    pub fn trust_cert_ca(&mut self, path: impl Into<PathBuf>) {
        self.set_trust(TrustConfig::CaCertificateLocation(path.into()));
    }

    /// Trusts *only* the CA certificate(s) in `path`, not the system trust
    /// store: a server certificate that any other CA issued is rejected,
    /// even a publicly trusted one. Use it to pin a private CA. Supported on
    /// every TLS backend (rustls, native-tls and vendored-openssl). File
    /// types and errors are as for [`trust_cert_ca`](Config::trust_cert_ca).
    ///
    /// # Panics
    /// Will panic if another trust setting was set before.
    pub fn trust_cert_ca_only(&mut self, path: impl Into<PathBuf>) {
        self.set_trust(TrustConfig::CaCertificateOnly(path.into()));
    }

    /// Like [`trust_cert_ca_only`](Config::trust_cert_ca_only), but takes the
    /// PEM-encoded CA bundle's bytes directly, as
    /// [`trust_cert_ca_bundle`](Config::trust_cert_ca_bundle) does. Only these
    /// certificates are trusted, not the system trust store. A bundle with
    /// no certificates is an error.
    ///
    /// # Panics
    /// Will panic if another trust setting was set before.
    pub fn trust_cert_ca_bundle_only(&mut self, bundle: impl Into<Vec<u8>>) {
        self.set_trust(TrustConfig::CaCertificateBundleOnly(bundle.into()));
    }

    /// Like [`trust_cert_ca`](Config::trust_cert_ca), but takes the CA
    /// certificate bundle's PEM-encoded bytes directly instead of a
    /// filesystem path - useful when the certificate data comes from
    /// somewhere other than a local file (a secret manager, an embedded
    /// asset, a value already held in memory). The bundle may contain more
    /// than one PEM-encoded certificate concatenated together (e.g. a
    /// standard `ca-bundle.crt`-style file).
    ///
    /// # Panics
    /// Will panic in case `trust_cert` or `trust_cert_ca` was called before.
    ///
    /// - Defaults to validating the server certificate is validated against system's certificate storage.
    pub fn trust_cert_ca_bundle(&mut self, bundle: impl Into<Vec<u8>>) {
        self.set_trust(TrustConfig::CaCertificateBundle(bundle.into()));
    }

    /// If set, the server certificate will be validated against Mozilla's
    /// curated root CA list (bundled at compile time via the `webpki-roots`
    /// crate) instead of the operating system's own certificate store.
    /// Useful in minimal/scratch containers that don't ship a system trust
    /// store, or to pin trust roots independent of what the host happens to
    /// have installed.
    ///
    /// # Panics
    /// Will panic in case `trust_cert`, `trust_cert_ca` or
    /// `trust_cert_ca_bundle` was called before.
    ///
    /// - Defaults to validating the server certificate is validated against system's certificate storage.
    #[cfg(feature = "rustls-webpki-roots")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-webpki-roots"))
    )]
    pub fn trust_webpki_roots(&mut self) {
        self.set_trust(TrustConfig::WebPkiRoots);
    }

    /// Presents a client certificate during the TLS handshake (mutual TLS),
    /// for deployments that require one, typically a TLS-terminating proxy
    /// in front of SQL Server. `cert` is the certificate chain and `key`
    /// its private key:
    ///
    /// - rustls: `.pem`/`.crt` or `.der` certificate, `.pem`/`.key` (PKCS#8,
    ///   PKCS#1 or SEC1) or `.der` key;
    /// - native-tls: PEM certificate and PKCS#8 PEM key;
    /// - vendored-openssl: not supported, use
    ///   [`client_certificate_pkcs12`](Self::client_certificate_pkcs12).
    ///
    /// Files are read when connecting. Ported from upstream Tiberius
    /// (tiberius-rs/tiberius 4a212e7).
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    pub fn client_certificate(&mut self, cert: impl Into<PathBuf>, key: impl Into<PathBuf>) {
        #[cfg(feature = "rustls-no-provider")]
        if matches!(self.client_cert, Some(ClientCertSource::RustlsResolver(_))) {
            panic!("{CLIENT_CERT_CONFLICT}");
        }
        self.client_cert = Some(ClientCertSource::CertAndKey {
            cert: cert.into(),
            key: key.into(),
        });
    }

    /// Like [`client_certificate`](Self::client_certificate), from a
    /// PKCS#12 (`.p12`/`.pfx`) bundle. The password is zeroized on drop and
    /// redacted from `Debug`. native-tls and vendored-openssl only.
    #[cfg(any(feature = "native-tls", feature = "vendored-openssl"))]
    pub fn client_certificate_pkcs12(
        &mut self,
        path: impl Into<PathBuf>,
        password: impl Into<String>,
    ) {
        #[cfg(feature = "rustls-no-provider")]
        if matches!(self.client_cert, Some(ClientCertSource::RustlsResolver(_))) {
            panic!("{CLIENT_CERT_CONFLICT}");
        }
        self.client_cert = Some(ClientCertSource::Pkcs12 {
            path: path.into(),
            password: zeroize::Zeroizing::new(password.into()),
        });
    }

    /// Verifies the server's certificate with a caller's rustls
    /// [`ServerCertVerifier`] instead of a root store: for example to pin a
    /// certificate, check a revocation list, or accept a certificate that
    /// `webpki` rejects. This is a trust source, so it can't be combined with
    /// [`trust_cert`](Self::trust_cert), the `trust_cert_ca*` setters,
    /// `trust_webpki_roots` or a connection string's
    /// `TrustServerCertificate*` keys. The verifier also checks the server's
    /// handshake signatures, so it must not skip them. rustls's helpers for
    /// that (`rustls::crypto::verify_tls12_signature` and
    /// `verify_tls13_signature`) parse the certificate with webpki, which
    /// rejects X.509 v1 certificates such as the one SQL Server generates
    /// for itself.
    ///
    /// The crate still builds the rustls `ClientConfig`, so it keeps control
    /// of the TLS versions (1.3 only for [`EncryptionLevel::Strict`]) and the
    /// `tds/8.0` ALPN protocol. [`host_name_in_certificate`] still sets the
    /// name passed to the verifier.
    ///
    /// rustls backend only. The rustls types are re-exported as
    /// [`mssql::rustls`](crate::rustls). They are part of this API, so a
    /// rustls major release will need an `mssql` major release.
    ///
    /// [`ServerCertVerifier`]: tokio_rustls::rustls::client::danger::ServerCertVerifier
    /// [`host_name_in_certificate`]: Self::host_name_in_certificate
    ///
    /// # Panics
    /// If another trust setting was set before.
    #[cfg(feature = "rustls-no-provider")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-no-provider"))
    )]
    pub fn rustls_server_cert_verifier(
        &mut self,
        verifier: std::sync::Arc<dyn tokio_rustls::rustls::client::danger::ServerCertVerifier>,
    ) {
        self.set_trust(TrustConfig::RustlsVerifier(verifier));
    }

    /// Chooses the client certificate with a caller's rustls
    /// [`ResolvesClientCert`], for example one whose key lives in an HSM or
    /// is rotated while the process runs. It replaces
    /// [`client_certificate`](Self::client_certificate), which can't be
    /// combined with it.
    ///
    /// rustls backend only; see
    /// [`rustls_server_cert_verifier`](Self::rustls_server_cert_verifier) for
    /// what the crate keeps control of.
    ///
    /// [`ResolvesClientCert`]: tokio_rustls::rustls::client::ResolvesClientCert
    ///
    /// # Panics
    /// If `client_certificate` or this was called before.
    #[cfg(feature = "rustls-no-provider")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-no-provider"))
    )]
    pub fn rustls_client_cert_resolver(
        &mut self,
        resolver: std::sync::Arc<dyn tokio_rustls::rustls::client::ResolvesClientCert>,
    ) {
        if self.client_cert.is_some() {
            panic!("{CLIENT_CERT_CONFLICT}");
        }
        self.client_cert = Some(ClientCertSource::RustlsResolver(resolver));
    }

    /// The rustls [`CryptoProvider`] for this connection's TLS: its cipher
    /// suites, key exchange groups and signature algorithms, for example
    /// a FIPS or custom provider. It doesn't change the trust settings.
    ///
    /// - With `rustls`, defaults to the process-wide provider if the application
    ///   installed one with `CryptoProvider::install_default`, and otherwise to
    ///   `aws-lc-rs`.
    /// - With `rustls-no-provider` (and without `rustls`), no built-in default
    ///   provider is compiled in; either call this setter or install a
    ///   process-wide provider before connecting.
    ///
    /// The provider must support TLS 1.2, or connecting at any encryption
    /// level but `Strict` fails. rustls backend only.
    ///
    /// [`CryptoProvider`]: tokio_rustls::rustls::crypto::CryptoProvider
    #[cfg(feature = "rustls-no-provider")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-no-provider"))
    )]
    pub fn rustls_crypto_provider(
        &mut self,
        provider: std::sync::Arc<tokio_rustls::rustls::crypto::CryptoProvider>,
    ) {
        self.rustls_crypto_provider = Some(provider);
    }

    /// Overrides the hostname used to validate the server's TLS certificate,
    /// independent of the address given to [`host`]. Useful when connecting
    /// through a proxy, load balancer, or an address that doesn't match the
    /// name on the certificate (mirrors the JDBC driver's
    /// `hostNameInCertificate` property).
    ///
    /// - Defaults to using the address from [`host`].
    ///
    /// [`host`]: #method.host
    pub fn host_name_in_certificate(&mut self, name: impl ToString) {
        self.host_name_in_certificate = Some(name.to_string());
    }

    /// Sets the authentication method.
    ///
    /// - Defaults to `None`.
    pub fn authentication(&mut self, auth: AuthMethod) {
        self.auth = auth;
    }

    /// Sets ApplicationIntent readonly.
    ///
    /// - Defaults to `false`.
    pub fn readonly(&mut self, readnoly: bool) {
        self.readonly = readnoly;
    }

    /// Controls whether `&str` and `String` query parameters are sent to the
    /// server as `NVARCHAR` (Unicode).
    ///
    /// SQL Server's default behavior of always treating string parameters as
    /// `NVARCHAR` can defeat an index on a `VARCHAR` column, since comparing
    /// a `VARCHAR` column against an `NVARCHAR` literal requires an implicit
    /// conversion of every row. Setting this to `false` sends string
    /// parameters, including nulls, as `VARCHAR(MAX)` in `sp_executesql`.
    /// The driver uses the current database collation reported by SQL
    /// Server, falling back to Windows-1252 if none was reported. A character
    /// outside that code page returns [`Error::Encoding`](crate::error::Error::Encoding).
    ///
    /// - Defaults to `true`.
    pub fn send_string_parameters_as_unicode(&mut self, enabled: bool) {
        self.send_string_parameters_as_unicode = enabled;
    }

    /// Decode `char`/`varchar`/`text` values leniently: a byte sequence that
    /// is invalid in the column's code page becomes U+FFFD instead of failing
    /// the whole row with `Error::Encoding`. Useful for legacy data that was
    /// stored through a mismatched code page. Encoding (bulk insert,
    /// parameters) stays strict either way. For `nchar`/`nvarchar`/`ntext`,
    /// see [`lossy_utf16_decoding`](Self::lossy_utf16_decoding).
    ///
    /// - Defaults to `false`.
    ///
    /// Ported from upstream Tiberius (tiberius-rs/tiberius 35605c9).
    pub fn lossy_codepage_decoding(&mut self, enabled: bool) {
        self.lossy_codepage_decoding = enabled;
    }

    /// Whether [`lossy_codepage_decoding`](Self::lossy_codepage_decoding) is on.
    pub fn get_lossy_codepage_decoding(&self) -> bool {
        self.lossy_codepage_decoding
    }

    /// Decode `nchar`/`nvarchar`/`ntext` values, and `sql_variant` values
    /// holding them, leniently: an unpaired UTF-16 surrogate becomes U+FFFD
    /// instead of failing the row with `Error::Encoding`.
    ///
    /// Strict is the default because a replaced character is text the
    /// server never stored, returned without an error. SQL Server itself
    /// stores unchecked UCS-2, so legacy rows can hold lone surrogates;
    /// turn this on to read them anyway. For `FOR JSON` and `FOR XML`
    /// output, which SQL Server splits across rows (sometimes inside a
    /// surrogate pair), use
    /// [`QueryStream::copy_raw_into`](crate::QueryStream::copy_raw_into)
    /// instead, or wrap the query as `SELECT (SELECT ... FOR JSON PATH)`
    /// so it returns one value.
    ///
    /// An odd byte length is a protocol error either way, and `xml` values
    /// are always decoded strictly. Encoding is unaffected.
    ///
    /// - Defaults to `false`.
    ///
    /// From upstream Tiberius #451 (its fix for #325).
    pub fn lossy_utf16_decoding(&mut self, enabled: bool) {
        self.lossy_utf16_decoding = enabled;
    }

    /// Whether [`lossy_utf16_decoding`](Self::lossy_utf16_decoding) is on.
    pub fn get_lossy_utf16_decoding(&self) -> bool {
        self.lossy_utf16_decoding
    }

    /// Tells the server this client handles UTF-8 encoded text (the
    /// UTF8_SUPPORT feature extension, MS-TDS 2.2.6.4).
    ///
    /// It affects `char`/`varchar` columns in a `*_UTF8` collation (SQL
    /// Server 2019 and later). By default the server converts them and they
    /// arrive as [`ColumnType::NVarchar`](crate::ColumnType::NVarchar). With
    /// this on, a server that supports it sends them unconverted, as
    /// [`ColumnType::BigVarChar`](crate::ColumnType::BigVarChar) holding
    /// UTF-8. The values read back the same either way. A server that does
    /// not support it ignores the request.
    ///
    /// Off by default, because turning it on changes the column types that
    /// existing code sees.
    ///
    /// - Defaults to `false`.
    ///
    /// Upstream Tiberius #475.
    pub fn utf8_support(&mut self, enabled: bool) {
        self.utf8_support = enabled;
    }

    /// Whether [`utf8_support`](Self::utf8_support) is requested.
    pub fn get_utf8_support(&self) -> bool {
        self.utf8_support
    }

    /// Asks the server to send `json` values (SQL Server 2025 and later) as
    /// `json` (the JSONSUPPORT feature extension).
    ///
    /// By default the server converts them to a string type. With this on,
    /// a server that supports it reports them as
    /// [`ColumnType::Json`](crate::ColumnType::Json). Both read as a string
    /// (`row.get::<&str, _>()`), so only code that looks at the column type
    /// sees a difference. A server that does not support it ignores the
    /// request.
    ///
    /// - Defaults to `false`.
    ///
    /// Upstream Tiberius #472.
    pub fn json_support(&mut self, enabled: bool) {
        self.json_support = enabled;
    }

    /// Whether [`json_support`](Self::json_support) is requested.
    pub fn get_json_support(&self) -> bool {
        self.json_support
    }

    /// Asks the server to send `vector` values (SQL Server 2025 and later)
    /// in binary (the VECTORSUPPORT feature extension, version 1).
    ///
    /// By default the server sends a `vector` as `varchar(max)` JSON-array
    /// text. With this on, a server that supports it sends `float32`
    /// vectors as [`ColumnType::Vector`](crate::ColumnType::Vector), and
    /// [`Vector`](crate::vector::Vector) parameters are sent in binary
    /// rather than as text. `row.get::<Vector, _>()` reads either form.
    /// Only version 1 (`float32`) is requested, so other element types still
    /// arrive as text. A server that does not support it ignores the
    /// request.
    ///
    /// - Defaults to `false`.
    ///
    /// Upstream Tiberius #472.
    pub fn vector_support(&mut self, enabled: bool) {
        self.vector_support = enabled;
    }

    /// Whether [`vector_support`](Self::vector_support) is requested.
    pub fn get_vector_support(&self) -> bool {
        self.vector_support
    }

    /// Bounds the whole connection handshake after the TCP connect: PRELOGIN,
    /// TLS negotiation and login. A server that accepts the TCP connection
    /// and then stalls (upstream issues #375 and #360) makes `Client::connect`
    /// fail with an `Io` error of kind `TimedOut` instead of hanging. Each
    /// stage is logged with `tracing` at DEBUG, so a stall can be located.
    ///
    /// - Defaults to 15 seconds (ADO.NET's `Connect Timeout`). `None` waits
    ///   indefinitely.
    ///
    /// The timer is runtime-agnostic (`futures-timer`). Ported from upstream
    /// Tiberius (tiberius-rs/tiberius 2c63330).
    pub fn handshake_timeout(&mut self, timeout: Option<std::time::Duration>) {
        self.handshake_timeout = timeout;
    }

    /// See [`handshake_timeout`](Self::handshake_timeout).
    pub fn get_handshake_timeout(&self) -> Option<std::time::Duration> {
        self.handshake_timeout
    }

    /// Bounds each server round-trip while reading command results:
    /// `query`, `execute`, `simple_query`, `call_procedure`, `column_metadata`
    /// and the `bulk_insert` acknowledgement. The deadline resets every time
    /// a token arrives, so it measures a *stalled server*, not total query
    /// time, and a slow consumer never trips it. When it fires, the read
    /// fails with an `Io` error of kind `TimedOut`, and the connection is out
    /// of sync (the rest of the response is still unread), so every later use
    /// returns an error. Drop it and open a new one.
    ///
    /// - Defaults to 30 seconds (ADO.NET's `CommandTimeout`). A statement
    ///   that legitimately runs longer than that before the server sends
    ///   anything (a long `WAITFOR`, a big sort or aggregate, a slow
    ///   procedure) needs a larger value, or `None` to wait indefinitely.
    ///
    /// Ported from upstream Tiberius (tiberius-rs/tiberius 2c63330).
    pub fn command_timeout(&mut self, timeout: Option<std::time::Duration>) {
        self.command_timeout = timeout;
    }

    /// See [`command_timeout`](Self::command_timeout).
    pub fn get_command_timeout(&self) -> Option<std::time::Duration> {
        self.command_timeout
    }

    /// Sets the `MultiSubnetFailover` flag, hinting that the target is a SQL
    /// Server Always On availability group listener. When enabled, all of
    /// the listener's resolved IP addresses are connected to in parallel
    /// (rather than sequentially, one at a time) and the first to succeed
    /// wins, substantially reducing failover/reconnect time when the
    /// addresses span multiple subnets.
    ///
    /// - Defaults to `false`.
    pub fn multi_subnet_failover(&mut self, multi_subnet_failover: bool) {
        self.multi_subnet_failover = multi_subnet_failover;
    }

    /// Gets the `MultiSubnetFailover` flag.
    pub fn get_multi_subnet_failover(&self) -> bool {
        self.multi_subnet_failover
    }

    /// Sets the requested TDS packet size for the connection, in bytes.
    ///
    /// Larger packet sizes can reduce the number of network round-trips
    /// needed for large queries or bulk inserts. The server may negotiate a
    /// different size than requested; the actual, negotiated size takes
    /// effect regardless of this setting.
    ///
    /// - Valid range is 512 to 32767 (per the TDS `LOGIN7` packet's
    ///   `PacketSize` field); returns [`Error::Conversion`](crate::Error::Conversion)
    ///   for a value outside that range.
    /// - Defaults to not sending a preference, in which case the server's
    ///   own default (commonly 4096) applies.
    pub fn packet_size(&mut self, size: u32) -> crate::Result<()> {
        if !PACKET_SIZE_RANGE.contains(&size) {
            return Err(crate::Error::Conversion(
                format!(
                    "packet_size must be between {} and {}, got {size}",
                    PACKET_SIZE_RANGE.start(),
                    PACKET_SIZE_RANGE.end(),
                )
                .into(),
            ));
        }

        self.packet_size = Some(size);

        Ok(())
    }

    /// Gets the configured packet size preference, if one was set via
    /// [`Config::packet_size`].
    pub fn get_packet_size(&self) -> Option<u32> {
        self.packet_size
    }

    /// Sets the service principal name (SPN) that Kerberos and NTLM
    /// authentication ask a ticket for, instead of the default
    /// `MSSQLSvc/{host}:{port}`. Use it when the server's SPN is registered
    /// under a different name than the one connected to, for example
    /// behind a load balancer or an alias. It's used by
    /// [`AuthMethod::Integrated`] and [`AuthMethod::windows`], and ignored
    /// by other authentication methods.
    ///
    /// Deliberately not a connection-string key: whoever sets the SPN
    /// chooses which service's Kerberos ticket is sent to the connected
    /// host, so it shouldn't come from a string that's easier to inject
    /// into than code (upstream Tiberius #458).
    ///
    /// - Returns [`Error::Conversion`](crate::Error::Conversion) for an
    ///   empty or blank value, or one containing a NUL character.
    /// - Defaults to `MSSQLSvc/{host}:{port}`. For a named instance, the
    ///   port is the one SQL Browser gave
    ///   [`SqlBrowser::connect_named`](crate::SqlBrowser), when you connect
    ///   with it.
    ///
    /// [`AuthMethod::Integrated`]: crate::AuthMethod
    /// [`AuthMethod::windows`]: crate::AuthMethod
    pub fn service_principal_name(&mut self, spn: impl Into<String>) -> crate::Result<()> {
        let spn = spn.into();
        if spn.trim().is_empty() {
            return Err(crate::Error::Conversion(
                "service_principal_name must not be empty".into(),
            ));
        }
        if spn.contains('\0') {
            return Err(crate::Error::Conversion(
                "service_principal_name must not contain a NUL character".into(),
            ));
        }
        self.service_principal_name = Some(spn);
        Ok(())
    }

    /// Gets the SPN set with [`Config::service_principal_name`], if any.
    pub fn get_service_principal_name(&self) -> Option<&str> {
        self.service_principal_name.as_deref()
    }

    /// The SPN to authenticate against: the configured one, or
    /// `MSSQLSvc/{host}:{port}`.
    pub(crate) fn spn(&self) -> String {
        match &self.service_principal_name {
            Some(spn) => spn.clone(),
            // With a named instance, `get_port` is SQL Browser's port; the
            // server listens where Browser said.
            None => {
                let port = self.resolved_port.get().unwrap_or_else(|| self.get_port());
                format!("MSSQLSvc/{}:{}", self.get_host(), port)
            }
        }
    }

    pub(crate) fn get_host(&self) -> &str {
        self.host
            .as_deref()
            .filter(|v| v != &".")
            .unwrap_or("localhost")
    }

    pub(crate) fn get_port(&self) -> u16 {
        match (self.port, self.instance_name.as_ref()) {
            // A user-defined port, we must use that.
            (Some(port), _) => port,
            // If using a named instance, we'll give the default port of SQL
            // Browser.
            (None, Some(_)) => 1434,
            // Otherwise the defaulting to the default SQL Server port.
            (None, None) => 1433,
        }
    }

    /// Get the host address including port
    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
    }

    /// Creates a new `Config` from an [ADO.NET connection string].
    ///
    /// # Supported parameters
    ///
    /// All parameter keys are handled case-insensitive.
    ///
    /// |Parameter|Allowed values|Description|
    /// |--------|--------|--------|
    /// |`server`, `data source`, `address`, `addr`, `network address`|`<string>`|The name or network address of the instance of SQL Server to which to connect. The port number can be specified after the server name. The correct form of this parameter is either `tcp:host,port` or `tcp:host\\instance`. With `tcp:host\\instance,port` the client connects to that port and doesn't ask SQL Browser.|
    /// |`IntegratedSecurity`, `Integrated Security`, `Trusted_Connection`|`true`,`false`,`yes`,`no`,`SSPI`|True requires a supported Windows or Kerberos backend. Omit or set false for SQL authentication.|
    /// |`Authentication`|`SqlPassword`,`Sql Password`,`NotSpecified`|Any other value is an error. `SqlPassword` can't be combined with integrated security. For Entra ID, set [`AuthMethod::aad_token`] instead.|
    /// |`uid`,`username`,`user`,`user id`|`<string>`|The SQL Server login account.|
    /// |`password`,`pwd`|`<string>`|The password for the SQL Server account logging on. See *Special characters in values* below.|
    /// |`database`, `initial catalog`, `databasename`|`<string>`|The name of the database.|
    /// |`TrustServerCertificate`, `Trust Server Certificate`|`true`,`false`,`yes`,`no`|Specifies whether the driver trusts the server certificate when connecting using TLS. Cannot be used together with `TrustServerCertificateCA`.|
    /// |`TrustServerCertificateCA`|`<path>`|Path to a `pem`, `crt` or `der` certificate file. Cannot be used together with `TrustServerCertificate`.|
    /// |`HostNameInCertificate`, `HostName In Certificate`, `Host Name In Certificate`|`<string>`|The host name to validate the server certificate against, when it differs from `server`.|
    /// |`encrypt`|`true`,`false`,`yes`,`no`,`mandatory`,`optional`,`strict`,`DANGER_PLAINTEXT`|Specifies whether the driver uses TLS to encrypt communication; `strict` is TDS 8.0. If omitted: `true` (Required) with a TLS backend, as in modern ADO.NET; `false` only encrypts the login. Without a TLS backend compiled in, any value requesting encryption is an error.|
    /// |`Application Name`, `ApplicationName`|`<string>`|Sets the application name for the connection.|
    /// |`ApplicationIntent`, `Application Intent`|`ReadOnly`,`ReadWrite`|`ReadOnly` (any letter case) requests read-only intent, e.g. for Always On read-only routing.|
    /// |`WorkstationID`, `Workstation ID`|`<string>`|The client/workstation name reported to the server.|
    /// |`MultiSubnetFailover`, `Multi Subnet Failover`|`true`,`false`,`yes`,`no`|Try every address the server name resolves to in parallel (named-instance connects only).|
    ///
    /// Any other keyword has no effect, and logs a warning that says how many
    /// there were.
    ///
    /// When a keyword is repeated, under one spelling or several, the last one
    /// wins.
    ///
    /// # Special characters in values
    ///
    /// Pairs are separated by `;`, and each pair is split on its **first**
    /// `=`, so a value may itself contain `=`. A base64 or generated password
    /// with `=` padding (`password=Zm9vYmFy==`) needs no quoting.
    ///
    /// A value that contains `;`, starts with a quote or `{`, or has leading or
    /// trailing spaces you want to keep must be quoted. Use single quotes,
    /// double quotes, or braces, and double the enclosing quote to embed it:
    ///
    /// - `password='p@ss;word'`
    /// - `password="say ""hi"""` (the value is `say "hi"`)
    /// - `password={p@ss;word}` (braces can't contain `}`; use quotes for that)
    ///
    /// Do **not** URL-encode the value: `%24` is sent to the server literally,
    /// not decoded to `$`, which is a common cause of login failures (upstream
    /// issue #333). Only ASCII connection strings are accepted. For a
    /// non-ASCII password, or to avoid escaping altogether, build the `Config`
    /// programmatically, which passes values through verbatim:
    ///
    /// ```
    /// # use mssql::{AuthMethod, Config};
    /// let mut config = Config::new();
    /// config.host("localhost");
    /// config.authentication(AuthMethod::sql_server("sa", "pässwörd;={}"));
    /// ```
    ///
    /// [ADO.NET connection string]: https://docs.microsoft.com/en-us/dotnet/framework/data/adonet/connection-strings
    pub fn from_ado_string(s: &str) -> crate::Result<Self> {
        let ado: AdoNetConfig = s.parse()?;
        warn_about_ignored_keywords(ado.ignored_keywords());
        Self::from_config_string(ado)
    }

    /// Creates a new `Config` from a [JDBC connection string].
    ///
    /// See [`from_ado_string`] method for supported parameters. The server is
    /// named in the URL (`jdbc:sqlserver://host\instance:port`) or by the
    /// properties `serverName` (`server`), `instanceName` and `portNumber`
    /// (`port`). Different values for one setting are an error.
    ///
    /// [JDBC connection string]: https://docs.microsoft.com/en-us/sql/connect/jdbc/building-the-connection-url?view=sql-server-ver15
    /// [`from_ado_string`]: #method.from_ado_string
    pub fn from_jdbc_string(s: &str) -> crate::Result<Self> {
        let jdbc: JdbcConfig = s.parse()?;
        warn_about_ignored_keywords(jdbc.ignored_keywords());
        Self::from_config_string(jdbc)
    }

    fn from_config_string(s: impl ConfigString) -> crate::Result<Self> {
        let mut builder = Self::new();

        let server = s.server()?;

        if let Some(host) = server.host {
            builder.host(host);
        }

        if let Some(port) = server.port {
            builder.port(port);
            builder.validate_port()?;
        }

        // A port in a connection string is the SQL Server's, so SQL Browser
        // isn't needed. (`Config::port` with `Config::instance_name` is
        // different: there the port is SQL Browser's own.)
        if let Some(instance) = server.instance {
            if server.port.is_none() {
                builder.instance_name(instance);
            }
        }

        builder.authentication(s.authentication()?);

        if let Some(database) = s.database() {
            builder.database(database);
        }

        if let Some(name) = s.application_name() {
            builder.application_name(name);
        }

        // `trust_cert` and `trust_cert_ca` panic if both are set, so a
        // connection string naming both used to panic the caller. Reject it
        // as a conversion error instead (ported from upstream Tiberius a1abc80).
        let trust_cert = s.trust_cert()?;
        let trust_cert_ca = s.trust_cert_ca();

        if trust_cert && trust_cert_ca.is_some() {
            return Err(crate::Error::Conversion(
                "Connection string: TrustServerCertificate=true and TrustServerCertificateCA \
                 are mutually exclusive"
                    .into(),
            ));
        }

        if trust_cert {
            builder.trust_cert();
        }

        if let Some(ca) = trust_cert_ca {
            builder.trust_cert_ca(ca);
        }

        if let Some(hostname) = s.host_name_in_certificate() {
            builder.host_name_in_certificate(hostname);
        }

        builder.encryption(s.encrypt()?);

        builder.readonly(s.readonly()?);

        builder.multi_subnet_failover(s.multi_subnet_failover()?);

        if let Some(client_name) = s.client_name() {
            builder.client_name(client_name);
        }

        Ok(builder)
    }
}

/// A chainable builder for [`Config`], created via [`Config::builder`].
///
/// This is a pure alternative to constructing a `Config` with `Config::new()`
/// and calling its setters directly - both styles produce the same `Config`
/// and remain fully supported; use whichever reads better at the call site.
///
/// # Example
///
/// ```
/// # use mssql::{Config, AuthMethod};
/// let config = Config::builder()
///     .host("localhost")
///     .port(1433)
///     .authentication(AuthMethod::sql_server("SA", "<YourStrong@Passw0rd>"))
///     .trust_cert()
///     .build();
/// ```
#[derive(Clone, Debug)]
pub struct ConfigBuilder {
    inner: Config,
}

impl ConfigBuilder {
    /// See [`Config::host`].
    pub fn host(&mut self, host: impl ToString) -> &mut Self {
        self.inner.host(host);
        self
    }

    /// See [`Config::port`].
    pub fn port(&mut self, port: u16) -> &mut Self {
        self.inner.port(port);
        self
    }

    /// See [`Config::database`].
    pub fn database(&mut self, database: impl ToString) -> &mut Self {
        self.inner.database(database);
        self
    }

    /// See [`Config::instance_name`].
    pub fn instance_name(&mut self, name: impl ToString) -> &mut Self {
        self.inner.instance_name(name);
        self
    }

    /// See [`Config::application_name`].
    pub fn application_name(&mut self, name: impl ToString) -> &mut Self {
        self.inner.application_name(name);
        self
    }

    /// See [`Config::client_name`].
    pub fn client_name(&mut self, name: impl ToString) -> &mut Self {
        self.inner.client_name(name);
        self
    }

    /// See [`Config::encryption`].
    pub fn encryption(&mut self, encryption: EncryptionLevel) -> &mut Self {
        self.inner.encryption(encryption);
        self
    }

    /// See [`Config::trust_cert`].
    ///
    /// # Panics
    /// Will panic in case `trust_cert_ca`, `trust_cert_ca_bundle` or
    /// `trust_webpki_roots` was called before.
    pub fn trust_cert(&mut self) -> &mut Self {
        self.inner.trust_cert();
        self
    }

    /// See [`Config::trust_cert_ca`].
    ///
    /// # Panics
    /// Will panic in case `trust_cert`, `trust_cert_ca_bundle` or
    /// `trust_webpki_roots` was called before.
    pub fn trust_cert_ca(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.inner.trust_cert_ca(path);
        self
    }

    /// See [`Config::trust_cert_ca_only`].
    pub fn trust_cert_ca_only(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.inner.trust_cert_ca_only(path);
        self
    }

    /// See [`Config::trust_cert_ca_bundle_only`].
    pub fn trust_cert_ca_bundle_only(&mut self, bundle: impl Into<Vec<u8>>) -> &mut Self {
        self.inner.trust_cert_ca_bundle_only(bundle);
        self
    }

    /// See [`Config::trust_cert_ca_bundle`].
    ///
    /// # Panics
    /// Will panic in case `trust_cert`, `trust_cert_ca` or
    /// `trust_webpki_roots` was called before.
    pub fn trust_cert_ca_bundle(&mut self, bundle: impl Into<Vec<u8>>) -> &mut Self {
        self.inner.trust_cert_ca_bundle(bundle);
        self
    }

    /// See [`Config::trust_webpki_roots`].
    ///
    /// # Panics
    /// Will panic in case `trust_cert`, `trust_cert_ca` or
    /// `trust_cert_ca_bundle` was called before.
    #[cfg(feature = "rustls-webpki-roots")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-webpki-roots"))
    )]
    pub fn trust_webpki_roots(&mut self) -> &mut Self {
        self.inner.trust_webpki_roots();
        self
    }

    /// See [`Config::client_certificate`].
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    pub fn client_certificate(
        &mut self,
        cert: impl Into<PathBuf>,
        key: impl Into<PathBuf>,
    ) -> &mut Self {
        self.inner.client_certificate(cert, key);
        self
    }

    /// See [`Config::client_certificate_pkcs12`].
    #[cfg(any(feature = "native-tls", feature = "vendored-openssl"))]
    pub fn client_certificate_pkcs12(
        &mut self,
        path: impl Into<PathBuf>,
        password: impl Into<String>,
    ) -> &mut Self {
        self.inner.client_certificate_pkcs12(path, password);
        self
    }

    /// See [`Config::rustls_server_cert_verifier`].
    #[cfg(feature = "rustls-no-provider")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-no-provider"))
    )]
    pub fn rustls_server_cert_verifier(
        &mut self,
        verifier: std::sync::Arc<dyn tokio_rustls::rustls::client::danger::ServerCertVerifier>,
    ) -> &mut Self {
        self.inner.rustls_server_cert_verifier(verifier);
        self
    }

    /// See [`Config::rustls_client_cert_resolver`].
    #[cfg(feature = "rustls-no-provider")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-no-provider"))
    )]
    pub fn rustls_client_cert_resolver(
        &mut self,
        resolver: std::sync::Arc<dyn tokio_rustls::rustls::client::ResolvesClientCert>,
    ) -> &mut Self {
        self.inner.rustls_client_cert_resolver(resolver);
        self
    }

    /// See [`Config::rustls_crypto_provider`].
    #[cfg(feature = "rustls-no-provider")]
    #[cfg_attr(
        all(docsrs, feature = "docs"),
        doc(cfg(feature = "rustls-no-provider"))
    )]
    pub fn rustls_crypto_provider(
        &mut self,
        provider: std::sync::Arc<tokio_rustls::rustls::crypto::CryptoProvider>,
    ) -> &mut Self {
        self.inner.rustls_crypto_provider(provider);
        self
    }

    /// See [`Config::host_name_in_certificate`].
    pub fn host_name_in_certificate(&mut self, name: impl ToString) -> &mut Self {
        self.inner.host_name_in_certificate(name);
        self
    }

    /// See [`Config::authentication`].
    pub fn authentication(&mut self, auth: AuthMethod) -> &mut Self {
        self.inner.authentication(auth);
        self
    }

    /// See [`Config::readonly`].
    pub fn readonly(&mut self, readonly: bool) -> &mut Self {
        self.inner.readonly(readonly);
        self
    }

    /// See [`Config::handshake_timeout`].
    pub fn handshake_timeout(&mut self, timeout: Option<std::time::Duration>) -> &mut Self {
        self.inner.handshake_timeout(timeout);
        self
    }

    /// See [`Config::command_timeout`].
    pub fn command_timeout(&mut self, timeout: Option<std::time::Duration>) -> &mut Self {
        self.inner.command_timeout(timeout);
        self
    }

    /// See [`Config::utf8_support`].
    pub fn utf8_support(&mut self, enabled: bool) -> &mut Self {
        self.inner.utf8_support(enabled);
        self
    }

    /// See [`Config::json_support`].
    pub fn json_support(&mut self, enabled: bool) -> &mut Self {
        self.inner.json_support(enabled);
        self
    }

    /// See [`Config::vector_support`].
    pub fn vector_support(&mut self, enabled: bool) -> &mut Self {
        self.inner.vector_support(enabled);
        self
    }

    /// See [`Config::lossy_codepage_decoding`].
    pub fn lossy_codepage_decoding(&mut self, enabled: bool) -> &mut Self {
        self.inner.lossy_codepage_decoding(enabled);
        self
    }

    /// See [`Config::lossy_utf16_decoding`].
    pub fn lossy_utf16_decoding(&mut self, enabled: bool) -> &mut Self {
        self.inner.lossy_utf16_decoding(enabled);
        self
    }

    /// See [`Config::send_string_parameters_as_unicode`].
    pub fn send_string_parameters_as_unicode(&mut self, enabled: bool) -> &mut Self {
        self.inner.send_string_parameters_as_unicode(enabled);
        self
    }

    /// See [`Config::multi_subnet_failover`].
    pub fn multi_subnet_failover(&mut self, multi_subnet_failover: bool) -> &mut Self {
        self.inner.multi_subnet_failover(multi_subnet_failover);
        self
    }

    /// See [`Config::packet_size`]. Unlike this builder's other setters,
    /// returns a [`Result`](crate::Result) since the packet size is range-
    /// validated; use `?` to keep chaining on success.
    pub fn packet_size(&mut self, size: u32) -> crate::Result<&mut Self> {
        self.inner.packet_size(size)?;
        Ok(self)
    }

    /// See [`Config::service_principal_name`]. Like
    /// [`packet_size`](Self::packet_size), returns a
    /// [`Result`](crate::Result) since the value is validated.
    pub fn service_principal_name(&mut self, spn: impl Into<String>) -> crate::Result<&mut Self> {
        self.inner.service_principal_name(spn)?;
        Ok(self)
    }

    /// Finalizes this builder into a [`Config`]. The builder remains usable
    /// afterward (e.g. to `build()` a second, slightly different `Config`
    /// from a shared base).
    pub fn build(&self) -> Config {
        self.inner.clone()
    }
}

/// The TCP port SQL Browser gave for the named instance, or zero before
/// `connect_named` has found one. Atomic because `connect_named` borrows the
/// `Config`.
#[derive(Debug, Default)]
pub(crate) struct ResolvedPort(AtomicU16);

impl ResolvedPort {
    #[cfg(any(feature = "sql-browser-tokio", feature = "sql-browser-smol"))]
    pub(crate) fn set(&self, port: u16) {
        self.0.store(port, Ordering::Relaxed);
    }

    fn get(&self) -> Option<u16> {
        Some(self.0.load(Ordering::Relaxed)).filter(|port| *port != 0)
    }
}

impl Clone for ResolvedPort {
    fn clone(&self) -> Self {
        Self(AtomicU16::new(self.0.load(Ordering::Relaxed)))
    }
}

fn warn_about_ignored_keywords(ignored: usize) {
    if ignored > 0 {
        tracing::event!(
            tracing::Level::WARN,
            ignored,
            "The connection string has keywords this crate doesn't support; they have no effect"
        );
    }
}

pub(crate) struct ServerDefinition {
    host: Option<String>,
    port: Option<u16>,
    instance: Option<String>,
}

// Each keyword's synonyms. Parsing and the ADO warning use these same slices,
// so the spellings they know stay in sync.
const USER: &[&str] = &["uid", "username", "user", "user id"];
const PASSWORD: &[&str] = &["password", "pwd"];
const INTEGRATED_SECURITY: &[&str] = &[
    "integratedsecurity",
    "integrated security",
    "trusted_connection",
];
const AUTHENTICATION: &[&str] = &["authentication"];
const DATABASE: &[&str] = &["database", "initial catalog", "databasename"];
const APPLICATION_NAME: &[&str] = &["application name", "applicationname"];
const TRUST_CERT: &[&str] = &["trustservercertificate", "trust server certificate"];
const TRUST_CERT_CA: &[&str] = &["trustservercertificateca"];
const CERTIFICATE_NAME: &[&str] = &[
    "hostnameincertificate",
    "hostname in certificate",
    "host name in certificate",
];
const WORKSTATION: &[&str] = &["workstationid", "workstation id"];
const ENCRYPT: &[&str] = &["encrypt"];
const APPLICATION_INTENT: &[&str] = &["applicationintent", "application intent"];
const MULTI_SUBNET: &[&str] = &["multisubnetfailover", "multi subnet failover"];
const KEYWORD_GROUPS: &[&[&str]] = &[
    USER,
    PASSWORD,
    INTEGRATED_SECURITY,
    AUTHENTICATION,
    DATABASE,
    APPLICATION_NAME,
    TRUST_CERT,
    TRUST_CERT_CA,
    CERTIFICATE_NAME,
    WORKSTATION,
    ENCRYPT,
    APPLICATION_INTENT,
    MULTI_SUBNET,
];

pub(crate) trait ConfigString {
    fn dict(&self) -> &HashMap<String, String>;

    fn server(&self) -> crate::Result<ServerDefinition>;

    fn keyword(&self, names: &[&str]) -> Option<&String> {
        names.iter().find_map(|name| self.dict().get(*name))
    }

    fn authentication(&self) -> crate::Result<AuthMethod> {
        let user = self.keyword(USER).map(|s| s.as_str());

        let pw = self.keyword(PASSWORD).map(|s| s.as_str());

        // Checked once here rather than repeated in a `#[cfg(...)]`-gated
        // match arm per backend (winauth/sspi-rs/integrated-auth-gssapi),
        // which would otherwise duplicate this same guard condition up to
        // three times.
        let integrated_security_requested = match self.keyword(INTEGRATED_SECURITY) {
            Some(val) => val.to_lowercase() == "sspi" || Self::parse_bool(val)?,
            None => false,
        };

        // `Authentication` names a login method. SQL logins are the only one a
        // connection string can ask for this way, and ignoring any other would
        // send a different login. The value isn't echoed: an unquoted `;` in a
        // password can put part of it here.
        if let Some(method) = self.keyword(AUTHENTICATION) {
            match method.replace(' ', "").to_ascii_lowercase().as_str() {
                "" | "notspecified" => {}
                "sqlpassword" if !integrated_security_requested => {}
                "sqlpassword" => {
                    return Err(crate::Error::Conversion(
                        "Authentication=SqlPassword and integrated security are mutually \
                         exclusive"
                            .into(),
                    ))
                }
                _ => {
                    return Err(crate::Error::Conversion(
                        "Authentication supports only SqlPassword and NotSpecified. For \
                         Entra ID, remove it and set AuthMethod::aad_token on the Config."
                            .into(),
                    ))
                }
            }
        }

        if !integrated_security_requested {
            return Ok(AuthMethod::sql_server(user.unwrap_or(""), pw.unwrap_or("")));
        }

        // An explicit integrated login must never fall through to SQL auth.
        cfg_if::cfg_if! {
            if #[cfg(any(all(windows, feature = "winauth"), all(unix, feature = "sspi-rs")))] {
                match (user, pw) {
                    #[cfg(any(all(windows, feature = "winauth"), all(unix, feature = "integrated-auth-gssapi")))]
                    (None, None) => Ok(AuthMethod::Integrated),
                    (Some(user), Some(pw)) if !user.is_empty() && !pw.is_empty() =>
                        Ok(AuthMethod::windows(user, pw)),
                    _ => Err(crate::Error::Conversion(
                        "IntegratedSecurity requires both a username and a password for explicit Windows authentication".into(),
                    )),
                }
            } else if #[cfg(all(unix, feature = "integrated-auth-gssapi"))] {
                // GSSAPI uses the current user's Kerberos ticket cache.
                Ok(AuthMethod::Integrated)
            } else {
                Err(crate::Error::Conversion(
                    "IntegratedSecurity needs winauth on Windows or integrated-auth-gssapi or sspi-rs on Unix".into(),
                ))
            }
        }
    }

    fn database(&self) -> Option<String> {
        self.keyword(DATABASE).map(|db| db.to_string())
    }

    fn application_name(&self) -> Option<String> {
        self.keyword(APPLICATION_NAME).map(|name| name.to_string())
    }

    fn trust_cert(&self) -> crate::Result<bool> {
        self.keyword(TRUST_CERT)
            .map(Self::parse_bool)
            .unwrap_or(Ok(false))
    }

    fn trust_cert_ca(&self) -> Option<String> {
        self.keyword(TRUST_CERT_CA).map(|ca| ca.to_string())
    }

    fn host_name_in_certificate(&self) -> Option<String> {
        self.keyword(CERTIFICATE_NAME).map(|name| name.to_string())
    }

    fn client_name(&self) -> Option<String> {
        self.keyword(WORKSTATION).map(|name| name.to_string())
    }

    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    fn encrypt(&self) -> crate::Result<EncryptionLevel> {
        self.keyword(ENCRYPT)
            .map(|val| match Self::parse_encrypt(val) {
                Ok(true) => Ok(EncryptionLevel::Required),
                Ok(false) => Ok(EncryptionLevel::Off),
                Err(_) if val == "DANGER_PLAINTEXT" => Ok(EncryptionLevel::NotSupported),
                Err(_) if val.eq_ignore_ascii_case("strict") => Ok(EncryptionLevel::Strict),
                Err(e) => Err(e),
            })
            // No `encrypt` key: Required, matching modern ADO.NET
            // (Microsoft.Data.SqlClient 4.0+) and `Config::new()`'s own default.
            // It used to be Off (only the login encrypted). Upstream Tiberius
            // 0.13.0 made the same change (3e6afc3).
            .unwrap_or(Ok(EncryptionLevel::Required))
    }

    #[cfg(not(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )))]
    fn encrypt(&self) -> crate::Result<EncryptionLevel> {
        // Security (upstream Tiberius #305, ported from tiberius-rs/tiberius
        // bd3251a): a no-TLS build cannot encrypt, so an explicit request to
        // do so must fail loudly rather than silently connect in plaintext.
        // Tokens are classified exactly like the with-TLS `encrypt()` above:
        // `true`/`yes`/`strict` become a TLS-missing error, while opting out
        // (`false`/`no`/`DANGER_PLAINTEXT`) and an omitted keyword still
        // resolve to `NotSupported`. Unrecognized tokens keep the bad-boolean
        // error.
        let Some(val) = self.keyword(ENCRYPT) else {
            return Ok(EncryptionLevel::NotSupported);
        };

        match Self::parse_encrypt(val) {
            Ok(false) => Ok(EncryptionLevel::NotSupported),
            Err(_) if val == "DANGER_PLAINTEXT" => Ok(EncryptionLevel::NotSupported),
            Ok(true) => Err(Self::tls_backend_missing()),
            Err(_) if val.eq_ignore_ascii_case("strict") => Err(Self::tls_backend_missing()),
            Err(e) => Err(e),
        }
    }

    #[cfg(not(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )))]
    fn tls_backend_missing() -> crate::Error {
        crate::Error::Tls(
            "encryption was requested (`encrypt=...`) but the crate was compiled without a TLS \
             backend; enable one of the `native-tls`, `rustls`, `rustls-no-provider`, or \
             `vendored-openssl` features."
                .to_string(),
        )
    }

    /// `encrypt` as a boolean, including `Microsoft.Data.SqlClient`'s names
    /// for the two values.
    fn parse_encrypt(val: &str) -> crate::Result<bool> {
        match val.trim() {
            val if val.eq_ignore_ascii_case("mandatory") => Ok(true),
            val if val.eq_ignore_ascii_case("optional") => Ok(false),
            val => Self::parse_bool(val),
        }
    }

    fn parse_bool<T: AsRef<str>>(v: T) -> crate::Result<bool> {
        match v.as_ref().trim().to_lowercase().as_str() {
            "true" | "yes" => Ok(true),
            "false" | "no" => Ok(false),
            _ => Err(crate::Error::Conversion(
                "Connection string: Not a valid boolean".into(),
            )),
        }
    }

    fn readonly(&self) -> crate::Result<bool> {
        match self.keyword(APPLICATION_INTENT).map(|s| s.trim()) {
            None => Ok(false),
            Some(s) if s.eq_ignore_ascii_case("ReadWrite") => Ok(false),
            Some(s) if s.eq_ignore_ascii_case("ReadOnly") => Ok(true),
            _ => Err(crate::Error::Conversion(
                "ApplicationIntent must be ReadOnly or ReadWrite".into(),
            )),
        }
    }

    fn multi_subnet_failover(&self) -> crate::Result<bool> {
        self.keyword(MULTI_SUBNET)
            .map(Self::parse_bool)
            .unwrap_or(Ok(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // December 31 audit, D-1: the first spelling in a fixed list used to win,
    // so an appended `Trust Server Certificate=false` left validation off.
    #[test]
    fn a_port_in_a_connection_string_is_the_servers_port() -> crate::Result<()> {
        // With both, the client connects to the port; SQL Browser isn't asked.
        let configs = [
            Config::from_ado_string("server=tcp:db\\SALES,1500")?,
            Config::from_jdbc_string("jdbc:sqlserver://db\\SALES:1500")?,
            Config::from_jdbc_string("jdbc:sqlserver://db\\SALES;portNumber=1500")?,
        ];
        for config in configs {
            assert_eq!("db:1500", config.get_addr());
            assert_eq!(config.instance_name, None);
            assert_eq!(config.spn(), "MSSQLSvc/db:1500");
        }

        // Without a port, the instance is looked up.
        let config = Config::from_ado_string("server=tcp:db\\SALES")?;
        assert_eq!(config.instance_name.as_deref(), Some("SALES"));
        assert_eq!("db:1434", config.get_addr());
        Ok(())
    }

    #[test]
    fn jdbc_server_properties_name_the_server() -> crate::Result<()> {
        let config = Config::from_jdbc_string(
            "jdbc:sqlserver://;serverName=prod-db;portNumber=1444;user=u;password=p",
        )?;
        assert_eq!("prod-db:1444", config.get_addr());

        let config = Config::from_jdbc_string("jdbc:sqlserver://;server=prod-db;port=1444")?;
        assert_eq!("prod-db:1444", config.get_addr());

        let config =
            Config::from_jdbc_string("jdbc:sqlserver://;serverName=db;instanceName=SALES")?;
        assert_eq!(config.instance_name.as_deref(), Some("SALES"));
        let config = Config::from_jdbc_string("jdbc:sqlserver://;serverName={db\\SALES}")?;
        assert_eq!(config.instance_name.as_deref(), Some("SALES"));
        assert_eq!("db:1434", config.get_addr());

        // Saying the same thing twice is fine.
        let config = Config::from_jdbc_string("jdbc:sqlserver://DB:1444;serverName=db;port=1444")?;
        assert_eq!("DB:1444", config.get_addr());

        for conflicting in [
            "jdbc:sqlserver://db;serverName=other",
            "jdbc:sqlserver://db:1433;portNumber=1444",
            "jdbc:sqlserver://db\\A;instanceName=B",
            "jdbc:sqlserver://;serverName=a;server=b",
            "jdbc:sqlserver://;serverName=db;portNumber=x",
            "jdbc:sqlserver://;serverName=db;portNumber=0",
        ] {
            let result = Config::from_jdbc_string(conflicting);
            assert!(result.is_err(), "{conflicting}");
        }
        Ok(())
    }

    #[test]
    fn the_last_synonym_wins_in_ado_strings() {
        let parse = |s: &str| Config::from_ado_string(s).unwrap();
        for names in [
            ["TrustServerCertificate", "Trust Server Certificate"],
            ["Trust Server Certificate", "TrustServerCertificate"],
            ["TrustServerCertificate", "TRUSTSERVERCERTIFICATE"],
        ] {
            let [first, last] = names;
            let config = parse(&format!("{first}=true;{last}=false"));
            assert!(matches!(config.trust, TrustConfig::Default), "{names:?}");
            let config = parse(&format!("{first}=false;{last}=true"));
            assert!(matches!(config.trust, TrustConfig::TrustAll), "{names:?}");
        }

        // Every group of synonyms, in both orders.
        for group in KEYWORD_GROUPS {
            for first in *group {
                for last in group.iter().filter(|last| *last != first) {
                    let ado: ado_net::AdoNetConfig =
                        format!("{first}=old;{last}=new").parse().unwrap();
                    assert_eq!(
                        Some("new"),
                        ado.keyword(group).map(|s| s.as_str()),
                        "{first}, {last}"
                    );
                }
            }
        }
        assert_eq!("b:1433", parse("server=a;data source=b").get_addr());
        assert_eq!("a:1433", parse("data source=b;server=a").get_addr());
    }

    // A JDBC string's properties arrive without their order, so there is no
    // last one to prefer.
    #[test]
    fn conflicting_synonyms_are_rejected_in_jdbc_strings() {
        let parse = |s: &str| Config::from_jdbc_string(&format!("jdbc:sqlserver://db;{s}"));
        for conflict in [
            "trustServerCertificate=true;{trust server certificate}=false",
            "trustServerCertificate=false;{trust server certificate}=true",
            "user=alice;uid=bob",
            "password=hunter2;pwd=hunter3",
        ] {
            let err = parse(conflict).unwrap_err().to_string();
            assert!(err.contains("conflicting"), "{conflict}: {err}");
            assert!(!err.contains("hunter"), "{err}");
        }
        let agreed = parse("trustServerCertificate=true;{trust server certificate}=true").unwrap();
        assert!(matches!(agreed.trust, TrustConfig::TrustAll));
    }

    // December 31 audit, D-2: `Trusted_Connection` was ignored, which turned
    // an integrated login into a SQL one.
    #[test]
    fn trusted_connection_means_integrated_security() {
        let auth = |s: &str| format!("{:?}", Config::from_ado_string(s).map(|c| c.auth));
        for credentials in ["", "uid=sample", "uid=sample;pwd=p"] {
            for value in ["true", "yes", "SSPI", "false", "no", "maybe"] {
                assert_eq!(
                    auth(&format!("IntegratedSecurity={value};{credentials}")),
                    auth(&format!("Trusted_Connection={value};{credentials}")),
                    "{value};{credentials}"
                );
            }
        }
        assert!(matches!(
            Config::from_ado_string("Integrated Security=true;Trusted_Connection=no;uid=a;pwd=p")
                .unwrap()
                .auth,
            AuthMethod::SqlServer(_)
        ));
    }

    #[test]
    fn unsupported_authentication_keyword_values_are_rejected() {
        let parse_both = |s: &str| {
            [
                Config::from_ado_string(&format!("server=db;uid=a;pwd=p;{s}")),
                Config::from_jdbc_string(&format!("jdbc:sqlserver://db;uid=a;pwd=p;{s}")),
            ]
        };
        for value in [
            "Active Directory Integrated",
            "ActiveDirectoryPassword",
            "Active Directory Default",
            "unknown",
        ] {
            for parsed in parse_both(&format!("Authentication={value}")) {
                assert!(
                    matches!(parsed, Err(crate::Error::Conversion(ref m)) if m.contains("Authentication")),
                    "{value}: {parsed:?}"
                );
            }
        }
        for value in ["SqlPassword", "Sql Password", "NotSpecified"] {
            for parsed in parse_both(&format!("Authentication={value}")) {
                assert!(matches!(parsed.unwrap().auth, AuthMethod::SqlServer(_)));
            }
        }
        // An empty value is no value, as in ADO.NET.
        assert!(Config::from_ado_string("uid=a;pwd=p;Authentication=").is_ok());
        for parsed in parse_both("Authentication=SqlPassword;IntegratedSecurity=true") {
            assert!(
                matches!(parsed, Err(crate::Error::Conversion(ref m)) if m.contains("Authentication")),
                "{parsed:?}"
            );
        }
    }

    #[test]
    fn routing_rejects_ambiguous_settings() {
        let mut config = Config::new();
        config.port(0);
        assert!(config.validate_port().is_err());
        for intent in ["ReadOnyl", "unknown"] {
            assert!(Config::from_ado_string(&format!("Application Intent={intent}")).is_err());
            assert!(Config::from_jdbc_string(&format!(
                "jdbc:sqlserver://db;applicationIntent={intent}"
            ))
            .is_err());
        }
        assert!(Config::from_jdbc_string("jdbc:sqlserver://db:0").is_err());
        assert!(
            Config::from_jdbc_string("jdbc:sqlserver://db:1;applicationIntent=rEaDoNlY")
                .unwrap()
                .readonly
        );
        assert!(
            !Config::from_jdbc_string("jdbc:sqlserver://db:65535;applicationIntent=rEaDwRiTe")
                .unwrap()
                .readonly
        );
    }

    #[test]
    fn the_spn_defaults_to_host_and_port_and_can_be_overridden() {
        let mut config = Config::new();
        config.host("db.example.com");
        config.port(1444);
        assert_eq!(config.spn(), "MSSQLSvc/db.example.com:1444");
        assert_eq!(config.get_service_principal_name(), None);

        config
            .service_principal_name("MSSQLSvc/sql.corp.example.com:1433@CORP.EXAMPLE.COM")
            .unwrap();
        assert_eq!(
            config.spn(),
            "MSSQLSvc/sql.corp.example.com:1433@CORP.EXAMPLE.COM"
        );

        let built = Config::builder()
            .service_principal_name("MSSQLSvc/alias:1433")
            .unwrap()
            .build();
        assert_eq!(
            built.get_service_principal_name(),
            Some("MSSQLSvc/alias:1433")
        );
    }

    #[test]
    fn an_empty_or_nul_spn_is_rejected_and_keeps_the_previous_value() {
        let mut config = Config::new();
        config.service_principal_name("MSSQLSvc/kept:1433").unwrap();
        for bad in ["", "  ", "MSSQLSvc/a\0b:1433"] {
            assert!(
                matches!(
                    config.service_principal_name(bad),
                    Err(crate::Error::Conversion(_))
                ),
                "{bad:?}"
            );
        }
        assert_eq!(
            config.get_service_principal_name(),
            Some("MSSQLSvc/kept:1433")
        );
    }

    /// Never a connection-string key: ADO.NET's `Server SPN` and JDBC's
    /// `serverSpn` are ignored.
    #[test]
    fn connection_strings_cannot_set_the_spn() {
        let ado =
            Config::from_ado_string("server=tcp:db,1433;Server SPN=MSSQLSvc/evil:1433").unwrap();
        assert_eq!(ado.get_service_principal_name(), None);
        assert_eq!(ado.spn(), "MSSQLSvc/db:1433");

        let jdbc =
            Config::from_jdbc_string("jdbc:sqlserver://db:1433;serverSpn={MSSQLSvc/evil:1433}")
                .unwrap();
        assert_eq!(jdbc.get_service_principal_name(), None);
        assert_eq!(jdbc.spn(), "MSSQLSvc/db:1433");
    }

    #[test]
    fn address_defaults_cover_local_named_and_explicit_ports() {
        let mut config = Config::new();
        assert_eq!("localhost:1433", config.get_addr());
        config.host(".");
        config.instance_name("SQLEXPRESS");
        assert_eq!("localhost:1434", config.get_addr());
        config.port(1444);
        assert_eq!("localhost:1444", config.get_addr());
    }

    #[cfg(feature = "rustls-no-provider")]
    #[test]
    fn client_certificate_debug_lists_paths_without_secret_material() {
        let mut config = Config::new();
        config.client_certificate("client.pem", "client.key");
        let shown = format!("{config:?}");
        assert!(shown.contains("client.pem"), "{shown}");
        assert!(shown.contains("client.key"), "{shown}");
    }

    #[cfg(feature = "rustls-no-provider")]
    #[test]
    fn builder_exercises_every_chainable_setting() {
        use std::time::Duration;

        let config = Config::builder()
            .host("db.example.com")
            .port(1444)
            .database("app")
            .instance_name("SQLEXPRESS")
            .application_name("coverage")
            .client_name("runner")
            .encryption(EncryptionLevel::Strict)
            .trust_cert_ca_only("ca.pem")
            .client_certificate("client.pem", "client.key")
            .host_name_in_certificate("sql.example.com")
            .authentication(AuthMethod::sql_server("user", "secret"))
            .readonly(true)
            .handshake_timeout(Some(Duration::from_secs(1)))
            .command_timeout(None)
            .lossy_codepage_decoding(true)
            .lossy_utf16_decoding(true)
            .send_string_parameters_as_unicode(false)
            .multi_subnet_failover(true)
            .build();

        assert_eq!(config.instance_name.as_deref(), Some("SQLEXPRESS"));
        assert_eq!(config.application_name.as_deref(), Some("coverage"));
        assert_eq!(config.client_name.as_deref(), Some("runner"));
        assert!(matches!(config.trust, TrustConfig::CaCertificateOnly(_)));
        assert!(config.readonly);
        assert!(config.get_lossy_codepage_decoding());
        assert!(config.get_lossy_utf16_decoding());
        assert!(!Config::new().get_lossy_utf16_decoding());
        assert!(!config.send_string_parameters_as_unicode);
        assert!(config.get_multi_subnet_failover());

        let bundle = Config::builder()
            .trust_cert_ca_bundle(b"certificate".to_vec())
            .build();
        assert!(matches!(bundle.trust, TrustConfig::CaCertificateBundle(_)));

        let trusted = Config::builder().trust_cert().build();
        assert!(matches!(trusted.trust, TrustConfig::TrustAll));

        let ca = Config::builder().trust_cert_ca("ca.pem").build();
        assert!(matches!(ca.trust, TrustConfig::CaCertificateLocation(_)));

        #[cfg(any(feature = "native-tls", feature = "vendored-openssl"))]
        {
            let pkcs12 = Config::builder()
                .client_certificate_pkcs12("client.p12", "secret")
                .build();
            assert!(matches!(
                pkcs12.client_cert,
                Some(ClientCertSource::Pkcs12 { .. })
            ));
        }
    }

    #[test]
    fn connection_string_populates_instance_hostname_and_client_name() {
        let config = Config::from_ado_string(
            "server=db\\SQLEXPRESS;user id=sa;password=p;\
             HostNameInCertificate=sql.example.com;Workstation ID=runner",
        )
        .unwrap();
        assert_eq!(config.instance_name.as_deref(), Some("SQLEXPRESS"));
        assert_eq!(
            config.host_name_in_certificate.as_deref(),
            Some("sql.example.com")
        );
        assert_eq!(config.client_name.as_deref(), Some("runner"));
    }

    #[test]
    fn trust_modes_are_mutually_exclusive_in_every_order() {
        for configure in [
            (|config: &mut Config| {
                config.trust_cert();
                config.trust_cert_ca("ca.pem");
            }) as fn(&mut Config),
            |config| {
                config.trust_cert_ca("ca.pem");
                config.trust_cert();
            },
            |config| {
                config.trust_cert_ca_bundle(Vec::new());
                config.trust_cert_ca("ca.pem");
            },
            |config| {
                config.trust_cert_ca("ca.pem");
                config.trust_cert_ca_bundle(Vec::new());
            },
            |config| {
                config.trust_cert();
                config.trust_cert_ca_only("ca.pem");
            },
            |config| {
                config.trust_cert_ca_only("ca.pem");
                config.trust_cert_ca_bundle_only(Vec::new());
            },
            |config| {
                config.trust_cert_ca_bundle_only(Vec::new());
                config.trust_cert_ca("ca.pem");
            },
        ] {
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                configure(&mut Config::new());
            }))
            .is_err());
        }

        assert!(Config::from_ado_string("server=db;Encrypt=maybe").is_err());
    }

    #[cfg(any(feature = "native-tls", feature = "vendored-openssl"))]
    #[test]
    fn pkcs12_password_is_redacted_from_debug() {
        let mut config = Config::new();
        config.client_certificate_pkcs12("/x/client.p12", "s3cret-pass");
        let shown = format!("{config:?}");
        assert!(!shown.contains("s3cret-pass"), "{shown}");
        assert!(shown.contains("client.p12"), "{shown}");
    }

    #[test]
    fn timeouts_default_to_ado_net_values_and_round_trip() {
        use std::time::Duration;
        let mut config = Config::new();
        assert_eq!(
            config.get_handshake_timeout(),
            Some(Duration::from_secs(15))
        );
        assert_eq!(config.get_command_timeout(), Some(Duration::from_secs(30)));

        config.handshake_timeout(None);
        config.command_timeout(Some(Duration::from_millis(1)));
        assert_eq!(config.get_handshake_timeout(), None);
        assert_eq!(config.get_command_timeout(), Some(Duration::from_millis(1)));

        let built = Config::builder()
            .handshake_timeout(Some(Duration::from_secs(3)))
            .command_timeout(None)
            .build();
        assert_eq!(built.get_handshake_timeout(), Some(Duration::from_secs(3)));
        assert_eq!(built.get_command_timeout(), None);
    }

    #[test]
    fn conflicting_trust_settings_in_connection_string_error_instead_of_panicking() {
        let s = "server=tcp:localhost,1433;TrustServerCertificate=true;\
                 TrustServerCertificateCA=/tmp/ca.pem";
        let err = Config::from_ado_string(s).unwrap_err();
        assert!(matches!(err, crate::Error::Conversion(_)), "{err:?}");
    }

    #[test]
    fn client_name_defaults_to_none() {
        let config = Config::new();
        assert_eq!(None, config.client_name);
    }

    #[test]
    fn client_name_can_be_set() {
        let mut config = Config::new();
        config.client_name("app-host-01");
        assert_eq!(Some("app-host-01".to_string()), config.client_name);
    }

    // Regression test for #336: trust_cert_ca used to take `impl ToString`,
    // which can't represent a non-UTF8 path. `Into<PathBuf>` (implemented
    // for `&str`/`String`/`PathBuf`, among others) covers every caller the
    // old bound did, plus a `PathBuf` built from non-UTF8 bytes directly.
    #[test]
    fn trust_cert_ca_accepts_a_pathbuf_directly() {
        use std::path::{Path, PathBuf};

        let mut config = Config::new();
        config.trust_cert_ca(PathBuf::from("some/path.crt"));

        match &config.trust {
            TrustConfig::CaCertificateLocation(path) => {
                assert_eq!(Path::new("some/path.crt"), path)
            }
            _ => panic!("expected CaCertificateLocation"),
        }
    }

    #[test]
    fn host_name_in_certificate_defaults_to_none() {
        let config = Config::new();
        assert_eq!(None, config.host_name_in_certificate);
    }

    #[test]
    fn host_name_in_certificate_can_be_set() {
        let mut config = Config::new();
        config.host_name_in_certificate("sql.example.com");
        assert_eq!(
            Some("sql.example.com".to_string()),
            config.host_name_in_certificate
        );
    }

    #[test]
    fn send_string_parameters_as_unicode_defaults_to_true() {
        let config = Config::new();
        assert!(config.send_string_parameters_as_unicode);
    }

    #[test]
    fn send_string_parameters_as_unicode_can_be_disabled() {
        let mut config = Config::new();
        config.send_string_parameters_as_unicode(false);
        assert!(!config.send_string_parameters_as_unicode);
    }

    #[test]
    fn multi_subnet_failover_defaults_to_false() {
        let config = Config::new();
        assert!(!config.get_multi_subnet_failover());
    }

    #[test]
    fn multi_subnet_failover_can_be_enabled() {
        let mut config = Config::new();
        config.multi_subnet_failover(true);
        assert!(config.get_multi_subnet_failover());
    }

    // Regression test for prisma/tiberius#313: reported "Key-value pairs
    // must be separated by a `;`" parsing this exact connection string.
    // Investigated, not reproducible against this fork's current
    // `connection-string = "0.2"` dependency — see issues.md.
    #[test]
    fn plain_ado_connection_string_parses() {
        let config = Config::from_ado_string(
            "Server=tcp:myspecialserver.mycompany.com,1433;Database=DB_MYDB;\
             User Id=myspecialuser;Password=goodpassword",
        )
        .unwrap();

        assert_eq!(
            config.host,
            Some("myspecialserver.mycompany.com".to_owned())
        );
        assert_eq!(config.port, Some(1433));
        assert_eq!(config.database, Some("DB_MYDB".to_owned()));
        assert!(matches!(config.auth, AuthMethod::SqlServer(_)));
    }

    #[test]
    fn multi_subnet_failover_absent_from_ado_string_defaults_to_false() {
        let config =
            Config::from_ado_string("server=tcp:localhost,1433;user id=SA;password=p").unwrap();
        assert!(!config.get_multi_subnet_failover());
    }

    #[test]
    fn multi_subnet_failover_true_in_ado_string() {
        let config = Config::from_ado_string(
            "server=tcp:localhost,1433;user id=SA;password=p;MultiSubnetFailover=True",
        )
        .unwrap();
        assert!(config.get_multi_subnet_failover());
    }

    #[test]
    fn multi_subnet_failover_false_in_ado_string() {
        let config = Config::from_ado_string(
            "server=tcp:localhost,1433;user id=SA;password=p;MultiSubnetFailover=False",
        )
        .unwrap();
        assert!(!config.get_multi_subnet_failover());
    }

    #[test]
    fn multi_subnet_failover_invalid_value_in_ado_string_errors() {
        let result = Config::from_ado_string(
            "server=tcp:localhost,1433;user id=SA;password=p;MultiSubnetFailover=maybe",
        );
        assert!(result.is_err());
    }

    #[test]
    fn multi_subnet_failover_true_in_jdbc_string() {
        let config = Config::from_jdbc_string(
            "jdbc:sqlserver://localhost:1433;user=SA;password=p;multiSubnetFailover=true",
        )
        .unwrap();
        assert!(config.get_multi_subnet_failover());
    }

    // Regression tests for prisma/tiberius#408 (SSPI/NTLM on Unix without
    // Kerberos): covers the connection-string dispatch for
    // `IntegratedSecurity`, which previously had no test coverage at all
    // regardless of backend, and which this fork's version of the feature
    // deduplicates into a single guard-condition check (see `authentication`
    // above) rather than repeating it per enabled backend.

    #[cfg(not(any(
        all(windows, feature = "winauth"),
        all(unix, any(feature = "sspi-rs", feature = "integrated-auth-gssapi"))
    )))]
    #[test]
    fn integrated_security_requires_a_supported_backend() {
        for credentials in ["", "uid=sample", "uid=sample;password=p"] {
            for parsed in [
                Config::from_ado_string(&format!("Integrated Security=true;{credentials}")),
                Config::from_jdbc_string(&format!(
                    "jdbc:sqlserver://db;IntegratedSecurity=SSPI;{credentials}"
                )),
            ] {
                assert!(
                    matches!(parsed, Err(crate::Error::Conversion(ref msg))
                    if msg.contains("IntegratedSecurity")),
                    "{parsed:?}"
                );
            }
        }
    }

    #[cfg(all(unix, feature = "sspi-rs"))]
    #[test]
    fn integrated_security_with_credentials_uses_windows_auth_via_sspi_rs() {
        let config = Config::from_ado_string(
            "server=tcp:localhost,1433;IntegratedSecurity=true;uid=DOMAIN\\alice;password=secret",
        )
        .unwrap();

        assert!(matches!(config.auth, AuthMethod::Windows(_)));
    }

    #[cfg(any(all(windows, feature = "winauth"), all(unix, feature = "sspi-rs")))]
    #[test]
    fn integrated_security_rejects_incomplete_credentials() {
        #[cfg(all(unix, not(feature = "integrated-auth-gssapi")))]
        assert!(Config::from_ado_string("IntegratedSecurity=true").is_err());

        for credentials in [
            "uid=alice",
            "password=p",
            "uid=;password=p",
            "uid=alice;pwd=",
        ] {
            let parsed = Config::from_ado_string(&format!("IntegratedSecurity=true;{credentials}"));
            assert!(
                matches!(parsed, Err(crate::Error::Conversion(_))),
                "{parsed:?}"
            );
        }
    }

    #[cfg(all(unix, feature = "integrated-auth-gssapi", not(feature = "sspi-rs")))]
    #[test]
    fn integrated_security_uses_gssapi_regardless_of_credentials() {
        // Preserves this crate's original behavior for gssapi-only builds:
        // GSSAPI always uses the system's Kerberos ticket cache, ignoring
        // any user/password given in the connection string.
        let config = Config::from_ado_string(
            "server=tcp:localhost,1433;IntegratedSecurity=true;uid=alice;password=secret",
        )
        .unwrap();

        assert!(matches!(config.auth, AuthMethod::Integrated));
    }

    #[cfg(all(unix, feature = "sspi-rs", feature = "integrated-auth-gssapi"))]
    #[test]
    fn integrated_security_prefers_explicit_credentials_over_gssapi_when_both_enabled() {
        let with_creds = Config::from_ado_string(
            "server=tcp:localhost,1433;IntegratedSecurity=true;uid=alice;password=secret",
        )
        .unwrap();
        assert!(matches!(with_creds.auth, AuthMethod::Windows(_)));

        let without_creds =
            Config::from_ado_string("server=tcp:localhost,1433;IntegratedSecurity=true").unwrap();
        assert!(matches!(without_creds.auth, AuthMethod::Integrated));
    }

    #[test]
    fn integrated_security_false_uses_sql_auth() {
        let config = Config::from_ado_string(
            "server=tcp:localhost,1433;IntegratedSecurity=false;uid=alice;password=secret",
        )
        .unwrap();

        assert!(matches!(config.auth, AuthMethod::SqlServer(_)));
    }

    #[test]
    fn packet_size_defaults_to_none() {
        let config = Config::new();
        assert_eq!(None, config.get_packet_size());
    }

    #[test]
    fn packet_size_can_be_set_within_range() {
        let mut config = Config::new();
        config.packet_size(8192).unwrap();
        assert_eq!(Some(8192), config.get_packet_size());
    }

    #[test]
    fn packet_size_accepts_the_documented_minimum() {
        let mut config = Config::new();
        config.packet_size(512).unwrap();
        assert_eq!(Some(512), config.get_packet_size());
    }

    #[test]
    fn packet_size_accepts_the_documented_maximum() {
        let mut config = Config::new();
        config.packet_size(32767).unwrap();
        assert_eq!(Some(32767), config.get_packet_size());
    }

    #[test]
    fn packet_size_rejects_below_minimum() {
        let mut config = Config::new();
        assert!(config.packet_size(511).is_err());
        assert_eq!(None, config.get_packet_size());
    }

    #[test]
    fn packet_size_rejects_above_maximum() {
        let mut config = Config::new();
        assert!(config.packet_size(32768).is_err());
        assert_eq!(None, config.get_packet_size());
    }

    #[test]
    fn packet_size_rejects_zero() {
        let mut config = Config::new();
        assert!(config.packet_size(0).is_err());
    }

    // Regression tests for prisma/tiberius#366 (ConfigBuilder): it must be a
    // pure addition alongside Config::new()'s existing direct setters, not a
    // replacement - the upstream PR removed Config::new() and every setter
    // entirely, breaking every existing caller.

    #[test]
    fn config_new_and_its_setters_still_exist() {
        // Compiles only if Config::new() and its setters are all still
        // present with their original (non-builder) signatures.
        let mut config = Config::new();
        config.host("localhost");
        config.port(1433);
        config.database("master");
        config.application_name("app");
        config.readonly(true);
        assert_eq!(Some("localhost".to_string()), config.host);
    }

    #[test]
    fn builder_produces_equivalent_config_to_direct_setters() {
        let mut direct = Config::new();
        direct.host("db.example.com");
        direct.port(1433);
        direct.database("my_db");
        direct.readonly(true);

        let built = Config::builder()
            .host("db.example.com")
            .port(1433)
            .database("my_db")
            .readonly(true)
            .build();

        assert_eq!(direct.host, built.host);
        assert_eq!(direct.port, built.port);
        assert_eq!(direct.database, built.database);
        assert_eq!(direct.readonly, built.readonly);
    }

    #[test]
    fn builder_can_be_reused_after_build() {
        let mut builder = Config::builder();
        builder.host("localhost");

        let first = builder.build();
        builder.port(9999);
        let second = builder.build();

        assert_eq!(Some("localhost".to_string()), first.host);
        assert_eq!(None, first.port);
        assert_eq!(Some("localhost".to_string()), second.host);
        assert_eq!(Some(9999), second.port);
    }

    #[test]
    fn builder_packet_size_propagates_validation_error() {
        let mut builder = Config::builder();
        assert!(builder.packet_size(0).is_err());
    }

    #[test]
    fn builder_packet_size_chains_on_success() {
        let built = Config::builder()
            .host("localhost")
            .packet_size(8192)
            .unwrap()
            .database("master")
            .build();

        assert_eq!(Some(8192), built.get_packet_size());
        assert_eq!(Some("master".to_string()), built.database);
    }

    // Regression tests for prisma/tiberius#330 (webpki-roots support).

    #[cfg(feature = "rustls-webpki-roots")]
    #[test]
    fn trust_webpki_roots_sets_trust_config() {
        let mut config = Config::new();
        config.trust_webpki_roots();
        assert!(matches!(config.trust, TrustConfig::WebPkiRoots));
    }

    #[cfg(feature = "rustls-webpki-roots")]
    #[test]
    #[should_panic(expected = "mutually exclusive")]
    fn trust_webpki_roots_after_trust_cert_panics() {
        let mut config = Config::new();
        config.trust_cert();
        config.trust_webpki_roots();
    }

    #[cfg(feature = "rustls-webpki-roots")]
    #[test]
    #[should_panic(expected = "mutually exclusive")]
    fn trust_cert_ca_after_trust_webpki_roots_panics() {
        let mut config = Config::new();
        config.trust_webpki_roots();
        config.trust_cert_ca("some/path.crt");
    }

    #[cfg(feature = "rustls-webpki-roots")]
    #[test]
    fn builder_trust_webpki_roots_chains() {
        let built = Config::builder()
            .host("localhost")
            .trust_webpki_roots()
            .database("master")
            .build();

        assert!(matches!(built.trust, TrustConfig::WebPkiRoots));
        assert_eq!(Some("master".to_string()), built.database);
    }

    #[test]
    fn builder_forwards_the_feature_extensions() {
        for enabled in [true, false] {
            let config = Config::builder()
                .utf8_support(enabled)
                .json_support(enabled)
                .vector_support(enabled)
                .build();
            assert_eq!(config.get_utf8_support(), enabled);
            assert_eq!(config.get_json_support(), enabled);
            assert_eq!(config.get_vector_support(), enabled);
        }
    }

    #[test]
    fn builder_forwards_a_pinned_ca_bundle() {
        let mut direct = Config::new();
        direct.trust_cert_ca_bundle_only(b"pem".to_vec());
        let built = Config::builder()
            .trust_cert_ca_bundle_only(b"pem".to_vec())
            .build();
        assert_eq!(format!("{:?}", direct.trust), format!("{:?}", built.trust));
    }

    #[cfg(feature = "rustls")]
    #[test]
    fn builder_forwards_the_crypto_provider() {
        let provider =
            std::sync::Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
        let config = Config::builder()
            .rustls_crypto_provider(provider.clone())
            .build();
        assert!(std::sync::Arc::ptr_eq(
            config.rustls_crypto_provider.as_ref().unwrap(),
            &provider
        ));
    }
}
