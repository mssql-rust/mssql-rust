#[cfg(all(windows, feature = "winauth"))]
use crate::client::negotiate::{Account, Negotiate};
#[cfg(any(
    feature = "rustls-no-provider",
    feature = "native-tls",
    feature = "vendored-openssl"
))]
use crate::client::{tls::TlsPreloginWrapper, tls_stream::create_tls_stream};
use crate::{
    client::{tls::MaybeTlsStream, AuthMethod, Config},
    tds::{
        codec::{
            self, Encode, FeatureLevel, LoginMessage, Packet, PacketCodec, PacketHeader,
            PacketStatus, PreloginMessage, TokenDone,
        },
        stream::TokenStream,
        Context, HEADER_BYTES,
    },
    EncryptionLevel, SqlReadBytes,
};
use asynchronous_codec::Framed;
use bytes::BytesMut;
#[cfg(any(
    all(windows, feature = "winauth"),
    all(unix, any(feature = "integrated-auth-gssapi", feature = "sspi-rs"))
))]
use codec::TokenSspi;
use futures_util::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use futures_util::ready;
use futures_util::sink::SinkExt;
use futures_util::stream::{Stream, TryStream, TryStreamExt};
#[cfg(all(unix, feature = "integrated-auth-gssapi"))]
use libgssapi::{
    context::{ClientCtx, CtxFlags},
    credential::{Cred, CredUsage},
    name::Name,
    oid::{OidSet, GSS_MECH_KRB5, GSS_NT_KRB5_PRINCIPAL},
};
use pretty_hex::*;
#[cfg(all(unix, feature = "integrated-auth-gssapi"))]
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::{cmp, fmt::Debug, io, pin::Pin, task};
use task::Poll;
use tracing::{event, Level};
use zeroize::{Zeroize, Zeroizing};

#[cfg(all(unix, feature = "sspi-rs"))]
use sspi::{
    AuthIdentity, BufferType, ClientRequestFlags, CredentialUse, DataRepresentation, Ntlm,
    SecurityBuffer, Sspi, SspiImpl, Username,
};

