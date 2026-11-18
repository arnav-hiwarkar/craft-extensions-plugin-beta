#[allow(unsafe_code)]
mod cache;
pub(crate) mod fault;
mod host;
mod instance;
mod json;
mod legacy;
mod tiles;

#[cfg(test)]
mod tests;

use crate::services;
use craft_ext_ipc::{Engine, Fault, Session};
use fault::NOT_FOUND;
use instance::{Budget, Logs, Pool};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use wasmtime::Module;

pub const CACHE_ENV: &str = "CRAFT_WORKER_CACHE";
const MAX_MODULE_BYTES: usize = 32 * 1024 * 1024;
const RENDER_MEMORY: usize = 512 * 1024 * 1024;
const SESSION_MEMORY: usize = 64 * 1024 * 1024;
const DEFAULT_DEADLINE_MS: u64 = 10_000;
const MAX_DEADLINE_MS: u64 = 600_000;
const TICK: Duration = Duration::from_millis(5);
const EXPORTS: [&str; 4] = ["memory", "craft_alloc", "craft_reset", "craft_abi"];

pub fn load(_manifest: &[u8], package: &[u8]) -> Result<Box<dyn Engine>, String> {
    let cache = std::env::var_os(CACHE_ENV).map(PathBuf::from);
    let loaded = compile(package, cache.as_deref()).and_then(|(engine, module, _)| -> Result<Box<dyn Engine>, String> {
        if module.get_export("craft_abi").is_some() {
            Ok(Box::new(Wasm::load(&engine, &module)?))
        } else {
            Ok(Box::new(legacy::Legacy::load(&engine, &module)?))
        }
    });
    loaded.map_err(|e| format!("could not load the plugin: {e}"))
}

fn compile(package: &[u8], cache: Option<&Path>) -> Result<(wasmtime::Engine, Module, cache::Origin), String> {
    if package.len() > MAX_MODULE_BYTES {
        return Err(format!("the module is larger than {MAX_MODULE_BYTES} bytes"));
    }
    let engine = engine()?;
    let (module, origin) = cache::module(&engine, cache, package)?;
    Ok((engine, module, origin))
}

struct Wasm {
    render: Pool,
    session: Pool,
}

impl Wasm {
    fn load(engine: &wasmtime::Engine, module: &Module) -> Result<Wasm, String> {
        if let Some(import) = module.imports().find(|i| i.module() != "craft" || !host::IMPORTS.contains(&i.name())) {
            return Err(format!("unknown import {}::{}", import.module(), import.name()));
        }
        if let Some(missing) = EXPORTS.iter().find(|name| module.get_export(name).is_none()) {
            return Err(format!("missing export {missing}"));
        }
        let pre = host::linker(engine)?.instantiate_pre(module).map_err(|e| e.to_string())?;
        let wasm = Wasm { render: Pool::new(pre.clone(), RENDER_MEMORY), session: Pool::new(pre, SESSION_MEMORY) };
        let budget =
            Budget { deadline: Instant::now() + Duration::from_millis(DEFAULT_DEADLINE_MS), cancel: Default::default(), lent: Default::default() };
        wasm.render.with(&budget, |_| Ok(())).1.map_err(|f| f.message)?;
        Ok(wasm)
    }
}

fn engine() -> Result<wasmtime::Engine, String> {
    let mut config = wasmtime::Config::new();
    config.strategy(wasmtime::Strategy::Cranelift).epoch_interruption(true);
    let engine = wasmtime::Engine::new(&config).map_err(|e| e.to_string())?;
    let weak = engine.weak();
    std::thread::Builder::new()
        .name("craft-wasm-epoch".into())
        .spawn(move || {
            while let Some(engine) = weak.upgrade() {
                engine.increment_epoch();
                drop(engine);
                std::thread::sleep(TICK);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(engine)
}

fn budget(args: &Value, session: &mut Session<'_>, target: Option<u64>) -> Result<Budget, Fault> {
    let ms = args.get("deadline_ms").and_then(Value::as_u64).unwrap_or(DEFAULT_DEADLINE_MS).min(MAX_DEADLINE_MS);
    Ok(Budget { deadline: Instant::now() + Duration::from_millis(ms), cancel: session.cancel(), lent: services::lend(session, target)? })
}

fn form(instance: &mut instance::Instance, name: &str, input: Option<&[u8]>) -> Result<Vec<u8>, Fault> {
    instance.reset()?;
    let code = match input {
        Some(bytes) => {
            let ptr = instance.scratch(bytes)?;
            let len = i32::try_from(bytes.len()).map_err(|_| fault::budget("the input is too large"))?;
            instance.call::<(i32, i32), i32>(name, (ptr, len))?
        }
        None => instance.call::<(), i32>(name, ())?,
    };
    if code != 0 {
        return Err(fault::internal(format!("the plugin reported an error ({code})")));
    }
    let result = instance.take_result().ok_or_else(|| fault::invalid("the plugin returned an invalid result: missing craft.result"))?;
    serde_json::from_slice::<Value>(&result).map_err(|e| fault::invalid(format!("the plugin returned an invalid result: {e}")))?;
    Ok(result)
}

fn flush(logs: Logs, session: &mut Session<'_>) {
    for (level, text) in logs {
        let _ = session.log(level, &text);
    }
}

impl Engine for Wasm {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        let args = json::decode(args)?;
        let (logs, result) = match method {
            "filter" => {
                let lease = args.get("lease").and_then(Value::as_u64).ok_or_else(|| fault::invalid("filter needs a lease"))?;
                let budget = budget(&args, session, Some(lease))?;
                let ctx = args.get("ctx").filter(|c| c.is_object()).ok_or_else(|| fault::invalid("filter needs a ctx object"))?;
                let rows = args.get("rows").and_then(Value::as_u64).map(|r| u32::try_from(r).unwrap_or(u32::MAX));
                let buffer = session.buffer(lease).ok_or_else(|| fault::invalid(format!("no lease {lease}")))?;
                let (logs, result) = tiles::filter(&self.render, &tiles::Filter { ctx, rows }, buffer, &budget);
                (logs, result.map(|()| b"null".to_vec()))
            }
            "describe" => self.render.with(&budget(&args, session, None)?, |i| form(i, "craft_describe", None)),
            "update" => {
                let budget = budget(&args, session, None)?;
                let input = serde_json::to_vec(&json!({ "values": args.get("values"), "rev": args.get("rev") }))
                    .map_err(|e| fault::invalid(e.to_string()))?;
                self.render.with(&budget, |i| form(i, "craft_update", Some(&input)))
            }
            _ => return Err(Fault { code: NOT_FOUND, message: format!("this plugin has no method {method}") }),
        };
        flush(logs, session);
        result.map(|json| json::encode(&json))
    }

    fn event(&mut self, name: &str, payload: &[u8], session: &mut Session<'_>) -> Result<(), Fault> {
        let payload = serde_json::to_vec(&json::decode(payload)?).map_err(|e| fault::invalid(e.to_string()))?;
        let budget = budget(&Value::Null, session, None)?;
        let (logs, result) = self.session.with(&budget, |instance| {
            instance.reset()?;
            let ptr = instance.scratch(&payload)?;
            let len = i32::try_from(payload.len()).map_err(|_| fault::budget("the event is too large"))?;
            match instance.call::<(i32, i32), i32>("craft_event", (ptr, len))? {
                0 => Ok(()),
                code => Err(fault::internal(format!("the plugin reported an error ({code}) for {name}"))),
            }
        });
        flush(logs, session);
        result
    }
}
