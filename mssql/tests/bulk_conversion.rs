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
/// row in the specified order. The caller checks the actual stored values.
pub(super) async fn bulk_and_tvp(
    conn: &mut Client<Compat<TcpStream>>,
    columns: &str,
    order: &str,
    valid: Vec<TokenRow<'static>>,
    invalid: Vec<TokenRow<'static>>,
) -> mssql::Result<[Vec<mssql::Row>; 2]> {
    use mssql::{error::Error, ProcParam};

    // Non-finite floats fail parameter validation (#221) before the
    // destination column is considered. Keep checking the specific error.
    let rejected_as_expected = |row: &TokenRow<'_>, err: Option<&Error>| {
        let non_finite = row.iter().any(|value| match value {
            ColumnData::F32(Some(n)) => !n.is_finite(),
            ColumnData::F64(Some(n)) => !n.is_finite(),
            _ => false,
        });
        if non_finite {
            matches!(err, Some(Error::Conversion(m)) if m.contains("non-finite"))
        } else if columns.contains("sql_variant") {
            matches!(err, Some(Error::Conversion(m)) if m.starts_with("sql_variant:"))
        } else if columns.contains("COLLATE Chinese_PRC_CI_AS")
            || columns.contains("COLLATE Japanese_CI_AS")
            || columns.contains("COLLATE Chinese_Taiwan_Stroke_CI_AS")
            || columns.contains("COLLATE Korean_Wansung_CI_AS")
            || columns.contains("COLLATE Thai_CI_AS")
            || columns.contains("COLLATE Greek_CI_AS")
            || columns.contains("COLLATE Hebrew_CI_AS")
            || columns.contains("COLLATE Estonian_CI_AS")
        {
            matches!(err, Some(Error::Encoding(_)))
        } else if columns.contains("COLLATE SQL_Latin1_General_CP437_BIN")
            || columns.contains("COLLATE SQL_1xCompat_CP850_CI_AS")
            || columns.contains("COLLATE Polish_CI_AS")
            || columns.contains("COLLATE Cyrillic_General_CI_AS")
            || columns.contains("COLLATE Turkish_CI_AS")
            || columns.contains("COLLATE Arabic_CI_AS")
            || columns.contains("COLLATE Vietnamese_CI_AS")
        {
            let is_overlength_ascii = row.iter().any(|value| match value {
                ColumnData::String(Some(s)) => s.is_ascii() && s.len() > 4,
                _ => false,
            });
            if is_overlength_ascii {
                matches!(err, Some(Error::BulkInput(_)))
            } else {
                matches!(err, Some(Error::Encoding(_)))
            }
        } else {
            matches!(err, Some(Error::BulkInput(_)))
        }
    };

    let suffix = uuid::Uuid::new_v4().simple();
    let ty = format!("dbo.conversion_type_{suffix}");
    let proc = format!("dbo.conversion_proc_{suffix}");
    conn.simple_query(format!("CREATE TABLE #numbers {columns}"))
        .await?
        .into_results()
        .await?;

    let mut bulk = conn.bulk_insert("#numbers").await?;
    for bad in &invalid {
        let result = bulk.send(bad.clone()).await.err();
        assert!(
            rejected_as_expected(bad, result.as_ref()),
            "{columns}: {bad:?}: {result:?}"
        );
    }
    for good in &valid {
        bulk.send(good.clone()).await?;
    }
    assert_eq!(
        bulk.finalize().await?.total()?,
        u64::try_from(valid.len()).unwrap()
    );
    let stored = conn
        .simple_query(format!("SELECT * FROM #numbers ORDER BY {order}"))
        .await?
        .into_first_result()
        .await?;
    conn.simple_query(format!("CREATE TYPE {ty} AS TABLE {columns}"))
        .await?
        .into_results()
        .await?;
    let result = async {
        conn.simple_query(format!(
            "CREATE PROCEDURE {proc} (@t {ty} READONLY) AS SELECT * FROM @t ORDER BY {order}"
        ))
        .await?
        .into_results()
        .await?;
        let mut rejected = Vec::new();
        for bad in &invalid {
            let params = [ProcParam::table("@t", ty.as_str(), vec![bad.clone()])];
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
    for (bad, err) in invalid.iter().zip(rejected) {
        assert!(
            rejected_as_expected(bad, err.as_ref()),
            "{columns}: {bad:?}: {err:?}"
        );
    }
    Ok([stored, tvp])
}

/// Send each value to both nullabilities. A sequence number keeps inputs
/// distinct even when rounding produces the same stored value.
async fn check_column(
    ty: &str,
    cases: &[(ColumnData<'static>, ColumnData<'static>)],
    invalid: &[ColumnData<'static>],
) -> mssql::Result<()> {
    let columns = format!("(a {ty} NULL, b int NOT NULL, d {ty} NOT NULL)");
    let row = |a: &ColumnData<'static>, i, d: &ColumnData<'static>| {
        let mut row = TokenRow::new();
        row.push(a.clone());
        row.push(ColumnData::I32(Some(i)));
        row.push(d.clone());
        row
    };
    let valid = cases
        .iter()
        .enumerate()
        .map(|(i, (input, _))| row(input, i32::try_from(i).unwrap(), input))
        .collect();
    let good = &cases[0].0;
    let rejected = invalid
        .iter()
        .flat_map(|bad| [row(bad, 0, good), row(good, 0, bad)])
        .collect();
    for rows in bulk_and_tvp(&mut connect().await?, &columns, "b", valid, rejected).await? {
        assert_eq!(rows.len(), cases.len());
        for (stored, (input, expected)) in rows.iter().zip(cases) {
            for index in [0, 2] {
                assert_eq!(
                    stored.get::<ColumnData<'_>, _>(index).as_ref(),
                    Some(expected),
                    "{input:?} into {ty}, column {index}"
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn text_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    let text = |s: &'static str| ColumnData::String(Some(s.into()));
    // The euro sign is one byte in Windows-1252. A supplementary
    // character occupies two UTF-16 code units.
    for (fixed, variable, full, over) in [
        (
            "char(2) COLLATE Latin1_General_100_BIN2",
            "varchar(2) COLLATE Latin1_General_100_BIN2",
            "€x",
            "€xy",
        ),
        ("nchar(2)", "nvarchar(2)", "😀", "😀x"),
    ] {
        for (column, empty, short) in [(fixed, "  ", "x "), (variable, "", "x")] {
            check_column(
                column,
                &[
                    (text(""), text(empty)),
                    (text("x"), text(short)),
                    (text(full), text(full)),
                ],
                &[text(over)],
            )
            .await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn single_byte_private_use_in_bulk_and_tvp() -> mssql::Result<()> {
    let text = |s: &'static str| ColumnData::String(Some(s.into()));
    for (collation, value) in [
        ("Thai_CI_AS", "\u{f8c1}ก\u{f8c8}!"),
        ("Greek_CI_AS", "\u{f8f9}Ω\u{f8fb}!"),
        ("Hebrew_CI_AS", "\u{f88d}א\u{f896}!"),
        ("Estonian_CI_AS", "\u{f8fc}š\u{f8fd}!"),
    ] {
        for ty in ["char(4)", "varchar(4)", "varchar(max)", "text"] {
            check_column(
                &format!("{ty} COLLATE {collation}"),
                &[(text(value), text(value))],
                &[text("😀")],
            )
            .await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn remaining_single_byte_code_pages_in_bulk_and_tvp() -> mssql::Result<()> {
    let text = |s: &'static str| ColumnData::String(Some(s.into()));
    for (collation, value) in [
        ("SQL_Latin1_General_CP437_BIN", "éüñ!"),
        ("SQL_1xCompat_CP850_CI_AS", "éüñ!"),
        ("Polish_CI_AS", "łóżć"),
        ("Cyrillic_General_CI_AS", "ЖдЯ!"),
        ("Turkish_CI_AS", "ğışÇ"),
        ("Arabic_CI_AS", "عرب!"),
        ("Vietnamese_CI_AS", "ăđư!"),
    ] {
        for (ty, short, bounded) in [
            ("char(4)", "x   ", true),
            ("varchar(4)", "x", true),
            ("varchar(max)", "x", false),
            ("text", "x", false),
        ] {
            let mut invalid = vec![text("😀")];
            if bounded {
                invalid.push(text("abcde"));
            }
            check_column(
                &format!("{ty} COLLATE {collation}"),
                &[(text("x"), text(short)), (text(value), text(value))],
                &invalid,
            )
            .await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn cp932_rejects_character_substitutions_in_bulk_and_tvp() -> mssql::Result<()> {
    let text = |s: &'static str| ColumnData::String(Some(s.into()));
    for ty in ["char(4)", "varchar(4)", "varchar(max)", "text"] {
        check_column(
            &format!("{ty} COLLATE Japanese_CI_AS"),
            &[
                (text("\\~－"), text("\\~－")),
                (text("日本"), text("日本")),
                (text("\u{e000}\u{e757}"), text("\u{e000}\u{e757}")),
                (
                    text("\u{f8f0}\u{f8f1}\u{f8f2}\u{f8f3}"),
                    text("\u{f8f0}\u{f8f1}\u{f8f2}\u{f8f3}"),
                ),
                (text("あ\u{f8f0}x"), text("あ\u{f8f0}x")),
            ],
            &[text("¥"), text("‾"), text("−"), text("\u{e758}")],
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn cp936_rejects_unrepresentable_text_in_bulk_and_tvp() -> mssql::Result<()> {
    let text = |s: &'static str| ColumnData::String(Some(s.into()));
    // Two double-byte characters and a single-byte euro fill five bytes.
    // U+FE10 in web GBK uses the bytes SQL Server reserves for U+E78D.
    for (ty, short) in [
        ("char(5)", "€    "),
        ("varchar(5)", "€"),
        ("varchar(max)", "€"),
        ("text", "€"),
    ] {
        check_column(
            &format!("{ty} COLLATE Chinese_PRC_CI_AS"),
            &[
                (text("€"), text(short)),
                (text("中文€"), text("中文€")),
                (text("中\u{e78d}€"), text("中\u{e78d}€")),
            ],
            &[text("😀"), text("\u{fe10}")],
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn cp949_and_cp950_keep_windows_characters_in_bulk_and_tvp() -> mssql::Result<()> {
    let text = |s: &'static str| ColumnData::String(Some(s.into()));
    for (collation, valid, invalid) in [
        (
            "Korean_Wansung_CI_AS",
            ["한글", "\u{e000}\u{e0bb}", "\u{80}가\u{f8f7}"],
            ["\u{e0bc}", "😀", "\u{f8f8}"],
        ),
        (
            "Chinese_Taiwan_Stroke_CI_AS",
            ["仝▓", "\u{e000}\u{f848}", "\u{80}€\u{f8f8}"],
            ["\u{ffed}", "\u{2400}", "あ"],
        ),
    ] {
        // Each valid string fills four bytes, including the single-byte
        // characters on either side of the last double-byte value.
        for ty in ["char(4)", "varchar(4)", "varchar(max)", "text"] {
            check_column(
                &format!("{ty} COLLATE {collation}"),
                &valid.map(|s| (text(s), text(s))),
                &invalid.map(text),
            )
            .await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn binary_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    let bytes = |s: &'static [u8]| ColumnData::Binary(Some(s.into()));
    for (ty, empty, short) in [
        ("binary(2)", bytes(&[0, 0]), bytes(&[255, 0])),
        ("varbinary(2)", bytes(&[]), bytes(&[255])),
    ] {
        check_column(
            ty,
            &[
                (bytes(&[]), empty),
                (bytes(&[255]), short),
                (bytes(&[0, 255]), bytes(&[0, 255])),
            ],
            &[bytes(&[0, 255, 0])],
        )
        .await?;
    }
    Ok(())
}

async fn check_round_trip(
    ty: &str,
    values: impl IntoIterator<Item = ColumnData<'static>>,
) -> mssql::Result<()> {
    let cases: Vec<_> = values.into_iter().map(|v| (v.clone(), v)).collect();
    check_column(ty, &cases, &[]).await
}

#[tokio::test]
async fn bit_and_guid_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    check_round_trip("bit", [false, true].map(|v| ColumnData::Bit(Some(v)))).await?;
    // Include a non-symmetric value to catch byte-order errors.
    check_round_trip(
        "uniqueidentifier",
        [0, 0x0011_2233_4455_6677_8899_aabb_ccdd_eeff, u128::MAX]
            .map(|v| ColumnData::Guid(Some(uuid::Uuid::from_u128(v)))),
    )
    .await
}

#[tokio::test]
async fn xml_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    use mssql::{xml::XmlData, IntoSql};
    let values = [
        String::new(),
        "<x>é😀</x>".to_owned(),
        format!("<x>{}</x>", "a".repeat(32_768)),
    ];
    check_round_trip("xml", values.map(|s| XmlData::new(s).into_sql())).await
}

#[tokio::test]
async fn schema_typed_xml_in_bulk_and_tvp() -> mssql::Result<()> {
    use mssql::{xml::XmlData, IntoSql, ProcParam};

    let mut conn = connect().await?;
    let suffix = uuid::Uuid::new_v4().simple();
    let schema = format!("dbo.typed_xml_schema_{suffix}");
    let table = format!("dbo.typed_xml_table_{suffix}");
    let ty = format!("dbo.typed_xml_type_{suffix}");
    let proc = format!("dbo.typed_xml_proc_{suffix}");

    conn.simple_query(format!(
        "CREATE XML SCHEMA COLLECTION {schema} AS N'\
         <xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\">\
           <xs:element name=\"item\" type=\"xs:string\"/>\
         </xs:schema>'"
    ))
    .await?
    .into_results()
    .await?;

    let columns = format!("(id int NOT NULL, a xml({schema}) NULL, b xml({schema}) NOT NULL)");
    let result: mssql::Result<()> = async {
        conn.simple_query(format!("CREATE TABLE {table} {columns}"))
            .await?
            .into_results()
            .await?;
        conn.simple_query(format!("CREATE TYPE {ty} AS TABLE {columns}"))
            .await?
            .into_results()
            .await?;
        conn.simple_query(format!(
            "CREATE PROCEDURE {proc} (@t {ty} READONLY) AS SELECT id, a, b FROM @t ORDER BY id"
        ))
        .await?
        .into_results()
        .await?;

        let make_rows = || {
            let mut r1 = TokenRow::new();
            r1.push(1i32.into_sql());
            r1.push(XmlData::new("<item>é😀</item>").into_sql());
            r1.push(XmlData::new("<item>first</item>").into_sql());

            let mut r2 = TokenRow::new();
            r2.push(2i32.into_sql());
            r2.push(Option::<XmlData>::None.into_sql());
            r2.push(XmlData::new(format!("<item>{}</item>", "a".repeat(8192))).into_sql());

            vec![r1, r2]
        };

        let mut bulk = conn.bulk_insert(&table).await?;
        for row in make_rows() {
            bulk.send(row).await?;
        }
        assert_eq!(bulk.finalize().await?.total()?, 2);
        let bulk_rows = conn
            .simple_query(format!("SELECT id, a, b FROM {table} ORDER BY id"))
            .await?
            .into_first_result()
            .await?;

        let params = [ProcParam::table("@t", ty.as_str(), make_rows())];
        let tvp_rows = conn
            .call_procedure(proc.as_str(), &params)
            .await?
            .into_first_result()
            .await?;

        let long_xml = format!("<item>{}</item>", "a".repeat(8192));
        for (label, rows) in [("bulk", bulk_rows), ("tvp", tvp_rows)] {
            assert_eq!(rows.len(), 2, "{label}");
            assert_eq!(rows[0].try_get::<i32, _>(0)?, Some(1), "{label}");
            assert_eq!(
                rows[0].try_get::<&XmlData, _>(1)?.map(|x| x.as_ref()),
                Some("<item>é😀</item>"),
                "{label}"
            );
            assert_eq!(
                rows[0].try_get::<&XmlData, _>(2)?.map(|x| x.as_ref()),
                Some("<item>first</item>"),
                "{label}"
            );
            assert_eq!(rows[1].try_get::<i32, _>(0)?, Some(2), "{label}");
            assert_eq!(rows[1].try_get::<&XmlData, _>(1)?, None, "{label}");
            assert_eq!(
                rows[1].try_get::<&XmlData, _>(2)?.map(|x| x.as_ref()),
                Some(long_xml.as_str()),
                "{label}"
            );
        }
        Ok(())
    }
    .await;

    let _ = conn
        .simple_query(format!(
            "DROP PROCEDURE IF EXISTS {proc}; \
             DROP TYPE IF EXISTS {ty}; \
             DROP TABLE IF EXISTS {table}; \
             DROP XML SCHEMA COLLECTION {schema};"
        ))
        .await;
    result
}

#[tokio::test]
async fn null_lobs_leave_the_next_column_intact() -> mssql::Result<()> {
    let mut row = TokenRow::new();
    row.push(ColumnData::String(None));
    row.push(ColumnData::String(None));
    row.push(ColumnData::Binary(None));
    row.push(ColumnData::Xml(None));
    row.push(ColumnData::I32(Some(42)));
    let columns = "(a text NULL, b ntext NULL, c image NULL, d xml NULL, marker int NOT NULL)";
    for rows in bulk_and_tvp(&mut connect().await?, columns, "marker", vec![row], vec![]).await? {
        assert_eq!(rows.len(), 1);
        let stored = &rows[0];
        assert_eq!(stored.try_get::<&str, _>(0)?, None);
        assert_eq!(stored.try_get::<&str, _>(1)?, None);
        assert_eq!(stored.try_get::<&[u8], _>(2)?, None);
        assert_eq!(stored.try_get::<&mssql::xml::XmlData, _>(3)?, None);
        assert_eq!(stored.try_get::<i32, _>(4)?, Some(42));
    }
    Ok(())
}

#[tokio::test]
async fn legacy_lob_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    for (ty, unit) in [
        ("text COLLATE Cyrillic_General_CI_AS", "Я"),
        ("ntext", "😀"),
    ] {
        check_round_trip(
            ty,
            [0, 1, 65_536].map(|n| ColumnData::String(Some(unit.repeat(n).into()))),
        )
        .await?;
    }
    check_round_trip(
        "image",
        [0, 1, 65_536].map(|n| ColumnData::Binary(Some(vec![0xff; n].into()))),
    )
    .await
}

#[tokio::test]
async fn max_length_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    // MAX columns use PLP even for empty values. Cross both the short
    // column limit and the 0xffff metadata sentinel in bytes.
    for (ty, width) in [
        ("varchar(max)", 1),
        ("nvarchar(max)", 2),
        ("varbinary(max)", 1),
    ] {
        let values = [0, 8000, 8002, 65_536].map(|bytes| {
            if ty == "varbinary(max)" {
                ColumnData::Binary(Some(vec![0xff; bytes].into()))
            } else {
                ColumnData::String(Some("a".repeat(bytes / width).into()))
            }
        });
        check_round_trip(ty, values).await?;
    }
    Ok(())
}

#[tokio::test]
async fn variant_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    #[cfg(feature = "tds73")]
    use mssql::time::{Date, DateTime2, DateTimeOffset, Time};
    use mssql::{
        numeric::Numeric,
        time::{DateTime, SmallDateTime},
        vector::Vector,
    };
    // ColumnData preserves the variant's base type on readback.
    let values = [
        ColumnData::Bit(Some(false)),
        ColumnData::Bit(Some(true)),
        ColumnData::U8(Some(0)),
        ColumnData::U8(Some(u8::MAX)),
        ColumnData::I16(Some(i16::MIN)),
        ColumnData::I16(Some(i16::MAX)),
        ColumnData::I32(Some(i32::MIN)),
        ColumnData::I32(Some(i32::MAX)),
        ColumnData::I64(Some(i64::MIN)),
        ColumnData::I64(Some(i64::MAX)),
        ColumnData::F32(Some(f32::MIN)),
        ColumnData::F32(Some(f32::MAX)),
        ColumnData::F64(Some(f64::MIN)),
        ColumnData::F64(Some(f64::MAX)),
        ColumnData::Money(Some(i64::MIN)),
        ColumnData::Money(Some(i64::MAX)),
        ColumnData::Numeric(Some(Numeric::new_with_scale(1 - 10_i128.pow(38), 0))),
        ColumnData::Numeric(Some(Numeric::new_with_scale(10_i128.pow(38) - 1, 38))),
        ColumnData::Guid(Some(uuid::Uuid::from_u128(u128::MAX))),
        ColumnData::DateTime(Some(DateTime::new(-53_690, 0))),
        ColumnData::SmallDateTime(Some(SmallDateTime::new(65_535, 1439))),
        #[cfg(feature = "tds73")]
        ColumnData::Date(Some(Date::new(3_652_058))),
        #[cfg(feature = "tds73")]
        ColumnData::Time(Some(Time::new(863_999_999_999, 7))),
        #[cfg(feature = "tds73")]
        ColumnData::DateTime2(Some(DateTime2::new(Date::new(0), Time::new(0, 0)))),
        #[cfg(feature = "tds73")]
        ColumnData::DateTimeOffset(Some(DateTimeOffset::new(
            DateTime2::new(Date::new(0), Time::new(0, 7)),
            840,
        ))),
        ColumnData::String(Some("".into())),
        ColumnData::String(Some("😀".repeat(2000).into())),
        ColumnData::Binary(Some(vec![].into())),
        ColumnData::Binary(Some(vec![0xff; 8000].into())),
    ];
    let cases = values.map(|v| (v.clone(), v));
    check_column(
        "sql_variant",
        &cases,
        &[
            ColumnData::Vector(Some(std::borrow::Cow::Owned(Vector::new(vec![1.0])?))),
            ColumnData::String(Some("x".repeat(4001).into())),
            ColumnData::Binary(Some(vec![0; 8001].into())),
        ],
    )
    .await
}

#[tokio::test]
async fn integer_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    let types = [
        ("tinyint", 0, 255),
        ("smallint", i64::from(i16::MIN), i64::from(i16::MAX)),
        ("int", i64::from(i32::MIN), i64::from(i32::MAX)),
        ("bigint", i64::MIN, i64::MAX),
    ];
    for (ty, min, max) in types {
        // Include source endpoints for widening, destination endpoints for narrowing.
        let mut cases = Vec::new();
        for n in [
            i64::MIN,
            i64::from(i32::MIN),
            i64::from(i16::MIN),
            -1,
            0,
            1,
            255,
            i64::from(i16::MAX),
            i64::from(i32::MAX),
            i64::MAX,
        ] {
            if !(min..=max).contains(&n) {
                continue;
            }
            let expected = match ty {
                "tinyint" => ColumnData::U8(Some(u8::try_from(n).unwrap())),
                "smallint" => ColumnData::I16(Some(i16::try_from(n).unwrap())),
                "int" => ColumnData::I32(Some(i32::try_from(n).unwrap())),
                _ => ColumnData::I64(Some(n)),
            };
            cases.extend(integers(n).into_iter().map(|v| (v, expected.clone())));
        }
        let invalid: Vec<_> = [min.checked_sub(1), max.checked_add(1)]
            .into_iter()
            .flatten()
            .flat_map(integers)
            .collect();
        check_column(ty, &cases, &invalid).await?;
    }
    Ok(())
}

#[tokio::test]
async fn legacy_datetime_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    use mssql::time::{DateTime, SmallDateTime};
    let dt = |day, ticks| ColumnData::DateTime(Some(DateTime::new(day, ticks)));
    let small = |day, minutes| ColumnData::SmallDateTime(Some(SmallDateTime::new(day, minutes)));
    check_column(
        "datetime",
        &[
            (dt(-53_690, 0), dt(-53_690, 0)),
            (dt(2_958_463, 25_919_999), dt(2_958_463, 25_919_999)),
            (small(0, 0), dt(0, 0)),
            (small(65_535, 1439), dt(65_535, 25_902_000)),
        ],
        &[
            dt(-53_691, 0),
            dt(2_958_464, 0),
            dt(0, 25_920_000),
            small(0, 1440),
        ],
    )
    .await?;
    check_column(
        "smalldatetime",
        &[
            (small(0, 0), small(0, 0)),
            (small(65_535, 1439), small(65_535, 1439)),
            (dt(-1, 25_911_000), small(0, 0)),
            (dt(0, 0), small(0, 0)),
            (dt(65_535, 25_910_999), small(65_535, 1439)),
            (dt(65_534, 25_911_000), small(65_535, 0)),
        ],
        &[
            small(0, 1440),
            dt(-1, 0),
            dt(-1, 25_910_999),
            dt(65_536, 0),
            dt(65_535, 25_911_000),
        ],
    )
    .await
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
    for rows in bulk_and_tvp(
        &mut connect().await?,
        columns,
        "b, d",
        valid.into(),
        invalid,
    )
    .await?
    {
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

#[tokio::test]
async fn numeric_rescaling_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    use mssql::numeric::Numeric;
    let num = |value, scale| ColumnData::Numeric(Some(Numeric::new_with_scale(value, scale)));
    let columns = "(a decimal(5,2) NULL, b decimal(5,2) NOT NULL, \
                    c numeric(4,1) NULL, d numeric(4,1) NOT NULL)";
    let valid = vec![
        // Exact widening (scale 0 -> 2 / 1) and exact trailing-zero narrowing.
        pair(num(-12, 0), num(-5000, 4)),
        pair(num(123, 0), num(12300, 3)),
        pair(num(12300, 4), num(99990, 2)),
    ];
    let invalid = vec![
        // Lossy narrowing (non-zero dropped digit).
        pair(num(1234, 3), num(0, 0)),
        pair(num(0, 0), num(123, 2)),
        // Post-rescaling precision overflow (1000.00 needs precision 6; 1000.0 needs 5).
        pair(num(1000, 0), num(0, 0)),
        pair(num(0, 0), num(1000, 0)),
    ];
    let expected = [
        ((-1200_i128, 2_u8), (-5_i128, 1_u8)),
        ((123_i128, 2_u8), (9999_i128, 1_u8)),
        ((12300_i128, 2_u8), (123_i128, 1_u8)),
    ];
    for rows in bulk_and_tvp(&mut connect().await?, columns, "b, d", valid, invalid).await? {
        assert_eq!(rows.len(), expected.len());
        for (row, (exp_ab, exp_cd)) in rows.iter().zip(expected) {
            for (i, exp) in [exp_ab, exp_ab, exp_cd, exp_cd].into_iter().enumerate() {
                let actual = row.get::<Numeric, _>(i).unwrap();
                assert_eq!((actual.value(), actual.scale()), exp, "col {i}");
            }
        }
    }
    Ok(())
}

#[cfg(any(feature = "rust_decimal", feature = "bigdecimal"))]
#[tokio::test]
async fn decimal_and_bigdecimal_adapters_in_bulk_and_tvp() -> mssql::Result<()> {
    use mssql::numeric::Numeric;
    use mssql::IntoSql;
    use std::str::FromStr;

    #[cfg(feature = "rust_decimal")]
    {
        use rust_decimal::Decimal;
        let dec = |s: &str| Decimal::from_str(s).unwrap().into_sql();
        let columns = "(a decimal(29,4) NULL, b decimal(29,4) NOT NULL, \
                        c money NULL, d smallmoney NOT NULL)";
        let valid = vec![
            pair(dec("-123456789012345678901.25"), dec("-214748.3648")),
            pair(dec("7922816251426433759354395.0335"), dec("214748.3647")),
        ];
        let invalid = vec![
            // Exceeds decimal(29,4) after rescaling (26 integer digits + 4 fractional = 30).
            pair(dec("10000000000000000000000000"), dec("0")),
            // Exceeds smallmoney max (214748.3647).
            pair(dec("0"), dec("214748.3648")),
        ];
        for rows in bulk_and_tvp(&mut connect().await?, columns, "b", valid, invalid).await? {
            assert_eq!(rows.len(), 2);
            assert_eq!(
                rows[0].try_get::<Decimal, _>(0)?,
                Some(Decimal::from_str("-123456789012345678901.2500").unwrap())
            );
            assert_eq!(
                rows[0].try_get::<Decimal, _>(3)?,
                Some(Decimal::from_str("-214748.3648").unwrap())
            );
            assert_eq!(
                rows[1].try_get::<Decimal, _>(1)?,
                Some(Decimal::from_str("7922816251426433759354395.0335").unwrap())
            );
            assert_eq!(
                rows[1].try_get::<Decimal, _>(3)?,
                Some(Decimal::from_str("214748.3647").unwrap())
            );
        }
    }

    #[cfg(feature = "bigdecimal")]
    {
        use mssql::numeric::BigDecimal;
        let bd = |s: &str| BigDecimal::from_str(s).unwrap().into_sql();
        let columns = "(a decimal(38,0) NULL, b decimal(38,0) NOT NULL, \
                        c decimal(38,38) NULL, d decimal(38,38) NOT NULL)";
        let max_int = "9".repeat(38);
        let min_int = format!("-{max_int}");
        let min_frac = format!("-0.{}", "9".repeat(38));
        let max_frac = format!("0.{}", "9".repeat(38));
        let valid = vec![
            pair(bd(&min_int), bd(&min_frac)),
            // Negative scientific scale (`1e2` = 100) must normalize cleanly.
            pair(bd("1e2"), bd("0")),
            pair(bd(&max_int), bd(&max_frac)),
        ];
        for rows in bulk_and_tvp(&mut connect().await?, columns, "b", valid, vec![]).await? {
            assert_eq!(rows.len(), 3);
            assert_eq!(
                rows[0].get::<Numeric, _>(0).unwrap().value(),
                1 - 10_i128.pow(38)
            );
            assert_eq!(rows[1].get::<Numeric, _>(0).unwrap().value(), 100);
            assert_eq!(
                rows[2].get::<Numeric, _>(1).unwrap().value(),
                10_i128.pow(38) - 1
            );
            assert_eq!(
                rows[2].get::<Numeric, _>(3).unwrap().value(),
                10_i128.pow(38) - 1
            );
        }
    }

    Ok(())
}

#[tokio::test]
async fn explicit_null_round_trip_in_bulk_and_tvp() -> mssql::Result<()> {
    let columns = "(id int NOT NULL, \
                    c_int int NULL, \
                    c_float float NULL, \
                    c_bit bit NULL, \
                    c_str nvarchar(10) NULL, \
                    c_bin varbinary(10) NULL, \
                    c_num decimal(10,2) NULL, \
                    c_guid uniqueidentifier NULL, \
                    c_xml xml NULL, \
                    c_money money NULL, \
                    c_dt datetime NULL, \
                    c_sdt smalldatetime NULL)";
    let mut row = TokenRow::new();
    row.push(ColumnData::I32(Some(7)));
    row.push(ColumnData::I32(None));
    row.push(ColumnData::F64(None));
    row.push(ColumnData::Bit(None));
    row.push(ColumnData::String(None));
    row.push(ColumnData::Binary(None));
    row.push(ColumnData::Numeric(None));
    row.push(ColumnData::Guid(None));
    row.push(ColumnData::Xml(None));
    row.push(ColumnData::Money(None));
    row.push(ColumnData::DateTime(None));
    row.push(ColumnData::SmallDateTime(None));

    for rows in bulk_and_tvp(&mut connect().await?, columns, "id", vec![row], vec![]).await? {
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.try_get::<i32, _>(0)?, Some(7));
        assert_eq!(r.try_get::<i32, _>(1)?, None);
        assert_eq!(r.try_get::<f64, _>(2)?, None);
        assert_eq!(r.try_get::<bool, _>(3)?, None);
        assert_eq!(r.try_get::<&str, _>(4)?, None);
        assert_eq!(r.try_get::<&[u8], _>(5)?, None);
        assert_eq!(r.try_get::<mssql::numeric::Numeric, _>(6)?, None);
        assert_eq!(r.try_get::<uuid::Uuid, _>(7)?, None);
        assert_eq!(r.try_get::<&mssql::xml::XmlData, _>(8)?, None);
        assert_eq!(r.try_get::<f64, _>(9)?, None);
        let cells: Vec<_> = r.cells().collect();
        assert!(matches!(cells[10].1, ColumnData::DateTime(None)));
        assert!(matches!(cells[11].1, ColumnData::SmallDateTime(None)));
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
async fn money_input_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    let money = |n| ColumnData::Money(Some(n));
    let float = |n| ColumnData::F64(Some(n));
    // At the money limits adjacent f64 values are 0.125 apart. The last
    // in-range float on either side is an exact count of ten-thousandths.
    let last = 922_337_203_685_477.5_f64;
    let scaled = 9_223_372_036_854_775_000;
    check_column(
        "money",
        &[
            (money(i64::MIN), money(i64::MIN)),
            (money(i64::MAX), money(i64::MAX)),
            (float(-last), money(-scaled)),
            (float(last), money(scaled)),
            (float(-0.0001), money(-1)),
            (float(0.0), money(0)),
            (float(0.0001), money(1)),
        ],
        &[
            float((-last).next_down()),
            float(last.next_up()),
            float(0.00001),
            float(f64::NAN),
            float(f64::INFINITY),
            float(f64::NEG_INFINITY),
        ],
    )
    .await?;

    let min = i64::from(i32::MIN);
    let max = i64::from(i32::MAX);
    check_column(
        "smallmoney",
        &[
            (money(min), money(min)),
            (money(max), money(max)),
            (float(-214_748.364_8), money(min)),
            (float(214_748.364_7), money(max)),
            (float(-0.0001), money(-1)),
            (float(0.0), money(0)),
            (float(0.0001), money(1)),
        ],
        &[
            money(min - 1),
            money(max + 1),
            float(-214_748.364_9),
            float(214_748.364_8),
            float(-0.00001),
            float(f64::NAN),
            float(f64::INFINITY),
            float(f64::NEG_INFINITY),
        ],
    )
    .await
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
    for rows in bulk_and_tvp(&mut connect().await?, columns, "b, d", valid, invalid).await? {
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
    for rows in bulk_and_tvp(&mut connect().await?, columns, "b, d", valid, invalid).await? {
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

    #[tokio::test]
    async fn temporal_limits_in_bulk_and_tvp() -> mssql::Result<()> {
        const LAST: u32 = 3_652_058;
        let date = |day| ColumnData::Date(Some(Date::new(day)));
        let time = |tenths| ColumnData::Time(Some(Time::new(tenths, 1)));
        let dt = |day, tenths| DateTime2::new(Date::new(day), Time::new(tenths, 1));
        let dt2 = |day, tenths| ColumnData::DateTime2(Some(dt(day, tenths)));
        let offset = |day, tenths, minutes| {
            ColumnData::DateTimeOffset(Some(DateTimeOffset::new(dt(day, tenths), minutes)))
        };
        check_column(
            "date",
            &[(date(0), date(0)), (date(LAST), date(LAST))],
            &[date(LAST + 1)],
        )
        .await?;
        check_column(
            "time(0)",
            &[
                (time(0), time(0)),
                (time(5), time(10)),
                (time(863_994), time(863_990)),
            ],
            &[time(863_995), time(864_000)],
        )
        .await?;
        check_column(
            "datetime2(0)",
            &[
                (dt2(0, 0), dt2(0, 0)),
                (dt2(LAST - 1, 863_995), dt2(LAST, 0)),
                (dt2(LAST, 863_994), dt2(LAST, 863_990)),
            ],
            &[dt2(LAST, 863_995), dt2(LAST + 1, 0), dt2(0, 864_000)],
        )
        .await?;
        check_column(
            "datetimeoffset(0)",
            &[
                (offset(0, 504_000, -840), offset(0, 504_000, -840)),
                (offset(LAST, 359_994, 840), offset(LAST, 359_990, 840)),
                (offset(LAST - 1, 863_995, 0), offset(LAST, 0, 0)),
            ],
            &[
                offset(0, 503_999, -840),
                offset(LAST, 359_995, 840),
                offset(1, 0, -841),
                offset(1, 0, 841),
                offset(LAST, 863_995, 0),
            ],
        )
        .await
    }

    #[tokio::test]
    async fn datetime2_to_legacy_limits_in_bulk_and_tvp() -> mssql::Result<()> {
        let source = |day, ticks| {
            ColumnData::DateTime2(Some(DateTime2::new(Date::new(day), Time::new(ticks, 7))))
        };
        let dt = |day, ticks| ColumnData::DateTime(Some(DateTime::new(day, ticks)));
        let small =
            |day, minutes| ColumnData::SmallDateTime(Some(SmallDateTime::new(day, minutes)));
        check_column(
            "datetime",
            &[
                // CAST(datetime2 AS datetime) carries this tick into 1753.
                (source(639_904, 863_999_983_334), dt(-53_690, 0)),
                (source(639_905, 0), dt(-53_690, 0)),
                (source(3_652_057, 863_999_999_999), dt(2_958_463, 0)),
                (
                    source(3_652_058, 863_999_970_000),
                    dt(2_958_463, 25_919_999),
                ),
            ],
            &[source(3_652_058, 863_999_999_999)],
        )
        .await?;
        const EPOCH: u32 = 693_595;
        const LAST: u32 = EPOCH + 65_535;
        check_column(
            "smalldatetime",
            &[
                (source(EPOCH - 1, 863_700_000_000), small(0, 0)),
                (source(EPOCH, 0), small(0, 0)),
                (source(LAST - 1, 863_700_000_000), small(65_535, 0)),
                (source(LAST, 863_690_000_000), small(65_535, 1439)),
            ],
            &[
                source(EPOCH - 1, 0),
                source(LAST, 863_700_000_000),
                source(LAST + 1, 0),
            ],
        )
        .await
    }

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

    #[cfg(any(feature = "time", feature = "jiff"))]
    #[tokio::test]
    async fn temporal_adapters_in_bulk_and_tvp() -> mssql::Result<()> {
        #[cfg(feature = "jiff")]
        use mssql::IntoSql;

        let columns = "(d date NULL, t time(0) NOT NULL, \
                        dt2 datetime2(7) NULL, dto datetimeoffset(7) NOT NULL, \
                        dt datetime NULL, sdt smalldatetime NULL)";

        let mut valid = Vec::new();
        let mut invalid = Vec::new();

        #[cfg(feature = "time")]
        {
            use mssql::ToSql;
            use time::{
                Date as TDate, Month, OffsetDateTime, PrimitiveDateTime, Time as TTime, UtcOffset,
            };
            let to_owned = |v: &dyn ToSql| match v.to_sql() {
                ColumnData::Date(x) => ColumnData::Date(x),
                ColumnData::Time(x) => ColumnData::Time(x),
                ColumnData::DateTime2(x) => ColumnData::DateTime2(x),
                ColumnData::DateTimeOffset(x) => ColumnData::DateTimeOffset(x),
                ColumnData::DateTime(x) => ColumnData::DateTime(x),
                ColumnData::SmallDateTime(x) => ColumnData::SmallDateTime(x),
                other => panic!("unexpected temporal ColumnData: {other:?}"),
            };
            let d_min = TDate::from_calendar_date(1, Month::January, 1).unwrap();
            let d_pre70 = TDate::from_calendar_date(1969, Month::December, 31).unwrap();
            let d_max = TDate::from_calendar_date(9999, Month::December, 31).unwrap();
            let d_1753 = TDate::from_calendar_date(1753, Month::January, 1).unwrap();
            let d_1900 = TDate::from_calendar_date(1900, Month::January, 1).unwrap();
            let d_2079 = TDate::from_calendar_date(2079, Month::June, 6).unwrap();

            let mut r1 = TokenRow::new();
            r1.push(to_owned(&d_min));
            r1.push(to_owned(&TTime::from_hms(0, 0, 0).unwrap()));
            r1.push(to_owned(&PrimitiveDateTime::new(
                d_pre70,
                TTime::from_hms_nano(23, 59, 59, 123_456_700).unwrap(),
            )));
            r1.push(to_owned(&OffsetDateTime::new_in_offset(
                d_pre70,
                TTime::from_hms(12, 0, 0).unwrap(),
                UtcOffset::from_hms(-14, 0, 0).unwrap(),
            )));
            r1.push(to_owned(&PrimitiveDateTime::new(
                d_1753,
                TTime::from_hms(0, 0, 0).unwrap(),
            )));
            r1.push(to_owned(&PrimitiveDateTime::new(
                d_1900,
                TTime::from_hms(0, 0, 0).unwrap(),
            )));
            valid.push(r1);

            let mut r2 = TokenRow::new();
            r2.push(to_owned(&d_max));
            r2.push(to_owned(&TTime::from_hms(23, 59, 59).unwrap()));
            r2.push(to_owned(&PrimitiveDateTime::new(
                d_max,
                TTime::from_hms_nano(23, 59, 59, 999_999_900).unwrap(),
            )));
            r2.push(to_owned(&OffsetDateTime::new_in_offset(
                d_2079,
                TTime::from_hms(23, 59, 0).unwrap(),
                UtcOffset::from_hms(14, 0, 0).unwrap(),
            )));
            r2.push(to_owned(&PrimitiveDateTime::new(
                d_2079,
                TTime::from_hms(23, 59, 0).unwrap(),
            )));
            r2.push(to_owned(&PrimitiveDateTime::new(
                d_2079,
                TTime::from_hms(23, 59, 0).unwrap(),
            )));
            valid.push(r2);

            // Out-of-range for smalldatetime (year 1899).
            let d_1899 = TDate::from_calendar_date(1899, Month::December, 31).unwrap();
            let mut bad = TokenRow::new();
            bad.push(to_owned(&d_pre70));
            bad.push(to_owned(&TTime::from_hms(0, 0, 0).unwrap()));
            bad.push(to_owned(&Option::<PrimitiveDateTime>::None));
            bad.push(to_owned(&OffsetDateTime::new_in_offset(
                d_pre70,
                TTime::from_hms(0, 0, 0).unwrap(),
                UtcOffset::UTC,
            )));
            bad.push(to_owned(&Option::<PrimitiveDateTime>::None));
            bad.push(to_owned(&PrimitiveDateTime::new(
                d_1899,
                TTime::from_hms(0, 0, 0).unwrap(),
            )));
            invalid.push(bad);
        }

        #[cfg(feature = "jiff")]
        {
            use jiff::civil::{date as jdate, time as jtime, DateTime as JDateTime};
            use jiff::tz::{Offset, TimeZone};
            let mut r = TokenRow::new();
            r.push(jdate(1969, 12, 31).into_sql());
            r.push(jtime(12, 34, 56, 0).into_sql());
            r.push(
                JDateTime::new(1969, 12, 31, 12, 34, 56, 700_000_000)
                    .unwrap()
                    .into_sql(),
            );
            let zoned = jiff::Timestamp::from_second(1_709_200_800)
                .unwrap()
                .to_zoned_datetime(TimeZone::fixed(
                    Offset::from_seconds(5 * 3600 + 30 * 60).unwrap(),
                ));
            r.push(zoned.into_sql());
            r.push(jiff::Timestamp::from_second(0).unwrap().into_sql());
            r.push(
                JDateTime::new(2024, 2, 29, 12, 34, 0, 0)
                    .unwrap()
                    .into_sql(),
            );
            valid.push(r);
        }

        // Explicit NULLs for all nullable temporal columns.
        let mut nulls = TokenRow::new();
        nulls.push(ColumnData::Date(None));
        nulls.push(ColumnData::Time(Some(at((1, 2, 3), 0))));
        nulls.push(ColumnData::DateTime2(None));
        nulls.push(ColumnData::DateTimeOffset(Some(DateTimeOffset::new(
            DateTime2::new(Date::new(0), at((0, 0, 0), 0)),
            0,
        ))));
        nulls.push(ColumnData::DateTime(None));
        nulls.push(ColumnData::SmallDateTime(None));
        valid.push(nulls);

        let expected_len = valid.len();
        for rows in bulk_and_tvp(&mut connect().await?, columns, "t, dto", valid, invalid).await? {
            assert_eq!(rows.len(), expected_len);
            // Verify the NULL row round-tripped its NULLs cleanly.
            let null_row = rows
                .iter()
                .find(|r| matches!(r.cells().next().unwrap().1, ColumnData::Date(None)))
                .expect("null row present");
            let cells: Vec<_> = null_row.cells().collect();
            assert!(matches!(cells[2].1, ColumnData::DateTime2(None)));
            assert!(matches!(cells[4].1, ColumnData::DateTime(None)));
            assert!(matches!(cells[5].1, ColumnData::SmallDateTime(None)));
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
