use crate::{
    Error, SqlReadBytes, FEA_EXT_FEDAUTH, FEA_EXT_JSON_SUPPORT, FEA_EXT_TERMINATOR,
    FEA_EXT_UTF8_SUPPORT, FEA_EXT_VECTOR_SUPPORT, JSON_SUPPORT_VERSION, VECTOR_SUPPORT_VERSION,
};
use futures_util::AsyncReadExt;

#[derive(Debug)]
pub struct TokenFeatureExtAck {
    pub features: Vec<FeatureAck>,
}

#[derive(Debug)]
#[allow(dead_code)]
pub enum FedAuthAck {
    SecurityToken { nonce: Option<[u8; 32]> },
}

#[derive(Debug)]
#[allow(dead_code)]
pub enum FeatureAck {
    FedAuth(FedAuthAck),
    /// The server's UTF8_SUPPORT answer: whether it sends and receives
    /// UTF-8 encoded data on this connection.
    Utf8Support(bool),
    /// The JSONSUPPORT version the server will use: native `json` values.
    JsonSupport(u8),
    /// The VECTORSUPPORT version the server will use: native `vector`
    /// values.
    VectorSupport(u8),
}

impl TokenFeatureExtAck {
    pub(crate) async fn decode<R>(src: &mut R) -> crate::Result<Self>
    where
        R: SqlReadBytes + Unpin,
    {
        let mut features = Vec::new();
        loop {
            let feature_id = src.read_u8().await?;

            if feature_id == FEA_EXT_TERMINATOR {
                break;
            } else if feature_id == FEA_EXT_FEDAUTH {
                let data_len = src.read_u32_le().await?;

                let nonce = if data_len == 32 {
                    let mut n = [0u8; 32];
                    src.read_exact(&mut n).await?;

                    Some(n)
                } else if data_len == 0 {
                    None
                } else {
                    return Err(Error::Protocol(
                        format!("invalid FEDAUTH data length: {}", data_len).into(),
                    ));
                };

                features.push(FeatureAck::FedAuth(FedAuthAck::SecurityToken { nonce }))
            } else if feature_id == FEA_EXT_UTF8_SUPPORT {
                // One byte; bit 0 says whether UTF-8 is supported.
                let data_len = src.read_u32_le().await?;
                if data_len != 1 {
                    return Err(Error::Protocol(
                        format!("invalid UTF8_SUPPORT data length: {}", data_len).into(),
                    ));
                }
                let flags = src.read_u8().await?;
                features.push(FeatureAck::Utf8Support(flags & 1 == 1));
            } else if feature_id == FEA_EXT_JSON_SUPPORT || feature_id == FEA_EXT_VECTOR_SUPPORT {
                let (name, requested) = if feature_id == FEA_EXT_JSON_SUPPORT {
                    ("JSONSUPPORT", JSON_SUPPORT_VERSION)
                } else {
                    ("VECTORSUPPORT", VECTOR_SUPPORT_VERSION)
                };
                let data_len = src.read_u32_le().await?;
                if data_len != 1 {
                    return Err(Error::Protocol(
                        format!("invalid {name} data length: {data_len}").into(),
                    ));
                }
                // A version above the one requested would be a value layout
                // this client can't decode (a vector version 2 adds float16).
                let version = src.read_u8().await?;
                if version == 0 || version > requested {
                    return Err(Error::Protocol(
                        format!("{name} acknowledged at unsupported version {version}").into(),
                    ));
                }
                features.push(if feature_id == FEA_EXT_JSON_SUPPORT {
                    FeatureAck::JsonSupport(version)
                } else {
                    FeatureAck::VectorSupport(version)
                });
            } else {
                return Err(Error::Protocol(
                    format!("unsupported FEATUREEXTACK feature: {}", feature_id).into(),
                ));
            }
        }

        Ok(TokenFeatureExtAck { features })
    }
}

