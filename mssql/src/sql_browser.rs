#[cfg(feature = "sql-browser-tokio")]
mod tokio;

#[cfg(feature = "sql-browser-smol")]
mod smol;

use crate::client::Config;
use async_trait::async_trait;

/// An extension trait to a `TcpStream` to find a port and connecting to a
/// named database instance.
///
/// Only needed on Windows platforms, where the server port is not known and the
/// address is in the form of `hostname\\INSTANCE`.
#[async_trait]
pub trait SqlBrowser {
    /// If the given builder defines a named instance, finds the correct port
    /// and returns a `TcpStream` to be used in the [`Client`](crate::Client).
    /// If instance name is not defined, connects directly to the given host
    /// and port.
    async fn connect_named(builder: &Config) -> crate::Result<Self>
    where
        Self: Sized + Send + Sync;
}

/// SQL Browser did not answer: it timed out, or nothing listens on its port.
#[cfg(any(feature = "sql-browser-tokio", feature = "sql-browser-smol"))]
fn no_answer(instance_name: &str, port: u16) -> crate::Error {
    crate::Error::Conversion(
        format!(
            "SQL browser timeout during resolving instance {instance_name}. Please check if \
             browser is running in port {port} and does the instance exist."
        )
        .into(),
    )
}

/// The errors that mean nothing is listening. A connected UDP socket reports
/// them on Unix as refused and on Windows as reset.
#[cfg(any(feature = "sql-browser-tokio", feature = "sql-browser-smol"))]
fn is_unreachable(kind: std::io::ErrorKind) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, ConnectionReset, TimedOut};
    matches!(kind, ConnectionRefused | ConnectionReset | TimedOut)
}

#[cfg(any(feature = "sql-browser-tokio", feature = "sql-browser-smol"))]
#[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
fn get_port_from_sql_browser_reply(
    mut buf: Vec<u8>,
    len: usize,
    instance_name: &str,
) -> crate::Result<u16> {
    const DELIMITER: &[u8] = b"tcp;";

    buf.truncate(len);

    let err = || {
        crate::Error::Conversion(
            format!("Could not resolve SQL browser instance {}", instance_name).into(),
        )
    };

    // The SSRP reply is [SVR_RESP(1)][RESP_SIZE(2, LE)][data...], so the data
    // starts at offset 3. SSRP is unauthenticated UDP, so a spoofed or
    // truncated datagram is attacker-controlled: `&buf[3..len]` would panic on
    // a 1- or 2-byte reply (ported from upstream Tiberius 3e6afc3).
    if len < 3 {
        return Err(err());
    }

    let rsp = &buf[3..len];

    // The reply must be about the instance that was asked for. Instance names
    // are not case-sensitive.
    let mut fields = rsp.split(|byte| *byte == b';');
    let named = fields.any(|field| field == b"InstanceName")
        && fields
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case(instance_name.as_bytes()));
    if !named {
        return Err(err());
    }

    let port: u16 = rsp
        .windows(DELIMITER.len())
        .rev()
        .position(|window| window == DELIMITER)
        .and_then(|pos| rsp[(rsp.len() - pos)..].split(|item| *item == b';').next())
        .and_then(|val| std::str::from_utf8(val).ok())
        .and_then(|val| val.parse().ok())
        .ok_or_else(err)?;

    Ok(port)
}

// Tests ported from upstream Tiberius (tiberius-rs/tiberius fafa78a).

#[cfg(all(test, any(feature = "sql-browser-tokio", feature = "sql-browser-smol")))]
mod tests {
    use super::*;

    // A truncated SSRP UDP reply (shorter than the 3-byte header) is fully
    // attacker-controlled and must be rejected with a conversion error rather
    // than panicking on the `&buf[3..len]` slice.
    #[test]
    fn truncated_reply_is_rejected_without_panic() {
        for reply in [vec![], vec![0x05u8], vec![0x05u8, 0x10]] {
            let len = reply.len();
            let err = get_port_from_sql_browser_reply(reply, len, "MSSQLSERVER")
                .expect_err("a sub-3-byte reply must error, not panic");
            assert!(
                matches!(err, crate::Error::Conversion(_)),
                "expected a conversion error, got {err:?}"
            );
        }
    }

