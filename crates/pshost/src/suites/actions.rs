use crate::record::{self, Handle, NO_ERR};
use crate::suites::descriptor::{Descriptor, Key, Reference, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};

type Token = *mut c_void;
type Zstring = *mut c_void;
type Bookmark = *const c_void;

const PARAM_ERR: i16 = -50;
const WRONG_TYPE: i16 = -1703;
const MISSING: i16 = -1715;
const BAD_INDEX: i16 = -1719;
const UNIMPLEMENTED: i16 = -1708;
const NO_CLASS: Key = [0; 4];
const FORM_CLASS: Key = *b"Clss";
const FORM_ENUMERATED: Key = *b"Enmr";
const FORM_IDENTIFIER: Key = *b"Idnt";
const FORM_INDEX: Key = *b"indx";
const FORM_NAME: Key = *b"name";
const FORM_OFFSET: Key = *b"rele";
const FORM_PROPERTY: Key = *b"prop";

enum Object {
    Descriptor { class: Key, descriptor: Descriptor },
    Reference(Vec<Reference>),
    List(Vec<Value>),
}

thread_local! {
    static OBJECTS: RefCell<BTreeMap<usize, Object>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT: Cell<usize> = const { Cell::new(1) };
}

fn adopt(object: Object) -> Token {
    let id = NEXT.replace(NEXT.get() + 1);
    OBJECTS.with_borrow_mut(|all| all.insert(id, object));
    std::ptr::without_provenance_mut(id)
}

fn with_object<R>(token: Token, fallback: R, call: impl FnOnce(&mut Object) -> R) -> R {
    OBJECTS.with_borrow_mut(|all| all.get_mut(&(token as usize)).map_or(fallback, call))
}

fn descriptor_of(token: Token) -> Option<(Key, Descriptor)> {
    with_object(token, None, |object| match object {
        Object::Descriptor { class, descriptor } => Some((*class, descriptor.clone())),
        _ => None,
    })
}

fn reference_of(token: Token) -> Option<Vec<Reference>> {
    with_object(token, None, |object| match object {
        Object::Reference(chain) => Some(chain.clone()),
        _ => None,
    })
}

fn list_of(token: Token) -> Option<Vec<Value>> {
    with_object(token, None, |object| match object {
        Object::List(items) => Some(items.clone()),
        _ => None,
    })
}

fn key(id: u32) -> Key {
    id.to_be_bytes()
}

fn id(key: Key) -> u32 {
    u32::from_be_bytes(key)
}

fn give<T>(out: *mut T, value: T) -> i16 {
    match unsafe { out.as_mut() } {
        Some(out) => {
            *out = value;
            NO_ERR
        }
        None => PARAM_ERR,
    }
}

fn answer<T>(out: *mut T, value: Result<T, i16>) -> i16 {
    match value {
        Ok(value) => give(out, value),
        Err(error) => error,
    }
}

fn c_text(text: *const c_char) -> Result<Vec<u8>, i16> {
    if text.is_null() { Err(PARAM_ERR) } else { Ok(unsafe { CStr::from_ptr(text) }.to_bytes().to_vec()) }
}

fn copy_text(bytes: &[u8], out: *mut c_char, max: u32) -> i16 {
    let Ok(max) = usize::try_from(max) else { return PARAM_ERR };
    if out.is_null() || max == 0 {
        return PARAM_ERR;
    }
    let len = bytes.len().min(max - 1);
    let out = unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>(), len + 1) };
    out[..len].copy_from_slice(&bytes[..len]);
    out[len] = 0;
    NO_ERR
}

fn bytes_at(data: *const c_void, len: usize) -> Result<Vec<u8>, i16> {
    match (data.is_null(), len) {
        (_, 0) => Ok(Vec::new()),
        (true, _) => Err(PARAM_ERR),
        (false, _) => Ok(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len) }.to_vec()),
    }
}

#[derive(Clone, Copy)]
enum Slot {
    Key(Token, u32),
    Index(Token, u32),
}

impl Slot {
    fn value(self) -> Result<Value, i16> {
        match self {
            Self::Key(token, wanted) => {
                let (_, descriptor) = descriptor_of(token).ok_or(PARAM_ERR)?;
                descriptor.get(key(wanted)).cloned().ok_or(MISSING)
            }
            Self::Index(token, index) => {
                let items = list_of(token).ok_or(PARAM_ERR)?;
                items.get(index as usize).cloned().ok_or(BAD_INDEX)
            }
        }
    }

    fn read<T>(self, out: *mut T, pick: impl FnOnce(Value) -> Option<T>) -> i16 {
        if out.is_null() {
            return PARAM_ERR;
        }
        answer(out, self.value().and_then(|value| pick(value).ok_or(WRONG_TYPE)))
    }
}

#[derive(Clone, Copy)]
enum Target {
    Key(Token, u32),
    Append(Token),
}

impl Target {
    fn put(self, value: Result<Value, i16>) -> i16 {
        let value = match value {
            Ok(value) => value,
            Err(error) => return error,
        };
        match self {
            Self::Key(token, at) => with_object(token, PARAM_ERR, |object| match object {
                Object::Descriptor { descriptor, .. } => {
                    descriptor.put(key(at), value);
                    NO_ERR
                }
                _ => PARAM_ERR,
            }),
            Self::Append(token) => with_object(token, PARAM_ERR, |object| match object {
                Object::List(items) => {
                    items.push(value);
                    NO_ERR
                }
                _ => PARAM_ERR,
            }),
        }
    }
}

fn integer(value: Value) -> Option<i32> {
    match value {
        Value::Integer(v) => Some(v),
        Value::Count(v) => i32::try_from(v).ok(),
        Value::LargeInteger(v) => i32::try_from(v).ok(),
        _ => None,
    }
}

fn float(value: Value) -> Option<f64> {
    match value {
        Value::Float(v) => Some(v),
        Value::Integer(v) => Some(v.into()),
        _ => None,
    }
}

fn unit_float(value: Value) -> Option<(Key, f64)> {
    match value {
        Value::UnitFloat { unit, value } => Some((unit, value)),
        _ => None,
    }
}

