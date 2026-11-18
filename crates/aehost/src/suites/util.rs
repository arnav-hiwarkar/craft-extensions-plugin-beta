#![allow(unsafe_code)]

use super::fill::{self, fill8, fill16, premultiply_color8, premultiply_color16, premultiply_world};
use super::iterate::{
    GenericFn, PixelFn, Point, iterate_generic, iterate_lut8, iterate_open8, iterate_open16, iterate_origin8, iterate_origin16, iterate8, iterate16,
};
use super::math::{ANSI, AnsiCallbacks, COLOR, ColorCallbacks};
use super::memory::{Handle, host_dispose_handle, host_get_handle_size, host_lock_handle, host_new_handle, host_resize_handle, host_unlock_handle};
use super::pixel::{self, ARGB32, ARGB64, ARGB128, View};
use super::sample::{Sampler, area8, area16, subpixel8, subpixel16};
use super::{BAD_CALLBACK_PARAM, ERR_NONE, Refuse, refuse};
use crate::cmd::{InData, Ref};
use crate::params::from_fixed;
use crate::world::{Depth, LRect, LayerDef};
use std::ffi::{c_char, c_void};

pub const NEW_WORLD_DEEP: i32 = 2;

unsafe extern "C" fn new_world(_: Ref, width: i32, height: i32, flags: i32, world: *mut LayerDef) -> i32 {
    pixel::allocate(width, height, if flags & NEW_WORLD_DEEP != 0 { Depth::Sixteen } else { Depth::Eight }, world)
}

unsafe extern "C" fn dispose_world(_: Ref, world: *mut LayerDef) -> i32 {
    pixel::release(world)
}

unsafe extern "C" fn suite_new_world(_: Ref, width: i32, height: i32, _clear: u8, format: i32, world: *mut LayerDef) -> i32 {
    let depth = match format {
        ARGB32 => Depth::Eight,
        ARGB64 => Depth::Sixteen,
        ARGB128 => Depth::ThirtyTwo,
        _ => return BAD_CALLBACK_PARAM,
    };
    pixel::allocate(width, height, depth, world)
}

unsafe extern "C" fn get_pixel_format(world: *const LayerDef, out: *mut i32) -> i32 {
    match (unsafe { world.as_ref() }.and_then(pixel::depth_of), unsafe { out.as_mut() }) {
        (Some(depth), Some(out)) => {
            *out = pixel::format(depth);
            ERR_NONE
        }
        _ => BAD_CALLBACK_PARAM,
    }
}

#[repr(C)]
pub struct WorldSuite {
    pub new_world: unsafe extern "C" fn(Ref, i32, i32, u8, i32, *mut LayerDef) -> i32,
    pub dispose_world: unsafe extern "C" fn(Ref, *mut LayerDef) -> i32,
    pub get_pixel_format: unsafe extern "C" fn(*const LayerDef, *mut i32) -> i32,
}

pub static WORLD: WorldSuite = WorldSuite { new_world: suite_new_world, dispose_world, get_pixel_format };

unsafe extern "C" fn set_options_button_name(_: Ref, name: *const c_char) -> i32 {
    if name.is_null() { BAD_CALLBACK_PARAM } else { ERR_NONE }
}

#[repr(C)]
pub struct EffectUiSuite {
    pub set_options_button_name: unsafe extern "C" fn(Ref, *const c_char) -> i32,
}

pub static EFFECT_UI: EffectUiSuite = EffectUiSuite { set_options_button_name };

unsafe extern "C" fn copy(_: Ref, src: *mut LayerDef, dst: *mut LayerDef, src_rect: *const LRect, dst_rect: *const LRect) -> i32 {
    fill::copy(src, dst, src_rect, dst_rect)
}

unsafe extern "C" fn blend(_: Ref, first: *const LayerDef, second: *const LayerDef, ratio: i32, dst: *mut LayerDef) -> i32 {
    fill::blend(first, second, from_fixed(ratio) as f32, dst)
}

unsafe fn pixel_data(world: *mut LayerDef, depth: Depth, out: *mut *mut c_void) -> i32 {
    match (View::of_depth(world, depth), unsafe { out.as_mut() }) {
        (Some(view), Some(out)) => {
            *out = view.at(0, 0).cast();
            ERR_NONE
        }
        _ => BAD_CALLBACK_PARAM,
    }
}

unsafe extern "C" fn get_pixel_data8(world: *mut LayerDef, _pixels: *mut c_void, out: *mut *mut c_void) -> i32 {
    unsafe { pixel_data(world, Depth::Eight, out) }
}

unsafe extern "C" fn get_pixel_data16(world: *mut LayerDef, _pixels: *mut c_void, out: *mut *mut c_void) -> i32 {
    unsafe { pixel_data(world, Depth::Sixteen, out) }
}

type Iterate = unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32;
type IterateOrigin =
    unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *const Point, *mut c_void, Option<PixelFn>, *mut LayerDef) -> i32;

