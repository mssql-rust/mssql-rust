//! `QueryStream::copy_raw_into`: a result's payload bytes, undecoded.
//! Upstream Tiberius #479, the fix for issue #476.

use futures_util::{io::AsyncWrite, TryStreamExt};
use mssql::{Config, Query};
use once_cell::sync::Lazy;
use std::{
    env,
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio_util::compat::TokioAsyncWriteCompatExt;

static CONN_STR: Lazy<String> = Lazy::new(|| {
    env::var("MSSQL_TEST_CONNECTION_STRING").unwrap_or_else(|_| crate::LOCAL_SQL_LOGIN.to_owned())
});

type Client = mssql::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;

async fn connect_with(edit: impl FnOnce(&mut Config)) -> mssql::Result<Client> {
    let mut config = Config::from_ado_string(&CONN_STR)?;
    edit(&mut config);
    let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
    tcp.set_nodelay(true)?;
    mssql::Client::connect(config, tcp.compat_write()).await
}

async fn connect() -> mssql::Result<Client> {
    connect_with(|_| {}).await
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

async fn copy(conn: &mut Client, sql: &str) -> mssql::Result<Vec<u8>> {
    let mut output = Vec::new();
    let written = conn
        .simple_query(sql)
        .await?
        .copy_raw_into(&mut output)
        .await?;
    assert_eq!(written, u64::try_from(output.len()).unwrap(), "{sql}");
    Ok(output)
}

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

/// The reproductions from upstream issue #476: SQL Server splits `FOR JSON`
/// and `FOR XML` output across rows between the halves of a surrogate pair.
/// Decoded row by row, that is an error by default and U+FFFD with
/// `lossy_utf16_decoding`. Copied raw, the document is byte-exact.
#[tokio::test]
async fn json_and_xml_split_mid_surrogate_pair_copy_intact() -> mssql::Result<()> {
    let cases = [
        (
            "SELECT REPLICATE(CAST(N'a' AS nvarchar(max)), 2026) \
             + REPLICATE(CAST(N'😀' AS nvarchar(max)), 6) AS v \
             FOR JSON PATH, WITHOUT_ARRAY_WRAPPER",
            format!("{{\"v\":\"{}{}\"}}", "a".repeat(2026), "😀".repeat(6)),
        ),
        (
            "SELECT REPLICATE(CAST(N'a' AS nvarchar(max)), 2024) \
             + REPLICATE(CAST(N'😀' AS nvarchar(max)), 6) AS v FOR XML PATH('row')",
            format!("<row><v>{}{}</v></row>", "a".repeat(2024), "😀".repeat(6)),
        ),
    ];
    for (sql, expected) in cases {
        // Strict by default: decoding the split rows is an error, not
        // corrupted text.
        let mut conn = connect().await?;
        let Err(err) = conn.simple_query(sql).await?.into_first_result().await else {
            panic!("strict decoding accepted a split surrogate pair: {sql}");
        };
        assert!(
            matches!(&err, mssql::error::Error::Encoding(m) if m.contains("copy_raw_into")),
            "{err:?}"
        );
        still_usable(&mut conn).await?;

        // Lossy, as an explicit choice: each half becomes U+FFFD.
        let mut conn = connect_with(|c| c.lossy_utf16_decoding(true)).await?;
        let rows = conn.simple_query(sql).await?.into_first_result().await?;
        assert!(rows.len() > 1, "the output must span rows: {sql}");
        let joined: String = rows
            .iter()
            .map(|row| row.get::<&str, _>(0).unwrap_or_default())
            .collect();
        assert!(
            joined.contains('\u{FFFD}'),
            "lossy rows hold replacement characters: {sql}"
        );
        assert_ne!(joined, expected);

        // Raw, under either setting: byte-exact.
        assert_eq!(copy(&mut conn, sql).await?, utf16le(&expected), "{sql}");
        still_usable(&mut conn).await?;
        let mut conn = connect().await?;
        assert_eq!(copy(&mut conn, sql).await?, utf16le(&expected), "{sql}");
    }
    Ok(())
}

#[tokio::test]
async fn text_and_binary_payloads_are_unchanged() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let text = "A\u{e9}\u{416}\u{1f600}\"\\";

    // All three ways to start a query.
    let mut output = Vec::new();
    conn.query("SELECT @P1", &[&text])
        .await?
        .copy_raw_into(&mut output)
        .await?;
    assert_eq!(output, utf16le(text), "Client::query");

    let mut output = Vec::new();
    let mut query = Query::new("SELECT @P1");
    query.bind(text);
    query
        .query(&mut conn)
        .await?
        .copy_raw_into(&mut output)
        .await?;
    assert_eq!(output, utf16le(text), "Query::query");

    for (sql, expected) in [
        (
            "SELECT value FROM (VALUES (1, CAST(0x00FF8022 AS varbinary(max))), \
             (2, CAST(0x AS varbinary(max))), (3, CAST(0xFE AS varbinary(max)))) \
             AS chunks(position, value) ORDER BY position",
            vec![0x00, 0xff, 0x80, 0x22, 0xfe],
        ),
        (
            "SELECT value FROM STRING_SPLIT(N'c,a,b', N',') ORDER BY value",
            utf16le("abc"),
        ),
        ("SELECT CAST(N'a' AS nchar(3))", utf16le("a  ")),
        ("SELECT CAST(0xFF AS binary(3))", vec![0xff, 0, 0]),
        ("SELECT CAST(N'nté😀' AS ntext)", utf16le("nté😀")),
        ("SELECT CAST(N'' AS nvarchar(10))", Vec::new()),
        ("SELECT CAST(N'x' AS nvarchar(10)) WHERE 1 = 0", Vec::new()),
    ] {
        assert_eq!(copy(&mut conn, sql).await?, expected, "{sql}");
    }
    still_usable(&mut conn).await
}

#[tokio::test]
async fn ntext_copy_preserves_large_values_and_empty_rows() -> mssql::Result<()> {
    let mut conn = connect().await?;
    let sql = "SELECT CAST(value AS ntext) FROM (VALUES
               (1, REPLICATE(CAST(N'😀' AS nvarchar(max)), 32768)),
               (2, N''), (3, N'end')) AS chunks(position, value) ORDER BY position";
    let expected = "😀".repeat(32768) + "end";
    assert_eq!(copy(&mut conn, sql).await?, utf16le(&expected));
    let mut output = Vec::new();
    let written = conn
        .simple_query(sql)
        .await?
        .copy_utf8_into(&mut output)
        .await?;
    assert_eq!(output, expected.as_bytes());
    assert_eq!(written, u64::try_from(expected.len()).unwrap());
    still_usable(&mut conn).await
}

