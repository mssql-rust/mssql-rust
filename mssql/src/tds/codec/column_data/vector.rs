use std::borrow::Cow;

use crate::{sql_read_bytes::SqlReadBytes, vector::Vector, ColumnData};

/// Reads a `vector` value: a `u16` length (`0xFFFF` is NULL), then the
/// binary form, which must be exactly `size` bytes, the column's declared
/// size.
pub(crate) async fn decode<R>(src: &mut R, size: u16) -> crate::Result<ColumnData<'static>>
where
    R: SqlReadBytes + Unpin,
{
    let len = src.read_u16_le().await?;
    if len == 0xffff {
        return Ok(ColumnData::Vector(None));
    }
    if len != size {
        return Err(crate::Error::Protocol(
            format!("a vector value of {len} bytes in a column of {size}").into(),
        ));
    }
    let mut data = Vec::new();
    crate::sql_read_bytes::read_bytes_into(src, &mut data, usize::from(len)).await?;
    Ok(ColumnData::Vector(Some(Cow::Owned(
        Vector::decode_payload(&data)?,
    ))))
}

/// Writes a `vector` value with its `u16` length, or a NULL.
pub(crate) fn encode(dst: &mut impl bytes::BufMut, value: Option<&Vector>) -> crate::Result<()> {
    match value {
        None => dst.put_u16_le(0xffff),
        Some(vector) => {
            dst.put_u16_le(vector.encoded_len()?);
            vector.encode_payload(dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;
    use bytes::BytesMut;

    #[tokio::test]
    async fn round_trips_a_value_and_null() {
        let vector = Vector::new(vec![0.5, -1.25, 3.0]).unwrap();
        let size = vector.encoded_len().unwrap();

        let mut buf = BytesMut::new();
        encode(&mut buf, Some(&vector)).unwrap();
        let data = decode(&mut buf.into_sql_read_bytes(), size).await.unwrap();
        assert_eq!(data, ColumnData::Vector(Some(Cow::Owned(vector))));

        let mut buf = BytesMut::new();
        encode(&mut buf, None).unwrap();
        let data = decode(&mut buf.into_sql_read_bytes(), size).await.unwrap();
        assert_eq!(data, ColumnData::Vector(None));
    }

    #[tokio::test]
    async fn a_value_of_another_size_than_the_column_is_rejected() {
        let vector = Vector::new(vec![1.0, 2.0]).unwrap();
        let mut buf = BytesMut::new();
        encode(&mut buf, Some(&vector)).unwrap();
        let err = decode(&mut buf.into_sql_read_bytes(), 8 + 3 * 4)
            .await
            .unwrap_err();
        assert!(matches!(err, crate::Error::Protocol(_)), "{err:?}");
    }
}