fn text(value: Value) -> Option<Vec<u8>> {
    match value {
        Value::Text(bytes) => Some(bytes),
        _ => None,
    }
}

fn boolean(value: Value) -> Option<u8> {
    match value {
        Value::Boolean(v) => Some(u8::from(v)),
        _ => None,
    }
}

fn object(value: Value) -> Option<(Key, Descriptor)> {
    match value {
        Value::Object { class, descriptor } => Some((class, descriptor)),
        _ => None,
    }
}

fn global_object(value: Value) -> Option<(Key, Descriptor)> {
    match value {
        Value::GlobalObject { class, descriptor } => Some((class, descriptor)),
        _ => None,
    }
}

fn enumerated(value: Value) -> Option<(Key, Key)> {
    match value {
        Value::Enumerated { kind, value } => Some((kind, value)),
        _ => None,
    }
}

fn class(value: Value) -> Option<Key> {
    match value {
        Value::Class(class) => Some(class),
        _ => None,
    }
}

fn global_class(value: Value) -> Option<Key> {
    match value {
        Value::GlobalClass(class) => Some(class),
        _ => None,
    }
}

fn data(value: Value) -> Option<Vec<u8>> {
    match value {
        Value::Data(bytes) => Some(bytes),
        _ => None,
    }
}

fn large_integer(value: Value) -> Option<i64> {
    match value {
        Value::LargeInteger(v) => Some(v),
        Value::Integer(v) => Some(v.into()),
        Value::Count(v) => Some(v.into()),
        _ => None,
    }
}

fn two<A, B>(slot: Slot, first: *mut A, second: *mut B, pick: impl FnOnce(Value) -> Option<(A, B)>) -> i16 {
    if first.is_null() || second.is_null() {
        return PARAM_ERR;
    }
    match slot.value().and_then(|value| pick(value).ok_or(WRONG_TYPE)) {
        Ok((a, b)) => {
            give(first, a);
            give(second, b)
        }
        Err(error) => error,
    }
}

fn get_unit_float_at(slot: Slot, unit: *mut u32, value: *mut f64) -> i16 {
    two(slot, unit, value, |v| unit_float(v).map(|(unit, value)| (id(unit), value)))
}

fn get_string_length_at(slot: Slot, out: *mut u32) -> i16 {
    slot.read(out, |v| text(v).map(|bytes| bytes.len() as u32))
}

fn get_string_at(slot: Slot, out: *mut c_char, max: u32) -> i16 {
    match slot.value().and_then(|v| text(v).ok_or(WRONG_TYPE)) {
        Ok(bytes) => copy_text(&bytes, out, max),
        Err(error) => error,
    }
}

fn get_list_at(slot: Slot, out: *mut Token) -> i16 {
    slot.read(out, |v| match v {
        Value::List(items) => Some(adopt(Object::List(items))),
        _ => None,
    })
}

fn get_object_at(slot: Slot, kind: *mut u32, out: *mut Token, pick: fn(Value) -> Option<(Key, Descriptor)>) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    match slot.value().and_then(|v| pick(v).ok_or(WRONG_TYPE)) {
        Ok((class, descriptor)) => {
            if !kind.is_null() {
                give(kind, id(class));
            }
            give(out, adopt(Object::Descriptor { class, descriptor }))
        }
        Err(error) => error,
    }
}

fn get_reference_at(slot: Slot, out: *mut Token) -> i16 {
    slot.read(out, |v| match v {
        Value::Reference(chain) => Some(adopt(Object::Reference(chain))),
        _ => None,
    })
}

fn get_alias_at(slot: Slot, out: *mut Handle) -> i16 {
    slot.read(out, |v| match v {
        Value::Alias(bytes) => Some(record::new_handle_with(bytes)),
        _ => None,
    })
}

fn copy_integers(items: Vec<Value>, count: u32, out: *mut i32) -> i16 {
    let Ok(wanted) = usize::try_from(count) else { return PARAM_ERR };
    if items.len() < wanted {
        return BAD_INDEX;
    }
    let Some(values) = items.into_iter().take(wanted).map(integer).collect::<Option<Vec<i32>>>() else { return WRONG_TYPE };
    match (wanted, out.is_null()) {
        (0, _) => NO_ERR,
        (_, true) => PARAM_ERR,
        (_, false) => {
            unsafe { std::slice::from_raw_parts_mut(out, wanted) }.copy_from_slice(&values);
            NO_ERR
        }
    }
}

fn get_data_length_at(slot: Slot, out: *mut i32) -> i16 {
    slot.read(out, |v| data(v).and_then(|bytes| i32::try_from(bytes.len()).ok()))
}

fn get_data_at(slot: Slot, out: *mut c_void) -> i16 {
    match slot.value().and_then(|v| data(v).ok_or(WRONG_TYPE)) {
        Ok(bytes) if bytes.is_empty() => NO_ERR,
        Ok(_) if out.is_null() => PARAM_ERR,
        Ok(bytes) => {
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast::<u8>(), bytes.len()) };
            NO_ERR
        }
        Err(error) => error,
    }
}

fn integers(count: u32, values: *const i32) -> Result<Value, i16> {
    let count = usize::try_from(count).map_err(|_| PARAM_ERR)?;
    match (count, values.is_null()) {
        (0, _) => Ok(Value::List(Vec::new())),
        (_, true) => Err(PARAM_ERR),
        (_, false) => Ok(Value::List(unsafe { std::slice::from_raw_parts(values, count) }.iter().map(|v| Value::Integer(*v)).collect())),
    }
}

fn data_value(len: i32, value: *const c_void) -> Result<Value, i16> {
    let len = usize::try_from(len).map_err(|_| PARAM_ERR)?;
    bytes_at(value, len).map(Value::Data)
}

fn list_value(list: Token) -> Result<Value, i16> {
    list_of(list).map(Value::List).ok_or(PARAM_ERR)
}

fn object_value(kind: u32, descriptor: Token) -> Result<Value, i16> {
    descriptor_of(descriptor).map(|(_, descriptor)| Value::Object { class: key(kind), descriptor }).ok_or(PARAM_ERR)
}

fn global_object_value(kind: u32, descriptor: Token) -> Result<Value, i16> {
    descriptor_of(descriptor).map(|(_, descriptor)| Value::GlobalObject { class: key(kind), descriptor }).ok_or(PARAM_ERR)
}

