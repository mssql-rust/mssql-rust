//! Date and time handling.
//!
//! When using the `tds73` feature flag together with SQL Server 2008 or later,
//! the following `time` crate mappings to and from the database are available
//! (re-exported from the `time` submodule, enabled by the `time` feature):
//!
//! - `Time` -> `Time`
//! - `Date` -> `Date`
//! - `DateTime` -> `PrimitiveDateTime`
//! - `DateTime2` -> `PrimitiveDateTime`
//! - `SmallDateTime` -> `PrimitiveDateTime`
//! - `DateTimeOffset` -> `OffsetDateTime`
//!
//! With SQL Server 2005 and the `tds73` feature flag disabled, the mapping is
//! different:
//!
//! - `DateTime` -> `PrimitiveDateTime`
//! - `SmallDateTime` -> `PrimitiveDateTime`

#[cfg(feature = "jiff")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "jiff")))]
pub mod jiff;

// Named after the `time` crate it maps to/from, matching the `jiff`
// submodule above; not an accidental duplication of the parent module name.
#[allow(clippy::module_inception)]
#[cfg(feature = "time")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "time")))]
pub mod time;

#[cfg(any(feature = "jiff", feature = "time"))]
use crate::tds::codec::ColumnData;
use crate::{tds::codec::Encode, SqlReadBytes};
#[cfg(feature = "tds73")]
use byteorder::{ByteOrder, LittleEndian};
use bytes::{BufMut, BytesMut};
#[cfg(feature = "tds73")]
use futures_util::io::AsyncReadExt;

/// A presentation of `datetime` type in the server.
///
/// # Warning
///
/// It isn't recommended to use this type directly. For dealing with `datetime`,
/// use the `time` feature of this crate and its `PrimitiveDateTime` type.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "UncheckedDateTime")
)]
pub struct DateTime {
    days: i32,
    seconds_fragments: u32,
}

/// [`DateTime`] as deserialized, before its range is checked.
#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
#[serde(rename = "DateTime")]
struct UncheckedDateTime {
    days: i32,
    seconds_fragments: u32,
}

#[cfg(feature = "serde")]
impl TryFrom<UncheckedDateTime> for DateTime {
    type Error = crate::Error;

    fn try_from(unchecked: UncheckedDateTime) -> crate::Result<Self> {
        let UncheckedDateTime {
            days,
            seconds_fragments,
        } = unchecked;
        let value = Self::new(days, seconds_fragments);
        if !value.in_range() {
            return Err(crate::Error::Conversion("datetime out of range".into()));
        }
        Ok(value)
    }
}

impl DateTime {
    pub(crate) const FIRST_DAY: i32 = -53_690;
    pub(crate) const LAST_DAY: i32 = 2_958_463;

    /// 1753-01-01 through 9999-12-31, in days since 1900 and ticks of
    /// 1/300 second since midnight. Neither field may roll into another day.
    pub(crate) fn in_range(self) -> bool {
        (Self::FIRST_DAY..=Self::LAST_DAY).contains(&self.days)
            && self.seconds_fragments < 25_920_000
    }

    /// Construct a new `DateTime` instance.
    pub fn new(days: i32, seconds_fragments: u32) -> Self {
        Self {
            days,
            seconds_fragments,
        }
    }

    /// Days since 1st of January, 1900 (including the negative range until 1st
    /// of January, 1753).
    pub fn days(self) -> i32 {
        self.days
    }

    /// 1/300 of a second, so a value of 300 equals 1 second (since midnight).
    pub fn seconds_fragments(self) -> u32 {
        self.seconds_fragments
    }

    pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let days = src.read_i32_le().await?;
        let seconds_fragments = src.read_u32_le().await?;

        let value = Self::new(days, seconds_fragments);
        if !value.in_range() {
            return Err(crate::Error::Protocol("datetime out of range".into()));
        }
        Ok(value)
    }
}

impl Encode<BytesMut> for DateTime {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        dst.put_i32_le(self.days);
        dst.put_u32_le(self.seconds_fragments);

        Ok(())
    }
}

/// A presentation of `smalldatetime` type in the server.
///
/// # Warning
///
/// It isn't recommended to use this type directly. For dealing with
/// `smalldatetime`, use the `time` feature of this crate and its
/// `PrimitiveDateTime` type.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "UncheckedSmallDateTime")
)]
pub struct SmallDateTime {
    days: u16,
    seconds_fragments: u16,
}

