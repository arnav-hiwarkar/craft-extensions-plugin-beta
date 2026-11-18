use craft_ext_ipc::{Layout, Session};
use rquickjs::{ArrayBuffer, ArrayBufferSource, Ctx, Persistent, Result, TypedArray};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct View {
    ptr: *mut u8,
    len: usize,
    writable: bool,
    layout: Layout,
}

struct Window {
    ptr: *mut u8,
    len: usize,
}

unsafe impl ArrayBufferSource for Window {
    fn as_ptr(&self) -> *mut u8 {
        self.ptr
    }

    fn len(&self) -> usize {
        self.len
    }
}

#[derive(Default)]
pub struct Lent {
    views: BTreeMap<u64, View>,
    handed: Vec<Persistent<ArrayBuffer<'static>>>,
}

impl Lent {
    pub fn open(&mut self, session: &mut Session<'_>) {
        self.views = session
            .leases()
            .map(|(id, buffer)| {
                let layout = buffer.layout();
                let view = match buffer.pixels_mut() {
                    Ok(pixels) => View { ptr: pixels.as_mut_ptr(), len: pixels.len(), writable: true, layout },
                    Err(_) => {
                        let pixels = buffer.pixels();
                        View { ptr: pixels.as_ptr().cast_mut(), len: pixels.len(), writable: false, layout }
                    }
                };
                (id, view)
            })
            .collect();
    }

    pub fn lend<'js>(&mut self, ctx: &Ctx<'js>, id: u64) -> Result<Option<(ArrayBuffer<'js>, Layout, bool)>> {
        let Some(view) = self.views.get(&id).copied() else { return Ok(None) };
        let window = Window { ptr: view.ptr, len: view.len };
        let buffer =
            if view.writable { ArrayBuffer::from_source(ctx.clone(), window)? } else { ArrayBuffer::from_source_immutable(ctx.clone(), window)? };
        self.handed.push(Persistent::save(ctx, buffer.clone()));
        Ok(Some((buffer, view.layout, view.writable)))
    }

    pub fn close(&mut self, ctx: &Ctx<'_>) {
        self.views.clear();
        for handed in self.handed.drain(..) {
            if let Ok(mut buffer) = handed.restore(ctx) {
                buffer.detach();
            }
        }
    }
}

pub fn bytes(array: &TypedArray<'_, u8>) -> Vec<u8> {
    unsafe { array.as_bytes() }.map(<[u8]>::to_vec).unwrap_or_default()
}
