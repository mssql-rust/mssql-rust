use futures_util::io::{AsyncRead, AsyncWrite};
use futures_util::stream::TryStreamExt;
use once_cell::sync::Lazy;
use std::env;
use std::sync::Once;

use mssql::FromSql;
use mssql::{numeric::Numeric, xml::XmlData, ColumnType, Query, QueryItem, Result};
use uuid::Uuid;

use runtimes_macro::test_on_runtimes;

// This is used in the testing macro :)
#[allow(dead_code)]
static LOGGER_SETUP: Once = Once::new();

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| crate::LOCAL_SQL_LOGIN.to_owned())
});

async fn random_table() -> String {
    format!("t{}", Uuid::new_v4().simple())
}

static DOT_CONN_STR: Lazy<String> = Lazy::new(|| CONN_STR.replace("localhost", "."));

static APP_NAME_CONN_STR: Lazy<String> =
    Lazy::new(|| format!("{};Application Name=meow", *CONN_STR));

// `encrypt=true` needs a TLS backend; without one it is a hard error (#305).
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
static ENCRYPTED_CONN_STR: Lazy<String> = Lazy::new(|| format!("{};encrypt=true", *CONN_STR));

static PLAIN_TEXT_CONN_STR: Lazy<String> =
    Lazy::new(|| format!("{};encrypt=DANGER_PLAINTEXT", *CONN_STR));

#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
#[test_on_runtimes(connection_string = "ENCRYPTED_CONN_STR")]
async fn connect_with_full_encryption<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&-4i32])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i32), row.get(0));

    Ok(())
}

#[test_on_runtimes(connection_string = "PLAIN_TEXT_CONN_STR")]
async fn connect_as_plain_text<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&-4i32])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i32), row.get(0));

    Ok(())
}

#[test_on_runtimes(connection_string = "DOT_CONN_STR")]
async fn connect_dot_server_as_localhost<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&-4i32])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i32), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn transactions<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    conn.simple_query("BEGIN TRAN").await?;

    let row = conn
        .query("SELECT @P1", &[&-4i32])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i32), row.get(0));

    conn.simple_query("COMMIT").await?;

    Ok(())
}

#[test_on_runtimes]
async fn transactions_300<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    for _ in 1..300 {
        conn.simple_query("BEGIN TRAN").await?;

        let row = conn
            .query("SELECT @P1", &[&-4i32])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(-4i32), row.get(0));

        conn.simple_query("COMMIT").await?;
    }

    Ok(())
}

#[test_on_runtimes]
async fn multistatement_query_with_exec_proc<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;
    let proc = random_table().await;

    conn.simple_query(format!(
        r#"
        create table ##{} (
            id int identity(1,1),
            other varchar(50),
        )
    "#,
        table
    ))
    .await?;

    conn.simple_query(format!(
        r#"
        create or alter procedure {} 
          @Param1 varchar(50)
        as
            insert into ##{} (other)
            values (@Param1)

            return scope_identity()
    "#,
        proc, table,
    ))
    .await?;

    let stream = conn
        .query(
            format!(
                "set nocount off; declare @rc int; exec @rc = {} @P1; select @rc as Id;",
                proc
            ),
            &[&"test insert"],
        )
        .await?;

    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(1), row.get(0));

    let stream = conn
        .query(
            format!(
                "set nocount on; declare @rc int; exec @rc = {} @P1; select @rc as Id;",
                proc
            ),
            &[&"test insert"],
        )
        .await?;

    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(2), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn read_and_write_tinyint<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (content TINYINT)", table), &[])
        .await?;

    let res = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1), (@P2)", table),
            &[&u8::MIN, &u8::MAX],
        )
        .await?;

    assert_eq!(2, res.total()?);

    let rows = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_first_result()
        .await?;

    assert_eq!(Some(u8::MIN), rows[0].get(0));
    assert_eq!(Some(u8::MAX), rows[1].get(0));

    Ok(())
}

#[test_on_runtimes]
async fn read_and_write_kanji_varchars<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content NVARCHAR(max))", table),
        &[],
    )
    .await?;

    let kanji = "余ったものを後で皆に分けようと思っていただけなのに".to_string();
    let long_kanji = "余".repeat(80001);

    let res = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1), (@P2)", table),
            &[&kanji, &long_kanji],
        )
        .await?;

    assert_eq!(2, res.total()?);

    let rows = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_first_result()
        .await?;

    assert_eq!(Some(kanji.as_str()), rows[0].get(0));
    assert_eq!(Some(long_kanji.as_str()), rows[1].get(0));

    Ok(())
}

#[test_on_runtimes]
async fn read_and_write_weird_garbage<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content NVARCHAR(1000))", table),
        &[],
    )
    .await?;

    let s = "¥฿😀😁😂😃😄😅😆😇😈😉😊😋😌😍😎😏😐😑😒😓😔😕😖😗😘😙😚😛😜😝😞😟😠😡😢😣😤😥😦😧😨😩😪😫😬😭😮😯😰😱😲😳😴😵😶😷😸😹😺😻😼😽😾😿🙀🙁🙂🙃🙄🙅🙆🙇🙈🙉🙊🙋🙌🙍🙎🙏ऀँंःऄअआइईउऊऋऌऍऎएऐऑऒओऔकखगघङचछजझञटठडढणतथदधनऩपफबभमयर€₭₮₯₰₱₲₳₴₵₶₷₸₹₺₻₼₽₾₿⃀".to_string();

    let res = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
            &[&s],
        )
        .await?;

    assert_eq!(1, res.total()?);

    let rows = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_first_result()
        .await?;

    assert_eq!(Some(s.as_str()), rows[0].get(0));

    Ok(())
}

#[test_on_runtimes]
async fn read_and_write_finnish_varchars<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content NVARCHAR(max))", table),
        &[],
    )
    .await?;

    let kalevala = "Vaka vanha Väinämöinen / elelevi aikojansa / noilla Väinölän ahoilla, Kalevalan kankahilla.";

    let res = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
            &[&kalevala],
        )
        .await?;

    assert_eq!(1, res.total()?);

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(kalevala), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn read_and_write_char<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a char)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (@P1)", table), &[&"a"])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some("a"), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn read_and_write_nchar<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a nchar)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (@P1)", table), &[&"ä"])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some("ä"), row.get(0));

    Ok(())
}

// Regression test for prisma/tiberius#296 / #387 / #388: a column named
// after a reserved word used to break statements that reference it.
#[test_on_runtimes]
async fn read_and_write_to_keyword_columns<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = format!("##{}", random_table().await);

    conn.simple_query(format!("CREATE TABLE {} ([End] INT)", table))
        .await?;

    let res = conn
        .execute(format!("INSERT INTO {} ([End]) VALUES (5)", table), &[])
        .await?;

    assert_eq!(1, res.total()?);

    let rows = conn
        .query(format!("SELECT [End] FROM {}", table), &[])
        .await?
        .into_first_result()
        .await?;

    assert_eq!(Some(5), rows[0].get(0));

    Ok(())
}

#[test_on_runtimes]
async fn execute_insert_update_delete<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (id int)", table), &[])
        .await?;

    let insert_count = conn
        .execute(
            format!("INSERT INTO ##{} (id) VALUES (@P1), (@P2), (@P3)", table),
            &[&1i32, &2i32, &3i32],
        )
        .await?
        .total()?;

    assert_eq!(3, insert_count);

    let update_count = conn
        .execute(
            format!("UPDATE ##{} SET id = @P1 WHERE id = @P2", table),
            &[&2i32, &1i32],
        )
        .await?
        .total()?;

    assert_eq!(1, update_count);

    let delete_count = conn
        .execute(format!("DELETE ##{} WHERE id <> @P1", table), &[&3i32])
        .await?
        .total()?;

    assert_eq!(2, delete_count);

    Ok(())
}

#[test_on_runtimes]
async fn execute_with_multiple_separate_results<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (id int)", table), &[])
        .await?;

    let insert_count = conn
        .execute(
            format!("INSERT INTO ##{table} (id) VALUES (@P1); INSERT INTO ##{table} (id) VALUES (@P2), (@P3);", table = table),
            &[&1i32, &2i32, &3i32],
        )
        .await?;

    let result: Vec<_> = insert_count.into_iter().collect();
    assert_eq!(vec![1, 2], result);

    Ok(())
}

#[test_on_runtimes]
async fn execute_multiple_count_total<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (id int)", table), &[])
        .await?;

    let insert_count = conn
        .execute(
            format!(
                "INSERT INTO ##{table} (id) VALUES (@P1); INSERT INTO ##{table} (id) VALUES (@P2), (@P3);",
                table = table
            ),
            &[&1i32, &2i32, &3i32],
        )
        .await?;

    let result = insert_count.total()?;
    assert_eq!(3, result);

    Ok(())
}

#[test_on_runtimes]
async fn correct_row_handling_when_not_enough_data<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut stream = conn
        .query(
            "SELECT @P1; SELECT @P2;",
            &[&"a".repeat(4001), &"b".repeat(2095)],
        )
        .await?;

    while let Some(item) = stream.try_next().await? {
        match item {
            QueryItem::Metadata(_) => {
                continue;
            }
            QueryItem::Row(row) if row.result_index() == 0 => {
                assert_eq!(Some("a".repeat(4001).as_str()), row.get(0));
            }
            QueryItem::Row(row) => {
                assert_eq!(Some("b".repeat(2095).as_str()), row.get(0));
            }
            other => panic!("unexpected item: {other:?}"),
        }
    }

    Ok(())
}

#[test_on_runtimes]
async fn multiple_stored_procedure_functions<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let stream = conn.query("EXECUTE sp_executesql N'SELECT 1 UNION ALL SELECT 1 UNION ALL SELECT 1'; EXECUTE sp_executesql N'SELECT 2 UNION ALL SELECT 2'", &[]).await?;

    let rows: Result<Vec<i32>> = stream
        .try_filter_map(|item| async move { Ok(item.into_row()) })
        .map_ok(|row| row.get::<i32, _>(0).unwrap())
        .try_collect()
        .await;

    assert_eq!(rows?, vec![1, 1, 1, 2, 2]);

    Ok(())
}

