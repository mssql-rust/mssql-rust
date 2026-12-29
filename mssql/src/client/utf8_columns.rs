//! Without UTF8_SUPPORT the server reports UTF-8 char(n) and varchar(n)
//! as nvarchar(n), or nvarchar(max) above 4000 bytes. That metadata
//! describes SELECT results but loses the byte limit for writes.

use super::{column_by_name, quote_identifier, split_multipart_identifier, Client};
use crate::{error::Error, MetaDataColumn, SqlReadBytes, TypeInfo, VarLenContext, VarLenType};
use futures_util::io::{AsyncRead, AsyncWrite};

pub(super) enum ColumnSource<'a> {
    Table(&'a str),
    TableType(&'a str),
}

impl ColumnSource<'_> {
    fn sql(&self) -> String {
        let (catalog, object_id) = match self {
            Self::TableType(name) => {
                let name = name.replace('\'', "''");
                (
                    String::new(),
                    format!(
                        "(SELECT type_table_object_id FROM sys.table_types \
                         WHERE user_type_id = TYPE_ID(N'{name}'))"
                    ),
                )
            }
            Self::Table(name) => {
                let parts = split_multipart_identifier(name);
                let table_name = parts.last().map(String::as_str).unwrap_or("");
                if table_name.starts_with('#') {
                    let table = quote_identifier(table_name).replace('\'', "''");
                    (
                        "tempdb.".to_owned(),
                        format!("OBJECT_ID(N'tempdb..{table}')"),
                    )
                } else {
                    let schema = parts.iter().rev().nth(1).map(String::as_str).unwrap_or("");
                    let catalog = parts.iter().rev().nth(2).map(String::as_str).unwrap_or("");
                    let quote_literal = |part: &str| {
                        if part.is_empty() {
                            String::new()
                        } else {
                            quote_identifier(part).replace('\'', "''")
                        }
                    };
                    let catalog_prefix = if catalog.is_empty() {
                        String::new()
                    } else {
                        format!("{}.", quote_identifier(catalog))
                    };
                    // `OBJECT_ID` accepts at most 3 parts, so drop any server prefix.
                    let target = if !catalog.is_empty() {
                        format!(
                            "{}.{}.{}",
                            quote_literal(catalog),
                            quote_literal(schema),
                            quote_literal(table_name)
                        )
                    } else if !schema.is_empty() {
                        format!("{}.{}", quote_literal(schema), quote_literal(table_name))
                    } else {
                        quote_literal(table_name)
                    };
                    (catalog_prefix, format!("OBJECT_ID(N'{target}')"))
                }
            }
        };
        // Keep all names so exact matches win in case-sensitive databases.
        format!(
            "SELECT name, system_type_id, max_length FROM {catalog}sys.columns \
             WHERE object_id = {object_id}"
        )
    }
}

