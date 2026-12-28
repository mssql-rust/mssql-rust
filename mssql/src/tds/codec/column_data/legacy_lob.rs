//! TEXT, NTEXT and IMAGE share a text pointer, timestamp and byte count.

use crate::{error::Error, sql_read_bytes::SqlReadBytes, ColumnData, VarLenContext, VarLenType};

pub(super) async fn read_bytes<R>(
    src: &mut R,
    ctx: &VarLenContext,
) -> crate::Result<Option<Vec<u8>>>
where
    R: SqlReadBytes + Unpin,
{
    let ptr_len = src.read_u8().await?;
    if ptr_len == 0 {
        return Ok(None);
    }
    for _ in 0..ptr_len {
        src.read_u8().await?;
    }
    src.read_u64_le().await?; // timestamp

    let len: usize = crate::num::convert_wire(src.read_u32_le().await?, "lob_length")?;
    let limit = ctx.len().min(super::MAX_LOB_SIZE);
    if len > limit {
        return Err(Error::Protocol(
            format!(
                "{:?}: value length {len} exceeds limit {limit}",
                ctx.r#type()
            )
            .into(),
        ));
    }
    if ctx.r#type() == VarLenType::NText && !len.is_multiple_of(2) {
        return Err(Error::Protocol("ntext: invalid length".into()));
    }

    // Grow in bounded windows as data arrives.
    let mut bytes = Vec::new();
    crate::sql_read_bytes::read_bytes_into(src, &mut bytes, len).await?;
    Ok(Some(bytes))
}

pub(super) async fn decode<R>(
    src: &mut R,
    ctx: &VarLenContext,
) -> crate::Result<ColumnData<'static>>
where
    R: SqlReadBytes + Unpin,
{
    let bytes = read_bytes(src, ctx).await?;
    if ctx.r#type() == VarLenType::Image {
        return Ok(ColumnData::Binary(bytes.map(Into::into)));
    }
    let Some(bytes) = bytes else {
        return Ok(ColumnData::String(None));
    };
    let text = if ctx.r#type() == VarLenType::NText {
        super::string::decode_utf16le(&bytes, src.context().lossy_utf16_decoding(), "ntext")?
    } else {
        let collation = ctx
            .collation()
            .ok_or_else(|| Error::Protocol("text column without a collation".into()))?;
        collation
            .codec()?
            .decode_with(&bytes, src.context().lossy_codepage_decoding())?
    };
    Ok(ColumnData::String(Some(text.into())))
}
