//! `money` and `smallmoney` as `ColumnData::Money`: the exact scaled
//! integer, from upstream Tiberius #461 (redesigned, 4.0).

use futures_util::TryStreamExt;
use mssql::{numeric::Numeric, ColumnData, ColumnType, Config, ProcParam, QueryItem, TokenRow};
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

/// Each value as (SQL literal, scaled integer, exact text).
const MONEY: &[(&str, i64, &str)] = &[
    (
        "CAST(-922337203685477.5808 AS money)",
        i64::MIN,
        "-922337203685477.5808",
    ),
    (
        "CAST(922337203685477.5807 AS money)",
        i64::MAX,
        "922337203685477.5807",
    ),
    (
        "CAST(900719925474099.0001 AS money)",
        9_007_199_254_740_990_001,
        "900719925474099.0001",
    ),
    (
        "CAST(900719925474099.0002 AS money)",
        9_007_199_254_740_990_002,
        "900719925474099.0002",
    ),
    (
        "CAST(-214748.3648 AS smallmoney)",
        -2_147_483_648,
        "-214748.3648",
    ),
    (
        "CAST(214748.3647 AS smallmoney)",
        2_147_483_647,
        "214748.3647",
    ),
];

#[tokio::test]
async fn money_and_smallmoney_read_exactly_at_their_extremes() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let select = MONEY
        .iter()
        .map(|(sql, ..)| *sql)
        .collect::<Vec<_>>()
        .join(", ");
    let row = conn
        .simple_query(format!("SELECT {select}"))
        .await?
        .into_row()
        .await?
        .unwrap();
    for (i, (sql, scaled, text)) in MONEY.iter().enumerate() {
        assert_eq!(
            row.get::<ColumnData<'_>, _>(i),
            Some(ColumnData::Money(Some(*scaled))),
            "{sql}"
        );
        let exact: Numeric = row.get(i).unwrap();
        assert_eq!(exact.to_string(), *text, "{sql}");
        assert!(row.get::<f64, _>(i).is_some(), "{sql}");
    }
    // The pair f64 cannot tell apart.
    assert_eq!(row.get::<f64, _>(2), row.get::<f64, _>(3));
    assert_ne!(row.get::<Numeric, _>(2), row.get::<Numeric, _>(3));
    Ok(())
}

