use crate::tds::codec::{DoneStatus, TokenDone, TokenError, TokenInfo};
use crate::tds::stream::{ReceivedToken, ResultMetadata};
use crate::Row;
use futures_util::{
    ready,
    stream::{BoxStream, Stream, StreamExt},
};
use std::{
    fmt::Debug,
    pin::Pin,
    task::{self, Poll},
};

/// One item of what a SQL batch sends back, in the order the server sent
/// it. From [`BatchStream`].
///
/// Unlike [`QueryItem`](crate::QueryItem), this also carries the server's
/// informational messages (`PRINT`, `RAISERROR` below severity 11), the
/// errors of statements that failed while the batch went on, and the end of
/// every statement with the rows it affected. That is what a query tool
/// needs to show a script's output the way SSMS or `sqlcmd` do.
///
/// New variants may be added in a minor release, so a `match` needs a
/// wildcard arm.
#[derive(Debug)]
#[non_exhaustive]
pub enum BatchItem {
    /// The columns of the rows that follow.
    Metadata(ResultMetadata),
    /// A single row of data.
    Row(Row),
    /// A statement finished.
    Done(BatchDone),
    /// An informational message: `PRINT`, or `RAISERROR` below severity 11.
    Info(TokenInfo),
    /// A statement failed. Depending on the error, the batch may go on.
    Error(TokenError),
}

/// The end of one statement in a batch: a DONE or DONEINPROC token.
///
/// A procedure's own DONEPROC is not reported, because it sums up the
/// statements inside it, which arrive as their own `BatchDone`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchDone {
    rows: Option<u64>,
    status: enumflags2::BitFlags<DoneStatus>,
}

impl BatchDone {
    fn new(done: &TokenDone) -> Self {
        Self {
            rows: done.row_count(),
            status: done.status(),
        }
    }

    /// The number of rows the statement affected or returned, if the server
    /// reported one. `None` under `SET NOCOUNT ON` and for statements that
    /// have no count, such as `PRINT`. SQL Server counts a variable
    /// assignment (`SET @x = 1`) as one row.
    pub fn rows(&self) -> Option<u64> {
        self.rows
    }

    /// More results follow in this batch (DONE_MORE).
    pub fn has_more(&self) -> bool {
        self.status.contains(DoneStatus::More)
    }

    /// The statement ended with an error (DONE_ERROR). The error itself
    /// arrives as a [`BatchItem::Error`] before this.
    pub fn is_error(&self) -> bool {
        // A response with this bit and no ERROR token before it ends the
        // stream in an error instead.
        self.status.contains(DoneStatus::Error)
    }

    /// The server hit an error severe enough to discard the result
    /// (DONE_SRVERROR).
    pub fn is_server_error(&self) -> bool {
        self.status.contains(DoneStatus::SrvError)
    }

    /// The row count is not exact (DONE_INEXACT).
    pub fn is_inexact(&self) -> bool {
        self.status.contains(DoneStatus::Inexact)
    }
}

/// A stream of [`BatchItem`]s, from [`Client::simple_batch`].
///
/// As with [`QueryStream`](crate::QueryStream), poll it to the end before
/// using the client again. If it is dropped early, the next request cancels
/// the rest of the batch first.
///
/// [`Client::simple_batch`]: crate::Client::simple_batch
pub struct BatchStream<'a> {
    token_stream: BoxStream<'a, crate::Result<ReceivedToken>>,
    metadata: Option<ResultMetadata>,
    reported_error: bool,
    finished: bool,
}

impl Debug for BatchStream<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BatchStream")
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl<'a> BatchStream<'a> {
    pub(crate) fn new(token_stream: BoxStream<'a, crate::Result<ReceivedToken>>) -> Self {
        Self {
            token_stream,
            metadata: None,
            reported_error: false,
            finished: false,
        }
    }
}

