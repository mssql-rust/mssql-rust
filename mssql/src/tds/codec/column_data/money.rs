use crate::{error::Error, sql_read_bytes::SqlReadBytes, ColumnData};

pub(crate) async fn decode<R>(src: &mut R, len: u8) -> crate::Result<ColumnData<'static>>
where
    R: SqlReadBytes + Unpin,
{
    let res = match len {
        0 => ColumnData::Money(None),
        4 => ColumnData::Money(Some(i64::from(src.read_i32_le().await?))),
        8 => {
            // The high i32, then the low u32: one i64's bit pattern
            // (RCA-BIT-2), so the value is exact.
            let [h0, h1, h2, h3] = src.read_i32_le().await?.to_le_bytes();
            let [l0, l1, l2, l3] = src.read_u32_le().await?.to_le_bytes();
            ColumnData::Money(Some(i64::from_le_bytes([l0, l1, l2, l3, h0, h1, h2, h3])))
        }
        _ => {
            return Err(Error::Protocol(
                format!("money: length of {} is invalid", len).into(),
            ))
        }
    };

    Ok(res)
}

// Encoding (bulk insert). Ported from upstream Tiberius
// (tiberius-rs/tiberius 302cfe4, e0a65d8, 1d91e18 and 8510d35, by Matthew
// Jackson). Thanks to the Tiberius team.
//
// money/smallmoney are fixed-point integers scaled by 10^4: i64 for money
// (sent as high i32 then low u32) and i32 for smallmoney. A nullable column
// (`VarLenSized(Money)`, MONEYN) prefixes the value with a length byte; a
// NOT NULL column (`FixedLen(Money/Money4)`) takes the raw bytes.

const MONEY_SCALE: u32 = 4;

/// A `ColumnData::Money` value as `f64`: today's `row.get::<f64>()`
/// arithmetic. `high * 2^32` is exact in an f64 (RCA-CONV-4), so only the
/// sum and the division round.
pub(crate) fn scaled_to_f64(scaled: i64) -> f64 {
    let [l0, l1, l2, l3, h0, h1, h2, h3] = scaled.to_le_bytes();
    let high = f64::from(i32::from_le_bytes([h0, h1, h2, h3]));
    let low = f64::from(u32::from_le_bytes([l0, l1, l2, l3]));
    (high * 4_294_967_296.0 + low) / 1e4
}

/// A `ColumnData::Money` value as an exact `Numeric` with scale 4.
pub(crate) fn scaled_to_numeric(scaled: i64) -> crate::tds::Numeric {
    crate::tds::Numeric::new_with_scale(i128::from(scaled), 4)
}

/// Encodes a `ColumnData::Money` value, which is already scaled.
pub(crate) fn encode_scaled(
    dst: &mut impl bytes::BufMut,
    len: usize,
    scaled: i64,
    length_prefixed: bool,
) -> crate::Result<()> {
    put_scaled(dst, len, i128::from(scaled), length_prefixed)
}

/// Range-checks an already-scaled value (held in i128, so nothing has
/// wrapped yet) against the column width and writes it.
fn put_scaled(
    dst: &mut impl bytes::BufMut,
    len: usize,
    scaled: i128,
    length_prefixed: bool,
) -> crate::Result<()> {
    match len {
        4 => {
            let v = i32::try_from(scaled)
                .map_err(|_| Error::BulkInput("value out of range for smallmoney".into()))?;
            if length_prefixed {
                dst.put_u8(4);
            }
            dst.put_i32_le(v);
        }
        8 => {
            let v = i64::try_from(scaled)
                .map_err(|_| Error::BulkInput("value out of range for money".into()))?;
            if length_prefixed {
                dst.put_u8(8);
            }
            // Bit-pattern split (RCA-BIT-2) into the wire's two 32-bit
            // halves: the high i32, then the low u32.
            let [l0, l1, l2, l3, h0, h1, h2, h3] = v.to_le_bytes();
            dst.put_i32_le(i32::from_le_bytes([h0, h1, h2, h3]));
            dst.put_u32_le(u32::from_le_bytes([l0, l1, l2, l3]));
        }
        len => {
            return Err(Error::BulkInput(
                format!("money: invalid column length {len}").into(),
            ))
        }
    }
    Ok(())
}

