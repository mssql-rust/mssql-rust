use std::borrow::Cow;

use byteorder::{ByteOrder, LittleEndian};

use crate::{error::Error, sql_read_bytes::SqlReadBytes, tds::Collation, VarLenType};

pub(crate) async fn decode<R>(
    src: &mut R,
    ty: VarLenType,
    len: usize,
    collation: Option<Collation>,
) -> crate::Result<Option<Cow<'static, str>>>
where
    R: SqlReadBytes + Unpin,
{
    use VarLenType::*;

    let data = super::plp::decode(src, len).await?;

    match (data, ty) {
        // Codepages other than UTF
        (Some(buf), BigChar) | (Some(buf), BigVarChar) => {
            // TypeInfo::decode always reads a collation for these types, so
            // this is unreachable from server bytes; error rather than panic.
            let collation = collation
                .as_ref()
                .ok_or_else(|| Error::Protocol("char/varchar column without a collation".into()))?;
            let lossy = src.context().lossy_codepage_decoding();
            let s = collation.codec()?.decode_with(buf.as_ref(), lossy)?;

            Ok(Some(s.into()))
        }
        // UTF-16
        (Some(buf), _) => {
            if buf.len() % 2 != 0 {
                return Err(Error::Protocol("nvarchar: invalid plp length".into()));
            }

            let value = match ty {
                NChar | NVarchar => {
                    decode_utf16le(&buf, src.context().lossy_utf16_decoding(), "nvarchar")?
                }
                _ => {
                    let buf: Vec<_> = buf.chunks(2).map(LittleEndian::read_u16).collect();
                    String::from_utf16(&buf)?
                }
            };
            Ok(Some(value.into()))
        }
        _ => Ok(None),
    }
}

/// Decodes UTF-16LE text from `nchar`/`nvarchar`, `ntext` or a `sql_variant`
/// holding either. The caller has already rejected an odd byte length, which
/// is a framing error in both modes.
///
/// Strict by default: an unpaired surrogate is [`Error::Encoding`], since
/// replacing it would hand back text the server never stored. That includes
/// `FOR JSON` and `FOR XML` output, which SQL Server splits across rows,
/// sometimes inside a surrogate pair (upstream Tiberius #476). With `lossy`
/// (`Config::lossy_utf16_decoding`), each invalid unit becomes U+FFFD.
pub(crate) fn decode_utf16le(bytes: &[u8], lossy: bool, what: &str) -> crate::Result<String> {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c));
    if lossy {
        return Ok(char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect());
    }
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| {
            Error::Encoding(
                format!(
                    "invalid UTF-16 (an unpaired surrogate) in an {what} value; \
                     for FOR JSON or FOR XML output split across rows, use \
                     QueryStream::copy_raw_into, or set \
                     Config::lossy_utf16_decoding to replace it with U+FFFD"
                )
                .into(),
            )
        })
}