/// [`SmallDateTime`] as deserialized, before its range is checked.
#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
#[serde(rename = "SmallDateTime")]
struct UncheckedSmallDateTime {
    days: u16,
    seconds_fragments: u16,
}

#[cfg(feature = "serde")]
impl TryFrom<UncheckedSmallDateTime> for SmallDateTime {
    type Error = crate::Error;

    fn try_from(unchecked: UncheckedSmallDateTime) -> crate::Result<Self> {
        let UncheckedSmallDateTime {
            days,
            seconds_fragments,
        } = unchecked;
        let value = Self::new(days, seconds_fragments);
        if !value.in_range() {
            return Err(crate::Error::Conversion(
                "smalldatetime out of range".into(),
            ));
        }
        Ok(value)
    }
}

impl SmallDateTime {
    /// Every u16 day is valid. The time is minutes since midnight.
    pub(crate) fn in_range(self) -> bool {
        self.seconds_fragments < 1_440
    }

    /// Construct a new `SmallDateTime` instance.
    pub fn new(days: u16, seconds_fragments: u16) -> Self {
        Self {
            days,
            seconds_fragments,
        }
    }
    /// Days since 1st of January, 1900.
    pub fn days(self) -> u16 {
        self.days
    }

    /// Minutes since midnight (0..1440; the field name is historical).
    pub fn seconds_fragments(self) -> u16 {
        self.seconds_fragments
    }

    pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let days = src.read_u16_le().await?;
        let seconds_fragments = src.read_u16_le().await?;

        let value = Self::new(days, seconds_fragments);
        if !value.in_range() {
            return Err(crate::Error::Protocol("smalldatetime out of range".into()));
        }
        Ok(value)
    }
}

impl Encode<BytesMut> for SmallDateTime {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        dst.put_u16_le(self.days);
        dst.put_u16_le(self.seconds_fragments);

        Ok(())
    }
}

/// A presentation of `date` type in the server.
///
/// # Warning
///
/// It isn't recommended to use this type directly. If you want to deal with
/// `date`, use the `time` feature of this crate and its `Date` type.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "UncheckedDate")
)]
#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
pub struct Date(u32);

/// [`Date`] as deserialized, before its range is checked.
#[cfg(all(feature = "serde", feature = "tds73"))]
#[derive(serde::Deserialize)]
#[serde(rename = "Date")]
struct UncheckedDate(u32);

#[cfg(all(feature = "serde", feature = "tds73"))]
impl TryFrom<UncheckedDate> for Date {
    type Error = crate::Error;

    fn try_from(unchecked: UncheckedDate) -> crate::Result<Self> {
        // Up to 9999-12-31, counted from 0001-01-01.
        if unchecked.0 > Self::LAST_DAY {
            return Err(crate::Error::Conversion("date out of range".into()));
        }
        Ok(Self(unchecked.0))
    }
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl Date {
    /// Last SQL date, 9999-12-31, in days since 0001-01-01.
    pub(crate) const LAST_DAY: u32 = 3_652_058;

    #[inline]
    /// Construct a raw `Date` from a day count since 0001-01-01.
    /// Encoding rejects dates after 9999-12-31 even if the count fits
    /// in the three-byte field.
    ///
    /// # Panics
    /// Panics if `days` does not fit in 24 bits.
    pub fn new(days: u32) -> Date {
        assert_eq!(days >> 24, 0);
        Date(days)
    }

    #[inline]
    /// The number of days from 1st of January, year 1.
    pub fn days(self) -> u32 {
        self.0
    }

    pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let mut bytes = [0u8; 4];
        src.read_exact(&mut bytes[..3]).await?;
        let days = LittleEndian::read_u32(&bytes);
        if days > Self::LAST_DAY {
            return Err(crate::Error::Protocol("date out of range".into()));
        }
        Ok(Self::new(days))
    }
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl Encode<BytesMut> for Date {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        let mut tmp = [0u8; 4];
        LittleEndian::write_u32(&mut tmp, self.days());
        assert_eq!(tmp[3], 0);
        dst.extend_from_slice(&tmp[0..3]);

        Ok(())
    }
}

