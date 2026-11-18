use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

const ACCESSORY: isize = 1;

type Id = *mut c_void;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSApplicationLoad() -> bool;
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const std::ffi::c_char) -> Id;
    fn sel_registerName(name: *const std::ffi::c_char) -> *mut c_void;
    fn objc_msgSend();
}

pub fn surface() -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    let ready = *READY.get_or_init(|| unsafe {
        if !NSApplicationLoad() {
            return false;
        }
        let app = send(objc_getClass(c"NSApplication".as_ptr()), c"sharedApplication");
        if app.is_null() {
            return false;
        }
        let set_policy: extern "C" fn(Id, *mut c_void, isize) -> bool = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        set_policy(app, sel_registerName(c"setActivationPolicy:".as_ptr()), ACCESSORY)
    });
    if ready {
        unsafe {
            let app = send(objc_getClass(c"NSApplication".as_ptr()), c"sharedApplication");
            let activate: extern "C" fn(Id, *mut c_void, bool) = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            activate(app, sel_registerName(c"activateIgnoringOtherApps:".as_ptr()), true);
        }
    }
    ready
}

unsafe fn send(receiver: Id, selector: &CStr) -> Id {
    if receiver.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        let call: extern "C" fn(Id, *mut c_void) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        call(receiver, sel_registerName(selector.as_ptr()))
    }
}
