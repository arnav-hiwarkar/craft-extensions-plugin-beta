use crate::pixels::Depth;
use crate::record::{self, NO_ERR};
use std::ffi::c_void;

const CHOOSE: i16 = 0;
const CONVERT: i16 = 1;
const SAMPLE: i16 = 2;
const SPECIAL: i16 = 3;
const CHOSEN_SPACE: i16 = -1;
const FOREGROUND: i32 = 0;
const BACKGROUND: i32 = 1;
const PARAM_ERR: i16 = -50;
const HOST_INSUFFICIENT: i16 = -30900;
const WHITE: [f64; 3] = [0.950_47, 1.0, 1.088_83];

pub const FOREGROUND_RGB: [f64; 3] = [0.0, 0.0, 0.0];
pub const BACKGROUND_RGB: [f64; 3] = [1.0, 1.0, 1.0];

#[repr(C)]
pub struct Info {
    info_size: i32,
    selector: i16,
    source_space: i16,
    result_space: i16,
    result_gamut_valid: u8,
    result_in_gamut: u8,
    reserved_source: *mut c_void,
    reserved_result: *mut c_void,
    components: [i16; 4],
    reserved: *mut c_void,
    parameter: usize,
}

#[repr(C)]
struct Point {
    v: i16,
    h: i16,
}

#[derive(Clone, Copy)]
enum Space {
    Rgb,
    Hsb,
    Cmyk,
    Lab,
    Gray,
    Hsl,
    Xyz,
}

impl Space {
    fn of(code: i16) -> Option<Space> {
        Some(match code {
            0 => Self::Rgb,
            1 => Self::Hsb,
            2 => Self::Cmyk,
            3 => Self::Lab,
            4 => Self::Gray,
            5 => Self::Hsl,
            6 => Self::Xyz,
            _ => return None,
        })
    }
}

pub extern "C" fn services(info: *mut Info) -> i16 {
    let Some(info) = (unsafe { info.as_mut() }) else { return PARAM_ERR };
    if info.result_space == CHOSEN_SPACE {
        info.result_space = info.source_space;
    }
    let rgb = match info.selector {
        CONVERT => Space::of(info.source_space).map(|space| to_rgb(space, info.components)),
        SPECIAL => match (info.parameter & 0xffff_ffff) as u32 as i32 {
            FOREGROUND => Some(FOREGROUND_RGB),
            BACKGROUND => Some(BACKGROUND_RGB),
            _ => None,
        },
        SAMPLE => {
            let point = info.parameter as *const Point;
            unsafe { point.as_ref() }.and_then(|p| record::with_host(None, |host| sample(host.original(), i32::from(p.h), i32::from(p.v))))
        }
        CHOOSE => return HOST_INSUFFICIENT,
        _ => None,
    };
    match (rgb, Space::of(info.result_space)) {
        (Some(rgb), Some(space)) => {
            info.components = from_rgb(space, rgb);
            info.result_gamut_valid = 1;
            info.result_in_gamut = 1;
            NO_ERR
        }
        _ => PARAM_ERR,
    }
}

fn sample(image: &crate::pixels::Image, x: i32, y: i32) -> Option<[f64; 3]> {
    let inside = (0..image.width as i32).contains(&x) && (0..image.height as i32).contains(&y);
    inside.then(|| [0, 1, 2].map(|plane| unit(image.depth(), image.sample(x, y, plane))))
}

