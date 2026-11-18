//! Glue behind the `filter!` and `session!` macros. Safe code only; the unsafe reads live in `abi`.

use crate::abi;
use crate::host::{LogLevel, log};
use crate::{Event, FilterCtx, Image};

/// The ABI version this SDK implements (beta-design B4). The host refuses other values.
pub const ABI_VERSION: i32 = 1;

/// `craft_alloc`: returns a scratch buffer of `len` bytes, or 0 when out of memory.
pub fn alloc(len: i32) -> i32 {
    let Ok(len) = usize::try_from(len) else { return 0 };
    abi::alloc(len).and_then(|addr| i32::try_from(addr).ok()).filter(|&p| p > 0).unwrap_or(0)
}

/// `craft_reset`: frees all scratch.
pub fn reset() {
    abi::reset();
}

fn addr(ptr: i32) -> Result<usize, String> {
    usize::try_from(ptr).map_err(|_| format!("the host passed a bad pointer ({ptr})"))
}

/// `craft_filter`: runs `run` on the host's context and pixels. Returns 0, or -1 after logging.
pub fn filter_entry<F>(ctx: i32, ctx_len: i32, px: i32, w: i32, h: i32, run: F) -> i32
where
    F: FnOnce(&FilterCtx, &mut Image<'_>) -> Result<(), String>,
{
    tile_entry(ctx, ctx_len, px, w, h, run)
}

/// `craft_brush`: runs `run` on the host's dab context and tile pixels. Returns 0, or -1 after logging.
pub fn brush_entry<F>(ctx: i32, ctx_len: i32, px: i32, w: i32, h: i32, run: F) -> i32
where
    F: FnOnce(&crate::BrushCtx, &mut Image<'_>) -> Result<(), String>,
{
    tile_entry(ctx, ctx_len, px, w, h, run)
}

fn tile_entry<C, F>(ctx: i32, ctx_len: i32, px: i32, w: i32, h: i32, run: F) -> i32
where
    C: serde::de::DeserializeOwned,
    F: FnOnce(&C, &mut Image<'_>) -> Result<(), String>,
{
    match run_tile(ctx, ctx_len, px, w, h, run) {
        Ok(()) => 0,
        Err(message) => {
            log(LogLevel::Error, &message);
            -1
        }
    }
}

fn run_tile<C, F>(ctx: i32, ctx_len: i32, px: i32, w: i32, h: i32, run: F) -> Result<(), String>
where
    C: serde::de::DeserializeOwned,
    F: FnOnce(&C, &mut Image<'_>) -> Result<(), String>,
{
    let width = u32::try_from(w).map_err(|_| "bad image width".to_owned())?;
    let height = u32::try_from(h).map_err(|_| "bad image height".to_owned())?;
    let count = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)).ok_or_else(|| "image too large".to_owned())?;
    let ctx_len = usize::try_from(ctx_len).map_err(|_| "bad context length".to_owned())?;
    let parsed = abi::with_bytes(addr(ctx)?, ctx_len, |bytes| serde_json::from_slice::<C>(bytes).map_err(|e| format!("bad context: {e}")))
        .ok_or_else(|| "the host's context is not in scratch memory".to_owned())??;
    abi::with_f32_mut(addr(px)?, count, |pixels| {
        let mut image = Image { width, height, pixels };
        run(&parsed, &mut image)
    })
    .ok_or_else(|| "the host's pixel buffer is not in scratch memory".to_owned())?
}

/// `craft_gpu`: hands the effect's embedded shader declaration to the host. Returns 0, or -1 after
/// logging why the declaration is incomplete.
pub fn gpu_entry(effect: &crate::GpuEffect) -> i32 {
    let declared = effect.declaration().and_then(|v| serde_json::to_vec(&v).map_err(|e| e.to_string()));
    match declared {
        Ok(bytes) => abi::result(&bytes),
        Err(message) => {
            log(LogLevel::Error, &message);
            -1
        }
    }
}

/// `craft_event`: decodes the event and runs `run` on it. Returns 0, or -1 after logging.
pub fn session_entry<F>(ev: i32, ev_len: i32, run: F) -> i32
where
    F: FnOnce(Event) -> Result<(), String>,
{
    match read_event(ev, ev_len).and_then(run) {
        Ok(()) => 0,
        Err(message) => {
            log(LogLevel::Error, &message);
            -1
        }
    }
}

fn read_event(ev: i32, ev_len: i32) -> Result<Event, String> {
    let len = usize::try_from(ev_len).map_err(|_| "bad event length".to_owned())?;
    let value = abi::with_bytes(addr(ev)?, len, |bytes| serde_json::from_slice::<serde_json::Value>(bytes).map_err(|e| format!("bad event: {e}")))
        .ok_or_else(|| "the host's event is not in scratch memory".to_owned())??;
    crate::session::set_current(&value);
    Ok(Event::from_value(value))
}

/// `craft_job`: decodes the input, runs `run` and hands its result to the host.
pub fn job_entry<F>(ptr: i32, len: i32, run: F) -> i32
where
    F: FnOnce(serde_json::Value) -> Result<serde_json::Value, String>,
{
    let input = usize::try_from(len).map_err(|_| "bad job input length".to_owned()).and_then(|len| {
        abi::with_bytes(addr(ptr)?, len, |b| serde_json::from_slice::<serde_json::Value>(b).map_err(|e| format!("bad job input: {e}")))
            .ok_or_else(|| "the job input is not in scratch memory".to_owned())?
    });
    match input.and_then(run).and_then(|v| serde_json::to_vec(&v).map_err(|e| e.to_string())) {
        Ok(bytes) => abi::result(&bytes),
        Err(message) => {
            log(LogLevel::Error, &message);
            -1
        }
    }
}

/// Sends a described form to the host.
pub fn describe_entry(run: impl FnOnce() -> crate::Form) -> i32 {
    let form = run().0;
    if form.validate().is_err() {
        return -1;
    }
    match serde_json::to_vec(&form) {
        Ok(b) => abi::result(&b),
        Err(_) => -1,
    }
}
/// Decodes a form update and sends its patch.
pub fn update_entry(ptr: i32, len: i32, run: impl FnOnce(crate::Update) -> crate::Patch) -> i32 {
    let Ok(len) = usize::try_from(len) else { return -1 };
    let Ok(ptr) = addr(ptr) else { return -1 };
    let Some(Ok(input)) = abi::with_bytes(ptr, len, |b| serde_json::from_slice::<crate::Update>(b)) else { return -1 };
    match serde_json::to_vec(&run(input)) {
        Ok(b) => abi::result(&b),
        Err(_) => -1,
    }
}
