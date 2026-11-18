use crate::record::{self, Handle};
use crate::suites::display::{self, PixelMap};
use crate::suites::ports::{self, VRect};
use crate::suites::{actions, color};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;
use std::time::Instant;

const NO_ERROR: i32 = 0;
const NOT_FOUND: i32 = i32::from_be_bytes(*b"S!Fd");
const UNIMPLEMENTED: i32 = i32::from_be_bytes(*b"!IMP");
const BAD_PARAMETER: i32 = i32::from_be_bytes(*b"Parm");
const OUT_OF_MEMORY: i32 = -108;
const BUFFER_SPACE: u32 = 1 << 30;
const TICKS_PER_SECOND: u128 = 60;

const BUFFER_SUITE: &CStr = c"Photoshop Buffer Suite for Plug-ins";
const HANDLE_SUITE: &CStr = c"Photoshop Handle Suite for Plug-ins";
const UI_HOOKS_SUITE: &CStr = c"Photoshop UIHooks Suite for Plug-ins";
const CHANNEL_PORTS_SUITE: &CStr = c"Photoshop ChannelPorts Suite for Plug-ins";
const COLOR_SPACE_SUITE: &CStr = c"Photoshop ColorSpace Suite for Plug-ins";
const ACTION_DESCRIPTOR_SUITE: &CStr = c"df135115-c769-11d0-8079-00c04fd7ec47";
const ACTION_LIST_SUITE: &CStr = c"df135116-c769-11d0-8079-00c04fd7ec47";
const ACTION_REFERENCE_SUITE: &CStr = c"df135117-c769-11d0-8079-00c04fd7ec47";

#[repr(C)]
struct Basic {
    acquire: extern "C" fn(*const c_char, i32, *mut *const c_void) -> i32,
    release: extern "C" fn(*const c_char, i32) -> i32,
    is_equal: extern "C" fn(*const c_char, *const c_char) -> u8,
    allocate: extern "C" fn(usize, *mut *mut c_void) -> i32,
    free: extern "C" fn(*mut c_void) -> i32,
    reallocate: extern "C" fn(*mut c_void, usize, *mut *mut c_void) -> i32,
    undefined: extern "C" fn() -> i32,
}

#[repr(C)]
struct BufferSuite {
    new: extern "C" fn(*mut u32, u32) -> *mut c_char,
    dispose: extern "C" fn(*mut *mut c_char),
    size: extern "C" fn(*mut c_char) -> u32,
    space: extern "C" fn() -> u32,
}

#[repr(C)]
struct HandleSuite1 {
    new: extern "C" fn(i32) -> Handle,
    dispose: extern "C" fn(Handle),
    set_lock: extern "C" fn(Handle, u8, *mut *mut c_char, *mut u8),
    size: extern "C" fn(Handle) -> i32,
    resize: extern "C" fn(Handle, i32) -> i16,
    recover_space: extern "C" fn(i32),
}

#[repr(C)]
struct HandleSuite2 {
    new: extern "C" fn(i32) -> Handle,
    dispose: extern "C" fn(Handle),
    dispose_regular: extern "C" fn(Handle),
    set_lock: extern "C" fn(Handle, u8, *mut *mut c_char, *mut u8),
    size: extern "C" fn(Handle) -> i32,
    resize: extern "C" fn(Handle, i32) -> i16,
    recover_space: extern "C" fn(i32),
}

#[repr(C)]
struct UiHooksSuite {
    process_event: extern "C" fn(*mut c_void),
    display_pixels: extern "C" fn(*const PixelMap, *const VRect, i32, i32, *mut c_void) -> i16,
    progress: extern "C" fn(i32, i32),
    test_abort: extern "C" fn() -> u8,
    main_window: extern "C" fn() -> isize,
    set_cursor: extern "C" fn(*mut c_void) -> i32,
    tick_count: extern "C" fn() -> u32,
    plugin_name: extern "C" fn(*mut c_void, *mut *mut c_void) -> i32,
}

static BASIC: Basic = Basic { acquire, release, is_equal, allocate, free, reallocate, undefined };

static BUFFERS: BufferSuite = BufferSuite { new: new_buffer, dispose: dispose_buffer, size: buffer_size, space: buffer_space };

static HANDLES_1: HandleSuite1 = HandleSuite1 {
    new: record::new_handle,
    dispose: record::dispose_handle,
    set_lock,
    size: record::handle_size,
    resize: record::resize_handle,
    recover_space: record::recover_space,
};

static HANDLES_2: HandleSuite2 = HandleSuite2 {
    new: record::new_handle,
    dispose: record::dispose_handle,
    dispose_regular: record::dispose_handle,
    set_lock,
    size: record::handle_size,
    resize: record::resize_handle,
    recover_space: record::recover_space,
};

static UI_HOOKS: UiHooksSuite = UiHooksSuite {
    process_event,
    display_pixels: display::display_pixels,
    progress: record::update_progress,
    test_abort: record::test_abort,
    main_window,
    set_cursor,
    tick_count,
    plugin_name,
};

