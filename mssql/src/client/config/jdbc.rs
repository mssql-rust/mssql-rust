use super::{ConfigString, ServerDefinition};
use crate::error::Error;
use connection_string::JdbcString;
use std::str::FromStr;

pub(crate) struct JdbcConfig {
    config: JdbcString,
}

impl FromStr for JdbcConfig {
    type Err = Error;

    fn from_str(s: &str) -> crate::Result<Self> {
        let config: JdbcString = s.parse()?;

        // The properties arrive unordered, so two spellings of one setting
        // have no last one to prefer.
        for group in super::KEYWORD_GROUPS.iter().chain(SERVER_PROPERTIES) {
            let mut values = group
                .iter()
                .filter_map(|name| config.properties().get(*name));
            if let Some(value) = values.next() {
                if values.any(|other| other != value) {
                    return Err(Error::Conversion(
                        format!(
                            "Connection string: conflicting values for synonyms of `{}`",
                            group.first().copied().unwrap_or_default()
                        )
                        .into(),
                    ));
                }
            }
        }

        Ok(Self { config })
    }
}

/// The properties that name the server, as an alternative to the URL's own
/// `host\instance:port`.
const SERVER_NAME: &[&str] = &["servername", "server"];
const PORT_NUMBER: &[&str] = &["portnumber", "port"];
const INSTANCE_NAME: &[&str] = &["instancename"];
const SERVER_PROPERTIES: &[&[&str]] = &[SERVER_NAME, PORT_NUMBER, INSTANCE_NAME];

impl JdbcConfig {
    /// How many properties have no effect. A count, not the names, as for ADO.
    pub(crate) fn ignored_keywords(&self) -> usize {
        self.dict()
            .keys()
            .filter(|key| {
                !super::KEYWORD_GROUPS
                    .iter()
                    .chain(SERVER_PROPERTIES)
                    .any(|group| group.contains(&key.as_str()))
            })
            .count()
    }
}

/// The one value two places give for a part of the server's address. They
/// may repeat each other, but choosing between different ones would be a guess.
fn agreed(what: &str, a: Option<String>, b: Option<String>) -> crate::Result<Option<String>> {
    match (a, b) {
        (Some(a), Some(b)) if !a.eq_ignore_ascii_case(&b) => Err(Error::Conversion(
            format!("Connection string: conflicting values for the server's {what}").into(),
        )),
        (a, b) => Ok(a.or(b)),
    }
}

impl ConfigString for JdbcConfig {
    fn dict(&self) -> &std::collections::HashMap<String, String> {
        self.config.properties()
    }

    fn server(&self) -> crate::Result<ServerDefinition> {
        let property = self.keyword(SERVER_NAME);
        let (named_host, named_instance) = match property.map(|name| name.split_once('\\')) {
            Some(Some((host, instance))) => (Some(host.to_owned()), Some(instance.to_owned())),
            _ => (property.cloned(), None),
        };

        let host = agreed(
            "name",
            self.config.server_name().map(str::to_owned),
            named_host,
        )?;
        let instance = agreed(
            "instance",
            self.config.instance_name().map(str::to_owned),
            named_instance,
        )?;
        let instance = agreed("instance", instance, self.keyword(INSTANCE_NAME).cloned())?;

        let named_port = self
            .keyword(PORT_NUMBER)
            .map(|port| {
                port.parse::<std::num::NonZeroU16>().map_err(|_| {
                    Error::Conversion(
                        "Connection string: `portNumber` must be a number in 1..=65535".into(),
                    )
                })
            })
            .transpose()?
            .map(std::num::NonZeroU16::get);
        let port = agreed(
            "port",
            self.config.port().map(|port| port.to_string()),
            named_port.map(|port| port.to_string()),
        )?
        .and_then(|_| self.config.port().or(named_port));

        Ok(ServerDefinition {
            host,
            port,
            instance,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::AuthMethod;

    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    use crate::EncryptionLevel;

    #[test]
    fn server_parsing_no_browser() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200";
        let jdbc: JdbcConfig = test_str.parse()?;
        let server = jdbc.server()?;

        assert_eq!(Some("my-server.com".to_string()), server.host);
        assert_eq!(Some(4200), server.port);
        assert_eq!(None, server.instance);

        Ok(())
    }

    #[test]
    fn server_parsing_no_jdbc_no_browser() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200";
        let jdbc: JdbcConfig = test_str.parse()?;
        let server = jdbc.server()?;

        assert_eq!(Some("my-server.com".to_string()), server.host);
        assert_eq!(Some(4200), server.port);
        assert_eq!(None, server.instance);

        Ok(())
    }

    #[test]
    fn server_parsing_with_browser() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com\\TIBERIUS";
        let jdbc: JdbcConfig = test_str.parse()?;
        let server = jdbc.server()?;

        assert_eq!(Some("my-server.com".to_string()), server.host);
        assert_eq!(None, server.port);
        assert_eq!(Some("TIBERIUS".to_string()), server.instance);

        Ok(())
    }

