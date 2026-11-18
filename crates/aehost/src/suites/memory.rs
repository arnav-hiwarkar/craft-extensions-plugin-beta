#![allow(unsafe_code)]

use super::{A_ERR_ALLOC, A_ERR_PARAMETER, BAD_CALLBACK_PARAM, ERR_NONE, OUT_OF_MEMORY};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;
use std::sync::Mutex;

pub const MAX_HANDLE_BYTES: u64 = 1 << 32;

pub type Handle = *mut *mut c_void;

#[repr(C)]
struct Block {
    data: *mut c_void,
}

static BLOCKS: Mutex<BTreeMap<usize, u64>> = Mutex::new(BTreeMap::new());

fn zeroed(size: u64) -> Option<*mut c_void> {
    (size <= MAX_HANDLE_BYTES).then(|| unsafe { libc::calloc(size.max(1) as usize, 1) }).filter(|p| !p.is_null())
}

pub fn new(size: u64) -> Handle {
    let Some(data) = zeroed(size) else { return null_mut() };
    let block = Box::into_raw(Box::new(Block { data }));
    match BLOCKS.lock() {
        Ok(mut blocks) => {
            blocks.insert(block as usize, size);
            block.cast()
        }
        Err(_) => {
            unsafe {
                libc::free(data);
                drop(Box::from_raw(block));
            }
            null_mut()
        }
    }
}

pub fn size(handle: Handle) -> Option<u64> {
    BLOCKS.lock().ok()?.get(&(handle as usize)).copied()
}

pub fn data(handle: Handle) -> Option<*mut c_void> {
    size(handle).map(|_| unsafe { (*handle.cast::<Block>()).data })
}

pub fn dispose(handle: Handle) -> bool {
    let known = BLOCKS.lock().is_ok_and(|mut blocks| blocks.remove(&(handle as usize)).is_some());
    if known {
        let block = unsafe { Box::from_raw(handle.cast::<Block>()) };
        unsafe { libc::free(block.data) };
    }
    known
}

pub fn resize(handle: Handle, new_size: u64) -> bool {
    let Ok(mut blocks) = BLOCKS.lock() else { return false };
    let Some(old) = blocks.get(&(handle as usize)).copied() else { return false };
    if new_size > MAX_HANDLE_BYTES {
        return false;
    }
    let block = unsafe { &mut *handle.cast::<Block>() };
    let grown = unsafe { libc::realloc(block.data, new_size.max(1) as usize) };
    if grown.is_null() {
        return false;
    }
    if new_size > old {
        unsafe { std::ptr::write_bytes(grown.cast::<u8>().add(old as usize), 0, (new_size - old) as usize) };
    }
    block.data = grown;
    blocks.insert(handle as usize, new_size);
    true
}

pub fn stats() -> (i32, i32) {
    BLOCKS.lock().map_or((0, 0), |blocks| (blocks.len() as i32, blocks.values().sum::<u64>().min(i32::MAX as u64) as i32))
}

pub unsafe extern "C" fn host_new_handle(size: u64) -> Handle {
    new(size)
}

pub unsafe extern "C" fn host_lock_handle(handle: Handle) -> *mut c_void {
    data(handle).unwrap_or(null_mut())
}

pub unsafe extern "C" fn host_unlock_handle(_handle: Handle) {}

pub unsafe extern "C" fn host_dispose_handle(handle: Handle) {
    dispose(handle);
}

pub unsafe extern "C" fn host_get_handle_size(handle: Handle) -> u64 {
    size(handle).unwrap_or(0)
}

pub unsafe extern "C" fn host_resize_handle(new_size: u64, handle: *mut Handle) -> i32 {
    match unsafe { handle.as_ref() } {
        Some(&h) if size(h).is_none() => BAD_CALLBACK_PARAM,
        Some(&h) if resize(h, new_size) => ERR_NONE,
        Some(_) => OUT_OF_MEMORY,
        None => BAD_CALLBACK_PARAM,
    }
}

