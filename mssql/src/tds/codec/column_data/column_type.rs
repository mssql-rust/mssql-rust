//! Converts a value to the type its column declares, for bulk insert and
//! table-valued parameters (spec/bulk-insert-encoding).
//!
//! SQL Server doesn't reliably reject a value sent in the wrong width. For a
//! nullable column it can pad the short value with zero bytes, store a
//! different number and report success. So the conversion happens here, before
//! encoding, and is exact or an error. Only fractions of a second are rounded,
//! to nearest, as the server's own conversion does.

use super::{ColumnData, FixedLenType, TypeInfo, VarLenType};
use crate::tds::time::{DateTime, SmallDateTime};
#[cfg(feature = "tds73")]
use crate::{
    num::convert,
    tds::time::{Date, DateTime2, DateTimeOffset, Time},
};

/// `datetime` ticks (1/300 second) per second, minute and day.
const TICKS_PER_SECOND: u32 = 300;
const TICKS_PER_MINUTE: u32 = 60 * TICKS_PER_SECOND;
const TICKS_PER_DAY: u32 = 86_400 * TICKS_PER_SECOND;
const MINUTES_PER_DAY: u16 = 1_440;
/// `datetime`'s last day, 9999-12-31, counted from 1900-01-01.
#[cfg(feature = "tds73")]
const LAST_DATETIME_DAY: i32 = 2_958_463;

#[cfg(feature = "tds73")]
const SECONDS_PER_DAY: u64 = 86_400;
/// 9999-12-31, counted from 0001-01-01.
#[cfg(feature = "tds73")]
const LAST_DAY: u32 = 3_652_058;
/// 1900-01-01, counted from 0001-01-01.
#[cfg(feature = "tds73")]
const DAYS_FROM_YEAR_ONE_TO_1900: i64 = 693_595;
/// 1753-01-01, SQL Server's documented minimum for `datetime`: the earliest
/// date the Gregorian calendar algorithm it uses represents unambiguously.
#[cfg(feature = "tds73")]
const DAYS_FROM_YEAR_ONE_TO_1753: i64 = 639_905;

/// The column types that several `ColumnData` variants convert to.
enum Target {
    TinyInt,
    SmallInt,
    Int,
    BigInt,
    Real,
    Float,
    DateTime,
    SmallDateTime,
}

impl Target {
    fn of(ty: &TypeInfo) -> Option<Self> {
        match ty {
            TypeInfo::FixedLen(ty) => match ty {
                FixedLenType::Int1 => Some(Self::TinyInt),
                FixedLenType::Int2 => Some(Self::SmallInt),
                FixedLenType::Int4 => Some(Self::Int),
                FixedLenType::Int8 => Some(Self::BigInt),
                FixedLenType::Float4 => Some(Self::Real),
                FixedLenType::Float8 => Some(Self::Float),
                FixedLenType::Datetime => Some(Self::DateTime),
                FixedLenType::Datetime4 => Some(Self::SmallDateTime),
                _ => None,
            },
            TypeInfo::VarLenSized(cx) => match (cx.r#type(), cx.len()) {
                (VarLenType::Intn, 1) => Some(Self::TinyInt),
                (VarLenType::Intn, 2) => Some(Self::SmallInt),
                (VarLenType::Intn, 4) => Some(Self::Int),
                (VarLenType::Intn, 8) => Some(Self::BigInt),
                (VarLenType::Floatn, 4) => Some(Self::Real),
                (VarLenType::Floatn, 8) => Some(Self::Float),
                (VarLenType::Datetimen, 8) => Some(Self::DateTime),
                (VarLenType::Datetimen, 4) => Some(Self::SmallDateTime),
                _ => None,
            },
            _ => None,
        }
    }
}

