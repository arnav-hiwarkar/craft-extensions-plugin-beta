use super::SESSION_MEMORY;
use super::fault::{self, CANCELLED, Fault, NOT_FOUND};
use super::host::{self, Data, MAX_CALLS, Stop};
use super::instance::{self, Budget, Logs};
use super::json as wire;
use craft_ext_core::limits::LIMITS;
use craft_ext_ipc::{Engine, Error as IpcError, Level, Session};
use serde_json::{Value, json};
use std::sync::mpsc::{self, Sender};
use wasmtime::{Caller, Error, ExternType, InstancePre, Linker, Module, Store, TypedFunc, ValType};

pub const MODULES: [&str; 2] = ["craft", "figcraft"];
pub const ENTRIES: [&str; 2] = ["craft_run", "figcraft_run"];
pub const METHOD: &str = "run";
pub const SELECTION: &str = "legacy.selection";
pub const NOTIFY: &str = "legacy.notify";
pub const SETTING_GET: &str = "legacy.setting.get";
pub const SETTING_SET: &str = "legacy.setting.set";
pub const SETTING_DELETE: &str = "legacy.setting.delete";
pub const SAVE_FILE: &str = "legacy.file.save";
const NOTIFY_CHARS: usize = 200;
const IMPORTS: [(&str, usize, usize); 14] = [
    ("call", 4, 1),
    ("selection", 0, 1),
    ("reply_len", 0, 1),
    ("reply_read", 2, 1),
    ("log", 2, 0),
    ("notify", 2, 0),
    ("set_output", 2, 0),
    ("ui_show", 2, 1),
    ("ui_close", 0, 0),
    ("setting_get", 2, 1),
    ("setting_set", 4, 1),
    ("setting_delete", 2, 0),
    ("widget_render", 2, 1),
    ("save_file", 6, 1),
];

pub struct Ask {
    method: String,
    args: Value,
    answer: Sender<Result<Value, Fault>>,
}

#[derive(Default)]
pub struct Run {
    host: Option<Sender<Ask>>,
    reply: Vec<u8>,
    output: String,
    ui: Value,
    widget: Value,
    calls: u32,
}

pub struct Legacy {
    pre: InstancePre<Data>,
    entry: &'static str,
    kept: Option<Kept>,
    next: u64,
}

struct Kept {
    store: Store<Data>,
    entry: TypedFunc<i32, i32>,
}

pub fn entry(module: &Module) -> Result<&'static str, String> {
    for import in module.imports() {
        let known = IMPORTS.iter().find(|(name, ..)| MODULES.contains(&import.module()) && *name == import.name());
        match (known, import.ty()) {
            (Some(&(_, params, results)), ExternType::Func(ty)) if i32s(ty.params(), params) && i32s(ty.results(), results) => {}
            (Some(_), _) => return Err(format!("{}::{} is imported with the wrong signature", import.module(), import.name())),
            (None, _) => return Err(format!("unknown import {}::{}", import.module(), import.name())),
        }
    }
    if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
        return Err("missing export memory".into());
    }
    let entry = ENTRIES.into_iter().find(|name| module.get_export(name).is_some()).unwrap_or(ENTRIES[0]);
    match module.get_export(entry) {
        Some(ExternType::Func(ty)) if i32s(ty.params(), 1) && i32s(ty.results(), 1) => Ok(entry),
        _ => Err(format!("missing export {}(input_len: i32) -> i32", ENTRIES[0])),
    }
}

fn i32s(mut types: impl ExactSizeIterator<Item = ValType>, count: usize) -> bool {
    types.len() == count && types.all(|t| matches!(t, ValType::I32))
}

impl Legacy {
    pub fn load(engine: &wasmtime::Engine, module: &Module) -> Result<Legacy, String> {
        let entry = entry(module)?;
        let pre = linker(engine).and_then(|l| l.instantiate_pre(module)).map_err(|e| e.to_string())?;
        let kept = Kept::new(&pre, entry).map_err(|f| f.message)?;
        Ok(Legacy { pre, entry, kept: Some(kept), next: 0 })
    }
}