pub fn unit(depth: Depth, bytes: &[u8]) -> f64 {
    match depth {
        Depth::Eight => f64::from(bytes[0]) / 255.0,
        Depth::Sixteen => f64::from(u16::from_ne_bytes([bytes[0], bytes[1]])) / 32768.0,
        Depth::ThirtyTwo => f64::from(f32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
    }
}

fn byte(value: f64) -> i16 {
    (value.clamp(0.0, 1.0) * 255.0).round() as i16
}

fn level(value: i16) -> f64 {
    f64::from(value.clamp(0, 255)) / 255.0
}

fn to_rgb(space: Space, c: [i16; 4]) -> [f64; 3] {
    match space {
        Space::Rgb => [level(c[0]), level(c[1]), level(c[2])],
        Space::Gray => [level(c[0]); 3],
        Space::Cmyk => {
            let k = 1.0 - level(c[3]);
            [0, 1, 2].map(|i| (1.0 - level(c[i])) * k)
        }
        Space::Hsb => {
            let (h, s, v) = (f64::from(c[0].rem_euclid(360)), level(c[1]), level(c[2]));
            hue(h, v * s, v - v * s)
        }
        Space::Hsl => {
            let (h, s, l) = (f64::from(c[0].rem_euclid(360)), level(c[1]), level(c[2]));
            let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
            hue(h, chroma, l - chroma / 2.0)
        }
        Space::Lab => {
            let (l, a, b) = (level(c[0]) * 100.0, f64::from(c[1]) - 128.0, f64::from(c[2]) - 128.0);
            let fy = (l + 16.0) / 116.0;
            let xyz = [fy + a / 500.0, fy, fy - b / 200.0];
            let lab_inverse = |t: f64| if t > 6.0 / 29.0 { t.powi(3) } else { 3.0 * (6.0f64 / 29.0).powi(2) * (t - 4.0 / 29.0) };
            from_xyz([0, 1, 2].map(|i| lab_inverse(xyz[i]) * WHITE[i]))
        }
        Space::Xyz => from_xyz([level(c[0]), level(c[1]), level(c[2])]),
    }
}

fn from_rgb(space: Space, rgb: [f64; 3]) -> [i16; 4] {
    let [r, g, b] = rgb.map(|v| v.clamp(0.0, 1.0));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let chroma = max - min;
    let h = if chroma == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / chroma + 2.0)
    } else {
        60.0 * ((r - g) / chroma + 4.0)
    };
    let degrees = (h.round() as i16).rem_euclid(360);
    match space {
        Space::Rgb => [byte(r), byte(g), byte(b), 0],
        Space::Gray => [byte(0.299 * r + 0.587 * g + 0.114 * b), 0, 0, 0],
        Space::Cmyk => {
            let k = 1.0 - max;
            let ink = |v: f64| if k >= 1.0 { 0.0 } else { (1.0 - v - k) / (1.0 - k) };
            [byte(ink(r)), byte(ink(g)), byte(ink(b)), byte(k)]
        }
        Space::Hsb => [degrees, byte(if max == 0.0 { 0.0 } else { chroma / max }), byte(max), 0],
        Space::Hsl => {
            let l = (max + min) / 2.0;
            let s = if chroma == 0.0 { 0.0 } else { chroma / (1.0 - (2.0 * l - 1.0).abs()) };
            [degrees, byte(s), byte(l), 0]
        }
        Space::Lab => {
            let xyz = to_xyz(rgb);
            let f = |t: f64| if t > (6.0f64 / 29.0).powi(3) { t.cbrt() } else { t / (3.0 * (6.0f64 / 29.0).powi(2)) + 4.0 / 29.0 };
            let [fx, fy, fz] = [0, 1, 2].map(|i| f(xyz[i] / WHITE[i]));
            let l = 116.0 * fy - 16.0;
            let ab = |v: f64| (v.round() + 128.0).clamp(0.0, 255.0) as i16;
            [byte(l / 100.0), ab(500.0 * (fx - fy)), ab(200.0 * (fy - fz)), 0]
        }
        Space::Xyz => {
            let [x, y, z] = to_xyz(rgb);
            [byte(x), byte(y), byte(z), 0]
        }
    }
}

fn hue(h: f64, chroma: f64, low: f64) -> [f64; 3] {
    let x = chroma * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u8 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    [r + low, g + low, b + low]
}

fn linear(v: f64) -> f64 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn gamma(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn to_xyz(rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = rgb.map(linear);
    [0.4124 * r + 0.3576 * g + 0.1805 * b, 0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0193 * r + 0.1192 * g + 0.9505 * b]
}

fn from_xyz([x, y, z]: [f64; 3]) -> [f64; 3] {
    [3.2406 * x - 1.5372 * y - 0.4986 * z, -0.9689 * x + 1.8758 * y + 0.0415 * z, 0.0557 * x - 0.2040 * y + 1.0570 * z].map(gamma)
}