fn reference_value(reference: Token) -> Result<Value, i16> {
    reference_of(reference).map(Value::Reference).ok_or(PARAM_ERR)
}

fn alias_value(handle: Handle) -> Result<Value, i16> {
    record::handle_bytes(handle).map(Value::Alias).ok_or(PARAM_ERR)
}

fn string_value(text: *const c_char) -> Result<Value, i16> {
    c_text(text).map(Value::Text)
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> Bookmark;
    fn CFDataGetLength(data: Bookmark) -> isize;
    fn CFDataGetBytePtr(data: Bookmark) -> *const u8;
}

fn bookmark_value(bookmark: Bookmark) -> Result<Value, i16> {
    if bookmark.is_null() {
        return Err(PARAM_ERR);
    }
    let len = usize::try_from(unsafe { CFDataGetLength(bookmark) }).map_err(|_| PARAM_ERR)?;
    bytes_at(unsafe { CFDataGetBytePtr(bookmark) }.cast(), len).map(Value::Bookmark)
}

fn get_bookmark_at(slot: Slot, out: *mut Bookmark) -> i16 {
    slot.read(out, |v| match v {
        Value::Bookmark(bytes) => {
            Some(unsafe { CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize) }).filter(|data| !data.is_null())
        }
        _ => None,
    })
}

#[repr(C)]
struct DescriptorSuite {
    make: extern "C" fn(*mut Token) -> i16,
    free: extern "C" fn(Token) -> i16,
    get_type: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_key: extern "C" fn(Token, u32, *mut u32) -> i16,
    has_key: extern "C" fn(Token, u32, *mut u8) -> i16,
    get_count: extern "C" fn(Token, *mut u32) -> i16,
    is_equal: extern "C" fn(Token, Token, *mut u8) -> i16,
    erase: extern "C" fn(Token, u32) -> i16,
    clear: extern "C" fn(Token) -> i16,
    put_integer: extern "C" fn(Token, u32, i32) -> i16,
    put_float: extern "C" fn(Token, u32, f64) -> i16,
    put_unit_float: extern "C" fn(Token, u32, u32, f64) -> i16,
    put_string: extern "C" fn(Token, u32, *const c_char) -> i16,
    put_boolean: extern "C" fn(Token, u32, u8) -> i16,
    put_list: extern "C" fn(Token, u32, Token) -> i16,
    put_object: extern "C" fn(Token, u32, u32, Token) -> i16,
    put_global_object: extern "C" fn(Token, u32, u32, Token) -> i16,
    put_enumerated: extern "C" fn(Token, u32, u32, u32) -> i16,
    put_reference: extern "C" fn(Token, u32, Token) -> i16,
    put_class: extern "C" fn(Token, u32, u32) -> i16,
    put_global_class: extern "C" fn(Token, u32, u32) -> i16,
    put_alias: extern "C" fn(Token, u32, Handle) -> i16,
    get_integer: extern "C" fn(Token, u32, *mut i32) -> i16,
    get_float: extern "C" fn(Token, u32, *mut f64) -> i16,
    get_unit_float: extern "C" fn(Token, u32, *mut u32, *mut f64) -> i16,
    get_string_length: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_string: extern "C" fn(Token, u32, *mut c_char, u32) -> i16,
    get_boolean: extern "C" fn(Token, u32, *mut u8) -> i16,
    get_list: extern "C" fn(Token, u32, *mut Token) -> i16,
    get_object: extern "C" fn(Token, u32, *mut u32, *mut Token) -> i16,
    get_global_object: extern "C" fn(Token, u32, *mut u32, *mut Token) -> i16,
    get_enumerated: extern "C" fn(Token, u32, *mut u32, *mut u32) -> i16,
    get_reference: extern "C" fn(Token, u32, *mut Token) -> i16,
    get_class: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_global_class: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_alias: extern "C" fn(Token, u32, *mut Handle) -> i16,
    has_keys: extern "C" fn(Token, *const u32, *mut u8) -> i16,
    put_integers: extern "C" fn(Token, u32, u32, *const i32) -> i16,
    get_integers: extern "C" fn(Token, u32, u32, *mut i32) -> i16,
    as_handle: extern "C" fn(Token, *mut Handle) -> i16,
    handle_to_descriptor: extern "C" fn(Handle, *mut Token) -> i16,
    put_zstring: extern "C" fn(Token, u32, Zstring) -> i16,
    get_zstring: extern "C" fn(Token, u32, *mut Zstring) -> i16,
    put_data: extern "C" fn(Token, u32, i32, *const c_void) -> i16,
    get_data_length: extern "C" fn(Token, u32, *mut i32) -> i16,
    get_data: extern "C" fn(Token, u32, *mut c_void) -> i16,
    put_integer64: extern "C" fn(Token, u32, i64) -> i16,
    get_integer64: extern "C" fn(Token, u32, *mut i64) -> i16,
    make_with_class: extern "C" fn(u32, *mut Token) -> i16,
    get_descriptor_class: extern "C" fn(Token, *mut u32) -> i16,
    copy: extern "C" fn(Token, *mut Token) -> i16,
    put_bookmark: extern "C" fn(Token, u32, Bookmark) -> i16,
    get_bookmark: extern "C" fn(Token, u32, *mut Bookmark) -> i16,
}