impl Kept {
    fn new(pre: &InstancePre<Data>, entry: &str) -> Result<Kept, Fault> {
        let mut store = instance::store(pre.module().engine(), SESSION_MEMORY);
        let instance = pre.instantiate(&mut store).map_err(|e| instance::stopped(&store, &e))?;
        let entry = instance.get_typed_func::<i32, i32>(&mut store, entry).map_err(|e| fault::invalid(e.to_string()))?;
        Ok(Kept { store, entry })
    }

    fn run(&mut self, budget: &Budget, input: Vec<u8>, host: Sender<Ask>) -> (Logs, Result<(i32, Run), Fault>) {
        instance::begin(&mut self.store, budget);
        let len = i32::try_from(input.len()).unwrap_or(i32::MAX);
        self.store.data_mut().run = Run { host: Some(host), reply: input, ..Run::default() };
        let status = self.entry.call(&mut self.store, len).map_err(|e| instance::stopped(&self.store, &e));
        let data = self.store.data_mut();
        let run = Run { host: None, ..std::mem::take(&mut data.run) };
        (std::mem::take(&mut data.logs), status.map(|status| (status, run)))
    }
}

impl Engine for Legacy {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        if method != METHOD {
            return Err(Fault { code: NOT_FOUND, message: format!("this plugin has no method {method}") });
        }
        let input = wire::decode(args)?;
        let budget = super::budget(&input, session, None)?;
        let input = serde_json::to_vec(&input).map_err(|e| fault::invalid(e.to_string()))?;
        let mut kept = match self.kept.take() {
            Some(kept) => kept,
            None => Kept::new(&self.pre, self.entry)?,
        };
        let (asks, inbox) = mpsc::channel();
        let next = &mut self.next;
        let running = &mut kept;
        let joined = std::thread::scope(|scope| {
            let job = scope.spawn(move || running.run(&budget, input, asks));
            for ask in inbox {
                let _ = ask.answer.send(answer(session, next, &ask));
            }
            job.join()
        });
        let (logs, outcome) = joined.unwrap_or_else(|_| (Vec::new(), Err(fault::internal("the plugin crashed"))));
        for (level, text) in logs {
            let _ = session.log(level, &text);
        }
        let (status, run) = outcome?;
        self.kept = Some(kept);
        if status != 0 {
            let message = if run.output.trim().is_empty() { format!("the plugin failed (status {status})") } else { run.output };
            return Err(fault::internal(message));
        }
        let result = json!({ "output": run.output, "ui": run.ui, "widget": run.widget });
        serde_json::to_vec(&result).map(|bytes| wire::encode(&bytes)).map_err(|e| fault::invalid(e.to_string()))
    }

    fn event(&mut self, _name: &str, _payload: &[u8], _session: &mut Session<'_>) -> Result<(), Fault> {
        Ok(())
    }
}

fn answer(session: &mut Session<'_>, next: &mut u64, ask: &Ask) -> Result<Value, Fault> {
    *next += 1;
    let id = *next;
    let args = serde_json::to_vec(&ask.args).map_err(|e| fault::invalid(e.to_string()))?;
    session.request(id, &ask.method, wire::encode(&args)).map_err(ipc)?;
    loop {
        let (got, result) = session.reply().map_err(ipc)?;
        if got == id {
            return wire::decode(&result?);
        }
    }
}

fn ipc(error: IpcError) -> Fault {
    match error {
        IpcError::Cancelled => Fault { code: CANCELLED, message: "cancelled".into() },
        other => fault::internal(other.to_string()),
    }
}

type Ctx<'a> = Caller<'a, Data>;

fn charge(caller: &mut Ctx<'_>) -> wasmtime::Result<()> {
    let data = caller.data_mut();
    data.run.calls += 1;
    if data.run.calls > MAX_CALLS {
        data.stop = Some(Stop::Calls);
        return Err(Error::msg("too many host calls"));
    }
    Ok(())
}

fn bytes(caller: &mut Ctx<'_>, ptr: i32, len: i32) -> wasmtime::Result<Vec<u8>> {
    let max = LIMITS.payload_bytes;
    let len = usize::try_from(len).ok().filter(|n| *n <= max).ok_or_else(|| Error::msg(format!("a string is longer than {max} bytes")))?;
    let memory = host::memory(caller).ok_or_else(|| Error::msg("the plugin exports no memory"))?;
    host::read(caller, memory, ptr, len).map_err(|_| Error::msg("a string is out of bounds"))
}