/// Mostly-NULL rows come back as NBCROW, where a NULL column has no bytes
/// on the wire and decodes to its column's placeholder.
#[tokio::test]
async fn nulls_in_nbc_rows_are_money_nulls() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let table = format!("##money_nbc_{}", Uuid::new_v4().simple());
    conn.simple_query(format!(
        "CREATE TABLE {table} (c1 money NULL, c2 smallmoney NULL, c3 money NULL, \
         c4 smallmoney NULL, c5 money NULL, c6 smallmoney NULL, c7 money NULL, \
         c8 smallmoney NULL); \
         INSERT INTO {table} (c3) VALUES (900719925474099.0001); \
         INSERT INTO {table} (c4) VALUES (-214748.3648)"
    ))
    .await?
    .into_results()
    .await?;

    let mut stream = conn
        .simple_query(format!("SELECT * FROM {table} ORDER BY c3 DESC"))
        .await?;
    let mut rows = Vec::new();
    while let Some(item) = stream.try_next().await? {
        if let QueryItem::Row(row) = item {
            rows.push(row);
        }
    }
    assert_eq!(rows.len(), 2);
    for (row, (set, scaled)) in rows
        .iter()
        .zip([(2, 9_007_199_254_740_990_001), (3, -2_147_483_648)])
    {
        for i in 0..8 {
            // Upstream #481: both types use MONEYN, even for NULLs.
            let ty = if i % 2 == 0 {
                ColumnType::Money
            } else {
                ColumnType::Money4
            };
            assert_eq!(row.columns()[i].column_type(), ty, "c{}", i + 1);
            let expected = if i == set {
                ColumnData::Money(Some(scaled))
            } else {
                ColumnData::Money(None)
            };
            assert_eq!(
                row.get::<ColumnData<'_>, _>(i),
                Some(expected),
                "c{}",
                i + 1
            );
            if i != set {
                assert_eq!(row.get::<f64, _>(i), None);
                assert_eq!(row.get::<Numeric, _>(i), None);
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn money_in_sql_variant_is_exact() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let row = conn
        .simple_query(
            "SELECT CAST(CAST(900719925474099.0001 AS money) AS sql_variant), \
             CAST(CAST(-214748.3648 AS smallmoney) AS sql_variant)",
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(
        row.get::<ColumnData<'_>, _>(0),
        Some(ColumnData::Money(Some(9_007_199_254_740_990_001)))
    );
    assert_eq!(
        row.get::<ColumnData<'_>, _>(1),
        Some(ColumnData::Money(Some(-2_147_483_648)))
    );
    Ok(())
}

#[tokio::test]
async fn a_money_parameter_is_sent_as_money() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let row = conn
        .query(
            "SELECT CONVERT(varchar(40), @P1, 2), \
             CAST(SQL_VARIANT_PROPERTY(@P1, 'BaseType') AS varchar(20)), \
             CAST(SQL_VARIANT_PROPERTY(@P2, 'BaseType') AS varchar(20)), @P2",
            &[
                &ColumnData::Money(Some(9_007_199_254_740_990_001)),
                &ColumnData::Money(None),
            ],
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(row.get::<&str, _>(0), Some("900719925474099.0001"));
    assert_eq!(row.get::<&str, _>(1), Some("money"));
    assert_eq!(
        row.get::<ColumnData<'_>, _>(3),
        Some(ColumnData::Money(None))
    );
    Ok(())
}

/// `CONVERT(varchar, money, 2)` shows all four decimal places (plain
/// `CAST` rounds to two).
///
/// Values read as `ColumnData` go straight back into bulk insert,
/// NOT NULL, nullable and `sql_variant` columns alike.
#[tokio::test]
async fn money_values_write_back_through_bulk_insert() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let table = format!("##money_bulk_{}", Uuid::new_v4().simple());
    conn.simple_query(format!(
        "CREATE TABLE {table} (id int NOT NULL, m money NOT NULL, \
         sm smallmoney NOT NULL, mn money NULL, smn smallmoney NULL, v sql_variant NULL)"
    ))
    .await?
    .into_results()
    .await?;

    let source = conn
        .simple_query(
            "SELECT CAST(922337203685477.5807 AS money), CAST(-214748.3648 AS smallmoney), \
             CAST(900719925474099.0001 AS money), CAST(NULL AS smallmoney), \
             CAST(CAST(-922337203685477.5808 AS money) AS sql_variant)",
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    let values: Vec<ColumnData<'static>> = source.into_iter().collect();
    assert!(values.iter().all(|v| matches!(v, ColumnData::Money(_))));

    let mut req = conn.bulk_insert(&table).await?;
    let mut row = TokenRow::new();
    row.push(ColumnData::I32(Some(1)));
    for value in values {
        row.push(value);
    }
    req.send(row).await?;
    // Out of range for smallmoney: an error, not a wrapped value.
    let mut bad = TokenRow::new();
    bad.push(ColumnData::I32(Some(2)));
    bad.push(ColumnData::Money(Some(0)));
    bad.push(ColumnData::Money(Some(i64::from(i32::MAX) + 1)));
    bad.push(ColumnData::Money(None));
    bad.push(ColumnData::Money(None));
    bad.push(ColumnData::Money(None));
    assert!(req.send(bad).await.is_err());
    assert_eq!(req.finalize().await?.total()?, 1);

    let row = conn
        .simple_query(format!(
            "SELECT CONVERT(varchar(40), m, 2), CONVERT(varchar(40), sm, 2), CONVERT(varchar(40), mn, 2), \
             smn, CONVERT(varchar(40), v, 2), \
             CAST(SQL_VARIANT_PROPERTY(v, 'BaseType') AS varchar(20)) FROM {table}"
        ))
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(row.get::<&str, _>(0), Some("922337203685477.5807"));
    assert_eq!(row.get::<&str, _>(1), Some("-214748.3648"));
    assert_eq!(row.get::<&str, _>(2), Some("900719925474099.0001"));
    assert_eq!(
        row.get::<ColumnData<'_>, _>(3),
        Some(ColumnData::Money(None))
    );
    assert_eq!(row.get::<&str, _>(4), Some("-922337203685477.5808"));
    assert_eq!(row.get::<&str, _>(5), Some("money"));
    Ok(())
}

#[tokio::test]
async fn money_values_write_back_through_a_table_valued_parameter() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let suffix = Uuid::new_v4().simple().to_string();
    let ty = format!("[dbo].[tvp money {suffix}]");
    let proc = format!("dbo.tvp_money_{suffix}");
    conn.simple_query(format!(
        "CREATE TYPE {ty} AS TABLE (m money, sm smallmoney NOT NULL, mn money)"
    ))
    .await?
    .into_results()
    .await?;
    conn.simple_query(format!(
        "CREATE PROCEDURE {proc} (@rows {ty} READONLY) AS \
         SELECT CONVERT(varchar(40), m, 2), CONVERT(varchar(40), sm, 2), mn FROM @rows"
    ))
    .await?
    .into_results()
    .await?;

    let result = async {
        let mut row = TokenRow::new();
        row.push(ColumnData::F64(Some(1_099_511_627_776.062_5)));
        row.push(ColumnData::Money(Some(0)));
        row.push(ColumnData::F64(Some(-1_099_511_627_776.062_5)));
        let stored = conn
            .call_procedure(
                proc.as_str(),
                &[ProcParam::table("@rows", ty.as_str(), vec![row])],
            )
            .await?
            .into_row()
            .await?
            .unwrap();
        assert_eq!(stored.get::<&str, _>(0), Some("1099511627776.0625"));
        assert_eq!(
            stored.get::<Numeric, _>(2),
            Some(Numeric::new_with_scale(-10_995_116_277_760_625, 4))
        );

        let mut row = TokenRow::new();
        row.push(ColumnData::Money(Some(9_007_199_254_740_990_001)));
        row.push(ColumnData::Money(Some(2_147_483_647)));
        row.push(ColumnData::Money(None));
        let row = conn
            .call_procedure(
                proc.as_str(),
                &[ProcParam::table("@rows", ty.as_str(), vec![row])],
            )
            .await?
            .into_row()
            .await?
            .unwrap();
        assert_eq!(row.get::<&str, _>(0), Some("900719925474099.0001"));
        assert_eq!(row.get::<&str, _>(1), Some("214748.3647"));
        assert_eq!(
            row.get::<ColumnData<'_>, _>(2),
            Some(ColumnData::Money(None))
        );
        Ok::<_, mssql::error::Error>(())
    }
    .await;

    conn.simple_query(format!("DROP PROCEDURE {proc}; DROP TYPE {ty}"))
        .await?
        .into_results()
        .await?;
    result
}
