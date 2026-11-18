use std::fmt;

#[cfg(target_arch = "aarch64")]
pub const ENTRY_KEY: [u8; 4] = *b"ma64";
#[cfg(not(target_arch = "aarch64"))]
pub const ENTRY_KEY: [u8; 4] = *b"mi64";

const RESOURCE: [u8; 4] = *b"PiPL";
const VENDOR: [u8; 4] = *b"8BIM";
const EFFECT: [u8; 4] = *b"eFKT";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pipl {
    pub name: String,
    pub category: String,
    pub match_name: String,
    pub entry: String,
    pub version: u32,
    pub out_flags: u32,
    pub out_flags2: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PiplError {
    NoResource,
    Malformed,
    NotAnEffect,
    NoEntry,
}

impl fmt::Display for PiplError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoResource => "the resource fork holds no PiPL",
            Self::Malformed => "the PiPL is malformed",
            Self::NotAnEffect => "the PiPL kind is not eFKT",
            Self::NoEntry => "the PiPL names no entry point for this architecture",
        })
    }
}

pub fn from_fork(fork: &[u8]) -> Result<Pipl, PiplError> {
    parse(resource(fork, RESOURCE).ok_or(PiplError::NoResource)?)
}

pub fn parse(bytes: &[u8]) -> Result<Pipl, PiplError> {
    let count = be32(bytes, 6).ok_or(PiplError::Malformed)?;
    let mut pipl = Pipl {
        name: String::new(),
        category: String::new(),
        match_name: String::new(),
        entry: String::new(),
        version: 0,
        out_flags: 0,
        out_flags2: 0,
    };
    let (mut at, mut effect) = (10, false);
    for _ in 0..count {
        let head = get(bytes, at, 16).ok_or(PiplError::Malformed)?;
        let len = be32(head, 12).ok_or(PiplError::Malformed)? as usize;
        let data = get(bytes, at + 16, len).ok_or(PiplError::Malformed)?;
        if head[..4] != VENDOR {
            return Err(PiplError::Malformed);
        }
        let number = be32(data, 0).unwrap_or(0);
        match <[u8; 4]>::try_from(&head[4..8]).map_err(|_| PiplError::Malformed)? {
            [b'k', b'i', b'n', b'd'] => effect = data.get(..4) == Some(&EFFECT[..]),
            [b'n', b'a', b'm', b'e'] => pipl.name = pstring(data),
            [b'c', b'a', b't', b'g'] => pipl.category = pstring(data),
            [b'e', b'M', b'N', b'A'] => pipl.match_name = pstring(data),
            [b'e', b'V', b'E', b'R'] => pipl.version = number,
            [b'e', b'G', b'L', b'O'] => pipl.out_flags = number,
            [b'e', b'G', b'L', b'2'] => pipl.out_flags2 = number,
            key if key == ENTRY_KEY => pipl.entry = cstring(data),
            _ => {}
        }
        at += 16 + len.next_multiple_of(4);
    }
    if !effect {
        return Err(PiplError::NotAnEffect);
    }
    if pipl.entry.is_empty() {
        return Err(PiplError::NoEntry);
    }
    Ok(pipl)
}

fn resource(fork: &[u8], kind: [u8; 4]) -> Option<&[u8]> {
    let data = be32(fork, 0)? as usize;
    let map = be32(fork, 4)? as usize;
    let types = map + be16(fork, map + 24)? as usize;
    let count = usize::from(be16(fork, types)?.wrapping_add(1));
    (0..count).find_map(|t| {
        let entry = types + 2 + t * 8;
        if get(fork, entry, 4)? != kind {
            return None;
        }
        let reference = types + be16(fork, entry + 6)? as usize;
        let offset = data + be24(fork, reference + 5)?;
        get(fork, offset + 4, be32(fork, offset)? as usize)
    })
}

fn get(bytes: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    bytes.get(at..at.checked_add(len)?)
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(get(bytes, at, 2)?.try_into().ok()?))
}

fn be24(bytes: &[u8], at: usize) -> Option<usize> {
    let b = get(bytes, at, 3)?;
    Some(usize::from(b[0]) << 16 | usize::from(b[1]) << 8 | usize::from(b[2]))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(get(bytes, at, 4)?.try_into().ok()?))
}

fn pstring(data: &[u8]) -> String {
    let len = data.first().map_or(0, |n| usize::from(*n));
    String::from_utf8_lossy(data.get(1..1 + len).unwrap_or_default()).into_owned()
}

fn cstring(data: &[u8]) -> String {
    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
    String::from_utf8_lossy(&data[..end]).into_owned()
}
