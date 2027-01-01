#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
use super::tls_stream::TlsStream;
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
use crate::tds::{
    codec::{Decode, Encode, PacketHeader, PacketStatus, PacketType},
    HEADER_BYTES,
};
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
use bytes::BytesMut;
use futures_util::io::{AsyncRead, AsyncWrite};
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
use futures_util::ready;
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
use std::cmp;
use std::{
    io,
    pin::Pin,
    task::{self, Poll},
};
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
use tracing::{event, Level};

/// A wrapper to handle either TLS or bare connections.
pub(crate) enum MaybeTlsStream<S: AsyncRead + AsyncWrite + Unpin + Send> {
    Raw(S),
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    Tls(Box<TlsStream<TlsPreloginWrapper<S>>>),
}

#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
impl<S: AsyncRead + AsyncWrite + Unpin + Send> MaybeTlsStream<S> {
    pub fn into_inner(self) -> S {
        match self {
            Self::Raw(s) => s,
            #[cfg(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            ))]
            Self::Tls(mut tls) => tls.get_mut().stream.take().unwrap(),
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> AsyncRead for MaybeTlsStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut task::Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            MaybeTlsStream::Raw(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            ))]
            MaybeTlsStream::Tls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> AsyncWrite for MaybeTlsStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut task::Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            MaybeTlsStream::Raw(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            ))]
            MaybeTlsStream::Tls(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            MaybeTlsStream::Raw(s) => Pin::new(s).poll_flush(cx),
            #[cfg(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            ))]
            MaybeTlsStream::Tls(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_close(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            MaybeTlsStream::Raw(s) => Pin::new(s).poll_close(cx),
            #[cfg(any(
                feature = "rustls-no-provider",
                feature = "native-tls",
                feature = "vendored-openssl"
            ))]
            MaybeTlsStream::Tls(s) => Pin::new(s).poll_close(cx),
        }
    }
}

/// On TLS handshake, the server expects to get and sends back normal TDS
/// packets. To use a common TLS library, we must implement a wrapper for
/// packet handling on this stage.
///
/// What it does is it interferes on handshake for TDS packet handling,
/// and when complete, just passes the calls to the underlying connection.
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
pub(crate) struct TlsPreloginWrapper<S> {
    stream: Option<S>,
    pending_handshake: bool,

    header_buf: [u8; HEADER_BYTES],
    header_pos: usize,
    read_remaining: usize,

    wr_buf: Vec<u8>,
    header_written: bool,
}

#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
impl<S> TlsPreloginWrapper<S> {
    pub fn new(stream: S) -> Self {
        TlsPreloginWrapper {
            stream: Some(stream),
            pending_handshake: true,

            header_buf: [0u8; HEADER_BYTES],
            header_pos: 0,
            read_remaining: 0,
            wr_buf: vec![0u8; HEADER_BYTES],
            header_written: false,
        }
    }

    pub fn handshake_complete(&mut self) {
        self.pending_handshake = false;
    }
}

#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
impl<S: AsyncRead + AsyncWrite + Unpin + Send> AsyncRead for TlsPreloginWrapper<S> {
    #[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut task::Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        // Normal operation does not need any extra treatment, we handle packets
        // in the codec.
        if !self.pending_handshake {
            return Pin::new(&mut self.stream.as_mut().unwrap()).poll_read(cx, buf);
        }

        let inner = self.get_mut();

        // The TLS library wants the server's answer, so its flight is
        // complete: send it as one packet.
        ready!(inner.poll_send_handshake(cx))?;

        // Read the headers separately and do not send them to the Tls
        // connection handling.
        if !inner.header_buf[inner.header_pos..].is_empty() {
            while !inner.header_buf[inner.header_pos..].is_empty() {
                let read = ready!(Pin::new(inner.stream.as_mut().unwrap())
                    .poll_read(cx, &mut inner.header_buf[inner.header_pos..]))?;

                if read == 0 {
                    return Poll::Ready(Ok(0));
                }

                inner.header_pos += read;
            }

            let header = PacketHeader::decode(&mut BytesMut::from(&inner.header_buf[..]))
                .map_err(io::Error::other)?;

            // We only get pre-login packets in the handshake process. This runs
            // before any certificate has been validated, so the bytes are fully
            // untrusted: reject anything unexpected instead of panicking
            // (ported from upstream Tiberius 3e6afc3).
            if header.r#type() != PacketType::PreLogin {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "expected a pre-login packet during the TLS handshake",
                )));
            }

            // And we know from this point on how much data we should expect.
            inner.read_remaining = usize::from(header.length())
                .checked_sub(HEADER_BYTES)
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "pre-login packet length shorter than its header",
                    )
                })?;

            event!(
                Level::TRACE,
                "Reading packet of {} bytes",
                inner.read_remaining,
            );
        }

        let max_read = cmp::min(inner.read_remaining, buf.len());

        // TLS connector gets whatever we have after the header.
        let read = ready!(
            Pin::new(&mut inner.stream.as_mut().unwrap()).poll_read(cx, &mut buf[..max_read])
        )?;

        inner.read_remaining -= read;

        // All data is read, after this we're expecting a new header.
        if inner.read_remaining == 0 {
            inner.header_pos = 0;
        }

        Poll::Ready(Ok(read))
    }
}

