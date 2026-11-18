use craft_ext_core::limits::LimitError;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Closed,
    Truncated,
    Limit(LimitError),
    Malformed,
    Version { ours: u32, theirs: u32 },
    Unexpected(&'static str),
    Layout,
    Name,
    Stale { expected: u64, found: u64 },
    ReadOnly,
    NotOwner,
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "i/o error: {e}"),
            Self::Closed => f.write_str("the peer closed the channel"),
            Self::Truncated => f.write_str("the frame ended early"),
            Self::Limit(e) => write!(f, "frame refused: {e}"),
            Self::Malformed => f.write_str("the frame is malformed"),
            Self::Version { ours, theirs } => write!(f, "protocol {theirs} does not match ours ({ours})"),
            Self::Unexpected(kind) => write!(f, "unexpected {kind} message"),
            Self::Layout => f.write_str("the tile layout is invalid"),
            Self::Name => f.write_str("the shared memory name is invalid"),
            Self::Stale { expected, found } => write!(f, "lease generation {expected} is stale (buffer is at {found})"),
            Self::ReadOnly => f.write_str("the lease is read-only"),
            Self::NotOwner => f.write_str("only the buffer's owner can renew it"),
            Self::Cancelled => f.write_str("the call was cancelled"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<LimitError> for Error {
    fn from(e: LimitError) -> Self {
        Self::Limit(e)
    }
}
