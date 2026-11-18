use super::fault::{INTERNAL, INVALID, NOT_FOUND};
use super::legacy::Run;
use crate::services::{self, Lent};
use craft_ext_core::limits::LIMITS;
use craft_ext_ipc::{Cancel, Level};
use std::time::Instant;
use wasmtime::{Caller, Engine, Linker, Memory, ResourceLimiter};

pub const LOG_LINES: usize = 256;
pub const LOG_BYTES: usize = 64 * 1024;
pub const LOG_LINE_BYTES: usize = 4096;
pub const LOG_MUTED: &str = "the plugin logged more than this call's budget; further lines are dropped";
pub const IMPORTS: [&str; 4] = ["log", "call", "take", "result"];
pub const MAX_CALLS: u32 = 100_000;
const OP_BYTES: usize = 128;
const TABLE_ELEMENTS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    Late,
    Memory,
    Calls,
}

pub struct Data {
    memory_cap: usize,
    pub stop: Option<Stop>,
    pub deadline: Instant,
    pub cancel: Cancel,
    pub lent: Lent,
    pub pending: Option<Vec<u8>>,
    pub logs: Vec<(Level, String)>,
    pub run: Run,
    log_bytes: usize,
    muted: bool,
}

impl Data {
    pub fn new(memory_cap: usize) -> Self {
        Data {
            memory_cap,
            stop: None,
            deadline: Instant::now(),
            cancel: Cancel::default(),
            lent: Lent::default(),
            pending: None,
            logs: Vec::new(),
            run: Run::default(),
            log_bytes: 0,
            muted: false,
        }
    }

    pub fn begin(&mut self, deadline: Instant, cancel: Cancel, lent: Lent) {
        *self = Data { deadline, cancel, lent, ..Data::new(self.memory_cap) };
    }

    pub fn log_room(&mut self, len: i32) -> Option<usize> {
        if self.muted {
            return None;
        }
        if self.logs.len() >= LOG_LINES || self.log_bytes >= LOG_BYTES {
            self.muted = true;
            self.logs.push((Level::Warn, LOG_MUTED.to_owned()));
            return None;
        }
        let room = usize::try_from(len).ok()?.min(LOG_LINE_BYTES).min(LOG_BYTES - self.log_bytes);
        self.log_bytes += room;
        Some(room)
    }
}

impl ResourceLimiter for Data {
    fn memory_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        if desired > self.memory_cap {
            self.stop = Some(Stop::Memory);
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        Ok(desired <= TABLE_ELEMENTS)
    }

    fn instances(&self) -> usize {
        1
    }

    fn tables(&self) -> usize {
        4
    }

    fn memories(&self) -> usize {
        1
    }
}

pub fn memory(caller: &mut Caller<'_, Data>) -> Option<Memory> {
    caller.get_export("memory").and_then(|e| e.into_memory())
}

pub fn read(caller: &Caller<'_, Data>, memory: Memory, ptr: i32, len: usize) -> Result<Vec<u8>, i32> {
    let start = usize::try_from(ptr).map_err(|_| INVALID)?;
    let end = start.checked_add(len).ok_or(INVALID)?;
    memory.data(caller).get(start..end).map(<[u8]>::to_vec).ok_or(INVALID)
}

fn length(len: i32, max: usize) -> Result<usize, i32> {
    usize::try_from(len).ok().filter(|n| *n <= max).ok_or(INVALID)
}

fn level(raw: i32) -> Level {
    match raw {
        ..=0 => Level::Debug,
        1 => Level::Info,
        2 => Level::Warn,
        _ => Level::Error,
    }
}

pub fn linker(engine: &Engine) -> Result<Linker<Data>, String> {
    let mut l = Linker::<Data>::new(engine);
    l.func_wrap("craft", "log", |mut caller: Caller<'_, Data>, raw: i32, ptr: i32, len: i32| {
        let Some(room) = caller.data_mut().log_room(len) else { return };
        let Some(memory) = memory(&mut caller) else { return };
        if let Ok(bytes) = read(&caller, memory, ptr, room) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            caller.data_mut().logs.push((level(raw), text));
        }
    })
    .and_then(|l| {
        l.func_wrap("craft", "call", |mut caller: Caller<'_, Data>, op: i32, op_len: i32, args: i32, args_len: i32| -> i64 {
            let Some(memory) = memory(&mut caller) else { return i64::from(INTERNAL) };
            let op = match length(op_len, OP_BYTES).and_then(|n| read(&caller, memory, op, n)).map(String::from_utf8) {
                Ok(Ok(op)) => op,
                _ => return i64::from(INVALID),
            };
            if services::owns(&op) {
                let args = match length(args_len, LIMITS.payload_bytes).and_then(|n| read(&caller, memory, args, n)) {
                    Ok(args) => args,
                    Err(code) => return i64::from(code),
                };
                let (deadline, cancel, lent) = (caller.data().deadline, caller.data().cancel.clone(), caller.data().lent.clone());
                let (code, reply) = services::wasm_call(&op, &args, memory.data_mut(&mut caller), &lent, deadline, &cancel);
                caller.data_mut().pending = Some(reply);
                return code;
            }
            let reply = serde_json::json!({ "error": NOT_FOUND, "message": format!("this worker has no operation {op}") });
            caller.data_mut().pending = serde_json::to_vec(&reply).ok();
            i64::from(NOT_FOUND)
        })
    })
    .and_then(|l| {
        l.func_wrap("craft", "take", |mut caller: Caller<'_, Data>, dst: i32, len: i32| -> i32 {
            let Some(memory) = memory(&mut caller) else { return INTERNAL };
            let Some(pending) = caller.data_mut().pending.take() else { return NOT_FOUND };
            let (Ok(dst), Ok(len)) = (usize::try_from(dst), usize::try_from(len)) else { return INVALID };
            if len < pending.len() {
                return INVALID;
            }
            match memory.write(&mut caller, dst, &pending) {
                Ok(()) => i32::try_from(pending.len()).unwrap_or(INVALID),
                Err(_) => INVALID,
            }
        })
    })
    .and_then(|l| {
        l.func_wrap("craft", "result", |mut caller: Caller<'_, Data>, ptr: i32, len: i32| -> i32 {
            let Some(memory) = memory(&mut caller) else { return INVALID };
            if caller.data().pending.is_some() {
                return INVALID;
            }
            match length(len, LIMITS.payload_bytes).and_then(|n| read(&caller, memory, ptr, n)) {
                Ok(bytes) => {
                    caller.data_mut().pending = Some(bytes);
                    0
                }
                Err(code) => code,
            }
        })
    })
    .map_err(|e| e.to_string())?;
    Ok(l)
}
