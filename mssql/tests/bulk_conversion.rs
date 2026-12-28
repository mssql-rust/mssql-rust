//! Bulk insert must store the value it was given, whatever the widths of the
//! value and the column (spec/bulk-insert-encoding). SQL Server doesn't reject
//! a value sent in the wrong width: it stores a different number and reports
//! success. So every test here reads the stored value back.

use mssql::{Client, ColumnData, Config, TokenRow};
use once_cell::sync::Lazy;
use std::env;
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| crate::LOCAL_SQL_LOGIN.to_owned())
});

async fn connect() -> mssql::Result<Client<Compat<TcpStream>>> {
    let config = Config::from_ado_string(&CONN_STR)?;
    let tcp = TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    Client::connect(config, tcp.compat_write()).await
}

/// Bulk-inserts `value` into a one-column table and returns what was stored,
/// converted to text by the server.
async fn stored(
    conn: &mut Client<Compat<TcpStream>>,
    column: &str,
    value: ColumnData<'static>,
) -> mssql::Result<Option<String>> {
    conn.simple_query(format!(
        "DROP TABLE IF EXISTS #conversion; CREATE TABLE #conversion (v {column})"
    ))
    .await?
    .into_results()
    .await?;

    let mut req = conn.bulk_insert("#conversion").await?;
    let mut row = TokenRow::new();
    row.push(value);
    req.send(row).await?;
    assert_eq!(1, req.finalize().await?.total()?);

    let row = conn
        .simple_query("SELECT CONVERT(varchar(60), v, 121) AS v FROM #conversion")
        .await?
        .into_row()
        .await?
        .unwrap();
    Ok(row.get::<&str, _>("v").map(str::to_owned))
}

/// Every integer variant that can hold `n`.
fn integers(n: i64) -> Vec<ColumnData<'static>> {
    let mut values = vec![ColumnData::I64(Some(n))];
    values.extend(i32::try_from(n).map(|n| ColumnData::I32(Some(n))));
    values.extend(i16::try_from(n).map(|n| ColumnData::I16(Some(n))));
    values.extend(u8::try_from(n).map(|n| ColumnData::U8(Some(n))));
    values
}

#[tokio::test]
async fn integers_keep_their_value_at_every_width() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let columns = [
        ("tinyint", 0, 255),
        ("smallint", i64::from(i16::MIN), i64::from(i16::MAX)),
        ("int", i64::from(i32::MIN), i64::from(i32::MAX)),
        ("bigint", i64::MIN, i64::MAX),
    ];

    for (ty, min, max) in columns {
        for null in ["NULL", "NOT NULL"] {
            let column = format!("{ty} {null}");
            let mut numbers = vec![min, max, 0, 1, 7];
            numbers.extend((min < 0).then_some(-7));
            for n in numbers {
                for value in integers(n) {
                    let shown = format!("{value:?} into {column}");
                    let got = stored(&mut conn, &column, value).await;
                    assert_eq!(got.expect(&shown), Some(n.to_string()), "{shown}");
                }
            }

            // One past each end is refused, and the connection stays usable.
            for n in [min.checked_sub(1), max.checked_add(1)]
                .into_iter()
                .flatten()
            {
                for value in integers(n) {
                    let shown = format!("{value:?} into {column}");
                    let err = stored(&mut conn, &column, value).await.expect_err(&shown);
                    assert!(
                        matches!(err, mssql::error::Error::BulkInput(_)),
                        "{shown}: {err:?}"
                    );
                }
            }
        }

        let got = stored(&mut conn, &format!("{ty} NULL"), ColumnData::I32(None)).await?;
        assert_eq!(got, None, "NULL into {ty}");
    }

    Ok(())
}

#[tokio::test]
async fn floats_keep_their_value_at_every_width() -> mssql::Result<()> {
    let mut conn = connect().await?;

    for null in ["NULL", "NOT NULL"] {
        for ty in ["real", "float"] {
            let column = format!("{ty} {null}");
            for value in [ColumnData::F32(Some(-1.5)), ColumnData::F64(Some(-1.5))] {
                let shown = format!("{value:?} into {column}");
                let got = stored(&mut conn, &column, value).await.expect(&shown);
                let got: f64 = got.unwrap().trim().parse().unwrap();
                assert_eq!(got, -1.5, "{shown}");
            }
            for value in [
                ColumnData::F32(Some(f32::NAN)),
                ColumnData::F64(Some(f64::INFINITY)),
            ] {
                let shown = format!("{value:?} into {column}");
                let err = stored(&mut conn, &column, value).await.expect_err(&shown);
                assert!(
                    matches!(err, mssql::error::Error::Conversion(_)),
                    "{shown}: {err:?}"
                );
            }
        }

        // 0.1f64 has no exact f32, so a real column can't hold it.
        let err = stored(
            &mut conn,
            &format!("real {null}"),
            ColumnData::F64(Some(0.1)),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, mssql::error::Error::BulkInput(_)), "{err:?}");
    }

    Ok(())
}

