use std::borrow::Cow;

use byteorder::{ByteOrder, LittleEndian};

use crate::{error::Error, sql_read_bytes::SqlReadBytes, tds::Collation, VarLenType};

pub(crate) async fn decode<R>(
    src: &mut R,
    ty: VarLenType,
    len: usize,
    collation: Option<Collation>,
) -> crate::Result<Option<Cow<'static, str>>>
where
    R: SqlReadBytes + Unpin,
{
    use VarLenType::*;

    let data = super::plp::decode(src, len).await?;

    match (data, ty) {
        // Codepages other than UTF
        (Some(buf), BigChar) | (Some(buf), BigVarChar) => {
            // TypeInfo::decode always reads a collation for these types, so
            // this is unreachable from server bytes; error rather than panic.
            let collation = collation
                .as_ref()
                .ok_or_else(|| Error::Protocol("char/varchar column without a collation".into()))?;
            let lossy = src.context().lossy_codepage_decoding();
            let s = collation.codec()?.decode_with(buf.as_ref(), lossy)?;

            Ok(Some(s.into()))
        }
        // UTF-16
        (Some(buf), _) => {
            if buf.len() % 2 != 0 {
                return Err(Error::Protocol("nvarchar: invalid plp length".into()));
            }

            let value = match ty {
                NChar | NVarchar => {
                    decode_utf16le(&buf, src.context().lossy_utf16_decoding(), "nvarchar")?
                }
                _ => {
                    let buf: Vec<_> = buf.chunks(2).map(LittleEndian::read_u16).collect();
                    String::from_utf16(&buf)?
                }
            };
            Ok(Some(value.into()))
        }
        _ => Ok(None),
    }
}

/// Decodes UTF-16LE text from `nchar`/`nvarchar`, `ntext` or a `sql_variant`
/// holding either. The caller has already rejected an odd byte length, which
/// is a framing error in both modes.
///
/// Strict by default: an unpaired surrogate is [`Error::Encoding`], since
/// replacing it would hand back text the server never stored. That includes
/// `FOR JSON` and `FOR XML` output, which SQL Server splits across rows,
/// sometimes inside a surrogate pair (upstream Tiberius #476). With `lossy`
/// (`Config::lossy_utf16_decoding`), each invalid unit becomes U+FFFD.
pub(crate) fn decode_utf16le(bytes: &[u8], lossy: bool, what: &str) -> crate::Result<String> {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c));
    if lossy {
        return Ok(char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect());
    }
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| {
            Error::Encoding(
                format!(
                    "invalid UTF-16 (an unpaired surrogate) in an {what} value; \
                     for FOR JSON or FOR XML output split across rows, use \
                     QueryStream::copy_utf8_into or copy_raw_into, or set \
                     Config::lossy_utf16_decoding to replace it with U+FFFD"
                )
                .into(),
            )
        })
}

/// Transcodes UTF-16LE values to UTF-8 one value at a time, for
/// `QueryStream::copy_utf8_into`. SQL Server can split `FOR JSON` and
/// `FOR XML` output between the halves of a surrogate pair (upstream
/// Tiberius #476), so a high surrogate that ends one value is held until the
/// next value starts. Nothing else is buffered. Strict: a surrogate that has
/// no partner, here or at the end, is an error.
#[derive(Debug, Default)]
pub(crate) struct Utf16ToUtf8 {
    pending_high: Option<u16>,
}

impl Utf16ToUtf8 {
    const UNPAIRED: &'static str = "invalid UTF-16 (an unpaired surrogate) in the copied text";

    /// Appends the UTF-8 for one value's UTF-16LE bytes to `out`.
    pub(crate) fn push(&mut self, value: &[u8], out: &mut Vec<u8>) -> crate::Result<()> {
        let (units, rest) = value.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(Error::Protocol(
                "a UTF-16 value has an odd number of bytes".into(),
            ));
        }
        let mut units = units.iter().map(|c| u16::from_le_bytes(*c)).peekable();
        let mut buf = [0u8; 4];