#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
impl<S: AsyncRead + AsyncWrite + Unpin + Send> AsyncWrite for TlsPreloginWrapper<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut task::Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        // Normal operation does not need any extra treatment, we handle
        // packets in the codec.
        if !self.pending_handshake {
            ready!(self.as_mut().get_mut().poll_send_handshake(cx))?;
            return Pin::new(&mut self.stream.as_mut().unwrap()).poll_write(cx, buf);
        }

        // Buffering data.
        self.wr_buf.extend_from_slice(buf);

        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<io::Result<()>> {
        let inner = self.get_mut();
        // During the handshake the buffered bytes stay buffered: they leave
        // as one PRELOGIN packet when the TLS library next reads (see
        // poll_send_handshake). Afterwards, send anything left over first.
        if !inner.pending_handshake {
            ready!(inner.poll_send_handshake(cx))?;
        }
        Pin::new(&mut inner.stream.as_mut().unwrap()).poll_flush(cx)
    }

    fn poll_close(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<io::Result<()>> {
        let inner = self.get_mut();
        ready!(inner.poll_send_handshake(cx))?;
        Pin::new(&mut inner.stream.as_mut().unwrap()).poll_close(cx)
    }
}

#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
impl<S: AsyncWrite + Unpin> TlsPreloginWrapper<S> {
    /// Sends the buffered handshake bytes, if any, as one PRELOGIN packet.
    ///
    /// A TLS library may flush after every record. On macOS, native-tls
    /// (Security.framework) does: it sent the ClientKeyExchange,
    /// ChangeCipherSpec and Finished records as three TDS messages, and SQL
    /// Server (on Linux and on Windows) closed the connection. So a flight
    /// is sent only when the library goes on to read the server's answer,
    /// or, for a flight that ends the handshake, before the first write
    /// after it.
    fn poll_send_handshake(&mut self, cx: &mut task::Context<'_>) -> Poll<io::Result<()>> {
        if self.wr_buf.len() <= HEADER_BYTES {
            return Poll::Ready(Ok(()));
        }

        if !self.header_written {
            let length = u16::try_from(self.wr_buf.len()).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "TLS handshake flight does not fit one TDS packet",
                )
            })?;
            let mut header = PacketHeader::new(length, 0);

            header.set_type(PacketType::PreLogin);
            header.set_status(PacketStatus::EndOfMessage);

            header
                .encode(&mut &mut self.wr_buf[0..HEADER_BYTES])
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "Could not encode header.")
                })?;

            self.header_written = true;
        }

        while !self.wr_buf.is_empty() {
            event!(
                Level::TRACE,
                "Writing a packet of {} bytes",
                self.wr_buf.len(),
            );

            let written =
                ready!(Pin::new(self.stream.as_mut().unwrap()).poll_write(cx, &self.wr_buf))?;
            if written == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }

            self.wr_buf.drain(..written);
        }

        self.wr_buf.resize(HEADER_BYTES, 0);
        self.header_written = false;
        Poll::Ready(ready!(
            Pin::new(self.stream.as_mut().unwrap()).poll_flush(cx)
        ))
    }
}

// Tests ported from upstream Tiberius (tiberius-rs/tiberius fafa78a).

#[cfg(all(
    test,
    any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )
))]
mod tests {
    use super::*;
    use futures_util::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
    use std::task::{Context, Poll, Waker};

    // A minimal in-memory stream that yields a fixed slice of bytes to the
    // reader. Enough to drive `TlsPreloginWrapper::poll_read` through the
    // prelogin header-parsing branch without a real socket / TLS handshake.
    struct MockStream {
        data: std::io::Cursor<Vec<u8>>,
        written: Vec<u8>,
    }

