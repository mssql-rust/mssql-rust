use asynchronous_codec::BytesMut;
use bytes::BufMut;

use crate::{tds::Collation, vector::VectorElementType, xml::XmlSchema, Error, SqlReadBytes};
use std::{convert::TryFrom, sync::Arc};

use super::Encode;
use crate::num::{convert, convert_wire};

/// The 2-byte length-field value that declares the `(max)` form of a type.
const MAX_LENGTH_MARKER: u16 = 0xffff;

/// The in-memory length that declares the `(max)` form of a type, as the
/// driver passes it for `VARCHAR(MAX)` and similar columns.
const MAX_LENGTH_DECLARED: usize = 0xffff_ffff;

/// A length of a column in bytes or characters.
///
/// Exhaustive on purpose (spec/public-enum-evolution ENUM-6): a length is
/// either declared or `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeLength {
    /// The number of bytes (or characters) reserved in the column.
    Limited(u16),
    /// Unlimited, stored in the heap outside of the row.
    Max,
}

/// Describes a type of a column.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TypeInfo {
    /// A type with a size fixed by its type alone (e.g. `INT`, `BIT`).
    FixedLen(FixedLenType),
    /// A variable-length type whose size is carried alongside its type
    /// (e.g. `VARCHAR(n)`, `NUMERIC`, `DATETIME2`).
    VarLenSized(VarLenContext),
    /// A variable-length type that additionally carries a decimal precision
    /// and scale (e.g. `DECIMAL(p, s)`).
    VarLenSizedPrecision {
        /// The underlying wire type.
        ty: VarLenType,
        /// The size, in bytes.
        size: usize,
        /// The total number of digits.
        precision: u8,
        /// The number of digits to the right of the decimal point.
        scale: u8,
    },
    /// An `XML` column, optionally associated with a schema collection.
    Xml {
        /// The schema associated with this column, if any.
        schema: Option<Arc<XmlSchema>>,
        /// The size, in bytes.
        size: usize,
    },
    /// A `json` column (SQL Server 2025), sent as `json` only when
    /// [`Config::json_support`](crate::Config::json_support) was negotiated.
    /// Values are UTF-8 text in PLP chunks.
    Json,
    /// A `vector(n)` column (SQL Server 2025), sent as `vector` only when
    /// [`Config::vector_support`](crate::Config::vector_support) was
    /// negotiated.
    Vector {
        /// The number of elements, `n`.
        dimensions: u16,
        /// The element type.
        element_type: VectorElementType,
    },
}

/// The TYPE_INFO byte of `json` (MS-TDS JSONTYPE). Kept out of
/// [`VarLenType`] since it has no length or collation.
pub(crate) const JSON_TYPE: u8 = 0xF4;
/// The TYPE_INFO byte of `vector` (MS-TDS VECTORTYPE): then a `u16` value
/// size and the element type.
pub(crate) const VECTOR_TYPE: u8 = 0xF5;

impl TypeInfo {
    /// How a column of this type is described when the client sends rows:
    /// in bulk-load COLMETADATA and in table-valued parameters. A `json`
    /// column is described as `nvarchar(max)` (UTF-16), and the server
    /// converts it: SQL Server 2025 rejects the `json` type there ("Invalid
    /// column type from bcp client").
    pub(crate) fn for_sending(self) -> Self {
        match self {
            TypeInfo::Json => Self::nvarchar_max(),
            other => other,
        }
    }

    pub(crate) fn nvarchar_max() -> Self {
        TypeInfo::VarLenSized(VarLenContext::new(
            VarLenType::NVarchar,
            MAX_LENGTH_DECLARED,
            Some(Collation::new(0, 0)),
        ))
    }

    pub(crate) fn varbinary_max() -> Self {
        TypeInfo::VarLenSized(VarLenContext::new(
            VarLenType::BigVarBin,
            MAX_LENGTH_DECLARED,
            None,
        ))
    }

    /// The TYPE_INFO of a `vector` with `dimensions` elements.
    pub(crate) fn vector_size(
        dimensions: u16,
        element_type: VectorElementType,
    ) -> crate::Result<u16> {
        usize::from(dimensions)
            .checked_mul(element_type.size())
            .and_then(|n| n.checked_add(crate::vector::HEADER_SIZE))
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n != u16::MAX)
            .ok_or_else(crate::num::overflow_for("vector_size"))
    }
}

#[derive(Clone, Debug, Copy, PartialEq, Eq)]
pub struct VarLenContext {
    r#type: VarLenType,
    len: usize,
    collation: Option<Collation>,
}

impl VarLenContext {
    pub fn new(r#type: VarLenType, len: usize, collation: Option<Collation>) -> Self {
        Self {
            r#type,
            len,
            collation,
        }
    }