/// A `Connection` is an abstraction between the [`Client`](crate::Client) and
/// the server. It can be used as a `Stream` to fetch [`Packet`]s from and to
/// `send` packets splitting them to the negotiated limit automatically.
///
/// `Connection` is not meant to use directly, but as an abstraction layer for
/// the numerous `Stream`s for easy packet handling.
pub(crate) struct Connection<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    transport: Framed<MaybeTlsStream<S>, PacketCodec>,
    flushed: bool,
    context: Context,
    buf: BytesMut,
    /// `true` while a write is in flight: a `send`, a login, an Attention, or
    /// a bulk-load packet batch. If that future is dropped mid-write (a
    /// cancelled query, a `select!` losing the race, a `tokio::time::timeout`
    /// firing) the flag stays set. The next use then fails cleanly instead of
    /// appending a new message, or an Attention, to a half-sent one, which
    /// desyncs the server or hangs waiting on it. Ported from upstream
    /// Tiberius (3e6afc3, 3f47d87).
    poisoned: bool,
    /// Set by the token stream when `Config::command_timeout` fires
    /// mid-response: the rest of that response is still unread on the wire,
    /// so the connection is out of sync and must not be reused. Shared with
    /// `TokenStream`'s `RoundTripTimeout`, which can't reach `self`.
    /// (Upstream Tiberius 2c63330.)
    command_desync: Arc<AtomicBool>,
    /// `Some` from just before an Attention is sent until the server's
    /// acknowledgement of it is read. The server sends exactly one per
    /// Attention, so losing track of one shifts every later response by one
    /// request. It lives here, not in the future that waits for it, because a
    /// caller can drop that future at any await point
    /// (spec/request-cancellation CANCEL-2).
    ///
    /// The bytes are the end of the response message being drained: a DONE
    /// token split over two packets must survive the drop too.
    attention_due: Option<Vec<u8>>,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Debug for Connection<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("transport", &"Framed<..>")
            .field("flushed", &self.flushed)
            .field("context", &self.context)
            // The length only: the buffer holds row data, and applications
            // log this type (spec/sensitive-data-in-logs LOG-7).
            .field("buf_len", &self.buf.len())
            .finish()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Connection<S> {
    /// Creates a new connection. The handshake (PRELOGIN, TLS and login) is
    /// bounded by [`Config::handshake_timeout`].
    pub(crate) async fn connect(config: Config, tcp_stream: S) -> crate::Result<Connection<S>> {
        config.validate_port()?;
        let handshake_timeout = config.handshake_timeout;
        with_optional_timeout(handshake_timeout, Self::establish(config, tcp_stream)).await
    }

    async fn establish(config: Config, tcp_stream: S) -> crate::Result<Connection<S>> {
        // Armed only once the handshake is done (below): the login drain goes
        // through the same token stream, and the handshake is governed by
        // `handshake_timeout` alone.
        let command_timeout = config.command_timeout;

        let context = {
            let mut context = Context::new();
            let spn = config.spn();
            event!(Level::DEBUG, spn = %spn, "Service principal name");
            context.set_spn(spn);
            context.set_send_string_parameters_as_unicode(config.send_string_parameters_as_unicode);
            context.set_lossy_codepage_decoding(config.lossy_codepage_decoding);
            context.set_lossy_utf16_decoding(config.lossy_utf16_decoding);
            context
        };

        // TDS 8.0 "strict" encryption performs the entire TLS handshake
        // before PRELOGIN is sent at all (see `EncryptionLevel::Strict`),
        // unlike every other level, which sends PRELOGIN in cleartext
        // first and only starts TLS afterward (in `tls_handshake`, once
        // the server's PRELOGIN response confirms it too wants
        // encryption). So this is the one case where the transport must
        // already be wrapped in TLS before the connection struct below is
        // even built.
        #[cfg(any(
            feature = "rustls-no-provider",
            feature = "native-tls",
            feature = "vendored-openssl"
        ))]
        let transport = if config.encryption == EncryptionLevel::Strict {
            event!(Level::DEBUG, "Performing a TLS handshake");

            // TDS 8.0 Strict: the TLS handshake is raw TLS on the TCP stream,
            // with no TDS PRELOGIN framing (that framing is only for the
            // legacy in-band handshake in `tls_handshake`). So mark the
            // wrapper's handshake "complete" *before* handshaking, as
            // upstream Tiberius does. The reverse order, used until now,
            // wrapped every handshake record in a PRELOGIN packet, which a
            // real TDS 8.0 server can't parse.
            let mut wrapper = TlsPreloginWrapper::new(tcp_stream);
            wrapper.handshake_complete();
            let stream = create_tls_stream(&config, wrapper).await?;

            event!(Level::DEBUG, "TLS handshake successful");

            Framed::new(MaybeTlsStream::Tls(Box::new(stream)), PacketCodec)
        } else {
            Framed::new(MaybeTlsStream::Raw(tcp_stream), PacketCodec)
        };

        #[cfg(not(any(
            feature = "rustls-no-provider",
            feature = "native-tls",
            feature = "vendored-openssl"
        )))]
        let transport = {
            // Check the caller's choice before PRELOGIN. Server-demanded
            // encryption in PRELOGIN is rejected in `tls_handshake` before any
            // LOGIN7 credentials are written.
            if config.encryption != EncryptionLevel::NotSupported {
                return Err(crate::Error::Tls(format!(
                    "EncryptionLevel::{:?} requires a TLS feature (rustls, rustls-no-provider, native-tls, or vendored-openssl) to be enabled",
                    config.encryption
                )));
            }

            Framed::new(MaybeTlsStream::Raw(tcp_stream), PacketCodec)
        };

        let mut connection = Self {
            transport,
            context,
            flushed: false,
            buf: BytesMut::new(),
            poisoned: false,
            command_desync: Arc::new(AtomicBool::new(false)),
            attention_due: None,
        };

        let fed_auth_required = matches!(config.auth, AuthMethod::AADToken(_));

        event!(Level::DEBUG, "Handshake stage: sending PRELOGIN");
        let prelogin = connection
            .prelogin(config.encryption, fed_auth_required)
            .await?;

        let encryption = prelogin.negotiated_encryption(config.encryption)?;
        event!(
            Level::DEBUG,
            "Handshake stage: PRELOGIN complete, negotiated encryption = {:?}",
            encryption
        );

        let connection = connection.tls_handshake(&config, encryption).await?;

        event!(Level::DEBUG, "Handshake stage: sending login");

        let mut connection = connection
            .login(
                config.auth,
                encryption,
                config.database,
                config.host,
                config.application_name,
                config.client_name,
                config.readonly,
                config.utf8_support,
                config.json_support,
                config.vector_support,
                config.packet_size,
                prelogin,
            )
            .await?;

        connection.flush_done().await?;
        connection.context.save_login_collation();
        event!(Level::DEBUG, "Handshake stage: login complete");

        connection.context.set_command_timeout(command_timeout);

        Ok(connection)
    }

    /// Flush the incoming token stream until receiving `DONE` token.
    async fn flush_done(&mut self) -> crate::Result<TokenDone> {
        TokenStream::new(self).flush_done().await
    }

    /// Send an Attention (cancel) signal [MS-TDS 2.2.1.6]: an empty,
    /// `EndOfMessage`-status packet telling the server to stop processing
    /// whatever request is currently in flight on this connection. Used by
    /// [`flush_stream`](Self::flush_stream) to resynchronize the wire
    /// without waiting out however long the abandoned request would
    /// otherwise still take.
    async fn send_attention(&mut self) -> crate::Result<()> {
        self.ensure_not_poisoned()?;
        let id = self.context.next_packet_id();
        self.poisoned = true;
        self.write_to_wire(PacketHeader::attention(id), BytesMut::new())
            .await?;
        self.flush_sink().await?;
        self.poisoned = false;
        Ok(())
    }

    /// Fails if a previous request was left partly written (see the
    /// `poisoned` field). Such a connection can't be reused; open a new one.
    pub(crate) fn ensure_not_poisoned(&self) -> crate::Result<()> {
        if self.command_desync.load(Ordering::Acquire) {
            return Err(crate::Error::Protocol(
                "connection was left out of sync with the server (a command timeout fired, or \
                 the server never acknowledged a cancel, so part of an old response is still \
                 unread) and can no longer be used; open a new connection"
                    .into(),
            ));
        }
        if self.poisoned {
            return Err(crate::Error::Protocol(
                "connection was left with a partly written request (a write was cancelled \
                 mid-flight) and can no longer be used; open a new connection"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Whether this connection is known to be unusable: a write was left
    /// half-finished, or a command timeout (or a bounded post-cancel drain)
    /// left the response out of sync. No I/O; see `Client::is_broken`.
    pub(crate) fn is_broken(&self) -> bool {
        self.ensure_not_poisoned().is_err()
    }

    /// The shared command-timeout desync flag; see the `command_desync` field.
    pub(crate) fn command_desync_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.command_desync)
    }

    /// Marks a request as partly on the wire. See the `poisoned` field.
    pub(crate) fn poison(&mut self) {
        self.poisoned = true;
    }

    /// Marks a response as outstanding, so the next request cancels it first.
    /// For a bulk load: once `INSERT BULK` is accepted the server waits for
    /// rows, and fails whatever else it is sent (error 4022).
    pub(crate) fn expect_response(&mut self) {
        self.flushed = false;
    }

    /// Clears the mark once the request is completely written and flushed.
    pub(crate) fn unpoison(&mut self) {
        self.poisoned = false;
    }

    #[cfg(any(
        all(windows, feature = "winauth"),
        all(unix, any(feature = "integrated-auth-gssapi", feature = "sspi-rs"))
    ))]
    /// Flush the incoming token stream until receiving `SSPI` token.
    async fn flush_sspi(&mut self) -> crate::Result<TokenSspi> {
        TokenStream::new(self).flush_sspi().await
    }

    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    fn post_login_encryption(mut self, encryption: EncryptionLevel) -> Self {
        if let EncryptionLevel::Off = encryption {
            event!(
                Level::WARN,
                "Turning TLS off after a login. All traffic from here on is not encrypted.",
            );

            let Self { transport, .. } = self;
            let tcp = transport.into_inner().into_inner();
            self.transport = Framed::new(MaybeTlsStream::Raw(tcp), PacketCodec);
        }

        self
    }

    #[cfg(not(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )))]
    fn post_login_encryption(self, _: EncryptionLevel) -> Self {
        self
    }

    /// Send an item to the wire. Header should define the item type and item should implement
    /// [`Encode`], defining the byte structure for the wire.
    ///
    /// The `send` will split the packet into multiple packets if bigger than
    /// the negotiated packet size, and handle flushing to the wire in an optimal way.
    pub async fn send<E>(&mut self, header: PacketHeader, item: E) -> crate::Result<()>
    where
        E: Sized + Encode<BytesMut>,
    {
        self.send_inner(header, item, false).await
    }

    /// Send a request whose first packet carries the TDS RESETCONNECTION bit.
    /// SQL Server resets pooled-session state before executing the request.
    pub(crate) async fn send_reset<E>(&mut self, header: PacketHeader, item: E) -> crate::Result<()>
    where
        E: Sized + Encode<BytesMut>,
    {
        self.send_inner(header, item, true).await
    }

    #[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
    async fn send_inner<E>(
        &mut self,
        mut header: PacketHeader,
        item: E,
        reset_connection: bool,
    ) -> crate::Result<()>
    where
        E: Sized + Encode<BytesMut>,
    {
        self.ensure_not_poisoned()?;
        let packet_size = self.context.payload_size()?;

        let mut payload = BytesMut::new();
        item.encode(&mut payload)?;

        // Only write_to_wire marks a response pending. A local encoding
        // error must leave the next drain with nothing to cancel.
        self.poisoned = true;

        let mut first_packet = true;
        while !payload.is_empty() {
            let writable = cmp::min(payload.len(), packet_size);
            let split_payload = payload.split_to(writable);

            if reset_connection && first_packet && payload.is_empty() {
                header.set_status(PacketStatus::ResetConnectionEndOfMessage);
            } else if reset_connection && first_packet {
                header.set_status(PacketStatus::ResetConnection);
            } else if payload.is_empty() {
                header.set_status(PacketStatus::EndOfMessage);
            } else {
                header.set_status(PacketStatus::NormalMessage);
            }

            event!(
                Level::TRACE,
                "Sending a packet ({} bytes)",
                split_payload.len() + HEADER_BYTES,
            );

            self.write_to_wire(header, split_payload).await?;
            first_packet = false;
        }

        self.flush_sink().await?;
        self.poisoned = false;

        Ok(())
    }

    /// Like [`send`], but for a payload that carries a plaintext credential
    /// (the LOGIN7 packet for `AuthMethod::SqlServer`): each on-wire frame
    /// and the remaining source payload are zeroized immediately after being
    /// written, rather than left sitting in a buffer for the codec to send
    /// on its own schedule.
    ///
    /// [`send`]: #method.send
    #[allow(clippy::arithmetic_side_effects)] // RCA-ENF-3: not yet converted
    async fn send_sensitive_login(
        &mut self,
        mut header: PacketHeader,
        mut payload: Zeroizing<Vec<u8>>,
    ) -> crate::Result<()> {
        self.ensure_not_poisoned()?;
        self.poisoned = true;
        self.flushed = false;
        let packet_size = self.context.payload_size()?;
        let mut offset = 0;

        while offset < payload.len() {
            let end = cmp::min(payload.len(), offset + packet_size);

            if end == payload.len() {
                header.set_status(PacketStatus::EndOfMessage);
            } else {
                header.set_status(PacketStatus::NormalMessage);
            }

            let mut frame = Zeroizing::new(Vec::with_capacity(HEADER_BYTES + end - offset));
            header.encode(&mut *frame)?;
            frame.extend_from_slice(&payload[offset..end]);

            let size = crate::num::convert::<_, u16>(frame.len(), "packet_length")?.to_be_bytes();
            frame[2] = size[0];
            frame[3] = size[1];

            event!(Level::TRACE, "Sending a packet ({} bytes)", frame.len(),);

            (*self.transport).write_all(frame.as_slice()).await?;
            frame.zeroize();
            payload[offset..end].zeroize();
            offset = end;
        }

        (&mut *self.transport).flush().await?;
        self.poisoned = false;

        Ok(())
    }

    /// Sends a packet of data to the database.
    ///
    /// # Warning
    ///
    /// Please be sure the packet size doesn't exceed the largest allowed size
    /// dictaded by the server.
    pub(crate) async fn write_to_wire(
        &mut self,
        header: PacketHeader,
        data: BytesMut,
    ) -> crate::Result<()> {
        self.flushed = false;

        let packet = Packet::new(header, data);
        self.transport.send(packet).await?;

        Ok(())
    }

    /// Sends all pending packages to the wire.
    pub(crate) async fn flush_sink(&mut self) -> crate::Result<()> {
        self.transport.flush().await
    }

    /// Cleans the packet stream from previous use. It is important to use the
    /// whole stream before using the connection again. Flushing the stream
    /// makes sure we don't have any old data causing undefined behaviour after
    /// previous queries.
    ///
    /// If the previous request is still executing server-side (e.g. a
    /// `tokio::time::timeout`-cancelled query - prisma/tiberius#300/#79),
    /// this sends Attention [MS-TDS 2.2.1.6] first so the server stops and
    /// answers now, rather than leaving this call to wait out however long
    /// the original request would otherwise still have taken.
    ///
    /// Dropping this future is safe at any point. Either the Attention was
    /// left half-written and the connection is poisoned, or the next call
    /// resumes waiting for the same acknowledgement.
    pub async fn flush_stream(&mut self) -> crate::Result<()> {
        // A half-written previous request can't be resynchronized (not even
        // with Attention), so fail fast.
        self.ensure_not_poisoned()?;

        // An acknowledgement still due comes first, even when `flushed` is
        // set: that only says the last message read was complete, and the
        // acknowledgement may be the message after it.
        if self.attention_due.is_none() {
            if self.flushed {
                self.buf.truncate(0);
                return Ok(());
            }

            // The abandoned reader may already hold the start of the
            // in-flight message's closing DONE token in `buf`. If that DONE
            // is the Attention acknowledgement and the final packet carries
            // only its last few bytes, the tail must start from these
            // buffered bytes or the acknowledgement is missed and the drain
            // waits forever (upstream Tiberius #469's `keep_tail`).
            let mut tail = Vec::with_capacity(DONE_TOKEN_MAX_LEN);
            keep_done_tail(&mut tail, &self.buf);
            self.buf.truncate(0);

            self.attention_due = Some(tail);
            self.send_attention().await?;
        }

        // A server that never answers would otherwise hold this call, and
        // the caller's next request, forever. Bound the drain by the command
        // timeout; when it fires the rest of the response is still unread,
        // so the connection is marked unusable, as a timed-out command is.
        let timeout = self.context.command_timeout();
        let desync = self.command_desync_flag();
        let drain = std::pin::pin!(self.drain_until_attention_ack());
        let result = match timeout {
            None => drain.await,
            Some(timeout) => {
                match futures_util::future::select(drain, futures_timer::Delay::new(timeout)).await
                {
                    futures_util::future::Either::Left((res, _)) => res,
                    futures_util::future::Either::Right(((), _)) => Err(crate::Error::Io {
                        kind: io::ErrorKind::TimedOut,
                        message: format!(
                            "the server did not acknowledge the cancel (Attention) of an \
                             unfinished request within {timeout:?}; the connection can no longer \
                             be used. Change the bound with `Config::command_timeout`."
                        ),
                    }),
                }
            }
        };

        // Without the acknowledgement there is no telling whose response
        // comes next, so tell pools the connection is finished.
        if result.is_err() {
            desync.store(true, Ordering::Release);
        }
        result
    }

    /// Drains whole response messages until one ends in the DONE token that
    /// acknowledges our Attention. Deliberately packet-blind (payload is not
    /// parsed while a message is in progress), since our own abandoned read
    /// may have left the very first message misaligned for token parsing.
    /// If the original request had already completed before the server got
    /// the Attention, that unrelated response drains first (its DONE doesn't
    /// carry the Attention bit) and the acknowledgement is a distinct, later
    /// message. MS-TDS guarantees exactly one acknowledgement per Attention.
    ///
    /// All progress is kept in `attention_due`, updated between awaits, so a
    /// dropped wait resumes where it stopped.
    async fn drain_until_attention_ack(&mut self) -> crate::Result<()> {
        while self.attention_due.is_some() {
            let Some(packet) = self.try_next().await? else {
                return Err(crate::Error::Io {
                    kind: io::ErrorKind::UnexpectedEof,
                    message: "the connection closed before the server acknowledged the \
                              cancel (Attention) of an unfinished request"
                        .into(),
                });
            };

            event!(
                Level::WARN,
                "Flushing unhandled packet from the wire. Please consume your streams!",
            );

            let version = self.context.version();
            if let Some(tail) = &mut self.attention_due {
                keep_done_tail(tail, &packet.payload);
                if packet.is_last() {
                    if ends_in_attention_ack(tail, version) {
                        self.attention_due = None;
                    } else {
                        // Every later message starts empty.
                        tail.clear();
                    }
                }
            }
        }

        Ok(())
    }

    /// True if the underlying stream has no more data and is consumed
    /// completely.
    pub fn is_eof(&self) -> bool {
        self.flushed && self.buf.is_empty()
    }

    /// A message sent by the client to set up context for login. The server
    /// responds to a client PRELOGIN message with a message of packet header
    /// type 0x04 and with the packet data containing a PRELOGIN structure.
    ///
    /// This message stream is also used to wrap the TLS handshake payload if
    /// encryption is needed. In this scenario, where PRELOGIN message is
    /// transporting the TLS handshake payload, the packet data is simply the
    /// raw bytes of the TLS handshake payload.
    async fn prelogin(
        &mut self,
        encryption: EncryptionLevel,
        fed_auth_required: bool,
    ) -> crate::Result<PreloginMessage> {
        let mut msg = PreloginMessage::new();
        msg.encryption = encryption;
        msg.fed_auth_required = fed_auth_required;

        let id = self.context.next_packet_id();
        self.send(PacketHeader::pre_login(id), msg).await?;

        // The server's THREADID should be empty, but nothing here uses it, so
        // a server that fills it in is not an error.
        codec::collect_from(self).await
    }

    /// Defines the login record rules with SQL Server. Authentication with
    /// connection options.
    #[allow(clippy::too_many_arguments)]
    async fn login(
        mut self,
        auth: AuthMethod,
        encryption: EncryptionLevel,
        db: Option<String>,
        server_name: Option<String>,
        application_name: Option<String>,
        client_name: Option<String>,
        readonly: bool,
        utf8_support: bool,
        json_support: bool,
        vector_support: bool,
        packet_size: Option<u32>,
        prelogin: PreloginMessage,
    ) -> crate::Result<Self> {
        let mut login_message = LoginMessage::new();

        if let Some(db) = db {
            login_message.db_name(db);
        }

        if let Some(server_name) = server_name {
            login_message.server_name(server_name);
        }

        if let Some(app_name) = application_name {
            login_message.app_name(app_name);
        }

        if let Some(client_name) = client_name {
            login_message.hostname(client_name);
        }

        login_message.readonly(readonly);
        login_message.utf8_support(utf8_support);
        login_message.json_support(json_support);
        login_message.vector_support(vector_support);

        if let Some(size) = packet_size {
            login_message.packet_size(size);
        }

        match auth {
            #[cfg(all(windows, feature = "winauth"))]
            AuthMethod::Integrated => {
                let sspi = Negotiate::new(self.context.spn(), None)?;
                self = self.negotiate(sspi, login_message, encryption).await?;
            }
            #[cfg(all(unix, feature = "integrated-auth-gssapi"))]
            AuthMethod::Integrated => {
                let mut s = OidSet::new();
                s.add(GSS_MECH_KRB5)?;

                let client_cred = Cred::acquire(None, None, CredUsage::Initiate, Some(&s))?;

                let mut ctx = ClientCtx::new(
                    Some(client_cred),
                    Name::new(self.context.spn().as_bytes(), Some(GSS_NT_KRB5_PRINCIPAL))?,
                    CtxFlags::GSS_C_MUTUAL_FLAG | CtxFlags::GSS_C_SEQUENCE_FLAG,
                    None,
                );

                let init_token = ctx.step(None, None)?;

                login_message.integrated_security(Some(Vec::from(init_token.unwrap().deref())));

                let id = self.context.next_packet_id();
                self.send(PacketHeader::login(id), login_message).await?;

                self = self.post_login_encryption(encryption);

                let auth_bytes = self.flush_sspi().await?;

                let next_token = match ctx.step(Some(auth_bytes.as_ref()), None)? {
                    Some(response) => {
                        event!(Level::TRACE, response_len = response.len());
                        TokenSspi::new(Vec::from(response.deref()))
                    }
                    None => {
                        event!(Level::TRACE, response_len = 0);
                        TokenSspi::new(Vec::new())
                    }
                };

                let id = self.context.next_packet_id();
                let header = PacketHeader::sspi(id);

                self.send(header, next_token).await?;
            }
            // Pure-Rust NTLM via the `sspi` crate: an alternative to
            // `integrated-auth-gssapi` for Unix that doesn't need a real
            // Kerberos ticket cache, at the cost of only supporting
            // explicit Windows/NTLM credentials (`AuthMethod::Windows`),
            // not the current-user `AuthMethod::Integrated` GSSAPI provides.
            #[cfg(all(unix, feature = "sspi-rs"))]
            AuthMethod::Windows(auth) => {
                let mut ntlm = Ntlm::new();

                let username = Username::new(&auth.user, auth.domain.as_deref())
                    .map_err(|e| crate::Error::SspiRs(e.to_string()))?;

                // `sspi::secret::Secret<String>` zeroizes its own contents
                // on drop, same as `auth.password` (a `Zeroizing<String>`)
                // does its own - both copies stay protected.
                let identity = AuthIdentity {
                    username,
                    password: auth.password.to_string().into(),
                };

                let mut creds = ntlm
                    .acquire_credentials_handle()
                    .with_credential_use(CredentialUse::Outbound)
                    .with_auth_data(&identity)
                    .execute(&mut ntlm)?;

                let spn = self.context.spn().to_string();

                let mut input = vec![SecurityBuffer::new(Vec::new(), BufferType::Token)];
                let mut output = vec![SecurityBuffer::new(Vec::new(), BufferType::Token)];

                let mut builder = ntlm
                    .initialize_security_context()
                    .with_credentials_handle(&mut creds.credentials_handle)
                    .with_context_requirements(
                        ClientRequestFlags::CONFIDENTIALITY | ClientRequestFlags::ALLOCATE_MEMORY,
                    )
                    .with_target_data_representation(DataRepresentation::Native)
                    .with_target_name(&spn)
                    .with_input(&mut input)
                    .with_output(&mut output);

                ntlm.initialize_security_context_impl(&mut builder)?
                    .resolve_to_result()?;

                login_message.integrated_security(Some(output[0].buffer.clone()));

                let id = self.context.next_packet_id();
                self.send(PacketHeader::login(id), login_message).await?;

                self = self.post_login_encryption(encryption);

                let sspi_bytes = self.flush_sspi().await?;

                let mut input = vec![SecurityBuffer::new(
                    sspi_bytes.as_ref().to_vec(),
                    BufferType::Token,
                )];
                let mut output = vec![SecurityBuffer::new(Vec::new(), BufferType::Token)];

                let mut builder = ntlm
                    .initialize_security_context()
                    .with_credentials_handle(&mut creds.credentials_handle)
                    .with_context_requirements(
                        ClientRequestFlags::CONFIDENTIALITY | ClientRequestFlags::ALLOCATE_MEMORY,
                    )
                    .with_target_data_representation(DataRepresentation::Native)
                    .with_target_name(&spn)
                    .with_input(&mut input)
                    .with_output(&mut output);

                ntlm.initialize_security_context_impl(&mut builder)?
                    .resolve_to_result()?;

                event!(Level::TRACE, authenticate_len = output[0].buffer.len());

                let id = self.context.next_packet_id();
                let header = PacketHeader::sspi(id);

                self.send(header, TokenSspi::new(output[0].buffer.clone()))
                    .await?;
            }
            #[cfg(all(windows, feature = "winauth"))]
            AuthMethod::Windows(auth) => {
                // SSPI copies the credentials into its own handle. The
                // UTF-16 copy made for the call is wiped when
                // `Negotiate::new` returns, and `auth.password` (a
                // `Zeroizing<String>`) when `auth` drops.
                let account = Account {
                    user: &auth.user,
                    domain: auth.domain.as_deref(),
                    password: auth.password.as_str(),
                };
                let sspi = Negotiate::new(self.context.spn(), Some(account))?;
                self = self.negotiate(sspi, login_message, encryption).await?;
            }
            AuthMethod::None => {
                let id = self.context.next_packet_id();
                self.send(PacketHeader::login(id), login_message).await?;
                self = self.post_login_encryption(encryption);
            }
            AuthMethod::SqlServer(auth) => {
                let (user, mut password) = auth.into_credentials();

                login_message.user_name(user);
                login_message.password(password.as_str());
                let payload = login_message.encode_to_vec()?;
                password.zeroize();

                let id = self.context.next_packet_id();
                self.send_sensitive_login(PacketHeader::login(id), payload)
                    .await?;
                self = self.post_login_encryption(encryption);
            }
            AuthMethod::AADToken(token) => {
                // Same zeroizing send path as SQL auth: the bearer token used
                // to go through `send`, leaving copies in the codec's
                // never-wiped BytesMut (ported from upstream Tiberius 3e6afc3).
                login_message.aad_token(token.as_str(), prelogin.fed_auth_required, prelogin.nonce);
                let payload = login_message.encode_to_vec()?;
                drop(token);

                let id = self.context.next_packet_id();
                self.send_sensitive_login(PacketHeader::login(id), payload)
                    .await?;
                self = self.post_login_encryption(encryption);
            }
        }

        Ok(self)
    }

    /// A Windows login through SSPI `Negotiate`: the first token goes in
    /// the login message, then tokens are exchanged (in SSPI packets) until
    /// the context is complete, at most `negotiate::MAX_ROUNDS` steps.
    /// Kerberos with mutual authentication completes on the server's first
    /// answer, NTLM after our third message. The LOGINACK that follows is
    /// read by the caller's `flush_done`. Ported from upstream Tiberius #465.
    #[cfg(all(windows, feature = "winauth"))]
    async fn negotiate(
        mut self,
        mut sspi: Negotiate,
        mut login_message: LoginMessage<'_>,
        encryption: EncryptionLevel,
    ) -> crate::Result<Self> {
        let mut step = sspi.step(None)?;
        login_message.integrated_security(Some(std::mem::take(&mut step.token)));
        let id = self.context.next_packet_id();
        self.send(PacketHeader::login(id), login_message).await?;
        self = self.post_login_encryption(encryption);

        while !step.done {
            let answer = self.flush_sspi().await?;
            step = sspi.step(Some(answer.as_ref()))?;
            event!(
                Level::TRACE,
                sspi_response_len = step.token.len(),
                done = step.done
            );
            // A server message that ends with its SSPI token waits for our
            // answer, even an empty one: NTLM inside SPNEGO can end with the
            // server's mechListMIC, which completes our context with nothing
            // left to send (upstream saw it with an integrated login to a
            // SQL Server on the same machine). Microsoft's drivers always
            // answer it. An SSPI token followed by the LOGINACK in the same
            // message wants none.
            if !step.token.is_empty() || self.is_eof() {
                let id = self.context.next_packet_id();
                let token = TokenSspi::new(std::mem::take(&mut step.token));
                self.send(PacketHeader::sspi(id), token).await?;
            }
        }
        Ok(self)
    }

    /// Implements the TLS handshake with the SQL Server.
    #[cfg(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    ))]
    async fn tls_handshake(
        self,
        config: &Config,
        encryption: EncryptionLevel,
    ) -> crate::Result<Self> {
        match encryption {
            EncryptionLevel::NotSupported => {
                event!(
                    Level::WARN,
                    "TLS encryption is not enabled. All traffic including the login credentials are not encrypted."
                );

                Ok(self)
            }
            // The TLS handshake for Strict mode already happened in
            // `Connection::connect`, before PRELOGIN was even sent - the
            // transport is already `MaybeTlsStream::Tls` here, so calling
            // `transport.into_inner()` and matching on `Raw` below (like
            // every other encryption level does) would hit the
            // `unreachable!()` arm.
            EncryptionLevel::Strict => {
                event!(
                    Level::TRACE,
                    "Already inside a TLS session from the Strict-mode pre-PRELOGIN handshake; nothing more to do."
                );

                Ok(self)
            }
            EncryptionLevel::Off | EncryptionLevel::On | EncryptionLevel::Required => {
                event!(Level::DEBUG, "Performing a TLS handshake");

                let Self {
                    transport,
                    context,
                    command_desync,
                    attention_due,
                    ..
                } = self;
                let mut stream = match transport.into_inner() {
                    MaybeTlsStream::Raw(tcp) => {
                        create_tls_stream(config, TlsPreloginWrapper::new(tcp)).await?
                    }
                    _ => unreachable!(),
                };

                stream.get_mut().handshake_complete();
                event!(Level::DEBUG, "TLS handshake successful");

                let transport = Framed::new(MaybeTlsStream::Tls(Box::new(stream)), PacketCodec);

                Ok(Self {
                    transport,
                    context,
                    flushed: false,
                    buf: BytesMut::new(),
                    poisoned: false,
                    command_desync,
                    attention_due,
                })
            }
        }
    }

    /// Implements the TLS handshake with the SQL Server.
    #[cfg(not(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )))]
    async fn tls_handshake(self, _: &Config, encryption: EncryptionLevel) -> crate::Result<Self> {
        match encryption {
            EncryptionLevel::NotSupported => {
                event!(
                    Level::WARN,
                    "TLS encryption is not enabled. All traffic including the login credentials are not encrypted."
                );

                Ok(self)
            }
            // Server demanded encryption in PRELOGIN; refuse before sending LOGIN7.
            EncryptionLevel::Off
            | EncryptionLevel::On
            | EncryptionLevel::Required
            | EncryptionLevel::Strict => {
                Err(crate::Error::Tls(
                    "TLS encryption was requested (or negotiated with the server), but no TLS feature (rustls, rustls-no-provider, native-tls, or vendored-openssl) is enabled".into(),
                ))
            }
        }
    }

    pub(crate) async fn close(mut self) -> crate::Result<()> {
        self.transport.close().await
    }
}

