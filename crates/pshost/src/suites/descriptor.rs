use crate::record::{self, Handle, NO_ERR};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::c_void;

pub type Key = [u8; 4];
type Token = *mut c_void;
type Str255 = [u8; 256];

const VERSION: i16 = 0;
const WRITE_PROCS: i16 = 16;
const READ_PROCS: i16 = 18;
const RECORD_OPTIONAL: i16 = 0;
const PARAM_ERR: i16 = -50;
const WRONG_TYPE: i16 = -1703;
const MISSING_PARAMETER: i16 = -1715;
const COERCED: i16 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Play {
    Dialog,
    Repeat,
    Silent,
}

impl Play {
    fn info(self) -> i16 {
        match self {
            Self::Repeat => 0,
            Self::Dialog => 1,
            Self::Silent => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub class: Key,
    pub form: Key,
    pub name: Vec<u8>,
    pub index: i32,
    pub kind: Key,
    pub value: Key,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Integer(i32),
    Float(f64),
    UnitFloat { unit: Key, value: f64 },
    Boolean(bool),
    Text(Vec<u8>),
    Alias(Vec<u8>),
    Enumerated { kind: Key, value: Key },
    Class(Key),
    Object { class: Key, descriptor: Descriptor },
    Count(u32),
    Reference(Vec<Reference>),
    List(Vec<Value>),
    GlobalObject { class: Key, descriptor: Descriptor },
    GlobalClass(Key),
    Data(Vec<u8>),
    LargeInteger(i64),
    Bookmark(Vec<u8>),
}

impl Value {
    pub fn kind(&self) -> Key {
        match self {
            Self::Integer(_) | Self::Count(_) => *b"long",
            Self::Float(_) => *b"doub",
            Self::UnitFloat { .. } => *b"UntF",
            Self::Boolean(_) => *b"bool",
            Self::Text(_) => *b"TEXT",
            Self::Alias(_) => *b"alis",
            Self::Enumerated { .. } => *b"enum",
            Self::Class(_) => *b"type",
            Self::Object { .. } => *b"Objc",
            Self::Reference(_) => *b"obj ",
            Self::List(_) => *b"VlLs",
            Self::GlobalObject { .. } => *b"GlbO",
            Self::GlobalClass(_) => *b"GlbC",
            Self::Data(_) => *b"tdta",
            Self::LargeInteger(_) => *b"comp",
            Self::Bookmark(_) => *b"Pth ",
        }
    }

    pub fn number(&self) -> Option<f64> {
        match *self {
            Self::Integer(v) => Some(v.into()),
            Self::Count(v) => Some(v.into()),
            Self::LargeInteger(v) => Some(v as f64),
            Self::Float(v) | Self::UnitFloat { value: v, .. } => Some(v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Descriptor(pub Vec<(Key, Value)>);

impl Descriptor {
    pub fn get(&self, key: Key) -> Option<&Value> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    pub fn erase(&mut self, key: Key) {
        self.0.retain(|(k, _)| *k != key);
    }

    pub fn put(&mut self, key: Key, value: Value) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn to_handle(&self) -> Handle {
        record::new_handle_with(postcard::to_stdvec(self).unwrap_or_default())
    }

    pub fn from_handle(handle: Handle) -> Option<Descriptor> {
        record::handle_bytes(handle).and_then(|bytes| postcard::from_bytes(&bytes).ok())
    }
}

#[repr(C)]
struct SimpleReference {
    class: u32,
    form: u32,
    name: Str255,
    index: i32,
    kind: u32,
    value: u32,
}

#[repr(C)]
struct WriteProcs {
    version: i16,
    procs: i16,
    open: extern "C" fn() -> Token,
    close: extern "C" fn(Token, *mut Handle) -> i16,
    integer: extern "C" fn(Token, u32, i32) -> i16,
    float: extern "C" fn(Token, u32, *const f64) -> i16,
    unit_float: extern "C" fn(Token, u32, u32, *const f64) -> i16,
    boolean: extern "C" fn(Token, u32, u8) -> i16,
    text: extern "C" fn(Token, u32, Handle) -> i16,
    alias: extern "C" fn(Token, u32, Handle) -> i16,
    enumerated: extern "C" fn(Token, u32, u32, u32) -> i16,
    class: extern "C" fn(Token, u32, u32) -> i16,
    simple_reference: extern "C" fn(Token, u32, *const SimpleReference) -> i16,
    object: extern "C" fn(Token, u32, u32, Handle) -> i16,
    count: extern "C" fn(Token, u32, u32) -> i16,
    string: extern "C" fn(Token, u32, *const u8) -> i16,
    scoped_class: extern "C" fn(Token, u32, u32) -> i16,
    scoped_object: extern "C" fn(Token, u32, u32, Handle) -> i16,
}

#[repr(C)]
struct ReadProcs {
    version: i16,
    procs: i16,
    open: extern "C" fn(Handle, *const u32) -> Token,
    close: extern "C" fn(Token) -> i16,
    key: extern "C" fn(Token, *mut u32, *mut u32, *mut i32) -> u8,
    integer: extern "C" fn(Token, *mut i32) -> i16,
    float: extern "C" fn(Token, *mut f64) -> i16,
    unit_float: extern "C" fn(Token, *mut u32, *mut f64) -> i16,
    boolean: extern "C" fn(Token, *mut u8) -> i16,
    text: extern "C" fn(Token, *mut Handle) -> i16,
    alias: extern "C" fn(Token, *mut Handle) -> i16,
    enumerated: extern "C" fn(Token, *mut u32) -> i16,
    class: extern "C" fn(Token, *mut u32) -> i16,
    simple_reference: extern "C" fn(Token, *mut SimpleReference) -> i16,
    object: extern "C" fn(Token, *mut u32, *mut Handle) -> i16,
    count: extern "C" fn(Token, *mut u32) -> i16,
    string: extern "C" fn(Token, *mut Str255) -> i16,
    pinned_integer: extern "C" fn(Token, i32, i32, *mut i32) -> i16,
    pinned_float: extern "C" fn(Token, *const f64, *const f64, *mut f64) -> i16,
    pinned_unit_float: extern "C" fn(Token, *const f64, *const f64, *mut u32, *mut f64) -> i16,
}

static WRITE: WriteProcs = WriteProcs {
    version: VERSION,
    procs: WRITE_PROCS,
    open: open_write,
    close: close_write,
    integer: put_integer,
    float: put_float,
    unit_float: put_unit_float,
    boolean: put_boolean,
    text: put_text,
    alias: put_alias,
    enumerated: put_enumerated,
    class: put_class,
    simple_reference: put_simple_reference,
    object: put_object,
    count: put_count,
    string: put_string,
    scoped_class: put_class,
    scoped_object: put_object,
};

static READ: ReadProcs = ReadProcs {
    version: VERSION,
    procs: READ_PROCS,
    open: open_read,
    close: close_read,
    key: next_key,
    integer: get_integer,
    float: get_float,
    unit_float: get_unit_float,
    boolean: get_boolean,
    text: get_text,
    alias: get_alias,
    enumerated: get_enumerated,
    class: get_class,
    simple_reference: get_simple_reference,
    object: get_object,
    count: get_count,
    string: get_string,
    pinned_integer: get_pinned_integer,
    pinned_float: get_pinned_float,
    pinned_unit_float: get_pinned_unit_float,
};

extern "C" fn put_integer(t: Token, k: u32, v: i32) -> i16 {
    put(t, k, Value::Integer(v))
}

extern "C" fn put_float(t: Token, k: u32, v: *const f64) -> i16 {
    read_in(v).map_or(PARAM_ERR, |v| put(t, k, Value::Float(v)))
}

extern "C" fn put_unit_float(t: Token, k: u32, unit: u32, v: *const f64) -> i16 {
    read_in(v).map_or(PARAM_ERR, |value| put(t, k, Value::UnitFloat { unit: unit.to_be_bytes(), value }))
}

extern "C" fn put_boolean(t: Token, k: u32, v: u8) -> i16 {
    put(t, k, Value::Boolean(v != 0))
}

extern "C" fn put_text(t: Token, k: u32, h: Handle) -> i16 {
    record::handle_bytes(h).map_or(PARAM_ERR, |bytes| put(t, k, Value::Text(bytes)))
}

extern "C" fn put_alias(t: Token, k: u32, h: Handle) -> i16 {
    record::handle_bytes(h).map_or(PARAM_ERR, |bytes| put(t, k, Value::Alias(bytes)))
}

extern "C" fn put_enumerated(t: Token, k: u32, kind: u32, value: u32) -> i16 {
    put(t, k, Value::Enumerated { kind: kind.to_be_bytes(), value: value.to_be_bytes() })
}

extern "C" fn put_class(t: Token, k: u32, c: u32) -> i16 {
    put(t, k, Value::Class(c.to_be_bytes()))
}

extern "C" fn put_simple_reference(t: Token, k: u32, r: *const SimpleReference) -> i16 {
    let Some(r) = (unsafe { r.as_ref() }) else { return PARAM_ERR };
    let reference = Reference {
        class: r.class.to_be_bytes(),
        form: r.form.to_be_bytes(),
        name: pascal(&r.name).to_vec(),
        index: r.index,
        kind: r.kind.to_be_bytes(),
        value: r.value.to_be_bytes(),
    };
    put(t, k, Value::Reference(vec![reference]))
}

extern "C" fn put_count(t: Token, k: u32, v: u32) -> i16 {
    put(t, k, Value::Count(v))
}

extern "C" fn put_string(t: Token, k: u32, s: *const u8) -> i16 {
    if s.is_null() {
        return PARAM_ERR;
    }
    let len = usize::from(unsafe { *s });
    put(t, k, Value::Text(unsafe { std::slice::from_raw_parts(s.add(1), len) }.to_vec()))
}

extern "C" fn get_integer(t: Token, out: *mut i32) -> i16 {
    get(t, out, |v| v.number().map(|n| n.round() as i32))
}

extern "C" fn get_float(t: Token, out: *mut f64) -> i16 {
    get(t, out, Value::number)
}

extern "C" fn get_unit_float(t: Token, unit: *mut u32, out: *mut f64) -> i16 {
    let found = get(t, unit, |v| match v {
        Value::UnitFloat { unit, .. } => Some(u32::from_be_bytes(*unit)),
        Value::Integer(_) | Value::Float(_) => Some(u32::from_be_bytes(*b"#Nne")),
        _ => None,
    });
    if found == NO_ERR { get(t, out, Value::number) } else { found }
}

extern "C" fn get_boolean(t: Token, out: *mut u8) -> i16 {
    get(t, out, |v| match v {
        Value::Boolean(b) => Some(u8::from(*b)),
        _ => None,
    })
}

extern "C" fn get_text(t: Token, out: *mut Handle) -> i16 {
    get(t, out, |v| match v {
        Value::Text(bytes) => Some(record::new_handle_with(bytes.clone())),
        _ => None,
    })
}

extern "C" fn get_alias(t: Token, out: *mut Handle) -> i16 {
    get(t, out, |v| match v {
        Value::Alias(bytes) => Some(record::new_handle_with(bytes.clone())),
        _ => None,
    })
}

extern "C" fn get_enumerated(t: Token, out: *mut u32) -> i16 {
    get(t, out, |v| match v {
        Value::Enumerated { value, .. } => Some(u32::from_be_bytes(*value)),
        _ => None,
    })
}

extern "C" fn get_class(t: Token, out: *mut u32) -> i16 {
    get(t, out, |v| match v {
        Value::Class(class) => Some(u32::from_be_bytes(*class)),
        _ => None,
    })
}

extern "C" fn get_simple_reference(t: Token, out: *mut SimpleReference) -> i16 {
    get(t, out, |v| match v {
        Value::Reference(chain) => chain.first().map(|r| SimpleReference {
            class: u32::from_be_bytes(r.class),
            form: u32::from_be_bytes(r.form),
            name: str255(&r.name),
            index: r.index,
            kind: u32::from_be_bytes(r.kind),
            value: u32::from_be_bytes(r.value),
        }),
        _ => None,
    })
}

extern "C" fn get_object(t: Token, class: *mut u32, out: *mut Handle) -> i16 {
    let found = get(t, class, |v| match v {
        Value::Object { class, .. } => Some(u32::from_be_bytes(*class)),
        _ => None,
    });
    if found != NO_ERR {
        return found;
    }
    get(t, out, |v| match v {
        Value::Object { descriptor, .. } => Some(descriptor.to_handle()),
        _ => None,
    })
}

extern "C" fn get_count(t: Token, out: *mut u32) -> i16 {
    get(t, out, |v| v.number().map(|n| n.max(0.0) as u32))
}

extern "C" fn get_string(t: Token, out: *mut Str255) -> i16 {
    get(t, out, |v| match v {
        Value::Text(bytes) => Some(str255(bytes)),
        _ => None,
    })
}

extern "C" fn get_pinned_integer(t: Token, min: i32, max: i32, out: *mut i32) -> i16 {
    pinned(t, out, f64::from(min), f64::from(max), |n| n.round() as i32)
}

extern "C" fn get_pinned_float(t: Token, min: *const f64, max: *const f64, out: *mut f64) -> i16 {
    match (read_in(min), read_in(max)) {
        (Some(min), Some(max)) => pinned(t, out, min, max, |n| n),
        _ => PARAM_ERR,
    }
}

extern "C" fn get_pinned_unit_float(t: Token, min: *const f64, max: *const f64, unit: *mut u32, out: *mut f64) -> i16 {
    match (get_unit_float(t, unit, out), read_in(min), read_in(max)) {
        (NO_ERR, Some(min), Some(max)) => pinned(t, out, min, max, |n| n),
        (NO_ERR, _, _) => PARAM_ERR,
        (error, _, _) => error,
    }
}

fn str255(bytes: &[u8]) -> Str255 {
    let mut text = [0u8; 256];
    let len = bytes.len().min(255);
    text[0] = len as u8;
    text[1..=len].copy_from_slice(&bytes[..len]);
    text
}

#[repr(C)]
pub struct Parameters {
    version: i16,
    play_info: i16,
    record_info: i16,
    descriptor: Handle,
    write: *const WriteProcs,
    read: *const ReadProcs,
}

impl Parameters {
    pub fn new(play: Play, descriptor: Option<&Descriptor>) -> Parameters {
        Parameters {
            version: VERSION,
            play_info: play.info(),
            record_info: RECORD_OPTIONAL,
            descriptor: descriptor.map_or(std::ptr::null_mut(), Descriptor::to_handle),
            write: &WRITE,
            read: &READ,
        }
    }

    pub fn descriptor(&self) -> Option<Descriptor> {
        Descriptor::from_handle(self.descriptor)
    }
}

impl Drop for Parameters {
    fn drop(&mut self) {
        record::dispose_handle(self.descriptor);
    }
}

struct Reader {
    items: Vec<(Key, Value)>,
    next: usize,
    current: Option<Value>,
    wanted: Vec<Key>,
}

thread_local! {
    static WRITERS: RefCell<BTreeMap<usize, Descriptor>> = const { RefCell::new(BTreeMap::new()) };
    static READERS: RefCell<BTreeMap<usize, Reader>> = const { RefCell::new(BTreeMap::new()) };
}

fn token<T>(map: &BTreeMap<usize, T>) -> usize {
    map.last_key_value().map_or(1, |(last, _)| last + 1)
}

fn read_in<T: Copy>(value: *const T) -> Option<T> {
    unsafe { value.as_ref() }.copied()
}

fn pascal(text: &Str255) -> &[u8] {
    &text[1..=usize::from(text[0])]
}

extern "C" fn open_write() -> Token {
    WRITERS.with_borrow_mut(|writers| {
        let id = token(writers);
        writers.insert(id, Descriptor::default());
        std::ptr::without_provenance_mut(id)
    })
}

extern "C" fn close_write(token: Token, out: *mut Handle) -> i16 {
    let Some(descriptor) = WRITERS.with_borrow_mut(|writers| writers.remove(&(token as usize))) else { return PARAM_ERR };
    if !out.is_null() {
        unsafe { out.write(descriptor.to_handle()) };
    }
    NO_ERR
}

fn put(token: Token, key: u32, value: Value) -> i16 {
    WRITERS.with_borrow_mut(|writers| match writers.get_mut(&(token as usize)) {
        Some(descriptor) => {
            descriptor.put(key.to_be_bytes(), value);
            NO_ERR
        }
        None => PARAM_ERR,
    })
}

extern "C" fn put_object(token: Token, key: u32, class: u32, handle: Handle) -> i16 {
    match Descriptor::from_handle(handle) {
        Some(descriptor) => put(token, key, Value::Object { class: class.to_be_bytes(), descriptor }),
        None => PARAM_ERR,
    }
}

extern "C" fn open_read(handle: Handle, keys: *const u32) -> Token {
    let Some(descriptor) = Descriptor::from_handle(handle) else { return std::ptr::null_mut() };
    let mut wanted = Vec::new();
    if !keys.is_null() {
        for at in 0.. {
            let key = unsafe { keys.add(at).read() };
            if key == 0 {
                break;
            }
            wanted.push(key.to_be_bytes());
        }
    }
    READERS.with_borrow_mut(|readers| {
        let id = token(readers);
        readers.insert(id, Reader { items: descriptor.0, next: 0, current: None, wanted });
        std::ptr::without_provenance_mut(id)
    })
}

extern "C" fn close_read(token: Token) -> i16 {
    match READERS.with_borrow_mut(|readers| readers.remove(&(token as usize))) {
        Some(reader) if reader.wanted.iter().all(|key| reader.items.iter().any(|(k, _)| k == key)) => NO_ERR,
        Some(_) => MISSING_PARAMETER,
        None => PARAM_ERR,
    }
}

extern "C" fn next_key(token: Token, key: *mut u32, kind: *mut u32, flags: *mut i32) -> u8 {
    READERS.with_borrow_mut(|readers| {
        let Some(reader) = readers.get_mut(&(token as usize)) else { return 0 };
        let Some((k, value)) = reader.items.get(reader.next).cloned() else {
            reader.current = None;
            return 0;
        };
        reader.next += 1;
        unsafe {
            if !key.is_null() {
                key.write(u32::from_be_bytes(k));
            }
            if !kind.is_null() {
                kind.write(u32::from_be_bytes(value.kind()));
            }
            if !flags.is_null() {
                flags.write(0);
            }
        }
        reader.current = Some(value);
        1
    })
}

fn get<T>(token: Token, out: *mut T, read: impl FnOnce(&Value) -> Option<T>) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    let value = READERS.with_borrow(|readers| readers.get(&(token as usize)).map(|reader| reader.current.clone()));
    match value {
        Some(Some(value)) => match read(&value) {
            Some(result) => {
                unsafe { out.write(result) };
                NO_ERR
            }
            None => WRONG_TYPE,
        },
        _ => PARAM_ERR,
    }
}

fn pinned<T>(token: Token, out: *mut T, min: f64, max: f64, convert: impl Fn(f64) -> T) -> i16 {
    let mut value = 0.0;
    let found = get(token, &mut value, Value::number);
    if found != NO_ERR || out.is_null() {
        return if found == NO_ERR { PARAM_ERR } else { found };
    }
    let clamped = value.clamp(min.min(max), max.max(min));
    unsafe { out.write(convert(clamped)) };
    if clamped == value { NO_ERR } else { COERCED }
}
