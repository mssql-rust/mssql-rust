//! Representations of numeric types.

use super::codec::Encode;
use crate::{sql_read_bytes::SqlReadBytes, Error};
#[cfg(feature = "bigdecimal")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "bigdecimal")))]
pub use bigdecimal::{num_bigint::BigInt, BigDecimal};
use bytes::{BufMut, BytesMut};
#[cfg(feature = "rust_decimal")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "rust_decimal")))]
pub use rust_decimal::Decimal;
use std::cmp::{Ordering, PartialEq};
use std::fmt::{self, Debug, Display, Formatter};

/// Represent a sql Decimal / Numeric type. It is stored in a i128 and has a
/// maximum precision of 38 decimals.
///
/// A recommended way of dealing with numeric values is by enabling the
/// `rust_decimal` feature and using its `Decimal` type instead.
#[derive(Copy, Clone)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "UncheckedNumeric")
)]
pub struct Numeric {
    value: i128,
    scale: u8,
}

/// [`Numeric`] as deserialized, before its range is checked.
#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
#[serde(rename = "Numeric")]
struct UncheckedNumeric {
    value: i128,
    scale: u8,
}

#[cfg(feature = "serde")]
impl TryFrom<UncheckedNumeric> for Numeric {
    type Error = Error;

    fn try_from(unchecked: UncheckedNumeric) -> crate::Result<Self> {
        let UncheckedNumeric { value, scale } = unchecked;
        // SQL Server's limits: 38 digits, of which up to 38 are decimals.
        const LIMIT: u128 = 10u128.pow(38);
        if scale > 38 || value.unsigned_abs() >= LIMIT {
            return Err(Error::Conversion(
                "numeric out of range: at most 38 digits, with a scale of 0 to 38".into(),
            ));
        }
        Ok(Numeric { value, scale })
    }
}

impl Numeric {
    /// Creates a new Numeric value.
    ///
    /// # Panic
    /// It will panic if the scale exceeds 38.
    pub fn new_with_scale(value: i128, scale: u8) -> Self {
        // SQL Server's maximum precision is 38, and scale may equal precision
        // (e.g. `DECIMAL(38,38)`), so 38 itself is a valid scale. This used to
        // be `scale < 38`, which panicked reading legitimate `DECIMAL(38,38)`
        // data (fix ported from upstream Tiberius 7d13e22/7803134).
        assert!(scale <= 38);

        Numeric { value, scale }
    }

    /// Extract the decimal part.
    pub fn dec_part(self) -> i128 {
        let scale = self.pow_scale();
        self.value - (self.value / scale) * scale
    }

    /// Extract the integer part.
    pub fn int_part(self) -> i128 {
        self.value / self.pow_scale()
    }

    #[inline]
    fn pow_scale(self) -> i128 {
        // Proven bound (RCA-EXC-2): the constructor asserts scale <= 38, and
        // 10^38 < i128::MAX.
        10i128.pow(u32::from(self.scale))
    }

    /// The scale (where is the decimal point) of the value.
    #[inline]
    pub fn scale(self) -> u8 {
        self.scale
    }

    /// The internal integer value
    #[inline]
    pub fn value(self) -> i128 {
        self.value
    }

    /// The smallest precision that holds the value at its current scale.
    pub fn precision(self) -> u8 {
        let mut result = 0;
        let mut n = self.int_part();

        while n != 0 {
            n /= 10;
            result += 1;
        }

        if result == 0 && self.scale() == 0 {
            1 // SQL precision starts at one, including for integer zero.
        } else {
            result + self.scale()
        }
    }

    /// [`precision`](Self::precision), or an error when it exceeds SQL
    /// Server's 38 digits. `new_with_scale` caps only the scale, so an
    /// `i128` can still hold up to 39 digits. The server would reject such
    /// a value (error 8017, "invalid precision or scale"); this rejects it
    /// before anything is sent.
    pub(crate) fn checked_precision(self) -> crate::Result<u8> {
        match self.precision() {
            p @ 0..=38 => Ok(p),
            p => Err(Error::Conversion(
                format!("Numeric precision {p} exceeds SQL Server's maximum of 38 digits").into(),
            )),
        }
    }

    /// Rescale to `target_scale`, without losing precision.
    ///
    /// Widening the scale (more decimal places) is always exact — it's just
    /// appending zero digits. Narrowing is only exact when every digit
    /// being dropped is zero; otherwise this returns `None` rather than
    /// silently truncating a value SQL Server would then read back wrong.
    pub(crate) fn try_rescale(self, target_scale: u8) -> Option<Numeric> {
        match target_scale.cmp(&self.scale) {
            Ordering::Equal => Some(self),
            Ordering::Greater => {
                let factor =
                    10i128.checked_pow(u32::from(target_scale.checked_sub(self.scale)?))?;
                let value = self.value.checked_mul(factor)?;
                Some(Numeric::new_with_scale(value, target_scale))
            }
            Ordering::Less => {
                let divisor =
                    10i128.checked_pow(u32::from(self.scale.checked_sub(target_scale)?))?;
                if self.value.checked_rem(divisor)? == 0 {
                    Some(Numeric::new_with_scale(
                        self.value.checked_div(divisor)?,
                        target_scale,
                    ))
                } else {
                    None
                }
            }
        }
    }

