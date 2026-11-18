mod cbor;
#[allow(unsafe_code)]
mod memory;
mod package;

use crate::services;
use craft_ext_core::manifest::v2::{Engine as Runtimes, Manifest};
use craft_ext_ipc::{Engine, Error as IpcError, Fault, Format, Level, Session};
use memory::Lent;
use package::Package;
use rquickjs::promise::PromiseState;
use rquickjs::{Context, Ctx, Exception, Function, Module, Object, Persistent, Promise, Runtime, Value};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MEMORY_BYTES: usize = 256 << 20;
const STACK_BYTES: usize = 1 << 20;
const EVENT_DEADLINE: Duration = Duration::from_secs(2);
const BOOTSTRAP: &str = include_str!("craft.js");
const PRELUDES: &[(&str, &str)] = craft_ext_compat::PRELUDES;

pub fn load(manifest: &[u8], package: &[u8]) -> Result<Box<dyn Engine>, String> {
    let manifest = Manifest::parse(manifest).map_err(|e| format!("the manifest is invalid: {e}"))?;
    let entry = match manifest.runtime {
        Some(runtime) if runtime.kind == Runtimes::Js => runtime.entry,
        _ => return Err("the manifest does not declare a js runtime".into()),
    };
    let package = Package::open(package, PRELUDES)?;
    Ok(Box::new(Js::start(package, &entry)?))
}

enum Out {
    Log(Level, String),
    Request(u64, String, Vec<u8>),
    Service(u64, String, String),
}

#[derive(Default)]
struct State {
    next: u64,
    outbox: Vec<Out>,
    lent: Lent,
}

struct Watch {
    base: Instant,
    call: AtomicU64,
    cancelled: AtomicU64,
    deadline: AtomicU64,
}

impl Watch {
    fn arm(self: &Arc<Self>, session: &Session<'_>, deadline: Option<Duration>) {
        let call = self.call.fetch_add(1, Ordering::AcqRel) + 1;
        let at = deadline.map_or(0, |d| u64::try_from((self.base.elapsed() + d).as_nanos()).unwrap_or(u64::MAX));
        self.deadline.store(at, Ordering::Release);
        let watch = Arc::clone(self);
        session.cancel().on_cancel(move || {
            watch.cancelled.fetch_max(call, Ordering::AcqRel);
        });
    }

    fn cancelled(&self) -> bool {
        let cancelled = self.cancelled.load(Ordering::Acquire);
        cancelled != 0 && cancelled == self.call.load(Ordering::Acquire)
    }

    fn overdue(&self) -> bool {
        let at = self.deadline.load(Ordering::Acquire);
        at != 0 && u64::try_from(self.base.elapsed().as_nanos()).unwrap_or(u64::MAX) >= at
    }

    fn fault(&self) -> Option<Fault> {
        if self.cancelled() {
            Some(fault(-5, "cancelled"))
        } else if self.overdue() {
            Some(fault(-6, format!("ran past its {} ms deadline", EVENT_DEADLINE.as_millis())))
        } else {
            None
        }
    }
}

struct Js {
    package: Package,
    state: Rc<RefCell<State>>,
    hooks: Persistent<Object<'static>>,
    exports: Persistent<Object<'static>>,
    watch: Arc<Watch>,
    context: Context,
    runtime: Runtime,
}