#[test_on_runtimes]
async fn multiple_queries<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut stream = conn
        .query("SELECT 'a' AS first; SELECT 'b' AS second;", &[])
        .await?;

    while let Some(item) = stream.try_next().await? {
        match item {
            QueryItem::Metadata(meta) if meta.result_index() == 0 => {
                assert_eq!("first", meta.columns()[0].name());
            }
            QueryItem::Row(row) if row.result_index() == 0 => {
                assert_eq!(Some("a"), row.get(0))
            }
            QueryItem::Metadata(meta) => {
                assert_eq!("second", meta.columns()[0].name());
            }
            QueryItem::Row(row) => {
                assert_eq!(Some("b"), row.get(0))
            }
            other => panic!("unexpected item: {other:?}"),
        }
    }

    Ok(())
}

// Regression test for https://github.com/prisma/tiberius/issues/380:
// into_results() used to collapse consecutive empty result sets, so a
// caller couldn't tell which SELECT in a multi-statement batch produced
// which (possibly empty) result. Three statements should always produce
// three entries, regardless of how many rows each one returns.
#[test_on_runtimes]
async fn into_results_counts_empty_result_sets<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let results = conn
        .query("SELECT 1 WHERE 1 = 0; SELECT 1 WHERE 1 = 0; SELECT 1;", &[])
        .await?
        .into_results()
        .await?;

    assert_eq!(3, results.len());
    assert!(results[0].is_empty());
    assert!(results[1].is_empty());
    assert_eq!(1, results[2].len());
    assert_eq!(Some(1i32), results[2][0].get(0));

    Ok(())
}

#[test_on_runtimes]
async fn row_converts_into_token_row_for_bulk_insert<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use mssql::TokenRow;

    let table = format!("##{}", random_table().await);

    conn.execute(
        format!("CREATE TABLE {table} (a INT NOT NULL, b VARCHAR(50) NOT NULL)"),
        &[],
    )
    .await?;
    conn.execute(
        format!("INSERT INTO {table} (a, b) VALUES (@P1, @P2)"),
        &[&42i32, &"hello"],
    )
    .await?;

    // Read the row back out, then send it straight into a second bulk
    // insert without touching its cells.
    let row = conn
        .query(format!("SELECT a, b FROM {table}"), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    let token_row: TokenRow<'static> = row.into();

    let mut req = conn.bulk_insert(&table).await?;
    req.send(token_row).await?;
    let res = req.finalize().await?;
    assert_eq!(1, res.total()?);

    let rows = conn
        .query(format!("SELECT a, b FROM {table} ORDER BY a"), &[])
        .await?
        .into_first_result()
        .await?;

    assert_eq!(2, rows.len());
    assert_eq!(Some(42i32), rows[0].get(0));
    assert_eq!(Some("hello"), rows[0].get(1));
    assert_eq!(Some(42i32), rows[1].get(0));
    assert_eq!(Some("hello"), rows[1].get(1));

    Ok(())
}

#[test_on_runtimes]
async fn bool_type<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1, @P2 ORDER BY 1", &[&false, &true])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(false), row.get(0));
    assert_eq!(Some(true), row.get(1));

    Ok(())
}

#[test_on_runtimes]
async fn u8_token<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&4u8])
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(4u8), row.get(0));
    Ok(())
}

#[test_on_runtimes]
async fn i16_token<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&-4i16])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i16), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn i32_token<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&-4i32])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i32), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn i64_token<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&-4i64])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i64), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn f32_token<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&4.20f32])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(4.20f32), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn f64_token<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT @P1", &[&4.20f64])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(4.20f64), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn read_nullable_u8<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a tinyint null)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (null)", table), &[])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    for val in row {
        assert_eq!(&mssql::ColumnData::U8(None), &val);
        assert_eq!(Option::<u8>::None, u8::from_sql(&val)?)
    }

    Ok(())
}

#[test_on_runtimes]
async fn read_nullable_i16<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a smallint null)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (null)", table), &[])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    for val in row {
        assert_eq!(&mssql::ColumnData::I16(None), &val);
        assert_eq!(Option::<i16>::None, i16::from_sql(&val)?)
    }

    Ok(())
}

#[test_on_runtimes]
async fn read_nullable_i32<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a int null)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (null)", table), &[])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    for val in row {
        assert_eq!(&mssql::ColumnData::I32(None), &val);
        assert_eq!(Option::<i32>::None, i32::from_sql(&val)?)
    }

    Ok(())
}

#[test_on_runtimes]
async fn read_nullable_i64<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a bigint null)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (null)", table), &[])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    for val in row {
        assert_eq!(&mssql::ColumnData::I64(None), &val);
        assert_eq!(Option::<i64>::None, i64::from_sql(&val)?)
    }

    Ok(())
}

#[test_on_runtimes]
async fn read_nullable_f32<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a real null)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (null)", table), &[])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    for val in row {
        assert_eq!(Option::<f32>::None, f32::from_sql(&val)?);
        dbg!(&val);
        assert_eq!(mssql::ColumnData::F32(None), val);
    }

    Ok(())
}

#[test_on_runtimes]
async fn read_nullable_f64<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!("CREATE TABLE ##{} (a float(25) null)", table))
        .await?
        .into_results()
        .await?;

    conn.execute(format!("INSERT INTO ##{} (a) values (null)", table), &[])
        .await?;

    let row = conn
        .query(format!("SELECT a FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    for val in row {
        assert_eq!(&mssql::ColumnData::F64(None), &val);
        assert_eq!(Option::<f64>::None, f64::from_sql(&val)?)
    }

    Ok(())
}

// Upstream issue #125: `COUNT(*)` is an `int`, and reading it as `i64` used
// to fail. Narrower integers now widen losslessly to `i64`.
#[test_on_runtimes]
async fn narrower_integers_read_as_i64<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .simple_query(
            "SELECT (SELECT COUNT(*) FROM (VALUES (1), (2), (3)) AS v(x)), \
             CAST(255 AS tinyint), CAST(-32768 AS smallint), CAST(-2147483648 AS int)",
        )
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(3i64), row.get(0));
    assert_eq!(Some(255i64), row.get(1));
    assert_eq!(Some(-32768i64), row.get(2));
    assert_eq!(Some(-2147483648i64), row.get(3));

    Ok(())
}

// Regression test for #263: a NULL column always decodes to whichever
// ColumnData variant matches its own declared width (e.g. a NULL
// `smallint` is always `I16(None)`, never `I32(None)`), but reading it
// back as a *different* Rust integer/float width used to error with
// "cannot interpret I16(None) as an i32 value" unless a previous ad hoc
// fix happened to add that specific pair. Exercise every numeric width
// against every other width, not just the pairs #263 itself reported.
#[test_on_runtimes]
async fn read_nullable_integers_across_widths<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!(
        "CREATE TABLE ##{} (a tinyint null, b smallint null, c int null, d bigint null, e real null, f float null)",
        table
    ))
    .await?
    .into_results()
    .await?;

    conn.execute(
        format!(
            "INSERT INTO ##{} (a, b, c, d, e, f) values (null, null, null, null, null, null)",
            table
        ),
        &[],
    )
    .await?;

    let row = conn
        .query(format!("SELECT a, b, c, d, e, f FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    // tinyint, smallint, int, and bigint, each read back as every width.
    for idx in 0..4 {
        assert_eq!(Option::<u8>::None, row.get(idx));
        assert_eq!(Option::<i16>::None, row.get(idx));
        assert_eq!(Option::<i32>::None, row.get(idx));
        assert_eq!(Option::<i64>::None, row.get(idx));
    }

    // real and float, each read back as the other's width.
    for idx in 4..6 {
        assert_eq!(Option::<f32>::None, row.get(idx));
        assert_eq!(Option::<f64>::None, row.get(idx));
    }

    Ok(())
}

// Regression test for #221: binding f64::NAN/INFINITY as a query parameter
// used to round-trip to the server and fail with a cryptic error 8023.
// There's no documented TDS wire encoding for a non-finite float, so this
// is now rejected client-side with a clear error instead.
#[test_on_runtimes]
async fn binding_a_non_finite_f64_parameter_is_rejected<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let err = conn
            .query("SELECT @P1", &[&value])
            .await
            .unwrap_err()
            .to_string();

        assert!(
            err.contains("non-finite f64"),
            "unexpected error for {value}: {err}"
        );
    }

    Ok(())
}

// Same as above, for f32/real.
#[test_on_runtimes]
async fn binding_a_non_finite_f32_parameter_is_rejected<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = conn
            .query("SELECT @P1", &[&value])
            .await
            .unwrap_err()
            .to_string();

        assert!(
            err.contains("non-finite f32"),
            "unexpected error for {value}: {err}"
        );
    }

    Ok(())
}

#[test_on_runtimes]
async fn short_strings<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let s = "Hallo";

    let row = conn
        .query("SELECT @P1", &[&s])
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(s), row.get::<&str, _>(0));

    Ok(())
}

#[test_on_runtimes]
async fn long_strings<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let string = "a".repeat(4001);

    let row = conn
        .query("SELECT @P1", &[&string.as_str()])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(string.as_str()), row.get(0));
    Ok(())
}

#[test_on_runtimes]
async fn stored_procedures<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let rows = conn
        .query(
            "EXECUTE sp_executesql N'SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3'",
            &[],
        )
        .await?
        .into_first_result()
        .await?;

    assert_eq!(Some(1), rows[0].get(0));
    assert_eq!(Some(2), rows[1].get(0));
    assert_eq!(Some(3), rows[2].get(0));

    Ok(())
}

#[test_on_runtimes]
async fn drop_stream_before_handling_all_results_should_not_cause_weird_things<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    {
        let mut stream = conn
            .query(
                "SELECT @P1; SELECT @P2;",
                &[&"a".repeat(8000), &"b".repeat(8001)],
            )
            .await?;

        while let Some(item) = stream.try_next().await? {
            if let QueryItem::Row(row) = item {
                assert_eq!(Some("a".repeat(8000).as_str()), row.get(0));
                break;
            }
        }
    }

    {
        let row = conn
            .query("SELECT @P1", &[&1i32])
            .await?
            .into_row()
            .await?
            .unwrap();
        assert_eq!(Some(1i32), row.get(0));
    }

    Ok(())
}