impl Stream for BatchStream<'_> {
    type Item = crate::Result<BatchItem>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();

        loop {
            if this.finished {
                return Poll::Ready(None);
            }

            let token = match ready!(this.token_stream.poll_next_unpin(cx)) {
                Some(Ok(token)) => token,
                // At the end of the response the token stream repeats the
                // first ERROR token as an `Err`. It was already handed out
                // as a `BatchItem::Error`.
                Some(Err(crate::Error::Server(_))) if this.reported_error => {
                    this.finished = true;
                    return Poll::Ready(None);
                }
                Some(Err(e)) => {
                    this.finished = true;
                    return Poll::Ready(Some(Err(e)));
                }
                None => {
                    this.finished = true;
                    return Poll::Ready(None);
                }
            };

            let item = match token {
                ReceivedToken::NewResultset(meta) => {
                    let previous = this.metadata.as_ref().map(ResultMetadata::result_index);
                    let next = ResultMetadata::from_token(&meta, previous)?;
                    this.metadata = Some(next.clone());
                    BatchItem::Metadata(next)
                }
                ReceivedToken::Row(data) => {
                    let Some(meta) = this.metadata.as_ref() else {
                        this.finished = true;
                        return Poll::Ready(Some(Err(crate::Error::Protocol(
                            "ROW token arrived before any column metadata".into(),
                        ))));
                    };
                    BatchItem::Row(meta.row(data))
                }
                ReceivedToken::Done(done) | ReceivedToken::DoneInProc(done) => {
                    BatchItem::Done(BatchDone::new(&done))
                }
                ReceivedToken::Info(info) => BatchItem::Info(info),
                ReceivedToken::Error(error) => {
                    this.reported_error = true;
                    BatchItem::Error(error)
                }
                _ => continue,
            };

            return Poll::Ready(Some(Ok(item)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tds::codec::TokenRow;
    use futures_util::{stream, TryStreamExt};

    fn server_error() -> TokenError {
        TokenError {
            code: 50000,
            state: 1,
            class: 16,
            message: "boom".into(),
            server: String::new(),
            procedure: String::new(),
            line: 1,
        }
    }

    fn batch(tokens: Vec<crate::Result<ReceivedToken>>) -> BatchStream<'static> {
        BatchStream::new(Box::pin(stream::iter(tokens)))
    }

    #[tokio::test]
    async fn the_trailing_copy_of_a_reported_error_is_dropped() {
        let items: Vec<_> = batch(vec![
            Ok(ReceivedToken::Error(server_error())),
            Ok(ReceivedToken::Done(TokenDone::default())),
            Err(crate::Error::Server(server_error())),
        ])
        .try_collect()
        .await
        .unwrap();
        assert!(matches!(
            items[..],
            [BatchItem::Error(_), BatchItem::Done(_)]
        ));
    }

    #[tokio::test]
    async fn other_errors_still_end_the_stream_with_err() {
        let mut stream = batch(vec![
            Ok(ReceivedToken::Error(server_error())),
            Err(crate::Error::Io {
                kind: std::io::ErrorKind::UnexpectedEof,
                message: "gone".into(),
            }),
            Ok(ReceivedToken::Done(TokenDone::default())),
        ]);
        assert!(matches!(
            stream.try_next().await,
            Ok(Some(BatchItem::Error(_)))
        ));
        assert!(matches!(
            stream.try_next().await,
            Err(crate::Error::Io { .. })
        ));
        assert!(
            matches!(stream.try_next().await, Ok(None)),
            "nothing after an Err"
        );
    }

    #[tokio::test]
    async fn a_row_before_metadata_is_a_protocol_error() {
        let mut stream = batch(vec![Ok(ReceivedToken::Row(TokenRow::new()))]);
        assert!(matches!(
            stream.try_next().await,
            Err(crate::Error::Protocol(_))
        ));
    }

    #[test]
    fn done_flags_are_reported() {
        let done = BatchDone {
            rows: Some(3),
            status: DoneStatus::Error | DoneStatus::Inexact | DoneStatus::Count,
        };
        assert_eq!(done.rows(), Some(3));
        assert!(done.is_error() && done.is_inexact());
        assert!(!done.has_more() && !done.is_server_error());
    }

    #[test]
    fn debug_shows_progress_only() {
        let shown = format!("{:?}", batch(Vec::new()));
        assert_eq!(shown, "BatchStream { finished: false, .. }");
    }
}
