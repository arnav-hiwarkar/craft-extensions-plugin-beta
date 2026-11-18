#![allow(unsafe_code)]

use super::{BAD_CALLBACK_PARAM, ERR_NONE};
use crate::cmd::Ref;
use crate::params::{Pixel8, from_fixed, to_fixed};
use std::ffi::{c_char, c_int};

#[repr(C)]
pub struct AnsiCallbacks {
    pub atan: unsafe extern "C" fn(f64) -> f64,
    pub atan2: unsafe extern "C" fn(f64, f64) -> f64,
    pub ceil: unsafe extern "C" fn(f64) -> f64,
    pub cos: unsafe extern "C" fn(f64) -> f64,
    pub exp: unsafe extern "C" fn(f64) -> f64,
    pub fabs: unsafe extern "C" fn(f64) -> f64,
    pub floor: unsafe extern "C" fn(f64) -> f64,
    pub fmod: unsafe extern "C" fn(f64, f64) -> f64,
    pub hypot: unsafe extern "C" fn(f64, f64) -> f64,
    pub log: unsafe extern "C" fn(f64) -> f64,
    pub log10: unsafe extern "C" fn(f64) -> f64,
    pub pow: unsafe extern "C" fn(f64, f64) -> f64,
    pub sin: unsafe extern "C" fn(f64) -> f64,
    pub sqrt: unsafe extern "C" fn(f64) -> f64,
    pub tan: unsafe extern "C" fn(f64) -> f64,
    pub sprintf: unsafe extern "C" fn(*mut c_char, *const c_char, ...) -> c_int,
    pub strcpy: unsafe extern "C" fn(*mut c_char, *const c_char) -> *mut c_char,
    pub asin: unsafe extern "C" fn(f64) -> f64,
    pub acos: unsafe extern "C" fn(f64) -> f64,
    pub unused: [i32; 1],
}

macro_rules! unary {
    ($($name:ident),*) => {
        $(unsafe extern "C" fn $name(x: f64) -> f64 { x.$name() })*
    };
}

unary!(atan, ceil, cos, exp, floor, sin, sqrt, tan, asin, acos);

unsafe extern "C" fn fabs(x: f64) -> f64 {
    x.abs()
}

unsafe extern "C" fn log(x: f64) -> f64 {
    x.ln()
}

unsafe extern "C" fn log10(x: f64) -> f64 {
    x.log10()
}

unsafe extern "C" fn atan2(y: f64, x: f64) -> f64 {
    y.atan2(x)
}

unsafe extern "C" fn fmod(x: f64, y: f64) -> f64 {
    x % y
}

unsafe extern "C" fn hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}

unsafe extern "C" fn pow(x: f64, y: f64) -> f64 {
    x.powf(y)
}

pub const ANSI: AnsiCallbacks = AnsiCallbacks {
    atan,
    atan2,
    ceil,
    cos,
    exp,
    fabs,
    floor,
    fmod,
    hypot,
    log,
    log10,
    pow,
    sin,
    sqrt,
    tan,
    sprintf: libc::sprintf,
    strcpy: libc::strcpy,
    asin,
    acos,
    unused: [0],
};

#[repr(C)]
pub struct ColorCallbacks {
    pub rgb_to_hls: unsafe extern "C" fn(Ref, *mut Pixel8, *mut i32) -> i32,
    pub hls_to_rgb: unsafe extern "C" fn(Ref, *mut i32, *mut Pixel8) -> i32,
    pub rgb_to_yiq: unsafe extern "C" fn(Ref, *mut Pixel8, *mut i32) -> i32,
    pub yiq_to_rgb: unsafe extern "C" fn(Ref, *mut i32, *mut Pixel8) -> i32,
    pub luminance: unsafe extern "C" fn(Ref, *mut Pixel8, *mut i32) -> i32,
    pub hue: unsafe extern "C" fn(Ref, *mut Pixel8, *mut i32) -> i32,
    pub lightness: unsafe extern "C" fn(Ref, *mut Pixel8, *mut i32) -> i32,
    pub saturation: unsafe extern "C" fn(Ref, *mut Pixel8, *mut i32) -> i32,
}

fn rgb(pixel: &Pixel8) -> [f64; 3] {
    [pixel.red, pixel.green, pixel.blue].map(|c| f64::from(c) / 255.0)
}

