//! `Client::simple_batch`: everything a batch sends back, in order.
//! Upstream Tiberius #468.

use futures_util::TryStreamExt;
use mssql::{BatchItem, Config};
use once_cell::sync::Lazy;
use std::env;
use tokio_util::compat::TokioAsyncWriteCompatExt;
use uuid::Uuid;

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| crate::LOCAL_SQL_LOGIN.to_owned())
});

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

async fn connect() -> mssql::Result<Client> {
    let config = Config::from_ado_string(&CONN_STR)?;
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    mssql::Client::connect(config, tcp.compat_write()).await
}

/// Each item as a short string, so a whole batch can be compared at once.
fn describe(item: &BatchItem) -> String {
    match item {
        BatchItem::Metadata(meta) => format!(
            "meta {}",
            meta.columns()
                .iter()
                .map(|c| c.name())
                .collect::<Vec<_>>()
                .join(",")
        ),
        BatchItem::Row(row) => format!("row {:?}", row.get::<i32, _>(0)),
        BatchItem::Done(done) => {
            let mut s = format!("done {:?}", done.rows());
            if done.is_error() {
                s.push_str(" error");
            }
            if done.has_more() {
                s.push_str(" more");
            }
            s
        }
        BatchItem::Info(info) => format!("info {}", info.message()),
        BatchItem::Error(error) => format!("error {}", error.code()),
        other => format!("{other:?}"),
    }
}

async fn run(conn: &mut Client, sql: &str) -> mssql::Result<Vec<String>> {
    let items: Vec<BatchItem> = conn.simple_batch(sql).await?.try_collect().await?;
    Ok(items.iter().map(describe).collect())
}

/// The connection still works after the batch.
async fn still_usable(conn: &mut Client) -> mssql::Result<()> {
    let row = conn
        .simple_query("SELECT 7")
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(Some(7), row.get::<i32, _>(0));
    Ok(())
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Messages, counts, rows and a mid-batch error come back in server order.
/// The divide by zero does not stop the batch.
#[tokio::test]
async fn items_arrive_in_server_order() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let out = run(
        &mut conn,
        "CREATE TABLE #b (id int); PRINT 'start'; INSERT INTO #b VALUES (1), (2); \
         SELECT id FROM #b ORDER BY id; SELECT 1 / 0; RAISERROR('warn', 10, 1); \
         UPDATE #b SET id = id + 10",
    )
    .await?;
    assert_eq!(
        out,
        strings(&[
            "done None more",       // CREATE TABLE
            "info start",           //
            "done None more",       // PRINT
            "done Some(2) more",    // INSERT
            "meta id",              //
            "row Some(1)",          //
            "row Some(2)",          //
            "done Some(2) more",    // SELECT
            "meta ",                //
            "error 8134",           // divide by zero
            "done None error more", //
            "info warn",            //
            "done None more",       // RAISERROR, severity 10
            "done Some(2)",         // UPDATE
        ])
    );
    still_usable(&mut conn).await
}

/// A conversion error aborts the batch: nothing after it runs.
#[tokio::test]
async fn a_batch_aborting_error_ends_the_batch() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let out = run(&mut conn, "SELECT CAST('x' AS int); PRINT 'after'").await?;
    assert_eq!(out, strings(&["meta ", "error 245", "done None error"]));
    still_usable(&mut conn).await
}

#[tokio::test]
async fn nocount_reports_no_counts() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let out = run(
        &mut conn,
        "SET NOCOUNT ON; CREATE TABLE #n (id int); INSERT INTO #n VALUES (1); SELECT id FROM #n",
    )
    .await?;
    assert_eq!(
        out,
        strings(&[
            "done None more",
            "done None more",
            "done None more",
            "meta id",
            "row Some(1)",
            "done None",
        ])
    );
    still_usable(&mut conn).await
}

/// Each statement inside a procedure is counted once (DONEINPROC). The
/// procedure's own DONEPROC, which sums them up, is not reported.
#[tokio::test]
async fn a_procedure_counts_each_statement_once() -> mssql::Result<()> {
    let mut conn = connect().await?;
    run(&mut conn, "CREATE TABLE #p_t (id int)").await?;
    run(
        &mut conn,
        "CREATE PROCEDURE #p AS BEGIN INSERT INTO #p_t VALUES (1), (2); \
         PRINT 'in proc'; UPDATE #p_t SET id = id; END",
    )
    .await?;
    let out = run(&mut conn, "EXEC #p; SELECT COUNT(*) FROM #p_t").await?;
    assert_eq!(
        out,
        strings(&[
            "done Some(2) more", // INSERT in the procedure
            "info in proc",      //
            "done None more",    // PRINT
            "done Some(2) more", // UPDATE
            "meta ",             //
            "row Some(2)",       //
            "done Some(1)",      // SELECT
        ])
    );
    still_usable(&mut conn).await
}

