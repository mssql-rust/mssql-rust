//! Windows authentication through SSPI `Negotiate` (upstream Tiberius #465)
//! with a named account, `AuthMethod::windows`. Windows only.
//!
//! Opt-in: set MSSQL_TEST_WINDOWS_USER (`DOMAIN\user` or `COMPUTER\user`)
//! and MSSQL_TEST_WINDOWS_PASSWORD to an account with a SQL Server login;
//! otherwise the tests do nothing. CI's Windows job creates a local account
//! for them. The server is MSSQL_TEST_CONNECTION_STRING's.
#![cfg(all(windows, feature = "winauth"))]

use mssql::{AuthMethod, Config};
use std::env;
use tokio_util::compat::TokioAsyncWriteCompatExt;

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

fn account() -> Option<(String, String)> {
    let user = env::var("MSSQL_TEST_WINDOWS_USER").ok()?;
    let password = env::var("MSSQL_TEST_WINDOWS_PASSWORD").ok()?;
    Some((user, password))
}

async fn connect_as(user: &str, password: &str) -> mssql::Result<Client> {
    let conn_str = env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| {
        "server=tcp:127.0.0.1,1433;IntegratedSecurity=true;TrustServerCertificate=true".into()
    });
    let mut config = Config::from_ado_string(&conn_str)?;
    config.authentication(AuthMethod::windows(user, password));
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    mssql::Client::connect(config, tcp.compat_write()).await
}

#[tokio::test]
async fn a_named_account_logs_in() -> mssql::Result<()> {
    let Some((user, password)) = account() else {
        eprintln!("skipping: MSSQL_TEST_WINDOWS_USER/PASSWORD are not set");
        return Ok(());
    };
    let mut conn = connect_as(&user, &password).await?;
    let row = conn
        .simple_query(
            // CONNECTIONPROPERTY needs no permission; sys.dm_exec_connections
            // needs VIEW SERVER STATE, which a plain login doesn't have.
            "SELECT SYSTEM_USER, CAST(CONNECTIONPROPERTY('auth_scheme') AS nvarchar(40))",
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(
        row.get::<&str, _>(0).map(str::to_ascii_lowercase),
        Some(user.to_ascii_lowercase())
    );
    let scheme = row.get::<&str, _>(1).unwrap_or_default();
    assert!(matches!(scheme, "NTLM" | "KERBEROS"), "{scheme}");
    Ok(())
}

#[tokio::test]
async fn a_wrong_password_is_a_login_failure() -> mssql::Result<()> {
    let Some((user, _)) = account() else {
        eprintln!("skipping: MSSQL_TEST_WINDOWS_USER/PASSWORD are not set");
        return Ok(());
    };
    let Err(err) = connect_as(&user, "certainly-not-the-password").await else {
        panic!("a wrong password logged in");
    };
    // 18456 is "Login failed for user". Over NTLM, a local account's failed
    // logon comes back as 18452 ("untrusted domain") instead: the server
    // can't tell a bad password from an account it can't verify.
    assert!(
        matches!(&err, mssql::error::Error::Server(e) if matches!(e.code(), 18452 | 18456)),
        "{err:?}"
    );
    Ok(())
}
