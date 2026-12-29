mod binary;
mod bit;
mod bytes_mut_with_type_info;
mod column_type;
#[cfg(feature = "tds73")]
mod date;
#[cfg(feature = "tds73")]
mod datetime2;
mod datetimen;
#[cfg(feature = "tds73")]
mod datetimeoffsetn;
mod fixed_len;
mod float;
mod guid;
mod int;
mod json;
mod legacy_lob;
mod money;
pub(crate) use money::{scaled_to_f64, scaled_to_numeric};
mod plp;
mod sql_variant;
mod string;
pub(crate) use string::Utf16ToUtf8;
#[cfg(feature = "tds73")]
mod time;
mod var_len;
mod vector;
mod xml;

use super::{Encode, FixedLenType, TypeInfo, VarLenContext, VarLenType};
use crate::num::convert;
#[cfg(feature = "tds73")]
use crate::tds::time::{Date, DateTime2, DateTimeOffset, Time};
use crate::{
    tds::{time::DateTime, time::SmallDateTime, vector::Vector, xml::XmlData, Numeric},
    FromSql, FromSqlOwned, IntoSql, SqlReadBytes, ToSql,
};
use bytes::BufMut;
pub(crate) use bytes_mut_with_type_info::BytesMutWithTypeInfo;
use std::borrow::{BorrowMut, Cow};
use uuid::Uuid;

const MAX_NVARCHAR_SIZE: usize = 1 << 30;

