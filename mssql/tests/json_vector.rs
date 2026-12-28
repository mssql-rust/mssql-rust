//! SQL Server 2025 `json` and `vector`. Ported from upstream Tiberius
//! #472 (by its author), reworked for this crate: every test runs with the
//! features negotiated and without, and with UTF8_SUPPORT on and off, since
//! that decides the encoding the server uses for `json`.
//!
//! Run on SQL Server 2025 with `cargo test --test main -- --ignored json_vector::`.
//! Explicit selection requires a capable server.

use futures_util::TryStreamExt;
use mssql::{vector::Vector, ColumnType, Config, IntoSql, ProcParam, TokenRow};
use once_cell::sync::Lazy;
use std::env;
use tokio_util::compat::TokioAsyncWriteCompatExt;

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| crate::LOCAL_SQL_LOGIN.to_owned())
});

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

#[derive(Clone, Copy, Debug)]
struct Features {
    utf8: bool,
    json: bool,
    vector: bool,
}

const EVERY: [Features; 8] = {
    let mut all = [Features {
        utf8: false,
        json: false,
        vector: false,
    }; 8];
    let mut i = 0;
    while i < 8 {
        all[i] = Features {
            utf8: i & 1 != 0,
            json: i & 2 != 0,
            vector: i & 4 != 0,
        };
        i += 1;
    }
    all
};

async fn connect(f: Features) -> mssql::Result<Client> {
    let mut config = Config::from_ado_string(&CONN_STR)?;
    config.utf8_support(f.utf8);
    config.json_support(f.json);
    config.vector_support(f.vector);
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    let mut conn = mssql::Client::connect(config, tcp.compat_write()).await?;
    let major = conn
        .simple_query("SELECT CAST(SERVERPROPERTY('ProductMajorVersion') AS int)")
        .await?
        .into_row()
        .await?
        .and_then(|row| row.get::<i32, _>(0))
        .expect("missing SQL Server major version");
    assert!(
        major >= 17,
        "native JSON and vector tests require SQL Server 2025, got major version {major}"
    );
    Ok(conn)
}

/// A comment that makes each session's query text unique. SQL Server
/// caches result metadata with the plan for a query text, and a session that
/// negotiated other features can be handed the cached column types (seen
/// on SQL Server 2025 CU11), which these tests check.
fn tag(f: Features) -> String {
    format!(" -- {f:?} {}", std::process::id())
}

fn v(values: &[f32]) -> Vector {
    Vector::try_from(values).unwrap()
}

const DOC: &str = r#"{"name":"ação 中文","tags":[1,2,3]}"#;

/// The `json` column type the server reports for each setting.
fn json_type(f: Features) -> ColumnType {
    match (f.json, f.utf8) {
        (true, _) => ColumnType::Json,
        (false, true) => ColumnType::BigVarChar,
        (false, false) => ColumnType::NVarchar,
    }
}

#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn json_reads_as_a_string_with_every_setting() -> mssql::Result<()> {
    for f in EVERY {
        let mut conn = connect(f).await?;
        conn.simple_query("CREATE TABLE #j (id int IDENTITY PRIMARY KEY, doc json NULL)")
            .await?
            .into_results()
            .await?;
        conn.execute("INSERT INTO #j (doc) VALUES (@P1), (NULL)", &[&DOC])
            .await?;

        let rows = conn
            .simple_query(format!(
                "SELECT doc, JSON_OBJECT('k': N'ç'), CAST(N'[1,2]' AS json) FROM #j ORDER BY id{}",
                tag(f)
            ))
            .await?
            .into_first_result()
            .await?;
        assert_eq!(rows[0].columns()[0].column_type(), json_type(f), "{f:?}");
        assert_eq!(rows[0].try_get::<&str, _>(0)?, Some(DOC), "{f:?}");
        assert_eq!(rows[1].try_get::<&str, _>(0)?, None, "{f:?}");
        assert_eq!(
            rows[0].try_get::<&str, _>(1)?,
            Some(r#"{"k":"ç"}"#),
            "{f:?}"
        );
        assert_eq!(rows[0].try_get::<&str, _>(2)?, Some("[1,2]"), "{f:?}");
    }
    Ok(())
}