// A genuine nvarchar can have the same collation and must stay UTF-16.
// Leave varchar(max) on its existing unbounded path too.
fn bounded_char(id: u8, len: i16) -> crate::Result<Option<(VarLenType, usize)>> {
    let ty = match VarLenType::try_from(id) {
        Ok(VarLenType::BigVarChar) if len == -1 => return Ok(None),
        Ok(ty @ (VarLenType::BigChar | VarLenType::BigVarChar)) => ty,
        _ => return Ok(None),
    };
    let width = usize::try_from(len)
        .ok()
        .filter(|len| (1..=8000).contains(len))
        .ok_or(Error::Protocol("invalid UTF-8 column length".into()))?;
    Ok(Some((ty, width)))
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Client<S> {
    pub(super) async fn restore_utf8_columns(
        &mut self,
        columns: &mut [MetaDataColumn<'_>],
        source: ColumnSource<'_>,
    ) -> crate::Result<()> {
        let converted = |column: &MetaDataColumn<'_>| {
            matches!(&column.base.ty, TypeInfo::VarLenSized(ctx)
                if ctx.r#type() == VarLenType::NVarchar
                    && ctx.collation().is_some_and(|c| c.is_utf8()))
        };
        if self.connection.context().utf8_negotiated() || !columns.iter().any(converted) {
            return Ok(());
        }

        let rows = self
            .simple_query(source.sql())
            .await?
            .into_first_result()
            .await?;
        let mut widths = Vec::new();
        for row in &rows {
            let (Some(name), Some(id), Some(len)) = (
                row.try_get::<&str, _>(0)?,
                row.try_get::<u8, _>(1)?,
                row.try_get::<i16, _>(2)?,
            ) else {
                return Err(Error::Protocol("missing UTF-8 column metadata".into()));
            };
            widths.push((name.to_owned(), (id, len)));
        }
        for column in columns {
            if !converted(column) {
                continue;
            }
            let &(id, len) = column_by_name(&column.col_name, &widths).ok_or(Error::BulkInput(
                "cannot determine UTF-8 column width".into(),
            ))?;
            if let (TypeInfo::VarLenSized(ctx), Some((ty, width))) =
                (&column.base.ty, bounded_char(id, len)?)
            {
                column.base.ty =
                    TypeInfo::VarLenSized(VarLenContext::new(ty, width, ctx.collation()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bounded_character_columns_have_byte_limits() {
        for ty in [VarLenType::BigChar, VarLenType::BigVarChar] {
            for len in [1, 4000, 4001, 8000] {
                assert_eq!(
                    bounded_char(ty.into(), len).unwrap(),
                    Some((ty, len.try_into().unwrap()))
                );
            }
            for len in [i16::MIN, -2, 0, 8001, i16::MAX] {
                assert!(bounded_char(ty.into(), len).is_err());
            }
        }
        assert!(bounded_char(175, -1).is_err());
        assert_eq!(bounded_char(167, -1).unwrap(), None);
        assert_eq!(bounded_char(231, 8).unwrap(), None);
    }

    #[test]
    fn catalog_queries_quote_names_and_resolve_temp_tables() {
        for (name, expected) in [
            ("t", "sys.columns WHERE object_id = OBJECT_ID(N'[t]')"),
            (
                "dbo.t",
                "sys.columns WHERE object_id = OBJECT_ID(N'[dbo].[t]')",
            ),
            (
                "[my]]db]..[it's]",
                "[my]]db].sys.columns WHERE object_id = OBJECT_ID(N'[my]]db]..[it''s]')",
            ),
            (
                "srv.db.s.t",
                "[db].sys.columns WHERE object_id = OBJECT_ID(N'[db].[s].[t]')",
            ),
            (
                "[my'srv].[my]]db].[s].[it's]",
                "[my]]db].sys.columns WHERE object_id = OBJECT_ID(N'[my]]db].[s].[it''s]')",
            ),
            (
                "tempdb..[#t]",
                "tempdb.sys.columns WHERE object_id = OBJECT_ID(N'tempdb..[#t]')",
            ),
            (
                "[##it's]]x]",
                "tempdb.sys.columns WHERE object_id = OBJECT_ID(N'tempdb..[##it''s]]x]')",
            ),
        ] {
            let sql = ColumnSource::Table(name).sql();
            assert!(sql.ends_with(expected), "{name} -> {sql}");
        }
        assert!(ColumnSource::TableType("[dbo].[it's]")
            .sql()
            .contains("TYPE_ID(N'[dbo].[it''s]')"));
    }

    mod restore_tests {
        use super::*;
        use crate::client::connection::Connection;
        use crate::tds::codec::{
            BaseMetaDataColumn, Encode, FeatureAck, MetaDataColumn, PacketStatus, TokenColMetaData,
        };
        use crate::tds::Collation;
        use crate::{PacketType, TokenType};
        use bytes::{BufMut, BytesMut};
        use enumflags2::BitFlags;
        use std::borrow::Cow;
        use std::io;
        use std::pin::Pin;
        use std::task::{Context as TaskContext, Poll};

        const HEADER_BYTES: usize = 8;

        struct ReplyIo {
            reply: Vec<u8>,
            pos: usize,
            written: Vec<u8>,
        }

        impl ReplyIo {
            fn from_payload(payload: &[u8]) -> Self {
                let len = u16::try_from(HEADER_BYTES + payload.len()).unwrap();
                let mut reply = vec![
                    PacketType::TabularResult as u8,
                    PacketStatus::EndOfMessage as u8,
                    (len >> 8) as u8,
                    len as u8,
                    0,
                    0,
                    1,
                    0,
                ];
                reply.extend_from_slice(payload);
                Self {
                    reply,
                    pos: 0,
                    written: Vec::new(),
                }
            }
        }

        impl AsyncRead for ReplyIo {
            fn poll_read(
                mut self: Pin<&mut Self>,
                _cx: &mut TaskContext<'_>,
                buf: &mut [u8],
            ) -> Poll<io::Result<usize>> {
                let remaining = &self.reply[self.pos..];
                let count = remaining.len().min(buf.len());
                buf[..count].copy_from_slice(&remaining[..count]);
                self.pos += count;
                Poll::Ready(Ok(count))
            }
        }

        impl AsyncWrite for ReplyIo {
            fn poll_write(
                mut self: Pin<&mut Self>,
                _cx: &mut TaskContext<'_>,
                buf: &[u8],
            ) -> Poll<io::Result<usize>> {
                self.written.extend_from_slice(buf);
                Poll::Ready(Ok(buf.len()))
            }

            fn poll_flush(self: Pin<&mut Self>, _cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
                Poll::Ready(Ok(()))
            }

            fn poll_close(self: Pin<&mut Self>, _cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
                Poll::Ready(Ok(()))
            }
        }

        fn utf8_collation() -> Collation {
            Collation::new(0x0409 | (1 << 26), 0)
        }

        fn utf8_col(name: &'static str, len: usize) -> MetaDataColumn<'static> {
            MetaDataColumn {
                base: BaseMetaDataColumn {
                    flags: BitFlags::empty(),
                    ty: TypeInfo::VarLenSized(VarLenContext::new(
                        VarLenType::NVarchar,
                        len,
                        Some(utf8_collation()),
                    )),
                },
                col_name: Cow::Borrowed(name),
            }
        }

        fn catalog_reply(rows: &[(Option<&str>, Option<u8>, Option<i16>)]) -> Vec<u8> {
            let meta = TokenColMetaData {
                columns: vec![
                    MetaDataColumn {
                        base: BaseMetaDataColumn {
                            flags: BitFlags::empty(),
                            ty: TypeInfo::VarLenSized(VarLenContext::new(
                                VarLenType::NVarchar,
                                128,
                                Some(Collation::new(0x0409, 0x34)),
                            )),
                        },
                        col_name: Cow::Borrowed("name"),
                    },
                    MetaDataColumn {
                        base: BaseMetaDataColumn {
                            flags: BitFlags::empty(),
                            ty: TypeInfo::VarLenSized(VarLenContext::new(
                                VarLenType::Intn,
                                1,
                                None,
                            )),
                        },
                        col_name: Cow::Borrowed("system_type_id"),
                    },
                    MetaDataColumn {
                        base: BaseMetaDataColumn {
                            flags: BitFlags::empty(),
                            ty: TypeInfo::VarLenSized(VarLenContext::new(
                                VarLenType::Intn,
                                2,
                                None,
                            )),
                        },
                        col_name: Cow::Borrowed("max_length"),
                    },
                ],
            };
            let mut payload = BytesMut::new();
            meta.encode(&mut payload).unwrap();
            for (name, id, max_len) in rows {
                payload.put_u8(TokenType::Row as u8);
                match name {
                    None => payload.put_u16_le(0xFFFF),
                    Some(text) => {
                        let utf16: Vec<u16> = text.encode_utf16().collect();
                        payload.put_u16_le(u16::try_from(utf16.len() * 2).unwrap());
                        for unit in utf16 {
                            payload.put_u16_le(unit);
                        }
                    }
                }
                match id {
                    None => payload.put_u8(0),
                    Some(v) => {
                        payload.put_u8(1);
                        payload.put_u8(*v);
                    }
                }
                match max_len {
                    None => payload.put_u8(0),
                    Some(v) => {
                        payload.put_u8(2);
                        payload.put_i16_le(*v);
                    }
                }
            }
            payload.put_u8(TokenType::Done as u8);
            payload.put_u16_le(0);
            payload.put_u16_le(0);
            payload.put_u64_le(rows.len() as u64);
            payload.to_vec()
        }

        #[tokio::test]
        async fn returns_early_when_utf8_negotiated_or_no_utf8_columns() {
            // No UTF-8 columns: 0 bytes written.
            let mut client = Client {
                connection: Connection::in_memory(),
            };
            let mut plain = vec![MetaDataColumn {
                base: BaseMetaDataColumn {
                    flags: BitFlags::empty(),
                    ty: TypeInfo::VarLenSized(VarLenContext::new(
                        VarLenType::NVarchar,
                        8,
                        Some(Collation::new(0x0409, 0x34)),
                    )),
                },
                col_name: Cow::Borrowed("plain"),
            }];
            client
                .restore_utf8_columns(&mut plain, ColumnSource::Table("dbo.t"))
                .await
                .unwrap();
            assert_eq!(client.connection.bytes_written(), 0);

            // utf8_negotiated() == true: 0 bytes written even with fUTF8 NVarchar.
            let mut client = Client {
                connection: Connection::in_memory(),
            };
            client
                .connection
                .context_mut()
                .note_feature_ack(&FeatureAck::Utf8Support(true));
            let mut cols = vec![utf8_col("c", 4)];
            client
                .restore_utf8_columns(&mut cols, ColumnSource::Table("dbo.t"))
                .await
                .unwrap();
            assert_eq!(client.connection.bytes_written(), 0);
        }

        #[tokio::test]
        async fn restores_bounded_char_and_varchar_leaving_nvarchar_and_max() {
            let reply = catalog_reply(&[
                (Some("c4"), Some(VarLenType::BigChar.into()), Some(4)),
                (
                    Some("v4001"),
                    Some(VarLenType::BigVarChar.into()),
                    Some(4001),
                ),
                (Some("nv"), Some(231), Some(8)),
                (Some("vmax"), Some(VarLenType::BigVarChar.into()), Some(-1)),
            ]);
            let mut client = Client {
                connection: Connection::from_test_stream(ReplyIo::from_payload(&reply)),
            };
            let mut cols = vec![
                MetaDataColumn {
                    base: BaseMetaDataColumn {
                        flags: BitFlags::empty(),
                        ty: TypeInfo::FixedLen(crate::tds::codec::FixedLenType::Int4),
                    },
                    col_name: Cow::Borrowed("id"),
                },
                utf8_col("c4", 4),
                utf8_col("v4001", usize::MAX),
                utf8_col("nv", 8),
                utf8_col("vmax", usize::MAX),
            ];
            client
                .restore_utf8_columns(&mut cols, ColumnSource::Table("srv.db.dbo.t"))
                .await
                .unwrap();

            assert!(matches!(
                cols[0].base.ty,
                TypeInfo::FixedLen(crate::tds::codec::FixedLenType::Int4)
            ));
            match &cols[1].base.ty {
                TypeInfo::VarLenSized(ctx) => {
                    assert_eq!(ctx.r#type(), VarLenType::BigChar);
                    assert_eq!(ctx.len(), 4);
                }
                other => panic!("unexpected c4 type: {other:?}"),
            }
            match &cols[2].base.ty {
                TypeInfo::VarLenSized(ctx) => {
                    assert_eq!(ctx.r#type(), VarLenType::BigVarChar);
                    assert_eq!(ctx.len(), 4001);
                }
                other => panic!("unexpected v4001 type: {other:?}"),
            }
            match &cols[3].base.ty {
                TypeInfo::VarLenSized(ctx) => {
                    assert_eq!(ctx.r#type(), VarLenType::NVarchar);
                    assert_eq!(ctx.len(), 8);
                }
                other => panic!("unexpected nv type: {other:?}"),
            }
            match &cols[4].base.ty {
                TypeInfo::VarLenSized(ctx) => {
                    assert_eq!(ctx.r#type(), VarLenType::NVarchar);
                    assert_eq!(ctx.len(), usize::MAX);
                }
                other => panic!("unexpected vmax type: {other:?}"),
            }
        }

        #[tokio::test]
        async fn errors_on_null_metadata_or_missing_column_row() {
            let null_reply = catalog_reply(&[(Some("c"), None, Some(4))]);
            let mut client = Client {
                connection: Connection::from_test_stream(ReplyIo::from_payload(&null_reply)),
            };
            let mut cols = vec![utf8_col("c", 4)];
            let err = client
                .restore_utf8_columns(&mut cols, ColumnSource::Table("dbo.t"))
                .await
                .unwrap_err();
            assert!(
                matches!(err, Error::Protocol(ref msg) if msg.contains("missing UTF-8 column metadata")),
                "{err:?}"
            );

            let empty_reply = catalog_reply(&[]);
            let mut client = Client {
                connection: Connection::from_test_stream(ReplyIo::from_payload(&empty_reply)),
            };
            let mut cols = vec![utf8_col("c", 4)];
            let err = client
                .restore_utf8_columns(&mut cols, ColumnSource::Table("dbo.t"))
                .await
                .unwrap_err();
            assert!(
                matches!(err, Error::BulkInput(ref msg) if msg.contains("cannot determine UTF-8 column width")),
                "{err:?}"
            );
        }
    }
}