#[repr(C)]
pub struct HandleSuite {
    pub host_new_handle: unsafe extern "C" fn(u64) -> Handle,
    pub host_lock_handle: unsafe extern "C" fn(Handle) -> *mut c_void,
    pub host_unlock_handle: unsafe extern "C" fn(Handle),
    pub host_dispose_handle: unsafe extern "C" fn(Handle),
    pub host_get_handle_size: unsafe extern "C" fn(Handle) -> u64,
    pub host_resize_handle: unsafe extern "C" fn(u64, *mut Handle) -> i32,
}

pub static HANDLES: HandleSuite =
    HandleSuite { host_new_handle, host_lock_handle, host_unlock_handle, host_dispose_handle, host_get_handle_size, host_resize_handle };

unsafe extern "C" fn new_mem_handle(_plugin: i32, _what: *const c_char, size: u32, _flags: i32, out: *mut Handle) -> i32 {
    let Some(out) = (unsafe { out.as_mut() }) else { return A_ERR_PARAMETER };
    *out = new(u64::from(size));
    if out.is_null() { A_ERR_ALLOC } else { ERR_NONE }
}

unsafe extern "C" fn free_mem_handle(handle: Handle) -> i32 {
    if dispose(handle) { ERR_NONE } else { A_ERR_PARAMETER }
}

unsafe extern "C" fn lock_mem_handle(handle: Handle, out: *mut *mut c_void) -> i32 {
    match (data(handle), unsafe { out.as_mut() }) {
        (Some(data), Some(out)) => {
            *out = data;
            ERR_NONE
        }
        _ => A_ERR_PARAMETER,
    }
}

unsafe extern "C" fn unlock_mem_handle(handle: Handle) -> i32 {
    if size(handle).is_some() { ERR_NONE } else { A_ERR_PARAMETER }
}

unsafe extern "C" fn get_mem_handle_size(handle: Handle, out: *mut u32) -> i32 {
    match (size(handle), unsafe { out.as_mut() }) {
        (Some(size), Some(out)) => {
            *out = size as u32;
            ERR_NONE
        }
        _ => A_ERR_PARAMETER,
    }
}

unsafe extern "C" fn resize_mem_handle(_what: *const c_char, new_size: u32, handle: Handle) -> i32 {
    match size(handle) {
        None => A_ERR_PARAMETER,
        Some(_) if resize(handle, u64::from(new_size)) => ERR_NONE,
        Some(_) => A_ERR_ALLOC,
    }
}

unsafe extern "C" fn set_mem_reporting_on(_on: u8) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn get_mem_stats(_plugin: i32, count: *mut i32, bytes: *mut i32) -> i32 {
    let (Some(count), Some(bytes)) = (unsafe { count.as_mut() }, unsafe { bytes.as_mut() }) else { return A_ERR_PARAMETER };
    (*count, *bytes) = stats();
    ERR_NONE
}

#[repr(C)]
pub struct MemorySuite {
    pub new_mem_handle: unsafe extern "C" fn(i32, *const c_char, u32, i32, *mut Handle) -> i32,
    pub free_mem_handle: unsafe extern "C" fn(Handle) -> i32,
    pub lock_mem_handle: unsafe extern "C" fn(Handle, *mut *mut c_void) -> i32,
    pub unlock_mem_handle: unsafe extern "C" fn(Handle) -> i32,
    pub get_mem_handle_size: unsafe extern "C" fn(Handle, *mut u32) -> i32,
    pub resize_mem_handle: unsafe extern "C" fn(*const c_char, u32, Handle) -> i32,
    pub set_mem_reporting_on: unsafe extern "C" fn(u8) -> i32,
    pub get_mem_stats: unsafe extern "C" fn(i32, *mut i32, *mut i32) -> i32,
}

pub static MEMORY: MemorySuite = MemorySuite {
    new_mem_handle,
    free_mem_handle,
    lock_mem_handle,
    unlock_mem_handle,
    get_mem_handle_size,
    resize_mem_handle,
    set_mem_reporting_on,
    get_mem_stats,
};