#[repr(C)]
pub struct UtilCallbacks {
    pub begin_sampling: Refuse,
    pub subpixel_sample: Sampler,
    pub area_sample: Sampler,
    pub get_batch_func_is_deprecated: *const c_void,
    pub end_sampling: Refuse,
    pub composite_rect: Refuse,
    pub blend: unsafe extern "C" fn(Ref, *const LayerDef, *const LayerDef, i32, *mut LayerDef) -> i32,
    pub convolve: Refuse,
    pub copy: unsafe extern "C" fn(Ref, *mut LayerDef, *mut LayerDef, *const LRect, *const LRect) -> i32,
    pub fill: unsafe extern "C" fn(Ref, *const c_void, *const LRect, *mut LayerDef) -> i32,
    pub gaussian_kernel: Refuse,
    pub iterate: Iterate,
    pub premultiply: unsafe extern "C" fn(Ref, i32, *mut LayerDef) -> i32,
    pub premultiply_color: unsafe extern "C" fn(Ref, *mut LayerDef, *const c_void, i32, *mut LayerDef) -> i32,
    pub new_world: unsafe extern "C" fn(Ref, i32, i32, i32, *mut LayerDef) -> i32,
    pub dispose_world: unsafe extern "C" fn(Ref, *mut LayerDef) -> i32,
    pub iterate_origin: IterateOrigin,
    pub iterate_lut:
        unsafe extern "C" fn(*mut InData, i32, i32, *mut LayerDef, *const LRect, *const u8, *const u8, *const u8, *const u8, *mut LayerDef) -> i32,
    pub transfer_rect: Refuse,
    pub transform_world: Refuse,
    pub host_new_handle: unsafe extern "C" fn(u64) -> Handle,
    pub host_lock_handle: unsafe extern "C" fn(Handle) -> *mut c_void,
    pub host_unlock_handle: unsafe extern "C" fn(Handle),
    pub host_dispose_handle: unsafe extern "C" fn(Handle),
    pub get_callback_addr: Refuse,
    pub app: Refuse,
    pub ansi: AnsiCallbacks,
    pub color: ColorCallbacks,
    pub get_platform_data: Refuse,
    pub host_get_handle_size: unsafe extern "C" fn(Handle) -> u64,
    pub iterate_origin_non_clip_src: IterateOrigin,
    pub iterate_generic: unsafe extern "C" fn(i32, *mut c_void, Option<GenericFn>) -> i32,
    pub host_resize_handle: unsafe extern "C" fn(u64, *mut Handle) -> i32,
    pub subpixel_sample16: Sampler,
    pub area_sample16: Sampler,
    pub fill16: unsafe extern "C" fn(Ref, *const c_void, *const LRect, *mut LayerDef) -> i32,
    pub premultiply_color16: unsafe extern "C" fn(Ref, *mut LayerDef, *const c_void, i32, *mut LayerDef) -> i32,
    pub iterate16: Iterate,
    pub iterate_origin16: IterateOrigin,
    pub iterate_origin_non_clip_src16: IterateOrigin,
    pub get_pixel_data8: unsafe extern "C" fn(*mut LayerDef, *mut c_void, *mut *mut c_void) -> i32,
    pub get_pixel_data16: unsafe extern "C" fn(*mut LayerDef, *mut c_void, *mut *mut c_void) -> i32,
    pub reserved: [i32; 1],
}

unsafe impl Sync for UtilCallbacks {}

pub static UTILS: UtilCallbacks = UtilCallbacks {
    begin_sampling: sampling_needs_no_setup,
    subpixel_sample: subpixel8,
    area_sample: area8,
    get_batch_func_is_deprecated: std::ptr::null(),
    end_sampling: sampling_needs_no_setup,
    composite_rect: refuse,
    blend,
    convolve: refuse,
    copy,
    fill: fill8,
    gaussian_kernel: refuse,
    iterate: iterate8,
    premultiply: premultiply_world,
    premultiply_color: premultiply_color8,
    new_world,
    dispose_world,
    iterate_origin: iterate_origin8,
    iterate_lut: iterate_lut8,
    transfer_rect: refuse,
    transform_world: refuse,
    host_new_handle,
    host_lock_handle,
    host_unlock_handle,
    host_dispose_handle,
    get_callback_addr: refuse,
    app: refuse,
    ansi: ANSI,
    color: COLOR,
    get_platform_data: refuse,
    host_get_handle_size,
    iterate_origin_non_clip_src: iterate_open8,
    iterate_generic,
    host_resize_handle,
    subpixel_sample16: subpixel16,
    area_sample16: area16,
    fill16,
    premultiply_color16,
    iterate16,
    iterate_origin16,
    iterate_origin_non_clip_src16: iterate_open16,
    get_pixel_data8,
    get_pixel_data16,
    reserved: [0],
};

unsafe extern "C" fn sampling_needs_no_setup() -> i32 {
    ERR_NONE
}
