#![allow(unsafe_code)]

pub mod aegp;
pub mod fill;
pub mod iterate;
pub mod math;
pub mod memory;
pub mod pixel;
pub mod sample;
pub mod util;

use crate::ui;
use std::ffi::{CStr, c_void};

pub const ERR_NONE: i32 = 0;
pub const OUT_OF_MEMORY: i32 = 4;
pub const INVALID_CALLBACK: i32 = 515;
pub const BAD_CALLBACK_PARAM: i32 = 516;
pub const A_ERR_GENERIC: i32 = 1;
pub const A_ERR_PARAMETER: i32 = 3;
pub const A_ERR_ALLOC: i32 = 4;

pub type Refuse = unsafe extern "C" fn() -> i32;

pub unsafe extern "C" fn refuse() -> i32 {
    INVALID_CALLBACK
}

pub unsafe extern "C" fn decline() -> i32 {
    A_ERR_GENERIC
}

fn erase<T>(suite: &'static T) -> *const c_void {
    (suite as *const T).cast()
}

pub fn utils() -> *mut c_void {
    erase(&util::UTILS).cast_mut()
}

pub fn acquire(name: &CStr, version: i32) -> Option<*const c_void> {
    let suite = match (name.to_bytes(), version) {
        (b"PF World Suite", 2) => erase(&util::WORLD),
        (b"PF Iterate8 Suite", 1 | 2) => erase(&iterate::ITERATE8),
        (b"PF iterate16 Suite", 1 | 2) => erase(&iterate::ITERATE16),
        (b"PF iterateFloat Suite", 1 | 2) => erase(&iterate::ITERATE_FLOAT),
        (b"PF Sampling8 Suite", 1) => erase(&sample::SAMPLING8),
        (b"PF Sampling16 Suite", 1) => erase(&sample::SAMPLING16),
        (b"PF SamplingFloat Suite", 1) => erase(&sample::SAMPLING_FLOAT),
        (b"PF Fill Matte Suite", 2) => erase(&fill::FILL_MATTE),
        (b"PF Handle Suite", 1 | 2) => erase(&memory::HANDLES),
        (b"PF ANSI Suite", 1) => erase(&util::UTILS.ansi),
        (b"PF Color Suite", 1) => erase(&util::UTILS.color),
        (b"PF Effect UI Suite", 1) => erase(&util::EFFECT_UI),
        (b"PF Effect Custom UI Suite", 1 | 2) => erase(&ui::CUSTOM_UI),
        (b"DRAWBOT Draw Suite", 1) => erase(&ui::drawbot::DRAW),
        (b"DRAWBOT Supplier Suite", 1) => erase(&ui::drawbot::SUPPLIER),
        (b"DRAWBOT Surface Suite", 1 | 2) => erase(&ui::drawbot::SURFACE),
        (b"DRAWBOT Path Suite", 1) => erase(&ui::drawbot::PATH),
        (b"DRAWBOT Pen Suite", 1) => erase(&ui::drawbot::PEN),
        (b"DRAWBOT Image Suite", 1) => erase(&ui::drawbot::IMAGE),
        (b"AEGP Memory Suite", 1) => erase(&memory::MEMORY),
        (b"AEGP Utility Suite", 13) => erase(&aegp::UTILITY),
        (b"AEGP Utility Suite", 10 | 11) => erase(&aegp::UTILITY5),
        (b"AEGP Utility Suite", 3 | 5 | 7) => erase(&aegp::UTILITY3),
        (b"PF Color Settings Suite", 1 | 3 | 4 | 5 | 6 | 7) => erase(&aegp::COLOR_SETTINGS),
        (b"AEGP PF Interface Suite", 1) => erase(&aegp::PF_INTERFACE),
        _ => return None,
    };
    Some(suite)
}
