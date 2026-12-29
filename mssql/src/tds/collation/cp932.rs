//! Windows CP932 includes four single-byte private-use characters and
//! 1,880 user-defined double-byte characters. Web Shift_JIS decodes the
//! latter but cannot encode them. Keep its normal path for ordinary text.

use super::CollationCodec;
use crate::{error::Error, num};

const SHIFT_JIS: CollationCodec = CollationCodec::BuiltIn(encoding_rs::SHIFT_JIS);
const SINGLES: [(u8, char); 4] = [
    (0xa0, '\u{f8f0}'),
    (0xfd, '\u{f8f1}'),
    (0xfe, '\u{f8f2}'),
    (0xff, '\u{f8f3}'),
];

pub(super) fn decode(bytes: &[u8], lossy: bool) -> crate::Result<String> {
    let mut input = bytes.iter().copied().enumerate().peekable();
    let mut result = String::new();
    let mut start = 0;
    while let Some((i, byte)) = input.next() {
        if byte.is_ascii() {
            continue;
        }
        if matches!(byte, 0x81..=0x9f | 0xe0..=0xfc) {
            // A0 can also be the second byte of a regular character.
            input.next_if(|(_, b)| matches!(b, 0x40..=0x7e | 0x80..=0xfc));
        } else if let Some(&(_, c)) = SINGLES.iter().find(|&&(b, _)| b == byte) {
            if start != i {
                let run = bytes
                    .get(start..i)
                    .ok_or_else(num::overflow_for("cp932_offset"))?;
                result.push_str(&SHIFT_JIS.decode_with(run, lossy)?);
            }
            result.push(c);
            start = i
                .checked_add(1)
                .ok_or_else(num::overflow_for("cp932_offset"))?;
        }
    }
    if start == 0 {
        return SHIFT_JIS.decode_with(bytes, lossy);
    }
    let tail = bytes
        .get(start..)
        .ok_or_else(num::overflow_for("cp932_offset"))?;
    result.push_str(&SHIFT_JIS.decode_with(tail, lossy)?);
    Ok(result)
}

// U+E000..U+E757 occupy ten rows of 188 codes, leads F0..F9 and
// trails 40..7E then 80..FC. The gap at 7F applies to every row.
fn user_defined(c: char) -> Option<[u8; 2]> {
    let offset = u32::from(c).checked_sub(0xe000)?;
    let row = u8::try_from(offset.checked_div(188)?).ok()?;
    let column = u8::try_from(offset.checked_rem(188)?).ok()?;
    let base = if column < 63 { 0x40 } else { 0x41 };
    Some([row.checked_add(0xf0)?, column.checked_add(base)?])
}

pub(super) fn encode(text: &str) -> crate::Result<Vec<u8>> {
    let mut result = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match c {
            // The web encoder silently substitutes 5C, 7E and 817C.
            '¥' | '‾' | '−' => {
                return Err(Error::Encoding(
                    format!("unrepresentable character: {c}").into(),
                ))
            }
            '\u{e000}'..='\u{e757}' | '\u{f8f0}'..='\u{f8f3}' => {
                if start != i {
                    result.extend(SHIFT_JIS.encode(text.get(start..i).ok_or(Error::Utf8)?)?);
                }
                if let Some(&(byte, _)) = SINGLES.iter().find(|&&(_, ch)| ch == c) {
                    result.push(byte);
                } else {
                    result.extend(user_defined(c).ok_or_else(num::overflow_for("cp932_pair"))?);
                }
                start = i
                    .checked_add(c.len_utf8())
                    .ok_or_else(num::overflow_for("cp932_offset"))?;
            }
            _ => (),
        }
    }
    if start == 0 {
        return SHIFT_JIS.encode(text);
    }
    if start != text.len() {
        result.extend(SHIFT_JIS.encode(text.get(start..).ok_or(Error::Utf8)?)?);
    }
    Ok(result)
}
