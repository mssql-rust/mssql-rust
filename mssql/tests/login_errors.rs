use mssql::{AuthMethod, Client, Config};
use std::env;
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncWriteCompatExt;

#[tokio::test]
async fn login_errors_are_propagated_on_init() -> anyhow::Result<()> {
    // The configured server, with a password that can't be right.
    let conn_str = env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| {
        "server=tcp:localhost,1433;user=SA;password=x;TrustServerCertificate=true".to_owned()
    });
    let mut config = Config::from_ado_string(&conn_str)?;
    config.authentication(AuthMethod::sql_server("SA", "ObviouslyWrong"));
    let tcp = TcpStream::connect(config.get_addr()).await?;

    tcp.set_nodelay(true)?;

    let res = Client::connect(config, tcp.compat_write()).await;
    assert!(res.is_err());

    let err = res.unwrap_err();
    assert_eq!(Some(18456), err.code());

    Ok(())
}
