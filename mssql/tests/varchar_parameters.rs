//! Bound string declarations and bytes seen by sp_executesql.

use mssql::{ColumnType, Config, Query, Row};
use tokio_util::compat::TokioAsyncWriteCompatExt;
use uuid::Uuid;

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

async fn connect(database: Option<&str>, unicode: bool, utf8: bool) -> mssql::Result<Client> {
    let connection = std::env::var("MSSQL_TEST_CONNECTION_STRING")
        .unwrap_or_else(|_| crate::LOCAL_SQL_LOGIN.to_owned());
    let mut config = Config::from_ado_string(&connection)?;
    if let Some(database) = database {
        config.database(database);
    }
    config.send_string_parameters_as_unicode(unicode);
    config.utf8_support(utf8);
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    mssql::Client::connect(config, tcp.compat_write()).await
}

async fn with_database<T>(
    collation: &str,
    test: impl AsyncFnOnce(&str) -> mssql::Result<T>,
) -> mssql::Result<T> {
    let mut admin = connect(None, true, false).await?;
    let db = format!("varchar_{}", Uuid::new_v4().simple());
    admin
        .simple_query(format!("CREATE DATABASE [{db}] COLLATE {collation}"))
        .await?
        .into_results()
        .await?;
    let result = test(&db).await;
    admin
        .simple_query(format!("DROP DATABASE [{db}]"))
        .await?
        .into_results()
        .await?;
    result
}

async fn sample(conn: &mut Client, text: &str) -> mssql::Result<Row> {
    Ok(conn
        .query("SELECT @P1, CAST(@P1 AS varbinary(max))", &[&text])
        .await?
        .into_row()
        .await?
        .unwrap())
}

fn check_bytes(row: Row, text: &str, bytes: &[u8]) {
    assert_eq!(ColumnType::BigVarChar, row.columns()[0].column_type());
    assert_eq!(Some(text), row.get::<&str, _>(0));
    assert_eq!(Some(bytes), row.get::<&[u8], _>(1));
}

#[tokio::test]
async fn null_and_non_null_strings_have_the_same_sql_type() -> mssql::Result<()> {
    for (unicode, expected) in [
        (true, ColumnType::NVarchar),
        (false, ColumnType::BigVarChar),
    ] {
        // Preserve the returned VARCHAR type even on a UTF-8 default database.
        let mut conn = connect(None, unicode, true).await?;
        let mut query = Query::new("SELECT @P1, @P2, @P3");
        query.bind(None::<&str>);
        query.bind("ok");
        query.bind(42);
        let row = query.query(&mut conn).await?.into_row().await?.unwrap();
        assert_eq!(expected, row.columns()[0].column_type());
        assert_eq!(expected, row.columns()[1].column_type());
        assert_eq!(None, row.get::<&str, _>(0));
        assert_eq!(Some("ok"), row.get::<&str, _>(1));
        assert_eq!(Some(42), row.get::<i32, _>(2));
    }
    Ok(())
}

#[tokio::test]
async fn varchar_follows_login_use_and_reset() -> mssql::Result<()> {
    let (login, rejected, switched, reset) =
        with_database("Cyrillic_General_CI_AS", async |cyrillic| {
            with_database("Latin1_General_CI_AS", async |latin| {
                let mut conn = connect(Some(cyrillic), false, false).await?;
                let login = sample(&mut conn, "Я").await?;
                conn.simple_query(format!("USE [{latin}]"))
                    .await?
                    .into_results()
                    .await?;
                let rejected = conn.execute("SELECT @P1", &[&"Я"]).await;
                let switched = sample(&mut conn, "é").await?;
                conn.reset().await?;
                let reset = sample(&mut conn, "Я").await?;
                Ok((login, rejected, switched, reset))
            })
            .await
        })
        .await?;
    check_bytes(login, "Я", &[0xdf]);
    assert!(matches!(rejected, Err(mssql::error::Error::Encoding(_))));
    check_bytes(switched, "é", &[0xe9]);
    check_bytes(reset, "Я", &[0xdf]);
    Ok(())
}

#[tokio::test]
async fn varchar_in_utf8_database_with_and_without_negotiation() -> mssql::Result<()> {
    const UTF8: &str = "Latin1_General_100_CI_AS_SC_UTF8";
    let mut admin = connect(None, true, false).await?;
    if admin
        .simple_query(format!(
            "SELECT 1 FROM sys.fn_helpcollations() WHERE name = '{UTF8}'"
        ))
        .await?
        .into_row()
        .await?
        .is_none()
    {
        eprintln!("skipping: this server has no {UTF8} collation");
        return Ok(());
    }
    let text = "中文😀";
    let (converted, native) = with_database(UTF8, async |db| {
        let mut legacy = connect(Some(db), false, false).await?;
        let converted = sample(&mut legacy, "é").await?;
        let mut conn = connect(Some(db), false, true).await?;
        Ok((converted, sample(&mut conn, text).await?))
    })
    .await?;
    // Without UTF8_SUPPORT the result is converted to NVARCHAR for the
    // client, but the server-side parameter must still contain UTF-8 bytes.
    assert_eq!(ColumnType::NVarchar, converted.columns()[0].column_type());
    assert_eq!(Some("é"), converted.get::<&str, _>(0));
    assert_eq!(Some("é".as_bytes()), converted.get::<&[u8], _>(1));
    check_bytes(native, text, text.as_bytes());
    Ok(())
}