    pub(crate) fn len(self) -> u8 {
        Self::storage_len(self.precision())
    }

    pub(crate) fn storage_len(precision: u8) -> u8 {
        match precision {
            1..=9 => 5,
            10..=19 => 9,
            20..=28 => 13,
            _ => 17,
        }
    }

    /// A wire coefficient counts units of 10^-scale. Its absolute value
    /// must be below 10^precision, even when it fits the storage width.
    /// Reject invalid metadata or magnitudes without rounding (RCA-IN-2).
    pub(crate) fn from_wire(value: i128, precision: u8, scale: u8) -> crate::Result<Self> {
        if scale > precision {
            return Err(Error::Protocol(
                format!("decimal/numeric: invalid scale {scale}").into(),
            ));
        }
        let limit = 10_u128
            .checked_pow(u32::from(precision))
            .filter(|_| (1..=38).contains(&precision))
            .ok_or_else(|| Error::Protocol("decimal/numeric: invalid precision".into()))?;
        if value.unsigned_abs() >= limit {
            return Err(Error::Protocol(
                "decimal/numeric: magnitude exceeds declared precision".into(),
            ));
        }
        Ok(Self { value, scale })
    }

    /// Both the column maximum and each non-null value include the sign.
    pub(crate) fn magnitude_len(size: usize) -> crate::Result<usize> {
        match size {
            5 => Ok(4),
            9 => Ok(8),
            13 => Ok(12),
            17 => Ok(16),
            _ => Err(Error::Protocol(
                format!("decimal/numeric: invalid length of {size} received").into(),
            )),
        }
    }

    pub(crate) async fn decode<R>(
        src: &mut R,
        size: usize,
        precision: u8,
        scale: u8,
    ) -> crate::Result<Option<Self>>
    where
        R: SqlReadBytes + Unpin,
    {
        use futures_util::io::AsyncReadExt;

        fn magnitude_error() -> Error {
            Error::Protocol("decimal/numeric: magnitude out of range".into())
        }

        let len = usize::from(src.read_u8().await?);
        if len == 0 {
            return Ok(None);
        }

        // A smaller coefficient can use fewer bytes than the column permits.
        let width = Self::magnitude_len(len)?;
        if len > size {
            return Err(Error::Protocol(
                format!("decimal/numeric: value length {len} exceeds column size {size}").into(),
            ));
        }
        let sign = match src.read_u8().await? {
            0 => -1i128,
            1 => 1i128,
            _ => return Err(Error::Protocol("decimal: invalid sign".into())),
        };

        // Zero-extend the little-endian magnitude before applying the sign.
        let mut bytes = [0_u8; 16];
        src.read_exact(&mut bytes[..width]).await?;
        let magnitude =
            i128::try_from(u128::from_le_bytes(bytes)).map_err(|_| magnitude_error())?;
        let value = magnitude.checked_mul(sign).ok_or_else(magnitude_error)?;
        Self::from_wire(value, precision, scale).map(Some)
    }
}

impl Encode<BytesMut> for Numeric {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        self.checked_precision()?;
        dst.put_u8(self.len());

        if self.value < 0 {
            dst.put_u8(0);
        } else {
            dst.put_u8(1);
        }

        let value = self.value().unsigned_abs();

        // The magnitude is written little-endian in the width `len()` picked
        // for its precision: the low 4, 8 or 12 of its 16 bytes (a bit-field
        // encoding, RCA-BIT-2), or all 16.
        let [b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, ..] = value.to_le_bytes();
        match self.len() {
            5 => dst.put_slice(&[b0, b1, b2, b3]),
            9 => dst.put_slice(&[b0, b1, b2, b3, b4, b5, b6, b7]),
            13 => dst.put_slice(&[b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11]),
            _ => dst.put_u128_le(value),
        }

        Ok(())
    }
}

impl Debug for Numeric {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), fmt::Error> {
        write!(
            f,
            "{}{}.{:0pad$}",
            if self.value() < 0 { "-" } else { "" },
            // `unsigned_abs`, not `abs`: `i128::MIN.abs()` panics.
            self.int_part().unsigned_abs(),
            self.dec_part().unsigned_abs(),
            pad = usize::from(self.scale)
        )
    }
}

impl Display for Numeric {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), fmt::Error> {
        write!(f, "{:?}", self)
    }
}

impl Eq for Numeric {}

/// Round once to the nearest binary64 value, including ties to even.
impl From<Numeric> for f64 {
    fn from(n: Numeric) -> Self {
        // Rust's decimal parser rounds the entire significand. Converting the
        // parts separately introduces a second rounding step even for 1.14.
        // RCA-EXC-2: an i128 followed by e- and a scale in 0..=38 always
        // forms a valid finite decimal in the range of f64.
        format!("{}e-{}", n.value, n.scale)
            .parse()
            .expect("integer significand and decimal scale form a valid float")
    }
}

