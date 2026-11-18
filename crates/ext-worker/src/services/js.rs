use super::{Guest, Image};
use crate::wasm::fault::{self, Fault};
use craft_ext_ipc::{Buffer, Format, Session};
use serde_json::Value;

const PIXEL: usize = 16;

pub struct Leases<'a, 'b> {
    pub session: &'a mut Session<'b>,
    pub package: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
}

impl Leases<'_, '_> {
    fn lease(&mut self, at: &Value, what: &str) -> Result<&mut Buffer, Fault> {
        let id = at.as_u64().ok_or_else(|| fault::invalid(format!("{what} must be a lease id")))?;
        self.session.buffer(id).ok_or_else(|| fault::invalid(format!("{what}: lease {id} is not lent to this call")))
    }

    fn pixels(&mut self, at: &Value, what: &str) -> Result<&mut Buffer, Fault> {
        let buffer = self.lease(at, what)?;
        if buffer.layout().format != Format::Rgba32F {
            return Err(fault::invalid(format!("{what} must be an rgba32f lease")));
        }
        Ok(buffer)
    }
}

impl Guest for Leases<'_, '_> {
    fn image(&mut self, at: &Value, what: &str) -> Result<Image, Fault> {
        let buffer = self.pixels(at, what)?;
        let layout = buffer.layout();
        let (width, height) = (layout.width as usize, layout.height as usize);
        let mut px = Vec::with_capacity(width * height * 4);
        for y in 0..layout.height {
            let row = buffer.row(y).ok_or_else(|| fault::invalid(format!("{what} is shorter than its height")))?;
            px.extend(row[..width * PIXEL].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
        }
        Ok(Image { width, height, px })
    }

    fn put(&mut self, at: &Value, what: &str, image: &Image) -> Result<(), Fault> {
        let buffer = self.pixels(at, what)?;
        let layout = buffer.layout();
        let (width, height) = (layout.width as usize, layout.height as usize);
        if (width, height) != (image.width, image.height) {
            return Err(fault::invalid(format!("{what} is {width}x{height} but the result is {}x{}", image.width, image.height)));
        }
        for (y, src) in image.px.chunks_exact(width * 4).enumerate() {
            let row = buffer.row_mut(y as u32).map_err(|_| fault::invalid(format!("{what} is a read-only lease")))?;
            for (dst, v) in row[..width * PIXEL].as_chunks_mut::<4>().0.iter_mut().zip(src) {
                *dst = if v.is_finite() { *v } else { 0.0 }.to_le_bytes();
            }
        }
        Ok(())
    }

    fn floats(&mut self, at: &Value, what: &str, _group: usize) -> Result<Vec<f32>, Fault> {
        let list = at.as_array().ok_or_else(|| fault::invalid(format!("{what} must be a list of numbers")))?;
        list.iter().map(|v| v.as_f64().map(|f| f as f32).ok_or_else(|| fault::invalid(format!("{what} must hold numbers")))).collect()
    }

    fn model(&mut self, at: &Value) -> Result<Vec<u8>, Fault> {
        if let Some(path) = at.get("path").and_then(Value::as_str) {
            return (self.package)(path).map_err(|e| fault::invalid(format!("model: {e}")));
        }
        let bytes = at.get("bytes").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
        let (Some(lease), Some(bytes)) = (at.get("lease"), bytes) else {
            return Err(fault::invalid("model must be {path} inside the package or {lease, bytes} for a lent file"));
        };
        let buffer = self.lease(lease, "model")?;
        buffer.pixels().get(..bytes).map(<[u8]>::to_vec).ok_or_else(|| fault::invalid(format!("model: the lease holds fewer than {bytes} bytes")))
    }
}
