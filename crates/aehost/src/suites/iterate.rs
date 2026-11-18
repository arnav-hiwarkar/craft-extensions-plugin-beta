#![allow(unsafe_code)]

use super::pixel::View;
use super::{BAD_CALLBACK_PARAM, ERR_NONE};
use crate::cmd::InData;
use crate::world::{Depth, LRect, LayerDef};
use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

pub const ONCE_PER_PROCESSOR: i32 = -1;
pub const MAX_THREADS: usize = 16;

pub type PixelFn = unsafe extern "C" fn(*mut c_void, i32, i32, *mut c_void, *mut c_void) -> i32;
pub type GenericFn = unsafe extern "C" fn(*mut c_void, i32, i32, i32) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub h: i32,
    pub v: i32,
}

#[derive(Clone, Copy)]
struct Shared<T>(T);

unsafe impl<T> Send for Shared<T> {}
unsafe impl<T> Sync for Shared<T> {}

impl<T: Copy> Shared<T> {
    fn get(&self) -> T {
        self.0
    }
}

pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from).min(MAX_THREADS)
}

fn spread(count: usize, mut poll: impl FnMut(usize) -> i32, work: impl Fn(usize, usize) -> i32 + Sync) -> i32 {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failed = AtomicI32::new(ERR_NONE);
    let run = |thread: usize, poll: &mut dyn FnMut(usize) -> i32| {
        while failed.load(Ordering::Relaxed) == ERR_NONE {
            let stop = poll(done.load(Ordering::Relaxed));
            if stop != ERR_NONE {
                let _ = failed.compare_exchange(ERR_NONE, stop, Ordering::Relaxed, Ordering::Relaxed);
                break;
            }
            let item = next.fetch_add(1, Ordering::Relaxed);
            if item >= count {
                break;
            }
            let code = work(thread, item);
            if code != ERR_NONE {
                let _ = failed.compare_exchange(ERR_NONE, code, Ordering::Relaxed, Ordering::Relaxed);
            }
            done.fetch_add(1, Ordering::Relaxed);
        }
    };
    let workers = threads().min(count).max(1);
    std::thread::scope(|scope| {
        for thread in 1..workers {
            scope.spawn(move || run(thread, &mut |_| ERR_NONE));
        }
        run(0, &mut poll);
    });
    failed.load(Ordering::Relaxed)
}

fn progress(in_data: *mut InData, base: i32, last: i32, rows: usize) -> impl FnMut(usize) -> i32 {
    move |done| {
        let Some(data) = (unsafe { in_data.as_ref() }) else { return ERR_NONE };
        let span = i64::from(last) - i64::from(base);
        let at = i64::from(base) + span * done as i64 / rows.max(1) as i64;
        unsafe { (data.inter.progress)(data.effect_ref, at as i32, last) }
    }
}

