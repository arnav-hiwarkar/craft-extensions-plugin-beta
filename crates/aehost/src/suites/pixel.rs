#![allow(unsafe_code)]

use super::{BAD_CALLBACK_PARAM, ERR_NONE, OUT_OF_MEMORY};
use crate::world::{Depth, LRect, LayerDef, UNIT, WORLD_DEEP, WORLD_WRITEABLE};
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Mutex;

pub const ARGB32: i32 = 1_650_946_657;
pub const ARGB64: i32 = 909_206_881;
pub const ARGB128: i32 = 842_229_089;

pub const MAX_SIDE: i32 = 30_000;
pub const MAX_WORLD_BYTES: usize = 1 << 32;

static WORLDS: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

pub fn format(depth: Depth) -> i32 {
    match depth {
        Depth::Eight => ARGB32,
        Depth::Sixteen => ARGB64,
        Depth::ThirtyTwo => ARGB128,
    }
}

pub fn depth_of(def: &LayerDef) -> Option<Depth> {
    match def.reserved_long1 {
        0 if def.world_flags & WORLD_DEEP != 0 => Some(Depth::Sixteen),
        0 | ARGB32 => Some(Depth::Eight),
        ARGB64 => Some(Depth::Sixteen),
        ARGB128 => Some(Depth::ThirtyTwo),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Argb(pub [f32; 4]);

impl Argb {
    pub const CLEAR: Argb = Argb([0.0; 4]);

    pub fn alpha(self) -> f32 {
        self.0[0]
    }

    pub fn map(self, f: impl Fn(usize, f32) -> f32) -> Argb {
        let mut out = self.0;
        for (i, v) in out.iter_mut().enumerate() {
            *v = f(i, *v);
        }
        Argb(out)
    }
}

#[derive(Clone, Copy)]
pub struct View {
    data: *mut u8,
    rowbytes: isize,
    pub width: i32,
    pub height: i32,
    pub depth: Depth,
}

unsafe impl Send for View {}
unsafe impl Sync for View {}

impl View {
    pub fn of(def: *const LayerDef) -> Option<View> {
        let def = unsafe { def.as_ref() }?;
        let depth = depth_of(def)?;
        let size = 4 * depth.channel() as isize;
        let fits = def.width >= 0 && def.height >= 0 && isize::try_from(def.rowbytes).is_ok_and(|r| r.abs() >= size * def.width as isize);
        (fits && !def.data.is_null()).then(|| View {
            data: def.data.cast(),
            rowbytes: def.rowbytes as isize,
            width: def.width,
            height: def.height,
            depth,
        })
    }

    pub fn of_depth(def: *const LayerDef, depth: Depth) -> Option<View> {
        View::of(def).filter(|v| v.depth == depth)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (0..self.width).contains(&x) && (0..self.height).contains(&y)
    }

    pub fn bounds(&self) -> LRect {
        LRect { left: 0, top: 0, right: self.width, bottom: self.height }
    }

    pub fn clip(&self, rect: *const LRect) -> LRect {
        let r = unsafe { rect.as_ref() }.copied().unwrap_or(self.bounds());
        LRect { left: r.left.max(0), top: r.top.max(0), right: r.right.min(self.width), bottom: r.bottom.min(self.height) }
    }

    pub fn at(&self, x: i32, y: i32) -> *mut u8 {
        let size = 4 * self.depth.channel() as isize;
        self.data.wrapping_offset(y as isize * self.rowbytes + x as isize * size)
    }

    pub unsafe fn get(&self, x: i32, y: i32) -> Argb {
        unsafe { read(self.at(x, y), self.depth) }
    }

    pub unsafe fn put(&self, x: i32, y: i32, pixel: Argb) {
        unsafe { write(self.at(x, y), self.depth, pixel) }
    }
}

pub unsafe fn read(pixel: *const u8, depth: Depth) -> Argb {
    let mut out = [0.0f32; 4];
    for (i, v) in out.iter_mut().enumerate() {
        *v = unsafe {
            match depth {
                Depth::Eight => f32::from(*pixel.add(i)) / 255.0,
                Depth::Sixteen => f32::from(pixel.cast::<u16>().add(i).read_unaligned()) / 32768.0,
                Depth::ThirtyTwo => pixel.cast::<f32>().add(i).read_unaligned(),
            }
        };
    }
    Argb(out)
}

pub unsafe fn write(pixel: *mut u8, depth: Depth, value: Argb) {
    for (i, v) in value.0.iter().enumerate() {
        unsafe {
            match depth {
                Depth::Eight => *pixel.add(i) = (v.clamp(0.0, 1.0) * 255.0).round() as u8,
                Depth::Sixteen => pixel.cast::<u16>().add(i).write_unaligned((v.clamp(0.0, 1.0) * 32768.0).round() as u16),
                Depth::ThirtyTwo => pixel.cast::<f32>().add(i).write_unaligned(*v),
            }
        }
    }
}

pub fn allocate(width: i32, height: i32, depth: Depth, world: *mut LayerDef) -> i32 {
    let Some(out) = (unsafe { world.as_mut() }) else { return BAD_CALLBACK_PARAM };
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return BAD_CALLBACK_PARAM;
    }
    let rowbytes = width as usize * 4 * depth.channel();
    if rowbytes * height as usize > MAX_WORLD_BYTES {
        return OUT_OF_MEMORY;
    }
    let data = unsafe { libc::calloc(rowbytes * height as usize, 1) };
    if data.is_null() {
        return OUT_OF_MEMORY;
    }
    let Ok(mut registry) = WORLDS.lock() else {
        unsafe { libc::free(data) };
        return OUT_OF_MEMORY;
    };
    registry.insert(data as usize);
    *out = LayerDef {
        reserved0: null_mut(),
        reserved1: null_mut(),
        world_flags: WORLD_WRITEABLE | if depth == Depth::Sixteen { WORLD_DEEP } else { 0 },
        data,
        rowbytes: rowbytes as i32,
        width,
        height,
        extent_hint: LRect { left: 0, top: 0, right: width, bottom: height },
        platform_ref: null_mut(),
        reserved_long1: format(depth),
        reserved_long4: null_mut(),
        pix_aspect_ratio: UNIT,
        reserved_long2: null_mut(),
        origin_x: 0,
        origin_y: 0,
        reserved_long3: 0,
        dephault: 0,
    };
    ERR_NONE
}

pub fn release(world: *mut LayerDef) -> i32 {
    let Some(def) = (unsafe { world.as_mut() }) else { return BAD_CALLBACK_PARAM };
    let owned = WORLDS.lock().is_ok_and(|mut registry| registry.remove(&(def.data as usize)));
    if !owned {
        return BAD_CALLBACK_PARAM;
    }
    unsafe { libc::free(def.data) };
    def.data = null_mut::<c_void>();
    def.width = 0;
    def.height = 0;
    def.rowbytes = 0;
    ERR_NONE
}
