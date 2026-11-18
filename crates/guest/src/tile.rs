//! Brushes and GPU effects: the tile entries next to [`filter!`](crate::filter).
//!
//! A brush (`brush!`) paints one dab into the tile under it. The host cuts the canvas into tiles and
//! calls the brush once per tile the dab touches, in parallel, so a brush sees only its context and
//! its tile's premultiplied RGBA pixels.
//!
//! A GPU effect (`effect!`) declares a WGSL compute shader embedded in the module with
//! [`GpuEffect`]. The host checks the shader, compiles it once and runs it on render textures. An
//! effect may also give a CPU entry over tiles, which the host uses where no GPU is available.
//!
//! ```rust,no_run
//! use craft_guest::{effect, FilterCtx, GpuEffect, Image};
//!
//! const INVERT: GpuEffect = GpuEffect::new("@compute @workgroup_size(8, 8, 1) fn main() {}", "main").params(&["amount"]);
//!
//! fn invert(ctx: &FilterCtx, img: &mut Image<'_>) -> Result<(), String> {
//!     let amount = ctx.f("amount")? as f32;
//!     for px in img.pixels.chunks_exact_mut(4) {
//!         let alpha = px[3];
//!         for c in &mut px[..3] {
//!             *c += amount * (alpha - 2.0 * *c);
//!         }
//!     }
//!     Ok(())
//! }
//!
//! effect!(cpu = invert, gpu = INVERT);
//! # fn main() {}
//! ```

use crate::Values;
use serde::Deserialize;
use serde_json::{Value, json};

/// The context of one brush call: the dab and the tile it lands in.
#[derive(Clone, Debug, Deserialize)]
pub struct BrushCtx {
    /// Parameter values by id.
    pub params: Values,
    /// The dab's centre in canvas pixels.
    pub at: [f64; 2],
    /// The dab's radius in canvas pixels.
    pub radius: f64,
    /// Pen pressure, 0..=1 (1 for a mouse).
    pub pressure: f64,
    /// The stroke's colour, straight RGBA in the working space.
    pub color: [f32; 4],
    /// The tile's top-left corner in canvas pixels.
    pub origin: [f64; 2],
    /// Deterministic seed for this stroke. Derive any randomness from it.
    pub seed: u64,
}

impl BrushCtx {
    /// Access all form values.
    pub fn values(&self) -> crate::Params<'_> {
        crate::Params(&self.params)
    }

    /// The dab's centre relative to the tile's top-left corner.
    pub fn local(&self) -> [f64; 2] {
        [self.at[0] - self.origin[0], self.at[1] - self.origin[1]]
    }
}

/// A WGSL compute shader embedded in an effect module. Build it in a `const`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuEffect {
    wgsl: &'static str,
    entry: &'static str,
    workgroup: [u32; 3],
    params: &'static [&'static str],
}

impl GpuEffect {
    /// The shader `wgsl` (usually `include_str!("effect.wgsl")`) with its compute entry point.
    /// Workgroups default to 8 by 8 by 1.
    pub const fn new(wgsl: &'static str, entry: &'static str) -> GpuEffect {
        GpuEffect { wgsl, entry, workgroup: [8, 8, 1], params: &[] }
    }

    /// The entry point's workgroup size, which must match its `@workgroup_size`.
    pub const fn workgroup(self, workgroup: [u32; 3]) -> GpuEffect {
        GpuEffect { workgroup, ..self }
    }

    /// The form parameters packed, in this order, into the shader's parameter uniform.
    pub const fn params(self, params: &'static [&'static str]) -> GpuEffect {
        GpuEffect { params, ..self }
    }

    /// The declaration the host receives, or why it is incomplete.
    pub fn declaration(&self) -> Result<Value, String> {
        if self.wgsl.trim().is_empty() {
            return Err("the GPU effect has no WGSL source".into());
        }
        if self.entry.is_empty() {
            return Err("the GPU effect names no entry point".into());
        }
        if self.workgroup.contains(&0) {
            return Err("a workgroup size of 0 runs nothing".into());
        }
        Ok(json!({ "wgsl": self.wgsl, "entry": self.entry, "workgroup": self.workgroup, "params": self.params }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incomplete_declaration_says_what_is_missing() {
        assert_eq!(GpuEffect::new(" ", "main").declaration(), Err("the GPU effect has no WGSL source".into()));
        assert_eq!(GpuEffect::new("fn f() {}", "").declaration(), Err("the GPU effect names no entry point".into()));
        assert_eq!(GpuEffect::new("fn f() {}", "f").workgroup([8, 0, 1]).declaration(), Err("a workgroup size of 0 runs nothing".into()));
    }
}