#[test_on_runtimes]
async fn floats_in_nbc_rows<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!(
        r#"
        create table ##{} (
            id int identity(1,1),
            col1 float(53) null,
            col2 float(53) null,
            col3 float(53) null,
            col4 float(53) null,
            col5 float(53) null,
            col6 float(53) null,
            col7 float(53) null,
            col8 float(53) null
        )
    "#,
        table
    ))
    .await?;

    conn.execute(
        format!(
            "INSERT INTO ##{} (col1, col2, col3, col4, col5, col6, col7, col8) VALUES (@P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8)",
            table
        ),
        &[
            &Option::<f64>::None,
            &Option::<f64>::None,
            &Option::<f64>::Some(1.23f64),
            &Option::<f64>::None,
            &Option::<f64>::None,
            &Option::<f64>::None,
            &Option::<f64>::None,
            &Option::<f64>::None
        ],
    ).await?;

    let mut stream = conn
        .query(
            &format!(
                "SELECT col1, col2, col3, col4, col5, col6, col7, col8 FROM ##{}",
                table
            ),
            &[],
        )
        .await?;

    let expected_results = vec![None, None, Some(1.23f64), None, None, None, None];

    let mut res: Vec<Option<f64>> = Vec::new();

    while let Some(item) = stream.try_next().await? {
        if let QueryItem::Row(row) = item {
            for i in 0..expected_results.len() {
                res.push(row.get(i))
            }
        }
    }

    assert_eq!(expected_results, res);

    Ok(())
}

#[test_on_runtimes]
async fn tinyint_in_nbc_rows<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!(
        r#"
        create table ##{} (
            id int identity(1,1),
            col1 tinyint null,
            col2 tinyint null,
            col3 tinyint null,
            col4 tinyint null,
            col5 tinyint null,
            col6 tinyint null,
            col7 tinyint null,
            col8 tinyint null
        )
    "#,
        table
    ))
    .await?;

    conn.execute(
        format!(
            "INSERT INTO ##{} (col1, col2, col3, col4, col5, col6, col7, col8) VALUES (@P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8)",
            table
        ),
        &[
            &Option::<u8>::None,
            &Option::<u8>::None,
            &Option::<u8>::Some(1u8),
            &Option::<u8>::None,
            &Option::<u8>::None,
            &Option::<u8>::None,
            &Option::<u8>::None,
            &Option::<u8>::None
        ],
    ).await?;

    let mut stream = conn
        .query(
            &format!(
                "SELECT col1, col2, col3, col4, col5, col6, col7, col8 FROM ##{}",
                table
            ),
            &[],
        )
        .await?;

    let expected_results = vec![None, None, Some(1u8), None, None, None, None];

    let mut res: Vec<Option<u8>> = Vec::new();

    while let Some(item) = stream.try_next().await? {
        if let QueryItem::Row(row) = item {
            for i in 0..expected_results.len() {
                res.push(row.get(i))
            }
        }
    }

    assert_eq!(expected_results, res);

    Ok(())
}

#[test_on_runtimes]
async fn smallint_in_nbc_rows<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!(
        r#"
        create table ##{} (
            id int identity(1,1),
            col1 smallint null,
            col2 smallint null,
            col3 smallint null,
            col4 smallint null,
            col5 smallint null,
            col6 smallint null,
            col7 smallint null,
            col8 smallint null
        )
    "#,
        table
    ))
    .await?;

    conn.execute(
        format!(
            "INSERT INTO ##{} (col1, col2, col3, col4, col5, col6, col7, col8) VALUES (@P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8)",
            table
        ),
        &[
            &Option::<i16>::None,
            &Option::<i16>::None,
            &Option::<i16>::Some(1i16),
            &Option::<i16>::None,
            &Option::<i16>::None,
            &Option::<i16>::None,
            &Option::<i16>::None,
            &Option::<i16>::None
        ],
    ).await?;

    let mut stream = conn
        .query(
            &format!(
                "SELECT col1, col2, col3, col4, col5, col6, col7, col8 FROM ##{}",
                table
            ),
            &[],
        )
        .await?;

    let expected_results = vec![None, None, Some(1i16), None, None, None, None];

    let mut res: Vec<Option<i16>> = Vec::new();

    while let Some(item) = stream.try_next().await? {
        if let QueryItem::Row(row) = item {
            for i in 0..expected_results.len() {
                res.push(row.get(i))
            }
        }
    }

    assert_eq!(expected_results, res);

    Ok(())
}

#[test_on_runtimes]
async fn int_in_nbc_rows<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!(
        r#"
        create table ##{} (
            id int identity(1,1),
            col1 int null,
            col2 int null,
            col3 int null,
            col4 int null,
            col5 int null,
            col6 int null,
            col7 int null,
            col8 int null
        )
    "#,
        table
    ))
    .await?;

    conn.execute(
        format!(
            "INSERT INTO ##{} (col1, col2, col3, col4, col5, col6, col7, col8) VALUES (@P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8)",
            table
        ),
        &[
            &Option::<i32>::None,
            &Option::<i32>::None,
            &Option::<i32>::Some(1i32),
            &Option::<i32>::None,
            &Option::<i32>::None,
            &Option::<i32>::None,
            &Option::<i32>::None,
            &Option::<i32>::None
        ],
    ).await?;

    let mut stream = conn
        .query(
            &format!(
                "SELECT col1, col2, col3, col4, col5, col6, col7, col8 FROM ##{}",
                table
            ),
            &[],
        )
        .await?;

    let expected_results = vec![None, None, Some(1i32), None, None, None, None];

    let mut res: Vec<Option<i32>> = Vec::new();

    while let Some(item) = stream.try_next().await? {
        if let QueryItem::Row(row) = item {
            for i in 0..expected_results.len() {
                res.push(row.get(i))
            }
        }
    }

    assert_eq!(expected_results, res);

    Ok(())
}

#[test_on_runtimes]
async fn bigint_in_nbc_rows<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.simple_query(format!(
        r#"
        create table ##{} (
            id int identity(1,1),
            col1 bigint null,
            col2 bigint null,
            col3 bigint null,
            col4 bigint null,
            col5 bigint null,
            col6 bigint null,
            col7 bigint null,
            col8 bigint null
        )
    "#,
        table
    ))
    .await?;

    conn.execute(
        format!(
            "INSERT INTO ##{} (col1, col2, col3, col4, col5, col6, col7, col8) VALUES (@P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8)",
            table
        ),
        &[
            &Option::<i64>::None,
            &Option::<i64>::None,
            &Option::<i64>::Some(1i64),
            &Option::<i64>::None,
            &Option::<i64>::None,
            &Option::<i64>::None,
            &Option::<i64>::None,
            &Option::<i64>::None
        ],
    ).await?;

    let mut stream = conn
        .query(
            &format!(
                "SELECT col1, col2, col3, col4, col5, col6, col7, col8 FROM ##{}",
                table
            ),
            &[],
        )
        .await?;

    let expected_results = vec![None, None, Some(1i64), None, None, None, None];

    let mut res: Vec<Option<i64>> = Vec::new();

    while let Some(item) = stream.try_next().await? {
        if let QueryItem::Row(row) = item {
            for i in 0..expected_results.len() {
                res.push(row.get(i))
            }
        }
    }

    assert_eq!(expected_results, res);

    Ok(())
}

#[test_on_runtimes]
async fn nbc_rows<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut stream = conn
        .query(
            "SELECT NULL, NULL, NULL, NULL, 1, NULL, NULL, NULL, 2, NULL, NULL, 3, NULL, 4",
            &[],
        )
        .await?;

    let expected_results = vec![
        None,
        None,
        None,
        None,
        Some(1),
        None,
        None,
        None,
        Some(2),
        None,
        None,
        Some(3),
        None,
        Some(4),
    ];

    let mut res: Vec<Option<i32>> = Vec::new();

    while let Some(item) = stream.try_next().await? {
        if let QueryItem::Row(row) = item {
            for i in 0..expected_results.len() {
                res.push(row.get(i))
            }
        }
    }

    assert_eq!(expected_results, res);

    Ok(())
}

#[test_on_runtimes]
async fn ntext_type<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    let string = r#"Hääpuhetta voi värittää kertomalla vitsejä, aforismeja,
        sananlaskuja, laulunsäkeitä ja muita lainauksia. Huumori sopii hääpuheeseen,
        mutta vitsit eivät saa loukata. Häissä ensimmäisen juhlapuheen pitää
        perinteisesti morsiamen isä."#;

    conn.execute(format!("CREATE TABLE ##{} (content NTEXT)", table), &[])
        .await?;

    conn.execute(
        format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
        &[&string],
    )
    .await?;

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(string), row.get::<&str, _>(0));

    Ok(())
}

#[test_on_runtimes]
async fn ntext_empty<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (content NTEXT)", table), &[])
        .await?;

    conn.execute(
        format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
        &[&Option::<String>::None],
    )
    .await?;

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(None, row.get::<&str, _>(0));

    Ok(())
}

#[test_on_runtimes]
async fn text_type<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;
    let string = "a".repeat(10000);

    conn.execute(format!("CREATE TABLE ##{} (content TEXT)", table), &[])
        .await?;

    conn.execute(
        format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
        &[&string.as_str()],
    )
    .await?;

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(string.as_str()), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn varchar_empty<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content NVARCHAR(max))", table),
        &[],
    )
    .await?;

    conn.execute(
        format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
        &[&Option::<String>::None],
    )
    .await?;

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(None, row.get::<&str, _>(0));

    Ok(())
}

#[test_on_runtimes]
async fn text_empty<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (content TEXT)", table), &[])
        .await?;

    conn.execute(
        format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
        &[&Option::<String>::None],
    )
    .await?;

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(None, row.get::<&str, _>(0));

    Ok(())
}

#[test_on_runtimes]
async fn varbinary_empty<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content VARBINARY(max))", table),
        &[],
    )
    .await?;

    let total = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
            &[&Option::<Vec<u8>>::None],
        )
        .await?
        .total()?;

    assert_eq!(1, total);

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(None, row.get::<&[u8], _>(0));

    Ok(())
}