/// A `DONE`/`DONEPROC`/`DONEINPROC` token's fixed trailing layout [MS-TDS
/// 2.2.7.5/2.2.7.6/2.2.7.7]: 1-byte type, 2-byte status, 2-byte curcmd,
/// then a row count whose width depends on the negotiated TDS version -
/// 8 bytes from 7.2 onward, 4 before that. `DONE_TOKEN_MAX_LEN` is the
/// wider (7.2+) case.
const DONE_TOKEN_MAX_LEN: usize = 1 + 2 + 2 + 8;

/// The `DONE_ATTN` bit [MS-TDS 2.2.7.5] in a `DONE`-family token's status
/// field - set when this token is the server's acknowledgement of a
/// client-sent Attention signal, rather than a normal completion.
const DONE_STATUS_ATTENTION: u16 = 1 << 5;

/// Appends `bytes` to `tail`, keeping only the last [`DONE_TOKEN_MAX_LEN`]
/// bytes: all [`ends_in_attention_ack`] needs, however long the message.
fn keep_done_tail(tail: &mut Vec<u8>, bytes: &[u8]) {
    tail.extend_from_slice(bytes);
    if let Some(excess) = tail.len().checked_sub(DONE_TOKEN_MAX_LEN) {
        tail.drain(..excess);
    }
}