    /// Get the var len context's r#type.
    pub fn r#type(&self) -> VarLenType {
        self.r#type
    }

    /// Get the var len context's len.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Both the wire marker and the driver's in-memory MAX declaration.
    pub(crate) fn is_max_length(&self) -> bool {
        self.len == usize::from(MAX_LENGTH_MARKER) || self.len == MAX_LENGTH_DECLARED
    }

    /// Get the var len context's collation.
    pub fn collation(&self) -> Option<Collation> {
        self.collation
    }
}

impl Encode<BytesMut> for VarLenContext {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        dst.put_u8(u8::from(self.r#type()));

        // length
        match self.r#type {
            // DATE's TYPE_INFO carries no length/scale byte at all - its
            // wire value is always a fixed 3 bytes (see the decode side
            // below, which reads no such byte either). Writing one here
            // (as this used to, grouped with the genuinely variable-scale
            // types below) shifted every subsequent column's TYPE_INFO in
            // the same COLMETADATA token by one byte, corrupting bulk
            // insert whenever a DATE column wasn't last (#373, #410).
            #[cfg(feature = "tds73")]
            VarLenType::Daten => (),
            #[cfg(feature = "tds73")]
            VarLenType::Timen | VarLenType::DatetimeOffsetn | VarLenType::Datetime2 => {
                dst.put_u8(convert(self.len(), "type_length")?);
            }
            VarLenType::Bitn
            | VarLenType::Intn
            | VarLenType::Floatn
            | VarLenType::Decimaln
            | VarLenType::Numericn
            | VarLenType::Guid
            | VarLenType::Money
            | VarLenType::Datetimen => {
                dst.put_u8(convert(self.len(), "type_length")?);
            }
            VarLenType::NChar
            | VarLenType::BigChar
            | VarLenType::NVarchar
            | VarLenType::BigVarChar
            | VarLenType::BigBinary
            | VarLenType::BigVarBin => {
                // A 2-byte length field holds at most 0xFFFE bytes, and
                // 0xFFFF declares the `(max)` form of the type (MS-TDS
                // 2.2.5.5.1). Only the declared `(max)` length (the driver
                // passes `u32::MAX` for `VARCHAR(MAX)`) selects that form; any
                // other length that does not fit the field is rejected, not
                // replaced by `(max)` (RCA-IN-2).
                let field = if self.is_max_length() {
                    MAX_LENGTH_MARKER
                } else {
                    convert(self.len(), "type_length")?
                };
                dst.put_u16_le(field);
            }
            VarLenType::Image | VarLenType::Text | VarLenType::NText => {
                dst.put_u32_le(convert(self.len(), "type_length")?);
            }
            // sql_variant's TYPE_INFO is a u32 max length (bulk insert
            // COLMETADATA for a sql_variant column).
            VarLenType::SSVariant => {
                dst.put_u32_le(convert(self.len(), "type_length")?);
            }
            VarLenType::Xml => (),
            // Encode-side counterpart of the decode-side fix for SSVariant
            // and Udt (TypeInfo::decode, above): those are the only two
            // VarLenType values not covered by an arm here either. Unlike
            // the decode side, this isn't server-controlled — the caller
            // (e.g. bulk_insert with a hand-built VarLenContext) supplies
            // the type — so it's not the same DoS class, but a `todo!()`
            // is still a client-triggerable panic where an `Err` reads no
            // worse. Present upstream too.
            typ => {
                return Err(Error::Protocol(
                    format!("encoding {:?} is not supported yet", typ).into(),
                ))
            }
        }

        if let Some(collation) = self.collation() {
            dst.put_u32_le(collation.info());
            dst.put_u8(collation.sort_id());
        }

        Ok(())
    }
}

uint_enum! {
    #[repr(u8)]
    pub enum FixedLenType {
        Null = 0x1F,
        Int1 = 0x30,
        Bit = 0x32,
        Int2 = 0x34,
        Int4 = 0x38,
        Datetime4 = 0x3A,
        Float4 = 0x3B,
        Money = 0x3C,
        Datetime = 0x3D,
        Float8 = 0x3E,
        Money4 = 0x7A,
        Int8 = 0x7F,
    }
}