impl<'a> ColumnData<'a> {
    /// RPC and sql_variant supply their own metadata. Round adapter
    /// nanoseconds here only when there is no typed destination column.
    #[cfg(feature = "tds73")]
    pub(super) fn into_wire_precision(self) -> crate::Result<Self> {
        Ok(match self {
            Self::Time(Some(t)) if t.scale() == 9 => Self::Time(Some(time_at_column_scale(t, 7)?)),
            Self::DateTime2(Some(dt)) if dt.time().scale() == 9 => {
                Self::DateTime2(Some(datetime2_at_column_scale(dt, 7)?))
            }
            Self::DateTimeOffset(Some(dto)) if dto.datetime2().time().scale() == 9 => {
                Self::DateTimeOffset(Some(datetimeoffset_at_column_scale(dto, 7)?))
            }
            other => other,
        })
    }

    /// This value as the variant whose wire format is exactly `ty`'s. A value
    /// of an unrelated type is returned as it is, for the encoder to refuse.
    pub(super) fn into_column_type(self, ty: &TypeInfo) -> crate::Result<Self> {
        let Some(target) = Target::of(ty) else {
            return Ok(self);
        };
        Ok(match target {
            Target::TinyInt => match self.integer() {
                Some(n) => ColumnData::U8(narrow(n, "tinyint")?),
                None => self,
            },
            Target::SmallInt => match self.integer() {
                Some(n) => ColumnData::I16(narrow(n, "smallint")?),
                None => self,
            },
            Target::Int => match self.integer() {
                Some(n) => ColumnData::I32(narrow(n, "int")?),
                None => self,
            },
            Target::BigInt => match self.integer() {
                Some(n) => ColumnData::I64(n),
                None => self,
            },
            Target::Real => match self {
                ColumnData::F64(n) => ColumnData::F32(n.map(exact_f32).transpose()?),
                other => other,
            },
            Target::Float => match self {
                ColumnData::F32(n) => ColumnData::F64(n.map(f64::from)),
                other => other,
            },
            Target::DateTime => match self {
                ColumnData::SmallDateTime(dt) => {
                    ColumnData::DateTime(dt.map(widen_small_datetime).transpose()?)
                }
                #[cfg(feature = "tds73")]
                ColumnData::DateTime2(dt) => {
                    ColumnData::DateTime(dt.map(datetime2_to_datetime).transpose()?)
                }
                other => other,
            },
            Target::SmallDateTime => match self {
                ColumnData::DateTime(dt) => {
                    ColumnData::SmallDateTime(dt.map(datetime_to_small).transpose()?)
                }
                #[cfg(feature = "tds73")]
                ColumnData::DateTime2(dt) => {
                    ColumnData::SmallDateTime(dt.map(datetime2_to_small).transpose()?)
                }
                other => other,
            },
        })
    }

    /// The value of any integer variant; `None` for the other variants.
    fn integer(&self) -> Option<Option<i64>> {
        match self {
            ColumnData::U8(n) => Some(n.map(i64::from)),
            ColumnData::I16(n) => Some(n.map(i64::from)),
            ColumnData::I32(n) => Some(n.map(i64::from)),
            ColumnData::I64(n) => Some(*n),
            _ => None,
        }
    }
}

fn out_of_range(column: &str) -> crate::Error {
    crate::Error::BulkInput(format!("value out of range for a {column} column").into())
}

fn narrow<T: TryFrom<i64>>(n: Option<i64>, column: &str) -> crate::Result<Option<T>> {
    n.map(|n| T::try_from(n).map_err(|_| out_of_range(column)))
        .transpose()
}

/// `n` as an `f32` of exactly the same value.
fn exact_f32(n: f64) -> crate::Result<f32> {
    #[expect(
        clippy::as_conversions,
        reason = "RCA-CONV-3: a result that isn't exactly `n` is refused below"
    )]
    let narrow = n as f32;
    if f64::from(narrow) == n {
        Ok(narrow)
    } else {
        Err(crate::Error::BulkInput(
            "a real column can't hold this f64 exactly; round it to an f32 first".into(),
        ))
    }
}

