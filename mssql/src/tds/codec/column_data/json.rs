use std::borrow::Cow;

use crate::{sql_read_bytes::SqlReadBytes, ColumnData};

/// Reads a `json` value, text in PLP chunks, as a string.
///
/// The server picks the encoding from what the session negotiated: UTF-8
/// when UTF8_SUPPORT was acknowledged, UTF-16LE otherwise. Both were seen
/// on SQL Server 2025 CU11 (17.0.5065), and the type byte arrives whether
/// or not JSONSUPPORT was negotiated, so it is decoded either way. The bytes
/// are never guessed at.
pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<ColumnData<'static>>
where
    R: SqlReadBytes + Unpin,
{
    let Some(data) = super::plp::decode(src, usize::MAX).await? else {
        return Ok(ColumnData::String(None));
    };
    Ok(ColumnData::String(Some(Cow::Owned(decode_text(
        data,
        src.context().utf8_negotiated(),
        src.context().lossy_utf16_decoding(),
    )?))))
}

fn decode_text(data: Vec<u8>, utf8: bool, lossy_utf16: bool) -> crate::Result<String> {
    if utf8 {
        return String::from_utf8(data)
            .map_err(|_| crate::Error::Encoding("a json value is not valid UTF-8".into()));
    }
    if !data.len().is_multiple_of(2) {
        return Err(crate::Error::Protocol(
            "a json value has an odd number of UTF-16 bytes".into(),
        ));
    }
    super::string::decode_utf16le(&data, lossy_utf16, "json")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"{"name":"ação 中"}"#;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn the_negotiated_encoding_decides() {
        assert_eq!(decode_text(TEXT.into(), true, false).unwrap(), TEXT);
        assert_eq!(decode_text(utf16(TEXT), false, false).unwrap(), TEXT);
        // No guessing: UTF-16 bytes on a UTF-8 session are an error, not
        // text decoded some other way.
        assert!(decode_text(utf16(TEXT), true, false).is_err());
        assert!(matches!(
            decode_text(vec![0x7b, 0x00, 0x7d], false, false),
            Err(crate::Error::Protocol(_))
        ));
    }

    #[test]
    fn a_lone_surrogate_is_an_error_unless_lossy() {
        let mut bytes = utf16("[\"");
        bytes.extend_from_slice(&0xD800u16.to_le_bytes());
        bytes.extend(utf16("\"]"));
        assert!(decode_text(bytes.clone(), false, false).is_err());
        assert_eq!(decode_text(bytes, false, true).unwrap(), "[\"\u{FFFD}\"]");
    }

    #[tokio::test]
    async fn values_arrive_in_plp_chunks_and_null_is_none() {
        use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;

        // Unknown total length, two chunks, terminator.
        let bytes = utf16(TEXT);
        let (first, second) = bytes.split_at(6);
        let mut wire = bytes::BytesMut::new();
        wire.extend_from_slice(&0xffff_ffff_ffff_fffe_u64.to_le_bytes());
        for chunk in [first, second] {
            wire.extend_from_slice(&u32::try_from(chunk.len()).unwrap().to_le_bytes());
            wire.extend_from_slice(chunk);
        }
        wire.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            decode(&mut wire.into_sql_read_bytes()).await.unwrap(),
            ColumnData::String(Some(TEXT.into()))
        );

        let mut wire = bytes::BytesMut::new();
        wire.extend_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(
            decode(&mut wire.into_sql_read_bytes()).await.unwrap(),
            ColumnData::String(None)
        );
    }
}