#[tokio::test]
async fn money_preserves_large_exact_fractions() -> mssql::Result<()> {
    let mut conn = connect().await?;
    for null in ["NULL", "NOT NULL"] {
        conn.simple_query(format!("CREATE TABLE #amount (v money {null})"))
            .await?
            .into_results()
            .await?;
        let mut load = conn.bulk_insert("#amount").await?;
        for value in [
            -1_099_511_627_776.062_5,
            0.00001,
            -549_755_813_888.062_5,
            549_755_813_888.062_5,
            1_099_511_627_776.062_5,
        ] {
            let mut row = TokenRow::new();
            row.push(ColumnData::F64(Some(value)));
            let result = load.send(row).await;
            if value == 0.00001 {
                assert!(
                    matches!(result, Err(mssql::error::Error::BulkInput(m)) if m.contains("money"))
                );
            } else {
                result?;
            }
        }
        assert_eq!(load.finalize().await?.total()?, 4);
        let rows = conn
            .simple_query("SELECT CAST(v AS decimal(19,4)) FROM #amount ORDER BY v")
            .await?
            .into_first_result()
            .await?;
        let scaled: Vec<_> = rows
            .iter()
            .map(|row| row.get::<mssql::numeric::Numeric, _>(0).unwrap().value())
            .collect();
        assert_eq!(
            scaled,
            [
                -10_995_116_277_760_625,
                -5_497_558_138_880_625,
                5_497_558_138_880_625,
                10_995_116_277_760_625
            ]
        );
        conn.simple_query("DROP TABLE #amount")
            .await?
            .into_results()
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn numeric_precision_is_checked_after_rescaling() -> mssql::Result<()> {
    let mut conn = connect().await?;
    for null in ["NULL", "NOT NULL"] {
        for scale in [0, 2] {
            let ty = if scale == 0 {
                "decimal(3,0)"
            } else {
                "decimal(5,2)"
            };
            conn.simple_query(format!("CREATE TABLE #precision (v {ty} {null})"))
                .await?
                .into_results()
                .await?;
            let mut load = conn.bulk_insert("#precision").await?;
            let limit: i128 = if scale == 0 { 999 } else { 99_999 };
            for (n, input_scale, valid) in [
                (-limit, scale, true),
                (1000, 0, false),
                (-1000, 0, false),
                (limit + 1, scale, false),
                (limit, scale, true),
            ] {
                let mut row = TokenRow::new();
                row.push(ColumnData::Numeric(Some(
                    mssql::numeric::Numeric::new_with_scale(n, input_scale),
                )));
                let result = load.send(row).await;
                if valid {
                    result?;
                } else {
                    assert!(
                        matches!(result, Err(mssql::error::Error::BulkInput(m)) if m.contains("precision"))
                    );
                }
            }
            assert_eq!(load.finalize().await?.total()?, 2);
            let rows = conn
                .simple_query("SELECT v FROM #precision ORDER BY v")
                .await?
                .into_first_result()
                .await?;
            let scaled: Vec<_> = rows
                .iter()
                .map(|row| row.get::<mssql::numeric::Numeric, _>(0).unwrap().value())
                .collect();
            assert_eq!(scaled, [-limit, limit]);
            conn.simple_query("DROP TABLE #precision")
                .await?
                .into_results()
                .await?;
        }
    }
    Ok(())
}

/// Both paths must reject each invalid row and then return every valid
/// row in order of columns b and d. The caller checks the actual stored values.
async fn bulk_and_tvp(
    columns: &str,
    valid: Vec<TokenRow<'static>>,
    invalid: Vec<TokenRow<'static>>,
) -> mssql::Result<[Vec<mssql::Row>; 2]> {
    use mssql::{error::Error, ProcParam};

    let mut conn = connect().await?;
    let suffix = uuid::Uuid::new_v4().simple();
    let ty = format!("dbo.numeric_type_{suffix}");
    let proc = format!("dbo.numeric_proc_{suffix}");
    conn.simple_query(format!("CREATE TABLE #numbers {columns}"))
        .await?
        .into_results()
        .await?;

    let mut bulk = conn.bulk_insert("#numbers").await?;
    for bad in &invalid {
        assert!(matches!(
            bulk.send(bad.clone()).await,
            Err(Error::BulkInput(_))
        ));
    }
    for good in &valid {
        bulk.send(good.clone()).await?;
    }
    assert_eq!(
        bulk.finalize().await?.total()?,
        u64::try_from(valid.len()).unwrap()
    );
    let stored = conn
        .simple_query("SELECT * FROM #numbers ORDER BY b, d")
        .await?
        .into_first_result()
        .await?;
    conn.simple_query(format!("CREATE TYPE {ty} AS TABLE {columns}"))
        .await?
        .into_results()
        .await?;
    let result = async {
        conn.simple_query(format!(
            "CREATE PROCEDURE {proc} (@t {ty} READONLY) AS SELECT * FROM @t ORDER BY b, d"
        ))
        .await?
        .into_results()
        .await?;
        let mut rejected = Vec::new();
        for bad in invalid {
            let params = [ProcParam::table("@t", ty.as_str(), vec![bad])];
            rejected.push(conn.call_procedure(proc.as_str(), &params).await.err());
        }
        let params = [ProcParam::table("@t", ty.as_str(), valid)];
        let tvp = conn
            .call_procedure(proc.as_str(), &params)
            .await?
            .into_first_result()
            .await?;
        Ok::<_, Error>((tvp, rejected))
    }
    .await;
    conn.simple_query(format!("DROP PROCEDURE IF EXISTS {proc}; DROP TYPE {ty}"))
        .await?
        .into_results()
        .await?;
    let (tvp, rejected) = result?;
    for err in rejected {
        assert!(matches!(err, Some(Error::BulkInput(_))), "{err:?}");
    }
    Ok([stored, tvp])
}

#[tokio::test]
async fn numeric_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    use mssql::numeric::Numeric;
    let columns = "(a decimal(38,38) NULL, b decimal(38,38) NOT NULL, \
                    c numeric(38,0) NULL, d numeric(38,0) NOT NULL)";
    let scales = [38, 38, 0, 0];
    let row = |coefficients: [i128; 4]| {
        let mut row = TokenRow::new();
        for (value, scale) in coefficients.into_iter().zip(scales) {
            row.push(ColumnData::Numeric(Some(Numeric::new_with_scale(
                value, scale,
            ))));
        }
        row
    };
    let limit = 10_i128.pow(38);
    let values = [1 - limit, -1, 0, 1, limit - 1];
    let valid = values.map(|value| row([value; 4]));
    let mut invalid = Vec::new();
    for i in 0..4 {
        for value in [-limit, limit] {
            let mut coefficients = [0; 4];
            coefficients[i] = value;
            invalid.push(row(coefficients));
        }
    }
    for rows in bulk_and_tvp(columns, valid.into(), invalid).await? {
        assert_eq!(rows.len(), values.len());
        for (result, expected) in rows.iter().zip(values) {
            for (i, scale) in scales.into_iter().enumerate() {
                let actual = result.get::<Numeric, _>(i).unwrap();
                assert_eq!((actual.value(), actual.scale()), (expected, scale));
            }
        }
    }
    Ok(())
}

/// Send the same input to nullable and required columns.
fn pair(a: ColumnData<'static>, b: ColumnData<'static>) -> TokenRow<'static> {
    let mut row = TokenRow::new();
    row.push(a.clone());
    row.push(a);
    row.push(b.clone());
    row.push(b);
    row
}