#[cfg(not(feature = "tds73"))]
uint_enum! {
    /// 2.2.5.4.2
    #[repr(u8)]
    pub enum VarLenType {
        Guid = 0x24,
        Intn = 0x26,
        Bitn = 0x68,
        Decimaln = 0x6A,
        Numericn = 0x6C,
        Floatn = 0x6D,
        Money = 0x6E,
        Datetimen = 0x6F,
        BigVarBin = 0xA5,
        BigVarChar = 0xA7,
        BigBinary = 0xAD,
        BigChar = 0xAF,
        NVarchar = 0xE7,
        NChar = 0xEF,
        Xml = 0xF1,
        // not supported yet
        Udt = 0xF0,
        Text = 0x23,
        Image = 0x22,
        NText = 0x63,
        // not supported yet
        SSVariant = 0x62, // legacy types (not supported since post-7.2):
                          // Char = 0x2F,
                          // Binary = 0x2D,
                          // VarBinary = 0x25,
                          // VarChar = 0x27,
                          // Numeric = 0x3F,
                          // Decimal = 0x37
    }
}

#[cfg(feature = "tds73")]
uint_enum! {
    /// 2.2.5.4.2
    #[repr(u8)]
    pub enum VarLenType {
        Guid = 0x24,
        Intn = 0x26,
        Bitn = 0x68,
        Decimaln = 0x6A,
        Numericn = 0x6C,
        Floatn = 0x6D,
        Money = 0x6E,
        Datetimen = 0x6F,
        Daten = 0x28,
        Timen = 0x29,
        Datetime2 = 0x2A,
        DatetimeOffsetn = 0x2B,
        BigVarBin = 0xA5,
        BigVarChar = 0xA7,
        BigBinary = 0xAD,
        BigChar = 0xAF,
        NVarchar = 0xE7,
        NChar = 0xEF,
        Xml = 0xF1,
        // not supported yet
        Udt = 0xF0,
        Text = 0x23,
        Image = 0x22,
        NText = 0x63,
        // not supported yet
        SSVariant = 0x62, // legacy types (not supported since post-7.2):
                          // Char = 0x2F,
                          // Binary = 0x2D,
                          // VarBinary = 0x25,
                          // VarChar = 0x27,
                          // Numeric = 0x3F,
                          // Decimal = 0x37
    }
}

enum_into_int!(VarLenType => u8);
enum_into_int!(FixedLenType => u8);

impl Encode<BytesMut> for TypeInfo {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        match self {
            TypeInfo::FixedLen(ty) => {
                dst.put_u8(u8::from(ty));
            }
            TypeInfo::VarLenSized(ctx) => ctx.encode(dst)?,
            TypeInfo::VarLenSizedPrecision {
                ty,
                size,
                precision,
                scale,
            } => {
                dst.put_u8(u8::from(ty));
                dst.put_u8(convert(size, "type_size")?);
                dst.put_u8(precision);
                dst.put_u8(scale);
            }
            TypeInfo::Xml { schema, .. } => {
                dst.put_u8(u8::from(VarLenType::Xml));

                if let Some(xs) = schema {
                    dst.put_u8(1);

                    let db_name_encoded: Vec<u16> = xs.db_name().encode_utf16().collect();
                    dst.put_u8(convert(db_name_encoded.len(), "xml_schema_db_name_length")?);
                    for chr in db_name_encoded {
                        dst.put_u16_le(chr);
                    }

                    let owner_encoded: Vec<u16> = xs.owner().encode_utf16().collect();
                    dst.put_u8(convert(owner_encoded.len(), "xml_schema_owner_length")?);
                    for chr in owner_encoded {
                        dst.put_u16_le(chr);
                    }

                    let collection_encoded: Vec<u16> = xs.collection().encode_utf16().collect();
                    dst.put_u16_le(convert(
                        collection_encoded.len(),
                        "xml_schema_collection_length",
                    )?);
                    for chr in collection_encoded {
                        dst.put_u16_le(chr);
                    }
                } else {
                    dst.put_u8(0);
                }
            }
            TypeInfo::Json => dst.put_u8(JSON_TYPE),
            TypeInfo::Vector {
                dimensions,
                element_type,
            } => {
                dst.put_u8(VECTOR_TYPE);
                dst.put_u16_le(TypeInfo::vector_size(dimensions, element_type)?);
                dst.put_u8(element_type.to_u8());
            }
        }

        Ok(())
    }
}

impl TypeInfo {
    #[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
    pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let ty = src.read_u8().await?;

        if let Ok(ty) = FixedLenType::try_from(ty) {
            return Ok(TypeInfo::FixedLen(ty));
        }

        if ty == JSON_TYPE {
            return Ok(TypeInfo::Json);
        }