    #[test]
    fn server_parsing_with_browser_and_port() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com\\TIBERIUS:666";
        let jdbc: JdbcConfig = test_str.parse()?;
        let server = jdbc.server()?;

        assert_eq!(Some("my-server.com".to_string()), server.host);
        assert_eq!(Some(666), server.port);
        assert_eq!(Some("TIBERIUS".to_string()), server.instance);

        Ok(())
    }

    #[test]
    fn unknown_properties_are_counted() -> crate::Result<()> {
        let jdbc: JdbcConfig =
            "jdbc:sqlserver://db;loginTimeout=5;packetSize=8000;database=x;serverName=db"
                .parse()?;
        assert_eq!(jdbc.ignored_keywords(), 2);
        Ok(())
    }

    #[test]
    fn database_parsing() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://myserver.com:4200;database=Foo";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("Foo".to_string()), jdbc.database());

        let test_str = "jdbc:sqlserver://myserver.com:4200;databaseName=Foo";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("Foo".to_string()), jdbc.database());

        let test_str = "jdbc:sqlserver://myserver.com:4200;Initial Catalog=Foo";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("Foo".to_string()), jdbc.database());

        Ok(())
    }

    #[test]
    fn trust_cert_parsing_true() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;TrustServerCertificate=true;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert!(jdbc.trust_cert()?);

        Ok(())
    }

    #[test]
    fn trust_cert_parsing_false() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;TrustServerCertificate=false;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert!(!jdbc.trust_cert()?);

        Ok(())
    }

    #[test]
    fn trust_cert_parsing_yes() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;TrustServerCertificate=yes;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert!(jdbc.trust_cert()?);

        Ok(())
    }

    #[test]
    fn trust_cert_parsing_no() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;TrustServerCertificate=no;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert!(!jdbc.trust_cert()?);

        Ok(())
    }

    #[test]
    fn trust_cert_parsing_missing() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert!(!jdbc.trust_cert()?);

        Ok(())
    }

    #[test]
    fn trust_cert_parsing_faulty() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;TrustServerCertificate=musti;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert!(jdbc.trust_cert().is_err());

        Ok(())
    }

    #[test]
    fn trust_cert_ca_parsing_ok() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;TrustServerCertificateCA=someca.crt;";
        let ado: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("someca.crt".to_string()), ado.trust_cert_ca());

        Ok(())
    }

    #[test]
    fn parsing_sql_server_authentication() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;User ID=Musti;pwd=Naukio;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(
            AuthMethod::sql_server("Musti", "Naukio"),
            jdbc.authentication()?
        );

        Ok(())
    }

    #[test]
    #[cfg(all(windows, feature = "winauth"))]
    fn parsing_sspi_authentication() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;IntegratedSecurity=SSPI;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(AuthMethod::Integrated, jdbc.authentication()?);

        Ok(())
    }

    #[test]
    #[cfg(all(feature = "integrated-auth-gssapi", unix))]
    fn parsing_sspi_authentication() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;IntegratedSecurity=true;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(AuthMethod::Integrated, jdbc.authentication()?);

        Ok(())
    }

    #[test]
    #[cfg(all(windows, feature = "winauth"))]
    fn parsing_windows_authentication() -> crate::Result<()> {
        let test_str =
            "jdbc:sqlserver://my-server.com:4200;uid=Musti;pwd=Naukio;IntegratedSecurity=SSPI;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(
            AuthMethod::windows("Musti", "Naukio"),
            jdbc.authentication()?
        );

        Ok(())
    }

    #[test]
    fn parsing_database() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;database=Cats;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("Cats".to_string()), jdbc.database());

        Ok(())
    }

    #[test]
    fn parsing_login_credentials_escaping() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;User ID=musti;Password={abc;}}45}";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(
            AuthMethod::sql_server("musti", "abc;}45}"),
            jdbc.authentication()?
        );

        Ok(())
    }

    // Investigating #333, JDBC-string half (see the ADO.NET-string tests of
    // the same name for the full context): confirms this crate's JDBC
    // connection-string parsing doesn't mangle a `$`/`%`-containing
    // password either, brace-quoted or not.
    #[test]
    fn parsing_password_with_dollar_sign_unquoted() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;User ID=musti;Password=Password$1337";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(
            AuthMethod::sql_server("musti", "Password$1337"),
            jdbc.authentication()?
        );

        Ok(())
    }

    #[test]
    fn parsing_password_with_dollar_sign_braced() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;User ID=musti;Password={Password$1337}";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(
            AuthMethod::sql_server("musti", "Password$1337"),
            jdbc.authentication()?
        );

        Ok(())
    }

    #[test]
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    fn encryption_parsing_on() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;encrypt=true;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(EncryptionLevel::Required, jdbc.encrypt()?);

        Ok(())
    }

    #[test]
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    fn encryption_parsing_off() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;encrypt=false;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(EncryptionLevel::Off, jdbc.encrypt()?);

        Ok(())
    }

    #[test]
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    fn encryption_parsing_plaintext() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;encrypt=DANGER_PLAINTEXT;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(EncryptionLevel::NotSupported, jdbc.encrypt()?);

        Ok(())
    }

    #[test]
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    fn encryption_parsing_missing() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(EncryptionLevel::Required, jdbc.encrypt()?);

        Ok(())
    }

    #[test]
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    fn encryption_parsing_strict() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;encrypt=strict";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(EncryptionLevel::Strict, jdbc.encrypt()?);

        Ok(())
    }

    #[test]
    fn host_name_in_certificate_parsing() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;HostNameInCertificate=foo.example.com";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(
            Some("foo.example.com".to_string()),
            jdbc.host_name_in_certificate()
        );

        Ok(())
    }

    #[test]
    fn client_name_parsing_from_workstation_id() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;workstationid=meow";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("meow".to_string()), jdbc.client_name());

        Ok(())
    }

    #[test]
    fn application_name_parsing() -> crate::Result<()> {
        let test_str = "jdbc:sqlserver://my-server.com:4200;Application Name=meow";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("meow".into()), jdbc.application_name());

        let test_str = "jdbc:sqlserver://my-server.com:4200;ApplicationName=meow";
        let jdbc: JdbcConfig = test_str.parse()?;

        assert_eq!(Some("meow".into()), jdbc.application_name());

        Ok(())
    }

    // No-TLS build: an explicit encryption request must error rather than
    // silently downgrade to plaintext (upstream Tiberius #305; tests ported
    // from tiberius-rs/tiberius bd3251a). Opting out and an omitted keyword
    // stay `NotSupported`.
    #[cfg(not(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )))]
    mod no_tls_encrypt {
        use super::*;

        fn parse(s: &str) -> JdbcConfig {
            format!("jdbc:sqlserver://localhost;{s}").parse().unwrap()
        }

        #[test]
        fn encrypt_on_errors_without_tls_backend() {
            for v in ["true", "yes", "strict", "Strict"] {
                let err = parse(&format!("encrypt={v}")).encrypt().unwrap_err();
                assert!(matches!(err, crate::Error::Tls(_)), "{v}: {err:?}");
                assert!(err.to_string().contains("without a TLS backend"));
            }
        }

        #[test]
        fn encrypt_unknown_token_still_errors() {
            assert!(parse("encrypt=mandatory").encrypt().is_err());
        }

        #[test]
        fn encrypt_off_plaintext_or_missing_ok_without_tls_backend() {
            for s in [
                "encrypt=false",
                "encrypt=no",
                "encrypt=DANGER_PLAINTEXT",
                "applicationname=x",
            ] {
                assert_eq!(
                    crate::EncryptionLevel::NotSupported,
                    parse(s).encrypt().unwrap(),
                    "{s}"
                );
            }
        }
    }
}
