#![allow(unsafe_code)]

use super::pixel::{Argb, View, read};
use super::{BAD_CALLBACK_PARAM, ERR_NONE};
use crate::cmd::Ref;
use crate::world::{Depth, LRect, LayerDef};
use std::ffi::c_void;

fn color(pixel: *const c_void, depth: Depth) -> Argb {
    if pixel.is_null() { Argb::CLEAR } else { unsafe { read(pixel.cast(), depth) } }
}

fn each(view: View, rect: LRect, f: impl Fn(Argb) -> Argb) {
    for y in rect.top..rect.bottom {
        for x in rect.left..rect.right {
            unsafe { view.put(x, y, f(view.get(x, y))) };
        }
    }
}

pub fn fill(pixel: *const c_void, depth: Depth, rect: *const LRect, world: *mut LayerDef) -> i32 {
    let Some(view) = View::of(world) else { return BAD_CALLBACK_PARAM };
    let value = color(pixel, depth);
    each(view, view.clip(rect), |_| value);
    ERR_NONE
}

pub fn premultiply(forward: bool, world: *mut LayerDef) -> i32 {
    premultiply_onto(world, Argb::CLEAR, forward, world)
}

pub fn premultiply_onto(src: *mut LayerDef, matte: Argb, forward: bool, dst: *mut LayerDef) -> i32 {
    let (Some(from), Some(to)) = (View::of(src), View::of(dst)) else { return BAD_CALLBACK_PARAM };
    if (from.width, from.height, from.depth) != (to.width, to.height, to.depth) {
        return BAD_CALLBACK_PARAM;
    }
    for y in 0..to.height {
        for x in 0..to.width {
            let pixel = unsafe { from.get(x, y) };
            let a = pixel.alpha();
            let out = pixel.map(|i, c| match (i, forward) {
                (0, _) => c,
                (_, true) => c * a + matte.0[i] * (1.0 - a),
                (_, false) if a > 0.0 => (c - matte.0[i] * (1.0 - a)) / a,
                (_, false) => 0.0,
            });
            unsafe { to.put(x, y, out) };
        }
    }
    ERR_NONE
}

pub fn copy(src: *mut LayerDef, dst: *mut LayerDef, src_rect: *const LRect, dst_rect: *const LRect) -> i32 {
    let (Some(from), Some(to)) = (View::of(src), View::of(dst)) else { return BAD_CALLBACK_PARAM };
    let s = unsafe { src_rect.as_ref() }.copied().unwrap_or(from.bounds());
    let d = unsafe { dst_rect.as_ref() }.copied().unwrap_or(to.bounds());
    let (sw, sh, dw, dh) = (s.right - s.left, s.bottom - s.top, d.right - d.left, d.bottom - d.top);
    if sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
        return ERR_NONE;
    }
    let clip = to.clip(&raw const d);
    for y in clip.top..clip.bottom {
        for x in clip.left..clip.right {
            let sx = s.left + ((x - d.left) as i64 * sw as i64 / dw as i64) as i32;
            let sy = s.top + ((y - d.top) as i64 * sh as i64 / dh as i64) as i32;
            let pixel = if from.contains(sx, sy) { unsafe { from.get(sx, sy) } } else { Argb::CLEAR };
            unsafe { to.put(x, y, pixel) };
        }
    }
    ERR_NONE
}

pub fn blend(first: *const LayerDef, second: *const LayerDef, ratio: f32, dst: *mut LayerDef) -> i32 {
    let (Some(a), Some(b), Some(to)) = (View::of(first), View::of(second), View::of(dst)) else { return BAD_CALLBACK_PARAM };
    if [a, b].iter().any(|v| (v.width, v.height, v.depth) != (to.width, to.height, to.depth)) {
        return BAD_CALLBACK_PARAM;
    }
    for y in 0..to.height {
        for x in 0..to.width {
            let (p, q) = unsafe { (a.get(x, y), b.get(x, y)) };
            unsafe { to.put(x, y, p.map(|i, c| c + (q.0[i] - c) * ratio)) };
        }
    }
    ERR_NONE
}

#[repr(C)]
pub struct FillMatteSuite {
    pub fill: unsafe extern "C" fn(Ref, *const c_void, *const LRect, *mut LayerDef) -> i32,
    pub fill16: unsafe extern "C" fn(Ref, *const c_void, *const LRect, *mut LayerDef) -> i32,
    pub fill_float: unsafe extern "C" fn(Ref, *const c_void, *const LRect, *mut LayerDef) -> i32,
    pub premultiply: unsafe extern "C" fn(Ref, i32, *mut LayerDef) -> i32,
    pub premultiply_color: unsafe extern "C" fn(Ref, *mut LayerDef, *const c_void, i32, *mut LayerDef) -> i32,
    pub premultiply_color16: unsafe extern "C" fn(Ref, *mut LayerDef, *const c_void, i32, *mut LayerDef) -> i32,
    pub premultiply_color_float: unsafe extern "C" fn(Ref, *mut LayerDef, *const c_void, i32, *mut LayerDef) -> i32,
}

pub unsafe extern "C" fn fill8(_: Ref, pixel: *const c_void, rect: *const LRect, world: *mut LayerDef) -> i32 {
    fill(pixel, Depth::Eight, rect, world)
}

pub unsafe extern "C" fn fill16(_: Ref, pixel: *const c_void, rect: *const LRect, world: *mut LayerDef) -> i32 {
    fill(pixel, Depth::Sixteen, rect, world)
}

pub unsafe extern "C" fn fill_float(_: Ref, pixel: *const c_void, rect: *const LRect, world: *mut LayerDef) -> i32 {
    fill(pixel, Depth::ThirtyTwo, rect, world)
}

pub unsafe extern "C" fn premultiply_world(_: Ref, forward: i32, world: *mut LayerDef) -> i32 {
    premultiply(forward != 0, world)
}

pub unsafe extern "C" fn premultiply_color8(_: Ref, src: *mut LayerDef, pixel: *const c_void, forward: i32, dst: *mut LayerDef) -> i32 {
    premultiply_onto(src, color(pixel, Depth::Eight), forward != 0, dst)
}

pub unsafe extern "C" fn premultiply_color16(_: Ref, src: *mut LayerDef, pixel: *const c_void, forward: i32, dst: *mut LayerDef) -> i32 {
    premultiply_onto(src, color(pixel, Depth::Sixteen), forward != 0, dst)
}

pub unsafe extern "C" fn premultiply_color_float(_: Ref, src: *mut LayerDef, pixel: *const c_void, forward: i32, dst: *mut LayerDef) -> i32 {
    premultiply_onto(src, color(pixel, Depth::ThirtyTwo), forward != 0, dst)
}

pub static FILL_MATTE: FillMatteSuite = FillMatteSuite {
    fill: fill8,
    fill16,
    fill_float,
    premultiply: premultiply_world,
    premultiply_color: premultiply_color8,
    premultiply_color16,
    premultiply_color_float,
};