/// Each unsupported shape is an error, and the connection works afterwards.
#[tokio::test]
async fn unsupported_results_are_errors_and_the_connection_recovers() -> mssql::Result<()> {
    let mut conn = connect().await?;
    for (sql, message) in [
        ("SELECT CAST(NULL AS nvarchar(10))", "NULL"),
        ("SELECT N'a' UNION ALL SELECT NULL", "NULL"),
        ("SELECT N'a', N'b'", "exactly one column"),
        ("SELECT CAST('a' AS varchar(10))", "supports only"),
        ("SELECT 1", "supports only"),
        ("SELECT N'a'; SELECT N'b'", "exactly one result set"),
        ("PRINT 'no result'", "exactly one result set"),
    ] {
        let err = copy(&mut conn, sql).await.unwrap_err();
        assert!(
            matches!(&err, mssql::error::Error::Conversion(m) if m.contains(message)),
            "{sql}: {err:?}"
        );
        still_usable(&mut conn).await?;
    }

    // A server error part-way through.
    let err = copy(
        &mut conn,
        "SELECT CAST(N'a' AS nvarchar(10)) UNION ALL SELECT CAST(1 / 0 AS nvarchar(10))",
    )
    .await
    .unwrap_err();
    assert!(matches!(err, mssql::error::Error::Server(_)), "{err:?}");
    still_usable(&mut conn).await?;

    // After an item has been read.
    let mut stream = conn
        .simple_query("SELECT N'a' UNION ALL SELECT N'b'")
        .await?;
    stream.try_next().await?;
    let err = stream.copy_raw_into(&mut Vec::new()).await.unwrap_err();
    assert!(
        matches!(&err, mssql::error::Error::Conversion(m) if m.contains("before reading")),
        "{err:?}"
    );
    still_usable(&mut conn).await
}

/// A writer that takes `delay` to accept each write.
struct SlowWriter {
    delay: Duration,
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    written: Vec<u8>,
}

impl AsyncWrite for SlowWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let delay = self.delay;
        let sleep = self
            .sleep
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(delay)));
        if sleep.as_mut().poll(cx).is_pending() {
            return Poll::Pending;
        }
        self.sleep = None;
        self.written.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// The command timeout bounds waiting on the server, not on the writer:
/// writes slower than the timeout don't trip it. The timeout is loose
/// enough that a slow CI machine answering the query doesn't trip it
/// either; a 300 ms bound did once on a macOS runner.
#[tokio::test]
async fn a_slow_writer_does_not_trip_the_command_timeout() -> mssql::Result<()> {
    let mut conn = connect_with(|c| c.command_timeout(Some(Duration::from_secs(2)))).await?;
    let mut writer = SlowWriter {
        delay: Duration::from_millis(2500),
        sleep: None,
        written: Vec::new(),
    };
    conn.simple_query("SELECT value FROM STRING_SPLIT(N'a,b,c', N',') ORDER BY value")
        .await?
        .copy_raw_into(&mut writer)
        .await?;
    assert_eq!(writer.written, utf16le("abc"));
    assert!(!conn.is_broken());
    still_usable(&mut conn).await
}