/// Exact conversion. Use [`Numeric::int_part`] to explicitly discard a fraction.
impl TryFrom<Numeric> for i128 {
    type Error = Error;

    fn try_from(n: Numeric) -> crate::Result<Self> {
        n.try_rescale(0).map(|whole| whole.value).ok_or_else(|| {
            Error::Conversion("cannot convert fractional Numeric to an integer".into())
        })
    }
}

/// Exact conversion. Negative and fractional values are rejected.
impl TryFrom<Numeric> for u128 {
    type Error = Error;

    fn try_from(n: Numeric) -> crate::Result<Self> {
        Self::try_from(i128::try_from(n)?)
            .map_err(|_| Error::Conversion("cannot convert negative Numeric to u128".into()))
    }
}

/// `n.value` rescaled to `scale` (which must be at least `n.scale`), or
/// `None` if that does not fit an i128.
fn scaled_value(n: &Numeric, scale: u8) -> Option<i128> {
    let factor = 10i128.checked_pow(u32::from(scale.checked_sub(n.scale)?))?;
    factor.checked_mul(n.value)
}

impl PartialEq for Numeric {
    fn eq(&self, other: &Self) -> bool {
        match self.scale.cmp(&other.scale) {
            // A product that overflows i128 is out of range, so it cannot
            // equal the other (in-range) value: unequal.
            Ordering::Greater => scaled_value(other, self.scale) == Some(self.value),
            Ordering::Less => scaled_value(self, other.scale) == Some(other.value),
            Ordering::Equal => self.value == other.value,
        }
    }
}

#[cfg(feature = "rust_decimal")]
mod decimal {
    use super::{Decimal, Numeric};
    use crate::ColumnData;

    // `Decimal::from_i128_with_scale` panics for a scale above 28 or a value
    // wider than 96 bits, both of which a legitimate `DECIMAL(38, s)` column
    // can hold. Preserve as much scale as fits by dropping only trailing zeros.
    #[cfg(feature = "tds73")]
    fn numeric_to_decimal(num: Numeric) -> crate::Result<Decimal> {
        let mut candidate = num;
        loop {
            match Decimal::try_from_i128_with_scale(candidate.value(), u32::from(candidate.scale()))
            {
                Ok(decimal) => return Ok(decimal),
                Err(e) => {
                    candidate = candidate
                        .scale()
                        .checked_sub(1)
                        .and_then(|scale| candidate.try_rescale(scale))
                        .ok_or_else(|| {
                            crate::Error::Conversion(
                                format!("{num} does not fit in a rust_decimal::Decimal: {e}")
                                    .into(),
                            )
                        })?;
                }
            }
        }
    }

    #[cfg(feature = "tds73")]
    impl<'a> crate::FromSql<'a> for Decimal {
        fn from_sql(data: &'a ColumnData<'static>) -> crate::Result<Option<Self>> {
            match data {
                ColumnData::Numeric(num) => num.map(numeric_to_decimal).transpose(),
                ColumnData::Money(v) => v
                    .map(|v| numeric_to_decimal(crate::tds::codec::scaled_to_numeric(v)))
                    .transpose(),
                _ => Err(crate::Error::Conversion(
                    format!("cannot interpret {:?} as an Decimal value", data).into(),
                )),
            }
        }
    }

    #[cfg(feature = "tds73")]
    impl crate::FromSqlOwned for Decimal {
        fn from_sql_owned(data: ColumnData<'static>) -> crate::Result<Option<Self>> {
            <Decimal as crate::FromSql>::from_sql(&data)
        }
    }

    #[cfg(feature = "tds73")]
    to_sql!(self_,
            Decimal: (ColumnData::Numeric, {
                let unpacked = self_.unpack();

                // Three 32-bit words laid out as a 96-bit magnitude (a bit
                // field, RCA-BIT-2).
                let mut value = (i128::from(unpacked.hi) << 64)
                    | (i128::from(unpacked.mid) << 32)
                    | i128::from(unpacked.lo);

                if self_.is_sign_negative() {
                    // Proven bound (RCA-EXC-2): value < 2^96, so negation
                    // cannot overflow.
                    value = -value;
                }

                // `Decimal`'s scale is at most 28, so its low byte is the scale.
                let [scale, ..] = self_.scale().to_le_bytes();
                Numeric::new_with_scale(value, scale)
            });
    );

    #[cfg(feature = "tds73")]
    into_sql!(self_,
            Decimal: (ColumnData::Numeric, {
                let unpacked = self_.unpack();

                // Three 32-bit words laid out as a 96-bit magnitude (a bit
                // field, RCA-BIT-2).
                let mut value = (i128::from(unpacked.hi) << 64)
                    | (i128::from(unpacked.mid) << 32)
                    | i128::from(unpacked.lo);

                if self_.is_sign_negative() {
                    // Proven bound (RCA-EXC-2): value < 2^96, so negation
                    // cannot overflow.
                    value = -value;
                }

                // `Decimal`'s scale is at most 28, so its low byte is the scale.
                let [scale, ..] = self_.scale().to_le_bytes();
                Numeric::new_with_scale(value, scale)
            });
    );
}

