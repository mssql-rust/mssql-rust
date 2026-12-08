//! The SQL Server 2025 `vector` type.
//!
//! A `vector(n)` column holds `n` floating-point elements. By default the
//! server sends one as `varchar(max)` JSON-array text; with
//! [`Config::vector_support`] it sends `float32` vectors in binary. Either
//! way `row.get::<Vector, _>()` reads it, and a [`Vector`] parameter is
//! sent in whichever form the connection negotiated.
//!
//! [`Config::vector_support`]: crate::Config::vector_support

use std::{fmt, str::FromStr};

/// Bytes before the elements in the binary form.
pub(crate) const HEADER_SIZE: usize = 8;
/// First header byte: the layout format.
const LAYOUT_FORMAT: u8 = 0xA9;
/// Second header byte: the layout version.
const LAYOUT_VERSION: u8 = 0x01;
/// Bytes per `float32` element.
const FLOAT32_SIZE: usize = 4;
/// The most `float32` elements whose binary form fits the `u16` length
/// that frames a value on the wire. SQL Server's own limit is lower (1998);
/// the server enforces that one.
/// (`0xFFFF` itself marks a NULL.)
pub const MAX_DIMENSIONS: usize = (0xFFFF - 1 - HEADER_SIZE) / FLOAT32_SIZE;

/// The element type of a `vector` column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VectorElementType {
    /// Single-precision (4-byte) floating point, SQL Server's default.
    Float32,
}

impl VectorElementType {
    /// The element type's wire value.
    pub(crate) fn to_u8(self) -> u8 {
        match self {
            VectorElementType::Float32 => 0x00,
        }
    }

    /// Reads an element type's wire value. Only `float32` is negotiated
    /// (VECTORSUPPORT version 1), so any other is a protocol error.
    pub(crate) fn from_u8(value: u8) -> crate::Result<Self> {
        match value {
            0x00 => Ok(VectorElementType::Float32),
            other => Err(crate::Error::Protocol(
                format!("unsupported vector element type {other:#04x}").into(),
            )),
        }
    }

    /// Bytes per element.
    pub(crate) fn size(self) -> usize {
        match self {
            VectorElementType::Float32 => FLOAT32_SIZE,
        }
    }
}

/// A `vector` value: one or more finite `float32` elements.
///
/// ```
/// use mssql::vector::Vector;
///
/// let v = Vector::new(vec![0.1, 0.2, 0.3])?;
/// assert_eq!(v.dimensions(), 3);
/// assert_eq!(v.to_string(), "[0.1,0.2,0.3]");
/// assert!(Vector::new(vec![f32::NAN]).is_err());
/// # Ok::<(), mssql::error::Error>(())
/// ```
/// With the `serde` feature it serializes as its elements, and
/// deserializing checks them as [`Vector::new`] does.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "Vec<f32>", into = "Vec<f32>")
)]
pub struct Vector {
    values: Vec<f32>,
}

impl Vector {
    /// A `float32` vector. Fails if `values` is empty, has more than
    /// [`MAX_DIMENSIONS`] elements, or holds a NaN or infinity, none of which
    /// SQL Server can store.
    pub fn new(values: Vec<f32>) -> crate::Result<Self> {
        if values.is_empty() || values.len() > MAX_DIMENSIONS {
            return Err(crate::Error::Conversion(
                format!(
                    "a vector has 1 to {MAX_DIMENSIONS} elements, not {}",
                    values.len()
                )
                .into(),
            ));
        }
        if let Some(bad) = values.iter().find(|v| !v.is_finite()) {
            return Err(crate::Error::Conversion(
                format!("a vector element must be finite, not {bad}").into(),
            ));
        }
        Ok(Self { values })
    }

    /// The element type.
    pub fn element_type(&self) -> VectorElementType {
        VectorElementType::Float32
    }

    /// The number of elements.
    pub fn dimensions(&self) -> usize {
        self.values.len()
    }

    /// The elements.
    pub fn as_slice(&self) -> &[f32] {
        &self.values
    }

