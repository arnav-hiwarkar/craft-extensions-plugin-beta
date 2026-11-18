use crate::pixels::Depth;
use crate::record::{self, Handle, NO_ERR};
use crate::suites::display::{self, PixelMap};
use crate::suites::ports::VRect;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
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
const SP_OK: i32 = 0;
const SP_BAD: i32 = i32::from_be_bytes(*b"Parm");
const SP_UNIMPLEMENTED: i32 = i32::from_be_bytes(*b"!IMP");
const FULL_8: f64 = 255.0;
const FULL_16: f64 = 32768.0;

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

#[derive(Clone, Copy, PartialEq, Eq)]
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

    fn code(self) -> i16 {
        match self {
            Self::Rgb => 0,
            Self::Hsb => 1,
            Self::Cmyk => 2,
            Self::Lab => 3,
            Self::Gray => 4,
            Self::Hsl => 5,
            Self::Xyz => 6,
        }
    }
}

pub extern "C" fn services(info: *mut Info) -> i16 {
    let Some(info) = (unsafe { info.as_mut() }) else { return PARAM_ERR };
    if info.result_space == CHOSEN_SPACE {
        info.result_space = info.source_space;
    }
    let rgb = match info.selector {
        CONVERT => Space::of(info.source_space).map(|space| to_rgb(space, classic_in(space, info.components))),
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
            info.components = classic_out(space, from_rgb(space, rgb));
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

fn is_hue(space: Space) -> bool {
    matches!(space, Space::Hsb | Space::Hsl)
}

fn classic_in(space: Space, c: [i16; 4]) -> [f64; 4] {
    std::array::from_fn(|i| if i == 0 && is_hue(space) { f64::from(c[0].rem_euclid(360)) / 360.0 } else { f64::from(c[i].clamp(0, 255)) / 255.0 })
}

fn classic_out(space: Space, u: [f64; 4]) -> [i16; 4] {
    std::array::from_fn(|i| if i == 0 && is_hue(space) { ((u[0] * 360.0).round() as i16).rem_euclid(360) } else { scaled(u[i], 255.0) as i16 })
}

fn scaled(value: f64, full: f64) -> u16 {
    (value.clamp(0.0, 1.0) * full).round() as u16
}

fn to_rgb(space: Space, u: [f64; 4]) -> [f64; 3] {
    let u = u.map(|v| v.clamp(0.0, 1.0));
    match space {
        Space::Rgb => [u[0], u[1], u[2]],
        Space::Gray => [u[0]; 3],
        Space::Cmyk => {
            let k = 1.0 - u[3];
            [0, 1, 2].map(|i| (1.0 - u[i]) * k)
        }
        Space::Hsb => {
            let (h, s, v) = ((u[0] * 360.0).rem_euclid(360.0), u[1], u[2]);
            hue(h, v * s, v - v * s)
        }
        Space::Hsl => {
            let (h, s, l) = ((u[0] * 360.0).rem_euclid(360.0), u[1], u[2]);
            let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
            hue(h, chroma, l - chroma / 2.0)
        }
        Space::Lab => {
            let (l, a, b) = (u[0] * 100.0, u[1] * 255.0 - 128.0, u[2] * 255.0 - 128.0);
            let fy = (l + 16.0) / 116.0;
            let xyz = [fy + a / 500.0, fy, fy - b / 200.0];
            let lab_inverse = |t: f64| if t > 6.0 / 29.0 { t.powi(3) } else { 3.0 * (6.0f64 / 29.0).powi(2) * (t - 4.0 / 29.0) };
            from_xyz([0, 1, 2].map(|i| lab_inverse(xyz[i]) * WHITE[i]))
        }
        Space::Xyz => from_xyz([u[0], u[1], u[2]]),
    }
}

fn from_rgb(space: Space, rgb: [f64; 3]) -> [f64; 4] {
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
    let turn = h.rem_euclid(360.0) / 360.0;
    match space {
        Space::Rgb => [r, g, b, 0.0],
        Space::Gray => [0.299 * r + 0.587 * g + 0.114 * b, 0.0, 0.0, 0.0],
        Space::Cmyk => {
            let k = 1.0 - max;
            let ink = |v: f64| if k >= 1.0 { 0.0 } else { (1.0 - v - k) / (1.0 - k) };
            [ink(r), ink(g), ink(b), k]
        }
        Space::Hsb => [turn, if max == 0.0 { 0.0 } else { chroma / max }, max, 0.0],
        Space::Hsl => {
            let l = (max + min) / 2.0;
            let s = if chroma == 0.0 { 0.0 } else { chroma / (1.0 - (2.0 * l - 1.0).abs()) };
            [turn, s, l, 0.0]
        }
        Space::Lab => {
            let xyz = to_xyz(rgb);
            let f = |t: f64| if t > (6.0f64 / 29.0).powi(3) { t.cbrt() } else { t / (3.0 * (6.0f64 / 29.0).powi(2)) + 4.0 / 29.0 };
            let [fx, fy, fz] = [0, 1, 2].map(|i| f(xyz[i] / WHITE[i]));
            let l = 116.0 * fy - 16.0;
            let ab = |v: f64| ((v.round() + 128.0) / 255.0).clamp(0.0, 1.0);
            [l / 100.0, ab(500.0 * (fx - fy)), ab(200.0 * (fy - fz)), 0.0]
        }
        Space::Xyz => {
            let [x, y, z] = to_xyz(rgb);
            [x, y, z, 0.0]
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

type ColorId = *mut c_void;
type Color8 = [u8; 4];
type Color16 = [u16; 4];

#[repr(C)]
#[derive(Clone, Copy)]
struct Xyz {
    x: u16,
    y: u16,
    z: u16,
}

#[repr(C)]
struct Suite1 {
    make: extern "C" fn(*mut ColorId) -> i32,
    delete: extern "C" fn(*mut ColorId) -> i32,
    stuff_components: extern "C" fn(ColorId, i16, u8, u8, u8, u8) -> i32,
    extract_components: extern "C" fn(ColorId, i16, *mut u8, *mut u8, *mut u8, *mut u8, *mut u8) -> i32,
    stuff_xyz: extern "C" fn(ColorId, Xyz) -> i32,
    extract_xyz: extern "C" fn(ColorId, *mut Xyz) -> i32,
    convert8: extern "C" fn(i16, i16, *mut Color8, i16) -> i32,
    convert16: extern "C" fn(i16, i16, *mut Color16, i16) -> i32,
    get_native_space: extern "C" fn(ColorId, *mut i16) -> i32,
    is_book_color: extern "C" fn(ColorId, *mut u8) -> i32,
    extract_color_name: extern "C" fn(ColorId, *mut *mut c_void) -> i32,
    pick_color: extern "C" fn(*mut ColorId, *mut c_void) -> i32,
    convert8to16: extern "C" fn(*const u8, *mut u16, i16) -> i32,
    convert16to8: extern "C" fn(*const u16, *mut u8, i16) -> i32,
    convert_to_monitor_rgb: extern "C" fn(i16, *const Color8, *mut Color8, i16) -> i32,
    convert32to8: extern "C" fn(*const f32, *mut u8, i16) -> i32,
}

#[repr(C)]
struct Suite2 {
    base: Suite1,
    convert_for_display: extern "C" fn(*const PixelMap, *mut Color8, i32, *const VRect) -> i32,
    get_display_profile: extern "C" fn(*const VRect, *mut Handle) -> i32,
}

const SUITE_1: Suite1 = Suite1 {
    make,
    delete,
    stuff_components,
    extract_components,
    stuff_xyz,
    extract_xyz,
    convert8,
    convert16,
    get_native_space,
    is_book_color,
    extract_color_name,
    pick_color,
    convert8to16,
    convert16to8,
    convert_to_monitor_rgb,
    convert32to8,
};

static SUITE_ONE: Suite1 = SUITE_1;
static SUITE_TWO: Suite2 = Suite2 { base: SUITE_1, convert_for_display, get_display_profile };

pub fn suite_1() -> *const c_void {
    (&raw const SUITE_ONE).cast()
}

pub fn suite_2() -> *const c_void {
    (&raw const SUITE_TWO).cast()
}

#[derive(Clone, Copy)]
struct Color {
    rgb: [f64; 3],
    native: Space,
}

thread_local! {
    static COLORS: RefCell<BTreeMap<usize, Color>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT_COLOR: Cell<usize> = const { Cell::new(1) };
}

fn color(id: ColorId) -> Option<Color> {
    COLORS.with_borrow(|all| all.get(&(id as usize)).copied())
}

fn set_color(id: ColorId, value: Color) -> i32 {
    COLORS.with_borrow_mut(|all| match all.get_mut(&(id as usize)) {
        Some(slot) => {
            *slot = value;
            SP_OK
        }
        None => SP_BAD,
    })
}

fn give<T>(out: *mut T, value: T) -> bool {
    match unsafe { out.as_mut() } {
        Some(out) => {
            *out = value;
            true
        }
        None => false,
    }
}

fn convert_each<T: Copy>(colors: *mut T, count: i16, convert: impl Fn(T) -> Option<T>) -> i32 {
    let Ok(count) = usize::try_from(count) else { return SP_BAD };
    if colors.is_null() {
        return if count == 0 { SP_OK } else { SP_BAD };
    }
    for color in unsafe { std::slice::from_raw_parts_mut(colors, count) } {
        match convert(*color) {
            Some(converted) => *color = converted,
            None => return SP_BAD,
        }
    }
    SP_OK
}

fn map_values<A: Copy, B>(input: *const A, output: *mut B, count: i16, map: impl Fn(A) -> B) -> i32 {
    let Ok(count) = usize::try_from(count) else { return SP_BAD };
    if count == 0 {
        return SP_OK;
    }
    if input.is_null() || output.is_null() {
        return SP_BAD;
    }
    let input = unsafe { std::slice::from_raw_parts(input, count) };
    let output = unsafe { std::slice::from_raw_parts_mut(output, count) };
    for (to, from) in output.iter_mut().zip(input) {
        *to = map(*from);
    }
    SP_OK
}

fn convert_between<const N: usize>(from: Space, to: Space, components: [f64; N]) -> [f64; 4] {
    let mut unit = [0.0; 4];
    unit[..N].copy_from_slice(&components);
    from_rgb(to, to_rgb(from, unit))
}

extern "C" fn make(id: *mut ColorId) -> i32 {
    if id.is_null() {
        return SP_BAD;
    }
    let key = NEXT_COLOR.replace(NEXT_COLOR.get() + 1);
    COLORS.with_borrow_mut(|all| all.insert(key, Color { rgb: [0.0; 3], native: Space::Rgb }));
    give(id, std::ptr::without_provenance_mut(key));
    SP_OK
}

extern "C" fn delete(id: *mut ColorId) -> i32 {
    let Some(slot) = (unsafe { id.as_mut() }) else { return SP_BAD };
    match COLORS.with_borrow_mut(|all| all.remove(&(*slot as usize))) {
        Some(_) => {
            *slot = std::ptr::null_mut();
            SP_OK
        }
        None => SP_BAD,
    }
}

extern "C" fn stuff_components(id: ColorId, space: i16, c0: u8, c1: u8, c2: u8, c3: u8) -> i32 {
    match Space::of(space) {
        Some(space) => {
            let unit = [c0, c1, c2, c3].map(|c| f64::from(c) / FULL_8);
            set_color(id, Color { rgb: to_rgb(space, unit), native: space })
        }
        None => SP_BAD,
    }
}

extern "C" fn extract_components(id: ColorId, space: i16, c0: *mut u8, c1: *mut u8, c2: *mut u8, c3: *mut u8, in_gamut: *mut u8) -> i32 {
    let (Some(found), Some(space)) = (color(id), Space::of(space)) else { return SP_BAD };
    let [a, b, c, d] = from_rgb(space, found.rgb).map(|u| scaled(u, FULL_8) as u8);
    if !(give(c0, a) && give(c1, b) && give(c2, c) && give(c3, d)) {
        return SP_BAD;
    }
    if !in_gamut.is_null() {
        give(in_gamut, 1);
    }
    SP_OK
}

extern "C" fn stuff_xyz(id: ColorId, xyz: Xyz) -> i32 {
    let unit = [xyz.x, xyz.y, xyz.z].map(|v| f64::from(v) / FULL_8);
    set_color(id, Color { rgb: from_xyz(unit), native: Space::Xyz })
}

extern "C" fn extract_xyz(id: ColorId, out: *mut Xyz) -> i32 {
    let Some(found) = color(id) else { return SP_BAD };
    let [x, y, z] = to_xyz(found.rgb).map(|u| scaled(u, FULL_8));
    if give(out, Xyz { x, y, z }) { SP_OK } else { SP_BAD }
}

extern "C" fn convert8(from: i16, to: i16, colors: *mut Color8, count: i16) -> i32 {
    let (Some(from), Some(to)) = (Space::of(from), Space::of(to)) else { return SP_BAD };
    convert_each(colors, count, |c| Some(convert_between(from, to, c.map(|v| f64::from(v) / FULL_8)).map(|u| scaled(u, FULL_8) as u8)))
}

extern "C" fn convert16(from: i16, to: i16, colors: *mut Color16, count: i16) -> i32 {
    let (Some(from), Some(to)) = (Space::of(from), Space::of(to)) else { return SP_BAD };
    convert_each(colors, count, |c| Some(convert_between(from, to, c.map(|v| f64::from(v) / FULL_16)).map(|u| scaled(u, FULL_16))))
}

extern "C" fn get_native_space(id: ColorId, out: *mut i16) -> i32 {
    match color(id) {
        Some(found) if give(out, found.native.code()) => SP_OK,
        _ => SP_BAD,
    }
}

extern "C" fn is_book_color(id: ColorId, out: *mut u8) -> i32 {
    match color(id) {
        Some(_) if give(out, 0) => SP_OK,
        _ => SP_BAD,
    }
}

extern "C" fn extract_color_name(_id: ColorId, _name: *mut *mut c_void) -> i32 {
    SP_UNIMPLEMENTED
}

extern "C" fn pick_color(_id: *mut ColorId, _prompt: *mut c_void) -> i32 {
    SP_UNIMPLEMENTED
}

extern "C" fn convert8to16(input: *const u8, output: *mut u16, count: i16) -> i32 {
    map_values(input, output, count, |v| scaled(f64::from(v) / FULL_8, FULL_16))
}

extern "C" fn convert16to8(input: *const u16, output: *mut u8, count: i16) -> i32 {
    map_values(input, output, count, |v| scaled(f64::from(v) / FULL_16, FULL_8) as u8)
}

extern "C" fn convert32to8(input: *const f32, output: *mut u8, count: i16) -> i32 {
    map_values(input, output, count, |v| scaled(f64::from(v), FULL_8) as u8)
}

extern "C" fn convert_to_monitor_rgb(from: i16, input: *const Color8, output: *mut Color8, count: i16) -> i32 {
    let Some(from) = Space::of(from) else { return SP_BAD };
    map_values(input, output, count, |c| convert_between(from, Space::Rgb, c.map(|v| f64::from(v) / FULL_8)).map(|u| scaled(u, FULL_8) as u8))
}

extern "C" fn convert_for_display(source: *const PixelMap, output: *mut Color8, row_bytes: i32, area: *const VRect) -> i32 {
    let (Some(map), Some(area)) = (unsafe { source.as_ref() }, unsafe { area.as_ref() }) else { return SP_BAD };
    let Some((width, height, pixels)) = display::rgbx(map, area) else { return SP_BAD };
    let Ok(row_bytes) = usize::try_from(row_bytes) else { return SP_BAD };
    if output.is_null() || row_bytes < width * size_of::<Color8>() {
        return SP_BAD;
    }
    for (row, line) in pixels.chunks_exact(width * 4).take(height).enumerate() {
        let out = unsafe { std::slice::from_raw_parts_mut(output.cast::<u8>().add(row * row_bytes).cast::<Color8>(), width) };
        for (to, from) in out.iter_mut().zip(line.chunks_exact(4)) {
            *to = [from[0], from[1], from[2], 0];
        }
    }
    SP_OK
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayCopyColorSpace(display: u32) -> *mut c_void;
    fn CGColorSpaceCopyICCData(space: *mut c_void) -> *const c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataGetLength(data: *const c_void) -> isize;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(object: *const c_void);
}

fn display_profile() -> Option<Vec<u8>> {
    unsafe {
        let space = CGDisplayCopyColorSpace(CGMainDisplayID());
        if space.is_null() {
            return None;
        }
        let data = CGColorSpaceCopyICCData(space);
        CGColorSpaceRelease(space);
        if data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(CFDataGetBytePtr(data), CFDataGetLength(data).max(0) as usize).to_vec();
        CFRelease(data);
        Some(bytes)
    }
}

extern "C" fn get_display_profile(_area: *const VRect, out: *mut Handle) -> i32 {
    if out.is_null() {
        return SP_BAD;
    }
    match display_profile() {
        Some(bytes) => {
            give(out, record::new_handle_with(bytes));
            SP_OK
        }
        None => SP_BAD,
    }
}