#[cfg(all(feature = "bigdecimal", feature = "tds73"))]
mod bigdecimal_ {
    use super::{BigDecimal, BigInt, Numeric};
    use crate::ColumnData;
    use num_traits::ToPrimitive;

    from_sql!(BigDecimal:
        ColumnData::Numeric(ref num) => num.map(|num| {
            let int = BigInt::from(num.value());

            BigDecimal::new(int, i64::from(num.scale()))
        }),
        ColumnData::Money(ref v) => v.map(|v| BigDecimal::new(BigInt::from(v), 4))
    );

    fn numeric_parameter(parts: Option<(BigInt, i64)>) -> ColumnData<'static> {
        let Some((coefficient, scale)) = parts else {
            return ColumnData::Numeric(None);
        };
        let precision_error =
            || ColumnData::Invalid("BigDecimal precision exceeds 38 digits".into());
        let Some(mut value) = coefficient.to_i128() else {
            return precision_error();
        };
        let wire_scale = if scale < 0 {
            // SQL decimals have nonnegative scales. Expand the coefficient
            // at scale zero with bounded arithmetic, including for i64::MIN.
            if value != 0 {
                let Some(expanded) = u32::try_from(scale.unsigned_abs())
                    .ok()
                    .and_then(|power| 10_i128.checked_pow(power))
                    .and_then(|factor| value.checked_mul(factor))
                else {
                    return precision_error();
                };
                value = expanded;
            }
            0
        } else {
            match u8::try_from(scale) {
                Ok(scale @ 0..=38) => scale,
                _ => return ColumnData::Invalid("BigDecimal scale exceeds 38".into()),
            }
        };
        if value.unsigned_abs() >= 10_u128.pow(38) {
            return precision_error();
        }
        ColumnData::Numeric(Some(Numeric::new_with_scale(value, wire_scale)))
    }

    to_sql!(self_, BigDecimal: (numeric_parameter, self_.as_bigint_and_exponent()););
    into_sql!(self_, BigDecimal: (numeric_parameter, self_.into_bigint_and_exponent()););
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;

    #[test]
    fn equality_across_scales_is_exact_and_overflow_is_unequal() {
        assert_eq!(
            Numeric::new_with_scale(150, 2),
            Numeric::new_with_scale(15, 1)
        );
        assert_eq!(
            Numeric::new_with_scale(15, 1),
            Numeric::new_with_scale(150, 2)
        );
        assert_ne!(
            Numeric::new_with_scale(151, 2),
            Numeric::new_with_scale(15, 1)
        );
        // 10^38 * i128::MAX overflows i128, so it cannot equal anything.
        assert_ne!(
            Numeric::new_with_scale(i128::MAX, 0),
            Numeric::new_with_scale(1, 38)
        );
        assert_ne!(
            Numeric::new_with_scale(1, 38),
            Numeric::new_with_scale(i128::MAX, 0)
        );
    }

    #[test]
    fn try_rescale_widens_exactly_and_narrows_only_without_loss() {
        let n = Numeric::new_with_scale(15, 1);
        assert_eq!(n.try_rescale(3).unwrap().value(), 1500);
        assert_eq!(n.try_rescale(1).unwrap().value(), 15);
        assert_eq!(
            Numeric::new_with_scale(1500, 3)
                .try_rescale(1)
                .unwrap()
                .value(),
            15
        );
        assert!(Numeric::new_with_scale(1501, 3).try_rescale(1).is_none());
        // Widening past i128 is None, not a wrapped value.
        assert!(Numeric::new_with_scale(i128::MAX, 0)
            .try_rescale(1)
            .is_none());
    }

    #[test]
    fn numeric_integer_conversions_are_exact() {
        for n in [
            Numeric::new_with_scale(-5, 0),
            Numeric::new_with_scale(-500, 2),
        ] {
            assert!(u128::try_from(n).is_err());
            assert_eq!(i128::try_from(n).unwrap(), -5);
        }
        for n in [
            Numeric::new_with_scale(125, 2),
            Numeric::new_with_scale(-1, 38),
        ] {
            assert!(i128::try_from(n).is_err());
            assert!(u128::try_from(n).is_err());
        }
        assert_eq!(
            i128::try_from(Numeric::new_with_scale(i128::MIN, 0)).unwrap(),
            i128::MIN
        );
        assert_eq!(u128::try_from(Numeric::new_with_scale(0, 38)).unwrap(), 0);
        assert_eq!(
            u128::try_from(Numeric::new_with_scale(1200, 2)).unwrap(),
            12
        );
    }

    #[test]
    fn encode_rejects_more_than_38_digits() {
        let max = 10_i128.pow(38) - 1;
        for (value, scale) in [(max, 0), (-max, 0), (max, 38), (1, 38)] {
            let mut buf = BytesMut::new();
            Numeric::new_with_scale(value, scale)
                .encode(&mut buf)
                .unwrap();
        }
        // 39 digits: 10^38 itself, i128's extremes, and 39 digits at the
        // largest scale (integer part 1.7, plus 38 decimal places).
        for (value, scale) in [
            (10_i128.pow(38), 0),
            (-10_i128.pow(38), 0),
            (i128::MAX, 0),
            (i128::MIN, 0),
            (i128::MAX, 38),
        ] {
            let mut buf = BytesMut::new();
            let err = Numeric::new_with_scale(value, scale)
                .encode(&mut buf)
                .unwrap_err();
            assert!(matches!(err, Error::Conversion(_)), "{err:?}");
            assert!(buf.is_empty(), "nothing is written for {value}");
        }
    }

    #[test]
    fn encode_writes_the_width_len_calls_for() {
        for (value, scale, expected) in [
            (1_i128, 0_u8, vec![5_u8, 1, 1, 0, 0, 0]),
            (-1, 0, vec![5, 0, 1, 0, 0, 0]),
            (
                10_000_000_000,
                0,
                vec![9, 1, 0, 0xE4, 0x0B, 0x54, 0x02, 0, 0, 0],
            ),
        ] {
            let mut buf = BytesMut::new();
            Numeric::new_with_scale(value, scale)
                .encode(&mut buf)
                .unwrap();
            assert_eq!(&buf[..], &expected[..], "{value}");
        }

        // 13 bytes: precision 20..=28, the low 12 bytes of the magnitude.
        let mut buf = BytesMut::new();
        Numeric::new_with_scale(1 << 70, 0)
            .encode(&mut buf)
            .unwrap();
        assert_eq!(buf.len(), 14);
        assert_eq!(&buf[..2], &[13, 1]);
        assert_eq!(&buf[2..], &(1_u128 << 70).to_le_bytes()[..12]);

        // 17 bytes: the whole magnitude.
        let mut buf = BytesMut::new();
        Numeric::new_with_scale(10_i128.pow(30), 0)
            .encode(&mut buf)
            .unwrap();
        assert_eq!(buf.len(), 18);
        assert_eq!(&buf[2..], &10_u128.pow(30).to_le_bytes()[..]);
    }

    #[tokio::test]
    async fn decode_round_trips_each_width_and_rejects_an_out_of_range_magnitude() {
        for value in [1_i128, -1, 10_000_000_000, -(1 << 70), 10_i128.pow(30)] {
            let n = Numeric::new_with_scale(value, 0);
            let mut buf = BytesMut::new();
            n.encode(&mut buf).unwrap();
            let len = buf[0];
            let mut reader = BytesMut::from(&buf[..]).into_sql_read_bytes();
            let decoded = Numeric::decode(&mut reader, 17, 38, 0)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(decoded, n, "len {len}");
        }

        // A 16-byte magnitude above i128::MAX is a protocol error.
        let mut wire = vec![17_u8, 1];
        wire.extend_from_slice(&u128::MAX.to_le_bytes());
        let mut reader = BytesMut::from(&wire[..]).into_sql_read_bytes();
        assert_eq!(
            Numeric::decode(&mut reader, 17, 38, 0).await.unwrap_err(),
            Error::Protocol("decimal/numeric: magnitude out of range".into())
        );
    }

    #[test]
    fn numeric_eq() {
        assert_eq!(
            Numeric {
                value: 100501,
                scale: 2
            },
            Numeric {
                value: 1005010,
                scale: 3
            }
        );
        assert!(
            Numeric {
                value: 100501,
                scale: 2
            } != Numeric {
                value: 10050,
                scale: 1
            }
        );
    }

    #[test]
    fn numeric_to_f64() {
        for (value, scale, expected) in [
            (114, 2, 1.14_f64),
            (-114, 2, -1.14),
            (57705, 2, 577.05),
            (-125, 2, -1.25),
            (1, 38, 1e-38),
            (9_007_199_254_740_993, 0, 9_007_199_254_740_992.0),
        ] {
            assert_eq!(
                f64::from(Numeric::new_with_scale(value, scale)).to_bits(),
                expected.to_bits()
            );
        }
    }

    #[test]
    fn numeric_to_int_dec_part() {
        let n = Numeric::new_with_scale(57705, 2);
        assert_eq!(n.int_part(), 577);
        assert_eq!(n.dec_part(), 5);
    }

    #[test]
    fn numeric_to_string() {
        assert_eq!(Numeric::new_with_scale(123, 0).to_string(), "123.0");
        assert_eq!(Numeric::new_with_scale(123, 1).to_string(), "12.3");
        assert_eq!(Numeric::new_with_scale(123, 2).to_string(), "1.23");
        assert_eq!(Numeric::new_with_scale(123, 3).to_string(), "0.123");
        assert_eq!(Numeric::new_with_scale(123, 4).to_string(), "0.0123");
        assert_eq!(
            Numeric::new_with_scale(123, 36).to_string(),
            "0.000000000000000000000000000000000123"
        );
        assert_eq!(
            Numeric::new_with_scale(123, 37).to_string(),
            "0.0000000000000000000000000000000000123"
        );
        assert_eq!(Numeric::new_with_scale(-123, 0).to_string(), "-123.0");
        assert_eq!(Numeric::new_with_scale(-123, 1).to_string(), "-12.3");
        assert_eq!(Numeric::new_with_scale(-123, 2).to_string(), "-1.23");
        assert_eq!(Numeric::new_with_scale(-123, 3).to_string(), "-0.123");
        assert_eq!(Numeric::new_with_scale(-123, 4).to_string(), "-0.0123");
        assert_eq!(
            Numeric::new_with_scale(-123, 36).to_string(),
            "-0.000000000000000000000000000000000123"
        );
        assert_eq!(
            Numeric::new_with_scale(-123, 37).to_string(),
            "-0.0000000000000000000000000000000000123"
        );
    }

    #[test]
    fn calculates_precision_correctly() {
        for (value, scale, precision) in [
            (57705, 2, 5),
            (0, 0, 1),
            (0, 38, 38),
            (1, 9, 9),
            (-1, 19, 19),
            (1, 28, 28),
            (10_i128.pow(38) - 1, 38, 38),
            (1 - 10_i128.pow(38), 38, 38),
        ] {
            assert_eq!(Numeric::new_with_scale(value, scale).precision(), precision);
        }
    }

    #[test]
    fn try_rescale_widening_is_lossless() {
        // 1.2 (scale 1) -> 1.200 (scale 3): appending zero digits.
        let n = Numeric::new_with_scale(12, 1);
        assert_eq!(n.try_rescale(3), Some(Numeric::new_with_scale(1200, 3)));
    }

    #[test]
    fn try_rescale_narrowing_trailing_zeros_is_lossless() {
        // 1.200 (scale 3) -> 1.2 (scale 1): dropped digits are all zero.
        let n = Numeric::new_with_scale(1200, 3);
        assert_eq!(n.try_rescale(1), Some(Numeric::new_with_scale(12, 1)));
    }

    #[test]
    fn try_rescale_narrowing_nonzero_digit_fails() {
        // 1.23 (scale 2) -> scale 1 would drop a nonzero digit.
        let n = Numeric::new_with_scale(123, 2);
        assert_eq!(n.try_rescale(1), None);
    }

    #[test]
    fn try_rescale_same_scale_is_noop() {
        let n = Numeric::new_with_scale(123, 2);
        assert_eq!(n.try_rescale(2), Some(n));
    }

    #[test]
    fn try_rescale_widening_overflow_fails_instead_of_panicking() {
        let n = Numeric::new_with_scale(i128::MAX, 0);
        assert_eq!(n.try_rescale(37), None);
    }

    #[cfg(all(feature = "bigdecimal", feature = "tds73"))]
    #[test]
    fn bigdecimal_parameters_preserve_supported_values_and_scale() {
        use crate::{ColumnData, IntoSql, ToSql};
        let max = 10_i128.pow(38) - 1;
        for (coefficient, scale, expected, expected_scale) in [
            (1, -20, 10_i128.pow(20), 0),
            (-9, -37, -9 * 10_i128.pow(37), 0),
            (0, i64::MIN, 0, 0),
            (1200, 3, 1200, 3),
            (0, 38, 0, 38),
            (-max, 38, -max, 38),
            (max, 0, max, 0),
        ] {
            let decimal = BigDecimal::new(BigInt::from(coefficient), scale);
            for data in [decimal.to_sql(), Some(decimal.clone()).into_sql()] {
                let ColumnData::Numeric(Some(num)) = data else {
                    panic!("expected numeric parameter")
                };
                assert_eq!((num.value(), num.scale()), (expected, expected_scale));
            }
        }
        assert_eq!(None::<BigDecimal>.to_sql(), ColumnData::Numeric(None));
        assert_eq!(None::<BigDecimal>.into_sql(), ColumnData::Numeric(None));
    }

    #[cfg(all(feature = "bigdecimal", feature = "tds73"))]
    #[test]
    fn bigdecimal_parameters_report_precision_and_scale_errors() {
        use crate::{IntoSql, ToSql};
        let limit = BigInt::from(10_i128.pow(38));
        for (coefficient, scale, message) in [
            (BigInt::from(1), 39, "BigDecimal scale exceeds 38"),
            (BigInt::from(1), i64::MAX, "BigDecimal scale exceeds 38"),
            (limit.clone(), 0, "BigDecimal precision exceeds 38 digits"),
            (-limit, 38, "BigDecimal precision exceeds 38 digits"),
            (
                BigInt::from(i128::MAX) + 1,
                0,
                "BigDecimal precision exceeds 38 digits",
            ),
            (
                BigInt::from(1),
                -38,
                "BigDecimal precision exceeds 38 digits",
            ),
            (
                BigInt::from(-2),
                -38,
                "BigDecimal precision exceeds 38 digits",
            ),
            (
                BigInt::from(1),
                i64::MIN,
                "BigDecimal precision exceeds 38 digits",
            ),
        ] {
            let decimal = Some(BigDecimal::new(coefficient, scale));
            let expected = Error::Conversion(message.into());
            assert_eq!(decimal.to_sql().reject_invalid().unwrap_err(), expected);
            assert_eq!(decimal.into_sql().reject_invalid().unwrap_err(), expected);
        }
    }

    // Hardening tests ported/adapted from upstream Tiberius (7906d55,
    // 7d13e22, 3e6afc3).
    /// The cases upstream issue #477 proposed: no phantom integer digit
    /// when the integer part is zero, but precision 1 for an unscaled zero.
    #[test]
    fn precision_counts_no_phantom_integer_digit() {
        assert_eq!(Numeric::new_with_scale(1, 38).precision(), 38);
        assert_eq!(Numeric::new_with_scale(0, 38).precision(), 38);
        assert_eq!(Numeric::new_with_scale(1, 37).precision(), 37);
        assert_eq!(Numeric::new_with_scale(0, 0).precision(), 1);
        assert_eq!(Numeric::new_with_scale(-1, 38).precision(), 38);
        assert_eq!(Numeric::new_with_scale(15, 1).precision(), 2);
    }

    #[test]
    fn scale_38_is_accepted() {
        let n = Numeric::new_with_scale(1, 38);
        assert_eq!(n.scale(), 38);
        assert_eq!(n.int_part(), 0);
    }

    #[test]
    fn debug_does_not_panic_on_i128_min() {
        let s = format!("{:?}", Numeric::new_with_scale(i128::MIN, 0));
        assert!(s.starts_with('-'), "{s}");
        let _ = format!("{:?}", Numeric::new_with_scale(i128::MIN, 38));
    }

    #[test]
    fn encode_does_not_panic_on_i128_min() {
        // 39 digits, so it is an error rather than a panic.
        let mut buf = BytesMut::new();
        assert!(Numeric::new_with_scale(i128::MIN, 0)
            .encode(&mut buf)
            .is_err());
    }

    async fn decode_bytes(bytes: Vec<u8>, scale: u8) -> crate::Result<Option<Numeric>> {
        use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;
        let buf = BytesMut::from(&bytes[..]);
        Numeric::decode(&mut buf.into_sql_read_bytes(), 17, 38, scale).await
    }

    #[tokio::test]
    async fn decode_rejects_16_byte_magnitude_above_i128_max() {
        let mut bytes = vec![17u8, 0]; // len, negative sign
        bytes.extend_from_slice(&[0xff; 16]);
        let err = decode_bytes(bytes, 0).await.unwrap_err();
        assert!(matches!(err, Error::Protocol(_)), "{err:?}");
    }

    #[tokio::test]
    async fn decode_rejects_scale_above_38() {
        let err = decode_bytes(vec![5, 1, 1, 0, 0, 0], 39).await.unwrap_err();
        assert!(matches!(err, Error::Protocol(_)), "{err:?}");
    }

    #[test]
    fn wire_precision_must_be_in_range() {
        for (precision, scale) in [(0, 0), (39, 0), (1, 2)] {
            assert!(matches!(
                Numeric::from_wire(0, precision, scale),
                Err(Error::Protocol(_))
            ));
        }
    }

    #[tokio::test]
    async fn decode_16_byte_value_round_trips() {
        let value = 10i128.pow(37) + 12345;
        let mut buf = BytesMut::new();
        Numeric::new_with_scale(-value, 38)
            .encode(&mut buf)
            .unwrap();
        let n = decode_bytes(buf.to_vec(), 38).await.unwrap().unwrap();
        assert_eq!(n.value(), -value);
    }

    #[tokio::test]
    async fn decode_covers_null_sign_length_and_u96_shapes() {
        assert_eq!(decode_bytes(vec![0], 0).await.unwrap(), None);
        assert!(matches!(
            decode_bytes(vec![5, 2, 0, 0, 0, 0], 0).await,
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            decode_bytes(vec![6, 1, 0, 0, 0, 0, 0], 0).await,
            Err(Error::Protocol(_))
        ));

        let mut u96 = vec![13, 1];
        u96.extend_from_slice(&[0; 8]);
        u96.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            decode_bytes(u96, 0).await.unwrap().unwrap().value(),
            1i128 << 64
        );
    }

    #[test]
    fn integer_conversions_and_decimal_type_errors_are_explicit() {
        let value = Numeric::new_with_scale(1234, 2);
        assert!(i128::try_from(value).is_err());
        assert!(u128::try_from(value).is_err());

        #[cfg(all(feature = "rust_decimal", feature = "tds73"))]
        {
            use crate::{ColumnData, FromSql, FromSqlOwned};
            assert!(Decimal::from_sql(&ColumnData::I32(Some(1))).is_err());
            assert!(Decimal::from_sql_owned(ColumnData::I32(Some(1))).is_err());
        }
    }

    #[cfg(all(feature = "rust_decimal", feature = "tds73"))]
    #[test]
    fn rust_decimal_from_wide_scale_does_not_panic() {
        use crate::{ColumnData, FromSql};
        // 0.1 as DECIMAL(38,38): exact at scale 28, so it converts.
        let data = ColumnData::Numeric(Some(Numeric::new_with_scale(10i128.pow(37), 38)));
        let d = Decimal::from_sql(&data).unwrap().unwrap();
        assert_eq!(d.to_string(), "0.1000000000000000000000000000");
        // A value that needs all 38 digits doesn't fit: error, not panic.
        let data = ColumnData::Numeric(Some(Numeric::new_with_scale(10i128.pow(37) + 1, 38)));
        assert!(Decimal::from_sql(&data).is_err());
    }

    #[tokio::test]
    async fn decode_accepts_a_wide_field_with_a_small_magnitude_and_rejects_bad_framing() {
        // A small magnitude can also arrive in a 13-byte field.
        let mut wire = vec![13_u8, 1, 7];
        wire.extend_from_slice(&[0; 11]);
        let mut reader = BytesMut::from(&wire[..]).into_sql_read_bytes();
        assert_eq!(
            Numeric::decode(&mut reader, 17, 38, 0).await.unwrap(),
            Some(Numeric::new_with_scale(7, 0))
        );

        // A zero length is NULL.
        let mut reader = BytesMut::from(&[0_u8][..]).into_sql_read_bytes();
        assert_eq!(Numeric::decode(&mut reader, 17, 38, 0).await.unwrap(), None);

        // An unknown sign byte, an unknown length and a scale above 38.
        for (wire, message) in [
            (vec![5_u8, 2, 0, 0, 0, 0], "decimal: invalid sign"),
            (
                vec![6_u8, 1, 0, 0, 0, 0, 0],
                "decimal/numeric: invalid length of 6 received",
            ),
            (
                vec![5_u8, 1, 1, 0, 0, 0],
                "decimal/numeric: invalid scale 39",
            ),
        ] {
            let scale = if message.ends_with("39") { 39 } else { 0 };
            let mut reader = BytesMut::from(&wire[..]).into_sql_read_bytes();
            assert_eq!(
                Numeric::decode(&mut reader, 17, 38, scale)
                    .await
                    .unwrap_err(),
                Error::Protocol(message.into())
            );
        }
    }

    #[cfg(all(feature = "rust_decimal", feature = "tds73"))]
    #[test]
    fn rust_decimal_reads_money_exactly() {
        use crate::{ColumnData, FromSql};
        use rust_decimal::Decimal;
        let money = ColumnData::Money(Some(9_007_199_254_740_990_001));
        let value = Decimal::from_sql(&money).unwrap().unwrap();
        assert_eq!(value.to_string(), "900719925474099.0001");
        assert_eq!(Decimal::from_sql(&ColumnData::Money(None)).unwrap(), None);
    }

    #[cfg(all(feature = "bigdecimal", feature = "tds73"))]
    #[test]
    fn bigdecimal_reads_money_exactly() {
        use crate::{ColumnData, FromSql};
        let money = ColumnData::Money(Some(i64::MIN));
        let value = BigDecimal::from_sql(&money).unwrap().unwrap();
        assert_eq!(value.to_string(), "-922337203685477.5808");
        assert_eq!(
            BigDecimal::from_sql(&ColumnData::Money(None)).unwrap(),
            None
        );
    }

    #[cfg(all(feature = "rust_decimal", feature = "tds73"))]
    #[test]
    fn rust_decimal_from_an_ordinary_scale_is_exact() {
        use crate::{ColumnData, FromSql};
        let data = ColumnData::Numeric(Some(Numeric::new_with_scale(-12345, 2)));
        assert_eq!(
            Decimal::from_sql(&data).unwrap().unwrap().to_string(),
            "-123.45"
        );
        assert_eq!(Decimal::from_sql(&ColumnData::Numeric(None)).unwrap(), None);
    }

    #[cfg(all(feature = "rust_decimal", feature = "tds73"))]
    #[test]
    fn rust_decimal_from_wide_coefficient_is_exact() {
        use crate::{ColumnData, FromSql};
        for sign in [-1, 1] {
            let coefficient = sign * Decimal::MAX.mantissa();
            let data = ColumnData::Numeric(Some(Numeric::new_with_scale(coefficient * 100, 4)));
            let decimal = Decimal::from_sql(&data).unwrap().unwrap();
            assert_eq!((decimal.mantissa(), decimal.scale()), (coefficient, 2));

            for (value, scale) in [(coefficient * 100 + sign, 4), (coefficient + sign, 0)] {
                let data = ColumnData::Numeric(Some(Numeric::new_with_scale(value, scale)));
                assert!(matches!(
                    Decimal::from_sql(&data),
                    Err(Error::Conversion(_))
                ));
            }
        }
    }

    #[cfg(all(feature = "bigdecimal", feature = "tds73"))]
    #[test]
    fn bigdecimal_from_sql_keeps_value_and_scale() {
        use crate::{ColumnData, FromSql};
        let data = ColumnData::Numeric(Some(Numeric::new_with_scale(12345, 3)));
        let big = BigDecimal::from_sql(&data).unwrap().unwrap();
        assert_eq!(big.to_string(), "12.345");
        assert_eq!(
            BigDecimal::from_sql(&ColumnData::Numeric(None)).unwrap(),
            None
        );
        assert!(BigDecimal::from_sql(&ColumnData::I32(Some(1))).is_err());
    }
}