impl Js {
    fn start(package: Package, entry: &str) -> Result<Js, String> {
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        runtime.set_memory_limit(MEMORY_BYTES);
        runtime.set_max_stack_size(STACK_BYTES);
        runtime.set_loader(package.clone(), package.clone());
        let watch = Arc::new(Watch { base: Instant::now(), call: AtomicU64::new(0), cancelled: AtomicU64::new(0), deadline: AtomicU64::new(0) });
        let interrupt = Arc::clone(&watch);
        runtime.set_interrupt_handler(Some(Box::new(move || interrupt.cancelled() || interrupt.overdue())));
        let context = Context::full(&runtime).map_err(|e| e.to_string())?;
        let state = Rc::new(RefCell::new(State::default()));
        let entry = package.resolve("", entry)?;
        let (hooks, exports) = context.with(|ctx| -> Result<_, String> {
            let host = host(&ctx, &state).map_err(|e| caught(&ctx, e).message)?;
            let boot: Function = ctx.eval(BOOTSTRAP).map_err(|e| caught(&ctx, e).message)?;
            let hooks: Object = boot.call((host,)).map_err(|e| caught(&ctx, e).message)?;
            let loading = Module::import(&ctx, entry.as_str()).map_err(|e| caught(&ctx, e).message)?;
            while ctx.execute_pending_job() {}
            let exports = match loading.state() {
                PromiseState::Resolved => loading.result::<Object>().ok_or("the entry module did not load")?.map_err(|e| caught(&ctx, e).message)?,
                PromiseState::Rejected => {
                    let _ = loading.result::<Value>();
                    return Err(caught(&ctx, rquickjs::Error::Exception).message);
                }
                PromiseState::Pending => return Err("the entry module waits on the host while loading; call the host from a handler".into()),
            };
            if state.borrow().outbox.iter().any(|out| matches!(out, Out::Request(..) | Out::Service(..))) {
                return Err("the entry module calls the host while loading; call the host from a handler".into());
            }
            Ok((Persistent::save(&ctx, hooks), Persistent::save(&ctx, exports)))
        })?;
        Ok(Js { package, state, hooks, exports, watch, context, runtime })
    }

    fn run(
        &mut self,
        session: &mut Session<'_>,
        deadline: Option<Duration>,
        start: impl for<'js> FnOnce(&Ctx<'js>, &Object<'js>, &Object<'js>) -> Result<Value<'js>, Fault>,
    ) -> Result<Vec<u8>, Fault> {
        self.watch.arm(session, deadline);
        self.state.borrow_mut().lent.open(session);
        let (state, watch, package) = (&self.state, &self.watch, &self.package);
        let (hooks, exports) = (self.hooks.clone(), self.exports.clone());
        let result = self.context.with(|ctx| {
            let hooks = hooks.restore(&ctx).map_err(|e| fault(-7, e.to_string()))?;
            let exports = exports.restore(&ctx).map_err(|e| fault(-7, e.to_string()))?;
            let result = start(&ctx, &hooks, &exports)
                .and_then(|value| pump(&ctx, Pump { state, watch, package }, session, &hooks, value))
                .map_err(|f| watch.fault().unwrap_or(f));
            state.borrow_mut().lent.close(&ctx);
            if result.is_err() {
                let _ = hooks.get::<_, Function>("forget").and_then(|forget| forget.call::<_, ()>(()));
            }
            result
        });
        self.watch.deadline.store(0, Ordering::Release);
        if result.is_err() {
            self.runtime.run_gc();
        }
        let outbox = std::mem::take(&mut state.borrow_mut().outbox);
        for out in outbox {
            if let Out::Log(level, text) = out {
                let _ = session.log(level, &text);
            }
        }
        result
    }
}

impl Engine for Js {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        self.run(session, None, |ctx, hooks, exports| {
            let handler: Value = exports.get(method).map_err(|e| caught(ctx, e))?;
            let Some(handler) = handler.into_function() else { return Err(fault(-3, format!("the plugin exports no function {method}"))) };
            let args = cbor::decode(ctx, args).map_err(|e| fault(-1, e))?;
            let invoke: Function = hooks.get("invoke").map_err(|e| caught(ctx, e))?;
            invoke.call((handler, args)).map_err(|e| caught(ctx, e))
        })
    }

    fn event(&mut self, name: &str, payload: &[u8], session: &mut Session<'_>) -> Result<(), Fault> {
        self.run(session, Some(EVENT_DEADLINE), |ctx, hooks, _| {
            let payload = cbor::decode(ctx, payload).map_err(|e| fault(-1, e))?;
            let emit: Function = hooks.get("emit").map_err(|e| caught(ctx, e))?;
            emit.call((name, payload)).map_err(|e| caught(ctx, e))
        })
        .map(drop)
    }
}

