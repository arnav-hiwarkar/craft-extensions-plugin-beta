use crate::pixels::{PLANES, Tiles, Window};
use craft_ext_ipc::Cancel;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void};

pub type Handle = *mut *mut c_char;
type BufferId = *mut c_void;

pub const NO_ERR: i16 = 0;
pub const BAD_PARAMETERS: i16 = -30100;
const MEM_FULL: i16 = -108;
const NIL_HANDLE: i16 = -109;
const BUFFER_SPACE: i32 = 1 << 30;
const HOST: u32 = u32::from_be_bytes(*b"8BIM");
const RGB_MODE: i16 = 3;
const EDITABLE_TRANSPARENCY: i16 = 4;
const ONE: i32 = 1 << 16;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    v: i16,
    h: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    top: i16,
    left: i16,
    bottom: i16,
    right: i16,
}

impl Rect {
    fn window(self, lo: i16, hi: i16) -> Window {
        Window { top: self.top.into(), left: self.left.into(), bottom: self.bottom.into(), right: self.right.into(), lo, hi }
    }
}

#[repr(C)]
struct Rgb {
    red: u16,
    green: u16,
    blue: u16,
}

#[repr(C)]
struct BufferProcs {
    version: i16,
    count: i16,
    allocate: extern "C" fn(i32, *mut BufferId) -> i16,
    lock: extern "C" fn(BufferId, u8) -> *mut c_char,
    unlock: extern "C" fn(BufferId),
    free: extern "C" fn(BufferId),
    space: extern "C" fn() -> i32,
}

#[repr(C)]
struct HandleProcs {
    version: i16,
    count: i16,
    new: extern "C" fn(i32) -> Handle,
    dispose: extern "C" fn(Handle),
    size: extern "C" fn(Handle) -> i32,
    resize: extern "C" fn(Handle, i32) -> i16,
    lock: extern "C" fn(Handle, u8) -> *mut c_char,
    unlock: extern "C" fn(Handle),
    recover_space: extern "C" fn(i32),
    dispose_regular: extern "C" fn(Handle),
}

#[repr(C)]
pub struct FilterRecord {
    serial_number: i32,
    abort_proc: Option<extern "C" fn() -> u8>,
    progress_proc: Option<extern "C" fn(i32, i32)>,
    parameters: Handle,
    image_size: Point,
    planes: i16,
    filter_rect: Rect,
    background: Rgb,
    foreground: Rgb,
    max_space: i32,
    buffer_space: i32,
    in_rect: Rect,
    in_lo_plane: i16,
    in_hi_plane: i16,
    out_rect: Rect,
    out_lo_plane: i16,
    out_hi_plane: i16,
    in_data: *mut c_void,
    in_row_bytes: i32,
    out_data: *mut c_void,
    out_row_bytes: i32,
    is_floating: u8,
    have_mask: u8,
    auto_mask: u8,
    mask_rect: Rect,
    mask_data: *mut c_void,
    mask_row_bytes: i32,
    back_color: [u8; 4],
    fore_color: [u8; 4],
    host_sig: u32,
    host_proc: *mut c_void,
    image_mode: i16,
    image_h_res: i32,
    image_v_res: i32,
    float_coord: Point,
    whole_size: Point,
    monitor: [i32; 10],
    platform_data: *mut c_void,
    buffer_procs: *mut BufferProcs,
    resource_procs: *mut c_void,
    process_event: *mut c_void,
    display_pixels: *mut c_void,
    handle_procs: *mut HandleProcs,
    supports_dummy_channels: u8,
    supports_alternate_layouts: u8,
    want_layout: i16,
    filter_case: i16,
    dummy_plane_value: i16,
    premiere_hook: *mut c_void,
    advance_state: Option<extern "C" fn() -> i16>,
    supports_absolute: u8,
    wants_absolute: u8,
    get_property_obsolete: *mut c_void,
    cannot_undo: u8,
    supports_padding: u8,
    input_padding: i16,
    output_padding: i16,
    mask_padding: i16,
    sampling_support: u8,
    reserved_byte: u8,
    input_rate: i32,
    mask_rate: i32,
    color_services: *mut c_void,
    in_layer_planes: i16,
    in_transparency_mask: i16,
    in_layer_masks: i16,
    in_inverted_layer_masks: i16,
    in_non_layer_planes: i16,
    out_layer_planes: i16,
    out_transparency_mask: i16,
    out_layer_masks: i16,
    out_inverted_layer_masks: i16,
    out_non_layer_planes: i16,
    abs_layer_planes: i16,
    abs_transparency_mask: i16,
    abs_layer_masks: i16,
    abs_inverted_layer_masks: i16,
    abs_non_layer_planes: i16,
    in_pre_dummy_planes: i16,
    in_post_dummy_planes: i16,
    out_pre_dummy_planes: i16,
    out_post_dummy_planes: i16,
    in_column_bytes: i32,
    in_plane_bytes: i32,
    out_column_bytes: i32,
    out_plane_bytes: i32,
    image_services_procs: *mut c_void,
    property_procs: *mut c_void,
    in_tile_height: i16,
    in_tile_width: i16,
    in_tile_origin: Point,
    abs_tile_height: i16,
    abs_tile_width: i16,
    abs_tile_origin: Point,
    out_tile_height: i16,
    out_tile_width: i16,
    out_tile_origin: Point,
    mask_tile_height: i16,
    mask_tile_width: i16,
    mask_tile_origin: Point,
    descriptor_parameters: *mut c_void,
    error_string: *mut c_void,
    channel_port_procs: *mut c_void,
    document_info: *mut c_void,
    sp_basic: *mut c_void,
    plug_in_ref: *mut c_void,
    depth: i32,
    icc_profile_data: Handle,
    icc_profile_size: i32,
    can_use_icc_profiles: i32,
    reserved: [u8; 1024],
}

