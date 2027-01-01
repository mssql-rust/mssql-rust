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
async fn cp932_parameters_reject_character_substitutions() -> mssql::Result<()> {
    let (errors, accepted) = with_database("Japanese_CI_AS", async |db| {
        let mut conn = connect(Some(db), false, false).await?;
        let mut errors = Vec::new();
        for alias in ["¥", "‾", "−"] {
            errors.push(conn.execute("SELECT @P1", &[&alias]).await.err());
        }
        Ok((errors, sample(&mut conn, "日本語\\~－").await?))
    })
    .await?;
    for error in errors {
        assert!(
            matches!(error, Some(mssql::error::Error::Encoding(_))),
            "{error:?}"
        );
    }
    check_bytes(
        accepted,
        "日本語\\~－",
        b"\x93\xfa\x96\x7b\x8c\xea\\~\x81\x7c",
    );
    Ok(())
}

#[tokio::test]
async fn single_byte_parameters_match_sql_server_for_every_character() -> mssql::Result<()> {
    for collation in [
        "Thai_CI_AS",
        "Greek_CI_AS",
        "Hebrew_CI_AS",
        "Estonian_CI_AS",
    ] {
        check_code_page(collation, "n <= 255", "v", "1 = 1", 256).await?;
    }
    Ok(())
}

#[tokio::test]
async fn cp932_parameters_match_sql_server_for_every_character() -> mssql::Result<()> {
    // SQL Server converts unassigned pairs to a middle dot. Only 0x8145
    // is the actual middle dot. Some other characters have multiple byte
    // representations, so re-encode using SQL Server's preferred bytes.
    check_code_page(
        "Japanese_CI_AS",
        "n <= 128 OR n BETWEEN 160 AND 223 OR n BETWEEN 253 AND 255
           OR ((n / 256 BETWEEN 129 AND 159 OR n / 256 BETWEEN 224 AND 252)
               AND n % 256 BETWEEN 64 AND 252 AND n % 256 <> 127)",
        "CAST(u AS varchar(2))",
        "id = 0x8145 OR UNICODE(u) <> 0x30FB",
        9800,
    )
    .await
}

#[tokio::test]
async fn cp936_parameters_match_sql_server_for_every_character() -> mssql::Result<()> {
    check_code_page(
        "Chinese_PRC_CI_AS",
        "n <= 128 OR n = 255
           OR (n / 256 BETWEEN 129 AND 254 AND n % 256 BETWEEN 64 AND 254 AND n % 256 <> 127)",
        "v",
        "1 = 1",
        130 + 126 * 190,
    )
    .await
}

#[tokio::test]
async fn cp949_parameters_match_sql_server_for_every_character() -> mssql::Result<()> {
    // Unassigned pairs convert to '?'. Only 0x3f encodes that character.
    check_code_page(
        "Korean_Wansung_CI_AS",
        "n <= 128 OR n = 255 OR (n / 256 BETWEEN 129 AND 254 AND
           (n % 256 BETWEEN 65 AND 90 OR n % 256 BETWEEN 97 AND 122 OR n % 256 BETWEEN 129 AND 254))",
        "v",
        "id = 63 OR UNICODE(u) <> 63",
        17366,
    )
    .await
}

#[tokio::test]
async fn cp950_parameters_match_sql_server_for_every_character() -> mssql::Result<()> {
    // Ten byte pairs also have a second, preferred encoding in CP950.
    check_code_page(
        "Chinese_Taiwan_Stroke_CI_AS",
        "n <= 128 OR n = 255 OR (n / 256 BETWEEN 129 AND 254 AND
           (n % 256 BETWEEN 64 AND 126 OR n % 256 BETWEEN 161 AND 254))",
        "CAST(u AS varchar(2))",
        "id = 63 OR UNICODE(u) <> 63",
        19850,
    )
    .await
}

// Compare every assigned code with SQL Server's own Unicode conversion,
// then bind the entire Unicode string back as one varchar(max) parameter.
async fn check_code_page(
    collation: &str,
    candidates: &str,
    canonical: &str,
    assigned: &str,
    count: usize,
) -> mssql::Result<()> {
    let sql = format!(
        "DECLARE @cp TABLE (id int, v varchar(2));
         WITH numbers AS (
             SELECT TOP (65536) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) - 1 AS n
             FROM sys.all_objects a CROSS JOIN sys.all_objects b
         )
         INSERT @cp SELECT n, CASE WHEN n <= 255 THEN CAST(n AS varbinary(1))
                                   ELSE CAST(n AS varbinary(2)) END
         FROM numbers WHERE {candidates};
         WITH mapped AS (SELECT id, v, CAST(v AS nvarchar(2)) AS u FROM @cp)
         SELECT u, v, CAST({canonical} AS varbinary(2)) FROM mapped WHERE {assigned} ORDER BY id"
    );
    let (expected, decoded, bytes, bound, rejected) = with_database(collation, async |db| {
        let mut conn = connect(Some(db), false, false).await?;
        let rows = conn.simple_query(sql).await?.into_first_result().await?;
        let mut expected = String::new();
        let mut decoded = String::new();
        let mut bytes = Vec::new();
        for row in rows {
            expected.push_str(row.get::<&str, _>(0).unwrap());
            decoded.push_str(row.get::<&str, _>(1).unwrap());
            bytes.extend_from_slice(row.get::<&[u8], _>(2).unwrap());
        }
        let rejected = conn.execute("SELECT @P1", &[&"😀"]).await;
        let bound = sample(&mut conn, &expected).await;
        Ok((expected, decoded, bytes, bound, rejected))
    })
    .await?;
    assert_eq!(expected.chars().count(), count);
    for (i, (actual, wanted)) in decoded.chars().zip(expected.chars()).enumerate() {
        assert_eq!(actual, wanted, "{collation} character {i}");
    }
    assert_eq!(decoded.len(), expected.len());
    assert!(matches!(rejected, Err(mssql::error::Error::Encoding(_))));
    let bound = bound?;
    let actual = bound.get::<&[u8], _>(1).unwrap();
    for (i, (got, wanted)) in actual.iter().zip(&bytes).enumerate() {
        assert_eq!(got, wanted, "{collation} byte {i}");
    }
    assert_eq!(actual.len(), bytes.len());
    check_bytes(bound, &expected, &bytes);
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
        crate::skipped(format_args!("this server has no {UTF8} collation"));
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