fn text(caller: &mut Ctx<'_>, ptr: i32, len: i32) -> wasmtime::Result<String> {
    String::from_utf8(bytes(caller, ptr, len)?).map_err(|_| Error::msg("a string is not valid UTF-8"))
}

fn ask(caller: &mut Ctx<'_>, method: impl Into<String>, args: Value) -> wasmtime::Result<Result<Value, Fault>> {
    let host = caller.data().run.host.clone().ok_or_else(|| Error::msg("no host is answering"))?;
    let (answer, answered) = mpsc::channel();
    host.send(Ask { method: method.into(), args, answer }).map_err(|_| Error::msg("the host is gone"))?;
    match answered.recv().map_err(|_| Error::msg("the host is gone"))? {
        Err(fault) if fault.code == CANCELLED => {
            caller.data_mut().stop = Some(Stop::Cancelled);
            Err(Error::msg("cancelled"))
        }
        result => Ok(result),
    }
}

fn reply(caller: &mut Ctx<'_>, bytes: Vec<u8>) -> i32 {
    let max = LIMITS.payload_bytes;
    let bytes = if bytes.len() > max { format!("the result is larger than {max} bytes").into_bytes() } else { bytes };
    let len = i32::try_from(bytes.len()).unwrap_or(i32::MAX);
    caller.data_mut().run.reply = bytes;
    len
}

fn status(caller: &mut Ctx<'_>, result: Result<Value, Fault>) -> i32 {
    match result {
        Ok(value) => {
            reply(caller, value.to_string().into_bytes());
            0
        }
        Err(fault) => {
            reply(caller, fault.message.into_bytes());
            1
        }
    }
}

fn parsed(text: &str) -> Result<Value, Fault> {
    serde_json::from_str(text).map_err(|e| fault::invalid(format!("not JSON: {e}")))
}

fn linker(engine: &wasmtime::Engine) -> wasmtime::Result<Linker<Data>> {
    let mut l = Linker::<Data>::new(engine);
    for module in MODULES {
        link(&mut l, module)?;
    }
    Ok(l)
}

