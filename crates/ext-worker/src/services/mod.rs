mod js;
mod kernels;
mod nn;
mod wasm;

#[cfg(test)]
mod tests;

use crate::wasm::fault::{self, Fault, NOT_FOUND};
use serde_json::Value;

pub use js::Leases;
pub use kernels::Image;
pub use wasm::call as wasm_call;

pub type Stop<'a> = dyn Fn() -> Option<Fault> + Sync + 'a;

pub trait Guest {
    fn image(&mut self, at: &Value, what: &str) -> Result<Image, Fault>;
    fn put(&mut self, at: &Value, what: &str, image: &Image) -> Result<(), Fault>;
    fn floats(&mut self, at: &Value, what: &str, group: usize) -> Result<Vec<f32>, Fault>;
    fn model(&mut self, at: &Value) -> Result<Vec<u8>, Fault>;
}

pub fn owns(op: &str) -> bool {
    kernels::lookup(op).is_some() || nn::OPS.contains(&op)
}

pub fn call(op: &str, args: &Value, guest: &mut dyn Guest, stop: &Stop<'_>) -> Result<Value, Fault> {
    match op {
        "nn.load" => nn::load(args, guest),
        "nn.unload" => nn::unload(args),
        "nn.run" => nn::run(args, guest, stop),
        _ => kernel(op, args, guest, stop),
    }
}

fn kernel(op: &str, args: &Value, guest: &mut dyn Guest, stop: &Stop<'_>) -> Result<Value, Fault> {
    let spec = kernels::lookup(op).ok_or_else(|| Fault { code: NOT_FOUND, message: format!("this worker has no operation {op}") })?;
    let mut images = spec.reads.iter().map(|name| guest.image(args.get(*name).unwrap_or(&Value::Null), name)).collect::<Result<Vec<_>, _>>()?;
    let splats = match op {
        "kernel.splat" => guest.floats(args.get("points").unwrap_or(&Value::Null), "points", 8)?,
        _ => Vec::new(),
    };
    let halted = || stop().is_some();
    let out = kernels::run(&halted, op, args, &mut images, &splats).map_err(|why| fault::invalid(format!("{op}: {why}")))?;
    if let Some(halt) = stop() {
        return Err(halt);
    }
    if spec.writes
        && let Some(image) = images.first()
    {
        guest.put(args.get("image").unwrap_or(&Value::Null), "image", image)?;
    }
    Ok(out)
}
