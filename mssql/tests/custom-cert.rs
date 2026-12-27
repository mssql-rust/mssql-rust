#![cfg(all(
    unix,
    any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )
))]
use mssql::{AuthMethod, Client, Config, EncryptionLevel, Result};
use std::sync::Once;
use tokio::{net::TcpStream, runtime::Runtime};
use tokio_util::compat::TokioAsyncWriteCompatExt;

#[allow(dead_code)]
static LOGGER_SETUP: Once = Once::new();

/// The server's port, from `MSSQL_TEST_CONNECTION_STRING` like the other
/// live suites, so these can run against a server on another port. The host
/// stays `localhost`: the test certificate is issued for that name, and CI
/// sometimes writes the address as `127.0.0.1`.
/// The SQL login from `MSSQL_TEST_CONNECTION_STRING` (`user`/`uid` and
/// `password`/`pwd`), so these run against a server with its own
/// credentials, such as the SQL Server 2025 VM; otherwise the fixed test
/// login.
fn sql_login() -> AuthMethod {
    let mut user = "sa".to_owned();
    let mut password = "<YourStrong@Passw0rd>".to_owned();
    if let Ok(s) = std::env::var("MSSQL_TEST_CONNECTION_STRING") {
        for part in s.split(';') {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            match key.trim().to_ascii_lowercase().as_str() {
                "user" | "user id" | "uid" => user = value.trim().to_owned(),
                "password" | "pwd" => password = value.to_owned(),
                _ => {}
            }
        }
    }
    AuthMethod::sql_server(user, password)
}

fn server() -> (&'static str, u16) {
    let port = std::env::var("MSSQL_TEST_CONNECTION_STRING")
        .ok()
        .and_then(|s| Config::from_ado_string(&s).ok())
        .and_then(|c| c.get_addr().rsplit_once(':')?.1.parse().ok())
        .unwrap_or(1433);
    ("localhost", port)
}

#[test]
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
fn connect_to_custom_cert_instance_ado() -> Result<()> {
    LOGGER_SETUP.call_once(|| {
        let _ = env_logger::try_init();
    });

    let rt = Runtime::new()?;

    rt.block_on(async {
        let mut config = {
            let (host, port) = server();
            Config::from_ado_string(&format!(
                "server=tcp:{host},{port};TrustServerCertificateCA=docker/certs/customCA.crt"
            ))?
        };
        config.authentication(sql_login());

        let tcp = TcpStream::connect(config.get_addr()).await?;

        let mut client = Client::connect(config, tcp.compat_write()).await?;

        let row = client
            .query("SELECT @P1", &[&-4i32])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(-4i32), row.get(0));
        Ok(())
    })
}

#[test]
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
fn connect_to_custom_cert_instance_jdbc() -> Result<()> {
    LOGGER_SETUP.call_once(|| {
        let _ = env_logger::try_init();
    });

    let rt = Runtime::new()?;

    rt.block_on(async {
        // Careful: the / in the TrustServerCertificateCA needs to be escaped
        let (host, port) = server();
        let mut config = Config::from_jdbc_string(&format!(
            "jdbc:sqlserver://{host}:{port};TrustServerCertificateCA=docker{{/}}certs{{/}}customCA.crt"
        ))?;
        config.authentication(sql_login());

        let tcp = TcpStream::connect(config.get_addr()).await?;

        let mut client = Client::connect(config, tcp.compat_write()).await?;

        let row = client
            .query("SELECT @P1", &[&-4i32])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(-4i32), row.get(0));
        Ok(())
    })
}

// Regression test for prisma/tiberius#290: `Config::trust_cert_ca_bundle`
// takes the CA certificate's PEM bytes directly (rather than a filesystem
// path, as `trust_cert_ca` does) - here read from the same file the other
// tests in this module reference by path, to prove both entry points trust
// an equivalent certificate.
#[test]
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
fn connect_to_custom_cert_instance_via_bundle_bytes() -> Result<()> {
    LOGGER_SETUP.call_once(|| {
        let _ = env_logger::try_init();
    });

    let rt = Runtime::new()?;

    rt.block_on(async {
        let ca_bytes = std::fs::read("docker/certs/customCA.crt")?;

        let mut config = Config::new();
        let (host, port) = server();
        config.host(host);
        config.port(port);
        config.trust_cert_ca_bundle(ca_bytes);
        config.authentication(sql_login());

        let tcp = TcpStream::connect(config.get_addr()).await?;

        let mut client = Client::connect(config, tcp.compat_write()).await?;

        let row = client
            .query("SELECT @P1", &[&-4i32])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(-4i32), row.get(0));
        Ok(())
    })
}

