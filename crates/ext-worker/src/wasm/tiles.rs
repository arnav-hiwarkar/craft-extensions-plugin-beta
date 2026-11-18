use super::fault::{self, Fault};
use super::instance::{Budget, Instance, Logs, Pool};
use craft_ext_ipc::{Buffer, Format};
use rayon::prelude::*;
use serde_json::{Value, json};

const PIXEL: usize = 16;

pub struct Filter<'a> {
    pub ctx: &'a Value,
    pub rows: Option<u32>,
}

struct Band<'a> {
    pixels: &'a mut [u8],
    width: usize,
    height: usize,
    stride: usize,
}

pub fn filter(pool: &Pool, request: &Filter<'_>, buffer: &mut Buffer, budget: &Budget) -> (Logs, Result<(), Fault>) {
    let layout = buffer.layout();
    if layout.format != Format::Rgba32F {
        return (Vec::new(), Err(fault::invalid("a filter lease must be Rgba32F")));
    }
    let Ok(pixels) = buffer.pixels_mut() else { return (Vec::new(), Err(fault::invalid("a filter lease must be ReadWrite"))) };
    let (width, height, stride) = (layout.width as usize, layout.height as usize, layout.stride as usize);
    let rows = request.rows.map_or(height, |r| (r as usize).clamp(1, height));
    let origin = request.ctx.get("origin").and_then(Value::as_array).map(|o| [0, 1].map(|i| o.get(i).and_then(Value::as_f64).unwrap_or(0.0)));
    let [ox, oy] = origin.unwrap_or([0.0, 0.0]);
    let outcomes: Vec<(Logs, Result<(), Fault>)> = pixels
        .par_chunks_mut(stride * rows)
        .enumerate()
        .map(|(i, pixels)| {
            let mut ctx = request.ctx.clone();
            if rows < height
                && let Some(ctx) = ctx.as_object_mut()
            {
                ctx.insert("origin".into(), json!([ox, oy + (i * rows) as f64]));
            }
            let band = Band { height: pixels.len().div_ceil(stride), pixels, width, stride };
            match serde_json::to_vec(&ctx) {
                Ok(ctx) => pool.with(budget, |instance| run(instance, &ctx, band)),
                Err(e) => (Vec::new(), Err(fault::invalid(e.to_string()))),
            }
        })
        .collect();
    let mut logs = Vec::new();
    let mut result = Ok(());
    for (band_logs, outcome) in outcomes {
        logs.extend(band_logs);
        result = result.and(outcome);
    }
    (logs, result)
}

fn run(instance: &mut Instance, ctx: &[u8], band: Band<'_>) -> Result<(), Fault> {
    let Band { pixels, width, height, stride } = band;
    let row_bytes = width * PIXEL;
    let len = row_bytes * height;
    instance.reset()?;
    let ctx_ptr = instance.scratch(ctx)?;
    let (px_ptr, start) = instance.alloc(len)?;
    for (dst, src) in instance.memory_mut()[start..start + len].chunks_exact_mut(row_bytes).zip(rows(pixels, stride, row_bytes)) {
        dst.copy_from_slice(src.ok_or_else(|| fault::invalid("the lease rows are shorter than its width"))?);
    }
    let size = |n: usize| i32::try_from(n).map_err(|_| fault::budget("the tile is too large"));
    let params = (ctx_ptr, size(ctx.len())?, px_ptr, size(width)?, size(height)?);
    let code = instance.call::<(i32, i32, i32, i32, i32), i32>("craft_filter", params)?;
    if code != 0 {
        return Err(fault::internal(format!("the plugin reported an error ({code})")));
    }
    for (src, dst) in instance.memory()[start..start + len].chunks_exact(row_bytes).zip(rows(pixels, stride, row_bytes)) {
        let dst = dst.ok_or_else(|| fault::invalid("the lease rows are shorter than its width"))?;
        for (src, dst) in src.chunks_exact(PIXEL).zip(dst.chunks_exact_mut(PIXEL)) {
            dst.copy_from_slice(&settle(src)?);
        }
    }
    Ok(())
}

fn rows(pixels: &mut [u8], stride: usize, row_bytes: usize) -> impl Iterator<Item = Option<&mut [u8]>> {
    pixels.chunks_mut(stride).map(move |row| row.get_mut(..row_bytes))
}

fn settle(src: &[u8]) -> Result<[u8; PIXEL], Fault> {
    let mut px = [0f32; 4];
    for (v, b) in px.iter_mut().zip(src.chunks_exact(4)) {
        *v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if !v.is_finite() {
            return Err(fault::invalid("the plugin returned an invalid result: a pixel is not a number"));
        }
    }
    px[3] = px[3].clamp(0.0, 1.0);
    if px[3] == 0.0 {
        px[..3].fill(0.0);
    }
    let mut out = [0u8; PIXEL];
    for (dst, v) in out.chunks_exact_mut(4).zip(px) {
        dst.copy_from_slice(&v.to_le_bytes());
    }
    Ok(out)
}
