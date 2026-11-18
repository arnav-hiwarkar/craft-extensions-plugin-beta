use crate::pixels::{Depth, Image, PLANES};
use crate::record::{self, NO_ERR};
use crate::suites::color::unit;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};

const PARAM_ERR: i16 = -50;
const VERSION: i16 = 1;
const PROCS: i16 = 3;
const TILE: i32 = 1024;
const NAMES: [&[u8]; 4] = [b"Red\0", b"Green\0", b"Blue\0", b"Transparency\0"];
const TYPES: [i16; 4] = [1, 2, 3, 16];
const RESERVED: usize = 32;
const FIRST_SCRATCH: usize = 0x1_0000;
const SP_OK: i32 = 0;
const SP_BAD: i32 = i32::from_be_bytes(*b"Parm");
const SP_NOT_FOUND: i32 = i32::from_be_bytes(*b"S!Fd");
const SP_UNIMPLEMENTED: i32 = i32::from_be_bytes(*b"!IMP");

type Port = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VRect {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
}

impl VRect {
    pub fn of(width: u32, height: u32) -> VRect {
        VRect { top: 0, left: 0, bottom: height as i32, right: width as i32 }
    }

    fn width(&self) -> i32 {
        self.right - self.left
    }

    fn height(&self) -> i32 {
        self.bottom - self.top
    }

    fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    fn intersect(&self, other: &VRect) -> VRect {
        VRect {
            top: self.top.max(other.top),
            left: self.left.max(other.left),
            bottom: self.bottom.min(other.bottom),
            right: self.right.min(other.right),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VPoint {
    pub v: i32,
    pub h: i32,
}

#[repr(C)]
pub struct PixelMemory {
    pub data: *mut c_void,
    pub row_bits: i32,
    pub col_bits: i32,
    pub bit_offset: i32,
    pub depth: i32,
}

impl PixelMemory {
    pub fn byte_at(&self, x: i32, y: i32) -> Option<usize> {
        let bits = i64::from(y) * i64::from(self.row_bits) + i64::from(x) * i64::from(self.col_bits) + i64::from(self.bit_offset);
        (bits >= 0 && bits % 8 == 0).then_some((bits / 8) as usize)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Scaling {
    source: VRect,
    destination: VRect,
}

#[repr(C)]
struct Procs {
    version: i16,
    count: i16,
    read_pixels: extern "C" fn(Port, *const Scaling, *const VRect, *const PixelMemory, *mut VRect) -> i16,
    write_base_pixels: extern "C" fn(Port, *const VRect, *const PixelMemory) -> i16,
    read_port_for_write_port: extern "C" fn(*mut Port, Port) -> i16,
}

static PROCS_TABLE: Procs = Procs { version: VERSION, count: PROCS, read_pixels, write_base_pixels, read_port_for_write_port };

#[repr(C)]
struct Channel {
    min_version: i32,
    max_version: i32,
    next: *mut Channel,
    port: Port,
    bounds: VRect,
    depth: i32,
    tile_size: VPoint,
    tile_origin: VPoint,
    target: u8,
    shown: u8,
    channel_type: i16,
    context_info: *mut c_void,
    name: *const c_char,
    reserved: [usize; RESERVED],
}

#[repr(C)]
pub struct Document {
    min_version: i32,
    max_version: i32,
    image_mode: i32,
    depth: i32,
    bounds: VRect,
    h_resolution: i32,
    v_resolution: i32,
    red_lut: [u8; 256],
    green_lut: [u8; 256],
    blue_lut: [u8; 256],
    target_composite: *mut Channel,
    target_transparency: *mut Channel,
    target_layer_mask: *mut Channel,
    merged_composite: *mut Channel,
    merged_transparency: *mut Channel,
    alpha_channels: *mut Channel,
    selection: *mut Channel,
    file_spec: *mut c_void,
    reserved: [usize; RESERVED],
}

pub struct Ports {
    channels: [Channel; 4],
    document: Document,
}

impl Ports {
    pub fn new(image: &Image, image_mode: i16, resolution: i32) -> Box<Ports> {
        let bounds = VRect::of(image.width, image.height);
        let tile = VPoint { v: TILE.min(bounds.bottom), h: TILE.min(bounds.right) };
        let channel = |plane: usize| Channel {
            min_version: 0,
            max_version: 0,
            next: std::ptr::null_mut(),
            port: std::ptr::without_provenance_mut(plane + 1),
            bounds,
            depth: image.depth().bits(),
            tile_size: tile,
            tile_origin: VPoint::default(),
            target: 1,
            shown: 1,
            channel_type: TYPES[plane],
            context_info: std::ptr::null_mut(),
            name: NAMES[plane].as_ptr().cast(),
            reserved: [0; RESERVED],
        };
        let lut: [u8; 256] = std::array::from_fn(|i| i as u8);
        let mut ports = Box::new(Ports {
            channels: [channel(0), channel(1), channel(2), channel(3)],
            document: Document {
                min_version: 0,
                max_version: 0,
                image_mode: image_mode.into(),
                depth: image.depth().bits(),
                bounds,
                h_resolution: resolution,
                v_resolution: resolution,
                red_lut: lut,
                green_lut: lut,
                blue_lut: lut,
                target_composite: std::ptr::null_mut(),
                target_transparency: std::ptr::null_mut(),
                target_layer_mask: std::ptr::null_mut(),
                merged_composite: std::ptr::null_mut(),
                merged_transparency: std::ptr::null_mut(),
                alpha_channels: std::ptr::null_mut(),
                selection: std::ptr::null_mut(),
                file_spec: std::ptr::null_mut(),
                reserved: [0; RESERVED],
            },
        });
        let [red, green, blue, alpha] = ports.channels.each_mut().map(|c| c as *mut Channel);
        unsafe {
            (*red).next = green;
            (*green).next = blue;
        }
        let document = &mut ports.document;
        document.target_composite = red;
        document.merged_composite = red;
        document.target_transparency = alpha;
        document.merged_transparency = alpha;
        ports
    }

    pub fn document(&mut self) -> *mut c_void {
        (&raw mut self.document).cast()
    }

    pub fn procs() -> *mut c_void {
        (&raw const PROCS_TABLE).cast_mut().cast()
    }
}

type Operation = extern "C" fn(Port, Port, Port, *mut c_void, *mut VRect, *mut c_void) -> i32;

#[repr(C)]
struct Suite {
    count_levels: extern "C" fn(Port, *mut i32) -> i32,
    get_depth: extern "C" fn(Port, i32, *mut i32) -> i32,
    get_data_bounds: extern "C" fn(Port, i32, *mut VRect) -> i32,
    get_write_limit: extern "C" fn(Port, i32, *mut VRect) -> i32,
    get_tiling_grid: extern "C" fn(Port, i32, *mut VPoint, *mut VPoint) -> i32,
    get_support_rect: extern "C" fn(Port, i32, *const VRect, *mut i32, *mut VRect) -> i32,
    get_dependent_rect: extern "C" fn(Port, i32, *const VRect, i32, *mut VRect) -> i32,
    can_read: extern "C" fn(Port, *mut u8) -> i32,
    can_write: extern "C" fn(Port, *mut u8) -> i32,
    read_pixels_from_level: extern "C" fn(Port, i32, *mut VRect, *const PixelMemory) -> i32,
    write_pixels_to_base_level: extern "C" fn(Port, *mut VRect, *const PixelMemory) -> i32,
    read_scaled_pixels: extern "C" fn(Port, *mut VRect, *const Scaling, *const PixelMemory) -> i32,
    find_source_for_scaled_read: extern "C" fn(Port, *const VRect, *const Scaling, i32, *mut i32, *mut VRect, *mut VRect) -> i32,
    new: extern "C" fn(*mut Port, *const VRect, i32, u8) -> i32,
    dispose: extern "C" fn(*mut Port) -> i32,
    supports_operation: extern "C" fn(*const c_char, *mut u8) -> i32,
    apply_operation: extern "C" fn(*const c_char, Port, Port, Port, *mut c_void, *mut VRect) -> i32,
    add_operation: extern "C" fn(*const c_char, Option<Operation>, *mut c_void) -> i32,
    remove_operation: extern "C" fn(*const c_char, *mut *mut c_void) -> i32,
    new_copy_on_write: extern "C" fn(*mut Port, Port, *mut VRect, u8) -> i32,
    freeze: extern "C" fn(Port) -> i32,
    restore: extern "C" fn(Port, *mut VRect) -> i32,
}

static SUITE: Suite = Suite {
    count_levels,
    get_depth,
    get_data_bounds,
    get_write_limit,
    get_tiling_grid,
    get_support_rect,
    get_dependent_rect,
    can_read,
    can_write,
    read_pixels_from_level,
    write_pixels_to_base_level,
    read_scaled_pixels,
    find_source_for_scaled_read,
    new: new_port,
    dispose: dispose_port,
    supports_operation,
    apply_operation,
    add_operation,
    remove_operation,
    new_copy_on_write,
    freeze,
    restore,
};

pub fn suite() -> *const c_void {
    (&raw const SUITE).cast()
}

struct Scratch {
    bounds: VRect,
    depth: Depth,
    bytes: Vec<u8>,
    base: Option<Port>,
    write_limit: VRect,
    frozen: bool,
}

impl Scratch {
    fn offset(&self, x: i32, y: i32) -> usize {
        ((y - self.bounds.top) as usize * self.bounds.width() as usize + (x - self.bounds.left) as usize) * self.depth.plane_bytes()
    }

    fn memory(&mut self, area: VRect) -> PixelMemory {
        let bits = self.depth.bits();
        let start = self.offset(area.left, area.top);
        PixelMemory {
            data: self.bytes[start..].as_mut_ptr().cast(),
            row_bits: self.bounds.width() * bits,
            col_bits: bits,
            bit_offset: 0,
            depth: bits,
        }
    }
}

struct Shape {
    bounds: VRect,
    depth: Depth,
    write_limit: VRect,
    writable: bool,
    tile_origin: VPoint,
    tile_size: VPoint,
}

thread_local! {
    static SCRATCHES: RefCell<BTreeMap<usize, Scratch>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT_SCRATCH: Cell<usize> = const { Cell::new(FIRST_SCRATCH) };
    static OPERATIONS: RefCell<BTreeMap<Vec<u8>, (Operation, usize)>> = const { RefCell::new(BTreeMap::new()) };
}

fn plane_of(port: Port) -> Option<i16> {
    let index = port as usize;
    (1..=PLANES as usize).contains(&index).then(|| (index - 1) as i16)
}

fn depth_of(bits: i32) -> Option<Depth> {
    match bits {
        8 => Some(Depth::Eight),
        16 => Some(Depth::Sixteen),
        32 => Some(Depth::ThirtyTwo),
        _ => None,
    }
}

fn shape(port: Port) -> Option<Shape> {
    if plane_of(port).is_some() {
        return record::with_host(None, |host| {
            let image = host.original();
            let bounds = VRect::of(image.width, image.height);
            Some(Shape {
                bounds,
                depth: image.depth(),
                write_limit: bounds,
                writable: true,
                tile_origin: VPoint::default(),
                tile_size: VPoint { v: TILE.min(bounds.bottom), h: TILE.min(bounds.right) },
            })
        });
    }
    SCRATCHES.with_borrow(|all| {
        all.get(&(port as usize)).map(|s| Shape {
            bounds: s.bounds,
            depth: s.depth,
            write_limit: if s.frozen { VRect::default() } else { s.write_limit },
            writable: !s.frozen,
            tile_origin: VPoint { v: s.bounds.top, h: s.bounds.left },
            tile_size: VPoint { v: s.bounds.height(), h: s.bounds.width() },
        })
    })
}

fn store(depth: i32, value: f64, out: &mut [u8]) -> Option<usize> {
    match depth {
        8 => {
            out.first_mut().map(|b| *b = (value.clamp(0.0, 1.0) * 255.0).round() as u8)?;
            Some(1)
        }
        16 => {
            out.get_mut(..2)?.copy_from_slice(&((value.clamp(0.0, 1.0) * 32768.0).round() as u16).to_ne_bytes());
            Some(2)
        }
        32 => {
            out.get_mut(..4)?.copy_from_slice(&(value as f32).to_ne_bytes());
            Some(4)
        }
        _ => None,
    }
}

fn copy_out(bounds: VRect, scaling: Option<Scaling>, rect: VRect, memory: &PixelMemory, value: impl Fn(i32, i32) -> f64) -> Option<VRect> {
    let (source, destination) = match scaling {
        Some(s) if !s.source.is_empty() && !s.destination.is_empty() => (s.source, s.destination),
        _ => (bounds, bounds),
    };
    let area = rect.intersect(&destination);
    let span = (memory.depth / 8) as usize;
    for y in area.top..area.bottom {
        let sy = source.top + ((i64::from(y - destination.top) * i64::from(source.height())) / i64::from(destination.height())) as i32;
        for x in area.left..area.right {
            let sx = source.left + ((i64::from(x - destination.left) * i64::from(source.width())) / i64::from(destination.width())) as i32;
            if !(bounds.left..bounds.right).contains(&sx) || !(bounds.top..bounds.bottom).contains(&sy) {
                return None;
            }
            let at = memory.byte_at(x - rect.left, y - rect.top)?;
            let out = unsafe { std::slice::from_raw_parts_mut(memory.data.cast::<u8>().add(at), span) };
            store(memory.depth, value(sx, sy), out)?;
        }
    }
    Some(if area.is_empty() { VRect::default() } else { area })
}

fn read(port: Port, scaling: Option<Scaling>, rect: VRect, memory: &PixelMemory) -> Option<VRect> {
    if memory.data.is_null() || depth_of(memory.depth).is_none() {
        return None;
    }
    match plane_of(port) {
        Some(plane) => record::with_host(None, |host| {
            let image = host.original();
            copy_out(VRect::of(image.width, image.height), scaling, rect, memory, |x, y| unit(image.depth(), image.sample(x, y, plane)))
        }),
        None => SCRATCHES.with_borrow(|all| {
            let s = all.get(&(port as usize))?;
            copy_out(s.bounds, scaling, rect, memory, |x, y| unit(s.depth, &s.bytes[s.offset(x, y)..]))
        }),
    }
}

fn copy_in(limit: VRect, depth: Depth, rect: VRect, memory: &PixelMemory, mut put: impl FnMut(i32, i32, &[u8])) -> Option<VRect> {
    if memory.data.is_null() || memory.depth != depth.bits() {
        return None;
    }
    let area = rect.intersect(&limit);
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let at = memory.byte_at(x - rect.left, y - rect.top)?;
            put(x, y, unsafe { std::slice::from_raw_parts(memory.data.cast::<u8>().add(at), depth.plane_bytes()) });
        }
    }
    Some(if area.is_empty() { VRect::default() } else { area })
}

fn write(port: Port, rect: VRect, memory: &PixelMemory) -> Option<VRect> {
    match plane_of(port) {
        Some(plane) => record::with_host(None, |host| {
            let output = host.output_mut();
            let (limit, depth) = (VRect::of(output.width, output.height), output.depth());
            copy_in(limit, depth, rect, memory, |x, y, bytes| output.sample_mut(x, y, plane).copy_from_slice(bytes))
        }),
        None => SCRATCHES.with_borrow_mut(|all| {
            let s = all.get_mut(&(port as usize)).filter(|s| !s.frozen)?;
            let (limit, depth) = (s.write_limit.intersect(&s.bounds), s.depth);
            let span = depth.plane_bytes();
            copy_in(limit, depth, rect, memory, |x, y, bytes| {
                let at = s.offset(x, y);
                s.bytes[at..at + span].copy_from_slice(bytes);
            })
        }),
    }
}

fn scratch(bounds: VRect, depth: Depth, base: Option<Port>, write_limit: VRect) -> Option<Port> {
    if bounds.is_empty() {
        return None;
    }
    let len = (bounds.width() as usize).checked_mul(bounds.height() as usize)?.checked_mul(depth.plane_bytes())?;
    let mut created = Scratch { bounds, depth, bytes: vec![0; len], base, write_limit, frozen: false };
    if let Some(base) = base {
        read(base, None, bounds, &created.memory(bounds))?;
    }
    let id = NEXT_SCRATCH.replace(NEXT_SCRATCH.get() + 1);
    SCRATCHES.with_borrow_mut(|all| all.insert(id, created));
    Some(std::ptr::without_provenance_mut(id))
}

fn answer<T>(out: *mut T, value: Option<T>) -> i32 {
    match (unsafe { out.as_mut() }, value) {
        (Some(out), Some(value)) => {
            *out = value;
            SP_OK
        }
        _ => SP_BAD,
    }
}

fn base_level(port: Port, level: i32) -> Option<Shape> {
    shape(port).filter(|_| level == 0)
}

fn name_of(name: *const c_char) -> Option<Vec<u8>> {
    (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_bytes().to_vec())
}

extern "C" fn read_pixels(port: Port, scaling: *const Scaling, rect: *const VRect, memory: *const PixelMemory, wrote: *mut VRect) -> i16 {
    let (Some(rect), Some(memory)) = (unsafe { rect.as_ref() }, unsafe { memory.as_ref() }) else { return PARAM_ERR };
    match read(port, unsafe { scaling.as_ref() }.copied(), *rect, memory) {
        Some(area) => {
            if let Some(wrote) = unsafe { wrote.as_mut() } {
                *wrote = area;
            }
            NO_ERR
        }
        None => PARAM_ERR,
    }
}

extern "C" fn write_base_pixels(port: Port, rect: *const VRect, memory: *const PixelMemory) -> i16 {
    let (Some(rect), Some(memory)) = (unsafe { rect.as_ref() }, unsafe { memory.as_ref() }) else { return PARAM_ERR };
    if write(port, *rect, memory).is_some() { NO_ERR } else { PARAM_ERR }
}

extern "C" fn read_port_for_write_port(read: *mut Port, write: Port) -> i16 {
    match (shape(write), read.is_null()) {
        (Some(_), false) => {
            unsafe { read.write(write) };
            NO_ERR
        }
        _ => PARAM_ERR,
    }
}

extern "C" fn count_levels(port: Port, count: *mut i32) -> i32 {
    answer(count, shape(port).map(|_| 1))
}

extern "C" fn get_depth(port: Port, level: i32, depth: *mut i32) -> i32 {
    answer(depth, base_level(port, level).map(|s| s.depth.bits()))
}

extern "C" fn get_data_bounds(port: Port, level: i32, bounds: *mut VRect) -> i32 {
    answer(bounds, base_level(port, level).map(|s| s.bounds))
}

extern "C" fn get_write_limit(port: Port, level: i32, bounds: *mut VRect) -> i32 {
    answer(bounds, base_level(port, level).map(|s| s.write_limit))
}

extern "C" fn get_tiling_grid(port: Port, level: i32, origin: *mut VPoint, size: *mut VPoint) -> i32 {
    let found = base_level(port, level);
    match answer(origin, found.as_ref().map(|s| s.tile_origin)) {
        SP_OK => answer(size, found.map(|s| s.tile_size)),
        error => error,
    }
}

extern "C" fn get_support_rect(port: Port, level: i32, bounds: *const VRect, support_level: *mut i32, support: *mut VRect) -> i32 {
    let found = base_level(port, level).zip(unsafe { bounds.as_ref() }).map(|(s, b)| b.intersect(&s.bounds));
    match answer(support_level, found.map(|_| 0)) {
        SP_OK => answer(support, found),
        error => error,
    }
}

extern "C" fn get_dependent_rect(port: Port, level: i32, bounds: *const VRect, dependent_level: i32, dependent: *mut VRect) -> i32 {
    let found = base_level(port, level).filter(|_| dependent_level == 0).zip(unsafe { bounds.as_ref() }).map(|(s, b)| b.intersect(&s.bounds));
    answer(dependent, found)
}

extern "C" fn can_read(port: Port, out: *mut u8) -> i32 {
    answer(out, shape(port).map(|_| 1))
}

extern "C" fn can_write(port: Port, out: *mut u8) -> i32 {
    answer(out, shape(port).map(|s| u8::from(s.writable)))
}

extern "C" fn read_pixels_from_level(port: Port, level: i32, bounds: *mut VRect, memory: *const PixelMemory) -> i32 {
    let (Some(bounds), Some(memory)) = (unsafe { bounds.as_mut() }, unsafe { memory.as_ref() }) else { return SP_BAD };
    let rect = *bounds;
    answer(bounds, base_level(port, level).and_then(|_| read(port, None, rect, memory)))
}

extern "C" fn write_pixels_to_base_level(port: Port, bounds: *mut VRect, memory: *const PixelMemory) -> i32 {
    let (Some(bounds), Some(memory)) = (unsafe { bounds.as_mut() }, unsafe { memory.as_ref() }) else { return SP_BAD };
    let rect = *bounds;
    answer(bounds, write(port, rect, memory))
}

extern "C" fn read_scaled_pixels(port: Port, rect: *mut VRect, scaling: *const Scaling, memory: *const PixelMemory) -> i32 {
    let (Some(rect), Some(scaling), Some(memory)) = (unsafe { rect.as_mut() }, unsafe { scaling.as_ref() }, unsafe { memory.as_ref() }) else {
        return SP_BAD;
    };
    let wanted = *rect;
    answer(rect, read(port, Some(*scaling), wanted, memory))
}

extern "C" fn find_source_for_scaled_read(
    port: Port,
    rect: *const VRect,
    scaling: *const Scaling,
    _depth: i32,
    level: *mut i32,
    source_rect: *mut VRect,
    source_bounds: *mut VRect,
) -> i32 {
    let (Some(shape), Some(rect), Some(scaling)) = (shape(port), unsafe { rect.as_ref() }, unsafe { scaling.as_ref() }) else { return SP_BAD };
    let (source, destination) = if scaling.source.is_empty() || scaling.destination.is_empty() {
        (shape.bounds, shape.bounds)
    } else {
        (scaling.source, scaling.destination)
    };
    let along = |at: i32, from: i32, to: i32, span: i32, whole: i32, up: bool| {
        let scaled = i64::from(at - from) * i64::from(span);
        let step = if up { scaled + i64::from(whole) - 1 } else { scaled };
        to + step.div_euclid(i64::from(whole)) as i32
    };
    let mapped = VRect {
        top: along(rect.top, destination.top, source.top, source.height(), destination.height(), false),
        left: along(rect.left, destination.left, source.left, source.width(), destination.width(), false),
        bottom: along(rect.bottom, destination.top, source.top, source.height(), destination.height(), true),
        right: along(rect.right, destination.left, source.left, source.width(), destination.width(), true),
    };
    match (answer(level, Some(0)), answer(source_rect, Some(mapped.intersect(&shape.bounds)))) {
        (SP_OK, SP_OK) => answer(source_bounds, Some(source)),
        _ => SP_BAD,
    }
}

extern "C" fn new_port(port: *mut Port, rect: *const VRect, depth: i32, _global: u8) -> i32 {
    let made = unsafe { rect.as_ref() }.zip(depth_of(depth)).and_then(|(rect, depth)| scratch(*rect, depth, None, *rect));
    answer(port, made)
}

extern "C" fn dispose_port(port: *mut Port) -> i32 {
    let Some(slot) = (unsafe { port.as_mut() }) else { return SP_BAD };
    match SCRATCHES.with_borrow_mut(|all| all.remove(&(*slot as usize))) {
        Some(_) => {
            *slot = std::ptr::null_mut();
            SP_OK
        }
        None => SP_BAD,
    }
}

extern "C" fn supports_operation(name: *const c_char, supported: *mut u8) -> i32 {
    answer(supported, name_of(name).map(|name| u8::from(OPERATIONS.with_borrow(|all| all.contains_key(&name)))))
}

extern "C" fn apply_operation(name: *const c_char, source: Port, destination: Port, mask: Port, parameters: *mut c_void, rect: *mut VRect) -> i32 {
    let Some(name) = name_of(name) else { return SP_BAD };
    match OPERATIONS.with_borrow(|all| all.get(&name).copied()) {
        Some((operation, context)) => operation(source, destination, mask, parameters, rect, std::ptr::without_provenance_mut(context)),
        None => SP_UNIMPLEMENTED,
    }
}

extern "C" fn add_operation(name: *const c_char, operation: Option<Operation>, context: *mut c_void) -> i32 {
    match (name_of(name), operation) {
        (Some(name), Some(operation)) => {
            OPERATIONS.with_borrow_mut(|all| all.insert(name, (operation, context as usize)));
            SP_OK
        }
        _ => SP_BAD,
    }
}

extern "C" fn remove_operation(name: *const c_char, context: *mut *mut c_void) -> i32 {
    let Some(name) = name_of(name) else { return SP_BAD };
    match OPERATIONS.with_borrow_mut(|all| all.remove(&name)) {
        Some((_, removed)) => {
            if let Some(context) = unsafe { context.as_mut() } {
                *context = std::ptr::without_provenance_mut(removed);
            }
            SP_OK
        }
        None => SP_NOT_FOUND,
    }
}

extern "C" fn new_copy_on_write(result: *mut Port, base: Port, write_limit: *mut VRect, _global: u8) -> i32 {
    let made = shape(base).and_then(|shape| {
        let limit = unsafe { write_limit.as_ref() }.map_or(shape.bounds, |limit| limit.intersect(&shape.bounds));
        scratch(shape.bounds, shape.depth, Some(base), limit)
    });
    answer(result, made)
}

extern "C" fn freeze(port: Port) -> i32 {
    SCRATCHES.with_borrow_mut(|all| match all.get_mut(&(port as usize)) {
        Some(scratch) => {
            scratch.frozen = true;
            SP_OK
        }
        None => SP_BAD,
    })
}

extern "C" fn restore(port: Port, area: *mut VRect) -> i32 {
    let Some(mut taken) = SCRATCHES.with_borrow_mut(|all| all.remove(&(port as usize))) else { return SP_BAD };
    let wanted = unsafe { area.as_ref() }.map_or(taken.bounds, |area| area.intersect(&taken.bounds));
    let base = taken.base;
    let restored = match base {
        Some(base) if !wanted.is_empty() => read(base, None, wanted, &taken.memory(wanted)),
        Some(_) => Some(VRect::default()),
        None => None,
    };
    SCRATCHES.with_borrow_mut(|all| all.insert(port as usize, taken));
    match (restored, unsafe { area.as_mut() }) {
        (Some(done), Some(area)) => {
            *area = done;
            SP_OK
        }
        (Some(_), None) => SP_OK,
        (None, _) => SP_BAD,
    }
}