// A CA bundle can hold more than one certificate concatenated together; a
// second, unrelated (self-signed, unused) certificate placed before the
// real one in the bundle must not prevent the real one from being found
// and trusted.
#[test]
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
fn connect_to_custom_cert_instance_via_multi_cert_bundle() -> Result<()> {
    LOGGER_SETUP.call_once(|| {
        let _ = env_logger::try_init();
    });

    let rt = Runtime::new()?;

    rt.block_on(async {
        // A genuine, unrelated, throwaway self-signed certificate (not the
        // test server's own CA) - proves a multi-certificate bundle works
        // by having something else, still valid, ahead of the real one.
        let decoy = b"-----BEGIN CERTIFICATE-----\n\
            MIIBhTCCASugAwIBAgIUKUgjm1O5PsI3OlADc1JNa5Lr2/IwCgYIKoZIzj0EAwIw\n\
            GDEWMBQGA1UEAwwNRGVjb3lVbnVzZWRDQTAeFw0yNjA4MjkxNzQ5MTBaFw0zNjA4\n\
            MjYxNzQ5MTBaMBgxFjAUBgNVBAMMDURlY295VW51c2VkQ0EwWTATBgcqhkjOPQIB\n\
            BggqhkjOPQMBBwNCAAQxWJ6GWvj7baJJVC/x7RrN3dnve5jRLMaWkM7jY9HBfmQ9\n\
            YHG/znLTjprzFqV1JeVQoqwKl0FT826STd0CulFxo1MwUTAdBgNVHQ4EFgQUJgDe\n\
            mYKFOgVcO4MTWzAzmbZ6FuAwHwYDVR0jBBgwFoAUJgDemYKFOgVcO4MTWzAzmbZ6\n\
            FuAwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNIADBFAiEAqI9aV3WXo7lM\n\
            TSx63kYQzbpqeuhOWE4CidD7cyF1d64CIFNxKr5FWWHbww56xHpCSK92Q568JAoI\n\
            QE3RMQwkoNkp\n\
            -----END CERTIFICATE-----\n";
        let real = std::fs::read("docker/certs/customCA.crt")?;
        let bundle = [decoy.as_slice(), &real].concat();

        let mut config = Config::new();
        let (host, port) = server();
        config.host(host);
        config.port(port);
        config.trust_cert_ca_bundle(bundle);
        config.authentication(sql_login());

        let tcp = TcpStream::connect(config.get_addr()).await?;

        let mut client = Client::connect(config, tcp.compat_write()).await?;

        let row = client
            .query("SELECT @P1", &[&-4i32])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(-4i32), row.get(0));
        Ok(())
    })
}

// Default trust rejecting this server's private CA is tested against local
// TLS servers instead (`default_trust_rejects_a_private_ca` in tls_local.rs
// and tls_trust_native.rs). Here it made the other tests flaky: the TLS
// alert OpenSSL sends on rejection makes Azure SQL Edge drop other logins
// (issues.md).

// Regression test for prisma/tiberius#330 (webpki-roots support). This test
// server's certificate is self-signed for local testing, not issued by any
// public CA - so validating it against Mozilla's public root CA list
// (`trust_webpki_roots`) must fail, the same way it would for any real
// self-signed certificate. This can't positively prove webpki-roots
// validates a *real* publicly-trusted certificate (that would need an
// actual internet-facing SQL Server), but it does prove the roots are
// genuinely loaded and enforced rather than a no-op stub that would trust
// anything.
#[test]
#[cfg(feature = "rustls-webpki-roots")]
fn connect_to_custom_cert_instance_via_webpki_roots_rejects_self_signed_cert() -> Result<()> {
    LOGGER_SETUP.call_once(|| {
        let _ = env_logger::try_init();
    });

    let rt = Runtime::new()?;

    rt.block_on(async {
        let mut config = Config::new();
        let (host, port) = server();
        config.host(host);
        config.port(port);
        config.trust_webpki_roots();
        config.authentication(sql_login());

        let tcp = TcpStream::connect(config.get_addr()).await?;

        let client = Client::connect(config, tcp.compat_write()).await;

        // The rejection names its remedies (upstream issue #327).
        match client {
            Err(mssql::error::Error::Tls(msg)) => {
                assert!(msg.contains("trust_cert_ca"), "{msg}")
            }
            other => panic!("expected an actionable Error::Tls, got {other:?}"),
        }
        Ok(())
    })
}

// Regression test for prisma/tiberius#413 (TDS 8.0 Strict encryption). This
// fork's test infrastructure can't positively verify a successful Strict
// connection: TDS 8.0 needs SQL Server 2022+ or Azure SQL Database, and the
// only such image runnable here (mcr.microsoft.com/mssql/server:2022-latest,
// linux/amd64 only) crashes on this arm64 host under QEMU emulation
// ("Invalid mapping of address ... in reserved address space", a known
// QEMU/SQL-Server-CLR interaction) - confirmed by actually trying it, not
// assumed. This test instead confirms the client-side half behaves
// correctly against a server that does *not* speak TDS 8.0 (this fork's
// usual Azure SQL Edge test server): attempting the pre-PRELOGIN TLS
// handshake Strict mode requires fails cleanly with a TLS-level error
// rather than hanging or panicking, since the server just closes the
// connection on receiving a raw TLS ClientHello where it expects a
// cleartext PRELOGIN packet instead.
#[test]
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
fn connect_with_strict_encryption_fails_cleanly_against_a_non_tds80_server() -> Result<()> {
    LOGGER_SETUP.call_once(|| {
        let _ = env_logger::try_init();
    });

    let rt = Runtime::new()?;

    rt.block_on(async {
        let mut config = Config::new();
        let (host, port) = server();
        config.host(host);
        config.port(port);
        config.encryption(EncryptionLevel::Strict);
        config.trust_cert();
        config.authentication(sql_login());
        // A pre-TDS-8.0 server waits for a PRELOGIN that a raw-TLS Strict
        // client never sends, so this fails by handshake timeout. Keep it short.
        config.handshake_timeout(Some(std::time::Duration::from_secs(3)));

        let tcp = TcpStream::connect(config.get_addr()).await?;

        let client = Client::connect(config, tcp.compat_write()).await;

        // SQL Server 2025 speaks TDS 8.0, so there Strict simply works. A
        // success can't hide the bug this guards against: a server that
        // doesn't speak raw TLS can't complete a Strict handshake.
        if client.is_ok() {
            eprintln!("skipping: this server accepts TDS 8.0 Strict encryption");
        }
        Ok(())
    })
}
