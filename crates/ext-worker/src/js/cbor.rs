use super::memory;
use craft_ext_core::limits::LIMITS;
use rquickjs::{Array, BigInt, Ctx, Object, Result, String as JsString, Type, TypedArray, Value};

const SAFE: f64 = 9_007_199_254_740_991.0;

pub fn encode(value: &Value<'_>) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put(&mut out, value, 0)?;
    LIMITS.check_cbor(&out).map_err(|e| format!("the value is too large to send: {e}"))?;
    Ok(out)
}

fn put(out: &mut Vec<u8>, value: &Value<'_>, depth: usize) -> std::result::Result<(), String> {
    if depth > LIMITS.cbor_depth {
        return Err(format!("the value is nested deeper than {}", LIMITS.cbor_depth));
    }
    let failed = |e: rquickjs::Error| e.to_string();
    match value.type_of() {
        Type::Uninitialized | Type::Undefined | Type::Null => out.push(0xf6),
        Type::Bool => out.push(if value.as_bool() == Some(true) { 0xf5 } else { 0xf4 }),
        Type::Int => integer(out, i64::from(value.as_int().unwrap_or_default())),
        Type::Float => {
            let f = value.as_float().unwrap_or_default();
            if f.fract() == 0.0 && f.abs() <= SAFE && !(f == 0.0 && f.is_sign_negative()) {
                integer(out, f as i64);
            } else {
                out.push(0xfb);
                out.extend_from_slice(&f.to_be_bytes());
            }
        }
        Type::BigInt => {
            let big = value.clone().into_big_int().ok_or("not a BigInt")?;
            integer(out, big.to_i64().map_err(|_| "a BigInt is outside the 64-bit range".to_owned())?);
        }
        Type::String => {
            let text = value.as_string().ok_or("not a string")?.to_string().map_err(failed)?;
            head(out, 3, text.len() as u64);
            out.extend_from_slice(text.as_bytes());
        }
        Type::Array => {
            let array = value.as_array().ok_or("not an array")?;
            head(out, 4, array.len() as u64);
            for item in array.iter::<Value>() {
                put(out, &item.map_err(failed)?, depth + 1)?;
            }
        }
        Type::Object => {
            let object = value.as_object().ok_or("not an object")?;
            if let Some(bytes) = object.as_typed_array::<u8>() {
                let bytes = memory::bytes(bytes);
                head(out, 2, bytes.len() as u64);
                out.extend_from_slice(&bytes);
                return Ok(());
            }
            let entries = object.props::<String, Value>().collect::<Result<Vec<_>>>().map_err(failed)?;
            head(out, 5, entries.len() as u64);
            for (key, item) in entries {
                head(out, 3, key.len() as u64);
                out.extend_from_slice(key.as_bytes());
                put(out, &item, depth + 1)?;
            }
        }
        other => return Err(format!("a {} cannot be sent to the host", other.as_str())),
    }
    Ok(())
}

fn integer(out: &mut Vec<u8>, n: i64) {
    if n >= 0 { head(out, 0, n.unsigned_abs()) } else { head(out, 1, (-1 - n).unsigned_abs()) }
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

pub fn decode<'js>(ctx: &Ctx<'js>, bytes: &[u8]) -> std::result::Result<Value<'js>, String> {
    LIMITS.check_cbor(bytes).map_err(|e| format!("the host sent bad CBOR: {e}"))?;
    let mut reader = Reader { ctx, bytes, pos: 0 };
    let value = reader.item()?.ok_or("the host sent a stray break")?;
    if reader.pos == bytes.len() { Ok(value) } else { Err("the host sent trailing bytes".into()) }
}

struct Reader<'a, 'js> {
    ctx: &'a Ctx<'js>,
    bytes: &'a [u8],
    pos: usize,
}