pub struct Host<'a> {
    record: Box<FilterRecord>,
    _buffer_procs: Box<BufferProcs>,
    _handle_procs: Box<HandleProcs>,
    buffers: BTreeMap<usize, Vec<u8>>,
    tiles: Tiles,
    cancel: Cancel,
    progress: &'a mut dyn FnMut(i32, i32),
}

impl<'a> Host<'a> {
    pub fn new(tiles: Tiles, parameters: Handle, cancel: Cancel, progress: &'a mut dyn FnMut(i32, i32)) -> Host<'a> {
        let mut buffer_procs = Box::new(BufferProcs {
            version: 2,
            count: 5,
            allocate: allocate_buffer,
            lock: lock_buffer,
            unlock: unlock_buffer,
            free: free_buffer,
            space: buffer_space,
        });
        let mut handle_procs = Box::new(HandleProcs {
            version: 1,
            count: 8,
            new: new_handle,
            dispose: dispose_handle,
            size: handle_size,
            resize: resize_handle,
            lock: lock_handle,
            unlock: unlock_handle,
            recover_space,
            dispose_regular: dispose_handle,
        });
        let (width, height) = (tiles.width() as i16, tiles.height() as i16);
        let size = Point { v: height, h: width };
        let tile = Point::default();
        let mut record: Box<FilterRecord> = Box::new(unsafe { std::mem::zeroed() });
        let r = &mut *record;
        r.abort_proc = Some(test_abort);
        r.progress_proc = Some(update_progress);
        r.parameters = parameters;
        r.image_size = size;
        r.planes = PLANES;
        r.filter_rect = Rect { top: 0, left: 0, bottom: height, right: width };
        r.background = Rgb { red: u16::MAX, green: u16::MAX, blue: u16::MAX };
        r.foreground = Rgb { red: 0, green: 0, blue: 0 };
        r.max_space = BUFFER_SPACE;
        r.buffer_space = BUFFER_SPACE;
        r.back_color = [u8::MAX, u8::MAX, u8::MAX, 0];
        r.host_sig = HOST;
        r.image_mode = RGB_MODE;
        r.image_h_res = 72 * ONE;
        r.image_v_res = 72 * ONE;
        r.whole_size = size;
        r.monitor = [fixed(2.2), fixed(0.64), fixed(0.33), fixed(0.30), fixed(0.60), fixed(0.15), fixed(0.06), fixed(0.3127), fixed(0.3290), 1];
        r.buffer_procs = &mut *buffer_procs;
        r.handle_procs = &mut *handle_procs;
        r.filter_case = EDITABLE_TRANSPARENCY;
        r.dummy_plane_value = -1;
        r.advance_state = Some(advance_state);
        r.input_rate = ONE;
        r.mask_rate = ONE;
        r.in_layer_planes = PLANES - 1;
        r.in_transparency_mask = 1;
        r.out_layer_planes = PLANES - 1;
        r.out_transparency_mask = 1;
        r.abs_layer_planes = PLANES - 1;
        r.abs_transparency_mask = 1;
        r.in_plane_bytes = 1;
        r.out_plane_bytes = 1;
        r.in_tile_height = height;
        r.in_tile_width = width;
        r.in_tile_origin = tile;
        r.abs_tile_height = height;
        r.abs_tile_width = width;
        r.abs_tile_origin = tile;
        r.out_tile_height = height;
        r.out_tile_width = width;
        r.out_tile_origin = tile;
        r.depth = 8;
        Host { record, _buffer_procs: buffer_procs, _handle_procs: handle_procs, buffers: BTreeMap::new(), tiles, cancel, progress }
    }

    pub fn enter<R>(&mut self, call: impl FnOnce(*mut FilterRecord) -> R) -> R {
        struct Leave;
        impl Drop for Leave {
            fn drop(&mut self) {
                ACTIVE.set(std::ptr::null_mut());
            }
        }
        let host: *mut Host<'_> = self;
        ACTIVE.set(host.cast());
        let _leave = Leave;
        call(unsafe { &raw mut *(*host).record })
    }

    pub fn advance(&mut self) -> i16 {
        let r = &mut *self.record;
        let input = r.in_rect.window(r.in_lo_plane, r.in_hi_plane);
        let output = r.out_rect.window(r.out_lo_plane, r.out_hi_plane);
        match self.tiles.advance(input, output) {
            Ok((inp, out)) => {
                r.in_data = inp.data.cast();
                r.in_row_bytes = inp.row_bytes;
                r.in_column_bytes = inp.column_bytes;
                r.out_data = out.data.cast();
                r.out_row_bytes = out.row_bytes;
                r.out_column_bytes = out.column_bytes;
                NO_ERR
            }
            Err(_) => BAD_PARAMETERS,
        }
    }

    pub fn is_done(&self) -> bool {
        self.record.in_rect.window(0, 0).is_empty() && self.record.out_rect.window(0, 0).is_empty()
    }

    pub fn parameters(&self) -> Handle {
        self.record.parameters
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn into_tiles(self) -> Tiles {
        self.tiles
    }
}

fn fixed(value: f64) -> i32 {
    (value * f64::from(ONE)).round() as i32
}

thread_local! {
    static ACTIVE: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    static HANDLES: RefCell<BTreeMap<usize, Box<HandleCell>>> = const { RefCell::new(BTreeMap::new()) };
}

fn with_host<R>(fallback: R, call: impl FnOnce(&mut Host<'_>) -> R) -> R {
    let host = ACTIVE.get().cast::<Host<'static>>();
    if host.is_null() { fallback } else { call(unsafe { &mut *host }) }
}

#[repr(C)]
struct HandleCell {
    data: *mut c_char,
    bytes: Vec<u8>,
}

pub fn new_handle_with(bytes: Vec<u8>) -> Handle {
    let mut cell = Box::new(HandleCell { data: std::ptr::null_mut(), bytes });
    cell.data = cell.bytes.as_mut_ptr().cast();
    let handle: Handle = &raw mut cell.data;
    HANDLES.with_borrow_mut(|handles| handles.insert(handle as usize, cell));
    handle
}

pub fn handle_bytes(handle: Handle) -> Option<Vec<u8>> {
    HANDLES.with_borrow(|handles| handles.get(&(handle as usize)).map(|cell| cell.bytes.clone()))
}

pub extern "C" fn dispose_handle(handle: Handle) {
    HANDLES.with_borrow_mut(|handles| handles.remove(&(handle as usize)));
}

extern "C" fn new_handle(size: i32) -> Handle {
    usize::try_from(size).map_or(std::ptr::null_mut(), |size| new_handle_with(vec![0; size]))
}

extern "C" fn handle_size(handle: Handle) -> i32 {
    HANDLES.with_borrow(|handles| handles.get(&(handle as usize)).map_or(0, |cell| cell.bytes.len() as i32))
}

extern "C" fn resize_handle(handle: Handle, size: i32) -> i16 {
    let Ok(size) = usize::try_from(size) else { return MEM_FULL };
    HANDLES.with_borrow_mut(|handles| match handles.get_mut(&(handle as usize)) {
        Some(cell) => {
            cell.bytes.resize(size, 0);
            cell.data = cell.bytes.as_mut_ptr().cast();
            NO_ERR
        }
        None => NIL_HANDLE,
    })
}

extern "C" fn lock_handle(handle: Handle, _move_high: u8) -> *mut c_char {
    HANDLES.with_borrow(|handles| handles.get(&(handle as usize)).map_or(std::ptr::null_mut(), |cell| cell.data))
}

extern "C" fn unlock_handle(_handle: Handle) {}

extern "C" fn recover_space(_size: i32) {}

extern "C" fn allocate_buffer(size: i32, id: *mut BufferId) -> i16 {
    let Ok(size) = usize::try_from(size) else { return MEM_FULL };
    if id.is_null() {
        return BAD_PARAMETERS;
    }
    with_host(BAD_PARAMETERS, |host| {
        let key = host.buffers.last_key_value().map_or(1, |(last, _)| last + 1);
        host.buffers.insert(key, vec![0u8; size]);
        unsafe { id.write(std::ptr::without_provenance_mut(key)) };
        NO_ERR
    })
}

extern "C" fn lock_buffer(id: BufferId, _move_high: u8) -> *mut c_char {
    with_host(std::ptr::null_mut(), |host| host.buffers.get_mut(&(id as usize)).map_or(std::ptr::null_mut(), |b| b.as_mut_ptr().cast()))
}

extern "C" fn unlock_buffer(_id: BufferId) {}

extern "C" fn free_buffer(id: BufferId) {
    with_host((), |host| {
        host.buffers.remove(&(id as usize));
    });
}

extern "C" fn buffer_space() -> i32 {
    BUFFER_SPACE
}

extern "C" fn test_abort() -> u8 {
    with_host(0, |host| u8::from(host.cancelled()))
}

extern "C" fn update_progress(done: i32, total: i32) {
    with_host((), |host| (host.progress)(done, total));
}

extern "C" fn advance_state() -> i16 {
    with_host(BAD_PARAMETERS, |host| host.advance())
}
