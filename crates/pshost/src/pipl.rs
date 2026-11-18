pub const FILTER: [u8; 4] = *b"8BFM";

const VENDOR: [u8; 4] = *b"8BIM";
const RESOURCE: [u8; 4] = *b"PiPL";
const PREFERRED_ID: i16 = 16000;
const KIND: [u8; 4] = *b"kind";
const NAME: [u8; 4] = *b"name";
const CATEGORY: [u8; 4] = *b"catg";
const MAX_PROPERTIES: usize = 4096;

#[cfg(target_arch = "aarch64")]
pub const CODE: [u8; 4] = *b"ma64";
#[cfg(target_arch = "aarch64")]
pub const FOREIGN: [u8; 4] = *b"mi64";
#[cfg(target_arch = "x86_64")]
pub const CODE: [u8; 4] = *b"mi64";
#[cfg(target_arch = "x86_64")]
pub const FOREIGN: [u8; 4] = *b"ma64";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pipl {
    pub kind: [u8; 4],
    pub name: String,
    pub category: String,
    pub entry: Option<String>,
    pub foreign: Option<String>,
}

#[derive(Clone, Copy)]
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    big: bool,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], big: bool) -> Reader<'a> {
        Reader { bytes, at: 0, big }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(len).filter(|end| *end <= self.bytes.len()).ok_or("the PiPL resource is truncated")?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn word<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut word = [0u8; N];
        word.copy_from_slice(self.take(N)?);
        if !self.big {
            word.reverse();
        }
        Ok(word)
    }

    fn u16(&mut self) -> Result<u16, String> {
        self.word().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.word().map(u32::from_be_bytes)
    }

    fn at(&self, at: usize) -> Reader<'a> {
        Reader { at, ..*self }
    }
}

pub fn from_resource_file(file: &[u8]) -> Result<Option<Pipl>, String> {
    let mut header = Reader::new(file, true);
    let data = header.u32()? as usize;
    let map = header.u32()? as usize;
    let mut map_reader = Reader::new(file, true).at(map.checked_add(24).ok_or("the resource map is truncated")?);
    let types = map + usize::from(map_reader.u16()?);
    let mut list = Reader::new(file, true).at(types);
    let count = usize::from(list.u16()?) + 1;
    for _ in 0..count {
        let kind = list.word::<4>()?;
        let refs = usize::from(list.u16()?) + 1;
        let first = types + usize::from(list.u16()?);
        if kind != RESOURCE {
            continue;
        }
        let mut chosen = None;
        for index in 0..refs {
            let mut entry = Reader::new(file, true).at(first + index * 12);
            let id = entry.u16()? as i16;
            entry.take(2)?;
            let offset = entry.u32()? & 0x00ff_ffff;
            if chosen.is_none() || id == PREFERRED_ID {
                chosen = Some(offset as usize);
            }
        }
        let Some(offset) = chosen else { continue };
        let mut body = Reader::new(file, true).at(data + offset);
        let len = body.u32()? as usize;
        return parse(body.take(len)?).map(Some);
    }
    Ok(None)
}

pub fn parse(bytes: &[u8]) -> Result<Pipl, String> {
    let big = bytes.get(6..10).is_none_or(|vendor| vendor == VENDOR);
    let mut reader = Reader::new(bytes, big);
    if reader.u16()? != 0 {
        return Err("the PiPL version is not 0".into());
    }
    let count = reader.u32()? as usize;
    if count > MAX_PROPERTIES {
        return Err(format!("the PiPL lists {count} properties, more than {MAX_PROPERTIES}"));
    }
    let mut pipl = Pipl { kind: [0; 4], name: String::new(), category: String::new(), entry: None, foreign: None };
    for _ in 0..count {
        let vendor = reader.word::<4>()?;
        let key = reader.word::<4>()?;
        reader.take(4)?;
        let len = reader.u32()? as usize;
        let data = reader.take(len)?;
        reader.at = (reader.at + len.next_multiple_of(4) - len).min(bytes.len());
        if vendor != VENDOR {
            continue;
        }
        match key {
            KIND => pipl.kind = Reader::new(data, big).word()?,
            NAME => pipl.name = pascal(data)?,
            CATEGORY => pipl.category = pascal(data)?,
            CODE => pipl.entry = Some(c_string(data)?),
            FOREIGN => pipl.foreign = Some(c_string(data)?),
            _ => {}
        }
    }
    Ok(pipl)
}

fn pascal(data: &[u8]) -> Result<String, String> {
    let len = usize::from(*data.first().ok_or("a PiPL string is empty")?);
    let text = data.get(1..1 + len).ok_or("a PiPL string is truncated")?;
    Ok(String::from_utf8_lossy(text).into_owned())
}

fn c_string(data: &[u8]) -> Result<String, String> {
    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
    let name = std::str::from_utf8(&data[..end]).map_err(|_| "the PiPL entry point name is not UTF-8")?;
    if name.is_empty() { Err("the PiPL entry point name is empty".into()) } else { Ok(name.to_owned()) }
}
