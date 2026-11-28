use std::io::{self, Read, Write};
use std::ops::Range;

pub const JSON_LIMIT: usize = 64 << 20;
pub const BULK_LIMIT: usize = 3 << 30;
pub const HEADER: usize = 9;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ready = 1,
    LoadError,
    Call,
    Reply,
    HostCall,
    HostReply,
}

impl TryFrom<u8> for Kind {
    type Error = io::Error;

    fn try_from(value: u8) -> io::Result<Self> {
        match value {
            1 => Ok(Self::Ready),
            2 => Ok(Self::LoadError),
            3 => Ok(Self::Call),
            4 => Ok(Self::Reply),
            5 => Ok(Self::HostCall),
            6 => Ok(Self::HostReply),
            _ => Err(invalid("unknown helper message")),
        }
    }
}

pub struct Header {
    pub kind: Kind,
    pub json: usize,
    pub bulk: usize,
}

pub fn read_header(mut from: impl Read) -> io::Result<Header> {
    let mut header = [0; HEADER];
    from.read_exact(&mut header)?;
    let [tag, a, b, c, d, e, f, g, h] = header;
    let header = Header { kind: tag.try_into()?, json: u32::from_le_bytes([a, b, c, d]) as usize, bulk: u32::from_le_bytes([e, f, g, h]) as usize };
    check_sizes(header.json, header.bulk)?;
    Ok(header)
}

pub fn read_bytes(from: impl Read, len: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(io::Error::other)?;
    from.take(len as u64).read_to_end(&mut bytes)?;
    if bytes.len() != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}

/// How a call's pixel bytes are laid out: the sent bytes, then `blank` zero bytes the helper adds itself, and the
/// byte range of that whole buffer the helper sends back in its reply.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Staging {
    pub blank: usize,
    pub returned: Range<usize>,
}

pub const STAGING: usize = 24;

pub fn write_message(to: impl Write, kind: Kind, json: &[u8], bulk: &[&[u8]]) -> io::Result<()> {
    write_framed(to, kind, &[], json, bulk)
}

/// Writes a [`Kind::Call`] whose reply returns `staging.returned` of the staged pixels.
pub fn write_call(to: impl Write, request: &[u8], bulk: &[&[u8]], staging: &Staging) -> io::Result<()> {
    let mut frame = [0; STAGING];
    for (at, value) in [staging.blank, staging.returned.start, staging.returned.end].into_iter().enumerate() {
        frame[at * 8..at * 8 + 8].copy_from_slice(&(value as u64).to_le_bytes());
    }
    write_framed(to, Kind::Call, &frame, request, bulk)
}

/// Reads the staging that follows a [`Kind::Call`] header and checks it against the call's `bulk` bytes.
pub fn read_staging(mut from: impl Read, bulk: usize) -> io::Result<Staging> {
    let mut frame = [0; STAGING];
    from.read_exact(&mut frame)?;
    let [blank, start, end] = std::array::from_fn(|at| {
        let word: [u8; 8] = frame[at * 8..at * 8 + 8].try_into().unwrap_or_default();
        usize::try_from(u64::from_le_bytes(word)).unwrap_or(usize::MAX)
    });
    let total = bulk.checked_add(blank).filter(|&total| total <= BULK_LIMIT).ok_or_else(|| invalid("helper message is too large"))?;
    if start > end || end > total {
        return Err(invalid("the call returns pixels outside its staged buffer"));
    }
    Ok(Staging { blank, returned: start..end })
}

fn write_framed(mut to: impl Write, kind: Kind, frame: &[u8], json: &[u8], bulk: &[&[u8]]) -> io::Result<()> {
    let len = bulk.iter().try_fold(0usize, |total, bytes| total.checked_add(bytes.len())).ok_or_else(|| invalid("helper message is too large"))?;
    check_sizes(json.len(), len)?;
    let mut head = Vec::with_capacity(HEADER + frame.len() + json.len());
    head.push(kind as u8);
    head.extend_from_slice(&(json.len() as u32).to_le_bytes());
    head.extend_from_slice(&(len as u32).to_le_bytes());
    head.extend_from_slice(frame);
    head.extend_from_slice(json);
    to.write_all(&head)?;
    for bytes in bulk {
        to.write_all(bytes)?;
    }
    Ok(())
}

fn check_sizes(json: usize, bulk: usize) -> io::Result<()> {
    if json > JSON_LIMIT || bulk > BULK_LIMIT {
        return Err(invalid("helper message is too large"));
    }
    Ok(())
}

pub fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