static DESCRIPTORS: DescriptorSuite = DescriptorSuite {
    make: d_make,
    free: free_object,
    get_type: d_get_type,
    get_key: d_get_key,
    has_key: d_has_key,
    get_count: d_get_count,
    is_equal: d_is_equal,
    erase: d_erase,
    clear: d_clear,
    put_integer: d_put_integer,
    put_float: d_put_float,
    put_unit_float: d_put_unit_float,
    put_string: d_put_string,
    put_boolean: d_put_boolean,
    put_list: d_put_list,
    put_object: d_put_object,
    put_global_object: d_put_global_object,
    put_enumerated: d_put_enumerated,
    put_reference: d_put_reference,
    put_class: d_put_class,
    put_global_class: d_put_global_class,
    put_alias: d_put_alias,
    get_integer: d_get_integer,
    get_float: d_get_float,
    get_unit_float: d_get_unit_float,
    get_string_length: d_get_string_length,
    get_string: d_get_string,
    get_boolean: d_get_boolean,
    get_list: d_get_list,
    get_object: d_get_object,
    get_global_object: d_get_global_object,
    get_enumerated: d_get_enumerated,
    get_reference: d_get_reference,
    get_class: d_get_class,
    get_global_class: d_get_global_class,
    get_alias: d_get_alias,
    has_keys: d_has_keys,
    put_integers: d_put_integers,
    get_integers: d_get_integers,
    as_handle: d_as_handle,
    handle_to_descriptor: d_handle_to_descriptor,
    put_zstring: d_put_zstring,
    get_zstring: d_get_zstring,
    put_data: d_put_data,
    get_data_length: d_get_data_length,
    get_data: d_get_data,
    put_integer64: d_put_integer64,
    get_integer64: d_get_integer64,
    make_with_class: d_make_with_class,
    get_descriptor_class: d_get_descriptor_class,
    copy: d_copy,
    put_bookmark: d_put_bookmark,
    get_bookmark: d_get_bookmark,
};

pub fn descriptor_suite() -> *const c_void {
    (&raw const DESCRIPTORS).cast()
}

extern "C" fn free_object(token: Token) -> i16 {
    match OBJECTS.with_borrow_mut(|all| all.remove(&(token as usize))) {
        Some(_) => NO_ERR,
        None => PARAM_ERR,
    }
}

extern "C" fn d_make(out: *mut Token) -> i16 {
    d_make_with_class(0, out)
}

extern "C" fn d_make_with_class(class: u32, out: *mut Token) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    give(out, adopt(Object::Descriptor { class: key(class), descriptor: Descriptor::default() }))
}

extern "C" fn d_get_type(d: Token, k: u32, out: *mut u32) -> i16 {
    Slot::Key(d, k).read(out, |v| Some(id(v.kind())))
}

extern "C" fn d_get_key(d: Token, index: u32, out: *mut u32) -> i16 {
    let found = descriptor_of(d).ok_or(PARAM_ERR).and_then(|(_, descriptor)| descriptor.0.get(index as usize).map(|(k, _)| id(*k)).ok_or(BAD_INDEX));
    answer(out, found)
}

extern "C" fn d_has_key(d: Token, k: u32, out: *mut u8) -> i16 {
    answer(out, descriptor_of(d).map(|(_, descriptor)| u8::from(descriptor.get(key(k)).is_some())).ok_or(PARAM_ERR))
}

extern "C" fn d_get_count(d: Token, out: *mut u32) -> i16 {
    answer(out, descriptor_of(d).map(|(_, descriptor)| descriptor.0.len() as u32).ok_or(PARAM_ERR))
}

extern "C" fn d_is_equal(d: Token, other: Token, out: *mut u8) -> i16 {
    match (descriptor_of(d), descriptor_of(other)) {
        (Some(left), Some(right)) => give(out, u8::from(left == right)),
        _ => PARAM_ERR,
    }
}

extern "C" fn d_erase(d: Token, k: u32) -> i16 {
    with_object(d, PARAM_ERR, |object| match object {
        Object::Descriptor { descriptor, .. } => {
            descriptor.erase(key(k));
            NO_ERR
        }
        _ => PARAM_ERR,
    })
}

extern "C" fn d_clear(d: Token) -> i16 {
    with_object(d, PARAM_ERR, |object| match object {
        Object::Descriptor { descriptor, .. } => {
            descriptor.0.clear();
            NO_ERR
        }
        _ => PARAM_ERR,
    })
}

extern "C" fn d_put_integer(d: Token, k: u32, v: i32) -> i16 {
    Target::Key(d, k).put(Ok(Value::Integer(v)))
}

extern "C" fn d_put_float(d: Token, k: u32, v: f64) -> i16 {
    Target::Key(d, k).put(Ok(Value::Float(v)))
}

extern "C" fn d_put_unit_float(d: Token, k: u32, unit: u32, v: f64) -> i16 {
    Target::Key(d, k).put(Ok(Value::UnitFloat { unit: key(unit), value: v }))
}

extern "C" fn d_put_string(d: Token, k: u32, v: *const c_char) -> i16 {
    Target::Key(d, k).put(string_value(v))
}

extern "C" fn d_put_boolean(d: Token, k: u32, v: u8) -> i16 {
    Target::Key(d, k).put(Ok(Value::Boolean(v != 0)))
}

extern "C" fn d_put_list(d: Token, k: u32, list: Token) -> i16 {
    Target::Key(d, k).put(list_value(list))
}

extern "C" fn d_put_object(d: Token, k: u32, kind: u32, v: Token) -> i16 {
    Target::Key(d, k).put(object_value(kind, v))
}

extern "C" fn d_put_global_object(d: Token, k: u32, kind: u32, v: Token) -> i16 {
    Target::Key(d, k).put(global_object_value(kind, v))
}

extern "C" fn d_put_enumerated(d: Token, k: u32, kind: u32, v: u32) -> i16 {
    Target::Key(d, k).put(Ok(Value::Enumerated { kind: key(kind), value: key(v) }))
}

extern "C" fn d_put_reference(d: Token, k: u32, v: Token) -> i16 {
    Target::Key(d, k).put(reference_value(v))
}

extern "C" fn d_put_class(d: Token, k: u32, v: u32) -> i16 {
    Target::Key(d, k).put(Ok(Value::Class(key(v))))
}

extern "C" fn d_put_global_class(d: Token, k: u32, v: u32) -> i16 {
    Target::Key(d, k).put(Ok(Value::GlobalClass(key(v))))
}

extern "C" fn d_put_alias(d: Token, k: u32, v: Handle) -> i16 {
    Target::Key(d, k).put(alias_value(v))
}

extern "C" fn d_get_integer(d: Token, k: u32, out: *mut i32) -> i16 {
    Slot::Key(d, k).read(out, integer)
}

extern "C" fn d_get_float(d: Token, k: u32, out: *mut f64) -> i16 {
    Slot::Key(d, k).read(out, float)
}