/// `value / unit`, rounded to nearest with halves up.
fn divide_rounding(value: u128, unit: u128, figure: &'static str) -> crate::Result<u128> {
    unit.checked_div(2)
        .and_then(|half| value.checked_add(half))
        .and_then(|value| value.checked_div(unit))
        .ok_or_else(crate::num::overflow_for(figure))
}

fn widen_small_datetime(dt: SmallDateTime) -> crate::Result<DateTime> {
    if dt.seconds_fragments() >= MINUTES_PER_DAY {
        return Err(out_of_range("datetime"));
    }
    let ticks = u32::from(dt.seconds_fragments())
        .checked_mul(TICKS_PER_MINUTE)
        .ok_or_else(crate::num::overflow_for("datetime_seconds_fragments"))?;
    Ok(DateTime::new(i32::from(dt.days()), ticks))
}

/// A `smalldatetime` from days since 1900 and minutes that rounding may have
/// carried to midnight.
fn small_datetime(days: i64, minutes: u128) -> crate::Result<SmallDateTime> {
    let error = || out_of_range("smalldatetime");
    let minutes = u16::try_from(minutes).map_err(|_| error())?;
    let (days, minutes) = match minutes {
        MINUTES_PER_DAY => (days.checked_add(1).ok_or_else(error)?, 0),
        0..MINUTES_PER_DAY => (days, minutes),
        _ => return Err(error()),
    };
    Ok(SmallDateTime::new(
        u16::try_from(days).map_err(|_| error())?,
        minutes,
    ))
}

fn datetime_to_small(dt: DateTime) -> crate::Result<SmallDateTime> {
    if dt.seconds_fragments() >= TICKS_PER_DAY {
        return Err(out_of_range("smalldatetime"));
    }
    let minutes = divide_rounding(
        dt.seconds_fragments().into(),
        TICKS_PER_MINUTE.into(),
        "smalldatetime_minutes",
    )?;
    small_datetime(dt.days().into(), minutes)
}

/// Increments per day at `scale`.
#[cfg(feature = "tds73")]
fn increments_per_day(scale: u8) -> crate::Result<u64> {
    Time::source_units_per_second(scale)?
        .checked_mul(SECONDS_PER_DAY)
        .ok_or_else(crate::num::overflow_for("time_increments"))
}

/// Fails unless `time` is a time of day: a known scale, before midnight.
#[cfg(feature = "tds73")]
fn check_time_of_day(time: Time) -> crate::Result<()> {
    if time.increments() < increments_per_day(time.scale())? {
        Ok(())
    } else {
        Err(out_of_range("time"))
    }
}

/// `time` at the column's scale, and whether rounding carried it to midnight
/// of the next day.
#[cfg(feature = "tds73")]
fn round_time(time: Time, column_scale: usize) -> crate::Result<(Time, bool)> {
    check_time_of_day(time)?;
    let scale: u8 = convert(column_scale, "time_scale")?;
    // A nanosecond source is valid, but TDS metadata can only declare 0..=7.
    if scale > 7 {
        return Err(crate::Error::Protocol(
            format!("timen: invalid scale {scale}").into(),
        ));
    }
    let per_day = increments_per_day(scale)?;

    // increments / 10^from * 10^to, multiplying first: at most
    // 86_400 * 10^16, far inside u128.
    let increments = u128::from(time.increments())
        .checked_mul(Time::source_units_per_second(scale)?.into())
        .ok_or_else(crate::num::overflow_for("time_increments"))?;
    let increments = divide_rounding(
        increments,
        Time::source_units_per_second(time.scale())?.into(),
        "time_increments",
    )?;
    let increments: u64 = convert(increments, "time_increments")?;

    Ok(if increments == per_day {
        (Time::new(0, scale), true)
    } else {
        (Time::new(increments, scale), false)
    })
}