#[test_on_runtimes]
async fn binary_type<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content BINARY(8000))", table),
        &[],
    )
    .await?;

    let mut binary = vec![0; 7999];
    binary.push(5);

    let inserted = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
            &[&binary.as_slice()],
        )
        .await?
        .total()?;

    assert_eq!(1, inserted);

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    let result: &[u8] = row.get(0).unwrap();

    assert_eq!(8000, result.len());
    assert_eq!(binary.as_slice(), result);

    Ok(())
}

#[test_on_runtimes]
async fn varbinary_type<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content VARBINARY(8000))", table),
        &[],
    )
    .await?;

    let mut binary = vec![0; 79];
    binary.push(5);

    let inserted = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
            &[&binary.as_slice()],
        )
        .await?
        .total()?;

    assert_eq!(1, inserted);

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    let result: &[u8] = row.get(0).unwrap();

    assert_eq!(80, result.len());
    assert_eq!(binary, result);

    Ok(())
}

#[test_on_runtimes]
async fn image_type<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (content IMAGE)", table), &[])
        .await?;

    let mut binary = vec![0; 79];
    binary.push(5);

    let inserted = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
            &[&binary.as_slice()],
        )
        .await?
        .total()?;

    assert_eq!(1, inserted);

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    let result: &[u8] = row.get(0).unwrap();

    assert_eq!("content", row.columns()[0].name());
    assert_eq!(80, result.len());
    assert_eq!(binary, result);

    Ok(())
}

#[test_on_runtimes]
async fn guid_type_roundtrip<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let id = Uuid::new_v4();
    let row = conn
        .query("SELECT @P1", &[&id])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(id), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn guid_type_byte_ordering<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let id = Uuid::parse_str("c97dbc01-fb45-4384-a194-e39a4560cf4a").unwrap();
    let row = conn
        .simple_query("SELECT CAST('c97dbc01-fb45-4384-a194-e39a4560cf4a' AS UNIQUEIDENTIFIER)")
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(id), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn varbinary_max<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (content VARBINARY(max))", table),
        &[],
    )
    .await?;

    let mut binary = vec![0; 8000];
    binary.push(5);

    let inserted = conn
        .execute(
            format!("INSERT INTO ##{} (content) VALUES (@P1)", table),
            &[&binary.as_slice()],
        )
        .await?
        .total()?;

    assert_eq!(1, inserted);

    let row = conn
        .query(format!("SELECT content FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    let result: &[u8] = row.get(0).unwrap();

    assert_eq!(8001, result.len());
    assert_eq!(binary, result);

    Ok(())
}

#[test_on_runtimes]
async fn numeric_type_u32_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let num = Numeric::new_with_scale(2, 1);

    let row = conn
        .query("SELECT @P1", &[&num])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(num), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn numeric_type_u64_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let num = Numeric::new_with_scale(i32::MAX as i128 + 10, 1);

    let row = conn
        .query("SELECT @P1", &[&num])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(num), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn numeric_type_u96_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let num = Numeric::new_with_scale(i64::MAX as i128, 19);

    let row = conn
        .query("SELECT @P1", &[&num])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(num), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn numeric_type_u128_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let num = Numeric::new_with_scale(i64::MAX as i128, 37);

    let row = conn
        .query("SELECT @P1", &[&num])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(num), row.get(0));

    Ok(())
}

// A raw `Numeric` can hold 39 digits, one more than SQL Server allows. It is
// rejected before sending (the server returns error 8017), and the
// connection stays usable. Upstream Tiberius issue #477 follow-up.
#[test_on_runtimes]
async fn numeric_over_38_digits_is_rejected_before_sending<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let too_wide = Numeric::new_with_scale(10i128.pow(38), 0);
    let Err(err) = conn.query("SELECT @P1", &[&too_wide]).await else {
        panic!("a 39-digit Numeric must be rejected");
    };
    assert!(matches!(err, mssql::error::Error::Conversion(_)), "{err:?}");

    let widest = Numeric::new_with_scale(10i128.pow(38) - 1, 0);
    let row = conn
        .query("SELECT @P1", &[&widest])
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(widest), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn numeric_width_boundaries<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    for p in [1_u8, 9, 10, 19, 20, 28, 29, 38] {
        let digits = "9".repeat(usize::from(p));
        let sql = format!(
            "SELECT CAST('-{digits}' AS decimal({p},0)), \
                    CAST('0.{digits}' AS numeric({p},{p})), \
                    CAST(NULL AS decimal({p},0)), 42"
        );
        let row = conn.simple_query(sql).await?.into_row().await?.unwrap();
        let limit = 10_i128.pow(u32::from(p)) - 1;
        let integer = row.try_get::<Numeric, _>(0)?.unwrap();
        let fraction = row.try_get::<Numeric, _>(1)?.unwrap();
        assert_eq!((integer.value(), integer.scale()), (-limit, 0));
        assert_eq!((fraction.value(), fraction.scale()), (limit, p));
        assert_eq!(row.try_get::<Numeric, _>(2)?, None);
        assert_eq!(row.try_get::<i32, _>(3)?, Some(42));
    }
    Ok(())
}

// DECIMAL(38,38) is legitimate SQL Server data; reading it used to panic
// (`Numeric::new_with_scale` asserted scale < 38). Ported from upstream
// Tiberius 7d13e22.
#[test_on_runtimes]
async fn read_decimal_38_38<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .simple_query("SELECT CAST(0.1 AS DECIMAL(38,38)), CAST(-0.5 AS NUMERIC(38,38))")
        .await?
        .into_row()
        .await?
        .unwrap();

    let a: Numeric = row.get(0).unwrap();
    assert_eq!((a.value(), a.scale()), (10i128.pow(37), 38));
    let b: Numeric = row.get(1).unwrap();
    assert_eq!((b.value(), b.scale()), (-5 * 10i128.pow(37), 38));

    #[cfg(feature = "rust_decimal")]
    {
        let d: mssql::numeric::Decimal = row.get(0).unwrap();
        assert_eq!(d.to_string(), "0.1000000000000000000000000000");
    }

    Ok(())
}

#[test_on_runtimes]
async fn bind_decimal_38_38<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    for value in [1 - 10_i128.pow(38), 0, 10_i128.pow(38) - 1] {
        let num = Numeric::new_with_scale(value, 38);
        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();
        let result: Numeric = row.get(0).unwrap();
        assert_eq!((result.value(), result.scale()), (value, 38));
    }
    Ok(())
}

#[cfg(feature = "rust_decimal")]
#[cfg(test)]
mod rust_decimal {
    use super::*;

    #[test_on_runtimes]
    async fn decimal_type_u32_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use mssql::numeric::Decimal;

        let num = Decimal::from_i128_with_scale(2, 1);
        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get(0));

        Ok(())
    }

    #[test_on_runtimes]
    async fn decimal_type_u64_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use mssql::numeric::Decimal;

        let num = Decimal::from_i128_with_scale(i32::MAX as i128 + 10, 1);
        let row = conn
            .query("SELECT @P1 AS foo", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get("foo"));

        Ok(())
    }

    #[test_on_runtimes]
    async fn decimal_type_u96_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use mssql::numeric::Decimal;

        let num = Decimal::from_i128_with_scale(i64::MAX as i128, 19);
        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get(0));

        Ok(())
    }

    #[test_on_runtimes]
    async fn decimal_type_u128_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use mssql::numeric::Decimal;

        let num = Decimal::from_i128_with_scale(i64::MAX as i128, 28);
        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get(0));

        Ok(())
    }
}

#[cfg(all(feature = "bigdecimal", feature = "tds73"))]
#[cfg(test)]
mod bigdecimal {
    use super::*;

    #[test_on_runtimes]
    async fn bigdecimal_rejection_preserves_the_connection<S>(
        mut conn: mssql::Client<S>,
    ) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use mssql::numeric::{BigDecimal, BigInt};

        let invalid = BigDecimal::new(BigInt::from(1), 39);
        assert!(matches!(conn.query("SELECT @P1", &[&invalid]).await,
            Err(mssql::error::Error::Conversion(message)) if message == "BigDecimal scale exceeds 38"));

        let mut query = Query::new("SELECT @P1");
        query.bind(BigDecimal::new(BigInt::from(1), -38));
        assert!(matches!(query.query(&mut conn).await,
            Err(mssql::error::Error::Conversion(message)) if message == "BigDecimal precision exceeds 38 digits"));

        let limit = 10_i128.pow(38) - 1;
        let valid = BigDecimal::new(BigInt::from(-limit), 38);
        let row = conn
            .query("SELECT @P1", &[&valid])
            .await?
            .into_row()
            .await?
            .unwrap();
        let received: Numeric = row.get(0).unwrap();
        assert_eq!((received.value(), received.scale()), (-limit, 38));
        Ok(())
    }

    #[test_on_runtimes]
    async fn bigdecimal_type_u32_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use mssql::numeric::BigDecimal;
        use std::str::FromStr;

        let num = BigDecimal::from_str("2").unwrap();
        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get(0));

        Ok(())
    }

    #[test_on_runtimes]
    async fn handles_scale_underflow_with_bigdecimal<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use bigdecimal_::num_bigint::BigInt;
        use mssql::numeric::BigDecimal;
        use num_traits::FromPrimitive;

        let int = BigInt::from_i128(90).unwrap();
        let num = BigDecimal::new(int, -1);

        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get(0));

        Ok(())
    }

    #[test_on_runtimes]
    async fn bigdecimal_type_u64_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use bigdecimal_::num_bigint::BigInt;
        use mssql::numeric::BigDecimal;
        use num_traits::FromPrimitive;

        let int = BigInt::from_i128(i32::MAX as i128 + 10).unwrap();
        let num = BigDecimal::new(int, 1);

        let row = conn
            .query("SELECT @P1 AS foo", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get("foo"));

        Ok(())
    }

    #[test_on_runtimes]
    async fn bigdecimal_type_u96_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use bigdecimal_::num_bigint::BigInt;
        use mssql::numeric::BigDecimal;
        use num_traits::FromPrimitive;

        let int = BigInt::from_i128(i64::MAX as i128 + 10).unwrap();
        let num = BigDecimal::new(int, 19);

        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get(0));

        Ok(())
    }

    #[test_on_runtimes]
    async fn bigdecimal_type_u128_presentation<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use bigdecimal_::num_bigint::BigInt;
        use mssql::numeric::BigDecimal;
        use num_traits::FromPrimitive;

        let int = BigInt::from_i128(i64::MAX as i128).unwrap();
        let num = BigDecimal::new(int, 28);

        let row = conn
            .query("SELECT @P1", &[&num])
            .await?
            .into_row()
            .await?
            .unwrap();

        assert_eq!(Some(num), row.get(0));

        Ok(())
    }

    #[test_on_runtimes]
    async fn dynamic_query_binding_bigdecimal<S>(mut conn: mssql::Client<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        use bigdecimal_::num_bigint::BigInt;
        use mssql::numeric::BigDecimal;
        use num_traits::FromPrimitive;

        let int = BigInt::from_i128(i64::MAX as i128).unwrap();
        let num = BigDecimal::new(int, 28);
        let mut query = Query::new("SELECT @P1, @P2");

        query.bind(num.clone());
        query.bind(Option::<BigDecimal>::None);

        let row = query.query(&mut conn).await?.into_row().await?.unwrap();

        assert_eq!(Some(num), row.get(0));
        assert_eq!(Option::<BigDecimal>::None, row.get(1));

        Ok(())
    }
}

