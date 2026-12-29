use crate::{tds::Collation, Error, SqlReadBytes};
use byteorder::{LittleEndian, ReadBytesExt};
use fmt::Debug;
use futures_util::io::AsyncReadExt;
use std::{
    convert::TryFrom,
    fmt,
    io::{Cursor, Read},
};

uint_enum! {
    #[repr(u8)]
    pub enum EnvChangeTy {
        Database = 1,
        Language = 2,
        CharacterSet = 3,
        PacketSize = 4,
        UnicodeDataSortingLID = 5,
        UnicodeDataSortingCFL = 6,
        SqlCollation = 7,
        /// below here: >= TDSv7.2
        BeginTransaction = 8,
        CommitTransaction = 9,
        RollbackTransaction = 10,
        EnlistDTCTransaction = 11,
        DefectTransaction = 12,
        Rtls = 13,
        PromoteTransaction = 15,
        TransactionManagerAddress = 16,
        TransactionEnded = 17,
        ResetConnection = 18,
        UserName = 19,
        /// below here: TDS v7.4
        Routing = 20,
    }
}

impl fmt::Display for EnvChangeTy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvChangeTy::Database => write!(f, "Database"),
            EnvChangeTy::Language => write!(f, "Language"),
            EnvChangeTy::CharacterSet => write!(f, "CharacterSet"),
            EnvChangeTy::PacketSize => write!(f, "PacketSize"),
            EnvChangeTy::UnicodeDataSortingLID => write!(f, "UnicodeDataSortingLID"),
            EnvChangeTy::UnicodeDataSortingCFL => write!(f, "UnicodeDataSortingCFL"),
            EnvChangeTy::SqlCollation => write!(f, "SqlCollation"),
            EnvChangeTy::BeginTransaction => write!(f, "BeginTransaction"),
            EnvChangeTy::CommitTransaction => write!(f, "CommitTransaction"),
            EnvChangeTy::RollbackTransaction => write!(f, "RollbackTransaction"),
            EnvChangeTy::EnlistDTCTransaction => write!(f, "EnlistDTCTransaction"),
            EnvChangeTy::DefectTransaction => write!(f, "DefectTransaction"),
            EnvChangeTy::Rtls => write!(f, "RTLS"),
            EnvChangeTy::PromoteTransaction => write!(f, "PromoteTransaction"),
            EnvChangeTy::TransactionManagerAddress => write!(f, "TransactionManagerAddress"),
            EnvChangeTy::TransactionEnded => write!(f, "TransactionEnded"),
            EnvChangeTy::ResetConnection => write!(f, "ResetConnection"),
            EnvChangeTy::UserName => write!(f, "UserName"),
            EnvChangeTy::Routing => write!(f, "Routing"),
        }
    }
}

#[derive(Debug)]
pub enum TokenEnvChange {
    Database(String, String),
    PacketSize(u32, u32),
    SqlCollation {
        old: Option<Collation>,
        new: Option<Collation>,
    },
    BeginTransaction([u8; 8]),
    CommitTransaction,
    RollbackTransaction,
    DefectTransaction,
    Routing {
        host: String,
        port: u16,
    },
    ChangeMirror(String),
    Ignored(EnvChangeTy),
}

impl fmt::Display for TokenEnvChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(ref new, ref old) => {
                write!(f, "Database change from '{}' to '{}'", old, new)
            }
            Self::PacketSize(new, old) => {
                write!(f, "Packet size change from '{}' to '{}'", old, new)
            }
            Self::SqlCollation { old, new } => match (old, new) {
                (Some(old), Some(new)) => write!(f, "SQL collation change from {} to {}", old, new),
                (_, Some(new)) => write!(f, "SQL collation changed to {}", new),
                (_, _) => write!(f, "SQL collation change"),
            },
            Self::BeginTransaction(_) => write!(f, "Begin transaction"),
            Self::CommitTransaction => write!(f, "Commit transaction"),
            Self::RollbackTransaction => write!(f, "Rollback transaction"),
            Self::DefectTransaction => write!(f, "Defect transaction"),
            Self::Routing { host, port } => write!(
                f,
                "Server requested routing to a new address: {}:{}",
                host, port
            ),
            Self::ChangeMirror(ref mirror) => write!(f, "Fallback mirror server: `{}`", mirror),
            Self::Ignored(ty) => write!(f, "Ignored env change: `{}`", ty),
        }
    }
}

