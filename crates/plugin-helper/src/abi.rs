#![allow(unsafe_code)]

use craft_plugin::Pixel;

pub(crate) type Alloc = unsafe extern "C" fn(usize) -> *mut u8;
pub(crate) type Free = unsafe extern "C" fn(*mut u8, usize);
pub(crate) type Host = unsafe extern "C" fn(usize, *const u8, usize, *const u8, usize, *mut [usize; 4]);
pub(crate) type Respond<'a> = dyn FnMut(&[u8], &[u8]) -> (Vec<u8>, Vec<u8>) + 'a;

struct CallFrame<'a> {
    respond: &'a mut Respond<'a>,
    alloc: Alloc,
}

pub(crate) fn invoke(
    request: &[u8],
    pixels: &mut [Pixel],
    respond: &mut Respond<'_>,
    (alloc, free): (Alloc, Free),
    call: impl FnOnce(usize, *const u8, usize, *mut u8, usize, &mut [usize; 2]),
) -> Vec<u8> {
    let mut respond = |request: &[u8], bulk: &[u8]| respond(request, bulk);
    let mut frame = CallFrame { respond: &mut respond, alloc };
    let ctx = std::ptr::from_mut(&mut frame) as usize;
    let mut out = [0; 2];
    let pixels_at = if pixels.is_empty() { std::ptr::null_mut() } else { pixels.as_mut_ptr().cast::<u8>() };
    call(ctx, request.as_ptr(), request.len(), pixels_at, size_of_val(pixels), &mut out);
    if out[0] == 0 {
        return Vec::new();
    }
    // SAFETY: the SDK allocated this reply with the plugin's allocator and returned its address and length.
    unsafe {
        let reply = std::slice::from_raw_parts(out[0] as *const u8, out[1]).to_vec();
        free(out[0] as *mut u8, out[1]);
        reply
    }
}

pub(crate) unsafe extern "C" fn host_call(ctx: usize, request: *const u8, json: usize, bulk: *const u8, len: usize, out: *mut [usize; 4]) {
    if ctx == 0 {
        // SAFETY: the SDK passes a writable four-word array.
        unsafe { *out = [0; 4] };
        return;
    }
    let view = |at: *const u8, len: usize| {
        if at.is_null() || len == 0 {
            return &[][..];
        }
        // SAFETY: the SDK owns the slices through the host callback.
        unsafe { std::slice::from_raw_parts(at, len) }
    };
    // SAFETY: invoke keeps CallFrame alive and exclusively borrowed on the calling thread.
    let frame = unsafe { &mut *(ctx as *mut CallFrame) };
    let (reply, bulk) = (frame.respond)(view(request, json), view(bulk, len));
    let place = |bytes: &[u8]| {
        if bytes.is_empty() {
            return [0; 2];
        }
        // SAFETY: the plugin's allocator hands back an exclusive block of this length for the SDK to free.
        unsafe {
            let at = (frame.alloc)(bytes.len());
            if at.is_null() {
                return [0; 2];
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
            [at as usize, bytes.len()]
        }
    };
    let [reply_at, reply_len] = place(&reply);
    let [bulk_at, bulk_len] = place(&bulk);
    // SAFETY: the SDK passes a writable four-word array.
    unsafe { *out = [reply_at, reply_len, bulk_at, bulk_len] };
}