extern "C" fn d_get_unit_float(d: Token, k: u32, unit: *mut u32, out: *mut f64) -> i16 {
    get_unit_float_at(Slot::Key(d, k), unit, out)
}

extern "C" fn d_get_string_length(d: Token, k: u32, out: *mut u32) -> i16 {
    get_string_length_at(Slot::Key(d, k), out)
}

extern "C" fn d_get_string(d: Token, k: u32, out: *mut c_char, max: u32) -> i16 {
    get_string_at(Slot::Key(d, k), out, max)
}

extern "C" fn d_get_boolean(d: Token, k: u32, out: *mut u8) -> i16 {
    Slot::Key(d, k).read(out, boolean)
}

extern "C" fn d_get_list(d: Token, k: u32, out: *mut Token) -> i16 {
    get_list_at(Slot::Key(d, k), out)
}

extern "C" fn d_get_object(d: Token, k: u32, kind: *mut u32, out: *mut Token) -> i16 {
    get_object_at(Slot::Key(d, k), kind, out, object)
}

extern "C" fn d_get_global_object(d: Token, k: u32, kind: *mut u32, out: *mut Token) -> i16 {
    get_object_at(Slot::Key(d, k), kind, out, global_object)
}

extern "C" fn d_get_enumerated(d: Token, k: u32, kind: *mut u32, out: *mut u32) -> i16 {
    two(Slot::Key(d, k), kind, out, |v| enumerated(v).map(|(kind, value)| (id(kind), id(value))))
}

extern "C" fn d_get_reference(d: Token, k: u32, out: *mut Token) -> i16 {
    get_reference_at(Slot::Key(d, k), out)
}

extern "C" fn d_get_class(d: Token, k: u32, out: *mut u32) -> i16 {
    Slot::Key(d, k).read(out, |v| class(v).map(id))
}

extern "C" fn d_get_global_class(d: Token, k: u32, out: *mut u32) -> i16 {
    Slot::Key(d, k).read(out, |v| global_class(v).map(id))
}

extern "C" fn d_get_alias(d: Token, k: u32, out: *mut Handle) -> i16 {
    get_alias_at(Slot::Key(d, k), out)
}

extern "C" fn d_has_keys(d: Token, keys: *const u32, out: *mut u8) -> i16 {
    let Some((_, descriptor)) = descriptor_of(d) else { return PARAM_ERR };
    let mut all = true;
    if !keys.is_null() {
        for at in 0.. {
            let wanted = unsafe { keys.add(at).read() };
            if wanted == 0 {
                break;
            }
            all &= descriptor.get(key(wanted)).is_some();
        }
    }
    give(out, u8::from(all))
}

extern "C" fn d_put_integers(d: Token, k: u32, count: u32, values: *const i32) -> i16 {
    Target::Key(d, k).put(integers(count, values))
}

extern "C" fn d_get_integers(d: Token, k: u32, count: u32, out: *mut i32) -> i16 {
    match Slot::Key(d, k).value() {
        Ok(Value::List(items)) => copy_integers(items, count, out),
        Ok(_) => WRONG_TYPE,
        Err(error) => error,
    }
}

extern "C" fn d_as_handle(d: Token, out: *mut Handle) -> i16 {
    match descriptor_of(d) {
        Some((_, descriptor)) => give(out, descriptor.to_handle()),
        None => PARAM_ERR,
    }
}

extern "C" fn d_handle_to_descriptor(handle: Handle, out: *mut Token) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    match Descriptor::from_handle(handle) {
        Some(descriptor) => give(out, adopt(Object::Descriptor { class: NO_CLASS, descriptor })),
        None => PARAM_ERR,
    }
}

extern "C" fn d_put_zstring(_d: Token, _k: u32, _v: Zstring) -> i16 {
    UNIMPLEMENTED
}

extern "C" fn d_get_zstring(_d: Token, _k: u32, _out: *mut Zstring) -> i16 {
    UNIMPLEMENTED
}

extern "C" fn d_put_data(d: Token, k: u32, len: i32, v: *const c_void) -> i16 {
    Target::Key(d, k).put(data_value(len, v))
}

extern "C" fn d_get_data_length(d: Token, k: u32, out: *mut i32) -> i16 {
    get_data_length_at(Slot::Key(d, k), out)
}

extern "C" fn d_get_data(d: Token, k: u32, out: *mut c_void) -> i16 {
    get_data_at(Slot::Key(d, k), out)
}

extern "C" fn d_put_integer64(d: Token, k: u32, v: i64) -> i16 {
    Target::Key(d, k).put(Ok(Value::LargeInteger(v)))
}

extern "C" fn d_get_integer64(d: Token, k: u32, out: *mut i64) -> i16 {
    Slot::Key(d, k).read(out, large_integer)
}

extern "C" fn d_get_descriptor_class(d: Token, out: *mut u32) -> i16 {
    answer(out, descriptor_of(d).map(|(class, _)| id(class)).ok_or(PARAM_ERR))
}

extern "C" fn d_copy(d: Token, out: *mut Token) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    match descriptor_of(d) {
        Some((class, descriptor)) => give(out, adopt(Object::Descriptor { class, descriptor })),
        None => PARAM_ERR,
    }
}

extern "C" fn d_put_bookmark(d: Token, k: u32, v: Bookmark) -> i16 {
    Target::Key(d, k).put(bookmark_value(v))
}

extern "C" fn d_get_bookmark(d: Token, k: u32, out: *mut Bookmark) -> i16 {
    get_bookmark_at(Slot::Key(d, k), out)
}

