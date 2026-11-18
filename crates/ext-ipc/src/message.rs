use crate::shm::Lease;
use craft_ext_core::limits::{LIMITS, LimitError};
use serde::{Deserialize, Serialize};

pub const NAME_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    Wasm,
    Js,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fault {
    pub code: i32,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Message {
    Hello {
        protocol: u32,
    },
    Load {
        engine: EngineKind,
        #[serde(with = "bytes")]
        manifest: Vec<u8>,
        #[serde(with = "bytes")]
        package: Vec<u8>,
    },
    Event {
        name: String,
        #[serde(with = "bytes")]
        payload: Vec<u8>,
    },
    Call {
        id: u64,
        method: String,
        #[serde(with = "bytes")]
        args: Vec<u8>,
    },
    Reply {
        id: u64,
        #[serde(with = "reply")]
        result: Result<Vec<u8>, Fault>,
    },
    Progress {
        id: u64,
        done: u64,
        total: u64,
    },
    Log {
        level: Level,
        text: String,
    },
    Heartbeat {
        seq: u64,
    },
    Cancel {
        id: u64,
    },
    Shutdown,
    Lease(Lease),
    Release {
        id: u64,
    },
}

impl Message {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "Hello",
            Self::Load { .. } => "Load",
            Self::Event { .. } => "Event",
            Self::Call { .. } => "Call",
            Self::Reply { .. } => "Reply",
            Self::Progress { .. } => "Progress",
            Self::Log { .. } => "Log",
            Self::Heartbeat { .. } => "Heartbeat",
            Self::Cancel { .. } => "Cancel",
            Self::Shutdown => "Shutdown",
            Self::Lease(_) => "Lease",
            Self::Release { .. } => "Release",
        }
    }

    pub(crate) fn check(&self) -> Result<(), LimitError> {
        match self {
            Self::Load { manifest, .. } => LIMITS.check_payload(manifest.len()),
            Self::Event { name, payload } => name_ok(name).and_then(|()| LIMITS.check_cbor(payload)),
            Self::Call { method, args, .. } => name_ok(method).and_then(|()| LIMITS.check_cbor(args)),
            Self::Reply { result: Ok(value), .. } => LIMITS.check_cbor(value),
            Self::Reply { result: Err(fault), .. } => LIMITS.check_payload(fault.message.len()),
            Self::Log { text, .. } => LIMITS.check_payload(text.len()),
            Self::Lease(lease) => name_ok(&lease.name),
            _ => Ok(()),
        }
    }
}

fn name_ok(name: &str) -> Result<(), LimitError> {
    if name.len() > NAME_BYTES { Err(LimitError::TooLarge { max: NAME_BYTES }) } else { Ok(()) }
}

mod bytes {
    use serde::{Deserializer, Serializer, de};
    use std::fmt;

    pub fn serialize<S: Serializer>(value: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        d.deserialize_byte_buf(Bytes)
    }

    struct Bytes;

    impl de::Visitor<'_> for Bytes {
        type Value = Vec<u8>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("bytes")
        }

        fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
            Ok(v.to_vec())
        }

        fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> Result<Vec<u8>, E> {
            Ok(v)
        }
    }
}

mod reply {
    use super::Fault;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize)]
    enum Out<'a> {
        Ok(#[serde(with = "super::bytes")] &'a [u8]),
        Err(&'a Fault),
    }

    #[derive(Deserialize)]
    enum In {
        Ok(#[serde(with = "super::bytes")] Vec<u8>),
        Err(Fault),
    }

    pub fn serialize<S: Serializer>(value: &Result<Vec<u8>, Fault>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Ok(v) => Out::Ok(v),
            Err(f) => Out::Err(f),
        }
        .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Result<Vec<u8>, Fault>, D::Error> {
        Ok(match In::deserialize(d)? {
            In::Ok(v) => Ok(v),
            In::Err(f) => Err(f),
        })
    }
}