impl TokenEnvChange {
    pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let len = usize::from(src.read_u16_le().await?);

        // We read all the bytes now, due to whatever environment change tokens
        // we read, they might contain padding zeroes in the end we must
        // discard.
        let mut bytes = vec![0; len];
        src.read_exact(&mut bytes[0..len]).await?;

        let mut buf = Cursor::new(bytes);
        let ty_byte = buf.read_u8()?;

        let ty = EnvChangeTy::try_from(ty_byte)
            .map_err(|_| Error::Protocol(format!("invalid envchange type {:x}", ty_byte).into()))?;

        let token = match ty {
            EnvChangeTy::Database => {
                let len = usize::from(buf.read_u8()?);
                let mut bytes = vec![0; len];

                for item in bytes.iter_mut().take(len) {
                    *item = buf.read_u16::<LittleEndian>()?;
                }

                let new_value = String::from_utf16(&bytes[..])?;

                let len = usize::from(buf.read_u8()?);
                let mut bytes = vec![0; len];

                for item in bytes.iter_mut().take(len) {
                    *item = buf.read_u16::<LittleEndian>()?;
                }

                let old_value = String::from_utf16(&bytes[..])?;

                TokenEnvChange::Database(new_value, old_value)
            }
            EnvChangeTy::PacketSize => {
                let len = usize::from(buf.read_u8()?);
                let mut bytes = vec![0; len];

                for item in bytes.iter_mut().take(len) {
                    *item = buf.read_u16::<LittleEndian>()?;
                }

                let new_value = String::from_utf16(&bytes[..])?;

                let len = usize::from(buf.read_u8()?);
                let mut bytes = vec![0; len];

                for item in bytes.iter_mut().take(len) {
                    *item = buf.read_u16::<LittleEndian>()?;
                }

                let old_value = String::from_utf16(&bytes[..])?;

                TokenEnvChange::PacketSize(new_value.parse()?, old_value.parse()?)
            }
            EnvChangeTy::SqlCollation => {
                let mut read_collation = || -> crate::Result<Option<Collation>> {
                    match buf.read_u8()? {
                        0 => Ok(None),
                        5 => Ok(Some(Collation::new(
                            buf.read_u32::<LittleEndian>()?,
                            buf.read_u8()?,
                        ))),
                        len => Err(Error::Protocol(
                            format!("invalid SQL collation length: {len}").into(),
                        )),
                    }
                };
                TokenEnvChange::SqlCollation {
                    new: read_collation()?,
                    old: read_collation()?,
                }
            }
            EnvChangeTy::BeginTransaction | EnvChangeTy::EnlistDTCTransaction => {
                let len = buf.read_u8()?;

                // A transaction descriptor is always 8 bytes per MS-TDS, but
                // `len` is server-controlled wire data — 255 of 256 possible
                // byte values would have hit this `assert!` and panicked
                // (live in release builds, unlike `debug_assert!`), so a
                // buggy or malicious server sending anything else is a
                // denial of service. Return a protocol error instead.
                if len != 8 {
                    return Err(Error::Protocol(
                        format!("invalid transaction descriptor length: {len}").into(),
                    ));
                }

                let mut desc = [0; 8];
                buf.read_exact(&mut desc)?;

                TokenEnvChange::BeginTransaction(desc)
            }

            EnvChangeTy::CommitTransaction => TokenEnvChange::CommitTransaction,
            EnvChangeTy::RollbackTransaction => TokenEnvChange::RollbackTransaction,
            EnvChangeTy::DefectTransaction => TokenEnvChange::DefectTransaction,

            EnvChangeTy::Routing => {
                buf.read_u16::<LittleEndian>()?; // routing data value length
                buf.read_u8()?; // routing protocol, always 0 (tcp)

                let port = buf.read_u16::<LittleEndian>()?;

                let len = usize::from(buf.read_u16::<LittleEndian>()?); // hostname string length
                let mut bytes = vec![0; len];

                for item in bytes.iter_mut().take(len) {
                    *item = buf.read_u16::<LittleEndian>()?;
                }

                let host = String::from_utf16(&bytes[..])?;

                TokenEnvChange::Routing { host, port }
            }
            EnvChangeTy::Rtls => {
                let len = usize::from(buf.read_u8()?);
                let mut bytes = vec![0; len];

                for item in bytes.iter_mut().take(len) {
                    *item = buf.read_u16::<LittleEndian>()?;
                }

                let mirror_name = String::from_utf16(&bytes[..])?;

                TokenEnvChange::ChangeMirror(mirror_name)
            }
            ty => TokenEnvChange::Ignored(ty),
        };

