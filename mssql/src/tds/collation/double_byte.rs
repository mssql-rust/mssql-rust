//! Windows double-byte code pages with standalone bytes 80 and FF.
//! Use encoding_rs for the shared repertoire and keep the SQL Server
//! assignments on both sides of each conversion.

use super::{cp936, cp950};
use crate::error::Error;
use encoding_rs::{DecoderResult, EncoderResult, Encoding, BIG5, EUC_KR, GBK};

#[derive(Clone, Copy)]
pub(crate) enum CodePage {
    Cp936,
    Cp949,
    Cp950,
}

impl CodePage {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Cp936 => "CP936",
            Self::Cp949 => "CP949",
            Self::Cp950 => "CP950",
        }
    }

    fn base(self) -> &'static Encoding {
        match self {
            Self::Cp936 => GBK,
            Self::Cp949 => EUC_KR,
            Self::Cp950 => BIG5,
        }
    }

    fn singles(self) -> (char, char) {
        match self {
            Self::Cp936 => ('€', '\u{f8f5}'),
            Self::Cp949 => ('\u{80}', '\u{f8f7}'),
            Self::Cp950 => ('\u{80}', '\u{f8f8}'),
        }
    }

    fn valid_trail(self, byte: u8) -> bool {
        match self {
            Self::Cp936 => matches!(byte, 0x40..=0x7e | 0x80..=0xfe),
            Self::Cp949 => matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | 0x81..=0xfe),
            Self::Cp950 => matches!(byte, 0x40..=0x7e | 0xa1..=0xfe),
        }
    }

    fn windows_char(self, pair: [u8; 2]) -> Option<char> {
        match self {
            Self::Cp936 => cp936::private_char(pair),
            Self::Cp950 => cp950::windows_char(pair),
            // CP949 assigns two rows of 94 characters to user-defined text.
            Self::Cp949 => {
                let base: u32 = match pair {
                    [0xc9, 0xa1..=0xfe] => 0xe000,
                    [0xfe, 0xa1..=0xfe] => 0xe05e,
                    _ => return None,
                };
                char::from_u32(base.checked_add(u32::from(pair[1].checked_sub(0xa1)?))?)
            }
        }
    }

    fn windows_bytes(self, c: char) -> Option<[u8; 2]> {
        match self {
            Self::Cp936 => cp936::private_bytes(c),
            Self::Cp950 => cp950::windows_bytes(c),
            Self::Cp949 => {
                let (lead, base) = match c {
                    '\u{e000}'..='\u{e05d}' => (0xc9, 0xe000),
                    '\u{e05e}'..='\u{e0bb}' => (0xfe, 0xe05e),
                    _ => return None,
                };
                let offset = u8::try_from(u32::from(c).checked_sub(base)?).ok()?;
                Some([lead, offset.checked_add(0xa1)?])
            }
        }
    }

    fn unassigned(self, pair: [u8; 2]) -> bool {
        matches!(self, Self::Cp950) && cp950::unassigned(pair)
    }

    pub(super) fn decode(self, bytes: &[u8], lossy: bool) -> crate::Result<String> {
        let (single_80, single_ff) = self.singles();
        let mut result = String::with_capacity(bytes.len());
        let mut decoder = self.base().new_decoder_without_bom_handling();
        let mut input = bytes.iter().copied().peekable();
        while let Some(lead) = input.next() {
            match lead {
                0..=0x7f => result.push(char::from(lead)),
                0x80 => result.push(single_80),
                0xff => result.push(single_ff),
                _ => {
                    let trail = input.peek().copied().filter(|&b| self.valid_trail(b));
                    let decoded = trail.and_then(|b| {
                        let pair = [lead, b];
                        if self.unassigned(pair) {
                            return None;
                        }
                        self.windows_char(pair).or_else(|| {
                            // Each assigned pair represents one BMP character.
                            let mut units = [0; 2];
                            match decoder
                                .decode_to_utf16_without_replacement(&pair, &mut units, false)
                            {
                                (DecoderResult::InputEmpty, 2, 1) => {
                                    char::from_u32(u32::from(units[0]))
                                }
                                _ => None,
                            }
                        })
                    });
                    if let Some(c) = decoded {
                        input.next();
                        result.push(c);
                    } else if lossy {
                        // Preserve ASCII after a bad lead, and reprocess
                        // bytes outside the trail range as new characters.
                        if trail.is_some_and(|b| !b.is_ascii()) {
                            input.next();
                        }
                        result.push(char::REPLACEMENT_CHARACTER);
                    } else {
                        return Err(Error::Encoding(
                            format!("invalid {} sequence", self.name()).into(),
                        ));
                    }
                }
            }
        }
        Ok(result)
    }

    pub(super) fn encode(self, text: &str) -> Result<Vec<u8>, char> {
        let (single_80, single_ff) = self.singles();
        let mut result = Vec::with_capacity(text.len());
        let mut encoder = self.base().new_encoder();
        for c in text.chars() {
            if let Ok(ascii @ 0..=0x7f) = u8::try_from(c) {
                result.push(ascii);
            } else if c == single_80 {
                result.push(0x80);
            } else if c == single_ff {
                result.push(0xff);
            } else if let Some(pair) = self.windows_bytes(c) {
                result.extend_from_slice(&pair);
            } else {
                let mut encoded = [0; 4];
                let (status, _, written) = encoder.encode_from_utf8_without_replacement(
                    c.encode_utf8(&mut [0; 4]),
                    &mut encoded,
                    false,
                );
                let pair = [encoded[0], encoded[1]];
                // Don't send web-only characters that SQL Server would
                // interpret as another character or an unassigned code.
                if status != EncoderResult::InputEmpty
                    || written != 2
                    || self.unassigned(pair)
                    || self.windows_char(pair).is_some()
                {
                    return Err(c);
                }
                result.extend_from_slice(&pair);
            }
        }
        Ok(result)
    }
}