fn byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn hls([r, g, b]: [f64; 3]) -> [f64; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let light = (max + min) / 2.0;
    let delta = max - min;
    if delta == 0.0 {
        return [0.0, light, 0.0];
    }
    let saturation = if light <= 0.5 { delta / (max + min) } else { delta / (2.0 - max - min) };
    let sector = if max == r {
        (g - b) / delta
    } else if max == g {
        2.0 + (b - r) / delta
    } else {
        4.0 + (r - g) / delta
    };
    [(sector / 6.0).rem_euclid(1.0), light, saturation]
}

pub fn from_hls([h, l, s]: [f64; 3]) -> [f64; 3] {
    if s == 0.0 {
        return [l; 3];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let channel = |t: f64| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)]
}

pub fn yiq([r, g, b]: [f64; 3]) -> [f64; 3] {
    [0.299 * r + 0.587 * g + 0.114 * b, 0.596 * r - 0.274 * g - 0.322 * b, 0.211 * r - 0.523 * g + 0.312 * b]
}

pub fn from_yiq([y, i, q]: [f64; 3]) -> [f64; 3] {
    [y + 0.956 * i + 0.621 * q, y - 0.272 * i - 0.647 * q, y - 1.106 * i + 1.703 * q]
}

unsafe fn to_triple(pixel: *mut Pixel8, out: *mut i32, f: fn([f64; 3]) -> [f64; 3]) -> i32 {
    let (Some(pixel), false) = (unsafe { pixel.as_ref() }, out.is_null()) else { return BAD_CALLBACK_PARAM };
    for (i, v) in f(rgb(pixel)).into_iter().enumerate() {
        unsafe { *out.add(i) = to_fixed(v) };
    }
    ERR_NONE
}

unsafe fn from_triple(triple: *mut i32, pixel: *mut Pixel8, f: fn([f64; 3]) -> [f64; 3]) -> i32 {
    let (false, Some(pixel)) = (triple.is_null(), unsafe { pixel.as_mut() }) else { return BAD_CALLBACK_PARAM };
    let [r, g, b] = f(std::array::from_fn(|i| from_fixed(unsafe { *triple.add(i) })));
    (pixel.red, pixel.green, pixel.blue) = (byte(r), byte(g), byte(b));
    ERR_NONE
}

unsafe fn measure(pixel: *mut Pixel8, out: *mut i32, f: fn([f64; 3]) -> f64) -> i32 {
    let (Some(pixel), Some(out)) = (unsafe { pixel.as_ref() }, unsafe { out.as_mut() }) else { return BAD_CALLBACK_PARAM };
    *out = f(rgb(pixel)).round() as i32;
    ERR_NONE
}

unsafe extern "C" fn rgb_to_hls(_: Ref, pixel: *mut Pixel8, out: *mut i32) -> i32 {
    unsafe { to_triple(pixel, out, hls) }
}

unsafe extern "C" fn hls_to_rgb(_: Ref, triple: *mut i32, pixel: *mut Pixel8) -> i32 {
    unsafe { from_triple(triple, pixel, from_hls) }
}

unsafe extern "C" fn rgb_to_yiq(_: Ref, pixel: *mut Pixel8, out: *mut i32) -> i32 {
    unsafe { to_triple(pixel, out, yiq) }
}

unsafe extern "C" fn yiq_to_rgb(_: Ref, triple: *mut i32, pixel: *mut Pixel8) -> i32 {
    unsafe { from_triple(triple, pixel, from_yiq) }
}

unsafe extern "C" fn luminance(_: Ref, pixel: *mut Pixel8, out: *mut i32) -> i32 {
    unsafe { measure(pixel, out, |c| yiq(c)[0] * 25500.0) }
}

unsafe extern "C" fn hue(_: Ref, pixel: *mut Pixel8, out: *mut i32) -> i32 {
    unsafe { measure(pixel, out, |c| hls(c)[0] * 255.0) }
}

unsafe extern "C" fn lightness(_: Ref, pixel: *mut Pixel8, out: *mut i32) -> i32 {
    unsafe { measure(pixel, out, |c| hls(c)[1] * 255.0) }
}

unsafe extern "C" fn saturation(_: Ref, pixel: *mut Pixel8, out: *mut i32) -> i32 {
    unsafe { measure(pixel, out, |c| hls(c)[2] * 255.0) }
}

pub const COLOR: ColorCallbacks = ColorCallbacks { rgb_to_hls, hls_to_rgb, rgb_to_yiq, yiq_to_rgb, luminance, hue, lightness, saturation };
