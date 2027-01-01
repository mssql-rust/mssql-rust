//! `*_UTF8` collations (SQL Server 2019+) store `varchar` data as UTF-8 and
//! mark it with the collation's fUTF8 bit. Ported from upstream Tiberius
//! #473 (by forzen-dev), renamed to this crate's `MSSQL_TEST_*` setup.

use futures_util::TryStreamExt;
use mssql::{ColumnType, Config, IntoSql, QueryItem, TokenRow};
use once_cell::sync::Lazy;
use std::env;
use tokio_util::compat::TokioAsyncWriteCompatExt;

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| crate::LOCAL_SQL_LOGIN.to_owned())
});

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

const UTF8_COLLATION: &str = "Latin1_General_100_CI_AS_SC_UTF8";
const SAMPLE: &str = "中文 café";

async fn connect() -> mssql::Result<Option<Client>> {
    connect_with_utf8_support(false).await
}

/// `None`, after saying so, on a server without `*_UTF8` collations
/// (SQL Server 2017 and earlier), so the rest of the CI matrix stays green.
async fn connect_with_utf8_support(enabled: bool) -> mssql::Result<Option<Client>> {
    let mut config = Config::from_ado_string(&CONN_STR)?;
    config.utf8_support(enabled);
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    let mut conn = mssql::Client::connect(config, tcp.compat_write()).await?;
    let found = conn
        .simple_query(format!(
            "SELECT COUNT(*) FROM sys.fn_helpcollations() WHERE name = '{UTF8_COLLATION}'"
        ))
        .await?
        .into_row()
        .await?
        .and_then(|row| row.get::<i32, _>(0));
    if found == Some(0) {
        crate::skipped(format_args!(
            "this server has no {UTF8_COLLATION} collation"
        ));
        return Ok(None);
    }
    Ok(Some(conn))
}

/// A `sql_variant` holding a `varchar` in a `*_UTF8` collation carries the
/// raw UTF-8 bytes and the fUTF8 collation flag. Before the fix they were
/// decoded as Windows-1252 and came back as mojibake, with no error.
#[tokio::test]
async fn utf8_collation_sql_variant_decodes_as_utf8() -> mssql::Result<()> {
    let Some(mut conn) = connect().await? else {
        return Ok(());
    };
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
    let Some(mut conn) = connect().await? else {
        return Ok(());
    };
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
    let Some(mut conn) = connect().await? else {
        return Ok(());
    };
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

/// Upstream Tiberius #475. Without UTF8_SUPPORT the server converts a
/// `*_UTF8` `varchar` column to `nvarchar`; with it, the column arrives as
/// `varchar` holding UTF-8. Either way the value, and a bulk-inserted value,
/// read back unchanged.
#[tokio::test]
async fn utf8_support_changes_only_the_column_type() -> mssql::Result<()> {
    for (enabled, expected) in [
        (false, ColumnType::NVarchar),
        (true, ColumnType::BigVarChar),
    ] {
        let Some(mut conn) = connect_with_utf8_support(enabled).await? else {
            return Ok(());
        };
        conn.simple_query(format!(
            "CREATE TABLE #u8_support (c varchar(50) COLLATE {UTF8_COLLATION} NULL)"
        ))
        .await?
        .into_results()
        .await?;
        conn.execute("INSERT INTO #u8_support (c) VALUES (@P1)", &[&SAMPLE])
            .await?;

        let mut req = conn.bulk_insert("#u8_support").await?;
        let mut row = TokenRow::new();
        row.push(SAMPLE.into_sql());
        req.send(row).await?;
        req.finalize().await?;

        let mut stream = conn
            .simple_query("SELECT c, CAST(c AS varbinary(50)) FROM #u8_support")
            .await?;
        let mut rows = Vec::new();
        while let Some(item) = stream.try_next().await? {
            match item {
                QueryItem::Metadata(meta) => {
                    assert_eq!(
                        meta.columns()[0].column_type(),
                        expected,
                        "utf8_support={enabled}"
                    );
                }
                QueryItem::Row(row) => rows.push(row),
                other => panic!("unexpected item: {other:?}"),
            }
        }
        assert_eq!(rows.len(), 2, "utf8_support={enabled}");
        for row in rows {
            assert_eq!(
                Some(SAMPLE),
                row.try_get::<&str, _>(0)?,
                "utf8_support={enabled}"
            );
            assert_eq!(
                Some(SAMPLE.as_bytes()),
                row.try_get::<&[u8], _>(1)?,
                "stored as UTF-8"
            );
        }
    }
    Ok(())
}

// Without UTF8_SUPPORT both char and varchar look like nvarchar, and
// above 4000 bytes they look unbounded. Genuine Unicode and MAX columns
// sharing the collation must still accept their own full-width values.
#[tokio::test]
async fn utf8_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    for enabled in [true, false] {
        for ty in ["varchar(4)", "char(4)", "varchar(4001)"] {
            let Some(mut conn) = connect_with_utf8_support(enabled).await? else {
                return Ok(());
            };
            let columns = format!(
                "(a {ty} COLLATE {UTF8_COLLATION} NULL, b {ty} COLLATE {UTF8_COLLATION} NOT NULL, \
                 c nvarchar(4) COLLATE {UTF8_COLLATION}, d varchar(max) COLLATE {UTF8_COLLATION})"
            );
            let prefix = if ty == "varchar(4001)" {
                "a".repeat(3997)
            } else {
                String::new()
            };
            let large = "😀".repeat(2001);
            let row = |a: &str, b: &str| {
                let mut row = TokenRow::new();
                row.push(format!("{prefix}{a}").into_sql());
                row.push(format!("{prefix}{b}").into_sql());
                row.push("😀😀".into_sql());
                row.push(large.clone().into_sql());
                row
            };
            let expected = [
                format!("{prefix}😀"),
                format!("{prefix}中x"),
                "😀😀".to_owned(),
                large.clone(),
            ];
            for rows in super::bulk_conversion::bulk_and_tvp(
                &mut conn,
                &columns,
                "b",
                vec![row("😀", "中x")],
                vec![row("😀x", "中x"), row("😀", "中é")],
            )
            .await?
            {
                assert_eq!(rows.len(), 1);
                for (i, text) in expected.iter().enumerate() {
                    assert_eq!(
                        rows[0].try_get::<&str, _>(i)?,
                        Some(text.as_str()),
                        "{ty} column {i}, utf8_support={enabled}"
                    );
                }
            }
        }
    }
    Ok(())
}