/// True if `tail` - the last bytes of a fully-drained response message,
/// however much of it was actually captured (see [`DONE_TOKEN_MAX_LEN`]) -
/// ends in a `DONE`-family token with the `DONE_ATTN` bit set. Every TDS
/// response message ends in exactly one such token, so this only needs to
/// look at the tail, regardless of anything before it - deliberately
/// robust against the message's own start being misaligned, which
/// packet-blind draining doesn't rule out.
fn ends_in_attention_ack(tail: &[u8], version: FeatureLevel) -> bool {
    let done_len = 1 + 2 + 2 + usize::from(version.done_row_count_bytes());

    let Some(done) = tail.len().checked_sub(done_len).map(|start| &tail[start..]) else {
        return false;
    };

    let is_done_family_token = matches!(done[0], 0xFD..=0xFF);
    let status = u16::from_le_bytes([done[1], done[2]]);

    is_done_family_token && status & DONE_STATUS_ATTENTION != 0
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Stream for Connection<S> {
    type Item = crate::Result<Packet>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();

        match ready!(this.transport.try_poll_next_unpin(cx)) {
            Some(Ok(packet)) => {
                this.flushed = packet.is_last();
                Poll::Ready(Some(Ok(packet)))
            }
            Some(Err(e)) => Poll::Ready(Some(Err(e))),
            None => Poll::Ready(None),
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> futures_util::io::AsyncRead for Connection<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut task::Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let mut this = self.get_mut();
        let size = buf.len();

        if this.buf.len() < size {
            while let Some(item) = ready!(Pin::new(&mut this).try_poll_next(cx)) {
                match item {
                    Ok(packet) => {
                        let (_, payload) = packet.into_parts();
                        this.buf.extend_from_slice(&payload);

                        if this.buf.len() >= size {
                            break;
                        }
                    }
                    Err(e) => {
                        return Poll::Ready(Err(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            e.to_string(),
                        )))
                    }
                }
            }

            // Got EOF before having all the data.
            if this.buf.len() < size {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "No more packets in the wire",
                )));
            }
        }

        buf.copy_from_slice(this.buf.split_to(size).as_ref());
        Poll::Ready(Ok(size))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> SqlReadBytes for Connection<S> {
    /// Hex dump of the current buffer.
    fn debug_buffer(&self) {
        dbg!(self.buf.as_ref().hex_dump());
    }

    /// The current execution context.
    fn context(&self) -> &Context {
        &self.context
    }

    /// A mutable reference to the current execution context.
    fn context_mut(&mut self) -> &mut Context {
        &mut self.context
    }
}

/// Runs `fut`, failing with an `Io` error of kind `TimedOut` if it doesn't
/// finish within `timeout` (`None` runs it unbounded). `futures-timer`'s
/// `Delay` is runtime-agnostic. Ported from upstream Tiberius 2c63330.
async fn with_optional_timeout<F, T>(
    timeout: Option<std::time::Duration>,
    fut: F,
) -> crate::Result<T>
where
    F: std::future::Future<Output = crate::Result<T>>,
{
    let Some(timeout) = timeout else {
        return fut.await;
    };

    let fut = std::pin::pin!(fut);
    match futures_util::future::select(fut, futures_timer::Delay::new(timeout)).await {
        futures_util::future::Either::Left((res, _)) => res,
        futures_util::future::Either::Right(((), _)) => Err(crate::Error::Io {
            kind: io::ErrorKind::TimedOut,
            message: format!(
                "the connection handshake (PRELOGIN, TLS negotiation and login) did not \
                 complete within {timeout:?}: the server accepted the TCP connection but \
                 stalled or answered too slowly. Enable `tracing` at DEBUG to see the last \
                 stage reached, or change the bound with `Config::handshake_timeout`."
            ),
        }),
    }
}

/// A connection whose server side is `wire`, already framed as TDS packets,
/// for the fuzz entry point in `src/fuzz.rs`.
#[cfg(feature = "fuzzing")]
impl Connection<futures_util::io::Cursor<Vec<u8>>> {
    pub(crate) fn from_server_bytes(wire: Vec<u8>) -> Self {
        Connection {
            transport: Framed::new(
                MaybeTlsStream::Raw(futures_util::io::Cursor::new(wire)),
                PacketCodec,
            ),
            flushed: false,
            context: Context::new(),
            buf: BytesMut::new(),
            poisoned: false,
            command_desync: Arc::new(AtomicBool::new(false)),
            attention_due: None,
        }
    }
}

/// An in-memory connection for tests that must prove a request is rejected
/// before anything is written to the wire.
#[cfg(test)]
impl Connection<futures_util::io::Cursor<Vec<u8>>> {
    pub(crate) fn in_memory() -> Self {
        Connection::from_test_stream(futures_util::io::Cursor::new(Vec::new()))
    }

    /// Bytes the transport has received so far.
    pub(crate) fn bytes_written(&self) -> usize {
        match std::ops::Deref::deref(&self.transport) {
            MaybeTlsStream::Raw(cursor) => cursor.get_ref().len(),
            #[allow(unreachable_patterns)]
            _ => usize::MAX,
        }
    }
}

#[cfg(test)]
impl<S: AsyncRead + AsyncWrite + Unpin + Send> Connection<S> {
    pub(crate) fn from_test_stream(stream: S) -> Self {
        Connection {
            transport: Framed::new(MaybeTlsStream::Raw(stream), PacketCodec),
            // Nothing is pending to drain, so `flush_stream` is a no-op.
            flushed: true,
            context: Context::new(),
            buf: BytesMut::new(),
            poisoned: false,
            command_desync: Arc::new(AtomicBool::new(false)),
            attention_due: None,
        }
    }
}

#[cfg(test)]
mod timeout_tests {
    use super::*;
    use crate::tds::codec::{
        BaseMetaDataColumn, BatchRequest, FixedLenType, MetaDataColumn, TokenColMetaData, TypeInfo,
    };
    use crate::tds::stream::ReceivedToken;
    use crate::{PacketType, TokenType};
    use bytes::BufMut;
    use enumflags2::BitFlags;
    use futures_util::{io::AsyncReadExt, StreamExt, TryStreamExt};
    use std::borrow::Cow;
    use std::time::Duration;

    fn memory_connection() -> Connection<futures_util::io::Cursor<Vec<u8>>> {
        Connection {
            transport: Framed::new(
                MaybeTlsStream::Raw(futures_util::io::Cursor::new(Vec::new())),
                PacketCodec,
            ),
            flushed: false,
            context: Context::new(),
            buf: BytesMut::new(),
            poisoned: false,
            command_desync: Arc::new(AtomicBool::new(false)),
            attention_due: None,
        }
    }

    fn incoming_connection(payload: &[u8]) -> Connection<futures_util::io::Cursor<Vec<u8>>> {
        let length = (HEADER_BYTES + payload.len()) as u16;
        let mut wire = vec![
            PacketType::TabularResult as u8,
            PacketStatus::EndOfMessage as u8,
            (length >> 8) as u8,
            length as u8,
            0,
            0,
            1,
            0,
        ];
        wire.extend_from_slice(payload);
        Connection {
            transport: Framed::new(
                MaybeTlsStream::Raw(futures_util::io::Cursor::new(wire)),
                PacketCodec,
            ),
            flushed: false,
            context: Context::new(),
            buf: BytesMut::new(),
            poisoned: false,
            command_desync: Arc::new(AtomicBool::new(false)),
            attention_due: None,
        }
    }

