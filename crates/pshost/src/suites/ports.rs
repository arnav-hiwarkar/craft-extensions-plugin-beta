use crate::pixels::{Image, PLANES};
use crate::record::{self, NO_ERR};
use crate::suites::color::unit;
use std::ffi::{c_char, c_void};

const PARAM_ERR: i16 = -50;
const VERSION: i16 = 1;
const PROCS: i16 = 3;
const TILE: i32 = 1024;
const NAMES: [&[u8]; 4] = [b"Red\0", b"Green\0", b"Blue\0", b"Transparency\0"];
const TYPES: [i16; 4] = [1, 2, 3, 16];
const RESERVED: usize = 32;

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

fn plane_of(port: Port) -> Option<i16> {
    let index = port as usize;
    (1..=PLANES as usize).contains(&index).then(|| (index - 1) as i16)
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

extern "C" fn read_pixels(port: Port, scaling: *const Scaling, rect: *const VRect, memory: *const PixelMemory, wrote: *mut VRect) -> i16 {
    let (Some(plane), Some(rect), Some(memory)) = (plane_of(port), unsafe { rect.as_ref() }, unsafe { memory.as_ref() }) else { return PARAM_ERR };
    if memory.data.is_null() || !matches!(memory.depth, 8 | 16 | 32) {
        return PARAM_ERR;
    }
    record::with_host(PARAM_ERR, |host| {
        let image = host.original();
        let bounds = VRect::of(image.width, image.height);
        let (source, destination) = match unsafe { scaling.as_ref() } {
            Some(s) if !s.source.is_empty() && !s.destination.is_empty() => (s.source, s.destination),
            _ => (bounds, bounds),
        };
        let area = rect.intersect(&destination);
        for y in area.top..area.bottom {
            let sy = source.top + ((i64::from(y - destination.top) * i64::from(source.height())) / i64::from(destination.height())) as i32;
            for x in area.left..area.right {
                let sx = source.left + ((i64::from(x - destination.left) * i64::from(source.width())) / i64::from(destination.width())) as i32;
                if !(bounds.left..bounds.right).contains(&sx) || !(bounds.top..bounds.bottom).contains(&sy) {
                    return PARAM_ERR;
                }
                let Some(at) = memory.byte_at(x - rect.left, y - rect.top) else { return PARAM_ERR };
                let value = unit(image.depth(), image.sample(sx, sy, plane));
                let span = (memory.depth / 8) as usize;
                let out = unsafe { std::slice::from_raw_parts_mut(memory.data.cast::<u8>().add(at), span) };
                if store(memory.depth, value, out).is_none() {
                    return PARAM_ERR;
                }
            }
        }
        if let Some(wrote) = unsafe { wrote.as_mut() } {
            *wrote = if area.is_empty() { VRect::default() } else { area };
        }
        NO_ERR
    })
}

extern "C" fn write_base_pixels(port: Port, rect: *const VRect, memory: *const PixelMemory) -> i16 {
    let (Some(plane), Some(rect), Some(memory)) = (plane_of(port), unsafe { rect.as_ref() }, unsafe { memory.as_ref() }) else { return PARAM_ERR };
    record::with_host(PARAM_ERR, |host| {
        let output = host.output_mut();
        let depth = output.depth();
        if memory.data.is_null() || memory.depth != depth.bits() {
            return PARAM_ERR;
        }
        let area = rect.intersect(&VRect::of(output.width, output.height));
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let Some(at) = memory.byte_at(x - rect.left, y - rect.top) else { return PARAM_ERR };
                let bytes = unsafe { std::slice::from_raw_parts(memory.data.cast::<u8>().add(at), depth.plane_bytes()) };
                output.sample_mut(x, y, plane).copy_from_slice(bytes);
            }
        }
        NO_ERR
    })
}

extern "C" fn read_port_for_write_port(read: *mut Port, write: Port) -> i16 {
    match (plane_of(write), read.is_null()) {
        (Some(_), false) => {
            unsafe { read.write(write) };
            NO_ERR
        }
        _ => PARAM_ERR,
    }
}
