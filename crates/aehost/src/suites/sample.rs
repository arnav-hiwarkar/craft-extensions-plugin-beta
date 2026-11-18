#![allow(unsafe_code)]

use super::pixel::{Argb, View, write};
use super::{BAD_CALLBACK_PARAM, ERR_NONE};
use crate::cmd::Ref;
use crate::params::from_fixed;
use crate::world::{Depth, LayerDef};
use std::ffi::c_void;

pub const EDGE_ZERO: i32 = 0;
pub const MAX_AREA_TAPS: i64 = 1 << 20;

#[repr(C)]
pub struct SampPb {
    pub x_radius: i32,
    pub y_radius: i32,
    pub area: i32,
    pub src: *mut LayerDef,
    pub samp_behave: i32,
    pub allow_asynch: i32,
    pub motion_blur: i32,
    pub comp_mode: i32,
    pub mask0: *mut c_void,
    pub fcm_table: *mut u8,
    pub fcd_table: *mut u8,
    pub reserved: [i32; 8],
}

#[derive(Clone, Copy)]
enum Filter {
    Nearest,
    Bilinear,
    Area,
}

fn tap(view: &View, x: i32, y: i32, zero: bool) -> Argb {
    if view.contains(x, y) {
        let p = unsafe { view.get(x, y) };
        return p.map(|i, c| if i == 0 { c } else { c * p.alpha() });
    }
    if zero {
        return Argb::CLEAR;
    }
    tap(view, x.clamp(0, view.width - 1), y.clamp(0, view.height - 1), false)
}

fn straight(sum: Argb) -> Argb {
    let a = sum.alpha();
    sum.map(|i, c| {
        if i == 0 {
            c
        } else if a > 0.0 {
            c / a
        } else {
            0.0
        }
    })
}

fn sample(filter: Filter, depth: Depth, x: i32, y: i32, params: *const SampPb, out: *mut c_void) -> i32 {
    let Some(params) = (unsafe { params.as_ref() }) else { return BAD_CALLBACK_PARAM };
    let Some(view) = View::of_depth(params.src, depth) else { return BAD_CALLBACK_PARAM };
    if out.is_null() || view.width == 0 || view.height == 0 {
        return BAD_CALLBACK_PARAM;
    }
    let zero = params.samp_behave == EDGE_ZERO;
    let (fx, fy) = (from_fixed(x), from_fixed(y));
    let value = match filter {
        Filter::Nearest => tap(&view, fx.round() as i32, fy.round() as i32, zero),
        Filter::Bilinear => {
            let (x0, y0) = (fx.floor(), fy.floor());
            let (tx, ty) = ((fx - x0) as f32, (fy - y0) as f32);
            let (x0, y0) = (x0 as i32, y0 as i32);
            let corners = [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)];
            corners.iter().fold(Argb::CLEAR, |acc, &(dx, dy, w)| {
                let p = tap(&view, x0 + dx, y0 + dy, zero);
                acc.map(|i, c| c + p.0[i] * w)
            })
        }
        Filter::Area => {
            let (rx, ry) = (from_fixed(params.x_radius).abs(), from_fixed(params.y_radius).abs());
            let (left, right) = ((fx - rx).round() as i32, (fx + rx).round() as i32);
            let (top, bottom) = ((fy - ry).round() as i32, (fy + ry).round() as i32);
            let taps = (i64::from(right - left) + 1) * (i64::from(bottom - top) + 1);
            if taps > MAX_AREA_TAPS {
                return BAD_CALLBACK_PARAM;
            }
            let mut sum = Argb::CLEAR;
            for sy in top..=bottom {
                for sx in left..=right {
                    let p = tap(&view, sx, sy, zero);
                    sum = sum.map(|i, c| c + p.0[i]);
                }
            }
            sum.map(|_, c| c / taps as f32)
        }
    };
    unsafe { write(out.cast(), depth, straight(value)) };
    ERR_NONE
}

macro_rules! samplers {
    ($depth:expr, $nn:ident, $sub:ident, $area:ident) => {
        pub unsafe extern "C" fn $nn(_: Ref, x: i32, y: i32, params: *const SampPb, out: *mut c_void) -> i32 {
            sample(Filter::Nearest, $depth, x, y, params, out)
        }

        pub unsafe extern "C" fn $sub(_: Ref, x: i32, y: i32, params: *const SampPb, out: *mut c_void) -> i32 {
            sample(Filter::Bilinear, $depth, x, y, params, out)
        }

        pub unsafe extern "C" fn $area(_: Ref, x: i32, y: i32, params: *const SampPb, out: *mut c_void) -> i32 {
            sample(Filter::Area, $depth, x, y, params, out)
        }
    };
}

samplers!(Depth::Eight, nn8, subpixel8, area8);
samplers!(Depth::Sixteen, nn16, subpixel16, area16);
samplers!(Depth::ThirtyTwo, nn_float, subpixel_float, area_float);

pub type Sampler = unsafe extern "C" fn(Ref, i32, i32, *const SampPb, *mut c_void) -> i32;

#[repr(C)]
pub struct SamplingSuite {
    pub nn_sample: Sampler,
    pub subpixel_sample: Sampler,
    pub area_sample: Sampler,
}

pub static SAMPLING8: SamplingSuite = SamplingSuite { nn_sample: nn8, subpixel_sample: subpixel8, area_sample: area8 };
pub static SAMPLING16: SamplingSuite = SamplingSuite { nn_sample: nn16, subpixel_sample: subpixel16, area_sample: area16 };
pub static SAMPLING_FLOAT: SamplingSuite = SamplingSuite { nn_sample: nn_float, subpixel_sample: subpixel_float, area_sample: area_float };
