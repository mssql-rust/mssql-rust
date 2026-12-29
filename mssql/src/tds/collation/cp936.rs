//! SQL Server code page 936. The web GBK decoder also accepts four-byte
//! GB18030 sequences, and some two-byte codes have since been reassigned.
//! Use GBK for the shared repertoire and keep the Windows assignments here.

use crate::error::Error;
use encoding_rs::{DecoderResult, EncoderResult, GBK};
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

fn private_char(pair: [u8; 2]) -> Option<char> {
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

fn private_bytes(character: char) -> Option<[u8; 2]> {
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

pub(super) fn decode(bytes: &[u8], lossy: bool) -> crate::Result<String> {
    let mut result = String::with_capacity(bytes.len());
    let mut decoder = GBK.new_decoder_without_bom_handling();
    let mut input = bytes.iter().copied().peekable();
    while let Some(lead) = input.next() {
        match lead {
            0..=0x7f => result.push(char::from(lead)),
            0x80 => result.push('€'),
            0xff => result.push('\u{f8f5}'),
            _ => {
                let Some(trail) = input.next_if(|b| matches!(b, 0x40..=0x7e | 0x80..=0xfe)) else {
                    if lossy {
                        result.push(char::REPLACEMENT_CHARACTER);
                        continue;
                    }
                    return Err(Error::Encoding("invalid CP936 sequence".into()));
                };
                let pair = [lead, trail];
                if let Some(c) = private_char(pair) {
                    result.push(c);
                } else {
                    // Every valid CP936 pair produces one BMP character.
                    // Use fixed scratch space so the decoder never has to
                    // initialise the remaining capacity of a large string.
                    let mut units = [0; 2];
                    if !matches!(
                        decoder.decode_to_utf16_without_replacement(&pair, &mut units, false),
                        (DecoderResult::InputEmpty, 2, 1)
                    ) {
                        return Err(Error::Encoding("invalid CP936 pair".into()));
                    }
                    result.push(char::from_u32(u32::from(units[0])).ok_or(Error::Utf16)?);
                }
            }
        }
    }
    Ok(result)
}

pub(super) fn encode(text: &str) -> Result<Vec<u8>, char> {
    let mut result = Vec::with_capacity(text.len());
    let mut encoder = GBK.new_encoder();
    for c in text.chars() {
        if let Ok(ascii @ 0..=0x7f) = u8::try_from(c) {
            result.push(ascii);
        } else if c == '\u{f8f5}' {
            result.push(0xff);
        } else if let Some(pair) = private_bytes(c) {
            result.extend_from_slice(&pair);
        } else {
            let mut encoded = [0; 4];
            let (status, _, written) = encoder.encode_from_utf8_without_replacement(
                c.encode_utf8(&mut [0; 4]),
                &mut encoded,
                false,
            );
            // Reject a newer GBK character if SQL Server would read its
            // bytes back as a different private-use character.
            match (status, written) {
                (EncoderResult::InputEmpty, 1) => result.push(encoded[0]),
                (EncoderResult::InputEmpty, 2)
                    if private_char([encoded[0], encoded[1]]).is_none() =>
                {
                    result.extend_from_slice(&[encoded[0], encoded[1]]);
                }
                _ => return Err(c),
            }
        }
    }
    Ok(result)
}