        if let Some(high) = self.pending_high.take() {
            let low = match units.next() {
                Some(low) => low,
                // An empty value: keep waiting for the low half.
                None => {
                    self.pending_high = Some(high);
                    return Ok(());
                }
            };
            let c = char::decode_utf16([high, low])
                .next()
                .and_then(|c| c.ok())
                .ok_or_else(|| Error::Encoding(Self::UNPAIRED.into()))?;
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }

        while let Some(unit) = units.next() {
            let c = match unit {
                0xD800..=0xDBFF => match units.peek() {
                    None => {
                        self.pending_high = Some(unit);
                        return Ok(());
                    }
                    Some(&low) => {
                        units.next();
                        char::decode_utf16([unit, low]).next().and_then(|c| c.ok())
                    }
                },
                0xDC00..=0xDFFF => None,
                _ => char::from_u32(u32::from(unit)),
            }
            .ok_or_else(|| Error::Encoding(Self::UNPAIRED.into()))?;
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        Ok(())
    }

    /// The end of the text: a high surrogate still waiting is an error.
    pub(crate) fn finish(&self) -> crate::Result<()> {
        match self.pending_high {
            Some(_) => Err(Error::Encoding(Self::UNPAIRED.into())),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Utf16ToUtf8;
    use crate::Error;

    fn le(units: &[u16]) -> Vec<u8> {
        units.iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    fn transcode(values: &[&[u16]]) -> crate::Result<String> {
        let mut t = Utf16ToUtf8::default();
        let mut out = Vec::new();
        for v in values {
            t.push(&le(v), &mut out)?;
        }
        t.finish()?;
        Ok(String::from_utf8(out).expect("the transcoder writes UTF-8"))
    }

    #[test]
    fn every_split_of_the_text_gives_the_same_utf8() {
        let text = "a😀é𝄞z\u{FFFF}😀";
        let units: Vec<u16> = text.encode_utf16().collect();
        for i in 0..=units.len() {
            for j in i..=units.len() {
                let parts = [&units[..i], &units[i..j], &units[j..]];
                assert_eq!(transcode(&parts).unwrap(), text, "split at {i}, {j}");
            }
        }
    }

    #[test]
    fn a_pair_split_by_empty_values_still_joins() {
        let pair: Vec<u16> = "😀".encode_utf16().collect();
        assert_eq!(
            transcode(&[&pair[..1], &[], &[], &pair[1..]]).unwrap(),
            "😀"
        );
    }

    #[test]
    fn many_consecutive_split_pairs() {
        let text = "😀".repeat(10_000);
        let units: Vec<u16> = text.encode_utf16().collect();
        // Odd-sized chunks put every other pair across a boundary.
        let chunks: Vec<&[u16]> = units.chunks(3).collect();
        assert_eq!(transcode(&chunks).unwrap(), text);
    }

    #[test]
    fn unpaired_surrogates_are_errors() {
        let encoding = |r: crate::Result<String>| matches!(r, Err(Error::Encoding(_)));
        assert!(encoding(transcode(&[&[0xDE00]])), "a lone low half");
        assert!(
            encoding(transcode(&[&[0xD83D, 0x61]])),
            "a high half, then a letter"
        );
        assert!(
            encoding(transcode(&[&[0xD83D], &[0x61]])),
            "the same across values"
        );
        assert!(encoding(transcode(&[&[0xD83D, 0xD83D]])), "two high halves");
        assert!(
            encoding(transcode(&[&[0x61, 0xD83D]])),
            "a high half at the end"
        );
    }

    #[test]
    fn an_odd_byte_count_is_a_protocol_error() {
        let mut out = Vec::new();
        let r = Utf16ToUtf8::default().push(&[0x61, 0x00, 0x62], &mut out);
        assert!(matches!(r, Err(Error::Protocol(_))));
    }
}
