//! A host for native `cargo test` runs of plugin code.
//!
//! Off wasm the SDK has no app to talk to. Create a [`MockHost`] in a test and every host call made
//! on that thread ([`call`](crate::call), [`app::run`](crate::app::run), [`ui`](crate::ui),
//! [`nn`](crate::nn) and the rest) goes to its handler instead. It records each call, each log
//! line and the last result an entry handed to the host, so a test can assert on literal values.
//! Dropping it uninstalls it, and calls fail with code `-7` again.

use crate::host::{CallError, LogLevel};
use serde_json::{Value, json};
use std::cell::RefCell;

type Handler = Box<dyn FnMut(&str, Value) -> Result<Value, CallError>>;

struct State {
    handler: Handler,
    calls: Vec<(String, Value)>,
    logs: Vec<(LogLevel, String)>,
    pending: Option<Vec<u8>>,
    result: Option<Vec<u8>>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The test host installed on the current thread until it is dropped.
pub struct MockHost(());

impl MockHost {
    /// Installs `handler` as the app for this thread. It receives each op name and its JSON
    /// arguments and returns the reply, or the error the app would send.
    pub fn new(handler: impl FnMut(&str, Value) -> Result<Value, CallError> + 'static) -> MockHost {
        let state = State { handler: Box::new(handler), calls: Vec::new(), logs: Vec::new(), pending: None, result: None };
        STATE.with(|s| *s.borrow_mut() = Some(state));
        MockHost(())
    }

    /// Every call made so far, in order, as `(op, args)`.
    pub fn calls(&self) -> Vec<(String, Value)> {
        STATE.with(|s| s.borrow().as_ref().map(|s| s.calls.clone()).unwrap_or_default())
    }

    /// Every line written to the plugin console so far.
    pub fn logs(&self) -> Vec<(LogLevel, String)> {
        STATE.with(|s| s.borrow().as_ref().map(|s| s.logs.clone()).unwrap_or_default())
    }

    /// The last JSON result an entry handed to the host (a GPU declaration, a form, a job result).
    pub fn result(&self) -> Option<Value> {
        STATE.with(|s| s.borrow().as_ref().and_then(|s| s.result.as_deref().and_then(|b| serde_json::from_slice(b).ok())))
    }
}

impl Drop for MockHost {
    fn drop(&mut self) {
        STATE.with(|s| s.borrow_mut().take());
    }
}

pub(crate) fn call(op: &[u8], args: &[u8]) -> i64 {
    STATE.with(|s| {
        let Ok(mut guard) = s.try_borrow_mut() else { return -7 };
        let Some(state) = guard.as_mut() else { return -7 };
        let op = String::from_utf8_lossy(op).into_owned();
        let Ok(args) = serde_json::from_slice::<Value>(args) else { return -1 };
        state.calls.push((op.clone(), args.clone()));
        let (code, reply) = match (state.handler)(&op, args) {
            Ok(value) => (None, value),
            Err(e) => (Some(e.code()), json!({ "error": e.code(), "message": e.message() })),
        };
        let bytes = reply.to_string().into_bytes();
        let len = bytes.len() as i64;
        state.pending = Some(bytes);
        code.map_or(len, i64::from)
    })
}

pub(crate) fn take(dst: &mut [u8]) -> i32 {
    STATE.with(|s| {
        let Ok(mut guard) = s.try_borrow_mut() else { return -7 };
        let Some(pending) = guard.as_mut().and_then(|state| state.pending.take()) else { return -3 };
        match dst.get_mut(..pending.len()) {
            Some(room) => {
                room.copy_from_slice(&pending);
                i32::try_from(pending.len()).unwrap_or(-1)
            }
            None => -1,
        }
    })
}

pub(crate) fn result(bytes: &[u8]) -> i32 {
    STATE.with(|s| match s.try_borrow_mut().ok().as_deref_mut().and_then(Option::as_mut) {
        Some(state) => {
            state.result = Some(bytes.to_vec());
            0
        }
        None => -7,
    })
}

pub(crate) fn log(level: i32, text: &[u8]) {
    let level = match level {
        ..=0 => LogLevel::Debug,
        1 => LogLevel::Info,
        2 => LogLevel::Warn,
        _ => LogLevel::Error,
    };
    STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut()
            && let Some(state) = guard.as_mut()
        {
            state.logs.push((level, String::from_utf8_lossy(text).into_owned()));
        }
    });
}