/// `time` for a `time` column of `column_scale` digits.
#[cfg(feature = "tds73")]
pub(super) fn time_at_column_scale(time: Time, column_scale: usize) -> crate::Result<Time> {
    match round_time(time, column_scale)? {
        (time, false) => Ok(time),
        // A time has no next day to carry into.
        (_, true) => Err(crate::Error::BulkInput(
            "time rounds up to midnight at the column's scale".into(),
        )),
    }
}

/// `dt` for a `datetime2` column of `column_scale` digits.
#[cfg(feature = "tds73")]
pub(super) fn datetime2_at_column_scale(
    dt: DateTime2,
    column_scale: usize,
) -> crate::Result<DateTime2> {
    let (time, next_day) = round_time(dt.time(), column_scale)?;
    let days = dt
        .date()
        .days()
        .checked_add(u32::from(next_day))
        .filter(|days| *days <= LAST_DAY)
        .ok_or_else(|| out_of_range("datetime2"))?;
    Ok(DateTime2::new(Date::new(days), time))
}

/// `dto` for a `datetimeoffset` column of `column_scale` digits.
#[cfg(feature = "tds73")]
pub(super) fn datetimeoffset_at_column_scale(
    dto: DateTimeOffset,
    column_scale: usize,
) -> crate::Result<DateTimeOffset> {
    let offset = dto.offset();
    if !(-840..=840).contains(&offset) {
        return Err(out_of_range("datetimeoffset"));
    }
    // BULK-9: a UTC instant can fit while its displayed date does not.
    check_local_date(dto.datetime2(), offset)?;
    let rounded = datetime2_at_column_scale(dto.datetime2(), column_scale)?;
    check_local_date(rounded, offset)?;
    Ok(DateTimeOffset::new(rounded, offset))
}

#[cfg(feature = "tds73")]
fn check_local_date(dt: DateTime2, offset: i16) -> crate::Result<()> {
    let per_second = Time::source_units_per_second(dt.time().scale())?;
    let seconds = dt
        .time()
        .increments()
        .checked_div(per_second)
        .and_then(|s| i64::try_from(s).ok())
        .and_then(|s| s.checked_add(i64::from(offset).checked_mul(60)?))
        .ok_or_else(|| out_of_range("datetimeoffset"))?;
    match dt.date().days() {
        0 if seconds < 0 => Err(out_of_range("datetimeoffset")),
        LAST_DAY if seconds >= 86_400 => Err(out_of_range("datetimeoffset")),
        _ => Ok(()),
    }
}

/// Days since 1900-01-01.
#[cfg(feature = "tds73")]
fn days_since_1900(date: Date) -> crate::Result<i64> {
    i64::from(date.days())
        .checked_sub(DAYS_FROM_YEAR_ONE_TO_1900)
        .ok_or_else(crate::num::overflow_for("datetime_days"))
}

/// How many `per_second`-ths of a second (or, with `seconds_per_unit`, longer
/// units) `time` is past midnight, rounded to nearest.
#[cfg(feature = "tds73")]
fn rounded_units(time: Time, per_second: u32, seconds_per_unit: u32) -> crate::Result<u128> {
    check_time_of_day(time)?;
    let scaled = u128::from(time.increments())
        .checked_mul(per_second.into())
        .ok_or_else(crate::num::overflow_for("time_increments"))?;
    let unit = u128::from(Time::source_units_per_second(time.scale())?)
        .checked_mul(seconds_per_unit.into())
        .ok_or_else(crate::num::overflow_for("time_increments"))?;
    divide_rounding(scaled, unit, "time_increments")
}