#[repr(C)]
struct ReferenceSuite {
    make: extern "C" fn(*mut Token) -> i16,
    free: extern "C" fn(Token) -> i16,
    get_form: extern "C" fn(Token, *mut u32) -> i16,
    get_desired_class: extern "C" fn(Token, *mut u32) -> i16,
    put_name: extern "C" fn(Token, u32, *const c_char) -> i16,
    put_index: extern "C" fn(Token, u32, u32) -> i16,
    put_identifier: extern "C" fn(Token, u32, u32) -> i16,
    put_offset: extern "C" fn(Token, u32, i32) -> i16,
    put_enumerated: extern "C" fn(Token, u32, u32, u32) -> i16,
    put_property: extern "C" fn(Token, u32, u32) -> i16,
    put_class: extern "C" fn(Token, u32) -> i16,
    get_name_length: extern "C" fn(Token, *mut u32) -> i16,
    get_name: extern "C" fn(Token, *mut c_char, u32) -> i16,
    get_index: extern "C" fn(Token, *mut u32) -> i16,
    get_identifier: extern "C" fn(Token, *mut u32) -> i16,
    get_offset: extern "C" fn(Token, *mut i32) -> i16,
    get_enumerated: extern "C" fn(Token, *mut u32, *mut u32) -> i16,
    get_property: extern "C" fn(Token, *mut u32) -> i16,
    get_container: extern "C" fn(Token, *mut Token) -> i16,
    put_name_zstring: extern "C" fn(Token, u32, Zstring) -> i16,
    get_name_zstring: extern "C" fn(Token, *mut Zstring) -> i16,
}

static REFERENCES: ReferenceSuite = ReferenceSuite {
    make: r_make,
    free: free_object,
    get_form: r_get_form,
    get_desired_class: r_get_desired_class,
    put_name: r_put_name,
    put_index: r_put_index,
    put_identifier: r_put_identifier,
    put_offset: r_put_offset,
    put_enumerated: r_put_enumerated,
    put_property: r_put_property,
    put_class: r_put_class,
    get_name_length: r_get_name_length,
    get_name: r_get_name,
    get_index: r_get_index,
    get_identifier: r_get_identifier,
    get_offset: r_get_offset,
    get_enumerated: r_get_enumerated,
    get_property: r_get_property,
    get_container: r_get_container,
    put_name_zstring: r_put_name_zstring,
    get_name_zstring: r_get_name_zstring,
};

pub fn reference_suite() -> *const c_void {
    (&raw const REFERENCES).cast()
}

fn element(class: u32, form: Key) -> Reference {
    Reference { class: key(class), form, name: Vec::new(), index: 0, kind: NO_CLASS, value: NO_CLASS }
}

fn push(r: Token, element: Result<Reference, i16>) -> i16 {
    let element = match element {
        Ok(element) => element,
        Err(error) => return error,
    };
    with_object(r, PARAM_ERR, |object| match object {
        Object::Reference(chain) => {
            chain.push(element);
            NO_ERR
        }
        _ => PARAM_ERR,
    })
}

fn first<T>(r: Token, out: *mut T, pick: impl FnOnce(&Reference) -> Option<T>) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    let found = reference_of(r).ok_or(PARAM_ERR).and_then(|chain| chain.first().cloned().ok_or(MISSING));
    answer(out, found.and_then(|element| pick(&element).ok_or(WRONG_TYPE)))
}

fn in_form(element: &Reference, form: Key) -> Option<&Reference> {
    (element.form == form).then_some(element)
}

extern "C" fn r_make(out: *mut Token) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    give(out, adopt(Object::Reference(Vec::new())))
}

extern "C" fn r_get_form(r: Token, out: *mut u32) -> i16 {
    first(r, out, |e| Some(id(e.form)))
}

extern "C" fn r_get_desired_class(r: Token, out: *mut u32) -> i16 {
    first(r, out, |e| Some(id(e.class)))
}

extern "C" fn r_put_name(r: Token, class: u32, name: *const c_char) -> i16 {
    push(r, c_text(name).map(|name| Reference { name, ..element(class, FORM_NAME) }))
}

extern "C" fn r_put_index(r: Token, class: u32, index: u32) -> i16 {
    push(r, Ok(Reference { index: index as i32, ..element(class, FORM_INDEX) }))
}

extern "C" fn r_put_identifier(r: Token, class: u32, identifier: u32) -> i16 {
    push(r, Ok(Reference { index: identifier as i32, ..element(class, FORM_IDENTIFIER) }))
}

extern "C" fn r_put_offset(r: Token, class: u32, offset: i32) -> i16 {
    push(r, Ok(Reference { index: offset, ..element(class, FORM_OFFSET) }))
}

extern "C" fn r_put_enumerated(r: Token, class: u32, kind: u32, value: u32) -> i16 {
    push(r, Ok(Reference { kind: key(kind), value: key(value), ..element(class, FORM_ENUMERATED) }))
}

extern "C" fn r_put_property(r: Token, class: u32, property: u32) -> i16 {
    push(r, Ok(Reference { value: key(property), ..element(class, FORM_PROPERTY) }))
}

extern "C" fn r_put_class(r: Token, class: u32) -> i16 {
    push(r, Ok(element(class, FORM_CLASS)))
}

extern "C" fn r_get_name_length(r: Token, out: *mut u32) -> i16 {
    first(r, out, |e| in_form(e, FORM_NAME).map(|e| e.name.len() as u32))
}

extern "C" fn r_get_name(r: Token, out: *mut c_char, max: u32) -> i16 {
    let found = reference_of(r).ok_or(PARAM_ERR).and_then(|chain| chain.first().cloned().ok_or(MISSING));
    match found.and_then(|e| if e.form == FORM_NAME { Ok(e.name) } else { Err(WRONG_TYPE) }) {
        Ok(name) => copy_text(&name, out, max),
        Err(error) => error,
    }
}

extern "C" fn r_get_index(r: Token, out: *mut u32) -> i16 {
    first(r, out, |e| in_form(e, FORM_INDEX).map(|e| e.index as u32))
}

extern "C" fn r_get_identifier(r: Token, out: *mut u32) -> i16 {
    first(r, out, |e| in_form(e, FORM_IDENTIFIER).map(|e| e.index as u32))
}

extern "C" fn r_get_offset(r: Token, out: *mut i32) -> i16 {
    first(r, out, |e| in_form(e, FORM_OFFSET).map(|e| e.index))
}

extern "C" fn r_get_enumerated(r: Token, kind: *mut u32, out: *mut u32) -> i16 {
    let mut found = (0, 0);
    match first(r, &raw mut found, |e| in_form(e, FORM_ENUMERATED).map(|e| (id(e.kind), id(e.value)))) {
        NO_ERR => match give(kind, found.0) {
            NO_ERR => give(out, found.1),
            error => error,
        },
        error => error,
    }
}

