use crate::record::NO_ERR;
use crate::suites::ports::VRect;
use std::ffi::c_void;

const PARAM_ERR: i16 = -50;
const MODE_GRAY: i32 = 1;
const MODE_RGB: i32 = 3;
const MODE_GRAY16: i32 = 10;
const MODE_RGB48: i32 = 11;
const ALPHA_NONE_SKIP_LAST: u32 = 5;
const MAX_SIDE: i32 = 1 << 14;

#[repr(C)]
pub struct PixelMap {
    version: i32,
    bounds: VRect,
    image_mode: i32,
    row_bytes: i32,
    col_bytes: i32,
    plane_bytes: i32,
    base_addr: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Transform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *const c_void;
    fn CFRelease(object: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGDataProviderCreateWithCFData(data: *const c_void) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        info: u32,
        provider: *mut c_void,
        decode: *const f64,
        interpolate: bool,
        intent: i32,
    ) -> *mut c_void;
    fn CGImageRelease(image: *mut c_void);
    fn CGContextGetCTM(context: *mut c_void) -> Transform;
    fn CGContextSaveGState(context: *mut c_void);
    fn CGContextRestoreGState(context: *mut c_void);
    fn CGContextTranslateCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextScaleCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextDrawImage(context: *mut c_void, rect: Rect, image: *mut c_void);
}

pub extern "C" fn display_pixels(source: *const PixelMap, area: *const VRect, row: i32, column: i32, context: *mut c_void) -> i16 {
    let (Some(map), Some(area)) = (unsafe { source.as_ref() }, unsafe { area.as_ref() }) else { return PARAM_ERR };
    if context.is_null() || map.base_addr.is_null() {
        return PARAM_ERR;
    }
    match rgbx(map, area) {
        Some((width, height, pixels)) if draw(context, column, row, width, height, &pixels) => NO_ERR,
        _ => PARAM_ERR,
    }
}

pub fn rgbx(map: &PixelMap, area: &VRect) -> Option<(usize, usize, Vec<u8>)> {
    let (planes, wide) = match (map.image_mode, map.plane_bytes) {
        (MODE_RGB, 1) => (3, false),
        (MODE_GRAY, 1) => (1, false),
        (MODE_RGB48, 2) | (MODE_RGB, 2) => (3, true),
        (MODE_GRAY16, 2) | (MODE_GRAY, 2) => (1, true),
        _ => return None,
    };
    let inside = map.bounds.top <= area.top && map.bounds.left <= area.left && area.bottom <= map.bounds.bottom && area.right <= map.bounds.right;
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if !inside || !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return None;
    }
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let pixel =
                isize::try_from(i64::from(y - map.bounds.top) * i64::from(map.row_bytes) + i64::from(x - map.bounds.left) * i64::from(map.col_bytes))
                    .ok()?;
            let base = unsafe { map.base_addr.cast::<u8>().offset(pixel) };
            let channel = |plane: i32| unsafe {
                let at = base.offset((plane * map.plane_bytes) as isize);
                if wide { ((u32::from(at.cast::<u16>().read_unaligned().min(32768)) * 255 + 16384) / 32768) as u8 } else { at.read() }
            };
            let [r, g, b] = if planes == 3 { [channel(0), channel(1), channel(2)] } else { [channel(0); 3] };
            out.extend_from_slice(&[r, g, b, u8::MAX]);
        }
    }
    Some((width as usize, height as usize, out))
}

fn draw(context: *mut c_void, x: i32, y: i32, width: usize, height: usize, pixels: &[u8]) -> bool {
    unsafe {
        let data = CFDataCreate(std::ptr::null(), pixels.as_ptr(), pixels.len() as isize);
        let provider = CGDataProviderCreateWithCFData(data);
        CFRelease(data);
        let space = CGColorSpaceCreateDeviceRGB();
        let image = CGImageCreate(width, height, 8, 32, width * 4, space, ALPHA_NONE_SKIP_LAST, provider, std::ptr::null(), false, 0);
        CGColorSpaceRelease(space);
        CGDataProviderRelease(provider);
        if image.is_null() {
            return false;
        }
        let (w, h) = (width as f64, height as f64);
        CGContextSaveGState(context);
        if CGContextGetCTM(context).d < 0.0 {
            CGContextTranslateCTM(context, f64::from(x), f64::from(y) + h);
            CGContextScaleCTM(context, 1.0, -1.0);
            CGContextDrawImage(context, Rect { x: 0.0, y: 0.0, width: w, height: h }, image);
        } else {
            CGContextDrawImage(context, Rect { x: f64::from(x), y: f64::from(y), width: w, height: h }, image);
        }
        CGContextRestoreGState(context);
        CGImageRelease(image);
    }
    true
}
