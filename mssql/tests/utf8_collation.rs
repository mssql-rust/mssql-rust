//! `*_UTF8` collations (SQL Server 2019+) store `varchar` data as UTF-8 and
//! mark it with the collation's fUTF8 bit. Ported from upstream Tiberius
//! #473 (by forzen-dev), renamed to this crate's `MSSQL_TEST_*` setup.

use mssql::{Config, IntoSql, TokenRow};
use once_cell::sync::Lazy;
use std::env;
use tokio_util::compat::TokioAsyncWriteCompatExt;

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| {
        "server=tcp:localhost,1433;user=SA;password=<YourStrong@Passw0rd>;IntegratedSecurity=true;TrustServerCertificate=true".to_owned()
    })
});

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

const UTF8_COLLATION: &str = "Latin1_General_100_CI_AS_SC_UTF8";
const SAMPLE: &str = "中文 café";

async fn connect() -> mssql::Result<Client> {
    let config = Config::from_ado_string(&CONN_STR)?;
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    mssql::Client::connect(config, tcp.compat_write()).await
}

/// A `sql_variant` holding a `varchar` in a `*_UTF8` collation carries the
/// raw UTF-8 bytes and the fUTF8 collation flag. Before the fix they were
/// decoded as Windows-1252 and came back as mojibake, with no error.
#[tokio::test]
async fn utf8_collation_sql_variant_decodes_as_utf8() -> mssql::Result<()> {
    let mut conn = connect().await?;
    // The varchar cast must carry the UTF-8 collation. A plain cast would use
    // the database's default code page and turn the Chinese characters to `?`.
    let sql = format!(
        "SELECT CAST(CAST(N'{SAMPLE}' COLLATE {UTF8_COLLATION} AS varchar(50)) AS sql_variant)"
    );
    let row = conn.simple_query(sql).await?.into_row().await?.unwrap();
    assert_eq!(Some(SAMPLE), row.try_get::<&str, _>(0)?);
    Ok(())
}

/// A value written to a `*_UTF8` `varchar` column reads back unchanged.
#[tokio::test]
async fn utf8_collation_column_round_trip() -> mssql::Result<()> {
    let mut conn = connect().await?;
    conn.simple_query(format!(
        "CREATE TABLE #u8_roundtrip (c varchar(50) COLLATE {UTF8_COLLATION} NULL)"
    ))
    .await?
    .into_results()
    .await?;
    conn.execute("INSERT INTO #u8_roundtrip (c) VALUES (@P1)", &[&SAMPLE])
        .await?;

    let row = conn
        .simple_query("SELECT c FROM #u8_roundtrip")
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(SAMPLE), row.try_get::<&str, _>(0)?);
    Ok(())
}

/// Bulk-inserting non-ASCII text into a `*_UTF8` `varchar` column stores it
/// unchanged.
#[tokio::test]
async fn utf8_collation_bulk_insert_round_trip() -> mssql::Result<()> {
    let mut conn = connect().await?;
    conn.simple_query(format!(
        "CREATE TABLE #u8_bulk (c varchar(50) COLLATE {UTF8_COLLATION} NULL)"
    ))
    .await?
    .into_results()
    .await?;

    let mut req = conn.bulk_insert("#u8_bulk").await?;
    let mut row = TokenRow::new();
    row.push(SAMPLE.into_sql());
    req.send(row).await?;
    req.finalize().await?;

    let row = conn
        .simple_query("SELECT c, CAST(c AS varbinary(50)) FROM #u8_bulk")
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(SAMPLE), row.try_get::<&str, _>(0)?);
    // The stored bytes are UTF-8, not a code-page approximation.
    assert_eq!(Some(SAMPLE.as_bytes()), row.try_get::<&[u8], _>(1)?);
    Ok(())
}