extern "C" fn r_get_property(r: Token, out: *mut u32) -> i16 {
    first(r, out, |e| in_form(e, FORM_PROPERTY).map(|e| id(e.value)))
}

extern "C" fn r_get_container(r: Token, out: *mut Token) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    match reference_of(r) {
        Some(chain) if !chain.is_empty() => give(out, adopt(Object::Reference(chain[1..].to_vec()))),
        Some(_) => MISSING,
        None => PARAM_ERR,
    }
}

extern "C" fn r_put_name_zstring(_r: Token, _class: u32, _name: Zstring) -> i16 {
    UNIMPLEMENTED
}

extern "C" fn r_get_name_zstring(_r: Token, _out: *mut Zstring) -> i16 {
    UNIMPLEMENTED
}

#[repr(C)]
struct ListSuite {
    make: extern "C" fn(*mut Token) -> i16,
    free: extern "C" fn(Token) -> i16,
    get_type: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_count: extern "C" fn(Token, *mut u32) -> i16,
    put_integer: extern "C" fn(Token, i32) -> i16,
    put_float: extern "C" fn(Token, f64) -> i16,
    put_unit_float: extern "C" fn(Token, u32, f64) -> i16,
    put_string: extern "C" fn(Token, *const c_char) -> i16,
    put_boolean: extern "C" fn(Token, u8) -> i16,
    put_list: extern "C" fn(Token, Token) -> i16,
    put_object: extern "C" fn(Token, u32, Token) -> i16,
    put_global_object: extern "C" fn(Token, u32, Token) -> i16,
    put_enumerated: extern "C" fn(Token, u32, u32) -> i16,
    put_reference: extern "C" fn(Token, Token) -> i16,
    put_class: extern "C" fn(Token, u32) -> i16,
    put_global_class: extern "C" fn(Token, u32) -> i16,
    put_alias: extern "C" fn(Token, Handle) -> i16,
    get_integer: extern "C" fn(Token, u32, *mut i32) -> i16,
    get_float: extern "C" fn(Token, u32, *mut f64) -> i16,
    get_unit_float: extern "C" fn(Token, u32, *mut u32, *mut f64) -> i16,
    get_string_length: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_string: extern "C" fn(Token, u32, *mut c_char, u32) -> i16,
    get_boolean: extern "C" fn(Token, u32, *mut u8) -> i16,
    get_list: extern "C" fn(Token, u32, *mut Token) -> i16,
    get_object: extern "C" fn(Token, u32, *mut u32, *mut Token) -> i16,
    get_global_object: extern "C" fn(Token, u32, *mut u32, *mut Token) -> i16,
    get_enumerated: extern "C" fn(Token, u32, *mut u32, *mut u32) -> i16,
    get_reference: extern "C" fn(Token, u32, *mut Token) -> i16,
    get_class: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_global_class: extern "C" fn(Token, u32, *mut u32) -> i16,
    get_alias: extern "C" fn(Token, u32, *mut Handle) -> i16,
    put_integers: extern "C" fn(Token, u32, *const i32) -> i16,
    get_integers: extern "C" fn(Token, u32, *mut i32) -> i16,
    put_data: extern "C" fn(Token, i32, *const c_void) -> i16,
    get_data_length: extern "C" fn(Token, u32, *mut i32) -> i16,
    get_data: extern "C" fn(Token, u32, *mut c_void) -> i16,
    put_zstring: extern "C" fn(Token, Zstring) -> i16,
    get_zstring: extern "C" fn(Token, u32, *mut Zstring) -> i16,
    put_integer64: extern "C" fn(Token, i64) -> i16,
    get_integer64: extern "C" fn(Token, u32, *mut i64) -> i16,
    put_bookmark: extern "C" fn(Token, Bookmark) -> i16,
    get_bookmark: extern "C" fn(Token, u32, *mut Bookmark) -> i16,
}

static LISTS: ListSuite = ListSuite {
    make: l_make,
    free: free_object,
    get_type: l_get_type,
    get_count: l_get_count,
    put_integer: l_put_integer,
    put_float: l_put_float,
    put_unit_float: l_put_unit_float,
    put_string: l_put_string,
    put_boolean: l_put_boolean,
    put_list: l_put_list,
    put_object: l_put_object,
    put_global_object: l_put_global_object,
    put_enumerated: l_put_enumerated,
    put_reference: l_put_reference,
    put_class: l_put_class,
    put_global_class: l_put_global_class,
    put_alias: l_put_alias,
    get_integer: l_get_integer,
    get_float: l_get_float,
    get_unit_float: l_get_unit_float,
    get_string_length: l_get_string_length,
    get_string: l_get_string,
    get_boolean: l_get_boolean,
    get_list: l_get_list,
    get_object: l_get_object,
    get_global_object: l_get_global_object,
    get_enumerated: l_get_enumerated,
    get_reference: l_get_reference,
    get_class: l_get_class,
    get_global_class: l_get_global_class,
    get_alias: l_get_alias,
    put_integers: l_put_integers,
    get_integers: l_get_integers,
    put_data: l_put_data,
    get_data_length: l_get_data_length,
    get_data: l_get_data,
    put_zstring: l_put_zstring,
    get_zstring: l_get_zstring,
    put_integer64: l_put_integer64,
    get_integer64: l_get_integer64,
    put_bookmark: l_put_bookmark,
    get_bookmark: l_get_bookmark,
};

pub fn list_suite() -> *const c_void {
    (&raw const LISTS).cast()
}

extern "C" fn l_make(out: *mut Token) -> i16 {
    if out.is_null() {
        return PARAM_ERR;
    }
    give(out, adopt(Object::List(Vec::new())))
}

extern "C" fn l_get_type(l: Token, i: u32, out: *mut u32) -> i16 {
    Slot::Index(l, i).read(out, |v| Some(id(v.kind())))
}

extern "C" fn l_get_count(l: Token, out: *mut u32) -> i16 {
    answer(out, list_of(l).map(|items| items.len() as u32).ok_or(PARAM_ERR))
}

extern "C" fn l_put_integer(l: Token, v: i32) -> i16 {
    Target::Append(l).put(Ok(Value::Integer(v)))
}