/// SQL Server time of day. Wire scales are 0 through 7. Rust adapters
/// also use scale 9 for nanoseconds until the destination is known.
/// Sending a parameter without column metadata rounds it to scale 7.
///
/// # Warning
///
/// It isn't recommended to use this type directly. If you want to deal with
/// `time`, use the `time` feature of this crate and its `Time` type.
#[derive(Copy, Clone, Debug)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "UncheckedTime")
)]
#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
pub struct Time {
    increments: u64,
    scale: u8,
}

/// [`Time`] as deserialized, before its range is checked.
#[cfg(all(feature = "serde", feature = "tds73"))]
#[derive(serde::Deserialize)]
#[serde(rename = "Time")]
struct UncheckedTime {
    increments: u64,
    scale: u8,
}

#[cfg(all(feature = "serde", feature = "tds73"))]
impl TryFrom<UncheckedTime> for Time {
    type Error = crate::Error;

    fn try_from(unchecked: UncheckedTime) -> crate::Result<Self> {
        let UncheckedTime { increments, scale } = unchecked;
        let value = Self::new(increments, scale);
        if !matches!(value.in_range(), Ok(true)) {
            return Err(crate::Error::Conversion("time out of range".into()));
        }
        Ok(value)
    }
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl PartialEq for Time {
    fn eq(&self, t: &Time) -> bool {
        // Compare exactly, in integers, at the finer of the two scales. An
        // increment count that does not fit u128 at that scale is out of
        // range, so it is never equal.
        let scale = self.scale.max(t.scale);
        match (self.increments_at(scale), t.increments_at(scale)) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
    }
}

/// Minutes of a UTC offset given in seconds, for SQL Server `datetimeoffset`.
///
/// SQL Server represents offsets in whole minutes within `-14:00..=+14:00`
/// (`-840..=840` minutes). A sub-minute offset or an offset outside `+-14:00`
/// is rejected with `Error::Conversion` rather than truncated (RCA-IN-2).
#[cfg(all(feature = "tds73", any(feature = "jiff", feature = "time")))]
pub(crate) fn try_offset_minutes(seconds: i32) -> crate::Result<i16> {
    if seconds.checked_rem(60) != Some(0) {
        return Err(crate::Error::Conversion(
            "UTC offset for SQL Server datetimeoffset must be a whole number of minutes".into(),
        ));
    }
    seconds
        .checked_div(60)
        .and_then(|minutes| i16::try_from(minutes).ok())
        .filter(|minutes| (-840..=840).contains(minutes))
        .ok_or(crate::Error::Conversion(
            "UTC offset out of range for SQL Server datetimeoffset (-14:00..=+14:00)".into(),
        ))
}

/// A day count since 0001-01-01 within SQL Server's calendar range.
#[cfg(all(feature = "tds73", any(feature = "jiff", feature = "time")))]
pub(crate) fn try_date_from_days(days: i64) -> crate::Result<Date> {
    match u32::try_from(days) {
        Ok(days) if days <= Date::LAST_DAY => Ok(Date::new(days)),
        _ => Err(crate::Error::Conversion(
            "date out of range for SQL Server date (0001-01-01..9999-12-31)".into(),
        )),
    }
}

/// Turns the result of a fallible `ToSql`/`IntoSql` conversion into a
/// [`ColumnData`]: the value in `ctor` on success, [`ColumnData::Invalid`]
/// carrying the error message on failure. `ToSql` cannot return an error, and
/// a value must never be clamped or substituted, so the failure travels in the
/// parameter and is rejected before anything is sent.
#[cfg(any(feature = "jiff", feature = "time"))]
pub(crate) fn fallible<'a, T>(
    ctor: fn(Option<T>) -> ColumnData<'a>,
) -> impl Fn(Option<crate::Result<T>>) -> ColumnData<'a> {
    move |value| match value {
        None => ctor(None),
        Some(Ok(value)) => ctor(Some(value)),
        Some(Err(error)) => ColumnData::invalid(error),
    }
}

/// Nanoseconds since midnight from the clock fields of a time of day. Total:
/// the fields are bounded (hour < 24, minute and second < 60, nanosecond <
/// 10^9), so the sum is below 86 400 * 10^9, far inside u64.
#[cfg(feature = "time")]
#[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
pub(crate) fn nanos_of_day(hour: u8, minute: u8, second: u8, nanosecond: u32) -> u64 {
    u64::from(hour) * 3_600_000_000_000
        + u64::from(minute) * 60_000_000_000
        + u64::from(second) * 1_000_000_000
        + u64::from(nanosecond)
}