    #[tokio::test]
    async fn a_stalled_future_times_out() {
        let err = with_optional_timeout(
            Some(Duration::from_millis(20)),
            std::future::pending::<crate::Result<()>>(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(
                err,
                crate::Error::Io {
                    kind: std::io::ErrorKind::TimedOut,
                    ..
                }
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn results_pass_through_and_none_is_unbounded() {
        let ok = with_optional_timeout(Some(Duration::from_secs(5)), async { Ok(7) }).await;
        assert_eq!(ok.unwrap(), 7);
        let err = with_optional_timeout(None, async {
            Err::<(), _>(crate::Error::Protocol("x".into()))
        })
        .await;
        assert!(matches!(err, Err(crate::Error::Protocol(_))));
    }

    #[test]
    fn poison_desync_context_and_debug_helpers_are_observable() {
        let mut connection = memory_connection();
        connection.buf.extend_from_slice(b"secret row");
        let shown = format!("{connection:?}");
        assert!(shown.contains("Connection"));
        assert!(shown.contains("buf_len: 10"), "{shown}");
        assert!(
            !shown.contains("73 65 63") && !shown.contains("secret"),
            "{shown}"
        );
        connection.buf.clear();

        assert!(!connection.is_broken());
        connection.poison();
        assert!(matches!(
            connection.ensure_not_poisoned(),
            Err(crate::Error::Protocol(_))
        ));
        assert!(connection.is_broken());
        connection.unpoison();
        assert!(connection.ensure_not_poisoned().is_ok());
        assert!(!connection.is_broken());

        let flag = connection.command_desync_flag();
        flag.store(true, Ordering::Release);
        assert!(matches!(
            connection.ensure_not_poisoned(),
            Err(crate::Error::Protocol(_))
        ));
        assert!(connection.is_broken());
        flag.store(false, Ordering::Release);

        connection.context_mut().set_packet_size(512);
        assert_eq!(connection.context().packet_size(), 512);
        connection.debug_buffer();
    }

    /// A transport for `flush_stream` tests: writes (the Attention packet)
    /// are discarded, reads serve `script`, then either EOF or, with
    /// `then_pending`, a server that never answers.
    struct ScriptedIo {
        script: futures_util::io::Cursor<Vec<u8>>,
        then_pending: bool,
    }

    impl futures_util::io::AsyncRead for ScriptedIo {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut task::Context<'_>,
            buf: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            let this = &mut *self;
            match Pin::new(&mut this.script).poll_read(cx, buf) {
                Poll::Ready(Ok(0)) if this.then_pending => Poll::Pending,
                other => other,
            }
        }
    }

    impl futures_util::io::AsyncWrite for ScriptedIo {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut task::Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut task::Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut task::Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    fn packet(last: bool, payload: &[u8]) -> Vec<u8> {
        let length = u16::try_from(HEADER_BYTES + payload.len()).unwrap();
        let status = if last {
            PacketStatus::EndOfMessage
        } else {
            PacketStatus::NormalMessage
        };
        let mut wire = vec![PacketType::TabularResult as u8, status as u8];
        wire.extend_from_slice(&length.to_be_bytes());
        wire.extend_from_slice(&[0, 0, 1, 0]);
        wire.extend_from_slice(payload);
        wire
    }

    fn done(status: u16) -> Vec<u8> {
        let mut token = vec![TokenType::Done as u8];
        token.extend_from_slice(&status.to_le_bytes());
        token.extend_from_slice(&0u16.to_le_bytes());
        token.extend_from_slice(&0u64.to_le_bytes());
        token
    }

    /// A connection whose previous response is unfinished (`flushed` false),
    /// with `buffered` already pulled from the wire by the abandoned reader.
    fn unfinished(buffered: &[u8], wire: Vec<u8>, then_pending: bool) -> Connection<ScriptedIo> {
        Connection {
            transport: Framed::new(
                MaybeTlsStream::Raw(ScriptedIo {
                    script: futures_util::io::Cursor::new(wire),
                    then_pending,
                }),
                PacketCodec,
            ),
            flushed: false,
            context: Context::new(),
            buf: BytesMut::from(buffered),
            poisoned: false,
            command_desync: Arc::new(AtomicBool::new(false)),
            attention_due: None,
        }
    }

    #[tokio::test]
    async fn flush_drains_until_a_separate_attention_ack_message() {
        // Upstream #459: the in-flight response ends with DONE_ERROR, and the
        // acknowledgement arrives as its own, later message.
        let mut wire = packet(true, &done(0x0002));
        wire.extend(packet(true, &done(DONE_STATUS_ATTENTION)));
        let mut connection = unfinished(&[], wire, true);
        tokio::time::timeout(Duration::from_secs(5), connection.flush_stream())
            .await
            .expect("drain finished")
            .unwrap();
        assert!(connection.ensure_not_poisoned().is_ok());
    }

    #[tokio::test]
    async fn flush_finds_an_ack_split_across_buffered_and_final_bytes() {
        // The ack DONE ends the in-flight message, but the abandoned reader
        // already buffered its first 10 bytes and the final packet carries
        // only the last 3. Before, the tail started empty, the ack was
        // missed, and the drain waited forever for another message.
        let ack = done(DONE_STATUS_ATTENTION);
        let (buffered, rest) = ack.split_at(10);
        let mut connection = unfinished(buffered, packet(true, rest), true);
        tokio::time::timeout(Duration::from_secs(5), connection.flush_stream())
            .await
            .expect("drain must not wait for a second message")
            .unwrap();
    }

    #[tokio::test]
    async fn flush_reports_a_connection_closed_before_the_ack() {
        // Before, a closed transport ended the drain with Ok(()).
        let mut connection = unfinished(&[], packet(true, &done(0)), false);
        let err = connection.flush_stream().await.unwrap_err();
        assert!(
            matches!(
                err,
                crate::Error::Io {
                    kind: io::ErrorKind::UnexpectedEof,
                    ..
                }
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn flush_gives_up_after_the_command_timeout_and_marks_the_connection() {
        let mut connection = unfinished(&[], Vec::new(), true);
        connection
            .context_mut()
            .set_command_timeout(Some(Duration::from_millis(30)));
        let err = tokio::time::timeout(Duration::from_secs(5), connection.flush_stream())
            .await
            .expect("drain must be bounded")
            .unwrap_err();
        assert!(
            matches!(
                err,
                crate::Error::Io {
                    kind: io::ErrorKind::TimedOut,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(connection.ensure_not_poisoned().is_err());
    }

    #[tokio::test]
    async fn a_connection_closed_before_the_ack_is_broken() {
        let mut connection = unfinished(&[], packet(true, &done(0)), false);
        connection.flush_stream().await.unwrap_err();
        assert!(connection.is_broken());
        assert!(connection.flush_stream().await.is_err());
    }

    /// Serves its script one byte per read and records what is written. Every
    /// other read, write and flush is `Pending` first, so a future polled `n`
    /// times and dropped stops at the `n`th await point.
    struct StutteringIo {
        script: std::collections::VecDeque<u8>,
        written: Vec<u8>,
        ready: bool,
    }

    impl StutteringIo {
        fn stutter(&mut self, cx: &mut task::Context<'_>) -> Poll<()> {
            self.ready = !self.ready;
            if self.ready {
                return Poll::Ready(());
            }
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }

    impl futures_util::io::AsyncRead for StutteringIo {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut task::Context<'_>,
            buf: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            ready!(self.stutter(cx));
            match self.script.pop_front() {
                Some(byte) => {
                    buf[0] = byte;
                    Poll::Ready(Ok(1))
                }
                None => Poll::Ready(Ok(0)),
            }
        }
    }

    impl futures_util::io::AsyncWrite for StutteringIo {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut task::Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            ready!(self.stutter(cx));
            self.written.push(buf[0]);
            Poll::Ready(Ok(1))
        }
        fn poll_flush(
            mut self: Pin<&mut Self>,
            cx: &mut task::Context<'_>,
        ) -> Poll<io::Result<()>> {
            self.stutter(cx).map(Ok)
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut task::Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn interrupted_bulk_send_cannot_be_resumed_or_finalized() {
        use crate::{BulkLoadRequest, ColumnData, TokenRow};
        use futures_util::FutureExt;

        for finalize in [false, true] {
            let mut connection = Connection {
                transport: Framed::new(
                    MaybeTlsStream::Raw(StutteringIo {
                        script: packet(true, &done(0)).into(),
                        written: Vec::new(),
                        ready: false,
                    }),
                    PacketCodec,
                ),
                flushed: true,
                context: Context::new(),
                buf: BytesMut::new(),
                poisoned: false,
                command_desync: Arc::new(AtomicBool::new(false)),
                attention_due: None,
            };
            connection.context.set_packet_size(512);
            let column = MetaDataColumn {
                col_name: "v".into(),
                base: BaseMetaDataColumn {
                    flags: BitFlags::empty(),
                    ty: TypeInfo::FixedLen(FixedLenType::Int4),
                },
            };
            let mut req = BulkLoadRequest::new(&mut connection, vec![column], "t").unwrap();
            let row = || {
                let mut row = TokenRow::new();
                row.push(ColumnData::I32(Some(1)));
                row
            };
            // The first packet writes one byte then stalls. Drop only the future.
            assert!((0..128).any(|_| match req.send(row()).now_or_never() {
                None => true,
                Some(result) => {
                    result.unwrap();
                    false
                }
            }));
            let result = if finalize {
                req.finalize().await.map(|_| ())
            } else {
                let result = req.send(row()).await;
                drop(req);
                result
            };
            assert!(
                matches!(result, Err(crate::Error::Protocol(_))),
                "{result:?}"
            );
            assert!(connection.is_broken());
            #[allow(irrefutable_let_patterns)]
            let MaybeTlsStream::Raw(io) = std::ops::Deref::deref(&connection.transport) else {
                unreachable!()
            };
            assert_eq!(io.written.len(), 1);
        }
    }

    // CANCEL-7: drop the drain at every await point, then once more at every
    // later one. The connection must end up either broken or exactly at the
    // next request's response, having sent one Attention.
    #[tokio::test]
    async fn a_drain_dropped_at_any_await_point_resumes_or_is_broken() {
        // The abandoned response in two packets, the acknowledgement as its
        // own message with its DONE split over two packets, then a response
        // that belongs to the next request.
        let ack = done(DONE_STATUS_ATTENTION);
        let next = done(0x0010);
        let mut wire = packet(false, &[0xaa; 20]);
        wire.extend(packet(true, &done(0)));
        wire.extend(packet(false, &ack[..6]));
        wire.extend(packet(true, &ack[6..]));
        wire.extend(packet(true, &next));

        let connection = || Connection {
            transport: Framed::new(
                MaybeTlsStream::Raw(StutteringIo {
                    script: wire.iter().copied().collect(),
                    written: Vec::new(),
                    ready: true,
                }),
                PacketCodec,
            ),
            flushed: false,
            context: Context::new(),
            buf: BytesMut::new(),
            poisoned: false,
            command_desync: Arc::new(AtomicBool::new(false)),
            attention_due: None,
        };

        /// Polls the drain up to `polls` times, then drops it.
        fn interrupt(connection: &mut Connection<StutteringIo>, polls: usize) -> bool {
            use std::future::Future;
            let mut cx = task::Context::from_waker(task::Waker::noop());
            let mut drain = std::pin::pin!(connection.flush_stream());
            (0..polls).any(|_| drain.as_mut().poll(&mut cx).is_ready())
        }

        let (mut resumed, mut broken, mut finished) = (0, 0, false);
        for first in 1.. {
            if finished {
                break;
            }
            for second in [0, 1, 2, 7, 40] {
                let mut connection = connection();
                finished = interrupt(&mut connection, first);
                if !finished && !connection.is_broken() {
                    interrupt(&mut connection, second);
                }
                if connection.is_broken() {
                    assert!(connection.flush_stream().await.is_err());
                    broken += 1;
                    continue;
                }

                connection.flush_stream().await.unwrap();
                assert!(!connection.is_broken());
                assert!(connection.attention_due.is_none());

                let response = connection.try_next().await.unwrap().unwrap();
                assert_eq!(response.payload.as_ref(), next, "polls {first}, {second}");

                // Without a TLS backend, `Raw` is the only variant.
                #[allow(irrefutable_let_patterns)]
                let MaybeTlsStream::Raw(io) = std::ops::Deref::deref(&connection.transport) else {
                    unreachable!("the test transport has no TLS");
                };
                assert_eq!(io.written.len(), HEADER_BYTES, "one Attention");
                assert_eq!(io.written[0], PacketType::AttentionSignal as u8);
                resumed += 1;
            }
        }
        assert!(resumed > 100, "{resumed}");
        assert!(broken > 0, "{broken}");
    }

    #[test]
    fn done_tail_keeps_only_the_last_token_length() {
        let mut tail = Vec::new();
        keep_done_tail(&mut tail, &[1; 5]);
        assert_eq!(tail.len(), 5);
        keep_done_tail(&mut tail, &[2; 20]);
        assert_eq!(tail, vec![2; DONE_TOKEN_MAX_LEN]);
    }

    #[test]
    fn attention_ack_detection_checks_length_family_and_status() {
        let mut modern = vec![0xaa, TokenType::Done as u8];
        modern.extend_from_slice(&DONE_STATUS_ATTENTION.to_le_bytes());
        modern.extend_from_slice(&0u16.to_le_bytes());
        modern.extend_from_slice(&0u64.to_le_bytes());
        assert!(ends_in_attention_ack(&modern, FeatureLevel::SqlServerN));

        modern[2] = 0;
        assert!(!ends_in_attention_ack(&modern, FeatureLevel::SqlServerN));
        modern[1] = TokenType::Row as u8;
        modern[2] = DONE_STATUS_ATTENTION as u8;
        assert!(!ends_in_attention_ack(&modern, FeatureLevel::SqlServerN));
        assert!(!ends_in_attention_ack(
            &[TokenType::Done as u8],
            FeatureLevel::SqlServerN
        ));

        let mut legacy = vec![TokenType::DoneProc as u8];
        legacy.extend_from_slice(&DONE_STATUS_ATTENTION.to_le_bytes());
        legacy.extend_from_slice(&0u16.to_le_bytes());
        legacy.extend_from_slice(&0u32.to_le_bytes());
        assert!(ends_in_attention_ack(&legacy, FeatureLevel::SqlServer2000));
    }

    #[cfg(not(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )))]
    #[tokio::test]
    async fn encryption_requests_without_a_backend_fail_before_prelogin() {
        for level in [
            EncryptionLevel::Off,
            EncryptionLevel::On,
            EncryptionLevel::Required,
            EncryptionLevel::Strict,
        ] {
            let mut config = Config::new();
            config.encryption(level);
            let mut transport = futures_util::io::Cursor::new(Vec::new());
            let result = Connection::connect(config, &mut transport).await;
            assert!(matches!(result, Err(crate::Error::Tls(_))), "{level:?}");
            assert!(transport.get_ref().is_empty(), "{level:?}");
        }
    }

    #[cfg(not(any(
        feature = "rustls-no-provider",
        feature = "native-tls",
        feature = "vendored-openssl"
    )))]
    #[tokio::test]
    async fn server_required_encryption_without_a_backend_fails_before_login() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio_util::compat::TokioAsyncWriteCompatExt;

        for server_enc in [0x00u8, 0x01, 0x03] {
            let (client_io, mut server_io) = tokio::io::duplex(4096);
            let server = tokio::spawn(async move {
                let mut header = [0u8; HEADER_BYTES];
                server_io.read_exact(&mut header).await.unwrap();
                let total_len = usize::from(u16::from_be_bytes([header[2], header[3]]));
                let mut body = vec![0u8; total_len - HEADER_BYTES];
                server_io.read_exact(&mut body).await.unwrap();

                let response = [
                    0x04, 0x01, 0x00, 0x0f, 0x00, 0x00, 0x01,
                    0x00, // TDS PRELOGIN header (len=15)
                    0x01, 0x00, 0x06, 0x00, 0x01, 0xff,
                    server_enc, // ENCRYPTION field + term + byte
                ];
                server_io.write_all(&response).await.unwrap();
                server_io.flush().await.unwrap();

                let mut trailing = Vec::new();
                server_io.read_to_end(&mut trailing).await.unwrap();
                trailing
            });

            let mut config = Config::new();
            config.encryption(EncryptionLevel::NotSupported);
            config.authentication(AuthMethod::sql_server("sa", "TopSecret123!"));

            let result = Connection::connect(config, client_io.compat_write()).await;
            assert!(
                matches!(result, Err(crate::Error::Tls(ref msg)) if msg.contains("no TLS feature")),
                "server_enc = {server_enc:#04x}, result = {result:?}"
            );
            drop(result);

            let trailing = server.await.unwrap();
            assert!(
                trailing.is_empty(),
                "expected zero post-PRELOGIN bytes (no LOGIN7) for server_enc={server_enc:#04x}, got {} bytes",
                trailing.len()
            );
        }
    }

    #[tokio::test]
    async fn no_op_tls_paths_preserve_the_connection() {
        let config = Config::new();
        let connection = memory_connection()
            .tls_handshake(&config, EncryptionLevel::NotSupported)
            .await
            .unwrap();

        #[cfg(any(
            feature = "rustls-no-provider",
            feature = "native-tls",
            feature = "vendored-openssl"
        ))]
        {
            let connection = connection
                .tls_handshake(&config, EncryptionLevel::Strict)
                .await
                .unwrap();
            let connection = connection.post_login_encryption(EncryptionLevel::On);
            assert!(!connection.poisoned);
        }

        #[cfg(not(any(
            feature = "rustls-no-provider",
            feature = "native-tls",
            feature = "vendored-openssl"
        )))]
        assert!(matches!(
            connection
                .tls_handshake(&config, EncryptionLevel::Strict)
                .await,
            Err(crate::Error::Tls(_))
        ));