const SPLIT_JSON: &str = "SELECT REPLICATE(CAST(N'a' AS nvarchar(max)), 2026) \
     + REPLICATE(CAST(N'😀' AS nvarchar(max)), 6) AS v \
     FOR JSON PATH, WITHOUT_ARRAY_WRAPPER";
const SPLIT_XML: &str = "SELECT REPLICATE(CAST(N'a' AS nvarchar(max)), 2024) \
     + REPLICATE(CAST(N'😀' AS nvarchar(max)), 6) AS v FOR XML PATH('row')";

/// A writer that records each write separately.
#[derive(Default)]
struct Writes(Vec<Vec<u8>>);

impl AsyncWrite for Writes {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.0.push(buf.to_vec());
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

async fn copy_utf8(conn: &mut Client, sql: &str) -> mssql::Result<Writes> {
    let mut output = Writes::default();
    let written = conn
        .simple_query(sql)
        .await?
        .copy_utf8_into(&mut output)
        .await?;
    assert_eq!(
        written,
        u64::try_from(output.0.concat().len()).unwrap(),
        "{sql}"
    );
    Ok(output)
}

/// `copy_utf8_into` joins the surrogate halves that #476's reproductions
/// split across rows, under either decoding setting, and writes the
/// document one row at a time rather than all at the end.
#[tokio::test]
async fn utf8_copy_joins_split_surrogate_pairs() -> mssql::Result<()> {
    let cases = [
        (
            SPLIT_JSON,
            format!("{{\"v\":\"{}{}\"}}", "a".repeat(2026), "😀".repeat(6)),
        ),
        (
            SPLIT_XML,
            format!("<row><v>{}{}</v></row>", "a".repeat(2024), "😀".repeat(6)),
        ),
    ];
    for lossy in [false, true] {
        let mut conn = connect_with(|c| c.lossy_utf16_decoding(lossy)).await?;
        for (sql, expected) in &cases {
            let writes = copy_utf8(&mut conn, sql).await?;
            assert!(writes.0.len() > 1, "one write per row: {sql}");
            assert_eq!(String::from_utf8(writes.0.concat()).unwrap(), *expected);
            still_usable(&mut conn).await?;
        }
    }
    Ok(())
}

/// A larger multi-row document gives the same text as decoding the raw
/// UTF-16 copy in one piece.
#[tokio::test]
async fn utf8_copy_matches_the_raw_copy() -> mssql::Result<()> {
    let sql = "SELECT TOP (2000) name, object_id, N'é😀' AS e \
               FROM sys.all_objects ORDER BY object_id FOR JSON PATH";
    let mut conn = connect().await?;
    let raw = copy(&mut conn, sql).await?;
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    let expected = String::from_utf16(&units).expect("valid UTF-16");
    let writes = copy_utf8(&mut conn, sql).await?;
    assert!(writes.0.len() > 1, "the document spans rows");
    assert_eq!(String::from_utf8(writes.0.concat()).unwrap(), expected);
    Ok(())
}

#[tokio::test]
async fn utf8_copy_rejects_what_it_cannot_transcode() -> mssql::Result<()> {
    let mut conn = connect().await?;
    for (sql, message) in [
        (
            "SELECT CAST(0x0102 AS varbinary(10))",
            "nchar, nvarchar and ntext",
        ),
        ("SELECT CAST('a' AS varchar(10))", "supports only"),
        ("SELECT CAST(NULL AS nvarchar(10))", "NULL"),
        ("SELECT N'a', N'b'", "exactly one column"),
    ] {
        let err = copy_utf8(&mut conn, sql).await.err().expect(sql);
        assert!(
            matches!(&err, mssql::error::Error::Conversion(m) if m.contains(message)),
            "{sql}: {err:?}"
        );
        still_usable(&mut conn).await?;
    }

    // A lone high surrogate at the end, and a lone low one in the middle,
    // even with lossy decoding on.
    let mut conn = connect_with(|c| c.lossy_utf16_decoding(true)).await?;
    for sql in [
        "SELECT CAST(0x61003DD8 AS nvarchar(2))",
        "SELECT CAST(0x610000DE6200 AS nvarchar(3))",
    ] {
        let err = copy_utf8(&mut conn, sql).await.err().expect(sql);
        assert!(
            matches!(&err, mssql::error::Error::Encoding(_)),
            "{sql}: {err:?}"
        );
        still_usable(&mut conn).await?;
    }
    Ok(())
}