/// A legacy `datetime` day count (days since 1900-01-01) after range
/// checking: SQL Server's `datetime` spans 1753-01-01 (-53 690) to 9999-12-31
/// (2 958 463).
#[cfg(all(not(feature = "tds73"), any(feature = "jiff", feature = "time")))]
pub(crate) fn try_legacy_days(days: i64) -> crate::Result<i32> {
    match i32::try_from(days) {
        Ok(days) if (DateTime::FIRST_DAY..=DateTime::LAST_DAY).contains(&days) => Ok(days),
        _ => Err(crate::Error::Conversion(
            "date out of range for SQL Server datetime (1753-01-01..9999-12-31)".into(),
        )),
    }
}

/// Encodes a legacy `datetime` (days since 1900-01-01 and 1/300-second ticks
/// since midnight), rounding nanoseconds to the nearest 1/300-second tick
/// (half-up).
///
/// A time in the final half-tick of the day (e.g. `23:59:59.999`) rounds to
/// `86_400 * 300` ticks, carrying one day into `days_since_1900` with `0`
/// ticks — matching SQL Server's own `CAST(... AS datetime)`. Carrying past
/// `9999-12-31` fails [`try_legacy_days`] with `Error::Conversion`.
#[cfg(all(not(feature = "tds73"), any(feature = "jiff", feature = "time")))]
pub(crate) fn try_legacy_datetime(
    days_since_1900: i64,
    nanos_since_midnight: u64,
) -> crate::Result<DateTime> {
    const NANOS_PER_SEC: u64 = 1_000_000_000;
    const HALF_NANOS_PER_SEC: u64 = 500_000_000;
    const NANOS_PER_DAY: u64 = 86_400 * NANOS_PER_SEC;
    const TICKS_PER_DAY: u64 = 86_400 * 300;

    if nanos_since_midnight >= NANOS_PER_DAY {
        return Err(crate::Error::Conversion(
            "time of day out of range for SQL Server datetime".into(),
        ));
    }
    let rounded_ticks = nanos_since_midnight
        .checked_mul(300)
        .and_then(|scaled| scaled.checked_add(HALF_NANOS_PER_SEC))
        .and_then(|scaled| scaled.checked_div(NANOS_PER_SEC))
        .ok_or_else(crate::num::overflow_for("datetime_fragments"))?;

    let (days, fragments) = if rounded_ticks == TICKS_PER_DAY {
        let next_day = days_since_1900
            .checked_add(1)
            .ok_or_else(crate::num::overflow_for("datetime_days"))?;
        (next_day, 0u32)
    } else {
        let fragments =
            u32::try_from(rounded_ticks).map_err(|_| crate::num::overflow("datetime_fragments"))?;
        (days_since_1900, fragments)
    };

    Ok(DateTime::new(try_legacy_days(days)?, fragments))
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl Time {
    /// `increments` re-expressed at `scale` (which must be at least this
    /// time's own scale), or `None` if that does not fit.
    fn increments_at(&self, scale: u8) -> Option<u128> {
        let factor = 10u128.checked_pow(u32::from(scale.checked_sub(self.scale)?))?;
        u128::from(self.increments).checked_mul(factor)
    }

    /// Nanoseconds since midnight: `increments` of 10^-`scale` second.
    /// A scale above 9 or an overflowing count is out of range.
    #[cfg(any(feature = "jiff", feature = "time"))]
    pub(crate) fn nanoseconds(self) -> crate::Result<u64> {
        9u8.checked_sub(self.scale)
            .and_then(|digits| 10u64.checked_pow(u32::from(digits)))
            .and_then(|factor| self.increments.checked_mul(factor))
            .ok_or_else(crate::num::overflow_for("time_increments"))
    }

    /// Preserve sub-tick precision until a bulk column, TVP or RPC selects
    /// its scale. Keep the existing representation for exact 100 ns ticks.
    #[cfg(any(feature = "time", feature = "jiff"))]
    pub(crate) fn from_nanoseconds(ns: u64) -> Self {
        if ns.is_multiple_of(100) {
            Self::new(ns / 100, 7)
        } else {
            Self::new(ns, 9)
        }
    }

    /// Exact count of 10^-scale seconds in a day. Invalid scales and
    /// overflow are errors. Midnight belongs to the next day.
    pub(crate) fn increments_per_day(scale: u8) -> crate::Result<u64> {
        Self::source_units_per_second(scale)?
            .checked_mul(86_400)
            .ok_or_else(crate::num::overflow_for("time_increments"))
    }

    pub(crate) fn in_range(self) -> crate::Result<bool> {
        Ok(self.increments < Self::increments_per_day(self.scale)?)
    }

    pub(crate) fn source_units_per_second(scale: u8) -> crate::Result<u64> {
        match scale {
            9 => Ok(1_000_000_000),
            0..=7 => Ok(10u64.pow(u32::from(scale))), // RCA-EXC-2: at most 10^7.
            _ => Err(crate::Error::Protocol(
                format!("timen: invalid scale {scale}").into(),
            )),
        }
    }

    /// Construct a new `Time`
    pub fn new(increments: u64, scale: u8) -> Self {
        Self { increments, scale }
    }

    #[inline]
    /// Number of 10^-n second increments since midnight, where `n` is defined
    /// in [`scale`].
    ///
    /// [`scale`]: #method.scale
    pub fn increments(self) -> u64 {
        self.increments
    }

    #[inline]
    /// The accuracy of the increments.
    pub fn scale(self) -> u8 {
        self.scale
    }

    #[inline]
    /// Length of the field in number of bytes.
    pub(crate) fn len(self) -> crate::Result<u8> {
        Ok(match self.scale {
            0..=2 => 3,
            3..=4 => 4,
            5..=7 => 5,
            _ => {
                return Err(crate::Error::Protocol(
                    format!("timen: invalid scale {}", self.scale).into(),
                ))
            }
        })
    }

    pub(crate) async fn decode<R>(src: &mut R, n: usize, rlen: usize) -> crate::Result<Time>
    where
        R: SqlReadBytes + Unpin,
    {
        let val = match (n, rlen) {
            (0..=2, 3) => {
                let hi = u64::from(src.read_u16_le().await?);
                let lo = u64::from(src.read_u8().await?);

                hi | lo << 16
            }
            (3..=4, 4) => u64::from(src.read_u32_le().await?),
            (5..=7, 5) => {
                let hi = u64::from(src.read_u32_le().await?);
                let lo = u64::from(src.read_u8().await?);

                hi | lo << 32
            }
            _ => {
                return Err(crate::Error::Protocol(
                    format!("timen: invalid length {}", n).into(),
                ))
            }
        };

        let time = Time {
            increments: val,
            scale: crate::num::convert_wire(n, "time_scale")?,
        };
        if !time.in_range()? {
            return Err(crate::Error::Protocol("time out of range".into()));
        }
        Ok(time)
    }
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl Encode<BytesMut> for Time {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        // The increments are written little-endian in the 3, 4 or 5 bytes
        // the scale calls for (a bit-field encoding, RCA-BIT-2); any set bit
        // above that width means the value does not fit its wire field.
        let [b0, b1, b2, b3, b4, b5, b6, b7] = self.increments.to_le_bytes();
        let too_wide = |high: &[u8]| high.iter().any(|byte| *byte != 0);
        let out_of_range = || crate::num::overflow("time_increments");
        match self.len()? {
            3 => {
                if too_wide(&[b3, b4, b5, b6, b7]) {
                    return Err(out_of_range());
                }
                dst.put_slice(&[b0, b1, b2]);
            }
            4 => {
                if too_wide(&[b4, b5, b6, b7]) {
                    return Err(out_of_range());
                }
                dst.put_slice(&[b0, b1, b2, b3]);
            }
            5 => {
                if too_wide(&[b5, b6, b7]) {
                    return Err(out_of_range());
                }
                dst.put_slice(&[b0, b1, b2, b3, b4]);
            }
            other => {
                return Err(crate::Error::Protocol(
                    format!("timen: invalid encoded length {other}").into(),
                ))
            }
        }

        Ok(())
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
/// A presentation of `datetime2` type in the server.
///
/// # Warning
///
/// It isn't recommended to use this type directly. For dealing with
/// `datetime2`, use the `time` feature of this crate and its `PrimitiveDateTime`
/// type.
pub struct DateTime2 {
    date: Date,
    time: Time,
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl DateTime2 {
    /// Construct a new `DateTime2` from the date and time components.
    pub fn new(date: Date, time: Time) -> Self {
        Self { date, time }
    }

    /// The date component.
    pub fn date(self) -> Date {
        self.date
    }

    /// The time component.
    pub fn time(self) -> Time {
        self.time
    }

    pub(crate) async fn decode<R>(src: &mut R, n: usize, rlen: usize) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let time = Time::decode(src, n, rlen).await?;

        let date = Date::decode(src).await?;

        Ok(Self::new(date, time))
    }
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl Encode<BytesMut> for DateTime2 {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        self.time.encode(dst)?;

        let mut tmp = [0u8; 4];
        LittleEndian::write_u32(&mut tmp, self.date.days());
        assert_eq!(tmp[3], 0);
        dst.extend_from_slice(&tmp[0..3]);

        Ok(())
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "UncheckedDateTimeOffset")
)]
#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
/// A presentation of `datetimeoffset` type in the server.
///
/// # Warning
///
/// It isn't recommended to use this type directly. For dealing with
/// `datetimeoffset`, use the `time` feature of this crate and its `OffsetDateTime`
/// type with the correct timezone.
pub struct DateTimeOffset {
    datetime2: DateTime2,
    offset: i16,
}

/// [`DateTimeOffset`] as deserialized, before its range is checked.
#[cfg(all(feature = "serde", feature = "tds73"))]
#[derive(serde::Deserialize)]
#[serde(rename = "DateTimeOffset")]
struct UncheckedDateTimeOffset {
    datetime2: DateTime2,
    offset: i16,
}

#[cfg(all(feature = "serde", feature = "tds73"))]
impl TryFrom<UncheckedDateTimeOffset> for DateTimeOffset {
    type Error = crate::Error;

    fn try_from(unchecked: UncheckedDateTimeOffset) -> crate::Result<Self> {
        let UncheckedDateTimeOffset { datetime2, offset } = unchecked;
        Self::new(datetime2, offset).checked()
    }
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl DateTimeOffset {
    /// Construct a new `DateTimeOffset` from a `datetime2`, offset marking
    /// number of minutes from UTC.
    pub fn new(datetime2: DateTime2, offset: i16) -> Self {
        Self { datetime2, offset }
    }

    /// SQL Server checks the date in both UTC and local time. Offsets
    /// have whole-minute precision, so whole seconds suffice at midnight.
    pub(crate) fn checked(self) -> crate::Result<Self> {
        let invalid = || crate::Error::Conversion("datetimeoffset out of range".into());
        let time = self.datetime2.time();
        let day = self.datetime2.date().days();
        let units = Time::source_units_per_second(time.scale())?;
        let utc = time
            .increments()
            .checked_div(units)
            .and_then(|s| i64::try_from(s).ok())
            .ok_or_else(invalid)?;
        let local = i64::from(self.offset)
            .checked_mul(60)
            .and_then(|offset| utc.checked_add(offset))
            .ok_or_else(invalid)?;
        if !(-840..=840).contains(&self.offset)
            || day > Date::LAST_DAY
            || utc >= 86_400
            || (day == 0 && local < 0)
            || (day == Date::LAST_DAY && local >= 86_400)
        {
            return Err(invalid());
        }
        Ok(self)
    }

    /// The date and time part.
    pub fn datetime2(self) -> DateTime2 {
        self.datetime2
    }

    /// Number of minutes from UTC.
    pub fn offset(self) -> i16 {
        self.offset
    }

    pub(crate) async fn decode<R>(src: &mut R, n: usize, rlen: u8) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let datetime2 = DateTime2::decode(src, n, usize::from(rlen)).await?;
        let offset = src.read_i16_le().await?;

        Self::new(datetime2, offset)
            .checked()
            .map_err(|_| crate::Error::Protocol("datetimeoffset out of range".into()))
    }
}

#[cfg(feature = "tds73")]
#[cfg_attr(all(docsrs, feature = "docs"), doc(cfg(feature = "tds73")))]
impl Encode<BytesMut> for DateTimeOffset {
    fn encode(self, dst: &mut BytesMut) -> crate::Result<()> {
        self.datetime2.encode(dst)?;
        dst.put_i16_le(self.offset);

        Ok(())
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    #[cfg(feature = "tds73")]
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;
    #[cfg(feature = "tds73")]
    use bytes::BytesMut;

    #[cfg(feature = "tds73")]
    #[test]
    fn time_equality_is_exact_across_scales() {
        assert_eq!(Time::new(5, 1), Time::new(50, 2));
        assert_eq!(Time::new(0, 0), Time::new(0, 7));
        assert_ne!(Time::new(5, 1), Time::new(51, 2));
        // 2^53 + 1 increments is not representable as an f64; exact integer
        // comparison still tells them apart.
        assert_ne!(Time::new((1 << 53) + 1, 7), Time::new(1 << 53, 7));
        // An increment count that overflows at the common scale is unequal.
        assert_ne!(Time::new(u64::MAX, 0), Time::new(u64::MAX, 255));
    }

    #[cfg(all(feature = "tds73", any(feature = "jiff", feature = "time")))]
    #[test]
    fn time_nanoseconds_scales_and_rejects_overflow() {
        assert_eq!(Time::new(1, 7).nanoseconds().unwrap(), 100);
        assert_eq!(Time::new(1, 9).nanoseconds().unwrap(), 1);
        assert_eq!(Time::new(1, 0).nanoseconds().unwrap(), 1_000_000_000);
        let overflow = crate::Error::Conversion("time_increments: arithmetic overflow".into());
        assert_eq!(Time::new(1, 10).nanoseconds().unwrap_err(), overflow);
        assert_eq!(Time::new(u64::MAX, 0).nanoseconds().unwrap_err(), overflow);
    }

    #[cfg(feature = "tds73")]
    #[test]
    fn time_encode_is_little_endian_and_rejects_values_wider_than_the_field() {
        let mut buf = BytesMut::new();
        Time::new(0x56_1234, 2).encode(&mut buf).unwrap();
        assert_eq!(&buf[..], &[0x34, 0x12, 0x56]);

        let mut buf = BytesMut::new();
        Time::new(0xDEAD_BEEF, 4).encode(&mut buf).unwrap();
        assert_eq!(&buf[..], &[0xEF, 0xBE, 0xAD, 0xDE]);

        let mut buf = BytesMut::new();
        Time::new(0x12_3456_789A, 7).encode(&mut buf).unwrap();
        assert_eq!(&buf[..], &[0x9A, 0x78, 0x56, 0x34, 0x12]);

        let overflow = crate::Error::Conversion("time_increments: arithmetic overflow".into());
        assert_eq!(
            Time::new(1 << 24, 2)
                .encode(&mut BytesMut::new())
                .unwrap_err(),
            overflow
        );
        assert_eq!(
            Time::new(1 << 32, 4)
                .encode(&mut BytesMut::new())
                .unwrap_err(),
            overflow
        );
        assert_eq!(
            Time::new(1 << 40, 7)
                .encode(&mut BytesMut::new())
                .unwrap_err(),
            overflow
        );
    }

    #[cfg(all(feature = "tds73", any(feature = "jiff", feature = "time")))]
    #[test]
    fn try_date_from_days_accepts_the_sql_range() {
        assert_eq!(try_date_from_days(0).unwrap().days(), 0);
        assert_eq!(try_date_from_days(3_652_058).unwrap().days(), 3_652_058);
    }

    #[cfg(all(feature = "tds73", any(feature = "jiff", feature = "time")))]
    #[test]
    fn try_date_from_days_rejects_dates_outside_the_sql_range() {
        for days in [-1, i64::MIN, 3_652_059, (1 << 24) - 1, 1 << 24, i64::MAX] {
            let err = try_date_from_days(days).unwrap_err();
            assert!(
                matches!(&err, crate::Error::Conversion(m) if m.contains("0001-01-01..9999-12-31")),
                "{days}: {err:?}"
            );
        }
    }

    #[cfg(all(not(feature = "tds73"), any(feature = "jiff", feature = "time")))]
    #[test]
    fn try_legacy_days_enforces_the_datetime_range() {
        assert_eq!(try_legacy_days(-53_690).unwrap(), -53_690);
        assert_eq!(try_legacy_days(2_958_463).unwrap(), 2_958_463);
        assert!(try_legacy_days(-53_691).is_err());
        assert!(try_legacy_days(2_958_464).is_err());
        assert!(try_legacy_days(i64::MAX).is_err());
    }

    #[cfg(feature = "time")]
    #[test]
    fn nanos_of_day_is_total_over_the_clock_range() {
        assert_eq!(nanos_of_day(0, 0, 0, 0), 0);
        assert_eq!(
            nanos_of_day(23, 59, 59, 999_999_999),
            86_400 * 1_000_000_000 - 1
        );
    }

    #[cfg(all(feature = "tds73", any(feature = "jiff", feature = "time")))]
    #[test]
    fn try_offset_minutes_validates_whole_minutes_and_sql_range() {
        assert_eq!(try_offset_minutes(0).unwrap(), 0);
        assert_eq!(try_offset_minutes(3600).unwrap(), 60);
        assert_eq!(try_offset_minutes(-50_400).unwrap(), -840);
        assert_eq!(try_offset_minutes(50_400).unwrap(), 840);
        assert!(try_offset_minutes(3_630).is_err());
        assert!(try_offset_minutes(-3_630).is_err());
        assert!(try_offset_minutes(-50_460).is_err());
        assert!(try_offset_minutes(50_460).is_err());
        assert!(try_offset_minutes(-93_599).is_err());
        assert!(try_offset_minutes(93_599).is_err());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn last_minute_of_smalldatetime_round_trips() {
        let last = SmallDateTime::new(u16::MAX, 1439);
        let encoded = serde_json::to_string(&last).unwrap();
        assert_eq!(
            serde_json::from_str::<SmallDateTime>(&encoded).unwrap(),
            last
        );
    }

    #[test]
    fn legacy_and_offset_accessors_return_constructor_values() {
        let datetime = DateTime::new(-1, 300);
        assert_eq!(datetime.days(), -1);
        assert_eq!(datetime.seconds_fragments(), 300);

        let small = SmallDateTime::new(2, 60);
        assert_eq!(small.days(), 2);
        assert_eq!(small.seconds_fragments(), 60);

        #[cfg(feature = "tds73")]
        {
            let dto = DateTimeOffset::new(DateTime2::new(Date::new(3), Time::new(4, 0)), -60);
            assert_eq!(dto.offset(), -60);
            assert_eq!(dto.datetime2().date().days(), 3);
        }
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn offset_decode_checks_utc_and_local_dates() {
        for (day, secs, offset, valid) in [
            (0u32, 3599u32, -60i16, false),
            (0, 3600, -60, true),
            (3_652_058, 82799, 60, true),
            (3_652_058, 82800, 60, false),
            (3_652_059, 0, 0, false),
            (1, 86400, 0, false),
            (1, 0, 841, false),
        ] {
            let mut buf = BytesMut::new();
            buf.extend_from_slice(&secs.to_le_bytes()[..3]);
            buf.extend_from_slice(&day.to_le_bytes()[..3]);
            buf.extend_from_slice(&offset.to_le_bytes());
            let result = DateTimeOffset::decode(&mut buf.into_sql_read_bytes(), 0, 3).await;
            assert_eq!(result.is_ok(), valid);
        }
    }

    #[cfg(feature = "tds73")]
    #[tokio::test]
    async fn time_decode_covers_three_byte_shape_and_invalid_lengths() {
        let mut reader = BytesMut::from(&[0x34, 0x12, 0x56][..]).into_sql_read_bytes();
        let time = Time::decode(&mut reader, 2, 3).await.unwrap();
        assert_eq!(time.increments(), 0x56_1234);
        assert_eq!(time.scale(), 2);

        let mut reader = BytesMut::new().into_sql_read_bytes();
        assert!(matches!(
            Time::decode(&mut reader, 2, 4).await,
            Err(crate::Error::Protocol(_))
        ));
        assert!(matches!(
            Time::new(0, 8).len(),
            Err(crate::Error::Protocol(_))
        ));
    }
}

#[cfg(all(test, any(feature = "jiff", feature = "time")))]
mod fallible_tests {
    use super::*;
    use crate::ColumnData;

    #[test]
    fn fallible_maps_null_value_and_error_to_the_matching_column_data() {
        let ctor = fallible(ColumnData::I32);
        assert_eq!(ctor(None), ColumnData::I32(None));
        assert_eq!(ctor(Some(Ok(7))), ColumnData::I32(Some(7)));
        let invalid = ctor(Some(Err(crate::Error::Conversion("too early".into()))));
        match invalid {
            ColumnData::Invalid(message) => assert!(message.contains("too early"), "{message}"),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }
}