    /// Takes the elements out.
    pub fn into_vec(self) -> Vec<f32> {
        self.values
    }

    /// The length of the binary form, as framed on the wire. `new` bounds
    /// the element count, so this fits.
    pub(crate) fn encoded_len(&self) -> crate::Result<u16> {
        self.values
            .len()
            .checked_mul(FLOAT32_SIZE)
            .and_then(|n| n.checked_add(HEADER_SIZE))
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n != u16::MAX)
            .ok_or_else(|| crate::num::overflow("vector_length"))
    }

    /// Writes the binary form:
    ///
    /// | bytes | field                          |
    /// |-------|--------------------------------|
    /// | 1     | layout format, `0xA9`          |
    /// | 1     | layout version, `0x01`         |
    /// | 2     | element count, little-endian   |
    /// | 1     | element type, `0x00` = float32 |
    /// | 3     | reserved, zero                 |
    /// | 4n    | elements, little-endian        |
    pub(crate) fn encode_payload(&self, dst: &mut impl bytes::BufMut) -> crate::Result<()> {
        let count = u16::try_from(self.values.len())
            .map_err(|_| crate::num::overflow("vector_dimensions"))?;
        dst.put_u8(LAYOUT_FORMAT);
        dst.put_u8(LAYOUT_VERSION);
        dst.put_u16_le(count);
        dst.put_u8(self.element_type().to_u8());
        dst.put_slice(&[0; 3]);
        for value in &self.values {
            dst.put_f32_le(*value);
        }
        Ok(())
    }

    /// Reads the binary form, checking the header against the length.
    pub(crate) fn decode_payload(bytes: &[u8]) -> crate::Result<Self> {
        let invalid =
            |what: String| crate::Error::Protocol(format!("invalid vector: {what}").into());
        let Some((header, elements)) = bytes.split_first_chunk::<HEADER_SIZE>() else {
            return Err(invalid(format!(
                "{} bytes is shorter than the header",
                bytes.len()
            )));
        };
        if header[0] != LAYOUT_FORMAT || header[1] != LAYOUT_VERSION {
            return Err(invalid(format!(
                "layout {:#04x} version {:#04x}",
                header[0], header[1]
            )));
        }
        let count = usize::from(u16::from_le_bytes([header[2], header[3]]));
        let element_type = VectorElementType::from_u8(header[4])?;
        if Some(elements.len()) != count.checked_mul(element_type.size()) {
            return Err(invalid(format!(
                "{count} elements in {} bytes",
                elements.len()
            )));
        }
        let values = elements
            .as_chunks::<FLOAT32_SIZE>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        Self::new(values).map_err(|e| invalid(e.to_string()))
    }
}

/// The JSON-array text, such as `[0.1,0.2,0.3]`. This is also how a
/// `Vector` parameter is sent when native vectors weren't negotiated, and
/// SQL Server converts it.
impl fmt::Display for Vector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[")?;
        for (i, value) in self.values.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            write!(f, "{value}")?;
        }
        f.write_str("]")
    }
}

/// Parses JSON-array text, such as `[0.1, 0.2]` or the
/// `[1.0000000e-001,2.0000000e-001]` SQL Server sends for a `vector` when
/// native vectors weren't negotiated.
impl FromStr for Vector {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || crate::Error::Conversion(format!("invalid vector text: {s:?}").into());
        let inner = s
            .trim()
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .ok_or_else(invalid)?;
        let values = inner
            .split(',')
            .map(|part| part.trim().parse::<f32>().map_err(|_| invalid()))
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(values).map_err(|_| invalid())
    }
}

impl TryFrom<Vec<f32>> for Vector {
    type Error = crate::Error;

    fn try_from(values: Vec<f32>) -> crate::Result<Self> {
        Self::new(values)
    }
}

impl TryFrom<&[f32]> for Vector {
    type Error = crate::Error;

    fn try_from(values: &[f32]) -> crate::Result<Self> {
        Self::new(values.to_vec())
    }
}