/// ~300 KB: many packets and PLP chunks.
#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn a_large_json_value_reads_back_whole() -> mssql::Result<()> {
    let items: Vec<String> = (0..20_000).map(|i| format!("\"é{i}\"")).collect();
    let doc = format!("[{}]", items.join(","));
    for utf8 in [false, true] {
        let f = Features {
            utf8,
            json: true,
            vector: false,
        };
        let mut conn = connect(f).await?;
        let row = conn
            .query(
                format!("SELECT CAST(@P1 AS json){}", tag(f)),
                &[&doc.as_str()],
            )
            .await?
            .into_row()
            .await?
            .unwrap();
        assert_eq!(row.columns()[0].column_type(), ColumnType::Json);
        assert_eq!(row.try_get::<&str, _>(0)?, Some(doc.as_str()), "{f:?}");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn vectors_round_trip_with_every_setting() -> mssql::Result<()> {
    for f in EVERY {
        let mut conn = connect(f).await?;
        conn.simple_query("CREATE TABLE #v (id int IDENTITY PRIMARY KEY, emb vector(3) NULL)")
            .await?
            .into_results()
            .await?;

        let a = v(&[0.1, 0.2, 0.3]);
        conn.execute(
            "INSERT INTO #v (emb) VALUES (@P1), (@P2), (@P3)",
            &[&a, &Option::<Vector>::None, &"[1, 2, 3]"],
        )
        .await?;

        let rows = conn
            .simple_query(format!("SELECT emb FROM #v ORDER BY id{}", tag(f)))
            .await?
            .into_first_result()
            .await?;
        let expected = if f.vector {
            ColumnType::Vector
        } else {
            json_type(Features { json: false, ..f })
        };
        assert_eq!(rows[0].columns()[0].column_type(), expected, "{f:?}");
        assert_eq!(rows[0].try_get::<Vector, _>(0)?, Some(a.clone()), "{f:?}");
        assert_eq!(rows[1].try_get::<Vector, _>(0)?, None, "{f:?}");
        assert_eq!(
            rows[2].try_get::<Vector, _>(0)?,
            Some(v(&[1.0, 2.0, 3.0])),
            "{f:?}"
        );
        if f.vector {
            assert_eq!(rows[0].try_get::<&Vector, _>(0)?, Some(&a), "{f:?}");
        } else {
            assert!(rows[0].try_get::<&Vector, _>(0).is_err(), "{f:?}");
            assert!(
                rows[0].try_get::<&str, _>(0)?.unwrap().starts_with('['),
                "{f:?}"
            );
        }

        // A vector function takes a vector parameter as it is only when it
        // is sent in binary; sent as text it needs a CAST (error 8116
        // otherwise).
        let sql = if f.vector {
            "SELECT VECTOR_DISTANCE('euclidean', emb, @P1) FROM #v WHERE id = 3"
        } else {
            "SELECT VECTOR_DISTANCE('euclidean', emb, CAST(@P1 AS vector(3))) FROM #v WHERE id = 3"
        };
        let row = conn
            .query(format!("{sql}{}", tag(f)), &[&v(&[1.0, 2.0, 5.0])])
            .await?
            .into_row()
            .await?
            .unwrap();
        assert_eq!(row.try_get::<f64, _>(0)?, Some(2.0), "{f:?}");

        // And through a procedure call.
        let param = v(&[4.5, -6.25]);
        let stream = conn
            .call_procedure(
                "sp_executesql",
                &[
                    ProcParam::input("@stmt", &format!("SELECT CAST(@v AS vector(2)){}", tag(f))),
                    ProcParam::input("@params", &"@v vector(2)"),
                    ProcParam::input("@v", &param),
                ],
            )
            .await?;
        let row = stream.into_row().await?.unwrap();
        assert_eq!(
            row.try_get::<Vector, _>(0)?,
            Some(v(&[4.5, -6.25])),
            "{f:?}"
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn the_largest_vector_sql_server_allows() -> mssql::Result<()> {
    let big: Vec<f32> = (0..1998).map(|i| i as f32 / 7.0).collect();
    for vector in [false, true] {
        let f = Features {
            utf8: false,
            json: false,
            vector,
        };
        let mut conn = connect(f).await?;
        let row = conn
            .query(
                format!("SELECT CAST(@P1 AS vector(1998)){}", tag(f)),
                &[&Vector::new(big.clone())?],
            )
            .await?
            .into_row()
            .await?
            .unwrap();
        let got = row.try_get::<Vector, _>(0)?.map(Vector::into_vec);
        if vector {
            // Binary: exact.
            assert_eq!(got, Some(big.clone()));
        } else {
            // Text: the server prints 8 significant digits, so allow the
            // last bit of an f32.
            let got = got.unwrap();
            assert_eq!(got.len(), big.len());
            for (g, b) in got.iter().zip(&big) {
                assert!((g - b).abs() <= b.abs() * f32::EPSILON, "{g} vs {b}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn bulk_insert_json_and_vector_with_every_setting() -> mssql::Result<()> {
    for f in EVERY {
        let mut conn = connect(f).await?;
        conn.simple_query(
            "CREATE TABLE #bulk_jv (id int IDENTITY PRIMARY KEY, doc json NULL, emb vector(2) NULL)",
        )
        .await?
        .into_results()
        .await?;

        let mut req = conn.bulk_insert("#bulk_jv").await?;
        let mut row = TokenRow::new();
        row.push(DOC.into_sql());
        row.push(v(&[1.0, 2.0]).into_sql());
        req.send(row).await?;
        let mut row = TokenRow::new();
        row.push(Option::<&str>::None.into_sql());
        row.push(Option::<&Vector>::None.into_sql());
        req.send(row).await?;
        assert_eq!(req.finalize().await?.total()?, 2, "{f:?}");

        let rows: Vec<_> = conn
            .simple_query(format!(
                "SELECT doc, emb FROM #bulk_jv ORDER BY id{}",
                tag(f)
            ))
            .await?
            .into_row_stream()
            .try_collect()
            .await?;
        assert_eq!(rows[0].try_get::<&str, _>(0)?, Some(DOC), "{f:?}");
        assert_eq!(
            rows[0].try_get::<Vector, _>(1)?,
            Some(v(&[1.0, 2.0])),
            "{f:?}"
        );
        assert_eq!(rows[1].try_get::<&str, _>(0)?, None, "{f:?}");
        assert_eq!(rows[1].try_get::<Vector, _>(1)?, None, "{f:?}");
    }
    Ok(())
}

/// SQL Server 2025 CU11 can hand a session the column types cached with
/// the plan for the same query text by a session that negotiated other
/// features (seen with temp tables). So a session that asked for neither
/// JSONSUPPORT nor VECTORSUPPORT can still receive `json` and `vector`;
/// before they were decoded that was "invalid or unsupported column type:
/// 244". The types each session saw are printed rather than asserted, since
/// the reuse is the server's to change.
#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn types_from_another_sessions_cached_plan_are_read() -> mssql::Result<()> {
    let off = Features {
        utf8: false,
        json: false,
        vector: false,
    };
    let cases = [
        ("doc json", "N'[\"ç\"]'", Features { json: true, ..off }),
        (
            "doc vector(2)",
            "'[1,2]'",
            Features {
                vector: true,
                ..off
            },
        ),
    ];
    for (column, value, on) in cases {
        let sql = format!(
            "SELECT doc FROM #cached ORDER BY id -- {column} {}",
            std::process::id()
        );
        let mut seen = Vec::new();
        for f in [on, off, Features { utf8: true, ..off }] {
            let mut conn = connect(f).await?;
            conn.simple_query(format!(
                "CREATE TABLE #cached (id int, {column}); INSERT #cached VALUES (1, {value})"
            ))
            .await?
            .into_results()
            .await?;
            let row = conn.simple_query(&sql).await?.into_row().await?.unwrap();
            seen.push(row.columns()[0].column_type());
            if on.json {
                assert_eq!(row.try_get::<&str, _>(0)?, Some(r#"["ç"]"#), "{f:?}");
            } else {
                assert_eq!(row.try_get::<Vector, _>(0)?, Some(v(&[1.0, 2.0])), "{f:?}");
            }
        }
        eprintln!("{column}: column types per session: {seen:?}");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn json_and_vector_limits_in_bulk_and_tvp() -> mssql::Result<()> {
    // Keep the same input on each side of the nullability boundary.
    // The large document crosses the short length limit in UTF-8 and UTF-16.
    let large = format!(r#"{{"s":"{}"}}"#, "中😀".repeat(2_000));
    let mut elements = vec![0.0; 1998];
    elements[0] = -1.5;
    elements[1997] = 2.25;
    let full = Vector::new(elements)?;
    let cases = [
        ("{}", Vector::new(vec![0.0; 1998])?),
        (DOC, Vector::new(vec![-0.5; 1998])?),
        (large.as_str(), full.clone()),
    ];
    for f in EVERY {
        let mut conn = connect(f).await?;
        let columns = "(id int NOT NULL, optional_doc json NULL, required_doc json NOT NULL, \
                        optional_vec vector(1998) NULL, required_vec vector(1998) NOT NULL)";
        let row = |id: i32, doc: &str, a: &Vector, b: &Vector| {
            let mut row = TokenRow::new();
            row.push(id.into_sql());
            row.push(doc.to_owned().into_sql());
            row.push(doc.to_owned().into_sql());
            row.push(a.clone().into_sql());
            row.push(b.clone().into_sql());
            row
        };
        let valid = cases
            .iter()
            .enumerate()
            .map(|(i, (doc, vector))| row(i32::try_from(i).unwrap(), doc, vector, vector))
            .collect();
        // Only native metadata gives the driver a dimension to check.
        let invalid = if f.vector {
            let short = v(&[1.0]);
            vec![row(-1, "{}", &short, &full), row(-1, "{}", &full, &short)]
        } else {
            Vec::new()
        };
        for rows in
            crate::bulk_conversion::bulk_and_tvp(&mut conn, columns, "id", valid, invalid).await?
        {
            assert_eq!(rows.len(), cases.len(), "{f:?}");
            for (stored, (doc, vector)) in rows.iter().zip(&cases) {
                for i in [1, 2] {
                    assert_eq!(stored.try_get::<&str, _>(i)?, Some(*doc), "{f:?}");
                }
                for i in [3, 4] {
                    assert_eq!(
                        stored.try_get::<Vector, _>(i)?.as_ref(),
                        Some(vector),
                        "{f:?}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires SQL Server 2025 with native JSON and vector support"]
async fn bulk_insert_rejects_a_vector_of_other_dimensions() -> mssql::Result<()> {
    let f = Features {
        utf8: false,
        json: false,
        vector: true,
    };
    let mut conn = connect(f).await?;
    conn.simple_query("CREATE TABLE #bulk_dims (emb vector(2))")
        .await?
        .into_results()
        .await?;
    let mut req = conn.bulk_insert("#bulk_dims").await?;
    let mut row = TokenRow::new();
    row.push(v(&[1.0, 2.0, 3.0]).into_sql());
    let err = req.send(row).await.expect_err("3 elements into vector(2)");
    assert!(matches!(err, mssql::error::Error::BulkInput(_)), "{err:?}");
    Ok(())
}