/// Legacy floating-point input (BULK-8). Scaling the whole value in f64
/// can drop an odd ten-thousandth even for exact inputs like 2^40 + 1/16.
pub(crate) fn encode_f64(
    dst: &mut impl bytes::BufMut,
    len: usize,
    val: f64,
    length_prefixed: bool,
) -> crate::Result<()> {
    let invalid = || {
        Error::BulkInput("money requires an in-range value with at most four decimal places".into())
    };
    // A money value always has fewer than 10^15 whole units.
    if !val.is_finite() || val.abs() >= 1e15 {
        return Err(invalid());
    }
    #[expect(
        clippy::as_conversions,
        reason = "RCA-CONV-3: finite whole units below 10^15"
    )]
    let whole = val.trunc() as i128;
    let fraction = val.fract() * 10_000.0;
    #[expect(
        clippy::as_conversions,
        reason = "RCA-CONV-3: finite rounded fraction within ±10000"
    )]
    let units = fraction.round() as i128;
    let scaled = whole
        .checked_mul(10_000)
        .and_then(|n| n.checked_add(units))
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(invalid)?;
    // At large magnitudes adjacent scaled counts can map to the same
    // float. Here the binary fraction has at most 14 bits, so scaling
    // that fraction alone is exact and must yield an integer.
    let exact = if scaled.unsigned_abs() > (1 << 53) {
        fraction.fract() == 0.0
    } else {
        scaled_to_f64(scaled) == val
    };
    if !exact {
        return Err(invalid());
    }
    encode_scaled(dst, len, scaled, length_prefixed)
}

/// Encodes a `Numeric` exactly, in integer arithmetic. Going through `f64`
/// loses precision past 2^53, well inside money's ~9.2e18 scaled range. A
/// scale finer than 4 rounds half away from zero, as required by BULK-8.
pub(crate) fn encode_numeric(
    dst: &mut impl bytes::BufMut,
    len: usize,
    num: crate::tds::Numeric,
    length_prefixed: bool,
) -> crate::Result<()> {
    let scale = u32::from(num.scale());
    let mantissa = num.value();
    let overflow = || {
        Error::BulkInput(
            if len == 4 {
                "value out of range for smallmoney"
            } else {
                "value out of range for money"
            }
            .into(),
        )
    };

    let scaled = if scale <= MONEY_SCALE {
        let factor = MONEY_SCALE
            .checked_sub(scale)
            .and_then(|digits| 10i128.checked_pow(digits))
            .ok_or_else(overflow)?;
        mantissa.checked_mul(factor).ok_or_else(overflow)?
    } else {
        let divisor = scale
            .checked_sub(MONEY_SCALE)
            .and_then(|digits| 10i128.checked_pow(digits))
            .ok_or_else(overflow)?;
        let quotient = mantissa.checked_div(divisor).ok_or_else(overflow)?;
        let remainder = mantissa
            .checked_rem(divisor)
            .ok_or_else(overflow)?
            .unsigned_abs();
        let doubled = remainder.checked_mul(2).ok_or_else(overflow)?;
        if doubled >= divisor.unsigned_abs() {
            quotient
                .checked_add(mantissa.signum())
                .ok_or_else(overflow)?
        } else {
            quotient
        }
    };

    put_scaled(dst, len, scaled, length_prefixed)
}

#[cfg(test)]
mod encode_tests {
    use super::*;
    use crate::tds::Numeric;
    use bytes::BytesMut;