struct Pump<'a> {
    state: &'a RefCell<State>,
    watch: &'a Watch,
    package: &'a Package,
}

fn pump<'js>(ctx: &Ctx<'js>, pump: Pump<'_>, session: &mut Session<'_>, hooks: &Object<'js>, value: Value<'js>) -> Result<Vec<u8>, Fault> {
    let Pump { state, watch, package } = pump;
    let promise = value.into_promise().ok_or_else(|| fault(-7, "the handler did not return a promise"))?;
    let settle: Function = hooks.get("settle").map_err(|e| caught(ctx, e))?;
    let mut outstanding = BTreeSet::new();
    loop {
        while ctx.execute_pending_job() {}
        if let Some(fault) = watch.fault() {
            return Err(fault);
        }
        let served = flush(state, session, &mut outstanding, &|| watch.fault(), package);
        if !served.is_empty() {
            for (id, result) in served {
                let value = result.and_then(|json| ctx.json_parse(json).map_err(|e| caught(ctx, e)));
                match value {
                    Ok(value) => settle.call::<_, ()>((id as f64, true, value)).map_err(|e| caught(ctx, e))?,
                    Err(failure) => settle.call::<_, ()>((id as f64, false, reason(ctx, &failure)?)).map_err(|e| caught(ctx, e))?,
                }
            }
            continue;
        }
        let done = promise.state() != PromiseState::Pending;
        if done && outstanding.is_empty() {
            return finish(ctx, &promise);
        }
        if outstanding.is_empty() {
            return Err(fault(-7, "the handler waits on a promise that nothing will settle"));
        }
        let (id, result) = session.reply().map_err(|e| match e {
            IpcError::Cancelled => fault(-5, "cancelled"),
            other => fault(-7, other.to_string()),
        })?;
        if !outstanding.remove(&id) {
            continue;
        }
        let call = match result {
            Ok(bytes) => cbor::decode(ctx, &bytes)
                .map_err(|e| fault(-1, e))
                .and_then(|value| settle.call::<_, ()>((id as f64, true, value)).map_err(|e| caught(ctx, e))),
            Err(failure) => reason(ctx, &failure).and_then(|value| settle.call::<_, ()>((id as f64, false, value)).map_err(|e| caught(ctx, e))),
        };
        call?;
    }
}

fn finish<'js>(ctx: &Ctx<'js>, promise: &Promise<'js>) -> Result<Vec<u8>, Fault> {
    match promise.result::<Value>() {
        Some(Ok(value)) => cbor::encode(&value).map_err(|e| fault(-1, format!("the result cannot be returned: {e}"))),
        Some(Err(e)) => Err(caught(ctx, e)),
        None => Err(fault(-7, "the handler did not settle")),
    }
}

type Served = Vec<(u64, Result<String, Fault>)>;

fn flush(state: &RefCell<State>, session: &mut Session<'_>, outstanding: &mut BTreeSet<u64>, stop: &services::Stop<'_>, package: &Package) -> Served {
    let outbox = std::mem::take(&mut state.borrow_mut().outbox);
    let mut served = Vec::new();
    for out in outbox {
        match out {
            Out::Log(level, text) => {
                let _ = session.log(level, &text);
            }
            Out::Request(id, method, args) => {
                if session.request(id, &method, args).is_ok() {
                    outstanding.insert(id);
                }
            }
            Out::Service(id, method, args) => {
                let read = |name: &str| package.source(name);
                let mut leases = services::Leases { session, package: &read };
                let result = serde_json::from_str(&args)
                    .map_err(|e| fault(-1, format!("{method}: the arguments are not JSON: {e}")))
                    .and_then(|args| services::call(&method, &args, &mut leases, stop))
                    .and_then(|value| serde_json::to_string(&value).map_err(|e| fault(-7, e.to_string())));
                served.push((id, result));
            }
        }
    }
    served
}