// Error-path tests ported from upstream Tiberius (tiberius-rs/tiberius
// 931223f); the success cases are fork additions.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_read_bytes::test_utils::IntoSqlReadBytes;
    use bytes::BytesMut;

    async fn decode(bytes: &[u8]) -> crate::Result<TokenFeatureExtAck> {
        TokenFeatureExtAck::decode(&mut BytesMut::from(bytes).into_sql_read_bytes()).await
    }

    #[tokio::test]
    async fn fedauth_ack_with_and_without_nonce() {
        let mut bytes = vec![FEA_EXT_FEDAUTH];
        bytes.extend_from_slice(&32u32.to_le_bytes());
        bytes.extend_from_slice(&[7u8; 32]);
        bytes.push(FEA_EXT_FEDAUTH);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(FEA_EXT_TERMINATOR);

        let ack = decode(&bytes).await.unwrap();
        assert_eq!(ack.features.len(), 2);
        let FeatureAck::FedAuth(FedAuthAck::SecurityToken { nonce }) = &ack.features[0] else {
            panic!("{:?}", ack.features[0]);
        };
        assert_eq!(*nonce, Some([7u8; 32]));
        let FeatureAck::FedAuth(FedAuthAck::SecurityToken { nonce }) = &ack.features[1] else {
            panic!("{:?}", ack.features[1]);
        };
        assert_eq!(*nonce, None);

        assert!(decode(&[FEA_EXT_TERMINATOR])
            .await
            .unwrap()
            .features
            .is_empty());
    }

    #[tokio::test]
    async fn utf8_support_ack_supported_and_not() {
        let mut bytes = vec![FEA_EXT_UTF8_SUPPORT];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.push(FEA_EXT_UTF8_SUPPORT);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(0);
        bytes.push(FEA_EXT_TERMINATOR);

        let ack = decode(&bytes).await.unwrap();
        assert!(matches!(
            ack.features[..],
            [
                FeatureAck::Utf8Support(true),
                FeatureAck::Utf8Support(false)
            ]
        ));
    }

    #[tokio::test]
    async fn invalid_utf8_support_data_length_is_protocol_error() {
        let mut bytes = vec![FEA_EXT_UTF8_SUPPORT];
        bytes.extend_from_slice(&2u32.to_le_bytes());
        match decode(&bytes).await.unwrap_err() {
            Error::Protocol(msg) => {
                assert!(msg.contains("invalid UTF8_SUPPORT data length"), "{msg}")
            }
            other => panic!("expected Error::Protocol, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn json_and_vector_support_acks() {
        let mut bytes = vec![FEA_EXT_JSON_SUPPORT];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.push(FEA_EXT_VECTOR_SUPPORT);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.push(FEA_EXT_TERMINATOR);

        let ack = decode(&bytes).await.unwrap();
        assert!(matches!(
            ack.features[..],
            [FeatureAck::JsonSupport(1), FeatureAck::VectorSupport(1)]
        ));
    }

    #[tokio::test]
    async fn json_and_vector_acks_above_the_requested_version_are_rejected() {
        for (id, version) in [
            (FEA_EXT_VECTOR_SUPPORT, 2), // float16: not decodable here
            (FEA_EXT_JSON_SUPPORT, 2),
            (FEA_EXT_VECTOR_SUPPORT, 0),
        ] {
            let mut bytes = vec![id];
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.push(version);
            match decode(&bytes).await.unwrap_err() {
                Error::Protocol(msg) => assert!(msg.contains("unsupported version"), "{msg}"),
                other => panic!("expected Error::Protocol, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn invalid_json_support_data_length_is_protocol_error() {
        let mut bytes = vec![FEA_EXT_JSON_SUPPORT];
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        match decode(&bytes).await.unwrap_err() {
            Error::Protocol(msg) => {
                assert!(msg.contains("invalid JSONSUPPORT data length"), "{msg}")
            }
            other => panic!("expected Error::Protocol, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn invalid_fedauth_data_length_is_protocol_error() {
        let mut bytes = vec![FEA_EXT_FEDAUTH];
        bytes.extend_from_slice(&5u32.to_le_bytes());
        match decode(&bytes).await.unwrap_err() {
            Error::Protocol(msg) => assert!(msg.contains("invalid FEDAUTH data length"), "{msg}"),
            other => panic!("expected Error::Protocol, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn unsupported_feature_id_is_protocol_error() {
        match decode(&[0x01]).await.unwrap_err() {
            Error::Protocol(msg) => {
                assert!(msg.contains("unsupported FEATUREEXTACK feature"), "{msg}")
            }
            other => panic!("expected Error::Protocol, got {other:?}"),
        }
    }
}