        let connection = memory_connection().post_login_encryption(EncryptionLevel::Off);
        assert!(!connection.poisoned);
    }

    #[tokio::test]
    async fn packet_decode_errors_become_broken_pipe_reads() {
        let mut connection = memory_connection();
        connection.transport = Framed::new(
            MaybeTlsStream::Raw(futures_util::io::Cursor::new(vec![0; HEADER_BYTES])),
            PacketCodec,
        );
        let mut byte = [0u8; 1];
        let error = connection.read_exact(&mut byte).await.unwrap_err();
        assert_eq!(io::ErrorKind::BrokenPipe, error.kind());
    }

    #[tokio::test]
    async fn token_stream_dispatches_return_order_feature_and_skipped_browse_tokens() {
        let payload = [
            TokenType::ColInfo as u8,
            2,
            0,
            0xaa,
            0xbb,
            TokenType::ReturnStatus as u8,
            42,
            0,
            0,
            0,
            TokenType::Order as u8,
            4,
            0,
            1,
            0,
            3,
            0,
            TokenType::Sspi as u8,
            2,
            0,
            0x11,
            0x22,
            TokenType::FeatureExtAck as u8,
            crate::FEA_EXT_TERMINATOR,
        ];
        let mut connection = incoming_connection(&payload);
        let mut tokens = TokenStream::new(&mut connection).try_unfold();

        assert!(matches!(
            tokens.try_next().await.unwrap(),
            Some(ReceivedToken::ReturnStatus(42))
        ));
        let Some(ReceivedToken::Order(order)) = tokens.try_next().await.unwrap() else {
            panic!("expected ORDER");
        };
        assert_eq!(vec![1, 3], order.column_indexes);
        let Some(ReceivedToken::Sspi(sspi)) = tokens.try_next().await.unwrap() else {
            panic!("expected SSPI");
        };
        assert_eq!(sspi.as_ref(), &[0x11, 0x22]);
        let Some(ReceivedToken::FeatureExtAck(ack)) = tokens.try_next().await.unwrap() else {
            panic!("expected FEATUREEXTACK");
        };
        assert!(ack.features.is_empty());
        assert!(tokens.try_next().await.unwrap().is_none());
    }

    fn env_change(body: &[u8], payload: &mut Vec<u8>) {
        payload.push(TokenType::EnvChange as u8);
        payload.extend_from_slice(&(body.len() as u16).to_le_bytes());
        payload.extend_from_slice(body);
    }

    #[tokio::test]
    async fn collation_changes_replace_and_clear_the_database_code_page() {
        use crate::tds::{codec::EnvChangeTy, Collation};
        let ty = EnvChangeTy::SqlCollation as u8;
        let mut payload = Vec::new();
        env_change(&[ty, 5, 9, 4, 0, 0, 52, 0], &mut payload);
        env_change(&[ty, 5, 25, 4, 0, 0, 0, 5, 9, 4, 0, 0, 52], &mut payload);
        env_change(&[ty, 0, 5, 25, 4, 0, 0, 0], &mut payload);
        let mut connection = incoming_connection(&payload);
        for expected in [
            Some(Collation::new(0x0409, 52)),
            Some(Collation::new(0x0419, 0)),
            None,
        ] {
            TokenStream::new(&mut connection)
                .try_unfold()
                .try_next()
                .await
                .unwrap()
                .unwrap();
            assert_eq!(expected, connection.context().database_collation());
        }
    }

    #[tokio::test]
    async fn environment_tokens_update_packet_size_and_transaction_context() {
        fn b_varchar(value: &str) -> Vec<u8> {
            let units: Vec<_> = value.encode_utf16().collect();
            let mut bytes = vec![units.len() as u8];
            for unit in units {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        }

        let mut payload = Vec::new();
        let mut packet_size = vec![crate::tds::codec::EnvChangeTy::PacketSize as u8];
        packet_size.extend(b_varchar("8192"));
        packet_size.extend(b_varchar("4096"));
        env_change(&packet_size, &mut payload);

        let descriptor = [1, 2, 3, 4, 5, 6, 7, 8];
        let mut begin = vec![crate::tds::codec::EnvChangeTy::BeginTransaction as u8, 8];
        begin.extend_from_slice(&descriptor);
        env_change(&begin, &mut payload);
        env_change(
            &[crate::tds::codec::EnvChangeTy::CommitTransaction as u8],
            &mut payload,
        );

        let mut connection = incoming_connection(&payload);
        {
            let mut tokens = TokenStream::new(&mut connection).try_unfold();
            assert!(matches!(
                tokens.try_next().await.unwrap(),
                Some(ReceivedToken::EnvChange(_))
            ));
        }
        assert_eq!(8192, connection.context().packet_size());

        {
            let mut tokens = TokenStream::new(&mut connection).try_unfold();
            assert!(matches!(
                tokens.try_next().await.unwrap(),
                Some(ReceivedToken::EnvChange(_))
            ));
        }
        assert_eq!(descriptor, connection.context().transaction_descriptor());

        {
            let mut tokens = TokenStream::new(&mut connection).try_unfold();
            assert!(matches!(
                tokens.try_next().await.unwrap(),
                Some(ReceivedToken::EnvChange(_))
            ));
        }
        assert_eq!([0; 8], connection.context().transaction_descriptor());
    }

    #[tokio::test]
    async fn invalid_token_discriminants_are_protocol_errors() {
        let mut connection = incoming_connection(&[0x01]);
        let error = TokenStream::new(&mut connection)
            .try_unfold()
            .try_next()
            .await
            .unwrap_err();
        assert!(matches!(error, crate::Error::Protocol(_)));
    }

    #[cfg(any(
        all(windows, feature = "winauth"),
        all(unix, any(feature = "integrated-auth-gssapi", feature = "sspi-rs"))
    ))]
    #[tokio::test]
    async fn flush_sspi_handles_success_server_error_and_missing_token() {
        let success = [
            TokenType::ReturnStatus as u8,
            0,
            0,
            0,
            0,
            TokenType::Sspi as u8,
            2,
            0,
            0x11,
            0x22,
        ];
        let mut connection = incoming_connection(&success);
        let token = connection.flush_sspi().await.unwrap();
        assert_eq!(token.as_ref(), &[0x11, 0x22]);

        fn error_token() -> Vec<u8> {
            fn utf16(dst: &mut Vec<u8>, value: &str) {
                for unit in value.encode_utf16() {
                    dst.extend_from_slice(&unit.to_le_bytes());
                }
            }
            let mut body = Vec::new();
            body.extend_from_slice(&50000u32.to_le_bytes());
            body.extend_from_slice(&[1, 16]);
            body.extend_from_slice(&4u16.to_le_bytes());
            utf16(&mut body, "boom");
            body.push(2);
            utf16(&mut body, "db");
            body.push(0);
            body.extend_from_slice(&1u32.to_le_bytes());

            let mut token = vec![TokenType::Error as u8];
            token.extend_from_slice(&(body.len() as u16).to_le_bytes());
            token.extend(body);
            token
        }

        let mut connection = incoming_connection(&error_token());
        assert!(matches!(
            TokenStream::new(&mut connection).flush_sspi().await,
            Err(crate::Error::Server(_))
        ));

        let mut connection = memory_connection();
        connection.flushed = true;
        assert!(matches!(
            TokenStream::new(&mut connection).flush_sspi().await,
            Err(crate::Error::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn owned_stream_reads_metadata_rows_and_clean_eof_from_its_client() {
        let metadata = TokenColMetaData {
            columns: vec![MetaDataColumn {
                base: BaseMetaDataColumn {
                    flags: BitFlags::empty(),
                    ty: TypeInfo::FixedLen(FixedLenType::Int4),
                },
                col_name: Cow::Borrowed("answer"),
            }],
        };
        let mut payload = BytesMut::new();
        metadata.encode(&mut payload).unwrap();
        payload.put_u8(TokenType::Row as u8);
        payload.put_i32_le(42);

        let client = crate::Client {
            connection: incoming_connection(&payload),
        };
        let mut stream = crate::OwnedQueryStream::from_client(client);
        let row = stream.try_next().await.unwrap().unwrap();
        assert_eq!(Some(42), row.get::<i32, _>("answer"));
        assert!(stream.try_next().await.unwrap().is_none());
        assert!(stream.try_next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn final_done_proc_does_not_report_an_affected_row_count() {
        let mut payload = vec![TokenType::DoneProc as u8];
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&99u64.to_le_bytes());
        let mut connection = incoming_connection(&payload);
        let result = crate::ExecuteResult::new(&mut connection).await.unwrap();
        assert!(result.rows_affected().is_empty());
    }

    #[tokio::test]
    async fn non_final_done_proc_reports_its_affected_row_count() {
        let mut payload = vec![TokenType::DoneProc as u8];
        payload.extend_from_slice(&0x11u16.to_le_bytes()); // MORE | COUNT
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&99u64.to_le_bytes());
        payload.push(TokenType::DoneProc as u8);
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&0u64.to_le_bytes());
        let mut connection = incoming_connection(&payload);
        let result = crate::ExecuteResult::new(&mut connection).await.unwrap();
        assert_eq!(&[99], result.rows_affected());
    }

    #[tokio::test]
    async fn done_tokens_without_a_count_add_no_affected_row_entry() {
        // Upstream issue #160: a trigger's PRINT ends in a DONEINPROC
        // without DONE_COUNT, which used to add a bogus entry.
        let mut payload = Vec::new();
        for (ty, status, rows) in [
            (TokenType::DoneInProc, 0x01u16, 7u64), // MORE only: PRINT in a trigger
            (TokenType::DoneInProc, 0x11, 1),       // MORE | COUNT: the INSERT
            (TokenType::DoneInProc, 0x11, 0),       // a counted zero is kept
            (TokenType::Done, 0x00, 3),             // final, no count
        ] {
            payload.push(ty as u8);
            payload.extend_from_slice(&status.to_le_bytes());
            payload.extend_from_slice(&0u16.to_le_bytes());
            payload.extend_from_slice(&rows.to_le_bytes());
        }
        let mut connection = incoming_connection(&payload);
        let result = crate::ExecuteResult::new(&mut connection).await.unwrap();
        assert_eq!(&[1, 0], result.rows_affected());
    }

    fn done_token(status: u16) -> Vec<u8> {
        let mut done = vec![TokenType::Done as u8];
        done.extend_from_slice(&status.to_le_bytes());
        done.extend_from_slice(&0u16.to_le_bytes());
        done.extend_from_slice(&0u64.to_le_bytes());
        done
    }

    #[tokio::test]
    async fn a_failed_done_without_an_error_token_is_an_error() {
        // DONE_ERROR and DONE_SRVERROR; MS-TDS only says an ERROR token
        // SHOULD precede them.
        for status in [0x02u16, 0x100] {
            let done = done_token(status);

            let mut connection = incoming_connection(&done);
            let result = crate::ExecuteResult::new(&mut connection).await;
            assert!(
                matches!(result, Err(crate::Error::Protocol(_))),
                "{result:?}"
            );

            let mut connection = incoming_connection(&done);
            let result = TokenStream::new(&mut connection).flush_done().await;
            assert!(
                matches!(result, Err(crate::Error::Protocol(_))),
                "{result:?}"
            );

            let mut connection = incoming_connection(&done);
            let result = TokenStream::new(&mut connection)
                .into_query_stream()
                .into_results()
                .await;
            assert!(
                matches!(result, Err(crate::Error::Protocol(_))),
                "{result:?}"
            );
        }
    }

    #[tokio::test]
    async fn flush_done_handles_success_and_missing_done() {
        let mut done = vec![TokenType::Done as u8];
        done.extend_from_slice(&0x10u16.to_le_bytes()); // COUNT
        done.extend_from_slice(&0u16.to_le_bytes());
        done.extend_from_slice(&5u64.to_le_bytes());
        let mut connection = incoming_connection(&done);
        assert_eq!(
            Some(5),
            TokenStream::new(&mut connection)
                .flush_done()
                .await
                .unwrap()
                .row_count()
        );

        let status_only = [TokenType::ReturnStatus as u8, 0, 0, 0, 0];
        let mut connection = incoming_connection(&status_only);
        assert!(matches!(
            TokenStream::new(&mut connection).flush_done().await,
            Err(crate::Error::Protocol(_))
        ));

        let host: Vec<_> = "redirect".encode_utf16().collect();
        let mut routing_body = vec![crate::tds::codec::EnvChangeTy::Routing as u8];
        routing_body.extend_from_slice(&(5 + host.len() as u16 * 2).to_le_bytes());
        routing_body.push(0);
        routing_body.extend_from_slice(&1444u16.to_le_bytes());
        routing_body.extend_from_slice(&(host.len() as u16).to_le_bytes());
        for unit in host {
            routing_body.extend_from_slice(&unit.to_le_bytes());
        }
        let mut routed = vec![TokenType::EnvChange as u8];
        routed.extend_from_slice(&(routing_body.len() as u16).to_le_bytes());
        routed.extend_from_slice(&routing_body);
        routed.extend_from_slice(&done);
        let mut connection = incoming_connection(&routed);
        assert!(matches!(
            TokenStream::new(&mut connection).flush_done().await,
            Err(crate::Error::Routing { host, port }) if host == "redirect" && port == 1444
        ));

        fn utf16(dst: &mut Vec<u8>, value: &str) {
            for unit in value.encode_utf16() {
                dst.extend_from_slice(&unit.to_le_bytes());
            }
        }
        let mut error_body = Vec::new();
        error_body.extend_from_slice(&1205u32.to_le_bytes());
        error_body.extend_from_slice(&[1, 13]);
        error_body.extend_from_slice(&4u16.to_le_bytes());
        utf16(&mut error_body, "boom");
        error_body.push(2);
        utf16(&mut error_body, "db");
        error_body.push(0);
        error_body.extend_from_slice(&1u32.to_le_bytes());
        let mut errored = vec![TokenType::Error as u8];
        errored.extend_from_slice(&(error_body.len() as u16).to_le_bytes());
        errored.extend_from_slice(&error_body);
        errored.extend_from_slice(&done);
        let mut connection = incoming_connection(&errored);
        assert!(matches!(
            TokenStream::new(&mut connection).flush_done().await,
            Err(crate::Error::Server(error)) if error.code() == 1205
        ));
    }

    #[tokio::test]
    async fn memory_transport_covers_packet_splitting_reset_and_eof() {
        let mut connection = memory_connection();
        connection.context.set_packet_size(20);
        let request = BatchRequest::new("SELECT 1234567890", [0; 8]);
        connection
            .send(PacketHeader::batch(0), request)
            .await
            .unwrap();
        assert!(!connection.poisoned);

        let request = BatchRequest::new("SELECT 1234567890", [0; 8]);
        connection
            .send_reset(PacketHeader::batch(1), request)
            .await
            .unwrap();
        assert!(!connection.poisoned);

        // The login path writes frames directly. Exercise the same
        // multi-packet boundary and ensure the connection stays usable.
        connection
            .send_sensitive_login(PacketHeader::login(2), Zeroizing::new(vec![0; 25]))
            .await
            .unwrap();
        assert!(!connection.poisoned);

        let mut eof = memory_connection();
        assert!(eof.next().await.is_none());
        let mut byte = [0u8; 1];
        let error = eof.read_exact(&mut byte).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);

        memory_connection().close().await.unwrap();
    }

    #[tokio::test]
    async fn login_encoding_covers_none_and_aad_with_optional_fields() {
        let connection = memory_connection()
            .login(
                AuthMethod::None,
                EncryptionLevel::On,
                Some("db".into()),
                Some("server".into()),
                Some("app".into()),
                Some("client".into()),
                true,
                false,
                true,
                true,
                Some(8192),
                PreloginMessage::new(),
            )
            .await
            .unwrap();
        assert!(!connection.poisoned);

        let mut prelogin = PreloginMessage::new();
        prelogin.fed_auth_required = true;
        prelogin.nonce = Some([7; 32]);
        let connection = memory_connection()
            .login(
                AuthMethod::aad_token("token"),
                EncryptionLevel::On,
                None,
                None,
                None,
                None,
                false,
                true,
                false,
                false,
                None,
                prelogin,
            )
            .await
            .unwrap();
        assert!(!connection.poisoned);
    }

    #[tokio::test]
    async fn non_unicode_string_parameters_use_varchar_type_info() {
        let mut client = crate::Client {
            connection: memory_connection(),
        };
        client
            .connection
            .context_mut()
            .set_send_string_parameters_as_unicode(false);
        client
            .rpc_perform_query(
                crate::tds::codec::RpcProcId::ExecuteSQL,
                Vec::new(),
                vec![crate::ColumnData::String(Some(Cow::Borrowed("hello")))].into_iter(),
            )
            .await
            .unwrap();
    }

    fn utf16_units(value: &str) -> Vec<u8> {
        value
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect()
    }

    // One Int4 column named "n", as COLMETADATA.
    fn int_column_metadata() -> Vec<u8> {
        let mut wire = vec![TokenType::ColMetaData as u8, 1, 0];
        wire.extend_from_slice(&0u32.to_le_bytes()); // user type
        wire.extend_from_slice(&0u16.to_le_bytes()); // flags
        wire.push(0x38); // INT4
        wire.push(1);
        wire.extend(utf16_units("n"));
        wire
    }

    #[tokio::test]
    async fn token_stream_decodes_metadata_rows_and_the_three_done_kinds() {
        let mut payload = int_column_metadata();
        payload.extend_from_slice(&[TokenType::Row as u8, 7, 0, 0, 0]);
        // A packed-null row: bit 0 of the bitmap marks the only column NULL.
        payload.extend_from_slice(&[TokenType::NbcRow as u8, 0b1]);
        for token in [TokenType::Done, TokenType::DoneProc, TokenType::DoneInProc] {
            payload.push(token as u8);
            payload.extend_from_slice(&0u16.to_le_bytes());
            payload.extend_from_slice(&0u16.to_le_bytes());
            payload.extend_from_slice(&3u64.to_le_bytes());
        }

        let mut connection = incoming_connection(&payload);
        let mut tokens = TokenStream::new(&mut connection).try_unfold();

        let Some(ReceivedToken::NewResultset(meta)) = tokens.try_next().await.unwrap() else {
            panic!("expected COLMETADATA");
        };
        assert_eq!(1, meta.columns.len());
        let Some(ReceivedToken::Row(row)) = tokens.try_next().await.unwrap() else {
            panic!("expected ROW");
        };
        assert_eq!(Some(&crate::ColumnData::I32(Some(7))), row.get(0));
        let Some(ReceivedToken::Row(row)) = tokens.try_next().await.unwrap() else {
            panic!("expected NBCROW");
        };
        assert_eq!(Some(&crate::ColumnData::I32(None)), row.get(0));
        assert!(matches!(
            tokens.try_next().await.unwrap(),
            Some(ReceivedToken::Done(_))
        ));
        assert!(matches!(
            tokens.try_next().await.unwrap(),
            Some(ReceivedToken::DoneProc(_))
        ));
        assert!(matches!(
            tokens.try_next().await.unwrap(),
            Some(ReceivedToken::DoneInProc(_))
        ));
        assert!(tokens.try_next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn rows_without_metadata_and_truncated_tokens_are_errors() {
        for token in [TokenType::Row, TokenType::NbcRow] {
            let mut connection = incoming_connection(&[token as u8, 0]);
            let error = TokenStream::new(&mut connection)
                .try_unfold()
                .try_next()
                .await
                .unwrap_err();
            assert!(matches!(error, crate::Error::Protocol(_)), "{error:?}");
        }

        // A token the dispatcher knows the byte of but does not handle.
        let mut connection = incoming_connection(&[TokenType::ColInfo as u8]);
        assert!(TokenStream::new(&mut connection)
            .try_unfold()
            .try_next()
            .await
            .is_err());
    }

    fn int_return_value(value: i32) -> Vec<u8> {
        let mut payload = vec![TokenType::ReturnValue as u8];
        payload.extend_from_slice(&1u16.to_le_bytes()); // ordinal
        payload.push(2);
        payload.extend(utf16_units("@x"));
        payload.push(0x01); // output parameter
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.push(0x38);
        payload.extend_from_slice(&value.to_le_bytes());
        payload
    }

    #[tokio::test]
    async fn result_token_traces_omit_data_values() {
        use std::sync::Mutex;
        use tracing::{span, Event, Metadata, Subscriber};

        #[derive(Default)]
        struct Capture(Mutex<Vec<String>>);

        impl Subscriber for Capture {
            fn enabled(&self, meta: &Metadata<'_>) -> bool {
                meta.is_event()
            }
            fn event(&self, event: &Event<'_>) {
                let mut fields = self.0.lock().unwrap();
                event.record(
                    &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                        fields.push(format!("{}={value:?}", field.name()));
                    },
                );
            }
            fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
                unreachable!()
            }
            fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
            fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
            fn enter(&self, _: &span::Id) {}
            fn exit(&self, _: &span::Id) {}
        }

        // Other tests can register these same callsites on threads without a
        // subscriber. Keep both dispatchers alive so tracing considers both
        // when it caches interest in a newly registered callsite.
        let _silent_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let capture = Arc::new(Capture::default());
        let _guard = tracing::subscriber::set_default(capture.clone());
        let mut payload = int_column_metadata();
        payload.push(TokenType::Row as u8);
        payload.extend_from_slice(&5432101_i32.to_le_bytes());
        payload.extend_from_slice(&[TokenType::NbcRow as u8, 0]); // non-NULL column
        payload.extend_from_slice(&5432102_i32.to_le_bytes());
        payload.extend(int_return_value(5432103));

        let mut connection = incoming_connection(&payload);
        let tokens = TokenStream::new(&mut connection)
            .try_unfold()
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        assert_eq!(tokens.len(), 4);
        let fields = capture.0.lock().unwrap();
        for value in ["5432101", "5432102", "5432103"] {
            assert!(
                !fields.iter().any(|field| field.contains(value)),
                "logged result value {value}"
            );
        }
        for token in ["ROW", "NBCROW", "RETURNVALUE"] {
            assert!(
                fields.contains(&format!("token={token:?}")),
                "missing {token} in {fields:?}"
            );
        }
    }

    #[tokio::test]
    async fn server_message_text_is_not_logged_above_debug() {
        use std::sync::Mutex;
        use tracing::{span, Event, Level, Metadata, Subscriber};

        #[derive(Default)]
        struct Capture(Mutex<Vec<(Level, String)>>);

        impl Subscriber for Capture {
            fn enabled(&self, meta: &Metadata<'_>) -> bool {
                meta.is_event()
            }
            fn event(&self, event: &Event<'_>) {
                let level = *event.metadata().level();
                let mut fields = self.0.lock().unwrap();
                event.record(
                    &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                        fields.push((level, format!("{}={value:?}", field.name())));
                    },
                );
            }
            fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
                unreachable!()
            }
            fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
            fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
            fn enter(&self, _: &span::Id) {}
            fn exit(&self, _: &span::Id) {}
        }

        // An ERROR or INFO token body: number, state, class, US_VARCHAR
        // message, B_VARCHAR server and procedure, u32 line.
        fn message_token(ty: TokenType, code: u32, text: &str) -> Vec<u8> {
            let mut body = Vec::new();
            body.extend_from_slice(&code.to_le_bytes());
            body.extend_from_slice(&[1, 16]);
            let units = u16::try_from(text.encode_utf16().count()).unwrap();
            body.extend_from_slice(&units.to_le_bytes());
            body.extend(utf16_units(text));
            body.extend_from_slice(&[0, 0]);
            body.extend_from_slice(&7u32.to_le_bytes());
            let mut token = vec![ty as u8];
            token.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
            token.extend(body);
            token
        }

        // See result_token_traces_omit_data_values for why both are kept.
        let _silent_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let capture = Arc::new(Capture::default());
        let _guard = tracing::subscriber::set_default(capture.clone());

        let secret = "duplicate key value is (SECRET-4711)";
        let mut payload = message_token(TokenType::Error, 2627, secret);
        payload.extend(message_token(TokenType::Info, 0, "printed SECRET-4712"));

        let mut connection = incoming_connection(&payload);
        // The ERROR token makes the stream end in Err(Server); only the
        // events matter here.
        let _ = TokenStream::new(&mut connection)
            .try_unfold()
            .try_collect::<Vec<_>>()
            .await;

        let fields = capture.0.lock().unwrap();
        for marker in ["SECRET-4711", "SECRET-4712"] {
            assert!(
                fields
                    .iter()
                    .filter(|(level, _)| *level <= Level::INFO)
                    .all(|(_, field)| !field.contains(marker)),
                "{marker} logged above DEBUG: {fields:?}"
            );
            assert!(
                fields.iter().any(|(_, field)| field.contains(marker)),
                "{marker} missing from DEBUG: {fields:?}"
            );
        }
        assert!(
            fields.contains(&(Level::ERROR, "code=2627".to_string())),
            "ERROR event without its code: {fields:?}"
        );
    }

    #[tokio::test]
    async fn token_stream_decodes_return_value_info_and_login_ack() {
        let mut payload = int_return_value(5);

        let mut info = Vec::new();
        info.extend_from_slice(&5701u32.to_le_bytes());
        info.extend_from_slice(&[1, 0]);
        info.extend_from_slice(&2u16.to_le_bytes());
        info.extend(utf16_units("hi"));
        info.extend_from_slice(&[0, 0]);
        info.extend_from_slice(&1u32.to_le_bytes());
        payload.push(TokenType::Info as u8);
        payload.extend_from_slice(&u16::try_from(info.len()).unwrap().to_le_bytes());
        payload.extend(info);

        let mut ack = vec![1];
        ack.extend_from_slice(&(crate::tds::codec::FeatureLevel::SqlServerN as u32).to_be_bytes());
        ack.push(1);
        ack.extend(utf16_units("S"));
        ack.extend_from_slice(&1u32.to_le_bytes());
        payload.push(TokenType::LoginAck as u8);
        payload.extend_from_slice(&u16::try_from(ack.len()).unwrap().to_le_bytes());
        payload.extend(ack);

        let mut connection = incoming_connection(&payload);
        let mut tokens = TokenStream::new(&mut connection).try_unfold();
        let Some(ReceivedToken::ReturnValue(value)) = tokens.try_next().await.unwrap() else {
            panic!("expected RETURNVALUE");
        };
        assert_eq!("@x", value.param_name);
        assert_eq!(crate::ColumnData::I32(Some(5)), value.value);
        let Some(ReceivedToken::Info(info)) = tokens.try_next().await.unwrap() else {
            panic!("expected INFO");
        };
        assert_eq!("hi", info.message);
        let Some(ReceivedToken::LoginAck(ack)) = tokens.try_next().await.unwrap() else {
            panic!("expected LOGINACK");
        };
        assert_eq!("S", ack.prog_name);
        assert!(tokens.try_next().await.unwrap().is_none());
    }
}
