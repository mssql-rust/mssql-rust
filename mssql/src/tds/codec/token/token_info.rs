use crate::SqlReadBytes;

/// An informational message from the server: `PRINT` output, or a
/// `RAISERROR` below severity 11. From
/// [`BatchItem::Info`](crate::BatchItem::Info).
#[derive(Debug, Clone)]
pub struct TokenInfo {
    /// info number
    pub(crate) number: u32,
    /// error state
    pub(crate) state: u8,
    /// severity (<10: Info)
    pub(crate) class: u8,
    pub(crate) message: String,
    pub(crate) server: String,
    pub(crate) procedure: String,
    pub(crate) line: u32,
}

impl TokenInfo {
    /// The message number. `PRINT` uses 0.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// The state, a modifier to the message number.
    pub fn state(&self) -> u8 {
        self.state
    }

    /// The class (severity). Informational messages are below 11.
    pub fn class(&self) -> u8 {
        self.class
    }

    /// The message text.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The server name.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// The stored procedure that sent the message, if any.
    pub fn procedure(&self) -> &str {
        &self.procedure
    }

    /// The line in the batch or procedure. Lines begin at 1.
    pub fn line(&self) -> u32 {
        self.line
    }

    pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let mut body = super::TokenBody::read(src, "INFO").await?;

        let number = body.u32_le()?;
        let state = body.u8()?;
        let class = body.u8()?;
        let message = body.us_varchar_lossy()?;
        let server = body.b_varchar()?;
        let procedure = body.b_varchar()?;
        let line = body.u32_le()?;

        Ok(TokenInfo {
            number,
            state,
            class,
            message,
            server,
            procedure,
            line,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessors_return_their_own_field() {
        let info = TokenInfo {
            number: 50_000,
            state: 2,
            class: 10,
            message: "message".into(),
            server: "server".into(),
            procedure: "procedure".into(),
            line: 7,
        };
        assert_eq!(info.number(), 50_000);
        assert_eq!(info.state(), 2);
        assert_eq!(info.class(), 10);
        assert_eq!(info.message(), "message");
        assert_eq!(info.server(), "server");
        assert_eq!(info.procedure(), "procedure");
        assert_eq!(info.line(), 7);
    }
}
