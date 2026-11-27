use std::io::{self, Read, Write};

pub const JSON_LIMIT: usize = 64 << 20;
pub const BULK_LIMIT: usize = 3 << 30;
pub const HOST_BULK_LIMIT: usize = 64 << 20;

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
    let mut header = [0; 9];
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

pub fn write_message(mut to: impl Write, kind: Kind, json: &[u8], bulk: &[&[u8]]) -> io::Result<()> {
    let len = bulk.iter().try_fold(0usize, |total, bytes| total.checked_add(bytes.len())).ok_or_else(|| invalid("helper message is too large"))?;
    check_sizes(json.len(), len)?;
    let mut header = [0; 9];
    header[0] = kind as u8;
    header[1..5].copy_from_slice(&(json.len() as u32).to_le_bytes());
    header[5..9].copy_from_slice(&(len as u32).to_le_bytes());
    to.write_all(&header)?;
    to.write_all(json)?;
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