        if ty == VECTOR_TYPE {
            // The value size, then the element type. The size must be the
            // header plus a whole number (at least one) of elements, so a
            // value can be checked against it.
            let size = src.read_u16_le().await?;
            let element_type = VectorElementType::from_u8(src.read_u8().await?)?;
            let elements = usize::from(size)
                .checked_sub(crate::vector::HEADER_SIZE)
                .filter(|n| *n > 0 && n % element_type.size() == 0);
            let Some(dimensions) =
                elements.and_then(|n| u16::try_from(n / element_type.size()).ok())
            else {
                return Err(Error::Protocol(
                    format!("invalid vector column size {size}").into(),
                ));
            };
            return Ok(TypeInfo::Vector {
                dimensions,
                element_type,
            });
        }

        match VarLenType::try_from(ty) {
            Err(()) => Err(Error::Protocol(
                format!("invalid or unsupported column type: {:?}", ty).into(),
            )),
            Ok(VarLenType::Xml) => {
                let has_schema = src.read_u8().await?;

                let schema = if has_schema == 1 {
                    let db_name = src.read_b_varchar().await?;
                    let owner = src.read_b_varchar().await?;
                    let collection = src.read_us_varchar().await?;

                    Some(Arc::new(XmlSchema::new(db_name, owner, collection)))
                } else {
                    None
                };

                Ok(TypeInfo::Xml {
                    schema,
                    size: 0xfffffffffffffffe_usize,
                })
            }
            Ok(ty) => {
                let len = match ty {
                    #[cfg(feature = "tds73")]
                    VarLenType::Timen | VarLenType::DatetimeOffsetn | VarLenType::Datetime2 => {
                        let scale = src.read_u8().await?;
                        if scale > 7 {
                            return Err(Error::Protocol(
                                format!("{ty:?}: invalid scale {scale}").into(),
                            ));
                        }
                        usize::from(scale)
                    }
                    #[cfg(feature = "tds73")]
                    VarLenType::Daten => 3,
                    VarLenType::Bitn
                    | VarLenType::Intn
                    | VarLenType::Floatn
                    | VarLenType::Decimaln
                    | VarLenType::Numericn
                    | VarLenType::Guid
                    | VarLenType::Money
                    | VarLenType::Datetimen => usize::from(src.read_u8().await?),
                    VarLenType::NChar
                    | VarLenType::BigChar
                    | VarLenType::NVarchar
                    | VarLenType::BigVarChar
                    | VarLenType::BigBinary
                    | VarLenType::BigVarBin => usize::from(src.read_u16_le().await?),
                    VarLenType::Image | VarLenType::Text | VarLenType::NText => {
                        convert_wire(src.read_u32_le().await?, "type_length")?
                    }
                    // sql_variant's TYPE_INFO is a u32 max length (8016).
                    // Decoded in column_data/sql_variant.rs.
                    VarLenType::SSVariant => convert_wire(src.read_u32_le().await?, "type_length")?,
                    // CLR UDT (geography, geometry, hierarchyid, ...): UDT_INFO,
                    // MS-TDS 2.2.5.5.4. A u16 max size, then the database,
                    // schema and type names (B_VARCHAR) and the assembly-
                    // qualified name (US_VARCHAR). The names are read to keep
                    // the stream aligned and then dropped, so `TypeInfo` gains
                    // no new public variant. Values are raw bytes (Binary).
                    // Upstream Tiberius 7c1075c keeps them in a
                    // `TypeInfo::Udt(UdtInfo)`, which would be breaking here.
                    VarLenType::Udt => {
                        let max_byte_size = usize::from(src.read_u16_le().await?);
                        let _db_name = src.read_b_varchar().await?;
                        let _schema_name = src.read_b_varchar().await?;
                        let _type_name = src.read_b_varchar().await?;
                        let _assembly_qualified_name = src.read_us_varchar().await?;
                        max_byte_size
                    }
                    // SSVariant (sql_variant) and Udt (CLR user-defined type)
                    // are real, on-the-wire column types a conforming server
                    // can send in COLMETADATA — VarLenType::try_from above
                    // accepts their byte values, so falling through here on
                    // an unimplemented type must return an error rather than
                    // panic; see Error::Protocol below and the same pattern
                    // just above for an unrecognized type byte entirely.
                    _ => {
                        return Err(Error::Protocol(
                            format!("unsupported column type: {:?}", ty).into(),
                        ))
                    }
                };

                let collation = match ty {
                    VarLenType::NText
                    | VarLenType::Text
                    | VarLenType::BigChar
                    | VarLenType::NChar
                    | VarLenType::NVarchar
                    | VarLenType::BigVarChar => {
                        let info = src.read_u32_le().await?;
                        let sort_id = src.read_u8().await?;

                        Some(Collation::new(info, sort_id))
                    }
                    _ => None,
                };

                let vty = match ty {
                    // Check the declared width even when every row is NULL.
                    VarLenType::Intn if !matches!(len, 1 | 2 | 4 | 8) => {
                        return Err(Error::Protocol(format!("intn: invalid width {len}").into()));
                    }
                    VarLenType::Floatn | VarLenType::Datetimen if !matches!(len, 4 | 8) => {
                        return Err(Error::Protocol(
                            format!("{ty:?}: invalid width {len}").into(),
                        ));
                    }
                    VarLenType::Guid if len != 16 => {
                        return Err(Error::Protocol(format!("guid: invalid width {len}").into()));
                    }
                    VarLenType::Bitn if len != 1 => {
                        return Err(Error::Protocol(format!("bitn: invalid width {len}").into()));
                    }
                    VarLenType::Money if !matches!(len, 4 | 8) => {
                        return Err(Error::Protocol(
                            "money_column_length: expected 4 or 8 bytes".into(),
                        ));
                    }
                    VarLenType::Decimaln | VarLenType::Numericn => {
                        crate::tds::Numeric::magnitude_len(len)?;
                        let precision = src.read_u8().await?;
                        let scale = src.read_u8().await?;

                        // MS-TDS 2.2.5.5.1.1: precision is 1..=38 and scale is
                        // 0..=precision. Reject out-of-range server values here
                        // so they never reach `Numeric::new_with_scale`'s
                        // assert (a remote panic). Ported from upstream
                        // Tiberius 3e6afc3/b0cf775.
                        if !(1..=38).contains(&precision) || scale > precision {
                            return Err(Error::Protocol(
                                format!(
                                    "decimal/numeric: invalid precision {precision} / scale {scale}"
                                )
                                .into(),
                            ));
                        }

                        if len < usize::from(crate::tds::Numeric::storage_len(precision)) {
                            return Err(Error::Protocol(
                                format!("decimal/numeric: column size {len} cannot hold precision {precision}").into(),
                            ));
                        }
                        TypeInfo::VarLenSizedPrecision {
                            size: len,
                            ty,
                            precision,
                            scale,
                        }
                    }
                    _ => {
                        let cx = VarLenContext::new(ty, len, collation);
                        TypeInfo::VarLenSized(cx)
                    }
                };

                Ok(vty)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;

    #[test]
    fn xml_context_has_no_length_field() {
        let mut buf = BytesMut::new();
        VarLenContext::new(VarLenType::Xml, 0, None)
            .encode(&mut buf)
            .unwrap();
        assert_eq!(&buf[..], &[u8::from(VarLenType::Xml)]);
    }

    #[test]
    fn encode_rejects_a_length_that_does_not_fit_a_one_byte_field() {
        let err = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 256, None))
            .encode(&mut BytesMut::new())
            .unwrap_err();
        assert_eq!(
            err,
            Error::Conversion("type_length: value does not fit the target type".into())
        );

        // The widest length the field holds still encodes.
        let mut buf = BytesMut::new();
        TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 255, None))
            .encode(&mut buf)
            .unwrap();
        assert_eq!(&buf[..], &[u8::from(VarLenType::Intn), 255]);
    }

    #[test]
    fn two_byte_length_past_its_field_is_rejected_unless_declared_max() {
        // 0xFFFF is the decoded `(max)` marker itself; one past it and above
        // are errors, and nothing is written (RCA-TEST-8).
        for len in [65_536_usize, 0xffff_fffe] {
            let mut buf = BytesMut::new();
            let err = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NVarchar, len, None))
                .encode(&mut buf)
                .unwrap_err();
            assert_eq!(
                err,
                Error::Conversion("type_length: value does not fit the target type".into()),
                "{len}"
            );
            assert_eq!(&buf[..], &[u8::from(VarLenType::NVarchar)], "{len}");
        }
        // The declared `(max)` length and the decoded marker select the marker.
        for len in [0xffff_usize, 0xffff_ffff] {
            let mut buf = BytesMut::new();
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NVarchar, len, None))
                .encode(&mut buf)
                .unwrap();
            assert_eq!(&buf[..], &[u8::from(VarLenType::NVarchar), 0xff, 0xff]);
        }
        let mut buf = BytesMut::new();
        TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NVarchar, 65_534, None))
            .encode(&mut buf)
            .unwrap();
        assert_eq!(&buf[..], &[u8::from(VarLenType::NVarchar), 0xfe, 0xff]);
    }

    #[test]
    fn encode_rejects_an_oversized_precision_size_and_xml_schema_names() {
        let err = TypeInfo::VarLenSizedPrecision {
            ty: VarLenType::Numericn,
            size: 256,
            precision: 38,
            scale: 0,
        }
        .encode(&mut BytesMut::new())
        .unwrap_err();
        assert_eq!(
            err,
            Error::Conversion("type_size: value does not fit the target type".into())
        );

        let err = TypeInfo::Xml {
            schema: Some(XmlSchema::new("d".repeat(256), "o", "c").into()),
            size: 0xfffffffffffffffe_usize,
        }
        .encode(&mut BytesMut::new())
        .unwrap_err();
        assert_eq!(
            err,
            Error::Conversion(
                "xml_schema_db_name_length: value does not fit the target type".into()
            )
        );
    }

    #[test]
    fn enum_discriminants_convert_to_their_wire_bytes() {
        assert_eq!(u8::from(VarLenType::Intn), 0x26);
        assert_eq!(u8::from(VarLenType::NVarchar), 0xE7);
        assert_eq!(u8::from(FixedLenType::Null), 0x1F);
    }

    #[tokio::test]
    async fn round_trip() {
        let types = vec![
            TypeInfo::Xml {
                schema: Some(
                    XmlSchema::new("fake-db-name", "fake-owner", "fake-collection").into(),
                ),
                size: 0xfffffffffffffffe_usize,
            },
            TypeInfo::Xml {
                schema: None,
                size: 0xfffffffffffffffe_usize,
            },
            TypeInfo::FixedLen(FixedLenType::Int4),
            TypeInfo::VarLenSized(VarLenContext::new(
                VarLenType::NChar,
                40,
                Some(Collation::new(13632521, 52)),
            )),
        ];

        for ti in types {
            let mut buf = BytesMut::new();

            ti.clone()
                .encode(&mut buf)
                .expect("encode should be successful");

            let nti = TypeInfo::decode(&mut buf.into_sql_read_bytes())
                .await
                .expect("decode must succeed");

            assert_eq!(nti, ti)
        }
    }

    #[tokio::test]
    async fn json_and_vector_type_info_round_trip() {
        let vector = TypeInfo::Vector {
            dimensions: 3,
            element_type: VectorElementType::Float32,
        };
        for (ti, wire) in [
            (TypeInfo::Json, vec![JSON_TYPE]),
            (vector, vec![VECTOR_TYPE, 8 + 3 * 4, 0, 0x00]),
        ] {
            let mut buf = BytesMut::new();
            ti.clone().encode(&mut buf).unwrap();
            assert_eq!(&buf[..], &wire[..]);
            let decoded = TypeInfo::decode(&mut buf.into_sql_read_bytes())
                .await
                .unwrap();
            assert_eq!(decoded, ti);
        }
    }

    #[tokio::test]
    async fn decode_rejects_a_vector_size_or_element_type_it_cannot_read() {
        // A size that is no whole number of elements, only a header, or the
        // NULL marker; then float16 (0x01), which VECTORSUPPORT 1 excludes.
        for (size, element) in [
            (8 + 3 * 4 + 1, 0x00),
            (8, 0x00),
            (0xffff, 0x00),
            (3, 0x00),
            (14, 0x01),
        ] {
            let mut buf = BytesMut::new();
            buf.put_u8(VECTOR_TYPE);
            buf.put_u16_le(size);
            buf.put_u8(element);
            let err = TypeInfo::decode(&mut buf.into_sql_read_bytes())
                .await
                .unwrap_err();
            assert!(
                matches!(err, Error::Protocol(_)),
                "{size} {element}: {err:?}"
            );
        }
    }

    #[test]
    fn vector_size_is_checked() {
        let f32 = VectorElementType::Float32;
        assert_eq!(TypeInfo::vector_size(1998, f32).unwrap(), 8 + 1998 * 4);
        let max = u16::try_from(crate::vector::MAX_DIMENSIONS).unwrap();
        assert!(TypeInfo::vector_size(max, f32).unwrap() < u16::MAX);
        assert!(TypeInfo::vector_size(max + 1, f32).is_err());
        assert!(TypeInfo::vector_size(u16::MAX, f32).is_err());
    }

    // sql_variant (0x62): TYPE_INFO is the type byte plus a u32 max length.
    #[tokio::test]
    async fn decode_reads_ssvariant_type_info() {
        let mut buf = BytesMut::new();
        buf.put_u8(VarLenType::SSVariant as u8);
        buf.put_u32_le(8016);

        let ti = TypeInfo::decode(&mut buf.into_sql_read_bytes())
            .await
            .unwrap();
        assert_eq!(
            ti,
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::SSVariant, 8016, None))
        );
    }

    #[tokio::test]
    async fn decode_reads_and_skips_udt_info() {
        fn b_varchar(buf: &mut BytesMut, s: &str) {
            buf.put_u8(s.encode_utf16().count() as u8);
            s.encode_utf16().for_each(|u| buf.put_u16_le(u));
        }

        let mut buf = BytesMut::new();
        buf.put_u8(VarLenType::Udt as u8);
        buf.put_u16_le(0xffff);
        b_varchar(&mut buf, "master");
        b_varchar(&mut buf, "sys");
        b_varchar(&mut buf, "geography");
        let aqn = "Microsoft.SqlServer.Types.SqlGeography, Microsoft.SqlServer.Types";
        buf.put_u16_le(aqn.encode_utf16().count() as u16);
        aqn.encode_utf16().for_each(|u| buf.put_u16_le(u));
        buf.put_u8(0x42); // the next field must still be in place

        let mut src = buf.into_sql_read_bytes();
        let ti = TypeInfo::decode(&mut src).await.unwrap();
        assert_eq!(
            ti,
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Udt, 0xffff, None))
        );
        assert_eq!(src.read_u8().await.unwrap(), 0x42);
    }

    // Encode-side counterpart: not server-controlled (the caller supplies
    // the type, e.g. via bulk_insert), so not the same DoS class as the two
    // above, but still a client-triggerable `todo!()` worth not panicking
    // on either. An observation from review, not a reported finding.
    #[tokio::test]
    async fn ssvariant_type_info_round_trips() {
        let ti = TypeInfo::VarLenSized(VarLenContext::new(VarLenType::SSVariant, 8016, None));
        let mut buf = BytesMut::new();
        ti.clone().encode(&mut buf).unwrap();
        assert_eq!(
            TypeInfo::decode(&mut buf.into_sql_read_bytes())
                .await
                .unwrap(),
            ti
        );
    }

    #[tokio::test]
    async fn encode_rejects_udt_instead_of_panicking() {
        let cx = VarLenContext::new(VarLenType::Udt, 0, None);
        let mut buf = BytesMut::new();

        let result = TypeInfo::VarLenSized(cx).encode(&mut buf);
        assert!(matches!(result, Err(Error::Protocol(_))));
    }

    // Numericn TYPE_INFO bytes: type, length, precision, scale.
    fn numericn_bytes(precision: u8, scale: u8) -> BytesMut {
        let mut buf = BytesMut::new();
        buf.put_u8(VarLenType::Numericn as u8);
        buf.put_u8(17);
        buf.put_u8(precision);
        buf.put_u8(scale);
        buf
    }

    #[tokio::test]
    async fn decode_rejects_out_of_range_precision_or_scale() {
        for (precision, scale) in [(0u8, 0u8), (39, 0), (200, 2), (38, 39), (10, 11), (38, 255)] {
            let err = TypeInfo::decode(&mut numericn_bytes(precision, scale).into_sql_read_bytes())
                .await
                .expect_err("out-of-range precision/scale must error, not panic");
            assert!(
                matches!(err, Error::Protocol(_)),
                "{precision}/{scale}: {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn numeric_width_must_support_the_declared_precision() {
        for ty in [VarLenType::Decimaln, VarLenType::Numericn] {
            for (precision, minimum) in [
                (1, 5),
                (9, 5),
                (10, 9),
                (19, 9),
                (20, 13),
                (28, 13),
                (29, 17),
                (38, 17),
            ] {
                for size in 0..=u8::MAX {
                    let header = [u8::from(ty), size, precision, precision];
                    let mut reader = BytesMut::from(header.as_slice()).into_sql_read_bytes();
                    let result = TypeInfo::decode(&mut reader).await;
                    if matches!(size, 5 | 9 | 13 | 17) && size >= minimum {
                        assert_eq!(
                            result.unwrap(),
                            TypeInfo::VarLenSizedPrecision {
                                ty,
                                size: size.into(),
                                precision,
                                scale: precision,
                            }
                        );
                    } else {
                        assert!(
                            matches!(result, Err(Error::Protocol(_))),
                            "{ty:?} {precision}/{size}: {result:?}"
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn nullable_scalar_metadata_rejects_invalid_widths_and_scales() {
        use VarLenType::*;

        for (ty, valid) in [
            (Intn, &[1, 2, 4, 8][..]),
            (Floatn, &[4, 8]),
            (Datetimen, &[4, 8]),
            (Bitn, &[1]),
            (Guid, &[16]),
            #[cfg(feature = "tds73")]
            (Timen, &[0, 1, 2, 3, 4, 5, 6, 7]),
            #[cfg(feature = "tds73")]
            (Datetime2, &[0, 1, 2, 3, 4, 5, 6, 7]),
            #[cfg(feature = "tds73")]
            (DatetimeOffsetn, &[0, 1, 2, 3, 4, 5, 6, 7]),
        ] {
            for len in u8::MIN..=u8::MAX {
                let wire = [u8::from(ty), len];
                let mut bytes = BytesMut::from(wire.as_slice()).into_sql_read_bytes();
                let result = TypeInfo::decode(&mut bytes).await;
                if valid.contains(&len) {
                    assert_eq!(
                        result.unwrap(),
                        TypeInfo::VarLenSized(VarLenContext::new(ty, len.into(), None))
                    );
                } else {
                    assert!(
                        matches!(result, Err(Error::Protocol(_))),
                        "{ty:?} {len}: {result:?}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn money_column_length_must_identify_a_money_type() {
        for len in u8::MIN..=u8::MAX {
            let wire = [u8::from(VarLenType::Money), len];
            let mut bytes = BytesMut::from(wire.as_slice()).into_sql_read_bytes();
            let result = TypeInfo::decode(&mut bytes).await;
            if matches!(len, 4 | 8) {
                assert_eq!(
                    result.unwrap(),
                    TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Money, len.into(), None))
                );
            } else {
                assert_eq!(
                    result.unwrap_err(),
                    Error::Protocol("money_column_length: expected 4 or 8 bytes".into())
                );
            }
        }
    }

    #[tokio::test]
    async fn decode_rejects_unknown_type_discriminants() {
        let mut bytes = BytesMut::from(&[0x01][..]).into_sql_read_bytes();
        let error = TypeInfo::decode(&mut bytes).await.unwrap_err();
        assert!(matches!(error, Error::Protocol(_)));
    }

    #[tokio::test]
    async fn decode_accepts_precision_38_scale_38() {
        let ti = TypeInfo::decode(&mut numericn_bytes(38, 38).into_sql_read_bytes())
            .await
            .expect("DECIMAL(38,38) is valid");
        assert!(matches!(
            ti,
            TypeInfo::VarLenSizedPrecision {
                precision: 38,
                scale: 38,
                ..
            }
        ));
    }

    async fn round_trip_of(ty: TypeInfo) -> TypeInfo {
        let mut buf = BytesMut::new();
        ty.clone().encode(&mut buf).unwrap();
        let decoded = TypeInfo::decode(&mut buf.into_sql_read_bytes())
            .await
            .unwrap();
        assert_eq!(decoded, ty);
        decoded
    }

    #[tokio::test]
    async fn every_wire_shape_round_trips() {
        let collation = Some(Collation::new(0x0904_00d0, 52));
        // `mut` is needed only when a feature below pushes more shapes.
        #[allow(unused_mut)]
        let mut types = vec![
            TypeInfo::FixedLen(FixedLenType::Int4),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Intn, 4, None)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Guid, 16, None)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NVarchar, 40, collation)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::BigVarBin, 8000, None)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Text, 1 << 20, collation)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::NText, 1 << 20, collation)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Image, 1 << 20, None)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::SSVariant, 8016, None)),
            TypeInfo::VarLenSizedPrecision {
                ty: VarLenType::Numericn,
                size: 17,
                precision: 38,
                scale: 10,
            },
            TypeInfo::Xml {
                schema: None,
                size: 0xffff_ffff_ffff_fffe,
            },
            TypeInfo::Xml {
                schema: Some(Arc::new(XmlSchema::new("db", "dbo", "collection"))),
                size: 0xffff_ffff_ffff_fffe,
            },
        ];
        #[cfg(feature = "tds73")]
        types.extend([
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Daten, 3, None)),
            // These TYPE_INFO bytes are scales, not payload lengths.
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Timen, 5, None)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Datetime2, 7, None)),
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::DatetimeOffsetn, 7, None)),
        ]);
        for ty in types {
            round_trip_of(ty).await;
        }
    }

    #[tokio::test]
    async fn udt_type_info_is_read_as_raw_bytes_and_names_are_dropped() {
        let mut wire = vec![u8::from(VarLenType::Udt), 0x10, 0x00];
        for name in ["db", "sys", "geography"] {
            wire.push(u8::try_from(name.len()).unwrap());
            for unit in name.encode_utf16() {
                wire.extend_from_slice(&unit.to_le_bytes());
            }
        }
        let assembly = "Microsoft.SqlServer.Types";
        wire.extend_from_slice(&u16::try_from(assembly.len()).unwrap().to_le_bytes());
        for unit in assembly.encode_utf16() {
            wire.extend_from_slice(&unit.to_le_bytes());
        }
        let mut reader = BytesMut::from(&wire[..]).into_sql_read_bytes();
        let ti = TypeInfo::decode(&mut reader).await.unwrap();
        assert_eq!(
            ti,
            TypeInfo::VarLenSized(VarLenContext::new(VarLenType::Udt, 16, None))
        );
    }
}