#[derive(Clone, Copy)]
pub enum Source {
    Same,
    Clamped(Point),
    Open(Point),
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn pixels(
    depth: Depth,
    in_data: *mut InData,
    base: i32,
    last: i32,
    src: *mut LayerDef,
    area: *const LRect,
    source: Source,
    refcon: *mut c_void,
    pix_fn: Option<PixelFn>,
    dst: *mut LayerDef,
) -> i32 {
    let (Some(out), Some(pix_fn)) = (View::of_depth(dst, depth), pix_fn) else { return BAD_CALLBACK_PARAM };
    let input = if src.is_null() { out } else { View::of_depth(src, depth).unwrap_or(out) };
    if !src.is_null() && View::of_depth(src, depth).is_none() {
        return BAD_CALLBACK_PARAM;
    }
    let rect = out.clip(area);
    if rect.left >= rect.right || rect.top >= rect.bottom {
        return ERR_NONE;
    }
    let rows = (rect.bottom - rect.top) as usize;
    let call = Shared((refcon, pix_fn));
    spread(rows, progress(in_data, base, last, rows), move |_, row| {
        let (refcon, pix_fn) = call.get();
        let y = rect.top + row as i32;
        for x in rect.left..rect.right {
            let mut blank = [0u8; 16];
            let (sx, sy) = match source {
                Source::Same => (x, y),
                Source::Clamped(o) => ((x + o.h).clamp(0, input.width - 1), (y + o.v).clamp(0, input.height - 1)),
                Source::Open(o) => (x + o.h, y + o.v),
            };
            let from = if input.contains(sx, sy) { input.at(sx, sy) } else { blank.as_mut_ptr() };
            let code = unsafe { pix_fn(refcon, x, y, from.cast(), out.at(x, y).cast()) };
            if code != ERR_NONE {
                return code;
            }
        }
        ERR_NONE
    })
}

pub unsafe fn generic(iterations: i32, refcon: *mut c_void, func: Option<GenericFn>) -> i32 {
    let Some(func) = func else { return BAD_CALLBACK_PARAM };
    let count = match iterations {
        ONCE_PER_PROCESSOR => threads() as i32,
        n if n >= 0 => n,
        _ => return BAD_CALLBACK_PARAM,
    };
    let call = Shared((refcon, func));
    spread(
        count as usize,
        |_| ERR_NONE,
        move |thread, i| {
            let (refcon, func) = call.get();
            unsafe { func(refcon, thread as i32, i as i32, count) }
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn lut(
    in_data: *mut InData,
    base: i32,
    last: i32,
    src: *mut LayerDef,
    area: *const LRect,
    tables: [*const u8; 4],
    dst: *mut LayerDef,
) -> i32 {
    let Some(out) = View::of_depth(dst, Depth::Eight) else { return BAD_CALLBACK_PARAM };
    let Some(input) = (if src.is_null() { Some(out) } else { View::of_depth(src, Depth::Eight) }) else { return BAD_CALLBACK_PARAM };
    let rect = out.clip(area);
    let rect = LRect { right: rect.right.min(input.width), bottom: rect.bottom.min(input.height), ..rect };
    if rect.left >= rect.right || rect.top >= rect.bottom {
        return ERR_NONE;
    }
    let rows = (rect.bottom - rect.top) as usize;
    let tables = Shared(tables);
    spread(rows, progress(in_data, base, last, rows), move |_, row| {
        let tables = tables.get();
        let y = rect.top + row as i32;
        for x in rect.left..rect.right {
            let (from, to) = (input.at(x, y), out.at(x, y));
            for (channel, table) in tables.iter().enumerate() {
                unsafe {
                    let value = *from.add(channel);
                    *to.add(channel) = if table.is_null() { value } else { *table.add(usize::from(value)) };
                }
            }
        }
        ERR_NONE
    })
}

#[repr(C)]
pub struct Iterate8Suite {
    pub iterate: unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32,
    pub iterate_origin:
        unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *const Point, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32,
    pub iterate_lut:
        unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *const u8, *const u8, *const u8, *const u8, *mut LayerDef) -> i32,
    pub iterate_origin_non_clip_src:
        unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *const Point, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32,
    pub iterate_generic: unsafe extern "C" fn(i32, *mut c_void, Option<GenericFn>) -> i32,
}

#[repr(C)]
pub struct IterateDeepSuite {
    pub iterate: unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32,
    pub iterate_origin:
        unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *const Point, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32,
    pub iterate_origin_non_clip_src:
        unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *const Point, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32,
}

macro_rules! depth_fns {
    ($depth:expr, $plain:ident, $origin:ident, $open:ident) => {
        pub unsafe extern "C" fn $plain(
            in_data: *mut InData,
            base: i32,
            last: i32,
            src: *mut LayerDef,
            area: *const LRect,
            refcon: *mut c_void,
            pix_fn: Option<PixelFn>,
            dst: *mut LayerDef,
        ) -> i32 {
            unsafe { pixels($depth, in_data, base, last, src, area, Source::Same, refcon, pix_fn, dst) }
        }

        pub unsafe extern "C" fn $origin(
            in_data: *mut InData,
            base: i32,
            last: i32,
            src: *mut LayerDef,
            area: *const LRect,
            origin: *const Point,
            refcon: *mut c_void,
            pix_fn: Option<PixelFn>,
            dst: *mut LayerDef,
        ) -> i32 {
            let Some(origin) = (unsafe { origin.as_ref() }).copied() else { return BAD_CALLBACK_PARAM };
            unsafe { pixels($depth, in_data, base, last, src, area, Source::Clamped(origin), refcon, pix_fn, dst) }
        }

        pub unsafe extern "C" fn $open(
            in_data: *mut InData,
            base: i32,
            last: i32,
            src: *mut LayerDef,
            area: *const LRect,
            origin: *const Point,
            refcon: *mut c_void,
            pix_fn: Option<PixelFn>,
            dst: *mut LayerDef,
        ) -> i32 {
            let Some(origin) = (unsafe { origin.as_ref() }).copied() else { return BAD_CALLBACK_PARAM };
            unsafe { pixels($depth, in_data, base, last, src, area, Source::Open(origin), refcon, pix_fn, dst) }
        }
    };
}

depth_fns!(Depth::Eight, iterate8, iterate_origin8, iterate_open8);
depth_fns!(Depth::Sixteen, iterate16, iterate_origin16, iterate_open16);
depth_fns!(Depth::ThirtyTwo, iterate_float, iterate_origin_float, iterate_open_float);

#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn iterate_lut8(
    in_data: *mut InData,
    base: i32,
    last: i32,
    src: *mut LayerDef,
    area: *const LRect,
    a: *const u8,
    r: *const u8,
    g: *const u8,
    b: *const u8,
    dst: *mut LayerDef,
) -> i32 {
    unsafe { lut(in_data, base, last, src, area, [a, r, g, b], dst) }
}

pub unsafe extern "C" fn iterate_generic(iterations: i32, refcon: *mut c_void, func: Option<GenericFn>) -> i32 {
    unsafe { generic(iterations, refcon, func) }
}

pub static ITERATE8: Iterate8Suite = Iterate8Suite {
    iterate: iterate8,
    iterate_origin: iterate_origin8,
    iterate_lut: iterate_lut8,
    iterate_origin_non_clip_src: iterate_open8,
    iterate_generic,
};

pub static ITERATE16: IterateDeepSuite =
    IterateDeepSuite { iterate: iterate16, iterate_origin: iterate_origin16, iterate_origin_non_clip_src: iterate_open16 };

pub static ITERATE_FLOAT: IterateDeepSuite =
    IterateDeepSuite { iterate: iterate_float, iterate_origin: iterate_origin_float, iterate_origin_non_clip_src: iterate_open_float };
