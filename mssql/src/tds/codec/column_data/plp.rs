use crate::sql_read_bytes::SqlReadBytes;

pub(super) async fn decode<R>(src: &mut R, len: usize) -> crate::Result<Option<Vec<u8>>>
where
    R: SqlReadBytes + Unpin,
{
    read_value(src, len, false).await
}

/// Check byte framing even when the caller copies the UTF-16 units raw.
/// Individual chunks may split a unit, so only check the total length.
pub(super) async fn decode_utf16<R>(src: &mut R, len: usize) -> crate::Result<Option<Vec<u8>>>
where
    R: SqlReadBytes + Unpin,
{
    read_value(src, len, true).await
}

// Byte lengths are exact. Short values must fit the column, PLP values
// must fit MAX_LOB_SIZE even if the total is unknown. Reject overflow
// or an inconsistent length before reading the offending payload.
async fn read_value<R>(src: &mut R, len: usize, utf16: bool) -> crate::Result<Option<Vec<u8>>>
where
    R: SqlReadBytes + Unpin,
{
    let check_total = |total: usize| {
        if total > super::MAX_LOB_SIZE {
            return Err(too_large());
        }
        if utf16 && !total.is_multiple_of(2) {
            return Err(crate::Error::Protocol("odd UTF-16 byte count".into()));
        }
        Ok(())
    };
    match len {
        // Short length prefix
        max if max < 0xffff => {
            let len = usize::from(src.read_u16_le().await?);

            match len {
                // NULL
                0xffff => Ok(None),
                _ if len > max => Err(crate::Error::Protocol(
                    "value length exceeds declared column size".into(),
                )),
                _ => {
                    check_total(len)?;
                    // A single `read_exact` into a pre-sized buffer, instead
                    // of a `read_u8` loop pushing one byte at a time -
                    // reporters measured a 3x slowdown on varchar(max)-heavy
                    // workloads from the old per-byte version (#226).
                    let mut data = Vec::new();
                    crate::sql_read_bytes::read_bytes_into(src, &mut data, len).await?;

                    Ok(Some(data))
                }
            }
        }
        // Unknown size, length-prefixed blobs
        _ => {
            let len = src.read_u64_le().await?;

            let declared: Option<usize> = match len {
                u64::MAX => return Ok(None),
                0xffff_ffff_ffff_fffe => None,
                _ => Some(crate::num::convert_wire(len, "plp_length")?),
            };
            if let Some(total) = declared {
                check_total(total)?;
            }
            // read_bytes_into grows in MAX_PREALLOC windows as chunks arrive.
            let mut data = Vec::new();

            loop {
                let chunk_size: usize =
                    crate::num::convert_wire(src.read_u32_le().await?, "plp_chunk_size")?;

                if chunk_size == 0 {
                    if declared.is_none() {
                        check_total(data.len())?;
                    }
                    if declared.is_some_and(|total| total != data.len()) {
                        return Err(crate::Error::Protocol(
                            "PLP value shorter than declared length".into(),
                        ));
                    }
                    break;
                }

                // The chunk count of an "unknown length" PLP value is unbounded
                // on the wire, so cap the running total.
                // A total that overflows `usize` is also over the cap.
                let next = data
                    .len()
                    .checked_add(chunk_size)
                    .ok_or_else(|| crate::Error::Protocol("PLP length overflow".into()))?;
                if declared.is_some_and(|total| next > total) {
                    return Err(crate::Error::Protocol(
                        "PLP chunk exceeds declared length".into(),
                    ));
                }
                if next > super::MAX_LOB_SIZE {
                    return Err(too_large());
                }

                // Read the chunk in bulk rather than one byte at a time (see
                // the comment above), but grow the buffer only as bytes
                // arrive: `chunk_size` is an untrusted u32, and resizing to it
                // up front zero-filled up to 4 GiB before any data was read.
                crate::sql_read_bytes::read_bytes_into(src, &mut data, chunk_size).await?;
            }

            Ok(Some(data))
        }
    }
}

fn too_large() -> crate::Error {
    crate::Error::Protocol(
        format!(
            "PLP value exceeds the maximum supported size of {} bytes",
            super::MAX_LOB_SIZE
        )
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::decode;
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;
    use bytes::{BufMut, BytesMut};

    #[tokio::test]
    async fn rejects_oversized_lengths_before_reading_payload() {
        let mut short = BytesMut::new();
        short.put_u16_le(4);
        let mut plp = BytesMut::new();
        plp.put_u64_le(1 << 31);
        let mut unknown = BytesMut::new();
        unknown.put_u64_le(u64::MAX - 1);
        unknown.put_u32_le(1 << 31);
        for (header, max) in [(short, 3), (plp, 0xffff), (unknown, 0xffff)] {
            // A decoder attempting to read more would get UnexpectedEof.
            let result = decode(&mut header.into_sql_read_bytes(), max).await;
            assert!(
                matches!(result, Err(crate::Error::Protocol(_))),
                "{result:?}"
            );
        }
    }

    #[tokio::test]
    async fn short_values_allow_the_column_limit_and_null_sentinel() {
        for (len, expected) in [
            (0, Some(vec![])),
            (3, Some(b"abc".to_vec())),
            (0xffff, None),
        ] {
            let mut wire = BytesMut::new();
            wire.put_u16_le(len);
            wire.put_slice(b"abc");
            assert_eq!(
                decode(&mut wire.into_sql_read_bytes(), 3).await.unwrap(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn declared_total_must_match_all_chunks() {
        for total in [2, 3, 4, u64::MAX - 1, u64::MAX] {
            let mut buf = BytesMut::new();
            buf.put_u64_le(total);
            buf.put_u32_le(1);
            buf.put_slice(b"a");
            buf.put_u32_le(2);
            buf.put_slice(b"bc");
            buf.put_u32_le(0);
            let result = decode(&mut buf.into_sql_read_bytes(), 0xffff).await;
            match total {
                2 | 4 => assert!(matches!(result, Err(crate::Error::Protocol(_)))),
                u64::MAX => assert_eq!(result.unwrap(), None),
                _ => assert_eq!(result.unwrap().unwrap(), b"abc"),
            }
        }
    }

    // A known-length PLP header claiming ~u64::MAX bytes used to hit a
    // `Vec::with_capacity` capacity-overflow panic (or an OOM abort); a
    // u32::MAX chunk used to zero-fill 4 GiB before reading anything. Both
    // must now fail at the header before any data is read.
    #[tokio::test]
    async fn huge_declared_lengths_do_not_preallocate() {
        let mut buf = BytesMut::new();
        buf.put_u64_le(0xffff_ffff_ffff_fff0); // known total length
        buf.put_u32_le(u32::MAX); // first chunk
        buf.put_slice(b"abc"); // ...but only 3 bytes follow

        let res = decode(&mut buf.into_sql_read_bytes(), 0xffff).await;
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn multi_chunk_value_reads_in_full() {
        let big = vec![7u8; 200_000]; // spans several MAX_PREALLOC windows
        let mut buf = BytesMut::new();
        buf.put_u64_le(0xffff_ffff_ffff_fffe); // unknown length
        buf.put_u32_le(big.len() as u32);
        buf.put_slice(&big);
        buf.put_u32_le(2);
        buf.put_slice(b"xy");
        buf.put_u32_le(0); // terminator

        let data = decode(&mut buf.into_sql_read_bytes(), 0xffff)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(data.len(), big.len() + 2);
        assert_eq!(&data[big.len()..], b"xy");
    }
}
