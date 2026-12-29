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
                if let Some(table) = parts.last().filter(|n| n.starts_with('#')) {
                    let table = quote_identifier(table).replace('\'', "''");
                    (
                        "tempdb.".to_owned(),
                        format!("OBJECT_ID(N'tempdb..{table}')"),
                    )
                } else {
                    let name = name.replace('\'', "''");
                    let catalog = parts
                        .iter()
                        .rev()
                        .nth(2)
                        .filter(|n| !n.is_empty())
                        .map(|n| format!("{}.", quote_identifier(n)))
                        .unwrap_or_default();
                    (catalog, format!("OBJECT_ID(N'{name}')"))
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
            ("dbo.t", "sys.columns WHERE object_id = OBJECT_ID(N'dbo.t')"),
            (
                "[my]]db]..[it's]",
                "[my]]db].sys.columns WHERE object_id = OBJECT_ID(N'[my]]db]..[it''s]')",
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
            assert!(ColumnSource::Table(name).sql().ends_with(expected));
        }
        assert!(ColumnSource::TableType("[dbo].[it's]")
            .sql()
            .contains("TYPE_ID(N'[dbo].[it''s]')"));
    }
}