/// Upper bound on one PLP (`(max)`) or legacy LOB value. SQL Server's limit for
/// `varchar(max)`/`varbinary(max)` is 2^31 - 1 bytes; an "unknown length" PLP
/// value has no chunk-count limit on the wire, so without this cap a hostile
/// server could stream chunks until the client runs out of memory. Ported
/// from upstream Tiberius 3e6afc3.
const MAX_LOB_SIZE: usize = 0x7fff_ffff; // i32::MAX

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
/// A container of a value that can be represented as a TDS value.
///
/// This enum is `#[non_exhaustive]`: match it with a wildcard arm.
pub enum ColumnData<'a> {
    /// 8-bit integer, unsigned.
    U8(Option<u8>),
    /// 16-bit integer, signed.
    I16(Option<i16>),
    /// 32-bit integer, signed.
    I32(Option<i32>),
    /// 64-bit integer, signed.
    I64(Option<i64>),
    /// 32-bit floating point number.
    F32(#[cfg_attr(feature = "serde", serde(with = "float::finite32"))] Option<f32>),
    /// 64-bit floating point number.
    F64(#[cfg_attr(feature = "serde", serde(with = "float::finite64"))] Option<f64>),
    /// Boolean.
    Bit(Option<bool>),
    /// A string value.
    String(Option<Cow<'a, str>>),
    /// A Guid (UUID) value.
    Guid(Option<Uuid>),
    /// Binary data.
    Binary(Option<Cow<'a, [u8]>>),
    /// Numeric value (a decimal).
    Numeric(Option<Numeric>),
    /// A `money` or `smallmoney` value, exactly: the wire's integer, in
    /// ten-thousandths (`12.3456` is `123456`). Read it as `f64` (rounded,
    /// as before 4.0) or exactly as [`Numeric`], `rust_decimal::Decimal` or
    /// `bigdecimal::BigDecimal`.
    Money(Option<i64>),
    /// XML data.
    Xml(Option<Cow<'a, XmlData>>),
    /// DateTime value.
    DateTime(Option<DateTime>),
    /// A small DateTime value.
    SmallDateTime(Option<SmallDateTime>),
    #[cfg(feature = "tds73")]
    #[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
    /// Time value.
    Time(Option<Time>),
    #[cfg(feature = "tds73")]
    #[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
    /// Date value.
    Date(Option<Date>),
    #[cfg(feature = "tds73")]
    #[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
    /// DateTime2 value.
    DateTime2(Option<DateTime2>),
    #[cfg(feature = "tds73")]
    #[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
    /// DateTime2 value with an offset.
    DateTimeOffset(Option<DateTimeOffset>),
    /// A `vector` (SQL Server 2025). Columns arrive as this only with
    /// [`Config::vector_support`](crate::Config::vector_support); without it
    /// they arrive as [`ColumnData::String`] holding JSON-array text. As a
    /// parameter it is sent in binary when the connection negotiated vectors,
    /// and as that text otherwise.
    Vector(Option<Cow<'a, Vector>>),
    /// A value that could not be converted to a SQL Server value, for
    /// example a date before 0001-01-01 given to a [`ToSql`] or [`IntoSql`]
    /// implementation (which cannot return an error). It carries the
    /// conversion error message.
    ///
    /// It is never encoded onto the wire: every entry point that sends a
    /// value (`Client::execute`, `query`, `call_procedure`, `Query`, bulk
    /// insert, table-valued parameters) fails with [`Error::Conversion`]
    /// carrying this message before anything is written. No date is ever
    /// clamped or substituted. Not part of the stable API; do not construct
    /// it.
    ///
    /// [`Error::Conversion`]: crate::Error::Conversion
    #[doc(hidden)]
    Invalid(Cow<'static, str>),
}

// Each UTF-16 unit accounts for one to three UTF-8 bytes. Count only
// ambiguous lengths and stop as soon as the bounded type cannot fit.
fn fits_nvarchar_4000(s: &str) -> bool {
    s.len() <= 4000 || (s.len() <= 12_000 && !s.is_ascii() && s.encode_utf16().nth(4000).is_none())
}

fn lob_length(bytes: usize, ty: &'static str) -> crate::Result<u32> {
    u32::try_from(bytes).map_err(|_| {
        crate::Error::BulkInput(format!("{ty} value exceeds the 32-bit length field").into())
    })
}

fn long_string_type_name(byte_len: usize) -> &'static str {
    if byte_len <= MAX_NVARCHAR_SIZE {
        "nvarchar(max)"
    } else {
        "ntext(max)"
    }
}

impl<'a> ColumnData<'a> {
    /// A [`ColumnData::Invalid`] carrying the message of a failed conversion.
    #[cfg(any(feature = "jiff", feature = "time"))]
    pub(crate) fn invalid(error: crate::Error) -> ColumnData<'a> {
        ColumnData::Invalid(match error {
            crate::Error::Conversion(message) => message,
            other => other.to_string().into(),
        })
    }

    /// The single pre-send check for values that can't be sent
    /// ([`ColumnData::Invalid`] and non-finite floats): every site that
    /// turns parameter or row values into wire bytes calls this (or
    /// [`reject_invalid_values`]) before anything is sent.
    pub(crate) fn reject_invalid(&self) -> crate::Result<()> {
        match self {
            ColumnData::Invalid(message) => Err(crate::Error::Conversion(message.clone())),
            // SQL Server has no documented wire encoding for a NaN or infinite
            // float: sending one comes back as a cryptic server error (#221).
            ColumnData::F32(Some(f)) if !f.is_finite() => Err(crate::Error::Conversion(
                format!("cannot send non-finite f32 value {f}").into(),
            )),
            ColumnData::F64(Some(f)) if !f.is_finite() => Err(crate::Error::Conversion(
                format!("cannot send non-finite f64 value {f}").into(),
            )),
            _ => Ok(()),
        }
    }

    pub(crate) fn type_name(&self) -> Cow<'static, str> {
        match self {
            ColumnData::U8(_) => "tinyint".into(),
            ColumnData::I16(_) => "smallint".into(),
            ColumnData::I32(_) => "int".into(),
            ColumnData::I64(_) => "bigint".into(),
            ColumnData::F32(_) => "float(24)".into(),
            ColumnData::F64(_) => "float(53)".into(),
            ColumnData::Bit(_) => "bit".into(),
            ColumnData::String(None) => "nvarchar(4000)".into(),
            ColumnData::String(Some(s)) if fits_nvarchar_4000(s) => "nvarchar(4000)".into(),
            ColumnData::String(Some(s)) => long_string_type_name(s.len()).into(),
            ColumnData::Guid(_) => "uniqueidentifier".into(),
            ColumnData::Binary(Some(ref b)) if b.len() <= 8000 => "varbinary(8000)".into(),
            ColumnData::Binary(_) => "varbinary(max)".into(),
            ColumnData::Numeric(Some(ref n)) => {
                format!("numeric({},{})", n.precision(), n.scale()).into()
            }
            ColumnData::Numeric(None) => "numeric".into(),
            ColumnData::Money(_) => "money".into(),
            ColumnData::Xml(_) => "xml".into(),
            ColumnData::DateTime(_) => "datetime".into(),
            ColumnData::SmallDateTime(_) => "smalldatetime".into(),
            #[cfg(feature = "tds73")]
            ColumnData::Time(_) => "time".into(),
            #[cfg(feature = "tds73")]
            ColumnData::Date(_) => "date".into(),
            #[cfg(feature = "tds73")]
            ColumnData::DateTime2(_) => "datetime2".into(),
            #[cfg(feature = "tds73")]
            ColumnData::DateTimeOffset(_) => "datetimeoffset".into(),
            ColumnData::Vector(Some(ref v)) => format!("vector({})", v.dimensions()).into(),
            // A NULL has no dimensions; it is sent like a NULL string.
            ColumnData::Vector(None) => "nvarchar(4000)".into(),
            ColumnData::Invalid(_) => "invalid".into(),
        }
    }

    /// The form of this value to send on a connection that did or didn't
    /// negotiate native vectors: without them, or for a NULL (which has no
    /// dimensions to declare), a vector goes as its JSON-array text, which
    /// SQL Server converts.
    pub(crate) fn for_negotiated(self, vectors: bool) -> Self {
        match self {
            ColumnData::Vector(Some(v)) if vectors => ColumnData::Vector(Some(v)),
            ColumnData::Vector(v) => ColumnData::String(v.map(|v| Cow::Owned(v.to_string()))),
            other => other,
        }
    }

    /// SQL Server converts an RPC OUTPUT result to the type sent by the
    /// caller. The initial value may be much shorter or less precise.
    pub(crate) fn output_type_info(&self) -> Option<TypeInfo> {
        #[cfg(feature = "tds73")]
        let full_scale = |ty| Some(TypeInfo::VarLenSized(VarLenContext::new(ty, 7, None)));
        match self {
            Self::String(Some(_)) => Some(TypeInfo::nvarchar_max()),
            Self::Binary(Some(_)) => Some(TypeInfo::varbinary_max()),
            // Only the caller knows the required decimal scale. Leave room
            // for every integer digit that fits alongside it.
            Self::Numeric(Some(n)) => Some(TypeInfo::VarLenSizedPrecision {
                ty: VarLenType::Numericn,
                size: usize::from(Numeric::storage_len(38)),
                precision: 38,
                scale: n.scale(),
            }),
            #[cfg(feature = "tds73")]
            Self::Time(Some(_)) => full_scale(VarLenType::Timen),
            #[cfg(feature = "tds73")]
            Self::DateTime2(Some(_)) => full_scale(VarLenType::Datetime2),
            #[cfg(feature = "tds73")]
            Self::DateTimeOffset(Some(_)) => full_scale(VarLenType::DatetimeOffsetn),
            _ => None,
        }
    }

    /// SQL Server rejects a NULL encoded as NULLTYPE for RPC OUTPUT.
    /// These exceptions carry type metadata even when null.
    pub(crate) fn is_untyped_null(&self) -> bool {
        match self {
            ColumnData::Bit(None)
            | ColumnData::U8(None)
            | ColumnData::I16(None)
            | ColumnData::I32(None)
            | ColumnData::I64(None)
            | ColumnData::F32(None)
            | ColumnData::F64(None)
            | ColumnData::Money(None)
            | ColumnData::Guid(None) => false,
            other => other.is_null(),
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        match self {
            ColumnData::U8(v) => v.is_none(),
            ColumnData::I16(v) => v.is_none(),
            ColumnData::I32(v) => v.is_none(),
            ColumnData::I64(v) => v.is_none(),
            ColumnData::F32(v) => v.is_none(),
            ColumnData::F64(v) => v.is_none(),
            ColumnData::Bit(v) => v.is_none(),
            ColumnData::String(v) => v.is_none(),
            ColumnData::Guid(v) => v.is_none(),
            ColumnData::Binary(v) => v.is_none(),
            ColumnData::Numeric(v) => v.is_none(),
            ColumnData::Money(v) => v.is_none(),
            ColumnData::Xml(v) => v.is_none(),
            ColumnData::DateTime(v) => v.is_none(),
            ColumnData::SmallDateTime(v) => v.is_none(),
            #[cfg(feature = "tds73")]
            ColumnData::Time(v) => v.is_none(),
            #[cfg(feature = "tds73")]
            ColumnData::Date(v) => v.is_none(),
            #[cfg(feature = "tds73")]
            ColumnData::DateTime2(v) => v.is_none(),
            #[cfg(feature = "tds73")]
            ColumnData::DateTimeOffset(v) => v.is_none(),
            ColumnData::Vector(v) => v.is_none(),
            ColumnData::Invalid(_) => false,
        }
    }

    /// Checks that a column can be copied raw by
    /// [`QueryStream::copy_raw_into`](crate::QueryStream::copy_raw_into):
    /// UTF-16 text (`nchar`, `nvarchar`, `ntext`) or binary (`binary`,
    /// `varbinary`). `char`/`varchar` are left out because their bytes are
    /// in the column's code page, which the copy does not report.
    pub(crate) fn check_raw_copy_type(ty: &TypeInfo) -> crate::Result<&VarLenContext> {
        match ty {
            TypeInfo::VarLenSized(ctx)
                if matches!(
                    ctx.r#type(),
                    VarLenType::NChar
                        | VarLenType::NVarchar
                        | VarLenType::NText
                        | VarLenType::BigBinary
                        | VarLenType::BigVarBin
                ) =>
            {
                Ok(ctx)
            }
            _ => Err(crate::Error::Conversion(
                "copy_raw_into supports only nchar, nvarchar, ntext, binary and varbinary columns"
                    .into(),
            )),
        }
    }

    /// Reads one value's payload bytes without decoding them: UTF-16LE for
    /// text, unchanged for binary. `None` is NULL. The type must have passed
    /// [`check_raw_copy_type`](Self::check_raw_copy_type).
    pub(crate) async fn decode_raw<R>(src: &mut R, ty: &TypeInfo) -> crate::Result<Option<Vec<u8>>>
    where
        R: SqlReadBytes + Unpin,
    {
        let ctx = Self::check_raw_copy_type(ty)?;
        match ctx.r#type() {
            VarLenType::NText => legacy_lob::read_bytes(src, ctx).await,
            VarLenType::NChar | VarLenType::NVarchar => plp::decode_utf16(src, ctx.len()).await,
            _ => plp::decode(src, ctx.len()).await,
        }
    }

    pub(crate) async fn decode<R>(src: &mut R, ctx: &TypeInfo) -> crate::Result<ColumnData<'a>>
    where
        R: SqlReadBytes + Unpin,
    {
        let res = match ctx {
            TypeInfo::FixedLen(fixed_ty) => fixed_len::decode(src, fixed_ty).await?,
            TypeInfo::VarLenSized(cx) => var_len::decode(src, cx).await?,
            TypeInfo::VarLenSizedPrecision {
                ty,
                precision,
                scale,
                size,
            } => match ty {
                VarLenType::Decimaln | VarLenType::Numericn => {
                    ColumnData::Numeric(Numeric::decode(src, *size, *precision, *scale).await?)
                }
                // Unreachable: TypeInfo::decode (type_info.rs) only ever
                // constructs a VarLenSizedPrecision for Decimaln/Numericn.
                _ => unreachable!("VarLenSizedPrecision is only constructed for Decimaln/Numericn"),
            },
            TypeInfo::Xml { schema, size } => xml::decode(src, *size, schema.clone()).await?,
            TypeInfo::Json => json::decode(src).await?,
            TypeInfo::Vector {
                dimensions,
                element_type,
            } => vector::decode(src, TypeInfo::vector_size(*dimensions, *element_type)?).await?,
        };

        Ok(res)
    }
}

/// Fails with the first [`ColumnData::Invalid`] message among `values`.
pub(crate) fn reject_invalid_values<'v, 'a: 'v>(
    values: impl IntoIterator<Item = &'v ColumnData<'a>>,
) -> crate::Result<()> {
    values.into_iter().try_for_each(ColumnData::reject_invalid)
}

impl<'a> Encode<BytesMutWithTypeInfo<'a>> for ColumnData<'a> {
    fn encode(self, dst: &mut BytesMutWithTypeInfo<'a>) -> crate::Result<()> {
        self.check_temporal_input(dst.type_info().is_some())?;
        let value = match dst.type_info() {
            Some(ty) => self.into_column_type(ty)?,
            #[cfg(feature = "tds73")]
            None => self.into_wire_precision()?,
            #[cfg(not(feature = "tds73"))]
            None => self,
        };

        match (value, dst.type_info()) {
            // Defensive: every send path rejects this before encoding (see
            // `reject_invalid`), and it must never reach the wire.
            (ColumnData::Invalid(message), _) => return Err(crate::Error::Conversion(message)),
            (ColumnData::Bit(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Bitn =>
            {
                if let Some(val) = opt {
                    dst.put_u8(1);
                    dst.put_u8(u8::from(val));
                } else {
                    dst.put_u8(0);
                }
            }
            // Any value into a sql_variant column (bulk insert): written as a
            // variant of the value's own base type.
            (value, Some(TypeInfo::VarLenSized(vlc))) if vlc.r#type() == VarLenType::SSVariant => {
                sql_variant::encode(dst, value)?;
            }
            (ColumnData::Bit(Some(val)), Some(TypeInfo::FixedLen(FixedLenType::Bit))) => {
                dst.put_u8(u8::from(val));
            }
            (ColumnData::Bit(Some(val)), None) => {
                // if TypeInfo was not given, encode a TypeInfo
                // the first 1 is part of TYPE_INFO
                // the second 1 is part of TYPE_VARBYTE
                let header = [u8::from(VarLenType::Bitn), 1, 1];
                dst.extend_from_slice(&header);
                dst.put_u8(u8::from(val));
            }
            (ColumnData::U8(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Intn =>
            {
                if let Some(val) = opt {
                    dst.put_u8(1);
                    dst.put_u8(val);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::U8(Some(val)), Some(TypeInfo::FixedLen(FixedLenType::Int1))) => {
                dst.put_u8(val);
            }
            (ColumnData::U8(Some(val)), None) => {
                let header = [u8::from(VarLenType::Intn), 1, 1];
                dst.extend_from_slice(&header);
                dst.put_u8(val);
            }
            (ColumnData::I16(Some(val)), Some(TypeInfo::FixedLen(FixedLenType::Int2))) => {
                dst.put_i16_le(val);
            }
            (ColumnData::I16(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Intn =>
            {
                if let Some(val) = opt {
                    dst.put_u8(2);
                    dst.put_i16_le(val);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::I16(Some(val)), None) => {
                let header = [u8::from(VarLenType::Intn), 2, 2];
                dst.extend_from_slice(&header);

                dst.put_i16_le(val);
            }
            (ColumnData::I32(Some(val)), Some(TypeInfo::FixedLen(FixedLenType::Int4))) => {
                dst.put_i32_le(val);
            }
            (ColumnData::I32(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Intn =>
            {
                if let Some(val) = opt {
                    dst.put_u8(4);
                    dst.put_i32_le(val);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::I32(Some(val)), None) => {
                let header = [u8::from(VarLenType::Intn), 4, 4];
                dst.extend_from_slice(&header);
                dst.put_i32_le(val);
            }
            (ColumnData::I64(Some(val)), Some(TypeInfo::FixedLen(FixedLenType::Int8))) => {
                dst.put_i64_le(val);
            }
            (ColumnData::I64(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Intn =>
            {
                if let Some(val) = opt {
                    dst.put_u8(8);
                    dst.put_i64_le(val);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::I64(Some(val)), None) => {
                let header = [u8::from(VarLenType::Intn), 8, 8];
                dst.extend_from_slice(&header);
                dst.put_i64_le(val);
            }
            (ColumnData::F32(Some(val)), Some(TypeInfo::FixedLen(FixedLenType::Float4))) => {
                dst.put_f32_le(val);
            }
            (ColumnData::F32(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Floatn =>
            {
                if let Some(val) = opt {
                    dst.put_u8(4);
                    dst.put_f32_le(val);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::F32(Some(val)), None) => {
                let header = [u8::from(VarLenType::Floatn), 4, 4];
                dst.extend_from_slice(&header);
                dst.put_f32_le(val);
            }
            (ColumnData::F64(Some(val)), Some(TypeInfo::FixedLen(FixedLenType::Float8))) => {
                dst.put_f64_le(val);
            }
            (ColumnData::F64(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Floatn =>
            {
                if let Some(val) = opt {
                    dst.put_u8(8);
                    dst.put_f64_le(val);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::F64(Some(val)), None) => {
                let header = [u8::from(VarLenType::Floatn), 8, 8];
                dst.extend_from_slice(&header);
                dst.put_f64_le(val);
            }
            // `money`/`smallmoney` share one ColumnData variant whatever
            // their on-wire width, so on encode (bulk_insert, which
            // type-checks against the target column's declared metadata)
            // the width comes from `vlc.len()`. `F64` and `Numeric` are
            // accepted too.
            (ColumnData::Money(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Money =>
            {
                match opt {
                    Some(v) => money::encode_scaled(&mut **dst, vlc.len(), v, true)?,
                    None => dst.put_u8(0),
                }
            }
            (ColumnData::F64(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Money =>
            {
                match opt {
                    Some(val) => money::encode_f64(&mut **dst, vlc.len(), val, true)?,
                    None => dst.put_u8(0),
                }
            }
            (ColumnData::Numeric(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Money =>
            {
                match opt {
                    Some(num) => money::encode_numeric(&mut **dst, vlc.len(), num, true)?,
                    None => dst.put_u8(0),
                }
            }
            // NOT NULL money/smallmoney columns arrive as FixedLen: raw bytes,
            // no length prefix. These used to hit the "invalid data type"
            // catch-all, so they couldn't be bulk-inserted at all.
            (ColumnData::Money(Some(v)), Some(TypeInfo::FixedLen(ty)))
                if matches!(ty, FixedLenType::Money | FixedLenType::Money4) =>
            {
                let len = if *ty == FixedLenType::Money { 8 } else { 4 };
                money::encode_scaled(&mut **dst, len, v, false)?;
            }
            (ColumnData::F64(Some(val)), Some(TypeInfo::FixedLen(ty)))
                if matches!(ty, FixedLenType::Money | FixedLenType::Money4) =>
            {
                let len = if *ty == FixedLenType::Money { 8 } else { 4 };
                money::encode_f64(&mut **dst, len, val, false)?;
            }
            (ColumnData::Numeric(Some(num)), Some(TypeInfo::FixedLen(ty)))
                if matches!(ty, FixedLenType::Money | FixedLenType::Money4) =>
            {
                let len = if *ty == FixedLenType::Money { 8 } else { 4 };
                money::encode_numeric(&mut **dst, len, num, false)?;
            }
            (ColumnData::Guid(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Guid =>
            {
                if let Some(uuid) = opt {
                    dst.put_u8(16);

                    let mut data = *uuid.as_bytes();
                    super::guid::reorder_bytes(&mut data);
                    dst.extend_from_slice(&data);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::Guid(Some(uuid)), None) => {
                let header = [u8::from(VarLenType::Guid), 16, 16];
                dst.extend_from_slice(&header);

                let mut data = *uuid.as_bytes();
                super::guid::reorder_bytes(&mut data);
                dst.extend_from_slice(&data);
            }
            (ColumnData::String(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::BigChar
                    || vlc.r#type() == VarLenType::BigVarChar =>
            {
                if let Some(str) = opt {
                    let collation = vlc.collation().ok_or_else(|| {
                        crate::Error::BulkInput("char/varchar column without a collation".into())
                    })?;
                    let bytes = collation.codec()?.encode(str.as_ref())?;

                    // `vlc.len()` is a real column limit only for a bounded
                    // column; for a MAX column it's the wire's 0xffff "size
                    // unknown" sentinel, not an actual byte limit, so this
                    // check must not apply there - it used to reject any
                    // bulk-inserted VARCHAR(MAX) value over 65535 bytes with
                    // a nonsensical "exceed column limit 65535" (#322).
                    if vlc.len() < 0xffff {
                        if bytes.len() > vlc.len() {
                            return Err(crate::Error::BulkInput(
                                format!(
                                    "Encoded string length {} exceed column limit {}",
                                    bytes.len(),
                                    vlc.len()
                                )
                                .into(),
                            ));
                        }

                        dst.put_u16_le(convert(bytes.len(), "column_length")?);
                        dst.extend_from_slice(bytes.as_slice());
                    } else {
                        // unknown size
                        dst.put_u64_le(0xfffffffffffffffe);

                        // One chunk holds the whole value.
                        dst.put_u32_le(convert(bytes.len(), "column_length")?);
                        dst.extend_from_slice(bytes.as_slice());

                        if !bytes.is_empty() {
                            // no next blob
                            dst.put_u32_le(0u32);
                        }
                    }
                } else if vlc.len() < 0xffff {
                    dst.put_u16_le(0xffff);
                } else {
                    dst.put_u64_le(0xffffffffffffffff)
                }
            }
            (ColumnData::String(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::NVarchar || vlc.r#type() == VarLenType::NChar =>
            {
                if let Some(str) = opt {
                    if vlc.len() < 0xffff {
                        let len_pos = dst.len();
                        dst.put_u16_le(0u16);

                        for chr in str.encode_utf16() {
                            dst.put_u16_le(chr);
                        }

                        let length = dst
                            .len()
                            .checked_sub(len_pos)
                            .and_then(|written| written.checked_sub(2))
                            .ok_or_else(crate::num::overflow_for("column_length"))?;

                        if length > vlc.len() {
                            return Err(crate::Error::BulkInput(
                                format!(
                                    "Encoded string length {} exceed column limit {}",
                                    length,
                                    vlc.len()
                                )
                                .into(),
                            ));
                        }

                        let length: u16 = convert(length, "column_length")?;
                        let dst: &mut [u8] = dst.borrow_mut();
                        let mut dst = &mut dst[len_pos..];
                        dst.put_u16_le(length);
                    } else {
                        // unknown size
                        dst.put_u64_le(0xfffffffffffffffe);

                        let len_pos = dst.len();
                        dst.put_u32_le(0u32);

                        for chr in str.encode_utf16() {
                            dst.put_u16_le(chr);
                        }

                        let length = dst
                            .len()
                            .checked_sub(len_pos)
                            .and_then(|written| written.checked_sub(4))
                            .ok_or_else(crate::num::overflow_for("column_length"))?;

                        // No column-limit check here: this is the unknown
                        // size (MAX column) branch, where `vlc.len()` is the
                        // wire's 0xffff sentinel, not an actual byte limit -
                        // comparing against it rejected any bulk-inserted
                        // NVARCHAR(MAX) value whose UTF-16 encoding exceeded
                        // 65535 bytes (32767 characters) with a nonsensical
                        // "exceed column limit 65535" (#322). The real limit
                        // is that the single chunk's byte length fits in a
                        // u32, which the conversion below checks.
                        if length > 0 {
                            // no next blob
                            dst.put_u32_le(0u32);
                        }

                        let length: u32 = convert(length, "column_length")?;
                        let dst: &mut [u8] = dst.borrow_mut();
                        let mut dst = &mut dst[len_pos..];
                        dst.put_u32_le(length);
                    }
                } else if vlc.len() < 0xffff {
                    dst.put_u16_le(0xffff);
                } else {
                    dst.put_u64_le(0xffffffffffffffff)
                }
            }
            // TEXT/NTEXT bulk-load values (fork issue #352). Ported from
            // upstream Tiberius 97bbbfd, with the collation `unwrap()` and
            // unchecked u32 lengths turned into errors.
            (ColumnData::String(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Text || vlc.r#type() == VarLenType::NText =>
            {
                if let Some(str) = opt {
                    // TEXT/NTEXT row values carry a text pointer and a
                    // timestamp ahead of the payload. The server ignores the
                    // values supplied on bulk load, so send a fixed-size dummy
                    // pointer and timestamp.
                    dst.put_u8(16); // text pointer length
                    dst.extend_from_slice(&[0u8; 16]); // text pointer
                    dst.extend_from_slice(&[0u8; 8]); // timestamp

                    let bytes = if vlc.r#type() == VarLenType::Text {
                        // Single-byte character data in the column's collation.
                        let collation = vlc.collation().ok_or_else(|| {
                            crate::Error::BulkInput("text column without a collation".into())
                        })?;
                        collation.codec()?.encode(str.as_ref())?
                    } else {
                        // NTEXT: UTF-16LE.
                        str.encode_utf16().flat_map(u16::to_le_bytes).collect()
                    };

                    dst.put_u32_le(lob_length(bytes.len(), "text/ntext")?);
                    dst.extend_from_slice(&bytes);
                } else {
                    // NULL: zero-length text pointer.
                    dst.put_u8(0);
                }
            }
            // IMAGE bulk-load values: same text-pointer framing as TEXT.
            (ColumnData::Binary(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Image =>
            {
                if let Some(bytes) = opt {
                    dst.put_u8(16); // text pointer length
                    dst.extend_from_slice(&[0u8; 16]); // text pointer
                    dst.extend_from_slice(&[0u8; 8]); // timestamp

                    dst.put_u32_le(lob_length(bytes.len(), "image")?);
                    dst.extend_from_slice(&bytes);
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::String(Some(ref s)), None) if fits_nvarchar_4000(s) => {
                dst.put_u8(u8::from(VarLenType::NVarchar));
                dst.put_u16_le(8000);
                dst.extend_from_slice(&[0u8; 5][..]);

                let mut length = 0u16;
                let len_pos = dst.len();

                dst.put_u16_le(length);

                for chr in s.encode_utf16() {
                    length = length
                        .checked_add(1)
                        .ok_or_else(crate::num::overflow_for("column_length"))?;
                    dst.put_u16_le(chr);
                }

                let byte_length = length
                    .checked_mul(2)
                    .ok_or_else(crate::num::overflow_for("column_length"))?;
                let dst: &mut [u8] = dst.borrow_mut();
                let bytes = byte_length.to_le_bytes(); // u16, two bytes

                for (i, byte) in bytes.iter().enumerate() {
                    dst[len_pos + i] = *byte;
                }
            }
            (ColumnData::String(Some(ref s)), None) => {
                // length: 0xffff and raw collation
                dst.put_u8(u8::from(VarLenType::NVarchar));
                dst.extend_from_slice(&[0xff_u8; 2]);
                dst.extend_from_slice(&[0u8; 5]);

                // we cannot cheaply predetermine the length of the UCS2 string beforehand
                // (2 * bytes(UTF8) is not always right) - so just let the SQL server handle it
                dst.put_u64_le(0xfffffffffffffffe_u64);

                // Write the varchar length
                let mut length = 0u32;
                let len_pos = dst.len();

                dst.put_u32_le(length);

                for chr in s.encode_utf16() {
                    length = length
                        .checked_add(1)
                        .ok_or_else(crate::num::overflow_for("column_length"))?;
                    dst.put_u16_le(chr);
                }

                if length > 0 {
                    // PLP_TERMINATOR
                    dst.put_u32_le(0);
                }

                let byte_length = length
                    .checked_mul(2)
                    .ok_or_else(crate::num::overflow_for("column_length"))?;
                let dst: &mut [u8] = dst.borrow_mut();
                let bytes = byte_length.to_le_bytes(); // u32, four bytes

                for (i, byte) in bytes.iter().enumerate() {
                    dst[len_pos + i] = *byte;
                }
            }
            (ColumnData::Binary(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::BigBinary
                    || vlc.r#type() == VarLenType::BigVarBin =>
            {
                if let Some(bytes) = opt {
                    // See the equivalent comment in the BigChar/BigVarChar
                    // arm above: `vlc.len()` is only a real column limit
                    // when the column is bounded (#322).
                    if vlc.len() < 0xffff {
                        if bytes.len() > vlc.len() {
                            return Err(crate::Error::BulkInput(
                                format!(
                                    "Binary length {} exceed column limit {}",
                                    bytes.len(),
                                    vlc.len()
                                )
                                .into(),
                            ));
                        }

                        dst.put_u16_le(convert(bytes.len(), "column_length")?);
                        dst.extend_from_slice(&bytes);
                    } else {
                        // unknown size
                        dst.put_u64_le(0xfffffffffffffffe);
                        dst.put_u32_le(convert(bytes.len(), "column_length")?);

                        if !bytes.is_empty() {
                            dst.extend_from_slice(&bytes);
                            dst.put_u32_le(0);
                        }
                    }
                } else if vlc.len() < 0xffff {
                    dst.put_u16_le(0xffff);
                } else {
                    dst.put_u64_le(0xffffffffffffffff);
                }
            }
            (ColumnData::Binary(Some(bytes)), None) if bytes.len() <= 8000 => {
                dst.put_u8(u8::from(VarLenType::BigVarBin));
                dst.put_u16_le(8000);
                dst.put_u16_le(convert(bytes.len(), "column_length")?);
                dst.extend_from_slice(&bytes);
            }
            (ColumnData::Binary(Some(bytes)), None) => {
                dst.put_u8(u8::from(VarLenType::BigVarBin));
                // Max length
                dst.put_u16_le(0xffff_u16);
                // Also the length is unknown
                dst.put_u64_le(0xfffffffffffffffe_u64);
                // We'll write in one chunk, length is the whole bytes length
                dst.put_u32_le(convert(bytes.len(), "column_length")?);

                if !bytes.is_empty() {
                    // Payload
                    dst.extend_from_slice(&bytes);
                    // PLP_TERMINATOR
                    dst.put_u32_le(0);
                }
            }
            (ColumnData::DateTime(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Datetimen =>
            {
                if let Some(dt) = opt {
                    dst.put_u8(8);
                    dt.encode(dst)?;
                } else {
                    dst.put_u8(0);
                }
            }
            (ColumnData::DateTime(Some(dt)), Some(TypeInfo::FixedLen(FixedLenType::Datetime))) => {
                dt.encode(dst)?;
            }
            (ColumnData::DateTime(Some(dt)), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Datetimen), 8, 8]);
                dt.encode(&mut *dst)?;
            }
            (ColumnData::SmallDateTime(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Datetimen =>
            {
                if let Some(dt) = opt {
                    dst.put_u8(4);
                    dt.encode(dst)?;
                } else {
                    dst.put_u8(0);
                }
            }
            (
                ColumnData::SmallDateTime(Some(dt)),
                Some(TypeInfo::FixedLen(FixedLenType::Datetime4)),
            ) => {
                dt.encode(dst)?;
            }
            (ColumnData::SmallDateTime(Some(dt)), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Datetimen), 4, 4]);
                dt.encode(&mut *dst)?;
            }
            #[cfg(feature = "tds73")]
            (ColumnData::Date(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Daten =>
            {
                if let Some(dt) = opt {
                    dst.put_u8(3);
                    dt.encode(dst)?;
                } else {
                    dst.put_u8(0);
                }
            }
            #[cfg(feature = "tds73")]
            (ColumnData::Date(Some(date)), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Daten), 3]);
                date.encode(&mut *dst)?;
            }
            #[cfg(feature = "tds73")]
            (ColumnData::Time(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Timen =>
            {
                if let Some(time) = opt {
                    let time = column_type::time_at_column_scale(time, vlc.len())?;
                    dst.put_u8(time.len()?);
                    time.encode(dst)?;
                } else {
                    dst.put_u8(0);
                }
            }
            #[cfg(feature = "tds73")]
            (ColumnData::Time(Some(time)), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Timen), time.scale(), time.len()?]);
                time.encode(&mut *dst)?;
            }
            #[cfg(feature = "tds73")]
            (ColumnData::DateTime2(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::Datetime2 =>
            {
                if let Some(dt2) = opt {
                    let dt2 = column_type::datetime2_at_column_scale(dt2, vlc.len())?;
                    let len = dt2
                        .time()
                        .len()?
                        .checked_add(3)
                        .ok_or_else(crate::num::overflow_for("datetime2_length"))?;
                    dst.put_u8(len);
                    dt2.encode(dst)?;
                } else {
                    dst.put_u8(0);
                }
            }
            #[cfg(feature = "tds73")]
            (ColumnData::DateTime2(Some(dt)), None) => {
                let len = dt.time().len()? + 3;
                dst.extend_from_slice(&[u8::from(VarLenType::Datetime2), dt.time().scale(), len]);
                dt.encode(&mut *dst)?;
            }
            #[cfg(feature = "tds73")]
            (ColumnData::DateTimeOffset(opt), Some(TypeInfo::VarLenSized(vlc)))
                if vlc.r#type() == VarLenType::DatetimeOffsetn =>
            {
                if let Some(dto) = opt {
                    let dto = column_type::datetimeoffset_at_column_scale(dto, vlc.len())?;
                    let len = dto
                        .datetime2()
                        .time()
                        .len()?
                        .checked_add(5)
                        .ok_or_else(crate::num::overflow_for("datetimeoffset_length"))?;
                    dst.put_u8(len);
                    dto.encode(dst)?;
                } else {
                    dst.put_u8(0);
                }
            }
            #[cfg(feature = "tds73")]
            (ColumnData::DateTimeOffset(Some(dto)), None) => {
                let headers = [
                    u8::from(VarLenType::DatetimeOffsetn),
                    dto.datetime2().time().scale(),
                    dto.datetime2().time().len()? + 5,
                ];

                dst.extend_from_slice(&headers);
                dto.encode(&mut *dst)?;
            }
            (ColumnData::Vector(opt), Some(TypeInfo::Vector { dimensions, .. })) => {
                if let Some(v) = &opt {
                    if v.dimensions() != usize::from(*dimensions) {
                        return Err(crate::Error::BulkInput(
                            format!(
                                "a vector of {} elements for a vector({dimensions}) column",
                                v.dimensions()
                            )
                            .into(),
                        ));
                    }
                }
                vector::encode(&mut **dst, opt.as_deref())?;
            }
            // A `vector` column reported as a string type: the connection
            // didn't negotiate vectors, so send the JSON-array text.
            (ColumnData::Vector(opt), Some(TypeInfo::VarLenSized(vlc)))
                if matches!(
                    vlc.r#type(),
                    VarLenType::BigVarChar
                        | VarLenType::BigChar
                        | VarLenType::NVarchar
                        | VarLenType::NChar
                ) =>
            {
                ColumnData::String(opt.map(|v| Cow::Owned(v.to_string()))).encode(dst)?;
            }
            (ColumnData::Vector(Some(v)), None) => {
                // TYPE_INFO, then the value.
                TypeInfo::Vector {
                    dimensions: convert(v.dimensions(), "vector_dimensions")?,
                    element_type: v.element_type(),
                }
                .encode(&mut **dst)?;
                vector::encode(&mut **dst, Some(&v))?;
            }
            (ColumnData::Xml(opt), Some(TypeInfo::Xml { .. })) => {
                if let Some(xml) = opt {
                    xml.into_owned().encode(dst)?;
                } else {
                    dst.put_u64_le(0xffffffffffffffff_u64);
                }
            }
            (ColumnData::Xml(Some(xml)), None) => {
                dst.put_u8(u8::from(VarLenType::Xml));
                dst.put_u8(0);
                xml.into_owned().encode(&mut *dst)?;
            }
            (
                ColumnData::Numeric(opt),
                Some(TypeInfo::VarLenSizedPrecision {
                    ty,
                    precision,
                    scale,
                    ..
                }),
            ) if ty == &VarLenType::Numericn || ty == &VarLenType::Decimaln => {
                if let Some(num) = opt {
                    let num = if scale == &num.scale() {
                        num
                    } else {
                        num.try_rescale(*scale).ok_or_else(|| {
                            crate::Error::BulkInput(
                                format!(
                                    "cannot bind a numeric value of scale {} into a column \
                                     of scale {} without losing precision",
                                    num.scale(),
                                    scale
                                )
                                .into(),
                            )
                        })?
                    };
                    if num.precision() > *precision {
                        return Err(crate::Error::BulkInput(
                            "numeric value exceeds column precision after rescaling".into(),
                        ));
                    }
                    num.encode(&mut *dst)?;
                } else {
                    dst.put_u8(0);
                }
            }
            // RPC parameters (and TVP-less writes) send `money` (MONEYN, 8).
            (ColumnData::Money(Some(v)), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Money), 8]);
                money::encode_scaled(&mut **dst, 8, v, true)?;
            }
            (ColumnData::Money(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Money), 8, 0])
            }
            (ColumnData::Numeric(Some(num)), None) => {
                let headers = &[
                    u8::from(VarLenType::Numericn),
                    num.len(),
                    num.checked_precision()?,
                    num.scale(),
                ];

                dst.extend_from_slice(headers);
                num.encode(&mut *dst)?;
            }
            // A NULL of these types is sent with its real TYPE_INFO and a
            // zero value length, instead of the untyped NULLTYPE below. SQL
            // Server accepts a typed NULL as an RPC OUTPUT placeholder, so
            // `call_procedure` can take e.g. `&None::<i32>`. Ported from
            // upstream Tiberius 73e79d4.
            (ColumnData::Bit(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Bitn), 1, 0])
            }
            (ColumnData::U8(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Intn), 1, 0])
            }
            (ColumnData::I16(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Intn), 2, 0])
            }
            (ColumnData::I32(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Intn), 4, 0])
            }
            (ColumnData::I64(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Intn), 8, 0])
            }
            (ColumnData::F32(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Floatn), 4, 0])
            }
            (ColumnData::F64(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Floatn), 8, 0])
            }
            (ColumnData::Guid(None), None) => {
                dst.extend_from_slice(&[u8::from(VarLenType::Guid), 16, 0])
            }
            (_, None) => {
                // Any other None/null: the untyped NULLTYPE.
                dst.put_u8(u8::from(FixedLenType::Null));
            }
            (v, ref ti) => {
                return Err(crate::Error::BulkInput(
                    format!("invalid data type, expecting {:?} but found {:?}", ti, v).into(),
                ));
            }
        }

        Ok(())
    }
}

/// Lets a `ColumnData` already read from one row be bound straight back into
/// a query parameter (e.g. to copy a value between statements) without
/// round-tripping through a concrete Rust type.
impl<'a> FromSql<'a> for ColumnData<'a> {
    fn from_sql(value: &'a ColumnData<'a>) -> crate::Result<Option<Self>> {
        Ok(Some(value.clone()))
    }
}

impl<'a> FromSqlOwned for ColumnData<'a> {
    fn from_sql_owned(value: ColumnData<'a>) -> crate::Result<Option<Self>> {
        Ok(Some(value))
    }
}

impl<'a> ToSql for ColumnData<'a> {
    fn to_sql(&self) -> ColumnData<'a> {
        self.clone()
    }
}

impl<'a> IntoSql<'a> for ColumnData<'a> {
    fn into_sql(self) -> ColumnData<'a> {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_reports_its_sql_type_and_nullness() {
        let uuid = Uuid::from_bytes([7; 16]);
        let xml = XmlData::new("<x/>");
        let cases: Vec<(ColumnData<'_>, &str, bool)> = vec![
            (ColumnData::U8(Some(1)), "tinyint", false),
            (ColumnData::I16(Some(1)), "smallint", false),
            (ColumnData::I32(Some(1)), "int", false),
            (ColumnData::I64(Some(1)), "bigint", false),
            (ColumnData::F32(Some(1.0)), "float(24)", false),
            (ColumnData::F64(Some(1.0)), "float(53)", false),
            (ColumnData::Bit(Some(true)), "bit", false),
            (ColumnData::String(None), "nvarchar(4000)", true),
            (
                ColumnData::String(Some("x".into())),
                "nvarchar(4000)",
                false,
            ),
            (
                ColumnData::String(Some("x".repeat(4001).into())),
                "nvarchar(max)",
                false,
            ),
            (ColumnData::Guid(Some(uuid)), "uniqueidentifier", false),
            (
                ColumnData::Binary(Some((&[1][..]).into())),
                "varbinary(8000)",
                false,
            ),
            (ColumnData::Binary(None), "varbinary(max)", true),
            (
                ColumnData::Numeric(Some(Numeric::new_with_scale(123, 2))),
                "numeric(3,2)",
                false,
            ),
            (ColumnData::Numeric(None), "numeric", true),
            (ColumnData::Xml(Some(Cow::Borrowed(&xml))), "xml", false),
            (ColumnData::DateTime(None), "datetime", true),
            (ColumnData::SmallDateTime(None), "smalldatetime", true),
            #[cfg(feature = "tds73")]
            (ColumnData::Time(None), "time", true),
            #[cfg(feature = "tds73")]
            (ColumnData::Date(None), "date", true),
            #[cfg(feature = "tds73")]
            (ColumnData::DateTime2(None), "datetime2", true),
            #[cfg(feature = "tds73")]
            (ColumnData::DateTimeOffset(None), "datetimeoffset", true),
        ];

        for (value, type_name, is_null) in cases {
            assert_eq!(value.type_name(), type_name, "{value:?}");
            assert_eq!(value.is_null(), is_null, "{value:?}");
        }
    }

    #[test]
    fn scalar_values_encode_their_own_type_information() {
        let uuid = Uuid::from_bytes([7; 16]);
        let values = vec![
            ColumnData::Bit(Some(true)),
            ColumnData::U8(Some(7)),
            ColumnData::I16(Some(-7)),
            ColumnData::I32(Some(-7)),
            ColumnData::I64(Some(-7)),
            ColumnData::F32(Some(1.25)),
            ColumnData::F64(Some(1.25)),
            ColumnData::Guid(Some(uuid)),
            ColumnData::String(Some("hello".into())),
            ColumnData::String(Some("x".repeat(4001).into())),
            ColumnData::Binary(Some(vec![1, 2, 3].into())),
            ColumnData::Binary(Some(vec![0; 8001].into())),
            ColumnData::DateTime(Some(DateTime::new(1, 2))),
            ColumnData::SmallDateTime(Some(SmallDateTime::new(1, 2))),
            ColumnData::Numeric(Some(Numeric::new_with_scale(123, 2))),
            #[cfg(feature = "tds73")]
            ColumnData::Date(Some(Date::new(1))),
            #[cfg(feature = "tds73")]
            ColumnData::Time(Some(Time::new(12_345, 3))),
            #[cfg(feature = "tds73")]
            ColumnData::DateTime2(Some(DateTime2::new(
                Date::new(700_000),
                Time::new(12_345, 3),
            ))),
            #[cfg(feature = "tds73")]
            ColumnData::DateTimeOffset(Some(DateTimeOffset::new(
                DateTime2::new(Date::new(700_000), Time::new(12_345, 3)),
                60,
            ))),
        ];

        for value in values {
            let mut buf = BytesMut::new();
            value
                .clone()
                .encode(&mut BytesMutWithTypeInfo::new(&mut buf))
                .unwrap_or_else(|error| panic!("{value:?}: {error}"));
            assert!(!buf.is_empty(), "{value:?}");
        }
    }

    #[test]
    fn a_vector_parameter_is_binary_only_when_negotiated() {
        let vector = Vector::new(vec![1.0, 2.0]).unwrap();
        let value = ColumnData::Vector(Some(Cow::Borrowed(&vector)));
        assert_eq!(value.type_name(), "vector(2)");

        let text = value.clone().for_negotiated(false);
        assert_eq!(text, ColumnData::String(Some("[1,2]".into())));
        assert_eq!(value.clone().for_negotiated(true), value);
        // A NULL has no dimensions to declare, so it goes as a NULL string.
        assert_eq!(
            ColumnData::Vector(None).for_negotiated(true),
            ColumnData::String(None)
        );
        assert_eq!(
            ColumnData::I32(Some(1)).for_negotiated(true),
            ColumnData::I32(Some(1))
        );

        // As a parameter: TYPE_INFO (type, size, element type), then the
        // value with its u16 length.
        let mut buf = BytesMut::new();
        value
            .encode(&mut BytesMutWithTypeInfo::new(&mut buf))
            .unwrap();
        let size = 8 + 2 * 4;
        assert_eq!(&buf[..4], &[0xF5, size, 0, 0x00]);
        assert_eq!(&buf[4..6], &[size, 0]);
        assert_eq!(&buf[6..8], &[0xA9, 0x01]);
        assert_eq!(buf.len(), 6 + usize::from(size));
    }

    #[test]
    fn a_vector_for_a_column_of_other_dimensions_is_rejected() {
        let vector = Vector::new(vec![1.0, 2.0, 3.0]).unwrap();
        let ty = TypeInfo::Vector {
            dimensions: 2,
            element_type: crate::vector::VectorElementType::Float32,
        };
        let mut buf = BytesMut::new();
        let err = ColumnData::Vector(Some(Cow::Owned(vector)))
            .encode(&mut BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ty))
            .unwrap_err();
        assert!(matches!(err, Error::BulkInput(_)), "{err:?}");
        assert!(buf.is_empty());
    }

    // A typed NULL parameter: TYPE_INFO, then a zero value length.
    #[test]
    fn typed_null_parameters_carry_their_type() {
        for (data, expected) in [
            (ColumnData::Bit(None), vec![VarLenType::Bitn as u8, 1, 0]),
            (ColumnData::U8(None), vec![VarLenType::Intn as u8, 1, 0]),
            (ColumnData::I16(None), vec![VarLenType::Intn as u8, 2, 0]),
            (ColumnData::I32(None), vec![VarLenType::Intn as u8, 4, 0]),
            (ColumnData::I64(None), vec![VarLenType::Intn as u8, 8, 0]),
            (ColumnData::F32(None), vec![VarLenType::Floatn as u8, 4, 0]),
            (ColumnData::F64(None), vec![VarLenType::Floatn as u8, 8, 0]),
            (ColumnData::Guid(None), vec![VarLenType::Guid as u8, 16, 0]),
            (ColumnData::String(None), vec![FixedLenType::Null as u8]),
        ] {
            assert_eq!(data.is_untyped_null(), expected.len() == 1, "{data:?}");
            let mut buf = BytesMut::new();
            data.clone()
                .encode(&mut BytesMutWithTypeInfo::new(&mut buf))
                .unwrap();
            assert_eq!(buf.as_ref(), expected.as_slice(), "{data:?}");
        }
    }

    #[test]
    fn bounded_bulk_values_reject_encoded_data_over_the_column_limit() {
        let cases = [
            (
                ColumnData::String(Some(Cow::Borrowed("toolong"))),
                TypeInfo::VarLenSized(VarLenContext::new(
                    VarLenType::BigVarChar,
                    3,
                    Some(Collation::new(0x0409, 0)),
                )),
            ),
            (
                ColumnData::String(Some(Cow::Borrowed("toolong"))),
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NVarchar, 4, None)),
            ),
            (
                ColumnData::Binary(Some(Cow::Borrowed(&[1, 2, 3, 4]))),
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigVarBin, 3, None)),
            ),
        ];

        for (value, ty) in cases {
            let mut bytes = BytesMut::new();
            let error = value
                .encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(&ty))
                .unwrap_err();
            assert!(matches!(error, Error::BulkInput(_)), "{error:?}");
        }
    }

    #[test]
    fn typed_bulk_nulls_cover_money_datetime_and_xml_encodings() {
        let cases = [
            (
                ColumnData::Numeric(None),
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, 8, None)),
            ),
            (
                ColumnData::DateTime(None),
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 8, None)),
            ),
            (
                ColumnData::SmallDateTime(None),
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 4, None)),
            ),
            #[cfg(feature = "tds73")]
            (
                ColumnData::DateTime2(None),
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 8, None)),
            ),
        ];

        for (value, ty) in cases {
            let mut bytes = BytesMut::new();
            value
                .encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(&ty))
                .unwrap();
            assert_eq!(bytes.as_ref(), &[0]);
        }

        let xml = TypeInfo::Xml {
            schema: None,
            size: usize::MAX,
        };
        let mut bytes = BytesMut::new();
        ColumnData::Xml(None)
            .encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(&xml))
            .unwrap();
        assert_eq!(bytes.as_ref(), &u64::MAX.to_le_bytes());
    }

    fn encode_with(value: ColumnData<'_>, ty: &TypeInfo) -> crate::Result<BytesMut> {
        let mut bytes = BytesMut::new();
        value.encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(ty))?;
        Ok(bytes)
    }

    #[cfg(any(feature = "jiff", feature = "time"))]
    #[test]
    fn invalid_values_keep_their_message_and_never_encode() {
        let conversion = ColumnData::invalid(Error::Conversion("bad date".into()));
        assert_eq!(conversion, ColumnData::Invalid("bad date".into()));
        let other = ColumnData::invalid(Error::Protocol("oops".into()));
        assert!(matches!(other, ColumnData::Invalid(ref m) if m.contains("oops")));
    }

    #[test]
    fn invalid_values_are_rejected_and_report_their_type() {
        let value = ColumnData::Invalid("nope".into());
        assert_eq!(value.type_name(), "invalid");
        assert_eq!(
            value.reject_invalid().unwrap_err(),
            Error::Conversion("nope".into())
        );
        assert!(ColumnData::I32(Some(1)).reject_invalid().is_ok());
        let mut bytes = BytesMut::new();
        let error = value
            .encode(&mut BytesMutWithTypeInfo::new(&mut bytes))
            .unwrap_err();
        assert_eq!(error, Error::Conversion("nope".into()));
        assert!(bytes.is_empty());
    }

    #[test]
    fn sql_variant_columns_accept_any_value() {
        let ty = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::SSVariant, 8009, None));
        let bytes = encode_with(ColumnData::I32(Some(5)), &ty).unwrap();
        assert!(!bytes.is_empty());
    }

    #[test]
    fn money_columns_encode_numeric_and_float_values() {
        for len in [4, 8] {
            let var = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, len, None));
            let bytes = encode_with(
                ColumnData::Numeric(Some(Numeric::new_with_scale(12345, 4))),
                &var,
            )
            .unwrap();
            assert_eq!(bytes[0] as usize, len);
            assert_eq!(bytes.len(), len + 1);
        }

        for (fixed, len) in [(FixedLenType::Money, 8), (FixedLenType::Money4, 4)] {
            let ty = TypeInfo::FixedLen(fixed);
            let bytes = encode_with(ColumnData::F64(Some(1.5)), &ty).unwrap();
            assert_eq!(bytes.len(), len);
            let bytes = encode_with(
                ColumnData::Numeric(Some(Numeric::new_with_scale(15000, 4))),
                &ty,
            )
            .unwrap();
            assert_eq!(bytes.len(), len);
        }
    }

    #[test]
    fn legacy_text_values_encode_in_the_column_collation() {
        let ty = TypeInfo::VarLenSized(VarLenContext::new(
            VarLenType::Text,
            100,
            Some(Collation::new(0x0409, 0)),
        ));
        let bytes = encode_with(ColumnData::String(Some(Cow::Borrowed("abc"))), &ty).unwrap();
        assert!(bytes.ends_with(b"abc"));
    }

    #[test]
    fn ntext_and_image_values_carry_a_text_pointer() {
        let ntext = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NText, 100, None));
        let bytes = encode_with(ColumnData::String(Some(Cow::Borrowed("ab"))), &ntext).unwrap();
        assert_eq!(bytes[0], 16);
        assert!(bytes.ends_with(&[b'a', 0, b'b', 0]));
        assert_eq!(
            encode_with(ColumnData::String(None), &ntext)
                .unwrap()
                .as_ref(),
            &[0]
        );

        let image = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Image, 100, None));
        let bytes =
            encode_with(ColumnData::Binary(Some(Cow::Borrowed(&[1, 2, 3]))), &image).unwrap();
        assert_eq!(bytes[0], 16);
        assert!(bytes.ends_with(&[1, 2, 3]));
        assert_eq!(
            encode_with(ColumnData::Binary(None), &image)
                .unwrap()
                .as_ref(),
            &[0]
        );
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn datetime2_values_are_rescaled_to_the_column_scale() {
        let ty = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetime2, 3, None));
        let value = DateTime2::new(Date::new(700_000), Time::new(12_345, 7));
        let bytes = encode_with(ColumnData::DateTime2(Some(value)), &ty).unwrap();
        assert_eq!(bytes[0], Time::new(0, 3).len().unwrap() + 3);
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn local_date_must_fit_before_rpc_writes_any_bytes() {
        for (day, seconds, offset) in [(0, 1800, -60), (3_652_058, 84600, 60)] {
            let dto = DateTimeOffset::new(
                DateTime2::new(Date::new(day), Time::new(seconds, 0)),
                offset,
            );
            let mut bytes = BytesMut::new();
            assert!(ColumnData::DateTimeOffset(Some(dto))
                .encode(&mut BytesMutWithTypeInfo::new(&mut bytes))
                .is_err());
            assert!(bytes.is_empty());
        }
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn nanoseconds_round_once_for_rpc_and_sql_variant() {
        let last = Time::new(86_400_000_000_000 - 50, 9);
        let midnight = Time::new(0, 7);
        let dt = DateTime2::new(Date::new(1), last);
        let next = DateTime2::new(Date::new(2), midnight);
        let rpc = |value: ColumnData<'_>| {
            let mut bytes = BytesMut::new();
            value.encode(&mut BytesMutWithTypeInfo::new(&mut bytes))?;
            crate::Result::Ok(bytes)
        };
        let variant = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::SSVariant, 8016, None));
        for (input, expected) in [
            (
                ColumnData::Time(Some(Time::new(50, 9))),
                ColumnData::Time(Some(Time::new(1, 7))),
            ),
            (
                ColumnData::DateTime2(Some(dt)),
                ColumnData::DateTime2(Some(next)),
            ),
            (
                ColumnData::DateTimeOffset(Some(DateTimeOffset::new(dt, 60))),
                ColumnData::DateTimeOffset(Some(DateTimeOffset::new(next, 60))),
            ),
        ] {
            assert_eq!(rpc(input.clone()).unwrap(), rpc(expected.clone()).unwrap());
            assert_eq!(
                encode_with(input, &variant).unwrap(),
                encode_with(expected, &variant).unwrap()
            );
        }
        assert!(rpc(ColumnData::Time(Some(last))).is_err());
        let overflow = DateTime2::new(Date::new(3_652_058), last);
        assert!(rpc(ColumnData::DateTime2(Some(overflow))).is_err());
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn bulk_time_rejects_invalid_scales_before_writing_the_value() {
        for (source, target, error) in [
            (8, 7, Error::Protocol("timen: invalid scale 8".into())),
            (7, 8, Error::Protocol("timen: invalid scale 8".into())),
            (9, 9, Error::Protocol("timen: invalid scale 9".into())),
            (
                7,
                256,
                Error::Conversion("time_scale: value does not fit the target type".into()),
            ),
        ] {
            let ty = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Timen, target, None));
            let mut bytes = BytesMut::new();
            let value = ColumnData::Time(Some(Time::new(0, source)));
            let result =
                value.encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(&ty));
            assert_eq!(result.unwrap_err(), error);
            assert!(bytes.is_empty());
        }
    }

    #[test]
    fn xml_values_encode_with_and_without_type_information() {
        let xml = XmlData::new("<x/>");
        let mut bytes = BytesMut::new();
        ColumnData::Xml(Some(Cow::Borrowed(&xml)))
            .encode(&mut BytesMutWithTypeInfo::new(&mut bytes))
            .unwrap();
        assert_eq!(bytes[0], u8::from(VarLenType::Xml));
    }

    #[test]
    fn varchar_without_collation_is_a_bulk_input_error() {
        let ty = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigVarChar, 20, None));
        let mut bytes = BytesMut::new();
        let error = ColumnData::String(Some(Cow::Borrowed("text")))
            .encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(&ty))
            .unwrap_err();
        assert!(matches!(error, Error::BulkInput(_)));
    }

    #[test]
    fn unicode_parameter_declaration_and_wire_width_agree() {
        for (text, bounded) in [
            ("東".repeat(4000), true),
            ("東".repeat(4001), false),
            ("🦀".repeat(2000), true),
            ("🦀".repeat(2001), false),
            ("é".repeat(4001), false),
        ] {
            let value = ColumnData::String(Some(text.into()));
            assert_eq!(
                value.type_name(),
                if bounded {
                    "nvarchar(4000)"
                } else {
                    "nvarchar(max)"
                }
            );
            let mut bytes = BytesMut::new();
            value
                .encode(&mut BytesMutWithTypeInfo::new(&mut bytes))
                .unwrap();
            assert_eq!(
                u16::from_le_bytes([bytes[1], bytes[2]]),
                if bounded { 8000 } else { u16::MAX }
            );
        }
    }

    #[test]
    fn legacy_text_requires_a_collation_and_very_long_strings_use_ntext() {
        let ty = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Text, 100, None));
        let mut bytes = BytesMut::new();
        let error = ColumnData::String(Some(Cow::Borrowed("text")))
            .encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(&ty))
            .unwrap_err();
        assert!(matches!(error, Error::BulkInput(_)));

        assert_eq!("nvarchar(4000)", ColumnData::String(None).type_name());
        assert_eq!(
            "nvarchar(4000)",
            ColumnData::String(Some(Cow::Borrowed(""))).type_name()
        );
        assert_eq!(
            "nvarchar(4000)",
            ColumnData::String(Some(Cow::Owned("x".repeat(4000)))).type_name()
        );
        assert_eq!(
            "nvarchar(max)",
            ColumnData::String(Some(Cow::Owned("x".repeat(4001)))).type_name()
        );
        for (len, expected) in [
            (4001, "nvarchar(max)"),
            (MAX_NVARCHAR_SIZE - 1, "nvarchar(max)"),
            (MAX_NVARCHAR_SIZE, "nvarchar(max)"),
            (MAX_NVARCHAR_SIZE + 1, "ntext(max)"),
            (usize::MAX, "ntext(max)"),
        ] {
            assert_eq!(expected, long_string_type_name(len), "byte_len={len}");
        }
    }
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;
    use crate::tds::Collation;
    use crate::{Error, VarLenContext};
    use bytes::{BufMut, BytesMut};

    async fn decode_wire(
        ty: VarLenType,
        len: usize,
        collation: Option<Collation>,
        wire: &[u8],
    ) -> crate::Result<ColumnData<'static>> {
        decode_wire_with(ty, len, collation, wire, false).await
    }

    /// [`decode_wire`] with `Config::lossy_utf16_decoding` set to `lossy`.
    async fn decode_wire_with(
        ty: VarLenType,
        len: usize,
        collation: Option<Collation>,
        wire: &[u8],
        lossy: bool,
    ) -> crate::Result<ColumnData<'static>> {
        let reader = &mut BytesMut::from(wire).into_sql_read_bytes();
        reader.context_mut().set_lossy_utf16_decoding(lossy);
        ColumnData::decode(
            reader,
            &TypeInfo::VarLenSized(VarLenContext::new(ty, len, collation)),
        )
        .await
    }

    fn short_string_wire(payload: &[u8]) -> BytesMut {
        let mut wire = BytesMut::new();
        wire.put_u16_le(payload.len() as u16);
        wire.extend_from_slice(payload);
        wire
    }

    fn legacy_lob_header(len: u32) -> BytesMut {
        let mut wire = BytesMut::new();
        wire.put_u8(1);
        wire.put_u8(0);
        wire.put_i32_le(0);
        wire.put_u32_le(0);
        wire.put_u32_le(len);
        wire
    }

    fn ntext_wire(payload: &[u8]) -> BytesMut {
        let mut wire = legacy_lob_header(u32::try_from(payload.len()).unwrap());
        wire.extend_from_slice(payload);
        wire
    }

    fn decoded_string(value: ColumnData<'static>) -> Option<String> {
        match value {
            ColumnData::String(value) => value.map(Cow::into_owned),
            other => panic!("expected string column data, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn variant_length_cannot_exceed_the_column_declaration() {
        let ty = VarLenType::SSVariant;
        let wire = [6, 0, 0, 0, 0x38, 0, 7, 0, 0, 0];
        assert_eq!(
            decode_wire(ty, 6, None, &wire).await.unwrap(),
            ColumnData::I32(Some(7))
        );
        for bytes in [&wire[..4], &wire[..]] {
            let result = decode_wire(ty, 5, None, bytes).await;
            assert!(matches!(result, Err(Error::Protocol(_))), "{result:?}");
        }
    }

    #[tokio::test]
    async fn nullable_scalar_widths_must_match_the_column_before_reading_data() {
        use VarLenType::*;

        for (ty, widths) in [
            (Intn, &[1, 2, 4, 8][..]),
            (Floatn, &[4, 8]),
            (Money, &[4, 8]),
            (Datetimen, &[4, 8]),
        ] {
            for &width in widths {
                let len = usize::from(width);
                assert!(decode_wire(ty, len, None, &[0]).await.unwrap().is_null());
                for received in 1..=u8::MAX {
                    if received == width {
                        let mut wire = vec![width];
                        wire.extend(vec![0; len]);
                        assert!(!decode_wire(ty, len, None, &wire).await.unwrap().is_null());
                    } else {
                        let result = decode_wire(ty, len, None, &[received]).await;
                        assert!(
                            matches!(result, Err(Error::Protocol(_))),
                            "{ty:?} {width}/{received}: {result:?}"
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn scalar_decoders_reject_invalid_wire_lengths() {
        fn reader(bytes: &[u8]) -> impl crate::SqlReadBytes {
            BytesMut::from(bytes).into_sql_read_bytes()
        }

        let mut input = reader(&[2]);
        assert!(matches!(
            bit::decode(&mut input).await,
            Err(Error::Protocol(_))
        ));

        #[cfg(feature = "tds73")]
        {
            let mut input = reader(&[2]);
            assert!(matches!(
                date::decode(&mut input).await,
                Err(Error::Protocol(_))
            ));
        }

        let mut input = reader(&[]);
        assert!(matches!(
            datetimen::decode(&mut input, 1, 1).await,
            Err(Error::Protocol(_))
        ));

        let mut input = reader(&[3]);
        assert!(matches!(
            float::decode(&mut input, 8).await,
            Err(Error::Protocol(_))
        ));

        let mut input = reader(&[15]);
        assert!(matches!(
            guid::decode(&mut input).await,
            Err(Error::Protocol(_))
        ));

        let mut input = reader(&[]);
        assert!(matches!(
            money::decode(&mut input, 1).await,
            Err(Error::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn string_and_legacy_lob_decoders_cover_malformed_and_null_values() {
        let mut input = BytesMut::from(&[1, 0, b'x'][..]).into_sql_read_bytes();
        assert!(matches!(
            string::decode(&mut input, VarLenType::BigVarChar, 8, None).await,
            Err(Error::Protocol(_))
        ));

        let mut input = BytesMut::from(&[1, 0, b'x'][..]).into_sql_read_bytes();
        assert!(matches!(
            string::decode(&mut input, VarLenType::NVarchar, 8, None).await,
            Err(Error::Protocol(_))
        ));

        let mut input = BytesMut::from(&[2, 0, 0, 0xd8][..]).into_sql_read_bytes();
        assert!(string::decode(&mut input, VarLenType::Xml, 8, None)
            .await
            .is_err());

        assert!(matches!(
            decode_wire(VarLenType::Image, 3, None, &[0]).await.unwrap(),
            ColumnData::Binary(None)
        ));

        assert!(matches!(
            decode_wire(VarLenType::NText, 4, None, &[0]).await.unwrap(),
            ColumnData::String(None)
        ));
    }

    #[tokio::test]
    async fn nvarchar_rejects_lone_surrogates_by_default() {
        for payload in [&[0x00, 0xd8][..], &[0x00, 0xdc], &[0x3d, 0xd8, 0x41, 0x00]] {
            let err = decode_wire(
                VarLenType::NVarchar,
                40,
                Some(Collation::new(13632521, 52)),
                &short_string_wire(payload),
            )
            .await
            .expect_err("strict decoding must reject an unpaired surrogate");
            assert!(
                matches!(&err, Error::Encoding(m) if m.contains("lossy_utf16_decoding")),
                "{err:?}"
            );
        }
    }

    #[tokio::test]
    async fn nvarchar_replaces_lone_surrogates_when_lossy() {
        for (payload, expected) in [
            (&[0x00, 0xd8][..], "\u{fffd}"),
            (&[0x00, 0xdc][..], "\u{fffd}"),
            (&[0x3d, 0xd8, 0x41, 0x00][..], "\u{fffd}A"),
        ] {
            let value = decode_wire_with(
                VarLenType::NVarchar,
                40,
                Some(Collation::new(13632521, 52)),
                &short_string_wire(payload),
                true,
            )
            .await
            .expect("lossy decoding keeps malformed row values readable");

            assert_eq!(decoded_string(value).as_deref(), Some(expected));
        }
    }

    #[tokio::test]
    async fn nchar_rejects_lone_surrogates_by_default() {
        for payload in [&[0x00, 0xd8][..], &[0x00, 0xdc], &[0x3d, 0xd8, 0x41, 0x00]] {
            let err = decode_wire(
                VarLenType::NChar,
                40,
                Some(Collation::new(13632521, 52)),
                &short_string_wire(payload),
            )
            .await
            .expect_err("strict decoding must reject an unpaired surrogate");
            assert!(
                matches!(&err, Error::Encoding(m) if m.contains("lossy_utf16_decoding")),
                "{err:?}"
            );
        }
    }

    #[tokio::test]
    async fn nchar_replaces_lone_surrogates_when_lossy() {
        for (payload, expected) in [
            (&[0x00, 0xd8][..], "\u{fffd}"),
            (&[0x00, 0xdc][..], "\u{fffd}"),
            (&[0x3d, 0xd8, 0x41, 0x00][..], "\u{fffd}A"),
        ] {
            let value = decode_wire_with(
                VarLenType::NChar,
                40,
                Some(Collation::new(13632521, 52)),
                &short_string_wire(payload),
                true,
            )
            .await
            .expect("lossy decoding keeps malformed row values readable");

            assert_eq!(decoded_string(value).as_deref(), Some(expected));
        }
    }

    #[tokio::test]
    async fn image_values_decode_with_and_without_a_text_pointer() {
        assert_eq!(
            decode_wire(VarLenType::Image, 3, None, &[0]).await.unwrap(),
            ColumnData::Binary(None)
        );

        let mut wire = BytesMut::new();
        wire.put_u8(2); // text pointer length
        wire.extend_from_slice(&[9, 9]); // text pointer
        wire.put_u64_le(0); // timestamp
        wire.put_u32_le(3);
        wire.extend_from_slice(&[1, 2, 3]);
        assert_eq!(
            decode_wire(VarLenType::Image, 3, None, &wire)
                .await
                .unwrap(),
            ColumnData::Binary(Some(vec![1, 2, 3].into()))
        );
    }

    #[tokio::test]
    async fn legacy_lob_lengths_are_checked_before_reading_the_payload() {
        for ty in [VarLenType::Text, VarLenType::NText, VarLenType::Image] {
            let collation = (ty != VarLenType::Image).then(|| Collation::new(0x0409, 0));
            for (max, length) in [(2, 4_u32), (0, 2), (0xffff_ffff, 0x8000_0000)] {
                let header = legacy_lob_header(length);
                let result = decode_wire(ty, max, collation, &header).await;
                assert!(
                    matches!(result, Err(Error::Protocol(_))),
                    "{ty:?} {length}: {result:?}"
                );
                if ty == VarLenType::NText {
                    let info = TypeInfo::VarLenSized(VarLenContext::new(ty, max, collation));
                    let result =
                        ColumnData::decode_raw(&mut header.into_sql_read_bytes(), &info).await;
                    assert!(matches!(result, Err(Error::Protocol(_))), "{result:?}");
                }
            }
        }
    }

    #[tokio::test]
    async fn ntext_rejects_lone_surrogates_by_default() {
        for payload in [[0x00, 0xd8], [0x00, 0xdc]] {
            let err = decode_wire(VarLenType::NText, 40, None, &ntext_wire(&payload))
                .await
                .expect_err("strict decoding must reject an unpaired surrogate");
            assert!(
                matches!(&err, Error::Encoding(m) if m.contains("ntext")),
                "{err:?}"
            );
        }
    }

    #[tokio::test]
    async fn ntext_replaces_lone_surrogates_when_lossy() {
        for payload in [[0x00, 0xd8], [0x00, 0xdc]] {
            let value = decode_wire_with(VarLenType::NText, 40, None, &ntext_wire(&payload), true)
                .await
                .expect("lossy decoding keeps malformed row values readable");

            assert_eq!(decoded_string(value).as_deref(), Some("\u{fffd}"));
        }
    }

    #[tokio::test]
    async fn unicode_row_values_preserve_valid_text() {
        let cases: &[(&[u8], &str)] = &[
            (&[0x2d, 0x4e, 0x87, 0x65], "中文"),
            (&[0x3d, 0xd8, 0x00, 0xde], "😀"),
        ];

        for (payload, expected) in cases {
            let nvarchar = decode_wire(
                VarLenType::NVarchar,
                40,
                Some(Collation::new(13632521, 52)),
                &short_string_wire(payload),
            )
            .await
            .expect("valid UTF-16 must decode");
            let ntext = decode_wire(VarLenType::NText, 40, None, &ntext_wire(payload))
                .await
                .expect("valid NTEXT UTF-16 must decode");

            assert_eq!(decoded_string(nvarchar).as_deref(), Some(*expected));
            assert_eq!(decoded_string(ntext).as_deref(), Some(*expected));
        }
    }

    #[tokio::test]
    async fn unicode_row_values_preserve_nulls() {
        let nvarchar = decode_wire(
            VarLenType::NVarchar,
            40,
            Some(Collation::new(13632521, 52)),
            &[0xff, 0xff],
        )
        .await
        .expect("NULL nvarchar must decode");
        let ntext = decode_wire(VarLenType::NText, 0, None, &[0])
            .await
            .expect("NULL ntext must decode");

        assert_eq!(decoded_string(nvarchar), None);
        assert_eq!(decoded_string(ntext), None);
    }

    #[tokio::test]
    async fn utf16_lengths_are_checked_for_decoded_and_raw_rows() {
        let mut known = BytesMut::new();
        known.put_u64_le(3);
        let mut unknown = BytesMut::new();
        unknown.put_u64_le(u64::MAX - 1);
        unknown.put_u32_le(3);
        unknown.put_slice(b"abc");
        unknown.put_u32_le(0);
        for (ty, size, bytes) in [
            (VarLenType::NChar, 4, &[3, 0, 65, 0, 66][..]),
            (VarLenType::NVarchar, 4, &[3, 0][..]),
            (VarLenType::NVarchar, 0xffff, &known[..]),
            (VarLenType::NVarchar, 0xffff, &unknown[..]),
        ] {
            let info = TypeInfo::VarLenSized(VarLenContext::new(ty, size, None));
            let mut raw = BytesMut::from(bytes).into_sql_read_bytes();
            let result = ColumnData::decode_raw(&mut raw, &info).await;
            assert!(
                matches!(result, Err(Error::Protocol(_))),
                "{ty:?}: {result:?}"
            );
            for lossy in [false, true] {
                let result = decode_wire_with(ty, size, None, bytes, lossy).await;
                assert!(
                    matches!(result, Err(Error::Protocol(_))),
                    "{ty:?}: {result:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn utf16_code_units_can_span_plp_chunks() {
        let ty = VarLenType::NVarchar;
        let info = TypeInfo::VarLenSized(VarLenContext::new(ty, 0xffff, None));
        for total in [4, u64::MAX - 1] {
            let mut wire = BytesMut::new();
            wire.put_u64_le(total);
            let payload = [0x3d, 0xd8, 0, 0xde];
            for byte in payload {
                wire.put_u32_le(1);
                wire.put_u8(byte);
            }
            wire.put_u32_le(0);
            let value = decode_wire(ty, 0xffff, None, &wire).await.unwrap();
            assert_eq!(decoded_string(value).as_deref(), Some("😀"));
            let mut raw = wire.into_sql_read_bytes();
            assert_eq!(
                ColumnData::decode_raw(&mut raw, &info)
                    .await
                    .unwrap()
                    .unwrap(),
                payload
            );
        }
    }

    #[tokio::test]
    async fn unicode_row_values_reject_odd_byte_lengths() {
        let nvarchar = decode_wire(
            VarLenType::NVarchar,
            40,
            Some(Collation::new(13632521, 52)),
            &short_string_wire(&[0x41, 0x00, 0x42]),
        )
        .await
        .expect_err("odd nvarchar length must be a protocol error");
        let ntext = decode_wire(
            VarLenType::NText,
            40,
            None,
            &ntext_wire(&[0x41, 0x00, 0x42]),
        )
        .await
        .expect_err("odd ntext length must be a protocol error");

        assert!(matches!(nvarchar, Error::Protocol(_)));
        assert!(matches!(ntext, Error::Protocol(_)));
    }

    #[tokio::test]
    async fn bigvarchar_keeps_codepage_decoding() {
        let value = decode_wire(
            VarLenType::BigVarChar,
            40,
            Some(Collation::new(13632521, 52)),
            &short_string_wire(b"plain varchar"),
        )
        .await
        .expect("varchar must keep using its codepage decoder");

        assert_eq!(decoded_string(value).as_deref(), Some("plain varchar"));
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn xml_keeps_strict_utf16_decoding() {
        let reader = &mut short_string_wire(&[0x00, 0xd8]).into_sql_read_bytes();
        let error = ColumnData::decode(
            reader,
            &TypeInfo::Xml {
                schema: None,
                size: 40,
            },
        )
        .await
        .expect_err("malformed XML must retain strict UTF-16 decoding");

        assert!(matches!(error, Error::Utf16));
    }

    async fn test_round_trip(ti: TypeInfo, d: ColumnData<'_>) {
        let mut buf = BytesMut::new();
        let mut buf_with_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ti);

        d.clone()
            .encode(&mut buf_with_ti)
            .expect("encode must succeed");

        let reader = &mut buf.into_sql_read_bytes();
        let nd = ColumnData::decode(reader, &ti)
            .await
            .expect("decode must succeed");

        assert_eq!(nd, d);

        reader
            .read_u8()
            .await
            .expect_err("decode must consume entire buffer");
    }

    #[tokio::test]
    async fn native_types_and_their_text_fallbacks() {
        let mut json = BytesMut::from(&u64::MAX.to_le_bytes()[..]).into_sql_read_bytes();
        assert_eq!(
            ColumnData::decode(&mut json, &TypeInfo::Json)
                .await
                .unwrap(),
            ColumnData::String(None)
        );
        let text = TypeInfo::Json.for_sending();
        assert!(
            matches!(&text, TypeInfo::VarLenSized(ctx) if ctx.r#type() == VarLenType::NVarchar && ctx.is_max_length())
        );
        let vector = Vector::new(vec![1., 2.]).unwrap();
        let ty = TypeInfo::Vector {
            dimensions: 2,
            element_type: vector.element_type(),
        };
        let value = ColumnData::Vector(Some(Cow::Borrowed(&vector)));
        assert!(!value.is_null());
        assert!(ColumnData::Vector(None).is_null());
        assert_eq!(ColumnData::Vector(None).type_name(), "nvarchar(4000)");
        test_round_trip(ty.clone(), value.clone()).await;
        test_round_trip(ty, ColumnData::Vector(None)).await;
        let mut buf = BytesMut::new();
        value
            .encode(&mut BytesMutWithTypeInfo::new(&mut buf).with_type_info(&text))
            .unwrap();
        let decoded = ColumnData::decode(&mut buf.into_sql_read_bytes(), &text)
            .await
            .unwrap();
        assert_eq!(Vector::from_sql(&decoded).unwrap(), Some(vector));
        assert!(matches!(
            Vector::from_sql(&ColumnData::I32(Some(3))),
            Err(Error::Conversion(_))
        ));
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn lob_lengths_are_checked_without_allocating_the_payload() {
        assert_eq!(lob_length(4_294_967_295, "image").unwrap(), u32::MAX);
        assert!(matches!(
            lob_length(4_294_967_296, "text/ntext"),
            Err(Error::BulkInput(_))
        ));
    }

    #[tokio::test]
    async fn ntext_raw_handles_null_and_odd_byte_counts() {
        let info = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NText, 40, None));
        let mut reader = BytesMut::from(&[0][..]).into_sql_read_bytes();
        assert_eq!(
            ColumnData::decode_raw(&mut reader, &info).await.unwrap(),
            None
        );
        let mut reader =
            BytesMut::from(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0][..]).into_sql_read_bytes();
        assert!(matches!(
            ColumnData::decode_raw(&mut reader, &info).await,
            Err(Error::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn i32_with_varlen_int() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 4, None)),
            ColumnData::I32(Some(42)),
        )
        .await;
    }

    #[tokio::test]
    async fn none_with_varlen_int() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 4, None)),
            ColumnData::I32(None),
        )
        .await;
    }

    #[tokio::test]
    async fn i32_with_fixedlen_int() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Int4),
            ColumnData::I32(Some(42)),
        )
        .await;
    }

    #[tokio::test]
    async fn bit_with_varlen_bit() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Bitn, 1, None)),
            ColumnData::Bit(Some(true)),
        )
        .await;
    }

    #[tokio::test]
    async fn none_with_varlen_bit() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Bitn, 1, None)),
            ColumnData::Bit(None),
        )
        .await;
    }

    #[tokio::test]
    async fn bit_with_fixedlen_bit() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Bit),
            ColumnData::Bit(Some(true)),
        )
        .await;
    }

    #[tokio::test]
    async fn u8_with_varlen_int() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 1, None)),
            ColumnData::U8(Some(8u8)),
        )
        .await;
    }

    #[tokio::test]
    async fn none_u8_with_varlen_int() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 1, None)),
            ColumnData::U8(None),
        )
        .await;
    }

    #[tokio::test]
    async fn u8_with_fixedlen_int() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Int1),
            ColumnData::U8(Some(8u8)),
        )
        .await;
    }

    #[tokio::test]
    async fn i16_with_varlen_intn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 2, None)),
            ColumnData::I16(Some(8i16)),
        )
        .await;
    }

    #[tokio::test]
    async fn none_i16_with_varlen_intn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 2, None)),
            ColumnData::I16(None),
        )
        .await;
    }

    #[tokio::test]
    async fn none_with_varlen_intn() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Int2),
            ColumnData::I16(Some(8i16)),
        )
        .await;
    }

    #[tokio::test]
    async fn i64_with_varlen_intn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 8, None)),
            ColumnData::I64(Some(8i64)),
        )
        .await;
    }

    #[tokio::test]
    async fn i64_none_with_varlen_intn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 8, None)),
            ColumnData::I64(None),
        )
        .await;
    }

    #[tokio::test]
    async fn i64_with_fixedlen_int8() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Int8),
            ColumnData::I64(Some(8i64)),
        )
        .await;
    }

    #[tokio::test]
    async fn f32_with_varlen_floatn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Floatn, 4, None)),
            ColumnData::F32(Some(8f32)),
        )
        .await;
    }

    #[tokio::test]
    async fn null_f32_with_varlen_floatn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Floatn, 4, None)),
            ColumnData::F32(None),
        )
        .await;
    }

    #[tokio::test]
    async fn f32_with_fixedlen_float4() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Float4),
            ColumnData::F32(Some(8f32)),
        )
        .await;
    }

    #[tokio::test]
    async fn f64_with_varlen_floatn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Floatn, 8, None)),
            ColumnData::F64(Some(8f64)),
        )
        .await;
    }

    #[tokio::test]
    async fn none_f64_with_varlen_floatn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Floatn, 8, None)),
            ColumnData::F64(None),
        )
        .await;
    }

    /// Encodes `d` for `ti` and decodes it back: `f64` and `Numeric` are
    /// accepted for money columns but decode as `ColumnData::Money`.
    async fn encode_then_decode(ti: &TypeInfo, d: ColumnData<'_>) -> ColumnData<'static> {
        let mut buf = BytesMut::new();
        let mut buf_with_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(ti);
        d.encode(&mut buf_with_ti).expect("encode must succeed");
        let reader = &mut buf.into_sql_read_bytes();
        ColumnData::decode(reader, ti)
            .await
            .expect("decode must succeed")
    }

    #[tokio::test]
    async fn f64_into_money_decodes_as_exact_money() {
        for (len, value, scaled) in [
            (8, 3.5, 35_000),
            (8, -1234.5678, -12_345_678),
            (4, 214748.3647, 2_147_483_647),
        ] {
            let ti = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, len, None));
            let back = encode_then_decode(&ti, ColumnData::F64(Some(value))).await;
            assert_eq!(back, ColumnData::Money(Some(scaled)));
            assert_eq!(f64::from_sql(&back).unwrap(), Some(value));
        }
        let ti = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, 8, None));
        assert_eq!(
            encode_then_decode(&ti, ColumnData::F64(None)).await,
            ColumnData::Money(None)
        );
    }

    #[tokio::test]
    async fn money_round_trips_at_both_extremes() {
        let money = [i64::MIN, -1, 0, 1, i64::MAX];
        let smallmoney = [i64::from(i32::MIN), -1, 0, 1, i64::from(i32::MAX)];
        for (len, values) in [(8, money), (4, smallmoney)] {
            let fixed = if len == 8 {
                FixedLenType::Money
            } else {
                FixedLenType::Money4
            };
            for v in values {
                test_round_trip(
                    TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, len, None)),
                    ColumnData::Money(Some(v)),
                )
                .await;
                test_round_trip(TypeInfo::FixedLen(fixed), ColumnData::Money(Some(v))).await;
            }
            test_round_trip(
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, len, None)),
                ColumnData::Money(None),
            )
            .await;
        }
    }

    #[test]
    fn money_out_of_range_for_smallmoney_fails() {
        for ti in [
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, 4, None)),
            TypeInfo::FixedLen(FixedLenType::Money4),
        ] {
            let mut buf = BytesMut::new();
            let mut buf_with_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ti);
            let err = ColumnData::Money(Some(i64::from(i32::MAX) + 1))
                .encode(&mut buf_with_ti)
                .expect_err("out of range");
            assert!(matches!(err, Error::BulkInput(_)), "{err:?}");
        }
    }

    #[test]
    fn money_reads_exactly_as_numeric_and_rounded_as_f64() {
        // 900719925474099.0001 and .0002: about 9.0e18 ten-thousandths,
        // where adjacent f64 values are 1024 apart.
        let a = ColumnData::Money(Some(9_007_199_254_740_990_001));
        let b = ColumnData::Money(Some(9_007_199_254_740_990_002));
        assert_eq!(
            Numeric::from_sql(&a).unwrap(),
            Some(Numeric::new_with_scale(9_007_199_254_740_990_001, 4))
        );
        assert_eq!(
            Numeric::from_sql(&b).unwrap().unwrap().to_string(),
            "900719925474099.0002"
        );
        assert_eq!(f64::from_sql(&a).unwrap(), f64::from_sql(&b).unwrap());
        assert_eq!(f64::from_sql(&ColumnData::Money(None)).unwrap(), None);
        assert_eq!(Numeric::from_sql(&ColumnData::Money(None)).unwrap(), None);
        assert_eq!(
            Numeric::from_sql(&ColumnData::Money(Some(i64::MIN)))
                .unwrap()
                .unwrap()
                .to_string(),
            "-922337203685477.5808"
        );
        assert!(i64::from_sql(&a).is_err());
        assert!(f32::from_sql(&a).is_err());
    }

    #[test]
    fn money_parameters_are_sent_as_moneyn() {
        let mut buf = BytesMut::new();
        let mut dst = BytesMutWithTypeInfo::new(&mut buf);
        ColumnData::Money(Some(-2)).encode(&mut dst).unwrap();
        ColumnData::Money(None).encode(&mut dst).unwrap();
        assert_eq!(
            &buf[..],
            &[0x6e, 8, 8, 0xff, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0x6e, 8, 0][..]
        );
        assert!(!ColumnData::Money(None).is_untyped_null());
        assert_eq!(ColumnData::Money(None).type_name(), "money");
    }

    #[tokio::test]
    async fn f64_out_of_range_for_smallmoney_fails() {
        let ti = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, 4, None));
        let d = ColumnData::F64(Some(1e12));

        let mut buf = BytesMut::new();
        let mut buf_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ti);

        match d.encode(&mut buf_ti) {
            Err(Error::BulkInput(_)) => {}
            other => panic!("Expected Error::BulkInput, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn f64_with_fixedlen_float8() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Float8),
            ColumnData::F64(Some(8f64)),
        )
        .await;
    }

    #[tokio::test]
    async fn guid_with_varlen_guid() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Guid, 16, None)),
            ColumnData::Guid(Some(Uuid::new_v4())),
        )
        .await;
    }

    #[tokio::test]
    async fn none_guid_with_varlen_guid() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Guid, 16, None)),
            ColumnData::Guid(None),
        )
        .await;
    }

    #[test]
    fn numeric_rpc_at_max_scale() {
        let limit = 10_i128.pow(38);
        for coefficient in [1 - limit, -1, 0, 1, limit - 1] {
            let value = ColumnData::Numeric(Some(Numeric::new_with_scale(coefficient, 38)));
            assert_eq!(value.type_name(), "numeric(38,38)");
            let mut bytes = BytesMut::new();
            value
                .encode(&mut BytesMutWithTypeInfo::new(&mut bytes))
                .unwrap();
            assert_eq!(
                &bytes[..5],
                &[u8::from(VarLenType::Numericn), 17, 38, 38, 17]
            );
        }
    }

    #[tokio::test]
    async fn numeric_width_is_checked_before_the_sign() {
        for ty in [VarLenType::Decimaln, VarLenType::Numericn] {
            for size in [5, 9, 13, 17] {
                let info = TypeInfo::VarLenSizedPrecision {
                    ty,
                    size,
                    precision: 9,
                    scale: 2,
                };
                for len in 0..=u8::MAX {
                    let mut wire = BytesMut::from(&[len][..]);
                    let valid = matches!(len, 5 | 9 | 13 | 17) && usize::from(len) <= size;
                    if valid {
                        wire.put_u8(1);
                        wire.put_u32_le(123);
                        wire.resize(usize::from(len) + 1, 0);
                    }
                    let result = ColumnData::decode(&mut wire.into_sql_read_bytes(), &info).await;
                    if len == 0 {
                        assert_eq!(result.unwrap(), ColumnData::Numeric(None));
                    } else if valid {
                        assert_eq!(
                            result.unwrap(),
                            ColumnData::Numeric(Some(Numeric::new_with_scale(123, 2)))
                        );
                    } else {
                        assert!(
                            matches!(result, Err(Error::Protocol(_))),
                            "{ty:?} {size}/{len}: {result:?}"
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn numeric_decode_respects_declared_precision() {
        for (precision, size) in [(3, 5), (38, 17)] {
            let limit = 10_u128.pow(u32::from(precision));
            for ty in [VarLenType::Numericn, VarLenType::Decimaln] {
                let info = TypeInfo::VarLenSizedPrecision {
                    ty,
                    size,
                    precision,
                    scale: precision,
                };
                for sign in [0, 1] {
                    for magnitude in [limit - 1, limit] {
                        let mut wire = BytesMut::new();
                        wire.extend_from_slice(&[u8::try_from(size).unwrap(), sign]);
                        wire.extend_from_slice(&magnitude.to_le_bytes()[..size - 1]);
                        let result =
                            ColumnData::decode(&mut wire.into_sql_read_bytes(), &info).await;
                        if magnitude == limit {
                            assert!(matches!(result, Err(Error::Protocol(_))), "{result:?}");
                        } else {
                            let expected = i128::try_from(magnitude).unwrap();
                            let n = Numeric::new_with_scale(
                                if sign == 0 { -expected } else { expected },
                                precision,
                            );
                            assert_eq!(result.unwrap(), ColumnData::Numeric(Some(n)));
                        }
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn numeric_with_varlen_sized_precision() {
        test_round_trip(
            TypeInfo::VarLenSizedPrecision {
                ty: VarLenType::Numericn,
                size: 17,
                precision: 18,
                scale: 0,
            },
            ColumnData::Numeric(Some(Numeric::new_with_scale(23, 0))),
        )
        .await;
    }

    #[tokio::test]
    async fn numeric_widened_to_column_scale_round_trips() {
        // Binding a scale-0 value (e.g. a whole-number `Decimal`) into a
        // column declared with a wider scale used to hit a `todo!()` panic;
        // now it's rescaled losslessly instead.
        test_round_trip(
            TypeInfo::VarLenSizedPrecision {
                ty: VarLenType::Numericn,
                size: 17,
                precision: 18,
                scale: 2,
            },
            ColumnData::Numeric(Some(Numeric::new_with_scale(23, 0))),
        )
        .await;
    }

    #[tokio::test]
    async fn numeric_narrowed_to_column_scale_loses_precision_returns_err_instead_of_panicking() {
        let ti = TypeInfo::VarLenSizedPrecision {
            ty: VarLenType::Numericn,
            size: 17,
            precision: 18,
            scale: 0,
        };
        let d = ColumnData::Numeric(Some(Numeric::new_with_scale(123, 2))); // 1.23

        let mut buf = BytesMut::new();
        let mut buf_with_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ti);
        let result = d.encode(&mut buf_with_ti);

        assert!(matches!(result, Err(crate::Error::BulkInput(_))));
    }

    #[tokio::test]
    async fn none_numeric_with_varlen_sized_precision() {
        test_round_trip(
            TypeInfo::VarLenSizedPrecision {
                ty: VarLenType::Numericn,
                size: 17,
                precision: 18,
                scale: 0,
            },
            ColumnData::Numeric(None),
        )
        .await;
    }

    #[tokio::test]
    async fn string_with_varlen_bigvarchar_and_default_ansi_collation() {
        // The collation Client uses for Config::send_string_parameters_as_unicode(false):
        // LCID 0x0409 (English - United States), matching SQL_Latin1_General_CP1_CI_AS.
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigVarChar,
                0xffff_ffff,
                Some(Collation::new(0x0409, 0)),
            )),
            ColumnData::String(Some("hello, world".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn string_with_varlen_bigchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigChar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("aaa".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn long_string_with_varlen_bigchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigChar,
                0x8ffff,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("aaa".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn none_long_string_with_varlen_bigchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigChar,
                0x8ffff,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(None),
        )
        .await;
    }

    #[tokio::test]
    async fn none_string_with_varlen_bigchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigChar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(None),
        )
        .await;
    }

    #[tokio::test]
    async fn string_with_varlen_bigvarchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigVarChar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("aaa".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn none_string_with_varlen_bigvarchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigVarChar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(None),
        )
        .await;
    }

    #[tokio::test]
    async fn empty_string_with_varlen_bigvarchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigVarChar,
                0x8ffff,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn string_with_varlen_nvarchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NVarchar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("hhh".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn none_string_with_varlen_nvarchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NVarchar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(None),
        )
        .await;
    }

    #[tokio::test]
    async fn empty_string_with_varlen_nvarchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NVarchar,
                0x8ffff,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn string_with_varlen_nchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NChar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("hhh".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn long_string_with_varlen_nchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NChar,
                0x8ffff,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(Some("hhh".into())),
        )
        .await;
    }

    #[tokio::test]
    async fn none_long_string_with_varlen_nchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NChar,
                0x8ffff,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(None),
        )
        .await;
    }

    #[tokio::test]
    async fn none_string_with_varlen_nchar() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NChar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::String(None),
        )
        .await;
    }

    #[tokio::test]
    async fn binary_with_varlen_bigbinary() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigBinary, 40, None)),
            ColumnData::Binary(Some(b"aaa".as_slice().into())),
        )
        .await;
    }

    #[tokio::test]
    async fn long_binary_with_varlen_bigbinary() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigBinary, 0x8ffff, None)),
            ColumnData::Binary(Some(b"aaa".as_slice().into())),
        )
        .await;
    }

    #[tokio::test]
    async fn none_binary_with_varlen_bigbinary() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigBinary, 40, None)),
            ColumnData::Binary(None),
        )
        .await;
    }

    #[tokio::test]
    async fn none_long_binary_with_varlen_bigbinary() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigBinary, 0x8ffff, None)),
            ColumnData::Binary(None),
        )
        .await;
    }

    #[tokio::test]
    async fn binary_with_varlen_bigvarbin() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigVarBin, 40, None)),
            ColumnData::Binary(Some(b"aaa".as_slice().into())),
        )
        .await;
    }

    #[tokio::test]
    async fn none_binary_with_varlen_bigvarbin() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigVarBin, 40, None)),
            ColumnData::Binary(None),
        )
        .await;
    }

    #[tokio::test]
    async fn empty_binary_with_varlen_bigvarbin() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::BigVarBin,
                0x8ffff,
                Some(Collation::new(13632521, 52)),
            )),
            ColumnData::Binary(Some(b"".as_slice().into())),
        )
        .await;
    }

    #[test]
    fn raw_temporal_inputs_fail_before_the_value_header() {
        for value in [
            ColumnData::DateTime(Some(DateTime::new(-53_691, 0))),
            ColumnData::DateTime(Some(DateTime::new(2_958_464, 0))),
            ColumnData::DateTime(Some(DateTime::new(0, 25_920_000))),
            ColumnData::SmallDateTime(Some(SmallDateTime::new(0, 1440))),
            ColumnData::SmallDateTime(Some(SmallDateTime::new(200, 3000))),
            #[cfg(feature = "tds73")]
            ColumnData::Date(Some(Date::new(3_652_059))),
            #[cfg(feature = "tds73")]
            ColumnData::Time(Some(Time::new(86_400, 0))),
            #[cfg(feature = "tds73")]
            ColumnData::DateTime2(Some(DateTime2::new(Date::new(0), Time::new(86_400, 0)))),
            #[cfg(feature = "tds73")]
            ColumnData::DateTime2(Some(DateTime2::new(Date::new(3_652_059), Time::new(0, 7)))),
        ] {
            let mut bytes = BytesMut::new();
            let rpc = value
                .clone()
                .encode(&mut BytesMutWithTypeInfo::new(&mut bytes));
            assert!(
                matches!(rpc, Err(Error::Conversion(_))),
                "{value:?}: {rpc:?}"
            );
            assert!(bytes.is_empty());
            let variant =
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::SSVariant, 8016, None));
            let bulk =
                value.encode(&mut BytesMutWithTypeInfo::new(&mut bytes).with_type_info(&variant));
            assert!(matches!(bulk, Err(Error::BulkInput(_))), "{bulk:?}");
            assert!(bytes.is_empty());
        }
    }

    #[tokio::test]
    async fn invalid_legacy_time_fields_are_protocol_errors() {
        for (days, ticks) in [(-53_691_i32, 0_u32), (2_958_464, 0), (0, 25_920_000)] {
            let mut bytes = BytesMut::new();
            bytes.put_i32_le(days);
            bytes.put_u32_le(ticks);
            assert!(matches!(
                DateTime::decode(&mut bytes.into_sql_read_bytes()).await,
                Err(Error::Protocol(_))
            ));
        }
        let mut bytes = BytesMut::new();
        bytes.put_u16_le(0);
        bytes.put_u16_le(1440);
        assert!(matches!(
            SmallDateTime::decode(&mut bytes.into_sql_read_bytes()).await,
            Err(Error::Protocol(_))
        ));
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn invalid_date_and_time_fields_are_protocol_errors() {
        let days = 3_652_059_u32.to_le_bytes();
        let date = BytesMut::from(&days[..3]);
        assert!(matches!(
            Date::decode(&mut date.into_sql_read_bytes()).await,
            Err(Error::Protocol(_))
        ));
        for (scale, width) in [(0, 3), (3, 4), (7, 5)] {
            let midnight = 86_400 * 10_u64.pow(scale);
            let time = BytesMut::from(&midnight.to_le_bytes()[..width]);
            assert!(matches!(
                Time::decode(
                    &mut time.into_sql_read_bytes(),
                    usize::try_from(scale).unwrap(),
                    width
                )
                .await,
                Err(Error::Protocol(_))
            ));
        }
        let mut dt = BytesMut::from(&[0, 0, 0][..]);
        dt.extend_from_slice(&days[..3]);
        assert!(matches!(
            DateTime2::decode(&mut dt.into_sql_read_bytes(), 0, 3).await,
            Err(Error::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn datetime_with_varlen_datetimen() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 8, None)),
            ColumnData::DateTime(Some(DateTime::new(200, 3000))),
        )
        .await;
    }

    #[tokio::test]
    async fn none_datetime_with_varlen_datetimen() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 8, None)),
            ColumnData::DateTime(None),
        )
        .await;
    }

    #[tokio::test]
    async fn datetime_with_fixedlen_datetime() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Datetime),
            ColumnData::DateTime(Some(DateTime::new(200, 3000))),
        )
        .await;
    }

    #[tokio::test]
    async fn smalldatetime_with_varlen_datetimen() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 4, None)),
            ColumnData::SmallDateTime(Some(SmallDateTime::new(200, 1439))),
        )
        .await;
    }

    #[tokio::test]
    async fn none_smalldatetime_with_varlen_datetimen() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 4, None)),
            ColumnData::SmallDateTime(None),
        )
        .await;
    }

    #[tokio::test]
    async fn smalldatetime_with_fixedlen_datetime4() {
        test_round_trip(
            TypeInfo::FixedLen(FixedLenType::Datetime4),
            ColumnData::SmallDateTime(Some(SmallDateTime::new(200, 1439))),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn date_with_varlen_daten() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Daten, 3, None)),
            ColumnData::Date(Some(Date::new(200))),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn none_date_with_varlen_daten() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Daten, 3, None)),
            ColumnData::Date(None),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn time_with_varlen_timen() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Timen, 7, None)),
            ColumnData::Time(Some(Time::new(55, 7))),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn none_time_with_varlen_timen() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Timen, 7, None)),
            ColumnData::Time(None),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn datetime2_with_varlen_datetime2() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetime2, 7, None)),
            ColumnData::DateTime2(Some(DateTime2::new(Date::new(55), Time::new(222, 7)))),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn none_datetime2_with_varlen_datetime2() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetime2, 7, None)),
            ColumnData::DateTime2(None),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn datetimeoffset_with_varlen_datetimeoffsetn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::DatetimeOffsetn, 7, None)),
            ColumnData::DateTimeOffset(Some(DateTimeOffset::new(
                DateTime2::new(Date::new(55), Time::new(222, 7)),
                -8,
            ))),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn none_datetimeoffset_with_varlen_datetimeoffsetn() {
        test_round_trip(
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::DatetimeOffsetn, 7, None)),
            ColumnData::DateTimeOffset(None),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn xml_with_xml() {
        test_round_trip(
            TypeInfo::Xml {
                schema: None,
                size: 0xfffffffffffffffe_usize,
            },
            ColumnData::Xml(Some(Cow::Owned(XmlData::new("<a>ddd</a>")))),
        )
        .await;
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn none_xml_with_xml() {
        test_round_trip(
            TypeInfo::Xml {
                schema: None,
                size: 0xfffffffffffffffe_usize,
            },
            ColumnData::Xml(None),
        )
        .await;
    }

    #[tokio::test]
    async fn invalid_type_fails() {
        let data = vec![
            (
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Floatn, 4, None)),
                ColumnData::I32(Some(42)),
            ),
            (
                TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Floatn, 4, None)),
                ColumnData::I32(None),
            ),
            (
                TypeInfo::FixedLen(FixedLenType::Int4),
                ColumnData::I32(None),
            ),
        ];

        for (ti, d) in data {
            let mut buf = BytesMut::new();
            let mut buf_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ti);

            let err = d.encode(&mut buf_ti).expect_err("encode should fail");

            if let Error::BulkInput(_) = err {
            } else {
                panic!("Expected: Error::BulkInput, got: {:?}", err);
            }
        }
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn datetime2_encodes_as_datetimen_for_bulk_insert() {
        // 2024-01-15, scale 7 (100ns increments).
        let date = Date::new(738_901); // days since 0001-01-01
        let time = Time::new(453_780_000_000, 7); // 12:36:18 as 100ns increments
        let dt2 = ColumnData::DateTime2(Some(DateTime2::new(date, time)));

        let ti = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 8, None));

        let mut buf = BytesMut::new();
        let mut buf_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ti);
        dt2.encode(&mut buf_ti).expect("encode must succeed");

        let reader = &mut buf.into_sql_read_bytes();
        let decoded = ColumnData::decode(reader, &ti)
            .await
            .expect("decode must succeed");

        // datetime's epoch is 1900-01-01; 738901 - 693595 = 45306 days later.
        let expected_days = 45_306;
        // 453_780_000_000 (100ns units, i.e. 45378s = 12:36:18) -> 1/300-of-
        // a-second units: 45378 * 300 = 13_613_400.
        let expected_seconds_fragments = 13_613_400;

        assert_eq!(
            ColumnData::DateTime(Some(crate::tds::time::DateTime::new(
                expected_days,
                expected_seconds_fragments
            ))),
            decoded
        );
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn datetime2_before_1753_rejected_for_bulk_insert() {
        let date = Date::new(1); // 0001-01-02, long before 1753-01-01
        let time = Time::new(0, 7);
        let dt2 = ColumnData::DateTime2(Some(DateTime2::new(date, time)));

        let ti = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetimen, 8, None));

        let mut buf = BytesMut::new();
        let mut buf_ti = BytesMutWithTypeInfo::new(&mut buf).with_type_info(&ti);

        match dt2.encode(&mut buf_ti) {
            Err(Error::Conversion(_)) => {}
            other => panic!("Expected Error::Conversion, got: {:?}", other),
        }
    }

    #[test]
    fn column_data_round_trips_through_its_own_sql_traits() {
        let original = ColumnData::I32(Some(42));

        assert_eq!(original, original.to_sql());
        assert_eq!(original.clone(), original.clone().into_sql());

        let from_ref = <ColumnData<'_> as FromSql>::from_sql(&original)
            .expect("from_sql must succeed")
            .expect("value must be Some");
        assert_eq!(original, from_ref);

        let from_owned = ColumnData::from_sql_owned(original.clone())
            .expect("from_sql_owned must succeed")
            .expect("value must be Some");
        assert_eq!(original, from_owned);
    }

    #[tokio::test]
    async fn xml_columns_keep_their_schema_collection() {
        let schema = std::sync::Arc::new(crate::xml::XmlSchema::new("db", "dbo", "coll"));
        let units: Vec<u8> = "<a/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let reader = &mut short_string_wire(&units).into_sql_read_bytes();
        let value = ColumnData::decode(
            reader,
            &TypeInfo::Xml {
                schema: Some(schema.clone()),
                size: 40,
            },
        )
        .await
        .unwrap();
        let ColumnData::Xml(Some(xml)) = value else {
            panic!("expected xml, got {value:?}");
        };
        assert_eq!(xml.to_string(), "<a/>");
        assert!(xml.schema().is_some());
    }

    #[tokio::test]
    async fn the_null_fixed_type_decodes_as_a_null_bit() {
        let reader = &mut BytesMut::new().into_sql_read_bytes();
        let value = ColumnData::decode(reader, &TypeInfo::FixedLen(FixedLenType::Null))
            .await
            .unwrap();
        assert_eq!(value, ColumnData::Bit(None));
    }

    #[test]
    fn the_typed_buffer_borrows_its_bytes() {
        use std::borrow::Borrow;
        let mut bytes = BytesMut::from(&[1u8, 2, 3][..]);
        let buffer = BytesMutWithTypeInfo::new(&mut bytes);
        let borrowed: &[u8] = buffer.borrow();
        assert_eq!(borrowed, &[1, 2, 3]);
    }

    #[tokio::test]
    async fn legacy_lob_type_selects_the_text_encoding() {
        let collation = Some(Collation::new(0x0409, 0));
        // The same two bytes are a single UTF-16 unit or two code-page
        // characters. SQL Server supplies a collation for both types.
        let wire = ntext_wire(b"AB");
        for (ty, expected) in [(VarLenType::Text, "AB"), (VarLenType::NText, "\u{4241}")] {
            let value = decode_wire(ty, 2, collation, &wire).await.unwrap();
            assert_eq!(decoded_string(value).as_deref(), Some(expected));
        }
        // Missing TEXT metadata must not silently switch to NTEXT.
        let result = decode_wire(VarLenType::Text, 2, None, &wire).await;
        assert!(matches!(result, Err(Error::Protocol(_))), "{result:?}");
    }

    #[tokio::test]
    async fn text_values_decode_in_the_column_collation() {
        let collation = Some(Collation::new(0x0409, 0));
        let mut wire = BytesMut::new();
        wire.put_u8(16);
        wire.extend_from_slice(&[0; 16]);
        wire.put_i32_le(0);
        wire.put_u32_le(0);
        wire.put_u32_le(3);
        wire.extend_from_slice(b"abc");
        let value = decode_wire(VarLenType::Text, 3, collation, &wire)
            .await
            .unwrap();
        assert_eq!(decoded_string(value).as_deref(), Some("abc"));

        // A NULL text pointer.
        let value = decode_wire(VarLenType::Text, 3, collation, &[0])
            .await
            .unwrap();
        assert_eq!(value, ColumnData::String(None));
    }
}
