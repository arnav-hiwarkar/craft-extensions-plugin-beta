use crate::host::OpError;
use craft_ext_core::limits::LIMITS;
use craft_ext_ipc::EngineKind;
use serde_json::{Map, Number, Value};

const SAFE: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wire {
    Json,
    Cbor,
}

impl Wire {
    pub(crate) fn of(engine: EngineKind) -> Wire {
        match engine {
            EngineKind::Wasm => Wire::Json,
            EngineKind::Js => Wire::Cbor,
        }
    }

    pub(crate) fn json(self, bytes: &[u8]) -> Result<Vec<u8>, OpError> {
        match self {
            Wire::Json => string(bytes).map(<[u8]>::to_vec).ok_or_else(|| OpError::invalid("arguments must be one CBOR byte string holding JSON")),
            Wire::Cbor => serde_json::to_vec(&self.value(bytes)?).map_err(|e| OpError::invalid(e.to_string())),
        }
    }

    pub(crate) fn value(self, bytes: &[u8]) -> Result<Value, OpError> {
        match self {
            Wire::Json => {
                serde_json::from_slice(&self.json(bytes)?).map_err(|e| OpError::invalid(format!("the plugin sent something that is not JSON: {e}")))
            }
            Wire::Cbor => {
                LIMITS.check_cbor(bytes).map_err(|e| OpError::invalid(format!("the plugin sent bad CBOR: {e}")))?;
                let mut reader = Reader { bytes, pos: 0 };
                let value = reader.item()?.ok_or_else(malformed)?;
                if reader.pos == bytes.len() { Ok(value) } else { Err(malformed()) }
            }
        }
    }

    pub(crate) fn encode(self, value: &Value) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Wire::Json => {
                let json = value.to_string();
                head(&mut out, 2, json.len() as u64);
                out.extend_from_slice(json.as_bytes());
            }
            Wire::Cbor => put(&mut out, value),
        }
        out
    }
}

