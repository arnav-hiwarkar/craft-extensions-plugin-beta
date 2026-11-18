use super::fault::{self, Fault};
use serde_json::Value;

pub fn decode(cbor: &[u8]) -> Result<Value, Fault> {
    let bytes = unwrap(cbor).ok_or_else(|| fault::invalid("arguments must be one CBOR byte string holding JSON"))?;
    serde_json::from_slice(bytes).map_err(|e| fault::invalid(format!("arguments are not JSON: {e}")))
}

pub fn encode(json: &[u8]) -> Vec<u8> {
    let len = json.len() as u64;
    let mut out = Vec::with_capacity(json.len() + 9);
    match len {
        0..24 => out.push(0x40 | len as u8),
        24..0x100 => out.extend([0x58, len as u8]),
        0x100..0x1_0000 => out.extend([&[0x59][..], &(len as u16).to_be_bytes()].concat()),
        0x1_0000..0x1_0000_0000 => out.extend([&[0x5a][..], &(len as u32).to_be_bytes()].concat()),
        _ => out.extend([&[0x5b][..], &len.to_be_bytes()].concat()),
    }
    out.extend_from_slice(json);
    out
}

fn unwrap(cbor: &[u8]) -> Option<&[u8]> {
    let (&head, rest) = cbor.split_first()?;
    if head >> 5 != 2 && head >> 5 != 3 {
        return None;
    }
    let width = match head & 0x1f {
        n @ 0..24 => return (rest.len() == usize::from(n)).then_some(rest),
        24 => 1,
        25 => 2,
        26 => 4,
        27 => 8,
        _ => return None,
    };
    let (len, body) = rest.split_at_checked(width)?;
    let len = len.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
    (body.len() as u64 == len).then_some(body)
}