extern "C" fn l_put_float(l: Token, v: f64) -> i16 {
    Target::Append(l).put(Ok(Value::Float(v)))
}

extern "C" fn l_put_unit_float(l: Token, unit: u32, v: f64) -> i16 {
    Target::Append(l).put(Ok(Value::UnitFloat { unit: key(unit), value: v }))
}

extern "C" fn l_put_string(l: Token, v: *const c_char) -> i16 {
    Target::Append(l).put(string_value(v))
}

extern "C" fn l_put_boolean(l: Token, v: u8) -> i16 {
    Target::Append(l).put(Ok(Value::Boolean(v != 0)))
}

extern "C" fn l_put_list(l: Token, v: Token) -> i16 {
    Target::Append(l).put(list_value(v))
}

extern "C" fn l_put_object(l: Token, kind: u32, v: Token) -> i16 {
    Target::Append(l).put(object_value(kind, v))
}

extern "C" fn l_put_global_object(l: Token, kind: u32, v: Token) -> i16 {
    Target::Append(l).put(global_object_value(kind, v))
}

extern "C" fn l_put_enumerated(l: Token, kind: u32, v: u32) -> i16 {
    Target::Append(l).put(Ok(Value::Enumerated { kind: key(kind), value: key(v) }))
}

extern "C" fn l_put_reference(l: Token, v: Token) -> i16 {
    Target::Append(l).put(reference_value(v))
}

extern "C" fn l_put_class(l: Token, v: u32) -> i16 {
    Target::Append(l).put(Ok(Value::Class(key(v))))
}

extern "C" fn l_put_global_class(l: Token, v: u32) -> i16 {
    Target::Append(l).put(Ok(Value::GlobalClass(key(v))))
}

extern "C" fn l_put_alias(l: Token, v: Handle) -> i16 {
    Target::Append(l).put(alias_value(v))
}

extern "C" fn l_get_integer(l: Token, i: u32, out: *mut i32) -> i16 {
    Slot::Index(l, i).read(out, integer)
}

extern "C" fn l_get_float(l: Token, i: u32, out: *mut f64) -> i16 {
    Slot::Index(l, i).read(out, float)
}

extern "C" fn l_get_unit_float(l: Token, i: u32, unit: *mut u32, out: *mut f64) -> i16 {
    get_unit_float_at(Slot::Index(l, i), unit, out)
}

extern "C" fn l_get_string_length(l: Token, i: u32, out: *mut u32) -> i16 {
    get_string_length_at(Slot::Index(l, i), out)
}

extern "C" fn l_get_string(l: Token, i: u32, out: *mut c_char, max: u32) -> i16 {
    get_string_at(Slot::Index(l, i), out, max)
}

extern "C" fn l_get_boolean(l: Token, i: u32, out: *mut u8) -> i16 {
    Slot::Index(l, i).read(out, boolean)
}

extern "C" fn l_get_list(l: Token, i: u32, out: *mut Token) -> i16 {
    get_list_at(Slot::Index(l, i), out)
}

extern "C" fn l_get_object(l: Token, i: u32, kind: *mut u32, out: *mut Token) -> i16 {
    get_object_at(Slot::Index(l, i), kind, out, object)
}

extern "C" fn l_get_global_object(l: Token, i: u32, kind: *mut u32, out: *mut Token) -> i16 {
    get_object_at(Slot::Index(l, i), kind, out, global_object)
}

extern "C" fn l_get_enumerated(l: Token, i: u32, kind: *mut u32, out: *mut u32) -> i16 {
    two(Slot::Index(l, i), kind, out, |v| enumerated(v).map(|(kind, value)| (id(kind), id(value))))
}

extern "C" fn l_get_reference(l: Token, i: u32, out: *mut Token) -> i16 {
    get_reference_at(Slot::Index(l, i), out)
}

extern "C" fn l_get_class(l: Token, i: u32, out: *mut u32) -> i16 {
    Slot::Index(l, i).read(out, |v| class(v).map(id))
}

extern "C" fn l_get_global_class(l: Token, i: u32, out: *mut u32) -> i16 {
    Slot::Index(l, i).read(out, |v| global_class(v).map(id))
}

extern "C" fn l_get_alias(l: Token, i: u32, out: *mut Handle) -> i16 {
    get_alias_at(Slot::Index(l, i), out)
}

extern "C" fn l_put_integers(l: Token, count: u32, values: *const i32) -> i16 {
    match integers(count, values) {
        Ok(Value::List(items)) => items.into_iter().map(|item| Target::Append(l).put(Ok(item))).find(|e| *e != NO_ERR).unwrap_or(NO_ERR),
        Ok(_) => PARAM_ERR,
        Err(error) => error,
    }
}

extern "C" fn l_get_integers(l: Token, count: u32, out: *mut i32) -> i16 {
    list_of(l).map_or(PARAM_ERR, |items| copy_integers(items, count, out))
}

extern "C" fn l_put_data(l: Token, len: i32, v: *const c_void) -> i16 {
    Target::Append(l).put(data_value(len, v))
}

extern "C" fn l_get_data_length(l: Token, i: u32, out: *mut i32) -> i16 {
    get_data_length_at(Slot::Index(l, i), out)
}

extern "C" fn l_get_data(l: Token, i: u32, out: *mut c_void) -> i16 {
    get_data_at(Slot::Index(l, i), out)
}

extern "C" fn l_put_zstring(_l: Token, _v: Zstring) -> i16 {
    UNIMPLEMENTED
}

extern "C" fn l_get_zstring(_l: Token, _i: u32, _out: *mut Zstring) -> i16 {
    UNIMPLEMENTED
}

extern "C" fn l_put_integer64(l: Token, v: i64) -> i16 {
    Target::Append(l).put(Ok(Value::LargeInteger(v)))
}

extern "C" fn l_get_integer64(l: Token, i: u32, out: *mut i64) -> i16 {
    Slot::Index(l, i).read(out, large_integer)
}

extern "C" fn l_put_bookmark(l: Token, v: Bookmark) -> i16 {
    Target::Append(l).put(bookmark_value(v))
}

extern "C" fn l_get_bookmark(l: Token, i: u32, out: *mut Bookmark) -> i16 {
    get_bookmark_at(Slot::Index(l, i), out)
}