impl From<Vector> for Vec<f32> {
    fn from(vector: Vector) -> Self {
        vector.into_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(values: &[f32]) -> Vector {
        Vector::try_from(values).unwrap()
    }

    fn payload(vector: &Vector) -> Vec<u8> {
        let mut out = Vec::new();
        vector.encode_payload(&mut out).unwrap();
        out
    }

    #[test]
    fn binary_form_is_header_then_little_endian_elements() {
        let vector = v(&[1.0, -2.5]);
        let mut expected = vec![0xA9, 0x01, 2, 0, 0x00, 0, 0, 0];
        expected.extend_from_slice(&1.0f32.to_le_bytes());
        expected.extend_from_slice(&(-2.5f32).to_le_bytes());
        assert_eq!(payload(&vector), expected);
        assert_eq!(usize::from(vector.encoded_len().unwrap()), expected.len());
        assert_eq!(Vector::decode_payload(&expected).unwrap(), vector);
    }

    #[test]
    fn new_rejects_empty_oversized_and_non_finite() {
        assert!(Vector::new(vec![]).is_err());
        assert!(Vector::new(vec![0.0; MAX_DIMENSIONS]).is_ok());
        assert!(Vector::new(vec![0.0; MAX_DIMENSIONS + 1]).is_err());
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(Vector::new(vec![1.0, bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_largest_vector_still_fits_its_u16_length() {
        let len = v(&vec![0.0; MAX_DIMENSIONS]).encoded_len().unwrap();
        // 0xFFFF frames a NULL, so a value must stay below it.
        assert!(len < u16::MAX, "{len}");
    }

    #[test]
    fn decode_rejects_corrupt_values() {
        let good = payload(&v(&[1.0, 2.0]));
        let mut cases = vec![good[..4].to_vec(), good[..good.len() - 1].to_vec()];
        let mut longer = good.clone();
        longer.extend_from_slice(&[0; 4]);
        cases.push(longer);
        for (i, byte) in [(0, 0x00), (1, 0x02), (4, 0x01)] {
            let mut bad = good.clone();
            bad[i] = byte;
            cases.push(bad);
        }
        let mut zero = good[..HEADER_SIZE].to_vec();
        zero[2] = 0;
        cases.push(zero);
        let mut nan = good.clone();
        nan[HEADER_SIZE..HEADER_SIZE + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        cases.push(nan);
        for bad in cases {
            assert!(
                matches!(Vector::decode_payload(&bad), Err(crate::Error::Protocol(_))),
                "{bad:02x?}"
            );
        }
    }

    #[test]
    fn parses_server_and_plain_text() {
        let parsed: Vector = "[1.0000000e-001,2.0000000e-001,3.0000001e-001]"
            .parse()
            .unwrap();
        assert_eq!(parsed.as_slice(), &[0.1, 0.2, 0.3]);
        let parsed: Vector = " [ 1, -2.5 ,3e2 ] ".parse().unwrap();
        assert_eq!(parsed.as_slice(), &[1.0, -2.5, 300.0]);
        for bad in ["", "[]", "1,2", "[1,]", "[a]", "[NaN]", "[inf]", "[1e39]"] {
            assert!(bad.parse::<Vector>().is_err(), "{bad:?} must not parse");
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn serde_round_trips_and_validates() {
        let vector = v(&[1.0, -2.5]);
        let json = serde_json::to_string(&vector).unwrap();
        assert_eq!(json, "[1.0,-2.5]");
        assert_eq!(serde_json::from_str::<Vector>(&json).unwrap(), vector);
        assert!(serde_json::from_str::<Vector>("[]").is_err());
    }

    #[test]
    fn display_is_json_and_round_trips() {
        let vector = v(&[0.1, -2.0, 1e-7, 123456.79, f32::MAX]);
        let text = vector.to_string();
        assert!(!text.contains("inf") && !text.contains("NaN"), "{text}");
        assert_eq!(text.parse::<Vector>().unwrap(), vector);
        assert_eq!(v(&[0.1, -2.0, 3.5]).to_string(), "[0.1,-2,3.5]");
    }
}