#[cfg(feature = "tds73")]
fn datetime2_to_datetime(dt: DateTime2) -> crate::Result<DateTime> {
    let year_one_days = i64::from(dt.date().days());
    if year_one_days < DAYS_FROM_YEAR_ONE_TO_1753 {
        return Err(crate::Error::Conversion(
            format!(
                "invalid datetime, expecting a date not earlier than 1753-01-01, but got a \
                 DateTime2 {year_one_days} days from 0001-01-01"
            )
            .into(),
        ));
    }

    let ticks: u32 = convert(
        rounded_units(dt.time(), TICKS_PER_SECOND, 1)?,
        "datetime_seconds_fragments",
    )?;
    let (carry, ticks) = if ticks == TICKS_PER_DAY {
        (1, 0)
    } else {
        (0, ticks)
    };
    let days = days_since_1900(dt.date())?
        .checked_add(carry)
        .and_then(|days| i32::try_from(days).ok())
        .filter(|days| *days <= LAST_DATETIME_DAY)
        .ok_or_else(|| out_of_range("datetime"))?;
    Ok(DateTime::new(days, ticks))
}

#[cfg(feature = "tds73")]
fn datetime2_to_small(dt: DateTime2) -> crate::Result<SmallDateTime> {
    small_datetime(
        days_since_1900(dt.date())?,
        rounded_units(dt.time(), 1, 60)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tds::codec::VarLenContext;
    use crate::Error;

    fn nullable(ty: VarLenType, len: usize) -> TypeInfo {
        TypeInfo::VarLenSized(VarLenContext::new(ty, len, None))
    }

    #[test]
    fn integers_convert_to_the_column_width_or_fail() {
        for len in [1, 2, 4, 8] {
            let value = ColumnData::Bit(Some(true));
            assert_eq!(
                value
                    .clone()
                    .into_column_type(&nullable(VarLenType::Intn, len))
                    .unwrap(),
                value
            );
        }
        for ty in [
            nullable(VarLenType::Intn, 8),
            TypeInfo::FixedLen(FixedLenType::Int8),
        ] {
            let got = ColumnData::I32(Some(-7)).into_column_type(&ty).unwrap();
            assert_eq!(got, ColumnData::I64(Some(-7)));
        }
        for ty in [
            nullable(VarLenType::Intn, 1),
            TypeInfo::FixedLen(FixedLenType::Int1),
        ] {
            let got = ColumnData::I64(Some(255)).into_column_type(&ty).unwrap();
            assert_eq!(got, ColumnData::U8(Some(255)));
            for n in [-1, 256] {
                assert_eq!(
                    ColumnData::I64(Some(n)).into_column_type(&ty).unwrap_err(),
                    Error::BulkInput("value out of range for a tinyint column".into())
                );
            }
        }
        // NULL keeps no width of its own; other types are left to the encoder.
        let int = nullable(VarLenType::Intn, 4);
        assert_eq!(
            ColumnData::U8(None).into_column_type(&int).unwrap(),
            ColumnData::I32(None)
        );
        assert_eq!(
            ColumnData::Bit(Some(true)).into_column_type(&int).unwrap(),
            ColumnData::Bit(Some(true))
        );
    }

    #[test]
    fn floats_convert_only_when_exact() {
        let real = nullable(VarLenType::Floatn, 4);
        let float = nullable(VarLenType::Floatn, 8);
        assert_eq!(
            ColumnData::F32(Some(-1.5))
                .into_column_type(&float)
                .unwrap(),
            ColumnData::F64(Some(-1.5))
        );
        assert_eq!(
            ColumnData::F64(Some(-1.5)).into_column_type(&real).unwrap(),
            ColumnData::F32(Some(-1.5))
        );
        for n in [0.1, f64::MAX, f64::MIN_POSITIVE, 16_777_217.0] {
            assert!(
                matches!(
                    ColumnData::F64(Some(n)).into_column_type(&real),
                    Err(Error::BulkInput(_))
                ),
                "{n}"
            );
        }
    }

    #[test]
    fn small_datetime_limits() {
        assert!(small_datetime(0, 1441).is_err());
        assert!(small_datetime(0, 65_536).is_err());
        let last = u16::MAX;
        assert_eq!(
            datetime_to_small(DateTime::new(last.into(), 0)).unwrap(),
            SmallDateTime::new(last, 0)
        );
        // Before 1900, after 2079-06-06, and rounding past the last day.
        for dt in [
            DateTime::new(-1, 0),
            DateTime::new(65_536, 0),
            DateTime::new(last.into(), TICKS_PER_DAY - 1),
            DateTime::new(0, TICKS_PER_DAY),
        ] {
            assert!(
                matches!(datetime_to_small(dt), Err(Error::BulkInput(_))),
                "{dt:?}"
            );
        }
        assert!(widen_small_datetime(SmallDateTime::new(0, MINUTES_PER_DAY)).is_err());
        assert_eq!(
            widen_small_datetime(SmallDateTime::new(1, MINUTES_PER_DAY - 1)).unwrap(),
            DateTime::new(1, TICKS_PER_DAY - TICKS_PER_MINUTE)
        );
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn time_rounds_half_up_and_checks_its_input() {
        assert_eq!(
            round_time(Time::new(15, 1), 3).unwrap(),
            (Time::new(1500, 3), false)
        );
        assert_eq!(
            round_time(Time::new(1549, 3), 1).unwrap(),
            (Time::new(15, 1), false)
        );
        assert_eq!(
            round_time(Time::new(1550, 3), 1).unwrap(),
            (Time::new(16, 1), false)
        );
        assert_eq!(
            round_time(Time::new(863_999, 1), 0).unwrap(),
            (Time::new(0, 0), true)
        );

        assert!(matches!(
            time_at_column_scale(Time::new(863_999, 1), 0),
            Err(Error::BulkInput(_))
        ));
        assert!(matches!(
            round_time(Time::new(86_400, 0), 0),
            Err(Error::BulkInput(_))
        ));
        assert!(matches!(
            round_time(Time::new(0, 8), 0),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            round_time(Time::new(0, 0), 8),
            Err(Error::Protocol(_))
        ));
        assert!(round_time(Time::new(0, 0), 256).is_err());
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn offset_bounds_apply_before_and_after_rounding() {
        let invalid = DateTime2::new(Date::new(0), Time::new(u64::MAX, 0));
        assert!(matches!(
            datetimeoffset_at_column_scale(DateTimeOffset::new(invalid, 0), 0),
            Err(Error::BulkInput(_))
        ));
        for (day, ticks, offset, ok) in [
            (0, 35999, -60, false),
            (0, 36000, -60, true),
            (LAST_DAY, 827994, 60, true),
            (LAST_DAY, 827995, 60, false),
            (1, 0, -841, false),
            (1, 0, 841, false),
            (1, 0, -840, true),
            (1, 0, 840, true),
        ] {
            let dto =
                DateTimeOffset::new(DateTime2::new(Date::new(day), Time::new(ticks, 1)), offset);
            let result = datetimeoffset_at_column_scale(dto, 0);
            if ok {
                assert_eq!(result.unwrap().offset(), offset);
            } else {
                assert_eq!(result, Err(out_of_range("datetimeoffset")));
            }
        }
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn a_carry_past_the_last_day_is_an_error() {
        let almost_midnight = Time::new(863_999_999_999, 7);
        let last = DateTime2::new(Date::new(LAST_DAY), almost_midnight);
        let before = DateTime2::new(Date::new(LAST_DAY - 1), almost_midnight);

        assert!(matches!(
            datetime2_at_column_scale(last, 0),
            Err(Error::BulkInput(_))
        ));
        assert_eq!(datetime2_at_column_scale(last, 7).unwrap(), last);
        assert_eq!(
            datetime2_at_column_scale(before, 0).unwrap(),
            DateTime2::new(Date::new(LAST_DAY), Time::new(0, 0))
        );
        assert!(matches!(
            datetime2_to_datetime(last),
            Err(Error::BulkInput(_))
        ));
        assert_eq!(
            datetime2_to_datetime(before).unwrap(),
            DateTime::new(LAST_DATETIME_DAY, 0)
        );
    }
}