fn host<'js>(ctx: &Ctx<'js>, state: &Rc<RefCell<State>>) -> rquickjs::Result<Object<'js>> {
    let host = Object::new(ctx.clone())?;
    let sending = Rc::clone(state);
    host.set(
        "send",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, method: String, args: Value<'js>| -> rquickjs::Result<f64> {
            let id = {
                let mut state = sending.borrow_mut();
                state.next += 1;
                state.next
            };
            let out = if services::owns(&method) {
                Out::Service(id, method, ctx.json_stringify(args)?.map(|text| text.to_string()).transpose()?.unwrap_or_else(|| "null".into()))
            } else {
                Out::Request(id, method, cbor::encode(&args).map_err(|e| Exception::throw_type(&ctx, &e))?)
            };
            sending.borrow_mut().outbox.push(out);
            Ok(id as f64)
        })?,
    )?;
    let logging = Rc::clone(state);
    host.set(
        "log",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, level: String, text: String| -> rquickjs::Result<()> {
            let level = match level.as_str() {
                "error" => Level::Error,
                "warn" => Level::Warn,
                "info" => Level::Info,
                "debug" => Level::Debug,
                other => return Err(Exception::throw_type(&ctx, &format!("craft.log level {other} is not error, warn, info or debug"))),
            };
            logging.borrow_mut().outbox.push(Out::Log(level, text));
            Ok(())
        })?,
    )?;
    let leasing = Rc::clone(state);
    host.set(
        "lease",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: f64| -> rquickjs::Result<Object<'js>> {
            let lent = leasing.borrow_mut().lent.lend(&ctx, id as u64)?;
            let Some((buffer, layout, writable)) = lent else {
                return Err(Exception::throw_range(&ctx, &format!("lease {id} is not lent to this call")));
            };
            let view = Object::new(ctx.clone())?;
            view.set("buffer", buffer)?;
            view.set("width", layout.width)?;
            view.set("height", layout.height)?;
            view.set("stride", layout.stride)?;
            view.set("writable", writable)?;
            view.set(
                "format",
                match layout.format {
                    Format::Rgba8 => "rgba8",
                    Format::Rgba16 => "rgba16",
                    Format::Rgba16F => "rgba16f",
                    Format::Rgba32F => "rgba32f",
                },
            )?;
            Ok(view)
        })?,
    )?;
    Ok(host)
}

fn reason<'js>(ctx: &Ctx<'js>, failure: &Fault) -> Result<Value<'js>, Fault> {
    let object = Object::new(ctx.clone()).map_err(|e| fault(-7, e.to_string()))?;
    object.set("code", failure.code).map_err(|e| fault(-7, e.to_string()))?;
    object.set("message", failure.message.as_str()).map_err(|e| fault(-7, e.to_string()))?;
    Ok(object.into_value())
}

fn caught(ctx: &Ctx<'_>, error: rquickjs::Error) -> Fault {
    if !matches!(error, rquickjs::Error::Exception) {
        return fault(-7, error.to_string());
    }
    let thrown = ctx.catch();
    let message = thrown
        .as_object()
        .and_then(|object| object.get::<_, Option<String>>("message").ok().flatten())
        .or_else(|| thrown.as_string().and_then(|text| text.to_string().ok()))
        .unwrap_or_else(|| format!("the plugin threw a {}", thrown.type_name()));
    let code = thrown.as_object().and_then(|object| object.get::<_, Option<i32>>("code").ok().flatten());
    match code {
        Some(code) if code < 0 => fault(code, message),
        _ if message == "out of memory" => fault(-6, format!("ran out of its {} MiB memory", MEMORY_BYTES >> 20)),
        _ => fault(-7, message),
    }
}

fn fault(code: i32, message: impl Into<String>) -> Fault {
    Fault { code, message: message.into() }
}
