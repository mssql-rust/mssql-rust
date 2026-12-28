use crate::{error::Error, sql_read_bytes::SqlReadBytes, ColumnData};

// A non-finite float has no SQL or JSON representation. In particular,
// serde_json would otherwise turn Some(NaN) into an indistinguishable NULL.
macro_rules! finite_float {
    ($module:ident, $float:ty, $variant:ident) => {
        pub(super) mod $module {
            use super::*;
            #[cfg(feature = "serde")]
            use serde::{Deserialize, Serialize};

            pub(crate) fn decode(value: $float) -> crate::Result<ColumnData<'static>> {
                if !value.is_finite() {
                    return Err(Error::Protocol("non-finite float".into()));
                }
                Ok(ColumnData::$variant(Some(value)))
            }

            #[cfg(feature = "serde")]
            pub(crate) fn serialize<S: serde::Serializer>(
                value: &Option<$float>,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                if value.is_some_and(|v| !v.is_finite()) {
                    return Err(serde::ser::Error::custom("non-finite float"));
                }
                value.serialize(serializer)
            }

            #[cfg(feature = "serde")]
            pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Option<$float>, D::Error> {
                let value = Option::<$float>::deserialize(deserializer)?;
                if value.is_some_and(|v| !v.is_finite()) {
                    return Err(serde::de::Error::custom("non-finite float"));
                }
                Ok(value)
            }
        }
    };
}

finite_float!(finite32, f32, F32);
finite_float!(finite64, f64, F64);

pub(crate) async fn decode<R>(src: &mut R, type_len: usize) -> crate::Result<ColumnData<'static>>
where
    R: SqlReadBytes + Unpin,
{
    let len = usize::from(src.read_u8().await?);

    let res = match (len, type_len) {
        (0, 4) => ColumnData::F32(None),
        (0, 8) => ColumnData::F64(None),
        (4, 4) => finite32::decode(src.read_f32_le().await?)?,
        (8, 8) => finite64::decode(src.read_f64_le().await?)?,
        _ => {
            return Err(Error::Protocol(
                format!("floatn: invalid length {len} for width {type_len}").into(),
            ))
        }
    };

    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{sql_read_bytes::test_utils::IntoSqlReadBytes, FixedLenType};
    use bytes::BytesMut;

    #[tokio::test]
    async fn reject_nonfinite_fixed_and_variable_floats() {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for (ty, bytes) in [
                (FixedLenType::Float4, value.to_le_bytes().to_vec()),
                (
                    FixedLenType::Float8,
                    f64::from(value).to_le_bytes().to_vec(),
                ),
            ] {
                let mut raw = BytesMut::from(&bytes[..]).into_sql_read_bytes();
                assert!(super::super::fixed_len::decode(&mut raw, &ty)
                    .await
                    .is_err());
                let mut prefixed = BytesMut::from(&[bytes.len() as u8][..]);
                prefixed.extend_from_slice(&bytes);
                assert!(decode(&mut prefixed.into_sql_read_bytes(), bytes.len())
                    .await
                    .is_err());
            }
        }
    }
}