#[cfg(all(not(feature = "tds73"), feature = "jiff"))]
#[test_on_runtimes]
async fn naive_date_time_tds72<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = jiff::civil::date(2020, 4, 20).at(16, 20, 0, 0);

    let stream = conn.query("SELECT @P1", &[&dt]).await?;
    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(dt), row.get(0));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn naive_small_date_time_tds73<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = jiff::civil::date(2020, 4, 20).at(16, 20, 0, 0);
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (date smalldatetime)", table),
        &[],
    )
    .await?;

    conn.execute(
        format!("INSERT INTO ##{} (date) VALUES (@P1)", table),
        &[&dt],
    )
    .await?
    .total()?;

    let row = conn
        .query(format!("SELECT date FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));
    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn naive_date_time2_tds73<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = jiff::civil::date(2020, 4, 20).at(16, 20, 0, 0);

    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (date datetime2)", table), &[])
        .await?;

    conn.execute(
        format!("INSERT INTO ##{} (date) VALUES (@P1)", table),
        &[&dt],
    )
    .await?
    .total()?;

    let row = conn
        .query(format!("SELECT date FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));
    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn datetime_as_datetime2_tds73<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt: jiff::Timestamp = "2020-02-27T19:10:00Z".parse().unwrap();
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (date datetime2)", table), &[])
        .await?;

    conn.execute(
        format!("INSERT INTO ##{} (date) VALUES (@P1)", table),
        &[&dt],
    )
    .await?
    .total()?;

    let row = conn
        .query(format!("SELECT date FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(
        Some(dt.to_zoned_datetime(jiff::tz::TimeZone::UTC).datetime()),
        row.get(0)
    );
    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn naive_time<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use jiff::civil::Time as NaiveTime;

    let time = jiff::civil::time(16, 20, 0, 0);

    let row = conn
        .query("SELECT @P1", &[&time])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(time), row.get(0));

    let mut query = Query::new("SELECT @P1, @P2");

    query.bind(time);
    query.bind(Option::<NaiveTime>::None);

    let stream = query.query(&mut conn).await?;
    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(time), row.get(0));
    assert_eq!(Option::<NaiveTime>::None, row.get(1));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn naive_date<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use jiff::civil::Date as NaiveDate;

    let date = jiff::civil::date(2020, 4, 20);

    let row = conn
        .query("SELECT @P1", &[&date])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(date), row.get(0));

    let mut query = Query::new("SELECT @P1, @P2");

    query.bind(date);
    query.bind(Option::<NaiveDate>::None);

    let stream = query.query(&mut conn).await?;
    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(date), row.get(0));
    assert_eq!(Option::<NaiveDate>::None, row.get(1));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn date_time_utc<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use jiff::Timestamp;

    let dt: Timestamp = "2020-04-20T16:20:00Z".parse().unwrap();

    let row = conn
        .query("SELECT @P1", &[&dt])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));

    let mut query = Query::new("SELECT @P1, @P2");

    query.bind(dt);
    query.bind(Option::<Timestamp>::None);

    let stream = query.query(&mut conn).await?;
    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(dt), row.get(0));
    assert_eq!(Option::<Timestamp>::None, row.get(1));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn date_time_fixed<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use jiff::{tz::TimeZone, Timestamp, ZonedDateTime};

    let fixed = TimeZone::fixed(jiff::tz::offset(3));
    let ts: Timestamp = "2020-04-20T16:20:00Z".parse().unwrap();
    let dt: ZonedDateTime = ts.to_zoned_datetime(fixed);

    let row = conn
        .query("SELECT @P1", &[&dt])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt.clone()), row.get(0));

    let mut query = Query::new("SELECT @P1, @P2");

    query.bind(dt.clone());
    query.bind(Option::<ZonedDateTime>::None);

    let stream = query.query(&mut conn).await?;
    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(dt.clone()), row.get(0));
    assert_eq!(Option::<ZonedDateTime>::None, row.get(1));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn date_time_fixed_convertion<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use jiff::{tz::TimeZone, Timestamp, ZonedDateTime};

    let fixed = TimeZone::fixed(jiff::tz::offset(3));
    let ts: Timestamp = "2020-04-20T16:20:00Z".parse().unwrap();
    let dt: ZonedDateTime = ts.to_zoned_datetime(fixed);

    let row = conn
        .query(
            "SELECT CAST('2020-04-20 19:20:00.0000000 +03:00' AS datetimeoffset(7))",
            &[],
        )
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));

    Ok(())
}

// time crate

#[cfg(all(not(feature = "tds73"), feature = "time"))]
#[test_on_runtimes]
async fn primitive_date_time_tds72_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = time::Date::from_calendar_date(2020, time::Month::April, 20)
        .unwrap()
        .with_hms(16, 20, 0)
        .unwrap();

    let stream = conn.query("SELECT @P1", &[&dt]).await?;
    let row = stream.into_row().await?.unwrap();

    assert_eq!(Some(dt), row.get(0));

    Ok(())
}

// Regression test for #316: SQL Server's legacy `datetime` type supports
// dates back to 1753-01-01, but decoding one before 1900 used to panic with
// "attempt to multiply with overflow" - a negative days-since-1900 offset
// was cast to `u64` before the multiply, wrapping to a huge value. Not
// gated on `tds73`: a `datetime` column always decodes through the same
// `ColumnData::DateTime` path regardless of that feature.
#[cfg(feature = "time")]
#[test_on_runtimes]
async fn primitive_date_time_before_1900_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = time::Date::from_calendar_date(1899, time::Month::December, 30)
        .unwrap()
        .with_hms(12, 34, 56)
        .unwrap();

    let row = conn
        .query("SELECT CAST('1899-12-30T12:34:56' AS datetime)", &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn primitive_small_date_time_tds73_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = time::Date::from_calendar_date(2020, time::Month::April, 20)
        .unwrap()
        .with_hms(16, 20, 0)
        .unwrap();

    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (date smalldatetime)", table),
        &[],
    )
    .await?;

    conn.execute(
        format!("INSERT INTO ##{} (date) VALUES (@P1)", table),
        &[&dt],
    )
    .await?
    .total()?;

    let row = conn
        .query(format!("SELECT date FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));
    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn primitive_date_time2_tds73_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = time::Date::from_calendar_date(2020, time::Month::April, 20)
        .unwrap()
        .with_hms(16, 20, 0)
        .unwrap();
    let table = random_table().await;

    conn.execute(format!("CREATE TABLE ##{} (date datetime2)", table), &[])
        .await?;

    conn.execute(
        format!("INSERT INTO ##{} (date) VALUES (@P1)", table),
        &[&dt],
    )
    .await?
    .total()?;

    let row = conn
        .query(format!("SELECT date FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));
    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn time_with_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let time = time::Time::from_hms(16, 20, 0).unwrap();

    let row = conn
        .query("SELECT @P1", &[&time])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(time), row.get(0));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn date_with_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let date = time::Date::from_calendar_date(2020, time::Month::April, 20).unwrap();

    let row = conn
        .query("SELECT @P1", &[&date])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(date), row.get(0));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn offset_datetime_utc_with_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = time::Date::from_calendar_date(2020, time::Month::April, 20)
        .unwrap()
        .with_hms(16, 20, 00)
        .unwrap()
        .assume_offset(time::UtcOffset::UTC);

    let row = conn
        .query("SELECT @P1", &[&dt])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn offset_date_time_fixed_with_time_crate<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let dt = time::Date::from_calendar_date(2020, time::Month::April, 20)
        .unwrap()
        .with_hms(16, 20, 00)
        .unwrap()
        .assume_offset(time::UtcOffset::from_hms(3, 0, 0).unwrap());

    let row = conn
        .query("SELECT @P1", &[&dt])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn offset_date_time_fixed_with_time_crate_conversion<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use time::format_description::well_known::Rfc3339;

    let dt = time::Date::from_calendar_date(2020, time::Month::April, 20)
        .unwrap()
        .with_hms(16, 20, 00)
        .unwrap()
        .assume_offset(time::UtcOffset::from_hms(3, 0, 0).unwrap());

    let row = conn
        .query(
            format!(
                "SELECT CAST('{}' AS datetimeoffset(7))",
                dt.format(&Rfc3339).unwrap()
            ),
            &[&dt],
        )
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(dt), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn xml_read_write<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let xml = XmlData::new("<root><child attr=\"attr-value\"/></root>");
    let row = conn
        .query("SELECT @P1", &[&xml])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(&xml), row.get(0));

    // An extra terminator on the empty value would displace @P2.
    let empty = XmlData::new("");
    let row = conn
        .query("SELECT @P1, @P2", &[&empty, &xml])
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(&empty), row.get(0));
    assert_eq!(Some(&xml), row.get(1));

    Ok(())
}