    // A well-formed reply advertising `tcp;1433` resolves to that port.
    #[test]
    fn well_formed_reply_resolves_port() {
        let mut buf = vec![0x05, 0x00, 0x00]; // SVR_RESP + RESP_SIZE header
        buf.extend_from_slice(b"ServerName;HOST;InstanceName;MSSQLSERVER;tcp;1433;");
        let len = buf.len();

        let port = get_port_from_sql_browser_reply(buf, len, "MSSQLSERVER").unwrap();
        assert_eq!(port, 1433);
    }
}

#[cfg(all(test, any(feature = "sql-browser-tokio", feature = "sql-browser-smol")))]
mod discovery_tests {
    use super::SqlBrowser;
    use crate::Config;
    use std::net::{TcpListener, UdpSocket};
    use std::thread;

    fn reply(instance: &str, port: u16) -> Vec<u8> {
        let data = format!("ServerName;H;InstanceName;{instance};IsClustered;No;tcp;{port};;");
        let mut reply = vec![0x05];
        reply.extend_from_slice(&(data.len() as u16).to_le_bytes());
        reply.extend_from_slice(data.as_bytes());
        reply
    }

    /// Answers one request with `answer`, after first sending `decoy` from a
    /// socket that was never asked.
    fn fake_browser(decoy: Option<Vec<u8>>, answer: Vec<u8>) -> u16 {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        thread::spawn(move || {
            let mut request = [0; 64];
            let (_, client) = socket.recv_from(&mut request).unwrap();
            if let Some(decoy) = decoy {
                let other = UdpSocket::bind("127.0.0.1:0").unwrap();
                other.send_to(&decoy, client).unwrap();
                thread::sleep(std::time::Duration::from_millis(50));
            }
            socket.send_to(&answer, client).unwrap();
        });
        port
    }

    fn config(browser_port: u16) -> Config {
        let mut config = Config::new();
        config.host("127.0.0.1");
        config.port(browser_port);
        config.instance_name("SALES");
        config
    }

    fn listener() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    async fn check<F, Fut>(connect: F)
    where
        F: Fn(Config) -> Fut,
        Fut: std::future::Future<Output = (crate::Result<u16>, Config)>,
    {
        let (_server, tcp) = listener();

        // The default SPN names the port that discovery found, not Browser's.
        let (peer, config_after) = connect(config(fake_browser(None, reply("sales", tcp)))).await;
        assert_eq!(peer.unwrap(), tcp);
        assert_eq!(config_after.spn(), format!("MSSQLSvc/127.0.0.1:{tcp}"));

        // A reply from a socket that was not asked is ignored.
        let (_decoy_server, decoy) = listener();
        let browser = fake_browser(Some(reply("SALES", decoy)), reply("SALES", tcp));
        let (peer, _) = connect(config(browser)).await;
        assert_eq!(peer.unwrap(), tcp);

        // With no Browser listening, the error still says what was asked for.
        let unused = UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (peer, _) = connect(config(unused)).await;
        assert!(matches!(peer, Err(crate::Error::Conversion(_))), "{peer:?}");

        // A reply about another instance is rejected.
        let (peer, _) = connect(config(fake_browser(None, reply("OTHER", tcp)))).await;
        assert!(matches!(peer, Err(crate::Error::Conversion(_))), "{peer:?}");
    }

    #[cfg(feature = "sql-browser-tokio")]
    #[tokio::test]
    async fn tokio_discovery() {
        check(|config| async move {
            let peer = tokio::net::TcpStream::connect_named(&config)
                .await
                .map(|stream| stream.peer_addr().unwrap().port());
            (peer, config)
        })
        .await;
    }

    #[cfg(feature = "sql-browser-smol")]
    #[tokio::test]
    async fn smol_discovery() {
        check(|config| async move {
            let peer = async_net::TcpStream::connect_named(&config)
                .await
                .map(|stream| stream.peer_addr().unwrap().port());
            (peer, config)
        })
        .await;
    }
}
