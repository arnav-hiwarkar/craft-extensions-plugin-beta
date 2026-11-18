use crate::record::{self, Handle, NO_ERR};
use std::ffi::c_void;

const VERSION: i16 = 1;
const PROCS: i16 = 2;
const HOST: u32 = u32::from_be_bytes(*b"8BIM");
const UNDEFINED: i16 = -30901;
const PARAM_ERR: i16 = -50;
const FIXED_ONE: isize = 1 << 16;
const CHANNELS: [&[u8]; 3] = [b"Red", b"Green", b"Blue"];
const SERIAL: &[u8] = b"craft-pshost";
const TITLE: &[u8] = b"Untitled";
const BICUBIC: isize = 3;
const RULER_PIXELS: isize = 0;

#[repr(C)]
struct Procs {
    version: i16,
    count: i16,
    get: extern "C" fn(u32, u32, i32, *mut isize, *mut Handle) -> i16,
    set: extern "C" fn(u32, u32, i32, isize, Handle) -> i16,
}

static PROCS_TABLE: Procs = Procs { version: VERSION, count: PROCS, get, set };

pub fn procs() -> *mut c_void {
    (&raw const PROCS_TABLE).cast_mut().cast()
}

#[derive(Default)]
pub struct Properties {
    pub caption: Vec<u8>,
    pub url: Vec<u8>,
    pub copyright: bool,
    pub watermark: bool,
    pub watch_suspension: isize,
}

enum Answer {
    Simple(isize),
    Complex(Vec<u8>),
}

fn answer(key: &[u8; 4], index: i32, image_mode: i16, properties: &Properties) -> Option<Answer> {
    Some(match key {
        b"nuch" => Answer::Simple(CHANNELS.len() as isize),
        b"nmch" => Answer::Complex(CHANNELS.get(usize::try_from(index).ok()?)?.to_vec()),
        b"mode" => Answer::Simple(image_mode.into()),
        b"nupa" => Answer::Simple(0),
        b"wkpa" | b"clpa" | b"tgpa" => Answer::Simple(-1),
        b"capt" => Answer::Complex(properties.caption.clone()),
        b"URL " => Answer::Complex(properties.url.clone()),
        b"titl" => Answer::Complex(TITLE.to_vec()),
        b"sstr" => Answer::Complex(SERIAL.to_vec()),
        b"bndH" | b"bndV" => Answer::Simple(10 * FIXED_ONE),
        b"intp" => Answer::Simple(BICUBIC),
        b"rulr" => Answer::Simple(RULER_PIXELS),
        b"rorH" | b"rorV" => Answer::Simple(0),
        b"grmj" => Answer::Simple(72 * FIXED_ONE),
        b"grmn" => Answer::Simple(4),
        b"cpyr" => Answer::Simple(properties.copyright.into()),
        b"watr" => Answer::Simple(properties.watermark.into()),
        b"wtch" => Answer::Simple(properties.watch_suspension),
        _ => return None,
    })
}

extern "C" fn get(signature: u32, key: u32, index: i32, simple: *mut isize, complex: *mut Handle) -> i16 {
    if signature != HOST {
        return UNDEFINED;
    }
    let found = record::with_host(None, |host| answer(&key.to_be_bytes(), index, host.image_mode(), host.properties()));
    match found {
        Some(Answer::Simple(value)) if !simple.is_null() => {
            unsafe { simple.write(value) };
            NO_ERR
        }
        Some(Answer::Complex(bytes)) if !complex.is_null() => {
            unsafe { complex.write(record::new_handle_with(bytes)) };
            NO_ERR
        }
        Some(_) => PARAM_ERR,
        None => UNDEFINED,
    }
}

extern "C" fn set(signature: u32, key: u32, _index: i32, simple: isize, complex: Handle) -> i16 {
    if signature != HOST {
        return UNDEFINED;
    }
    let bytes = record::handle_bytes(complex);
    record::with_host(UNDEFINED, |host| {
        let properties = host.properties_mut();
        match (&key.to_be_bytes(), bytes) {
            (b"capt", Some(bytes)) => properties.caption = bytes,
            (b"URL ", Some(bytes)) => properties.url = bytes,
            (b"cpyr", _) => properties.copyright = simple != 0,
            (b"watr", _) => properties.watermark = simple != 0,
            (b"wtch", _) => properties.watch_suspension = simple,
            _ => return UNDEFINED,
        }
        NO_ERR
    })
}
