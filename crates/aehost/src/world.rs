#![allow(unsafe_code)]

use craft_ext_ipc::{Buffer, Fault, Format};
use std::ffi::c_void;

pub const WORLD_DEEP: i32 = 1;
pub const WORLD_WRITEABLE: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub num: i32,
    pub den: u32,
}

pub const UNIT: Rational = Rational { num: 1, den: 1 };

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LayerDef {
    pub reserved0: *mut c_void,
    pub reserved1: *mut c_void,
    pub world_flags: i32,
    pub data: *mut c_void,
    pub rowbytes: i32,
    pub width: i32,
    pub height: i32,
    pub extent_hint: LRect,
    pub platform_ref: *mut c_void,
    pub reserved_long1: i32,
    pub reserved_long4: *mut c_void,
    pub pix_aspect_ratio: Rational,
    pub reserved_long2: *mut c_void,
    pub origin_x: i32,
    pub origin_y: i32,
    pub reserved_long3: i32,
    pub dephault: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Eight,
    Sixteen,
    ThirtyTwo,
}

impl Depth {
    pub fn bits(self) -> i16 {
        match self {
            Self::Eight => 8,
            Self::Sixteen => 16,
            Self::ThirtyTwo => 32,
        }
    }

    pub fn channel(self) -> usize {
        match self {
            Self::Eight => 1,
            Self::Sixteen => 2,
            Self::ThirtyTwo => 4,
        }
    }

    fn of(format: Format) -> Option<Depth> {
        match format {
            Format::Rgba8 => Some(Self::Eight),
            Format::Rgba16 => Some(Self::Sixteen),
            Format::Rgba32F => Some(Self::ThirtyTwo),
            Format::Rgba16F => None,
        }
    }
}

pub const BAD_WORLD: i32 = -5;

pub struct World {
    store: Vec<u64>,
    depth: Depth,
    def: LayerDef,
}

impl World {
    pub fn from_lease(buffer: &Buffer, writeable: bool) -> Result<World, Fault> {
        let layout = buffer.layout();
        let depth = Depth::of(layout.format).ok_or_else(|| fault("Rgba16F leases have no AE world; use Rgba8, Rgba16 or Rgba32F"))?;
        let (width, height) = (dim(layout.width)?, dim(layout.height)?);
        let rowbytes = layout.width as usize * 4 * depth.channel();
        let len = rowbytes * layout.height as usize;
        let mut store = vec![0u64; len.div_ceil(8)];
        let flags = if depth == Depth::Sixteen { WORLD_DEEP } else { 0 } | if writeable { WORLD_WRITEABLE } else { 0 };
        let def = LayerDef {
            reserved0: std::ptr::null_mut(),
            reserved1: std::ptr::null_mut(),
            world_flags: flags,
            data: store.as_mut_ptr().cast(),
            rowbytes: dim(u32::try_from(rowbytes).map_err(|_| fault("the world is too wide"))?)?,
            width,
            height,
            extent_hint: LRect { left: 0, top: 0, right: width, bottom: height },
            platform_ref: std::ptr::null_mut(),
            reserved_long1: crate::suites::pixel::format(depth),
            reserved_long4: std::ptr::null_mut(),
            pix_aspect_ratio: UNIT,
            reserved_long2: std::ptr::null_mut(),
            origin_x: 0,
            origin_y: 0,
            reserved_long3: 0,
            dephault: 0,
        };
        let mut world = World { store, depth, def };
        if !writeable {
            for y in 0..layout.height {
                let row = buffer.row(y).ok_or_else(|| fault("the input lease is shorter than its layout"))?;
                swizzle(row, world.row_mut(y), depth, [3, 0, 1, 2], to_ae);
            }
        }
        Ok(world)
    }

    pub fn store(&self, buffer: &mut Buffer) -> Result<(), Fault> {
        for y in 0..buffer.layout().height {
            let row = buffer.row_mut(y).map_err(|e| fault(&format!("the output lease refused a row: {e}")))?;
            swizzle(self.row(y), row, self.depth, [1, 2, 3, 0], from_ae);
        }
        Ok(())
    }

    pub fn depth(&self) -> Depth {
        self.depth
    }

    pub fn def(&self) -> LayerDef {
        self.def
    }

    pub fn def_mut(&mut self) -> *mut LayerDef {
        &raw mut self.def
    }

    pub fn same_shape(&self, other: &World) -> bool {
        self.depth == other.depth && self.def.width == other.def.width && self.def.height == other.def.height
    }

    fn len(&self) -> usize {
        self.def.rowbytes as usize * self.def.height as usize
    }

    fn row(&self, y: u32) -> &[u8] {
        let bytes = unsafe { std::slice::from_raw_parts(self.store.as_ptr().cast::<u8>(), self.len()) };
        &bytes[y as usize * self.def.rowbytes as usize..][..self.def.rowbytes as usize]
    }

    fn row_mut(&mut self, y: u32) -> &mut [u8] {
        let (len, rowbytes) = (self.len(), self.def.rowbytes as usize);
        let bytes = unsafe { std::slice::from_raw_parts_mut(self.store.as_mut_ptr().cast::<u8>(), len) };
        &mut bytes[y as usize * rowbytes..][..rowbytes]
    }
}

fn dim(value: u32) -> Result<i32, Fault> {
    i32::try_from(value).map_err(|_| fault("the lease is too large for an AE world"))
}

fn fault(message: &str) -> Fault {
    Fault { code: BAD_WORLD, message: message.to_owned() }
}

fn to_ae(value: u16) -> u16 {
    ((u32::from(value) * 32768 + 32767) / 65535) as u16
}

fn from_ae(value: u16) -> u16 {
    ((u32::from(value.min(32768)) * 65535 + 16384) / 32768) as u16
}

fn swizzle(src: &[u8], dst: &mut [u8], depth: Depth, order: [usize; 4], deep: fn(u16) -> u16) {
    let size = depth.channel();
    for (from, to) in src.chunks_exact(size * 4).zip(dst.chunks_exact_mut(size * 4)) {
        for (channel, source) in order.iter().enumerate() {
            let input = &from[source * size..][..size];
            let output = &mut to[channel * size..][..size];
            if depth == Depth::Sixteen {
                output.copy_from_slice(&deep(u16::from_ne_bytes([input[0], input[1]])).to_ne_bytes());
            } else {
                output.copy_from_slice(input);
            }
        }
    }
}