thread_local! {
    static BLOCKS: RefCell<BTreeMap<usize, Vec<u8>>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn basic() -> *mut c_void {
    (&raw const BASIC).cast_mut().cast()
}

pub extern "C" fn process_event(_event: *mut c_void) {}

fn suite(name: &CStr, version: i32) -> Option<*const c_void> {
    let table: *const c_void = match (name.to_bytes(), version) {
        (n, 1) if n == BUFFER_SUITE.to_bytes() => (&raw const BUFFERS).cast(),
        (n, 1) if n == HANDLE_SUITE.to_bytes() => (&raw const HANDLES_1).cast(),
        (n, 2) if n == HANDLE_SUITE.to_bytes() => (&raw const HANDLES_2).cast(),
        (n, 1) if n == UI_HOOKS_SUITE.to_bytes() => (&raw const UI_HOOKS).cast(),
        (n, 2 | 3) if n == CHANNEL_PORTS_SUITE.to_bytes() => ports::suite(),
        (n, 1) if n == COLOR_SPACE_SUITE.to_bytes() => color::suite_1(),
        (n, 2) if n == COLOR_SPACE_SUITE.to_bytes() => color::suite_2(),
        (n, 2..=5) if n == ACTION_DESCRIPTOR_SUITE.to_bytes() => actions::descriptor_suite(),
        (n, 2 | 3) if n == ACTION_REFERENCE_SUITE.to_bytes() => actions::reference_suite(),
        (n, 1..=3) if n == ACTION_LIST_SUITE.to_bytes() => actions::list_suite(),
        _ => return None,
    };
    Some(table)
}

extern "C" fn acquire(name: *const c_char, version: i32, out: *mut *const c_void) -> i32 {
    if name.is_null() || out.is_null() {
        return BAD_PARAMETER;
    }
    match suite(unsafe { CStr::from_ptr(name) }, version) {
        Some(table) => {
            unsafe { out.write(table) };
            NO_ERROR
        }
        None => {
            unsafe { out.write(std::ptr::null()) };
            NOT_FOUND
        }
    }
}

extern "C" fn release(name: *const c_char, version: i32) -> i32 {
    if name.is_null() {
        return BAD_PARAMETER;
    }
    if suite(unsafe { CStr::from_ptr(name) }, version).is_some() { NO_ERROR } else { NOT_FOUND }
}

extern "C" fn is_equal(left: *const c_char, right: *const c_char) -> u8 {
    if left.is_null() || right.is_null() {
        return u8::from(left == right);
    }
    u8::from(unsafe { CStr::from_ptr(left) == CStr::from_ptr(right) })
}

extern "C" fn allocate(size: usize, out: *mut *mut c_void) -> i32 {
    if out.is_null() {
        return BAD_PARAMETER;
    }
    let block = unsafe { libc::malloc(size.max(1)) };
    unsafe { out.write(block) };
    if block.is_null() { OUT_OF_MEMORY } else { NO_ERROR }
}

extern "C" fn free(block: *mut c_void) -> i32 {
    unsafe { libc::free(block) };
    NO_ERROR
}

extern "C" fn reallocate(block: *mut c_void, size: usize, out: *mut *mut c_void) -> i32 {
    if out.is_null() {
        return BAD_PARAMETER;
    }
    let moved = unsafe { libc::realloc(block, size.max(1)) };
    if moved.is_null() {
        return OUT_OF_MEMORY;
    }
    unsafe { out.write(moved) };
    NO_ERROR
}

extern "C" fn undefined() -> i32 {
    UNIMPLEMENTED
}

extern "C" fn new_buffer(requested: *mut u32, minimum: u32) -> *mut c_char {
    let size = unsafe { requested.as_ref() }.copied().unwrap_or(minimum).max(minimum);
    if size > BUFFER_SPACE {
        return std::ptr::null_mut();
    }
    let mut bytes = vec![0u8; size.max(1) as usize];
    let pointer: *mut c_char = bytes.as_mut_ptr().cast();
    BLOCKS.with_borrow_mut(|blocks| blocks.insert(pointer as usize, bytes));
    if let Some(requested) = unsafe { requested.as_mut() } {
        *requested = size;
    }
    pointer
}

extern "C" fn dispose_buffer(buffer: *mut *mut c_char) {
    if let Some(slot) = unsafe { buffer.as_mut() } {
        BLOCKS.with_borrow_mut(|blocks| blocks.remove(&(*slot as usize)));
        *slot = std::ptr::null_mut();
    }
}

extern "C" fn buffer_size(buffer: *mut c_char) -> u32 {
    BLOCKS.with_borrow(|blocks| blocks.get(&(buffer as usize)).map_or(0, |bytes| bytes.len() as u32))
}

extern "C" fn buffer_space() -> u32 {
    BUFFER_SPACE
}

extern "C" fn set_lock(handle: Handle, _lock: u8, address: *mut *mut c_char, old_lock: *mut u8) {
    if let Some(address) = unsafe { address.as_mut() } {
        *address = record::lock_handle(handle, 0);
    }
    if let Some(old_lock) = unsafe { old_lock.as_mut() } {
        *old_lock = 0;
    }
}

extern "C" fn main_window() -> isize {
    0
}

extern "C" fn set_cursor(_cursor: *mut c_void) -> i32 {
    NO_ERROR
}

extern "C" fn tick_count() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    (START.get_or_init(Instant::now).elapsed().as_millis() * TICKS_PER_SECOND / 1000) as u32
}

extern "C" fn plugin_name(_plugin: *mut c_void, _name: *mut *mut c_void) -> i32 {
    UNIMPLEMENTED
}