#[tokio::test]
async fn money_rounding_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    use mssql::numeric::Numeric;
    let columns = "(a money NULL, b money NOT NULL, c smallmoney NULL, d smallmoney NOT NULL)";
    // Scale 5 input, expected counts of ten-thousandths after rounding.
    let cases = [
        (
            -92_233_720_368_547_758_084_i128,
            -21_474_836_484_i128,
            i64::MIN,
            i32::MIN,
        ),
        (-15, -15, -2, -2),
        (-5, -5, -1, -1),
        (4, 4, 0, 0),
        (5, 5, 1, 1),
        (15, 15, 2, 2),
        (
            92_233_720_368_547_758_074,
            21_474_836_474,
            i64::MAX,
            i32::MAX,
        ),
    ];
    let number = |n| ColumnData::Numeric(Some(Numeric::new_with_scale(n, 5)));
    let valid = cases
        .iter()
        .map(|&(m, sm, ..)| pair(number(m), number(sm)))
        .collect();
    // Half a unit beyond the endpoint rounds out of range.
    let mut invalid = Vec::new();
    for (i, bound) in [i64::MAX, i64::MAX, i64::from(i32::MAX), i64::from(i32::MAX)]
        .into_iter()
        .enumerate()
    {
        for n in [i128::from(bound) * 10 + 5, -i128::from(bound) * 10 - 15] {
            let mut row = TokenRow::new();
            for j in 0..4 {
                row.push(number(if i == j { n } else { 0 }));
            }
            invalid.push(row);
        }
    }
    for rows in bulk_and_tvp(columns, valid, invalid).await? {
        assert_eq!(rows.len(), cases.len());
        for (result, (_, _, money, small)) in rows.iter().zip(cases) {
            for (i, expected) in [money, money, i64::from(small), i64::from(small)]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    result.get::<ColumnData<'_>, _>(i),
                    Some(ColumnData::Money(Some(expected)))
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn float_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    let columns = "(a real NULL, b real NOT NULL, c float NULL, d float NOT NULL)";
    let mut valid = Vec::new();
    let mut expected = Vec::new();
    for (real, wide) in [(f32::MIN, f64::MIN), (f32::MAX, f64::MAX)] {
        let single = ColumnData::F32(Some(real));
        let double = ColumnData::F64(Some(f64::from(real)));
        valid.push(pair(single.clone(), ColumnData::F64(Some(wide))));
        valid.push(pair(double, single));
        expected.push((real, wide));
        expected.push((real, f64::from(real)));
    }
    let mut invalid = Vec::new();
    for value in [f64::MIN, f64::MAX, 0.1] {
        for bad in [0, 1] {
            let mut row = TokenRow::new();
            for i in 0..4 {
                row.push(ColumnData::F64(Some(if i == bad { value } else { 0.0 })));
            }
            invalid.push(row);
        }
    }
    expected.sort_by(|a, b| a.1.total_cmp(&b.1));
    for rows in bulk_and_tvp(columns, valid, invalid).await? {
        assert_eq!(rows.len(), expected.len());
        for (row, &(real, wide)) in rows.iter().zip(&expected) {
            assert_eq!(row.get::<f32, _>(0), Some(real));
            assert_eq!(row.get::<f32, _>(1), Some(real));
            assert_eq!(row.get::<f64, _>(2), Some(wide));
            assert_eq!(row.get::<f64, _>(3), Some(wide));
        }
    }
    Ok(())
}

#[cfg(feature = "tds73")]
mod date_and_time {
    use super::*;
    use mssql::time::{Date, DateTime, DateTime2, DateTimeOffset, SmallDateTime, Time};

    /// 2024-02-29, as days since 0001-01-01 and since 1900-01-01.
    const LEAP_DAY: u32 = 738_944;
    const LEAP_DAY_1900: u16 = 45_349;

    #[cfg(any(feature = "time", feature = "jiff"))]
    #[tokio::test]
    async fn adapter_nanoseconds_round_once_in_bulk_and_tvp() -> mssql::Result<()> {
        use mssql::{ProcParam, ToSql};
        let mut conn = connect().await?;
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let ty = format!("dbo.time_type_{suffix}");
        let proc = format!("dbo.time_proc_{suffix}");
        let columns = "(a time(7) NULL, b time(7) NOT NULL, c time(6) NULL, d time(6) NOT NULL)";
        let select = "SELECT DATEPART(ns,a), DATEPART(ns,b), DATEPART(ns,c), DATEPART(ns,d)";
        for sql in [
            format!("CREATE TABLE #times {columns}"),
            format!("CREATE TYPE {ty} AS TABLE {columns}"),
            format!("CREATE PROCEDURE {proc} (@t {ty} READONLY) AS {select} FROM @t"),
        ] {
            conn.simple_query(sql).await?.into_results().await?;
        }
        let result = async {
            let mut results = Vec::new();
            for (ns, tick, micro) in [
                (49_u32, 0, 0),
                (50, 100, 0),
                (99, 100, 0),
                (100, 100, 0),
                (151, 200, 0),
                (499, 500, 0),
                (500, 500, 1000),
            ] {
                #[cfg(feature = "time")]
                let t = time::Time::from_hms_nano(0, 0, 0, ns).unwrap();
                #[cfg(feature = "jiff")]
                let j = jiff::civil::Time::new(0, 0, 0, i32::try_from(ns).unwrap()).unwrap();
                for value in [
                    #[cfg(feature = "time")]
                    t.to_sql(),
                    #[cfg(feature = "jiff")]
                    j.to_sql(),
                ] {
                    let row = || {
                        let mut row = TokenRow::new();
                        for _ in 0..4 {
                            row.push(value.clone());
                        }
                        row
                    };
                    let mut bulk = conn.bulk_insert("#times").await?;
                    bulk.send(row()).await?;
                    assert_eq!(bulk.finalize().await?.total()?, 1);
                    let stored = conn
                        .simple_query(format!("{select} FROM #times; DELETE FROM #times"))
                        .await?
                        .into_row()
                        .await?
                        .unwrap();
                    let params = [ProcParam::table("@t", ty.as_str(), vec![row()])];
                    let tvp = conn
                        .call_procedure(proc.as_str(), &params)
                        .await?
                        .into_row()
                        .await?
                        .unwrap();
                    for actual in [stored, tvp] {
                        for (i, expected) in [tick, tick, micro, micro].into_iter().enumerate() {
                            results.push((ns, i, actual.get::<i32, _>(i), expected));
                        }
                    }
                }
            }
            Ok::<_, mssql::error::Error>(results)
        }
        .await;
        conn.simple_query(format!("DROP PROCEDURE {proc}; DROP TYPE {ty}"))
            .await?
            .into_results()
            .await?;
        for (ns, i, actual, expected) in result? {
            assert_eq!(actual, Some(expected), "{ns} ns, column {i}");
        }
        Ok(())
    }

    fn at(hms: (u64, u64, u64), fraction: u64) -> Time {
        let (h, m, s) = hms;
        Time::new((h * 3600 + m * 60 + s) * 10_000_000 + fraction, 7)
    }

    /// The server's own conversion of the same instant, for comparison.
    async fn converted(
        conn: &mut Client<Compat<TcpStream>>,
        literal: &str,
        from: &str,
        to: &str,
    ) -> mssql::Result<Option<String>> {
        let sql = format!(
            "SELECT CONVERT(varchar(60), CAST(CAST('{literal}' AS {from}) AS {to}), 121) AS v"
        );
        let row = conn.simple_query(sql).await?.into_row().await?.unwrap();
        Ok(row.get::<&str, _>("v").map(str::to_owned))
    }

    #[tokio::test]
    async fn datetimeoffset_checks_local_day_at_both_ends() -> mssql::Result<()> {
        let mut conn = connect().await?;
        for null in ["NULL", "NOT NULL"] {
            conn.simple_query(format!("CREATE TABLE #limits (v datetimeoffset(0) {null})"))
                .await?
                .into_results()
                .await?;
            let mut load = conn.bulk_insert("#limits").await?;
            for (day, ticks, offset, ok) in [
                (0, 36000, -60, true),
                (0, 35999, -60, false),
                (3652058, 827995, 60, false),
                (3652058, 827994, 60, true),
            ] {
                let dt = DateTime2::new(Date::new(day), Time::new(ticks, 1));
                let mut row = TokenRow::new();
                row.push(ColumnData::DateTimeOffset(Some(DateTimeOffset::new(
                    dt, offset,
                ))));
                let result = load.send(row).await;
                if ok {
                    result?;
                } else {
                    assert!(
                        matches!(result, Err(mssql::error::Error::BulkInput(m)) if m.contains("datetimeoffset"))
                    );
                }
            }
            assert_eq!(load.finalize().await?.total()?, 2);
            let rows = conn
                .simple_query("SELECT CONVERT(varchar(40),v,121) FROM #limits ORDER BY v")
                .await?
                .into_first_result()
                .await?;
            assert_eq!(
                rows[0].get::<&str, _>(0),
                Some("0001-01-01 00:00:00 -01:00")
            );
            assert_eq!(
                rows[1].get::<&str, _>(0),
                Some("9999-12-31 23:59:59 +01:00")
            );
            conn.simple_query("DROP TABLE #limits")
                .await?
                .into_results()
                .await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn datetime2_rounds_as_the_server_does() -> mssql::Result<()> {
        let mut conn = connect().await?;
        let times = [
            ((0, 0, 0), 0),
            ((0, 0, 0), 30_000),
            ((0, 0, 0), 9_999_999),
            ((12, 34, 29), 9_979_999),
            ((12, 34, 29), 9_990_000),
            ((12, 34, 30), 0),
            ((12, 34, 56), 7_654_321),
            ((23, 59, 29), 9_999_999),
            ((23, 59, 59), 9_999_999),
        ];
        let types = [
            "datetime",
            "smalldatetime",
            "datetime2(0)",
            "datetime2(3)",
            "datetime2(7)",
        ];

        for ((h, m, s), fraction) in times {
            let literal = format!("2024-02-29T{h:02}:{m:02}:{s:02}.{fraction:07}");
            let value = DateTime2::new(Date::new(LEAP_DAY), at((h, m, s), fraction));
            for ty in types {
                let expected = converted(&mut conn, &literal, "datetime2(7)", ty).await?;
                for null in ["NULL", "NOT NULL"] {
                    let column = format!("{ty} {null}");
                    let got = stored(&mut conn, &column, ColumnData::DateTime2(Some(value)))
                        .await
                        .unwrap_or_else(|e| panic!("{literal} into {column}: {e:?}"));
                    assert_eq!(got, expected, "{literal} into {column}");
                }
            }

            let value = DateTimeOffset::new(value, 0);
            let expected = converted(
                &mut conn,
                &format!("{literal}+00:00"),
                "datetimeoffset(7)",
                "datetimeoffset(2)",
            )
            .await?;
            let got = stored(
                &mut conn,
                "datetimeoffset(2) NULL",
                ColumnData::DateTimeOffset(Some(value)),
            )
            .await?;
            assert_eq!(got, expected, "{literal} into datetimeoffset(2)");
        }

        Ok(())
    }

    #[tokio::test]
    async fn time_rounds_and_refuses_to_pass_midnight() -> mssql::Result<()> {
        let mut conn = connect().await?;

        let value = ColumnData::Time(Some(at((0, 0, 0), 9_999_999)));
        let got = stored(&mut conn, "time(0) NULL", value).await?;
        assert_eq!(got.as_deref(), Some("00:00:01"));

        let value = ColumnData::Time(Some(at((23, 59, 59), 9_999_999)));
        let err = stored(&mut conn, "time(0) NULL", value).await.unwrap_err();
        assert!(matches!(err, mssql::error::Error::BulkInput(_)), "{err:?}");

        Ok(())
    }

    #[tokio::test]
    async fn legacy_types_go_into_either_legacy_column() -> mssql::Result<()> {
        let mut conn = connect().await?;
        let small = SmallDateTime::new(LEAP_DAY_1900, 23 * 60 + 59);
        let ticks = |h: u32, m: u32, s: u32| ((h * 60 + m) * 60 + s) * 300;

        for null in ["NULL", "NOT NULL"] {
            let cases = [
                (
                    "datetime",
                    ColumnData::SmallDateTime(Some(small)),
                    "2024-02-29 23:59:00.000",
                ),
                (
                    "smalldatetime",
                    ColumnData::SmallDateTime(Some(small)),
                    "2024-02-29 23:59:00.000",
                ),
                (
                    "datetime",
                    ColumnData::DateTime(Some(DateTime::new(
                        LEAP_DAY_1900.into(),
                        ticks(12, 34, 29) + 299,
                    ))),
                    "2024-02-29 12:34:29.997",
                ),
                (
                    "smalldatetime",
                    ColumnData::DateTime(Some(DateTime::new(
                        LEAP_DAY_1900.into(),
                        ticks(12, 34, 29) + 299,
                    ))),
                    "2024-02-29 12:34:00.000",
                ),
                (
                    "smalldatetime",
                    ColumnData::DateTime(Some(DateTime::new(
                        LEAP_DAY_1900.into(),
                        ticks(23, 59, 30),
                    ))),
                    "2024-03-01 00:00:00.000",
                ),
            ];
            for (ty, value, expected) in cases {
                let column = format!("{ty} {null}");
                let shown = format!("{value:?} into {column}");
                let got = stored(&mut conn, &column, value).await;
                // Style 121 omits the fraction for smalldatetime.
                let got = got.expect(&shown).unwrap();
                assert!(
                    expected.starts_with(got.as_str()) && got.len() >= 16,
                    "{shown}: {got}"
                );
            }
        }

        Ok(())
    }
}