    impl AsyncRead for MockStream {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut task::Context<'_>,
            buf: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            let remaining = &self.data.get_ref()[self.data.position() as usize..];
            let n = remaining.len().min(buf.len());
            buf[..n].copy_from_slice(&remaining[..n]);
            let pos = self.data.position();
            self.data.set_position(pos + n as u64);
            Poll::Ready(Ok(n))
        }
    }

    impl AsyncWrite for MockStream {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut task::Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.written.extend_from_slice(buf);
            Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _cx: &mut task::Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_close(self: Pin<&mut Self>, _cx: &mut task::Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    // Drive one `poll_read` over a wrapper fed the given 8-byte header.
    #[test]
    fn handshake_fails_on_oversized_flights_and_stalled_writes() {
        let mut cx = Context::from_waker(Waker::noop());
        let empty = &mut [][..];
        let mut wrapper = TlsPreloginWrapper::new(futures_util::io::Cursor::new(empty));
        wrapper.wr_buf.resize(65_536, 0);
        assert!(matches!(wrapper.poll_send_handshake(&mut cx),
            Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::InvalidInput));
        wrapper.wr_buf.truncate(HEADER_BYTES + 1);
        assert!(matches!(wrapper.poll_send_handshake(&mut cx),
            Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::WriteZero));
    }

    fn poll_header(header: [u8; HEADER_BYTES]) -> Poll<io::Result<usize>> {
        let stream = MockStream {
            data: std::io::Cursor::new(header.to_vec()),
            written: Vec::new(),
        };
        let mut wrapper = TlsPreloginWrapper::new(stream);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut buf = [0u8; 32];
        Pin::new(&mut wrapper).poll_read(&mut cx, &mut buf)
    }

    // A non-PreLogin packet type during the (unauthenticated) handshake must be
    // rejected with `InvalidData`, not passed through / panicked on.
    #[test]
    fn non_prelogin_packet_type_is_rejected() {
        // ty=SQLBatch(1), status=0, length=20 (BE), spid=0, id=0, window=0
        let header = [1u8, 0, 0, 20, 0, 0, 0, 0];
        match poll_header(header) {
            Poll::Ready(Err(e)) => assert_eq!(e.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData error, got {other:?}"),
        }
    }

    // A PreLogin header whose declared length is shorter than the 8-byte header
    // must be rejected via the `checked_sub` underflow guard, not panic.
    #[test]
    fn prelogin_length_shorter_than_header_is_rejected() {
        // ty=PreLogin(18), status=0, length=4 (< HEADER_BYTES), rest 0
        let header = [18u8, 0, 0, 4, 0, 0, 0, 0];
        match poll_header(header) {
            Poll::Ready(Err(e)) => assert_eq!(e.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn handshake_reads_payload_without_exposing_the_tds_header() {
        let mut wire = vec![18u8, 1, 0, 11, 0, 0, 0, 0];
        wire.extend_from_slice(&[1, 2, 3]);
        let stream = MockStream {
            data: std::io::Cursor::new(wire),
            written: Vec::new(),
        };
        let mut wrapper = TlsPreloginWrapper::new(stream);
        let mut payload = [0u8; 3];
        wrapper.read_exact(&mut payload).await.unwrap();
        assert_eq!([1, 2, 3], payload);
    }

    #[tokio::test]
    async fn handshake_eof_during_a_partial_header_is_clean_eof() {
        let stream = MockStream {
            data: std::io::Cursor::new(vec![PacketType::PreLogin as u8, 0]),
            written: Vec::new(),
        };
        let mut wrapper = TlsPreloginWrapper::new(stream);
        let mut payload = [0u8; 1];
        assert_eq!(0, wrapper.read(&mut payload).await.unwrap());
    }

    /// The server's answer to a client flight: one PRELOGIN packet.
    fn server_packet(payload: &[u8]) -> Vec<u8> {
        let length = u16::try_from(HEADER_BYTES + payload.len()).unwrap();
        let mut wire = vec![PacketType::PreLogin as u8, 1];
        wire.extend_from_slice(&length.to_be_bytes());
        wire.extend_from_slice(&[0, 0, 0, 0]);
        wire.extend_from_slice(payload);
        wire
    }

    #[tokio::test]
    async fn a_flight_flushed_record_by_record_is_one_prelogin_packet() {
        // Security.framework flushes after each record; SQL Server closes
        // the connection if a flight arrives as several TDS messages.
        let stream = MockStream {
            data: std::io::Cursor::new(server_packet(&[9])),
            written: Vec::new(),
        };
        let mut wrapper = TlsPreloginWrapper::new(stream);
        for record in [&[1u8, 1][..], &[2], &[3, 3, 3]] {
            wrapper.write_all(record).await.unwrap();
            wrapper.flush().await.unwrap();
        }
        assert!(wrapper.stream.as_ref().unwrap().written.is_empty());

        let mut answer = [0u8; 1];
        wrapper.read_exact(&mut answer).await.unwrap();
        assert_eq!([9], answer);

        let written = &wrapper.stream.as_ref().unwrap().written;
        assert_eq!(
            &[
                PacketType::PreLogin as u8,
                PacketStatus::EndOfMessage as u8,
                0,
                14
            ][..],
            &written[..4]
        );
        assert_eq!(&[1, 1, 2, 3, 3, 3][..], &written[HEADER_BYTES..]);
    }

    #[tokio::test]
    async fn a_flight_that_ends_the_handshake_is_sent_before_the_next_write() {
        // An abbreviated TLS 1.2 handshake ends with the client's flight,
        // with no read after it.
        let stream = MockStream {
            data: std::io::Cursor::new(Vec::new()),
            written: Vec::new(),
        };
        let mut wrapper = TlsPreloginWrapper::new(stream);
        wrapper.write_all(&[1, 2, 3]).await.unwrap();
        wrapper.flush().await.unwrap();
        wrapper.handshake_complete();

        wrapper.write_all(&[4, 5]).await.unwrap();
        wrapper.flush().await.unwrap();
        wrapper.close().await.unwrap();
        let written = &wrapper.stream.as_ref().unwrap().written;
        assert_eq!(13, written.len());
        assert_eq!(PacketType::PreLogin as u8, written[0]);
        assert_eq!(&[1, 2, 3][..], &written[HEADER_BYTES..11]);
        assert_eq!(&[4, 5][..], &written[11..]);
    }
}