impl<'js> Reader<'_, 'js> {
    fn take(&mut self, n: usize) -> std::result::Result<&[u8], String> {
        let end = self.pos.checked_add(n).filter(|&end| end <= self.bytes.len()).ok_or("the host sent truncated CBOR")?;
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn argument(&mut self, info: u8) -> std::result::Result<Option<u64>, String> {
        let width = match info {
            0..=23 => return Ok(Some(u64::from(info))),
            24 => 1,
            25 => 2,
            26 => 4,
            27 => 8,
            31 => return Ok(None),
            _ => return Err("the host sent malformed CBOR".into()),
        };
        Ok(Some(self.take(width)?.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b))))
    }

    fn item(&mut self) -> std::result::Result<Option<Value<'js>>, String> {
        let failed = |e: rquickjs::Error| e.to_string();
        let ctx = self.ctx.clone();
        let initial = self.take(1)?[0];
        let (major, info) = (initial >> 5, initial & 0x1f);
        if initial == 0xff {
            return Ok(None);
        }
        let argument = self.argument(info)?;
        let value = match (major, argument) {
            (0, Some(n)) => number(&ctx, n as f64, i64::try_from(n).ok())?,
            (1, Some(n)) => number(&ctx, -1.0 - n as f64, i64::try_from(n).ok().map(|n| -1 - n))?,
            (2 | 3, _) => {
                let raw = self.chunks(major, argument)?;
                if major == 2 {
                    TypedArray::<u8>::new(ctx, raw).map_err(failed)?.into_value()
                } else {
                    let text = String::from_utf8(raw).map_err(|_| "the host sent a string that is not UTF-8")?;
                    JsString::from_str(ctx, &text).map_err(failed)?.into_value()
                }
            }
            (4, len) => {
                let array = Array::new(ctx).map_err(failed)?;
                let mut index = 0;
                while len.is_none_or(|len| (index as u64) < len) {
                    let Some(item) = self.item()? else {
                        if len.is_none() {
                            break;
                        }
                        return Err("the host sent a stray break".into());
                    };
                    array.set(index, item).map_err(failed)?;
                    index += 1;
                }
                array.into_value()
            }
            (5, len) => {
                let object = Object::new(ctx).map_err(failed)?;
                let mut count = 0u64;
                while len.is_none_or(|len| count < len) {
                    let Some(key) = self.item()? else {
                        if len.is_none() {
                            break;
                        }
                        return Err("the host sent a stray break".into());
                    };
                    let item = self.item()?.ok_or("the host sent a map key without a value")?;
                    let key = if key.is_string() { key } else { JsString::from_str(self.ctx.clone(), &key_text(&key)).map_err(failed)?.into_value() };
                    object.set(key, item).map_err(failed)?;
                    count += 1;
                }
                object.into_value()
            }
            (6, Some(_)) => self.item()?.ok_or("the host sent a tag without a value")?,
            (7, _) => match (info, argument) {
                (20, _) => Value::new_bool(ctx, false),
                (21, _) => Value::new_bool(ctx, true),
                (22, _) => Value::new_null(ctx),
                (23, _) => Value::new_undefined(ctx),
                (25, Some(bits)) => Value::new_float(ctx, half(bits as u16)),
                (26, Some(bits)) => Value::new_float(ctx, f64::from(f32::from_bits(bits as u32))),
                (27, Some(bits)) => Value::new_float(ctx, f64::from_bits(bits)),
                _ => return Err("the host sent an unknown CBOR simple value".into()),
            },
            _ => return Err("the host sent malformed CBOR".into()),
        };
        Ok(Some(value))
    }

    fn chunks(&mut self, major: u8, argument: Option<u64>) -> std::result::Result<Vec<u8>, String> {
        if let Some(len) = argument {
            return Ok(self.take(usize::try_from(len).map_err(|_| "the host sent an oversized string")?)?.to_vec());
        }
        let mut raw = Vec::new();
        loop {
            let initial = self.take(1)?[0];
            if initial == 0xff {
                return Ok(raw);
            }
            if initial >> 5 != major {
                return Err("the host sent a mixed indefinite string".into());
            }
            let len = self.argument(initial & 0x1f)?.ok_or("the host sent a nested indefinite string")?;
            raw.extend_from_slice(self.take(usize::try_from(len).map_err(|_| "the host sent an oversized string")?)?);
        }
    }
}

fn number<'js>(ctx: &Ctx<'js>, approx: f64, exact: Option<i64>) -> std::result::Result<Value<'js>, String> {
    match exact {
        Some(n) if n.unsigned_abs() <= SAFE as u64 => Ok(Value::new_number(ctx.clone(), n as f64)),
        Some(n) => BigInt::from_i64(ctx.clone(), n).map(BigInt::into_value).map_err(|e| e.to_string()),
        None => Ok(Value::new_number(ctx.clone(), approx)),
    }
}

fn key_text(key: &Value<'_>) -> String {
    match key.type_of() {
        Type::Int => key.as_int().unwrap_or_default().to_string(),
        Type::Float => key.as_float().unwrap_or_default().to_string(),
        Type::Bool => key.as_bool().unwrap_or_default().to_string(),
        Type::Null => "null".into(),
        _ => key.type_name().into(),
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