fn link(l: &mut Linker<Data>, module: &str) -> wasmtime::Result<()> {
    l.func_wrap(module, "call", |mut c: Ctx<'_>, cp: i32, cl: i32, pp: i32, pl: i32| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        let command = text(&mut c, cp, cl)?;
        let params = text(&mut c, pp, pl)?;
        let params = if params.trim().is_empty() { Ok(json!({})) } else { parsed(&params) };
        let result = match params {
            Ok(params) => ask(&mut c, command, params)?,
            Err(fault) => Err(fault),
        };
        Ok(status(&mut c, result))
    })?;
    l.func_wrap(module, "selection", |mut c: Ctx<'_>| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        match ask(&mut c, SELECTION, Value::Null)? {
            Ok(selection) => Ok(reply(&mut c, selection.to_string().into_bytes())),
            Err(fault) => Err(Error::msg(format!("the selection could not be read: {}", fault.message))),
        }
    })?;
    l.func_wrap(module, "reply_len", |mut c: Ctx<'_>| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        Ok(i32::try_from(c.data().run.reply.len()).unwrap_or(i32::MAX))
    })?;
    l.func_wrap(module, "reply_read", |mut c: Ctx<'_>, ptr: i32, len: i32| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        let memory = host::memory(&mut c).ok_or_else(|| Error::msg("the plugin exports no memory"))?;
        let (memory, data) = memory.data_and_store_mut(&mut c);
        let n = usize::try_from(len).unwrap_or(0).min(data.run.reply.len());
        let start = usize::try_from(ptr).map_err(|_| Error::msg("reply_read out of bounds"))?;
        let dst = start.checked_add(n).and_then(|end| memory.get_mut(start..end)).ok_or_else(|| Error::msg("reply_read out of bounds"))?;
        dst.copy_from_slice(&data.run.reply[..n]);
        Ok(i32::try_from(n).unwrap_or(i32::MAX))
    })?;
    l.func_wrap(module, "log", |mut c: Ctx<'_>, ptr: i32, len: i32| -> wasmtime::Result<()> {
        charge(&mut c)?;
        let Some(room) = c.data_mut().log_room(len) else { return Ok(()) };
        let line = bytes(&mut c, ptr, i32::try_from(room).unwrap_or(0))?;
        c.data_mut().logs.push((Level::Info, String::from_utf8_lossy(&line).into_owned()));
        Ok(())
    })?;
    l.func_wrap(module, "notify", |mut c: Ctx<'_>, ptr: i32, len: i32| -> wasmtime::Result<()> {
        charge(&mut c)?;
        let message: String = text(&mut c, ptr, len)?.chars().filter(|ch| !ch.is_control()).take(NOTIFY_CHARS).collect();
        ask(&mut c, NOTIFY, json!({ "message": message })).map(drop)
    })?;
    l.func_wrap(module, "set_output", |mut c: Ctx<'_>, ptr: i32, len: i32| -> wasmtime::Result<()> {
        charge(&mut c)?;
        c.data_mut().run.output = text(&mut c, ptr, len)?;
        Ok(())
    })?;
    l.func_wrap(module, "ui_show", |mut c: Ctx<'_>, ptr: i32, len: i32| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        let panel = parsed(&text(&mut c, ptr, len)?);
        Ok(match panel {
            Ok(panel) => {
                c.data_mut().run.ui = json!({ "show": panel });
                0
            }
            Err(fault) => status(&mut c, Err(fault)),
        })
    })?;
    l.func_wrap(module, "ui_close", |mut c: Ctx<'_>| -> wasmtime::Result<()> {
        charge(&mut c)?;
        c.data_mut().run.ui = json!("close");
        Ok(())
    })?;
    l.func_wrap(module, "widget_render", |mut c: Ctx<'_>, ptr: i32, len: i32| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        let widget = parsed(&text(&mut c, ptr, len)?);
        Ok(match widget {
            Ok(widget) => {
                c.data_mut().run.widget = widget;
                0
            }
            Err(fault) => status(&mut c, Err(fault)),
        })
    })?;
    l.func_wrap(module, "setting_get", |mut c: Ctx<'_>, kp: i32, kl: i32| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        let key = text(&mut c, kp, kl)?;
        Ok(match ask(&mut c, SETTING_GET, json!({ "key": key }))? {
            Ok(value) if !value.is_null() => status(&mut c, Ok(value)),
            _ => {
                reply(&mut c, Vec::new());
                1
            }
        })
    })?;
    l.func_wrap(module, "setting_set", |mut c: Ctx<'_>, kp: i32, kl: i32, vp: i32, vl: i32| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        let key = text(&mut c, kp, kl)?;
        let result = match parsed(&text(&mut c, vp, vl)?) {
            Ok(value) => ask(&mut c, SETTING_SET, json!({ "key": key, "value": value }))?,
            Err(fault) => Err(fault),
        };
        Ok(match result {
            Ok(_) => 0,
            Err(fault) => status(&mut c, Err(fault)),
        })
    })?;
    l.func_wrap(module, "setting_delete", |mut c: Ctx<'_>, kp: i32, kl: i32| -> wasmtime::Result<()> {
        charge(&mut c)?;
        let key = text(&mut c, kp, kl)?;
        ask(&mut c, SETTING_DELETE, json!({ "key": key })).map(drop)
    })?;
    l.func_wrap(module, "save_file", |mut c: Ctx<'_>, np: i32, nl: i32, mp: i32, ml: i32, dp: i32, dl: i32| -> wasmtime::Result<i32> {
        charge(&mut c)?;
        let name = text(&mut c, np, nl)?;
        let mime = text(&mut c, mp, ml)?;
        let max = LIMITS.payload_bytes / 4;
        if usize::try_from(dl).is_ok_and(|n| n > max) {
            return Ok(status(&mut c, Err(fault::budget(format!("a file to save is limited to {max} bytes, this one has {dl}")))));
        }
        let data = bytes(&mut c, dp, dl)?;
        let result = ask(&mut c, SAVE_FILE, json!({ "name": name, "mime": mime, "data": data }))?;
        Ok(match result {
            Ok(_) => 0,
            Err(fault) => status(&mut c, Err(fault)),
        })
    })?;
    Ok(())
}