/// Triggers can't be created on temp tables, so this uses a real table and
/// drops it afterwards, whether or not the assertion passes.
#[tokio::test]
async fn a_triggers_message_comes_before_the_statements_count() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let table = format!("bt_{}", Uuid::new_v4().simple());
    run(&mut conn, &format!("CREATE TABLE [{table}] (id int)")).await?;
    let out = async {
        run(
            &mut conn,
            &format!("CREATE TRIGGER [{table}_tr] ON [{table}] AFTER INSERT AS PRINT 'fired'"),
        )
        .await?;
        run(&mut conn, &format!("INSERT INTO [{table}] VALUES (1)")).await
    }
    .await;
    run(&mut conn, &format!("DROP TABLE [{table}]")).await?;
    assert_eq!(
        out?,
        strings(&["info fired", "done None more", "done Some(1)"])
    );
    still_usable(&mut conn).await
}

/// Dropping the stream part-way leaves the rest of the batch unread. The
/// next request cancels it (Attention) and drains the reply first.
#[tokio::test]
async fn dropping_the_stream_part_way_leaves_the_connection_usable() -> mssql::Result<()> {
    let mut conn = connect().await?;
    {
        let mut batch = conn
            .simple_batch(
                "PRINT 'first'; SELECT TOP 200000 a.object_id \
                 FROM sys.all_objects a CROSS JOIN sys.all_objects b",
            )
            .await?;
        let first = batch.try_next().await?.expect("an item");
        assert_eq!(describe(&first), "info first");
    }
    assert!(!conn.is_broken());
    still_usable(&mut conn).await
}

/// A server error isn't an `Err`: the stream ends normally after the error
/// item, and no second copy of the error follows.
#[tokio::test]
async fn a_server_error_is_an_item_not_an_err() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let mut batch = conn.simple_batch("RAISERROR('boom', 16, 1)").await?;
    let mut errors = 0;
    while let Some(item) = batch.try_next().await? {
        if let BatchItem::Error(error) = item {
            assert_eq!(error.message(), "boom");
            assert_eq!(error.class(), 16);
            errors += 1;
        }
    }
    assert_eq!(errors, 1);
    drop(batch);
    still_usable(&mut conn).await
}

/// Upstream Tiberius #485: SQL Server cuts long ERROR and PRINT (INFO)
/// messages at a fixed UTF-16 code-unit boundary, which can split a surrogate
/// pair. The error code and rows after PRINT must not be lost.
/// A failed DONE with no ERROR token before it is an error. Errors the server
/// handled itself, and messages that aren't errors, must still succeed.
#[tokio::test]
async fn errors_handled_by_the_server_do_not_fail_the_statement() -> mssql::Result<()> {
    let mut conn = connect().await?;

    conn.simple_query("CREATE PROCEDURE #raise AS SELECT 1/0;")
        .await?
        .into_results()
        .await?;
    for sql in [
        "BEGIN TRY SELECT 1/0; END TRY BEGIN CATCH END CATCH",
        "BEGIN TRY RAISERROR('boom', 16, 1); END TRY BEGIN CATCH SELECT 1; END CATCH",
        "BEGIN TRY EXEC #raise; END TRY BEGIN CATCH END CATCH",
        "BEGIN TRY THROW 50000, 'boom', 1; END TRY BEGIN CATCH END CATCH; SELECT 1",
        "RAISERROR('note', 10, 1)",
    ] {
        conn.simple_query(sql).await?.into_results().await?;
        conn.execute(sql, &[]).await?;
    }

    // One that nobody handled still arrives as the server's error.
    let err = conn.execute("EXEC #raise", &[]).await.unwrap_err();
    assert!(matches!(err, mssql::error::Error::Server(_)), "{err:?}");

    still_usable(&mut conn).await
}

#[tokio::test]
async fn truncated_surrogate_pair_in_error_and_print_messages() -> mssql::Result<()> {
    let mut conn = connect().await?;

    // Error 245 with message truncated inside a surrogate pair.
    let err = conn
        .simple_query(
            "DECLARE @s nvarchar(4000) = N'a' + REPLICATE(N'😀', 1999); SELECT CAST(@s AS int);",
        )
        .await?
        .into_results()
        .await
        .unwrap_err();
    match err {
        mssql::error::Error::Server(token) => {
            assert_eq!(token.code(), 245, "{token:?}");
            assert!(token.message().contains('\u{FFFD}'), "{token:?}");
        }
        other => panic!("expected Error::Server(245), got {other:?}"),
    }

    // PRINT truncated inside a surrogate pair must not drop the rows after it.
    let rows = conn
        .simple_query(
            "DECLARE @s nvarchar(max) = N'a' + REPLICATE(CAST(N'😀' AS nvarchar(max)), 3000); \
             PRINT @s; \
             SELECT 1 AS after_print;",
        )
        .await?
        .into_first_result()
        .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].try_get::<i32, _>("after_print")?, Some(1));

    still_usable(&mut conn).await
}