        Ok(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;
    use bytes::{BufMut, BytesMut};

    fn framed(body: &[u8]) -> impl SqlReadBytes {
        let mut bytes = BytesMut::new();
        bytes.put_u16_le(body.len() as u16);
        bytes.extend_from_slice(body);
        bytes.into_sql_read_bytes()
    }

    fn b_varchar(value: &str) -> Vec<u8> {
        let units: Vec<_> = value.encode_utf16().collect();
        let mut bytes = vec![units.len() as u8];
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    #[tokio::test]
    async fn sql_collation_fields_are_absent_or_five_bytes() {
        let ty = EnvChangeTy::SqlCollation as u8;
        for len in 1..=u8::MAX {
            if len != 5 {
                for field in [[ty, len, 0], [ty, 0, len]] {
                    assert!(matches!(
                        TokenEnvChange::decode(&mut framed(&field)).await,
                        Err(Error::Protocol(_))
                    ));
                }
            }
        }
        for partial in [&[ty, 5, 9, 4][..], &[ty, 0, 5, 9, 4, 0, 0]] {
            assert!(TokenEnvChange::decode(&mut framed(partial)).await.is_err());
        }
    }

    #[tokio::test]
    async fn decode_every_environment_change_shape() {
        let mut database = vec![EnvChangeTy::Database as u8];
        database.extend(b_varchar("new"));
        database.extend(b_varchar("old"));
        assert!(matches!(
            TokenEnvChange::decode(&mut framed(&database)).await.unwrap(),
            TokenEnvChange::Database(new, old) if new == "new" && old == "old"
        ));

        let mut packet = vec![EnvChangeTy::PacketSize as u8];
        packet.extend(b_varchar("8192"));
        packet.extend(b_varchar("4096"));
        assert!(matches!(
            TokenEnvChange::decode(&mut framed(&packet)).await.unwrap(),
            TokenEnvChange::PacketSize(8192, 4096)
        ));

        for (new, old) in [
            (vec![5, 9, 4, 0, 0, 52], vec![5, 5, 4, 0, 0, 0]),
            (vec![0], vec![0]),
        ] {
            let mut collation = vec![EnvChangeTy::SqlCollation as u8];
            collation.extend(new);
            collation.extend(old);
            assert!(matches!(
                TokenEnvChange::decode(&mut framed(&collation))
                    .await
                    .unwrap(),
                TokenEnvChange::SqlCollation { .. }
            ));
        }

        for ty in [
            EnvChangeTy::BeginTransaction,
            EnvChangeTy::EnlistDTCTransaction,
        ] {
            let mut transaction = vec![ty as u8, 8];
            transaction.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
            assert!(matches!(
                TokenEnvChange::decode(&mut framed(&transaction))
                    .await
                    .unwrap(),
                TokenEnvChange::BeginTransaction([1, 2, 3, 4, 5, 6, 7, 8])
            ));
        }

        for (ty, expected) in [
            (EnvChangeTy::CommitTransaction, "Commit transaction"),
            (EnvChangeTy::RollbackTransaction, "Rollback transaction"),
            (EnvChangeTy::DefectTransaction, "Defect transaction"),
        ] {
            let token = TokenEnvChange::decode(&mut framed(&[ty as u8]))
                .await
                .unwrap();
            assert_eq!(token.to_string(), expected);
        }

        let host: Vec<_> = "redirect.example".encode_utf16().collect();
        let mut routing = vec![EnvChangeTy::Routing as u8];
        routing.extend_from_slice(&(5 + host.len() as u16 * 2).to_le_bytes());
        routing.push(0);
        routing.extend_from_slice(&1433u16.to_le_bytes());
        routing.extend_from_slice(&(host.len() as u16).to_le_bytes());
        for unit in host {
            routing.extend_from_slice(&unit.to_le_bytes());
        }
        assert!(matches!(
            TokenEnvChange::decode(&mut framed(&routing)).await.unwrap(),
            TokenEnvChange::Routing { host, port } if host == "redirect.example" && port == 1433
        ));

        let mut mirror = vec![EnvChangeTy::Rtls as u8];
        mirror.extend(b_varchar("mirror"));
        assert!(matches!(
            TokenEnvChange::decode(&mut framed(&mirror)).await.unwrap(),
            TokenEnvChange::ChangeMirror(name) if name == "mirror"
        ));

        for ty in [
            EnvChangeTy::Language,
            EnvChangeTy::CharacterSet,
            EnvChangeTy::UnicodeDataSortingLID,
            EnvChangeTy::UnicodeDataSortingCFL,
            EnvChangeTy::PromoteTransaction,
            EnvChangeTy::TransactionManagerAddress,
            EnvChangeTy::TransactionEnded,
            EnvChangeTy::ResetConnection,
            EnvChangeTy::UserName,
        ] {
            assert!(matches!(
                TokenEnvChange::decode(&mut framed(&[ty as u8])).await.unwrap(),
                TokenEnvChange::Ignored(found) if found == ty
            ));
        }
    }

    #[test]
    fn display_covers_every_environment_change_type_and_token() {
        let types = [
            EnvChangeTy::Database,
            EnvChangeTy::Language,
            EnvChangeTy::CharacterSet,
            EnvChangeTy::PacketSize,
            EnvChangeTy::UnicodeDataSortingLID,
            EnvChangeTy::UnicodeDataSortingCFL,
            EnvChangeTy::SqlCollation,
            EnvChangeTy::BeginTransaction,
            EnvChangeTy::CommitTransaction,
            EnvChangeTy::RollbackTransaction,
            EnvChangeTy::EnlistDTCTransaction,
            EnvChangeTy::DefectTransaction,
            EnvChangeTy::Rtls,
            EnvChangeTy::PromoteTransaction,
            EnvChangeTy::TransactionManagerAddress,
            EnvChangeTy::TransactionEnded,
            EnvChangeTy::ResetConnection,
            EnvChangeTy::UserName,
            EnvChangeTy::Routing,
        ];
        for ty in types {
            assert!(!ty.to_string().is_empty());
        }

        let collation = Collation::new(0x0409, 52);
        for token in [
            TokenEnvChange::Database("new".into(), "old".into()),
            TokenEnvChange::PacketSize(8192, 4096),
            TokenEnvChange::SqlCollation {
                old: Some(collation),
                new: Some(collation),
            },
            TokenEnvChange::SqlCollation {
                old: None,
                new: Some(collation),
            },
            TokenEnvChange::SqlCollation {
                old: None,
                new: None,
            },
            TokenEnvChange::BeginTransaction([0; 8]),
            TokenEnvChange::CommitTransaction,
            TokenEnvChange::RollbackTransaction,
            TokenEnvChange::DefectTransaction,
            TokenEnvChange::Routing {
                host: "host".into(),
                port: 1433,
            },
            TokenEnvChange::ChangeMirror("mirror".into()),
            TokenEnvChange::Ignored(EnvChangeTy::Language),
        ] {
            assert!(!token.to_string().is_empty());
        }
    }

    // The transaction descriptor length is server-controlled wire data
    // (255 of 256 byte values are not 8), and this was a bare `assert!`
    // rather than `debug_assert!`, so it panicked live in release builds
    // too. See prisma/tiberius#424.
    #[tokio::test]
    async fn decode_rejects_wrong_transaction_descriptor_length_instead_of_panicking() {
        let mut buf = BytesMut::new();
        buf.put_u8(EnvChangeTy::BeginTransaction as u8);
        buf.put_u8(3); // valid descriptor length is always 8

        let mut wire = BytesMut::new();
        wire.put_u16_le(buf.len() as u16);
        wire.extend_from_slice(&buf);

        let result = TokenEnvChange::decode(&mut wire.into_sql_read_bytes()).await;
        assert!(matches!(result, Err(Error::Protocol(_))));

        let result = TokenEnvChange::decode(&mut framed(&[0xff])).await;
        assert!(matches!(result, Err(Error::Protocol(_))));
    }
}