#[test_on_runtimes]
async fn xml_read_null_xml<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT CAST(NULL AS XML)", &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(None, row.get::<&XmlData, _>(0));

    Ok(())
}

#[test_on_runtimes]
async fn money_smallmoney<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!(
            "CREATE TABLE ##{} (m1 Money NOT NULL, m2 SmallMoney NOT NULL, m3 Money, m4 SmallMoney)",
            table
        ),
        &[],
    )
    .await?;

    let res = conn
        .execute(
            format!(
                "INSERT INTO ##{} (m1, m2, m3, m4) VALUES (@P1, @P2, @P3, @P4)",
                table
            ),
            &[&1.23, &2.33, &4.56, &5.67],
        )
        .await?;

    assert_eq!(1, res.total()?);

    let row = conn
        .query(format!("SELECT m1, m2, m3, m4 FROM ##{}", table), &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(1.23), row.get(0));
    assert_eq!(Some(2.33), row.get(1));
    assert_eq!(Some(4.56), row.get(2));
    assert_eq!(Some(5.67), row.get(3));

    Ok(())
}

#[test_on_runtimes]
async fn mars_sp_routines_must_fetch_all_results<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let q = r#"
        DECLARE @SQL NVARCHAR(MAX) = N''
        SELECT @SQL += N'ALTER TABLE '
            + QUOTENAME(OBJECT_SCHEMA_NAME(PARENT_OBJECT_ID))
            + '.'
            + QUOTENAME(OBJECT_NAME(PARENT_OBJECT_ID))
            + ' DROP CONSTRAINT '
            + OBJECT_NAME(OBJECT_ID) + ';'
        FROM SYS.OBJECTS
        WHERE TYPE_DESC LIKE '%CONSTRAINT'
            AND TYPE_DESC <> 'FOREIGN_KEY_CONSTRAINT'
            AND OBJECT_NAME(PARENT_OBJECT_ID) = 'Post'
            AND SCHEMA_NAME(SCHEMA_ID) = 'making_an_existing_id_field_autoincrement_works_with_foreign_keys'
        EXEC sp_execute @SQL
    "#;

    let res = conn.simple_query(q).await;

    assert!(res.is_err());

    Ok(())
}

#[test_on_runtimes]
async fn warnings_should_not_affect_column_fetch<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let proc = random_table().await;

    let q = format!(
        r#"
        CREATE PROCEDURE {}
        AS
        BEGIN
            SET NOCOUNT ON;
            DECLARE @tmp TABLE (col int);
            INSERT INTO @tmp
            SELECT SUM(col) AS col FROM (SELECT NULL AS col UNION SELECT 1) t;
            SELECT SUM(col) AS col FROM @tmp;
        END
    "#,
        proc
    );

    conn.simple_query(&q).await?;

    let mut rs = conn.simple_query(format!("EXEC {}", proc)).await?;

    while let Some(item) = rs.try_next().await? {
        if let QueryItem::Metadata(meta) = item {
            let col = meta.columns().first();

            assert_eq!(Some("col"), col.map(|c| c.name()));
            assert_eq!(Some(ColumnType::Int4), col.map(|c| c.column_type()));
        }
    }

    Ok(())
}

#[test_on_runtimes]
async fn cyrillic_collations_should_work<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    conn.simple_query(
        "CREATE TABLE #cyrillic_test (
            single CHAR(1)       COLLATE Cyrillic_General_CI_AS,
            multi  VARCHAR(255)  COLLATE Cyrillic_General_CI_AS,
            huge   TEXT          COLLATE Cyrillic_General_CI_AS
        )",
    )
    .await?;

    conn.execute(
        "INSERT INTO #cyrillic_test (single, multi, huge) VALUES (@P1, @P2, @P3)",
        &[
            &"Ж",
            &"В Советском Союзе попытки борьбы с пьянством предпринимались не единожды. Первая антиалкогольная",
            &"Первая антиалкогольная",
        ],
    )
    .await?;

    let row = conn
        .query("SELECT single, multi, huge FROM #cyrillic_test", &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some("Ж"), row.get(0));
    assert_eq!(
        Some("В Советском Союзе попытки борьбы с пьянством предпринимались не единожды. Первая антиалкогольная"),
        row.get(1)
    );
    assert_eq!(Some("Первая антиалкогольная"), row.get(2));

    Ok(())
}

#[test_on_runtimes(connection_string = "APP_NAME_CONN_STR")]
async fn application_name_should_be_set_correctly<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .query("SELECT APP_NAME()", &[])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some("meow"), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn columns_fetch_should_work<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut stream = conn
        .query("SELECT @P1 AS first; SELECT @P2 AS second", &[&1i32, &2i32])
        .await?;

    // Nothing is fetched, the first result set starts.
    let cols = stream.columns().await?.unwrap();
    assert_eq!("first", cols[0].name());

    // Move over the metadata.
    stream.try_next().await?;

    // We're in the first row, seeing the metadata for that set.
    let cols = stream.columns().await?.unwrap();
    assert_eq!("first", cols[0].name());

    // Move over the only row in the first set.
    stream.try_next().await?;

    // End of the first set, getting the metadata by peaking the next item.
    let cols = stream.columns().await?.unwrap();
    assert_eq!("second", cols[0].name());

    Ok(())
}

#[test_on_runtimes]
async fn into_row_stream_should_work<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let stream = conn
        .query("SELECT @P1 AS first; SELECT @P2 AS second", &[&1i32, &2i32])
        .await?;

    let mut stream = stream.into_row_stream();

    let row = stream.try_next().await?.unwrap();
    assert_eq!(Some(1), row.get(0));

    let row = stream.try_next().await?.unwrap();
    assert_eq!(Some(2), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn owned_row_stream_should_work<S>(conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut stream = conn
        .into_query("SELECT @P1 AS first; SELECT @P2 AS second", &[&1i32, &2i32])
        .await?;

    let row = stream.try_next().await?.unwrap();
    assert_eq!(Some(1), row.get("first"));
    assert_eq!(0, row.result_index());

    let row = stream.try_next().await?.unwrap();
    assert_eq!(Some(2), row.get("second"));
    assert_eq!(1, row.result_index());
    assert!(stream.try_next().await?.is_none());

    Ok(())
}

#[test_on_runtimes]
async fn owned_simple_row_stream_should_work<S>(conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut stream = conn.into_simple_query("SELECT 9 AS value").await?;
    assert_eq!(Some(9), stream.try_next().await?.unwrap().get("value"));
    assert!(stream.try_next().await?.is_none());
    Ok(())
}

#[test_on_runtimes]
async fn client_close_finishes_cleanly<S>(conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    conn.close().await?;
    Ok(())
}

#[test_on_runtimes]
async fn public_column_metadata_describes_selected_columns<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    conn.simple_query("CREATE TABLE #metadata_api (id INT NOT NULL, name NVARCHAR(20) NULL)")
        .await?
        .into_results()
        .await?;
    let columns = conn.column_metadata("#metadata_api", &["name"]).await?;
    assert_eq!(1, columns.len());
    assert_eq!("name", columns[0].col_name);
    Ok(())
}

struct PoolCheckout<S>(mssql::Client<S>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send;

impl<S> std::ops::Deref for PoolCheckout<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    type Target = mssql::Client<S>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<S> std::ops::DerefMut for PoolCheckout<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[test_on_runtimes]
async fn owned_row_stream_accepts_a_pool_checkout<S>(conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut stream = mssql::OwnedQueryStream::simple_query(
        PoolCheckout(conn),
        "SELECT 1 AS value UNION ALL SELECT 2",
    )
    .await?;

    assert_eq!(Some(1), stream.try_next().await?.unwrap().get("value"));
    assert_eq!(Some(2), stream.try_next().await?.unwrap().get("value"));
    assert!(stream.try_next().await?.is_none());

    Ok(())
}

#[test_on_runtimes]
async fn owned_parameterized_stream_accepts_a_pool_checkout<S>(conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut stream =
        mssql::OwnedQueryStream::query(PoolCheckout(conn), "SELECT @P1 AS value", &[&17i32])
            .await?;

    let shown = format!("{stream:?}");
    assert!(shown.contains("OwnedQueryStream"));
    assert!(shown.contains("has_owner"));
    assert_eq!(Some(17), stream.try_next().await?.unwrap().get("value"));
    assert!(stream.try_next().await?.is_none());

    Ok(())
}

#[test_on_runtimes]
async fn dynamic_query_binding_strings<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let data = String::from("foo");
    let mut query =
        Query::new("SELECT @P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8, @P9, @P10, @P11, @P12");

    query.bind(&data);
    query.bind(Some(&data));
    query.bind(Option::<&String>::None);

    query.bind(data.as_str());
    query.bind(Some(data.as_str()));
    query.bind(Option::<&str>::None);

    query.bind("foo");
    query.bind(Some("foo"));
    query.bind(Option::<&'static str>::None);

    query.bind(String::from("foo"));
    query.bind(Some(String::from("foo")));
    query.bind(Option::<String>::None);

    let mut stream = query.query(&mut conn).await?.into_row_stream();

    let row = stream.try_next().await?.unwrap();

    assert_eq!(Some("foo"), row.get(0));
    assert_eq!(Some("foo"), row.get(1));
    assert_eq!(Option::<&str>::None, row.get(2));

    assert_eq!(Some("foo"), row.get(3));
    assert_eq!(Some("foo"), row.get(4));
    assert_eq!(Option::<&str>::None, row.get(5));

    assert_eq!(Some("foo"), row.get(6));
    assert_eq!(Some("foo"), row.get(7));
    assert_eq!(Option::<&str>::None, row.get(8));

    assert_eq!(Some("foo"), row.get(9));
    assert_eq!(Some("foo"), row.get(10));
    assert_eq!(Option::<&str>::None, row.get(11));

    Ok(())
}

#[test_on_runtimes]
async fn dynamic_query_binding_bytes<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let data = vec![1u8, 6u8, 2u8, 0u8];
    let mut query = Query::new("SELECT @P1, @P2, @P3, @P4, @P5, @P6");

    query.bind(&data);
    query.bind(Option::<&Vec<u8>>::None);
    query.bind(data.as_slice());
    query.bind(Option::<&[u8]>::None);
    query.bind(data.clone());
    query.bind(Option::<Vec<u8>>::None);

    let mut stream = query.query(&mut conn).await?.into_row_stream();

    let row = stream.try_next().await?.unwrap();

    assert_eq!(Some(data.as_slice()), row.get(0));
    assert_eq!(Option::<&[u8]>::None, row.get(1));
    assert_eq!(Some(data.as_slice()), row.get(2));
    assert_eq!(Option::<&[u8]>::None, row.get(3));
    assert_eq!(Some(data.as_slice()), row.get(4));
    assert_eq!(Option::<&[u8]>::None, row.get(5));

    Ok(())
}

