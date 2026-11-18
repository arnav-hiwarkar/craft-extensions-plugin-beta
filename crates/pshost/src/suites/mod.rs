pub mod actions;
pub mod color;
pub mod descriptor;
pub mod dialog;
pub mod display;
pub mod pica;
pub mod ports;
pub mod properties;
pub mod rosetta;

use crate::pixels::{Depth, Image, Window};
use descriptor::Parameters;
pub use descriptor::{Descriptor, Play};
use ports::{Ports, VPoint, VRect};
use properties::Properties;
use std::ffi::c_void;

pub const REPORT_STRING: i16 = -30904;
const MODE_RGB: i16 = 3;
const MODE_RGB48: i16 = 11;
const MODE_RGB96: i16 = 16;
const SMALL_SIDE: i32 = i16::MAX as i32;

pub struct Script {
    pub play: Play,
    pub descriptor: Option<Descriptor>,
}

#[repr(C)]
#[derive(Default)]
struct BigDocument {
    using_32_bit: i32,
    image_size: VPoint,
    filter_rect: VRect,
    in_rect: VRect,
    out_rect: VRect,
    mask_rect: VRect,
    float_coord: VPoint,
    whole_size: VPoint,
}

#[repr(C)]
struct PlatformData {
    window: isize,
}

pub struct Suites {
    descriptor: Parameters,
    ports: Box<Ports>,
    big: BigDocument,
    error: [u8; 256],
    platform: PlatformData,
    properties: Properties,
    image_mode: i16,
    large: bool,
}

pub struct Pointers {
    pub descriptor_parameters: *mut c_void,
    pub document_info: *mut c_void,
    pub channel_port_procs: *mut c_void,
    pub big_document: *mut c_void,
    pub error_string: *mut c_void,
    pub platform_data: *mut c_void,
    pub property_procs: *mut c_void,
    pub sp_basic: *mut c_void,
    pub color_services: *mut c_void,
    pub display_pixels: *mut c_void,
    pub process_event: *mut c_void,
}

impl Suites {
    pub fn new(image: &Image, script: &Script, resolution: i32) -> Box<Suites> {
        let image_mode = match image.depth() {
            Depth::Eight => MODE_RGB,
            Depth::Sixteen => MODE_RGB48,
            Depth::ThirtyTwo => MODE_RGB96,
        };
        let bounds = VRect::of(image.width, image.height);
        let size = VPoint { v: bounds.bottom, h: bounds.right };
        Box::new(Suites {
            descriptor: Parameters::new(script.play, script.descriptor.as_ref()),
            ports: Ports::new(image, image_mode, resolution),
            big: BigDocument { image_size: size, filter_rect: bounds, whole_size: size, ..BigDocument::default() },
            error: [0; 256],
            platform: PlatformData { window: 0 },
            properties: Properties::default(),
            image_mode,
            large: bounds.bottom > SMALL_SIDE || bounds.right > SMALL_SIDE,
        })
    }

    pub fn pointers(&mut self) -> Pointers {
        Pointers {
            descriptor_parameters: (&raw mut self.descriptor).cast(),
            document_info: self.ports.document(),
            channel_port_procs: Ports::procs(),
            big_document: (&raw mut self.big).cast(),
            error_string: (&raw mut self.error).cast(),
            platform_data: (&raw mut self.platform).cast(),
            property_procs: properties::procs(),
            sp_basic: pica::basic(),
            color_services: color::services as *mut c_void,
            display_pixels: display::display_pixels as *mut c_void,
            process_event: pica::process_event as *mut c_void,
        }
    }

    pub fn image_mode(&self) -> i16 {
        self.image_mode
    }

    pub fn properties(&self) -> &Properties {
        &self.properties
    }

    pub fn properties_mut(&mut self) -> &mut Properties {
        &mut self.properties
    }

    pub fn descriptor(&self) -> Option<Descriptor> {
        self.descriptor.descriptor()
    }

    pub fn error_text(&self) -> Option<String> {
        let len = usize::from(self.error[0]);
        (len > 0).then(|| String::from_utf8_lossy(&self.error[1..=len]).into_owned())
    }

    pub fn windows(&self, small: (Window, Window)) -> Result<(Window, Window), String> {
        if self.big.using_32_bit == 0 {
            return if self.large {
                Err("the image is larger than 32767 pixels and the filter does not use 32-bit coordinates".into())
            } else {
                Ok(small)
            };
        }
        let window = |rect: VRect, like: Window| Window { top: rect.top, left: rect.left, bottom: rect.bottom, right: rect.right, ..like };
        Ok((window(self.big.in_rect, small.0), window(self.big.out_rect, small.1)))
    }

    pub fn finished(&self, small_done: bool) -> bool {
        if self.big.using_32_bit == 0 {
            return small_done;
        }
        let empty = |r: VRect| r.bottom <= r.top || r.right <= r.left;
        empty(self.big.in_rect) && empty(self.big.out_rect)
    }
}