fn string(cbor: &[u8]) -> Option<&[u8]> {
    let (&initial, rest) = cbor.split_first()?;
    if initial >> 5 != 2 && initial >> 5 != 3 {
        return None;
    }
    let width = match initial & 0x1f {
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

fn head(out: &mut Vec<u8>, major: u8, n: u64) {
    let major = major << 5;
    match n {
        0..=23 => out.push(major | n as u8),
        24..=0xff => out.extend_from_slice(&[major | 24, n as u8]),
        0x100..=0xffff => {
            out.push(major | 25);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(major | 26);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
        _ => {
            out.push(major | 27);
            out.extend_from_slice(&n.to_be_bytes());
        }
    }
}

fn put(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(0xf6),
        Value::Bool(b) => out.push(if *b { 0xf5 } else { 0xf4 }),
        Value::Number(n) => match (n.as_u64(), n.as_i64()) {
            (Some(n), _) => head(out, 0, n),
            (None, Some(n)) => head(out, 1, (-1 - n).unsigned_abs()),
            (None, None) => {
                out.push(0xfb);
                out.extend_from_slice(&n.as_f64().unwrap_or(f64::NAN).to_be_bytes());
            }
        },
        Value::String(text) => {
            head(out, 3, text.len() as u64);
            out.extend_from_slice(text.as_bytes());
        }
        Value::Array(items) => {
            head(out, 4, items.len() as u64);
            items.iter().for_each(|item| put(out, item));
        }
        Value::Object(fields) => {
            head(out, 5, fields.len() as u64);
            for (key, item) in fields {
                head(out, 3, key.len() as u64);
                out.extend_from_slice(key.as_bytes());
                put(out, item);
            }
        }
    }
}

fn malformed() -> OpError {
    OpError::invalid("the plugin sent malformed CBOR")
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], OpError> {
        let end = self.pos.checked_add(n).filter(|&end| end <= self.bytes.len()).ok_or_else(malformed)?;
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn argument(&mut self, info: u8) -> Result<Option<u64>, OpError> {
        let width = match info {
            0..=23 => return Ok(Some(u64::from(info))),
            24 => 1,
            25 => 2,
            26 => 4,
            27 => 8,
            31 => return Ok(None),
            _ => return Err(malformed()),
        };
        Ok(Some(self.take(width)?.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b))))
    }

    fn items(&mut self, len: Option<u64>, mut each: impl FnMut(&mut Self, Value) -> Result<(), OpError>) -> Result<(), OpError> {
        let mut count = 0u64;
        while len.is_none_or(|len| count < len) {
            match self.item()? {
                Some(item) => each(self, item)?,
                None if len.is_none() => break,
                None => return Err(malformed()),
            }
            count += 1;
        }
        Ok(())
    }

    fn item(&mut self) -> Result<Option<Value>, OpError> {
        let initial = self.take(1)?[0];
        if initial == 0xff {
            return Ok(None);
        }
        let (major, info) = (initial >> 5, initial & 0x1f);
        let argument = self.argument(info)?;
        let value = match (major, argument) {
            (0, Some(n)) => Value::from(n),
            (1, Some(n)) if n <= SAFE => Value::from(-1 - n as i64),
            (1, Some(n)) => Number::from_f64(-1.0 - n as f64).map_or(Value::Null, Value::Number),
            (2 | 3, _) => {
                let raw = self.chunks(major, argument)?;
                if major == 2 {
                    Value::Array(raw.into_iter().map(Value::from).collect())
                } else {
                    Value::String(String::from_utf8(raw).map_err(|_| OpError::invalid("the plugin sent a string that is not UTF-8"))?)
                }
            }
            (4, len) => {
                let mut items = Vec::new();
                self.items(len, |_, item| {
                    items.push(item);
                    Ok(())
                })?;
                Value::Array(items)
            }
            (5, len) => {
                let mut fields = Map::new();
                self.items(len, |reader, key| {
                    let item = reader.item()?.ok_or_else(malformed)?;
                    let key = match key {
                        Value::String(key) => key,
                        other => other.to_string(),
                    };
                    fields.insert(key, item);
                    Ok(())
                })?;
                Value::Object(fields)
            }
            (6, Some(_)) => self.item()?.ok_or_else(malformed)?,
            (7, _) => match (info, argument) {
                (20, _) => Value::Bool(false),
                (21, _) => Value::Bool(true),
                (22 | 23, _) => Value::Null,
                (25, Some(bits)) => float(half(bits as u16)),
                (26, Some(bits)) => float(f64::from(f32::from_bits(bits as u32))),
                (27, Some(bits)) => float(f64::from_bits(bits)),
                _ => return Err(malformed()),
            },
            _ => return Err(malformed()),
        };
        Ok(Some(value))
    }

    fn chunks(&mut self, major: u8, argument: Option<u64>) -> Result<Vec<u8>, OpError> {
        if let Some(len) = argument {
            return Ok(self.take(usize::try_from(len).map_err(|_| malformed())?)?.to_vec());
        }
        let mut raw = Vec::new();
        loop {
            let initial = self.take(1)?[0];
            if initial == 0xff {
                return Ok(raw);
            }
            if initial >> 5 != major {
                return Err(malformed());
            }
            let len = self.argument(initial & 0x1f)?.ok_or_else(malformed)?;
            raw.extend_from_slice(self.take(usize::try_from(len).map_err(|_| malformed())?)?);
        }
    }
}

fn float(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() <= SAFE as f64 && !(f == 0.0 && f.is_sign_negative()) {
        Value::from(f as i64)
    } else {
        Number::from_f64(f).map_or(Value::Null, Value::Number)
    }
}

fn half(bits: u16) -> f64 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f64::from(bits & 0x3ff);
    sign * match exponent {
        0 => mantissa * 2f64.powi(-24),
        31 if mantissa == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (1.0 + mantissa / 1024.0) * 2f64.powi(exponent - 15),
    }
}

#[cfg(test)]
mod tests {
    use super::Wire;
    use serde_json::json;

    #[test]
    fn js_values_round_trip_through_cbor_and_wasm_values_through_json_strings() {
        let value = json!({ "id": "layer.add", "args": { "name": "Glow", "n": -3, "x": 1.5, "on": true, "none": null, "list": [1, 70000] } });
        assert_eq!(Wire::Cbor.value(&Wire::Cbor.encode(&value)), Ok(value.clone()));
        assert_eq!(Wire::Json.value(&Wire::Json.encode(&value)), Ok(value.clone()));
        assert_eq!(Wire::Json.encode(&json!(1)), vec![0x41, b'1']);
        assert_eq!(Wire::Cbor.value(&[0x82, 0xf9, 0x3c, 0x00, 0x43, 1, 2, 3]), Ok(json!([1, [1, 2, 3]])));
        assert_eq!(Wire::Cbor.value(&[0x82, 0x01]).map_err(|e| e.message), Err("the plugin sent bad CBOR: malformed data".to_string()));
    }
}
