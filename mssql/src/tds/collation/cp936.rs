//! SQL Server code page 936. The web GBK decoder also accepts four-byte
//! GB18030 sequences, and some two-byte codes have since been reassigned.
//! Use GBK for the shared repertoire and keep the Windows assignments here.

use std::ops::RangeInclusive;

// Wire pairs (big-endian) and the corresponding private-use characters.
// Verified against SQL Server's conversion to nvarchar for every byte pair
// in tests/varchar_parameters.rs. 0x7f is never a trail byte.
const PRIVATE: &[(RangeInclusive<u16>, RangeInclusive<char>)] = &[
    (0xa2e3..=0xa2e3, '\u{e76c}'..='\u{e76c}'),
    (0xa3a0..=0xa3a0, '\u{e5e5}'..='\u{e5e5}'),
    (0xa6d9..=0xa6df, '\u{e78d}'..='\u{e793}'),
    (0xa6ec..=0xa6ed, '\u{e794}'..='\u{e795}'),
    (0xa6f3..=0xa6f3, '\u{e796}'..='\u{e796}'),
    (0xa8bc..=0xa8bc, '\u{e7c7}'..='\u{e7c7}'),
    (0xa8bf..=0xa8bf, '\u{e7c8}'..='\u{e7c8}'),
    (0xa989..=0xa995, '\u{e7e7}'..='\u{e7f3}'),
    (0xfe50..=0xfe7e, '\u{e815}'..='\u{e843}'),
    (0xfe80..=0xfea0, '\u{e844}'..='\u{e864}'),
];

pub(super) fn private_char(pair: [u8; 2]) -> Option<char> {
    if !matches!(pair[0], 0xa2 | 0xa3 | 0xa6 | 0xa8 | 0xa9 | 0xfe) {
        return None;
    }
    let code = u16::from_be_bytes(pair);
    let (codes, chars) = PRIVATE.iter().find(|(codes, _)| codes.contains(&code))?;
    codes
        .clone()
        .zip(chars.clone())
        .find_map(|(n, c)| (n == code).then_some(c))
}

pub(super) fn private_bytes(character: char) -> Option<[u8; 2]> {
    if !matches!(character, '\u{e5e5}'..='\u{e864}') {
        return None;
    }
    let (codes, chars) = PRIVATE
        .iter()
        .find(|(_, chars)| chars.contains(&character))?;
    codes
        .clone()
        .zip(chars.clone())
        .find_map(|(n, c)| (c == character).then_some(n.to_be_bytes()))
}
