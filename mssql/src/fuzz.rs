//! Entry points for the `cargo fuzz` targets in `fuzz/`. Built only with the
//! `fuzzing` feature, hidden from the docs, and not part of the public API:
//! it may change in any release.

use crate::client::Connection;
use crate::tds::stream::TokenStream;
use crate::tds::HEADER_BYTES;
use futures_util::StreamExt;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// Payload bytes per packet: the 4096-byte default packet size less the
/// header.
const PAYLOAD_PER_PACKET: usize = 4096 - HEADER_BYTES;

/// MS-TDS packet type 0x04, a server response (`PacketType::TabularResult`).
const TABULAR_RESULT: u8 = 0x04;

/// Decodes `data` as a server's token stream (the TABULAR RESULT payload),
/// the way every query, execute and login response is read, until the
/// stream ends or yields an error. `data` is split into TDS packets first,
/// so a token can straddle a packet boundary as it does on the wire.
///
/// Must never panic, hang or allocate without bound, whatever the bytes.
pub fn decode_token_stream(data: &[u8]) {
    let mut conn = Connection::from_server_bytes(frame(data));
    block_on(async {
        let mut tokens = TokenStream::new(&mut conn).try_unfold();
        while let Some(token) = tokens.next().await {
            if token.is_err() {
                break;
            }
        }
    });
}

/// `data` as TABULAR RESULT packets, the last one marked end of message.
#[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
fn frame(data: &[u8]) -> Vec<u8> {
    let mut chunks: Vec<&[u8]> = data.chunks(PAYLOAD_PER_PACKET).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let last = chunks.len() - 1;
    let mut wire = Vec::with_capacity(data.len() + chunks.len() * HEADER_BYTES);
    let mut packet_id: u8 = 0;
    for (i, chunk) in chunks.into_iter().enumerate() {
        packet_id = packet_id.wrapping_add(1);
        let length = u16::try_from(HEADER_BYTES + chunk.len()).expect("a packet fits in u16");
        wire.push(TABULAR_RESULT);
        wire.push(u8::from(i == last)); // status: end of message
        wire.extend_from_slice(&length.to_be_bytes());
        wire.extend_from_slice(&[0, 0]); // SPID
        wire.push(packet_id);
        wire.push(0); // window
        wire.extend_from_slice(chunk);
    }
    wire
}

/// Polls `fut` to completion. The in-memory transport is always ready, so
/// a `Pending` here means the decoder waits for bytes that can never come:
/// a hang, reported as a panic so the fuzzer records the input.
fn block_on<F: Future>(fut: F) -> F::Output {
    let mut fut = pin!(fut);
    let mut cx = Context::from_waker(Waker::noop());
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("token decoding is pending on an in-memory transport"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_split_at_the_packet_size() {
        let data = vec![0xAB; PAYLOAD_PER_PACKET + 1];
        let wire = frame(&data);
        assert_eq!(wire.len(), data.len() + 2 * HEADER_BYTES);
        assert_eq!(wire[1], 0, "first packet is not end of message");
        assert_eq!(&wire[2..4], &4096u16.to_be_bytes());
        let second = HEADER_BYTES + PAYLOAD_PER_PACKET;
        assert_eq!(wire[second + 1], 1, "last packet is end of message");
        assert_eq!(wire[second + 6], 2, "packet ids count up");
    }

    #[test]
    fn decodes_without_panicking() {
        // Empty, an unknown token type, a truncated DONE, a whole DONE, and
        // a COLMETADATA claiming 65535 columns with no bytes behind it.
        for data in [
            &[][..],
            &[0x01],
            &[0xFD, 0x00],
            &[0xFD, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0x81, 0xFF, 0xFF],
        ] {
            decode_token_stream(data);
        }
    }
}