#[test_on_runtimes]
async fn dynamic_query_binding_xml<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let data = XmlData::new("<foo>lol</foo>");
    let mut query = Query::new("SELECT @P1, @P2, @P3, @P4");

    query.bind(&data);
    query.bind(data.clone());
    query.bind(Option::<&XmlData>::None);
    query.bind(Option::<XmlData>::None);

    let mut stream = query.query(&mut conn).await?.into_row_stream();

    let row = stream.try_next().await?.unwrap();

    assert_eq!(Some(&data), row.get(0));
    assert_eq!(Some(&data), row.get(1));
    assert_eq!(Option::<&XmlData>::None, row.get(2));
    assert_eq!(Option::<&XmlData>::None, row.get(3));

    Ok(())
}

#[test_on_runtimes]
async fn dynamic_query_binding_guid<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let data = Uuid::new_v4();
    let mut query = Query::new("SELECT @P1, @P2, @P3, @P4");

    query.bind(data);
    query.bind(data);
    query.bind(Option::<&Uuid>::None);
    query.bind(Option::<Uuid>::None);

    let mut stream = query.query(&mut conn).await?.into_row_stream();

    let row = stream.try_next().await?.unwrap();

    assert_eq!(Some(data), row.get(0));
    assert_eq!(Some(data), row.get(1));
    assert_eq!(Option::<Uuid>::None, row.get(2));
    assert_eq!(Option::<Uuid>::None, row.get(3));

    Ok(())
}

#[test_on_runtimes]
async fn dynamic_query_binding_numbers<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut query =
        Query::new("SELECT @P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8, @P9, @P10, @P11, @P12");

    query.bind(1u8);
    query.bind(1i16);
    query.bind(1i32);
    query.bind(1i64);
    query.bind(std::f32::consts::PI);
    query.bind(std::f64::consts::PI);

    query.bind(Option::<u8>::None);
    query.bind(Option::<i16>::None);
    query.bind(Option::<i32>::None);
    query.bind(Option::<i64>::None);
    query.bind(Option::<f32>::None);
    query.bind(Option::<f64>::None);

    let mut stream = query.query(&mut conn).await?.into_row_stream();

    let row = stream.try_next().await?.unwrap();

    assert_eq!(Some(1u8), row.get(0));
    assert_eq!(Some(1i16), row.get(1));
    assert_eq!(Some(1i32), row.get(2));
    assert_eq!(Some(1i64), row.get(3));
    assert_eq!(Some(std::f32::consts::PI), row.get(4));
    assert_eq!(Some(std::f64::consts::PI), row.get(5));

    assert_eq!(Option::<u8>::None, row.get(6));
    assert_eq!(Option::<i16>::None, row.get(7));
    assert_eq!(Option::<i32>::None, row.get(8));
    assert_eq!(Option::<i64>::None, row.get(9));
    assert_eq!(Option::<f32>::None, row.get(10));
    assert_eq!(Option::<f64>::None, row.get(11));

    Ok(())
}

#[test_on_runtimes]
async fn dynamic_query_binding_boolean<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut query = Query::new("SELECT @P1, @P2");

    query.bind(true);
    query.bind(Option::<bool>::None);

    let mut stream = query.query(&mut conn).await?.into_row_stream();

    let row = stream.try_next().await?.unwrap();

    assert_eq!(Some(true), row.get(0));
    assert_eq!(Option::<bool>::None, row.get(1));

    Ok(())
}

#[test_on_runtimes]
async fn new_execute_interface<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = random_table().await;

    conn.execute(
        format!("CREATE TABLE ##{} (m1 NVARCHAR(255) NOT NULL)", table),
        &[],
    )
    .await?;

    let data = String::from("foo");
    let mut query = Query::new(format!("INSERT INTO ##{} (m1) VALUES (@P1)", table));
    query.bind(&data);

    let res = query.execute(&mut conn).await?;
    assert_eq!(1, res.total()?);

    Ok(())
}

// Regression test for prisma/tiberius#400: a requested TDS packet size
// should still yield a working connection. Built manually (rather than via
// `#[test_on_runtimes]`'s connection-string-only setup) since
// `Config::packet_size` currently has no connection-string equivalent.
#[tokio::test]
async fn connect_with_custom_packet_size() -> Result<()> {
    use mssql::Config;
    use tokio_util::compat::TokioAsyncWriteCompatExt;

    let mut config = Config::from_ado_string(&CONN_STR)?;
    config.packet_size(8192).unwrap();

    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;

    let mut conn = mssql::Client::connect(config, tcp.compat_write()).await?;

    let row = conn
        .query("SELECT @P1", &[&-4i32])
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(-4i32), row.get(0));

    Ok(())
}

// `FOR BROWSE` makes the server send COLINFO and TABNAME tokens, which used
// to fail the whole query with "unhandled token type" / "invalid token type
// a4". They are now skipped by length.
#[test_on_runtimes]
async fn for_browse_query_skips_colinfo_and_tabname<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let table = format!("##{}", random_table().await);

    conn.simple_query(format!(
        "CREATE TABLE {} (id INT PRIMARY KEY, v VARCHAR(10), ts ROWVERSION)",
        table
    ))
    .await?
    .into_results()
    .await?;
    conn.simple_query(format!(
        "INSERT INTO {} (id, v) VALUES (1, 'a'), (2, 'b')",
        table
    ))
    .await?
    .into_results()
    .await?;

    let rows = conn
        .simple_query(format!(
            "SELECT id, v FROM {} ORDER BY id FOR BROWSE",
            table
        ))
        .await?
        .into_first_result()
        .await?;

    assert_eq!(2, rows.len());
    assert_eq!(Some("b"), rows[1].get::<&str, _>(1));

    // The connection is still usable afterwards.
    let row = conn
        .query("SELECT 1", &[])
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(1i32), row.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn sql_variant_text_and_binary_widths<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .simple_query(
            "SELECT CAST(CAST('a' AS char(2)) AS sql_variant), \
                    CAST(CAST('ab' AS varchar(2)) AS sql_variant), \
                    CAST(CAST(N'é' AS nchar(2)) AS sql_variant), \
                    CAST(CAST(N'😀' AS nvarchar(2)) AS sql_variant), \
                    CAST(CAST(0x01 AS binary(2)) AS sql_variant), \
                    CAST(CAST(0x00FF AS varbinary(2)) AS sql_variant), \
                    CAST('' AS sql_variant), CAST(N'' AS sql_variant), \
                    CAST(0x AS sql_variant), 42",
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    for (i, expected) in [(0, "a "), (1, "ab"), (2, "é "), (3, "😀"), (6, ""), (7, "")] {
        assert_eq!(row.try_get::<&str, _>(i)?, Some(expected));
    }
    for (i, expected) in [(4, &[1, 0][..]), (5, &[0, 255][..]), (8, &[][..])] {
        assert_eq!(row.try_get::<&[u8], _>(i)?, Some(expected));
    }
    assert_eq!(row.try_get::<i32, _>(9)?, Some(42));
    Ok(())
}

// sql_variant columns used to fail the whole query with "unsupported column
// type: SSVariant", even for `SERVERPROPERTY(..)`. Ported from upstream
// Tiberius (ee4450b). Needs tds73 for the date/datetime2 base types.
#[cfg(feature = "tds73")]
#[test_on_runtimes]
async fn read_sql_variant_of_every_base_type<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let row = conn
        .simple_query(
            "SELECT CAST(CAST(42 AS INT) AS sql_variant), \
                    CAST(CAST(7 AS TINYINT) AS sql_variant), \
                    CAST(CAST(-3 AS SMALLINT) AS sql_variant), \
                    CAST(CAST(9000000000 AS BIGINT) AS sql_variant), \
                    CAST(CAST(1 AS BIT) AS sql_variant), \
                    CAST(CAST(1.5 AS FLOAT) AS sql_variant), \
                    CAST(CAST(123.45 AS DECIMAL(10,2)) AS sql_variant), \
                    CAST(N'héllo' AS sql_variant), \
                    CAST('plain' AS sql_variant), \
                    CAST(0xDEADBEEF AS sql_variant), \
                    CAST(CAST('6F9619FF-8B86-D011-B42D-00C04FC964FF' AS UNIQUEIDENTIFIER) AS sql_variant), \
                    CAST(CAST('2020-04-20' AS DATE) AS sql_variant), \
                    CAST(CAST('2020-04-20T16:20:00.1234567' AS DATETIME2(7)) AS sql_variant), \
                    CAST(NULL AS sql_variant), \
                    SERVERPROPERTY('ProductVersion'), \
                    CAST(CAST(12.34 AS MONEY) AS sql_variant)",
        )
        .await?
        .into_row()
        .await?
        .unwrap();

    assert_eq!(Some(42i32), row.get(0));
    assert_eq!(Some(7u8), row.get(1));
    assert_eq!(Some(-3i16), row.get(2));
    assert_eq!(Some(9_000_000_000i64), row.get(3));
    assert_eq!(Some(true), row.get(4));
    assert_eq!(Some(1.5f64), row.get(5));
    let n: Numeric = row.get(6).unwrap();
    assert_eq!((n.value(), n.scale()), (12345, 2));
    assert_eq!(Some("héllo"), row.get::<&str, _>(7));
    assert_eq!(Some("plain"), row.get::<&str, _>(8));
    assert_eq!(Some(&[0xDE, 0xAD, 0xBE, 0xEF][..]), row.get::<&[u8], _>(9));
    assert_eq!(
        Some(Uuid::parse_str("6F9619FF-8B86-D011-B42D-00C04FC964FF").unwrap()),
        row.get::<Uuid, _>(10)
    );
    assert!(matches!(
        row.cells().nth(11).unwrap().1,
        mssql::ColumnData::Date(Some(_))
    ));
    assert!(matches!(
        row.cells().nth(12).unwrap().1,
        mssql::ColumnData::DateTime2(Some(_))
    ));
    assert_eq!(None, row.get::<&str, _>(13));
    assert!(row.get::<&str, _>(14).unwrap().contains('.'));
    assert_eq!(Some(12.34f64), row.get(15));
    assert_eq!(mssql::ColumnType::SSVariant, row.columns()[0].column_type());

    Ok(())
}