// Read-only computed UTF-8 columns must be filtered out before
// `restore_utf8_columns` queries `sys.columns`, so both `bulk_insert` and
// `bulk_insert_columns` succeed without touching the computed columns.
#[tokio::test]
async fn bulk_insert_skips_computed_utf8_columns() -> mssql::Result<()> {
    for enabled in [true, false] {
        let Some(mut conn) = connect_with_utf8_support(enabled).await? else {
            return Ok(());
        };
        conn.simple_query(format!(
            "DROP TABLE IF EXISTS #u8_computed; \
             CREATE TABLE #u8_computed ( \
                 a varchar(4) COLLATE {UTF8_COLLATION} NOT NULL, \
                 tag AS ('tag' COLLATE {UTF8_COLLATION}), \
                 upper_a AS (UPPER(a)) \
             )"
        ))
        .await?
        .into_results()
        .await?;

        let mut req = conn.bulk_insert("#u8_computed").await?;
        let mut row = TokenRow::new();
        row.push("é".into_sql());
        req.send(row).await?;
        assert_eq!(1, req.finalize().await?.total()?);

        let mut req = conn.bulk_insert_columns("#u8_computed", &["a"]).await?;
        let mut row = TokenRow::new();
        row.push("中".into_sql());
        req.send(row).await?;
        assert_eq!(1, req.finalize().await?.total()?);

        let rows = conn
            .simple_query("SELECT a, tag, upper_a FROM #u8_computed ORDER BY a")
            .await?
            .into_first_result()
            .await?;
        assert_eq!(rows.len(), 2, "utf8_support={enabled}");
        assert_eq!(rows[0].try_get::<&str, _>(0)?, Some("é"));
        assert_eq!(rows[0].try_get::<&str, _>(1)?, Some("tag"));
        assert_eq!(rows[0].try_get::<&str, _>(2)?, Some("É"));
        assert_eq!(rows[1].try_get::<&str, _>(0)?, Some("中"));
        assert_eq!(rows[1].try_get::<&str, _>(1)?, Some("tag"));
        assert_eq!(rows[1].try_get::<&str, _>(2)?, Some("中"));
    }
    Ok(())
}
