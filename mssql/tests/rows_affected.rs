//! `ExecuteResult::rows_affected` lists only statements that reported a row
//! count (DONE_COUNT). Upstream Tiberius issue #160: a trigger's PRINT added
//! a bogus extra entry.

use mssql::Config;
use once_cell::sync::Lazy;
use std::env;
use tokio_util::compat::TokioAsyncWriteCompatExt;
use uuid::Uuid;

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| {
        "server=tcp:localhost,1433;user=SA;password=<YourStrong@Passw0rd>;IntegratedSecurity=true;TrustServerCertificate=true".to_owned()
    })
});

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

async fn connect() -> mssql::Result<Client> {
    let config = Config::from_ado_string(&CONN_STR)?;
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    mssql::Client::connect(config, tcp.compat_write()).await
}

async fn run(conn: &mut Client, sql: &str) -> mssql::Result<()> {
    conn.simple_query(sql).await?.into_results().await?;
    Ok(())
}

/// Triggers can't be created on temp tables, so this uses a real table and
/// drops it afterwards, whether or not the assertions pass.
#[tokio::test]
async fn trigger_print_adds_no_rows_affected_entry() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let table = format!("ra_{}", Uuid::new_v4().simple());
    run(&mut conn, &format!("CREATE TABLE [{table}] (id int)")).await?;

    let outcome = async {
        run(
            &mut conn,
            &format!("CREATE TRIGGER [{table}_tr] ON [{table}] AFTER INSERT AS PRINT 'inserted'"),
        )
        .await?;
        let printing = conn
            .execute(format!("INSERT INTO [{table}] (id) VALUES (@P1)"), &[&1i32])
            .await?;
        assert_eq!(&[1], printing.rows_affected(), "PRINT in a trigger");

        // A trigger that changes rows without NOCOUNT reports its own count;
        // with NOCOUNT it doesn't.
        run(
            &mut conn,
            &format!(
                "ALTER TRIGGER [{table}_tr] ON [{table}] AFTER INSERT AS \
                 BEGIN SET NOCOUNT ON; UPDATE [{table}] SET id = id; END"
            ),
        )
        .await?;
        let quiet = conn
            .execute(format!("INSERT INTO [{table}] (id) VALUES (@P1)"), &[&2i32])
            .await?;
        assert_eq!(&[1], quiet.rows_affected(), "NOCOUNT trigger");

        // Statements without a count add no entry; a counted zero is kept.
        // (A variable assignment is counted by the server as one row,
        // verified live, so this batch has none.)
        let mixed = conn
            .execute(
                format!(
                    "DECLARE @x int; PRINT 'x'; IF 1 = 1 PRINT 'y'; \
                     DELETE FROM [{table}] WHERE id = -1; \
                     INSERT INTO [{table}] (id) VALUES (@P1), (@P2)"
                ),
                &[&3i32, &4i32],
            )
            .await?;
        assert_eq!(&[0, 2], mixed.rows_affected(), "mixed batch");
        mssql::Result::Ok(())
    }
    .await;

    run(&mut conn, &format!("DROP TABLE [{table}]")).await?;
    outcome
}