// CLR UDT columns (geography, geometry, hierarchyid) used to fail the whole
// query with "unsupported column type: Udt". Their values now come back as
// the raw serialized bytes. Ported from upstream Tiberius (7c1075c).
#[test_on_runtimes]
async fn read_clr_udt_columns_as_binary<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let rows = async {
        conn.simple_query(
            "SELECT geography::Point(47.65, -122.34, 4326), \
                    geometry::STGeomFromText('POINT (3 4)', 0), \
                    hierarchyid::Parse('/1/2/'), \
                    CAST(NULL AS hierarchyid), \
                    CAST(geography::Point(47.65, -122.34, 4326) AS VARBINARY(MAX)), \
                    CAST(hierarchyid::Parse('/1/2/') AS VARBINARY(MAX))",
        )
        .await?
        .into_row()
        .await
    }
    .await;

    // Azure SQL Edge has no CLR, so it can't evaluate these types at all
    // (error 10347). The full SQL Server images in CI can.
    let row = match rows {
        Err(e) if e.code() == Some(10347) => {
            crate::skipped(format_args!("this server has no CLR ({e})"));
            return Ok(());
        }
        other => other?.unwrap(),
    };

    assert_eq!(mssql::ColumnType::Udt, row.columns()[0].column_type());
    let geography: &[u8] = row.get(0).unwrap();
    assert_eq!(Some(geography), row.get::<&[u8], _>(4));
    assert!(!row.get::<&[u8], _>(1).unwrap().is_empty());
    let hierarchy: &[u8] = row.get(2).unwrap();
    assert_eq!(Some(hierarchy), row.get::<&[u8], _>(5));
    assert_eq!(None, row.get::<&[u8], _>(3));

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "time"))]
#[test_on_runtimes]
async fn datetimeoffset_time_rejects_subminute_and_out_of_range_offsets<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use mssql::time::time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

    let dt = PrimitiveDateTime::new(
        Date::from_calendar_date(2026, Month::December, 7).unwrap(),
        Time::from_hms(12, 0, 0).unwrap(),
    );
    for (h, m, s) in [(1, 0, 30), (-1, 0, -30), (14, 1, 0), (-14, -1, 0)] {
        let bad = dt.assume_offset(UtcOffset::from_hms(h, m, s).unwrap());
        let err = conn.query("SELECT @P1", &[&bad]).await.unwrap_err();
        assert!(
            matches!(err, mssql::error::Error::Conversion(_)),
            "expected Conversion error for {h}:{m}:{s}, got {err:?}"
        );
    }

    for (h, expected_minutes) in [(14, 840i32), (-14, -840i32)] {
        let ok = dt.assume_offset(UtcOffset::from_hms(h, 0, 0).unwrap());
        let row = conn
            .query("SELECT @P1, DATEPART(TZOFFSET, @P1)", &[&ok])
            .await?
            .into_row()
            .await?
            .unwrap();
        let back: OffsetDateTime = row.get(0).unwrap();
        assert_eq!(back, ok);
        assert_eq!(row.get::<i32, _>(1), Some(expected_minutes));
    }

    Ok(())
}

#[cfg(all(feature = "tds73", feature = "jiff"))]
#[test_on_runtimes]
async fn datetimeoffset_jiff_rejects_subminute_and_out_of_range_offsets<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use jiff::{
        civil,
        tz::{Offset, TimeZone},
    };

    let dt = civil::date(2026, 12, 7).at(12, 0, 0, 0);
    let to_zoned = |secs| {
        let tz = TimeZone::fixed(Offset::from_seconds(secs).unwrap());
        tz.to_timestamp(dt).unwrap().to_zoned_datetime(tz)
    };
    for secs in [3_630, -3_630, 14 * 3600 + 60, -(14 * 3600 + 60)] {
        let bad = to_zoned(secs);
        let err = conn.query("SELECT @P1", &[&bad]).await.unwrap_err();
        assert!(
            matches!(err, mssql::error::Error::Conversion(_)),
            "expected Conversion error for {secs}s, got {err:?}"
        );
    }

    for (secs, expected_minutes) in [(14 * 3600, 840i32), (-14 * 3600, -840i32)] {
        let ok = to_zoned(secs);
        let row = conn
            .query("SELECT @P1, DATEPART(TZOFFSET, @P1)", &[&ok])
            .await?
            .into_row()
            .await?
            .unwrap();
        let back: jiff::ZonedDateTime = row.get(0).unwrap();
        assert_eq!(back.timestamp(), ok.timestamp());
        assert_eq!(back.offset(), ok.offset());
        assert_eq!(row.get::<i32, _>(1), Some(expected_minutes));
    }

    Ok(())
}

#[test_on_runtimes]
async fn nullable_legacy_datetime_widths<S>(mut conn: mssql::Client<S>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use mssql::ColumnData;

    let rows = conn
        .simple_query(
            "CREATE TABLE #dates (s smalldatetime NULL, d datetime NULL, marker int NOT NULL);
             INSERT INTO #dates VALUES (NULL, NULL, 1), ('20261207', '20261207', 2);
             SELECT s, d, marker FROM #dates ORDER BY marker",
        )
        .await?
        .into_first_result()
        .await?;
    assert_eq!(rows.len(), 2);
    for (row, marker) in rows.iter().zip([1, 2]) {
        assert_eq!(row.columns()[0].column_type(), ColumnType::Datetime4);
        assert_eq!(row.columns()[1].column_type(), ColumnType::Datetimen);
        assert_eq!(row.get::<i32, _>(2), Some(marker));
        let present = marker == 2;
        assert!(
            matches!(row.get::<ColumnData<'_>, _>(0), Some(ColumnData::SmallDateTime(v)) if v.is_some() == present)
        );
        assert!(
            matches!(row.get::<ColumnData<'_>, _>(1), Some(ColumnData::DateTime(v)) if v.is_some() == present)
        );
    }
    Ok(())
}

#[cfg(all(not(feature = "tds73"), feature = "time"))]
#[test_on_runtimes]
async fn legacy_time_round_trips_datetime_and_reads_smalldatetime<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use mssql::time::time::{Date, Month, PrimitiveDateTime, Time};

    let row = conn
        .simple_query(
            "SELECT CAST('2026-12-07T00:00:00.003' AS datetime), \
                    CAST('2026-12-07 01:02:00' AS smalldatetime), \
                    CAST(NULL AS smalldatetime)",
        )
        .await?
        .into_row()
        .await?
        .unwrap();

    let dt: PrimitiveDateTime = row.get(0).unwrap();
    let sdt: PrimitiveDateTime = row.get(1).unwrap();
    assert_eq!(
        sdt,
        PrimitiveDateTime::new(
            Date::from_calendar_date(2026, Month::December, 7).unwrap(),
            Time::from_hms(1, 2, 0).unwrap(),
        )
    );
    assert_eq!(None, row.get::<PrimitiveDateTime, _>(2));

    let back = conn
        .query("SELECT CONVERT(varchar(23), @P1, 126)", &[&dt])
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some("2026-12-07T00:00:00.003"), back.get(0));

    Ok(())
}

#[cfg(all(not(feature = "tds73"), feature = "jiff"))]
#[test_on_runtimes]
async fn legacy_jiff_round_trips_datetime_and_reads_smalldatetime<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    use jiff::civil;

    let row = conn
        .simple_query(
            "SELECT CAST('2026-12-07T00:00:00.003' AS datetime), \
                    CAST('2026-12-07 01:02:00' AS smalldatetime), \
                    CAST(NULL AS smalldatetime)",
        )
        .await?
        .into_row()
        .await?
        .unwrap();

    let dt: civil::DateTime = row.get(0).unwrap();
    let sdt: civil::DateTime = row.get(1).unwrap();
    assert_eq!(sdt, civil::date(2026, 12, 7).at(1, 2, 0, 0));
    assert_eq!(None, row.get::<civil::DateTime, _>(2));

    let back = conn
        .query("SELECT CONVERT(varchar(23), @P1, 126)", &[&dt])
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some("2026-12-07T00:00:00.003"), back.get(0));

    Ok(())
}

#[test_on_runtimes]
async fn query_parameter_limit_boundary_accepts_2098_and_rejects_2099_locally<S>(
    mut conn: mssql::Client<S>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let mut ok_query = Query::new(format!("SELECT @P{}", Query::MAX_PARAMETERS));
    ok_query.bind_iter(1..=2098i32);
    let row = ok_query.query(&mut conn).await?.into_row().await?.unwrap();
    assert_eq!(Some(2098i32), row.get(0));

    let mut over_query = Query::new("SELECT @P1");
    over_query.bind_iter(1..=2099i32);
    let err = over_query.query(&mut conn).await.unwrap_err();
    assert!(
        matches!(err, mssql::error::Error::Conversion(_)),
        "expected Conversion error, got {err:?}"
    );
    assert!(err.to_string().contains("2098"), "{err}");

    let mut exec_over = Query::new("SELECT @P1");
    exec_over.bind_iter(1..=2099i32);
    let err = exec_over.execute(&mut conn).await.unwrap_err();
    assert!(
        matches!(err, mssql::error::Error::Conversion(_)),
        "expected Conversion error, got {err:?}"
    );

    // Nothing was sent on the wire for either over-limit call, so the
    // connection remains usable.
    let row = conn
        .simple_query("SELECT 1")
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(1i32), row.get(0));

    Ok(())
}