    #[test]
    fn errors_identify_the_target_without_the_amount() {
        for (len, value, target) in [
            (4, i128::from(i32::MAX) + 1, "smallmoney"),
            (8, i128::from(i64::MAX) + 1, "money"),
            (4, i128::MAX, "smallmoney"),
        ] {
            let mut buf = BytesMut::new();
            let err =
                encode_numeric(&mut buf, len, Numeric::new_with_scale(value, 0), true).unwrap_err();
            assert_eq!(
                err,
                Error::BulkInput(format!("value out of range for {target}").into())
            );
            assert!(buf.is_empty());
        }
    }

    fn f64_bytes(len: usize, val: f64, prefixed: bool) -> crate::Result<Vec<u8>> {
        let mut buf = BytesMut::new();
        encode_f64(&mut buf, len, val, prefixed)?;
        Ok(buf.to_vec())
    }

    #[test]
    fn non_finite_and_out_of_range_are_errors_not_saturation() {
        for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e15, -1e15] {
            assert!(f64_bytes(8, v, true).is_err(), "money {v}");
        }
        for v in [214748.3648, -214748.3649, 1e10] {
            assert!(f64_bytes(4, v, true).is_err(), "smallmoney {v}");
        }
        // 2^63 / 10^4 rounds to exactly 2^63 once scaled: one past i64::MAX.
        assert!(f64_bytes(8, 922337203685477.6, true).is_err());
    }

    #[test]
    fn money_keeps_exact_large_fractions_and_rejects_loss() {
        for sign in [1, -1] {
            for whole in [549755813888_i64, 1099511627776, 281474976710656] {
                let input = (whole as f64 + 0.0625) * sign as f64;
                let mut expected = BytesMut::new();
                encode_scaled(&mut expected, 8, sign * (whole * 10000 + 625), false).unwrap();
                assert_eq!(f64_bytes(8, input, false).unwrap(), expected.as_ref());
            }
        }
        for value in [0.00001, -0.00005, f64::from_bits(1), 1099511627776.0002] {
            assert!(
                matches!(f64_bytes(8, value, false), Err(Error::BulkInput(m)) if m.contains("money"))
            );
        }
    }

    #[test]
    fn framing_with_and_without_length_prefix() {
        assert_eq!(f64_bytes(4, 1.5, true).unwrap(), [4, 0x98, 0x3a, 0, 0]);
        assert_eq!(f64_bytes(4, 1.5, false).unwrap(), [0x98, 0x3a, 0, 0]);
        assert_eq!(
            f64_bytes(8, 1.5, false).unwrap(),
            [0, 0, 0, 0, 0x98, 0x3a, 0, 0]
        );
    }

    #[test]
    fn numeric_is_exact_and_rounds_half_away_from_zero() {
        let too_large = crate::tds::Numeric::new_with_scale(9_223_372_036_854_775_808, 4);
        let mut dst = Vec::new();
        assert!(matches!(
            encode_numeric(&mut dst, 8, too_large, true),
            Err(Error::BulkInput(_))
        ));
        assert!(dst.is_empty());
        let mut a = BytesMut::new();
        // Money's max, which f64 cannot represent exactly.
        encode_numeric(
            &mut a,
            8,
            Numeric::new_with_scale(9_223_372_036_854_775_807, 4),
            false,
        )
        .unwrap();
        let mut b = BytesMut::new();
        put_scaled(&mut b, 8, i64::MAX as i128, false).unwrap();
        assert_eq!(a, b);

        for (value, scale, expected) in [
            (123_456, 5, 12_346i32),
            (123_451, 5, 12_345),
            (-123_455, 5, -12_346),
            (1, 0, 10_000),
        ] {
            let mut x = BytesMut::new();
            encode_numeric(&mut x, 4, Numeric::new_with_scale(value, scale), false).unwrap();
            assert_eq!(x.as_ref(), expected.to_le_bytes(), "{value}e-{scale}");
        }

        let mut x = BytesMut::new();
        assert!(encode_numeric(&mut x, 8, Numeric::new_with_scale(i128::MAX, 0), true).is_err());
        assert!(f64_bytes(1, 1.0, false).is_err());
    }
}
