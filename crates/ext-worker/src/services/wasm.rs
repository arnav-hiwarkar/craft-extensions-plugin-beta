use super::{Guest, Image, Lent};
use crate::wasm::fault::{self, CANCELLED, Fault};
use craft_ext_ipc::Cancel;
use serde_json::{Value, json};
use std::time::Instant;

const PIXEL: usize = 16;

struct Linear<'a>(&'a mut [u8], &'a Lent);

pub fn call(op: &str, args: &[u8], memory: &mut [u8], lent: &Lent, deadline: Instant, cancel: &Cancel) -> (i64, Vec<u8>) {
    let stop = || {
        if cancel.is_cancelled() {
            Some(Fault { code: CANCELLED, message: "cancelled".into() })
        } else if Instant::now() >= deadline {
            Some(fault::budget("the plugin took too long"))
        } else {
            None
        }
    };
    let outcome = match args {
        [] => Ok(Value::Null),
        bytes => serde_json::from_slice(bytes).map_err(|e| fault::invalid(format!("{op}: the arguments are not JSON: {e}"))),
    }
    .and_then(|args| super::call(op, &args, &mut Linear(memory, lent), &stop));
    match outcome {
        Ok(value) => {
            let bytes = serde_json::to_vec(&value).unwrap_or_default();
            (i64::try_from(bytes.len()).unwrap_or(i64::MAX), bytes)
        }
        Err(f) => (i64::from(f.code), serde_json::to_vec(&json!({ "error": f.code, "message": f.message })).unwrap_or_default()),
    }
}

fn whole(at: &Value, what: &str, field: &str) -> Result<usize, Fault> {
    at.get(field)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| fault::invalid(format!("{what}.{field} must be a whole number")))
}

fn region(at: &Value, what: &str) -> Result<(usize, usize, usize), Fault> {
    let (ptr, width, height) = (whole(at, what, "ptr")?, whole(at, what, "width")?, whole(at, what, "height")?);
    if width == 0 || height == 0 {
        return Err(fault::invalid(format!("{what} must be at least 1 pixel on each side")));
    }
    Ok((ptr, width, height))
}

impl Linear<'_> {
    fn span(&self, ptr: usize, len: Option<usize>, what: &str) -> Result<std::ops::Range<usize>, Fault> {
        len.and_then(|len| ptr.checked_add(len))
            .filter(|end| *end <= self.0.len())
            .map(|end| ptr..end)
            .ok_or_else(|| fault::invalid(format!("{what} lies outside the plugin's memory")))
    }
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

impl Guest for Linear<'_> {
    fn image(&mut self, at: &Value, what: &str) -> Result<Image, Fault> {
        let (ptr, width, height) = region(at, what)?;
        let span = self.span(ptr, width.checked_mul(height).and_then(|n| n.checked_mul(PIXEL)), what)?;
        Ok(Image { width, height, px: floats(&self.0[span]) })
    }

    fn put(&mut self, at: &Value, what: &str, image: &Image) -> Result<(), Fault> {
        let (ptr, width, height) = region(at, what)?;
        if (width, height) != (image.width, image.height) {
            return Err(fault::invalid(format!("{what} is {width}x{height} but the result is {}x{}", image.width, image.height)));
        }
        let span = self.span(ptr, image.px.len().checked_mul(4), what)?;
        for (dst, v) in self.0[span].as_chunks_mut::<4>().0.iter_mut().zip(&image.px) {
            *dst = if v.is_finite() { *v } else { 0.0 }.to_le_bytes();
        }
        Ok(())
    }

    fn floats(&mut self, at: &Value, what: &str, group: usize) -> Result<Vec<f32>, Fault> {
        let (ptr, count) = (whole(at, what, "ptr")?, whole(at, what, "count")?);
        let span = self.span(ptr, count.checked_mul(group * 4), what)?;
        Ok(floats(&self.0[span]))
    }

    fn model(&mut self, at: &Value) -> Result<Vec<u8>, Fault> {
        if at.get("lease").is_some() {
            let lent = self.1;
            return super::lent_file(at, |id| lent.get(&id).ok_or_else(|| fault::invalid(format!("model: lease {id} is not lent to this call"))));
        }
        let (ptr, len) = (whole(at, "model", "ptr")?, whole(at, "model", "len")?);
        let span = self.span(ptr, Some(len), "model")?;
        Ok(self.0[span].to_vec())
    }
}
