use super::fault::{self, CANCELLED, Fault, NOT_FOUND};
use super::host::{Data, MAX_CALLS, Stop};
use crate::services::Lent;
use craft_ext_ipc::{Cancel, Level};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use wasmtime::{InstancePre, Memory, Store, Trap, TypedFunc, UpdateDeadline, WasmParams, WasmResults};

pub const ABI_VERSION: i32 = 1;
const START_DEADLINE: Duration = Duration::from_secs(10);

pub type Logs = Vec<(Level, String)>;

#[derive(Clone)]
pub struct Budget {
    pub deadline: Instant,
    pub cancel: Cancel,
    pub lent: Lent,
}

pub struct Instance {
    store: Store<Data>,
    instance: wasmtime::Instance,
    memory: Memory,
    alloc: TypedFunc<i32, i32>,
    reset: TypedFunc<(), ()>,
}

pub struct Pool {
    pre: InstancePre<Data>,
    memory_cap: usize,
    idle: Mutex<Vec<Instance>>,
}

impl Pool {
    pub fn new(pre: InstancePre<Data>, memory_cap: usize) -> Pool {
        Pool { pre, memory_cap, idle: Mutex::new(Vec::new()) }
    }

    pub fn with<R>(&self, budget: &Budget, run: impl FnOnce(&mut Instance) -> Result<R, Fault>) -> (Logs, Result<R, Fault>) {
        let idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop();
        let mut instance = match idle.map_or_else(|| Instance::new(&self.pre, self.memory_cap), Ok) {
            Ok(instance) => instance,
            Err(e) => return (Vec::new(), Err(e)),
        };
        begin(&mut instance.store, budget);
        let result = run(&mut instance);
        let logs = std::mem::take(&mut instance.store.data_mut().logs);
        if result.is_ok() {
            self.idle.lock().unwrap_or_else(PoisonError::into_inner).push(instance);
        }
        (logs, result)
    }
}

impl Instance {
    fn new(pre: &InstancePre<Data>, memory_cap: usize) -> Result<Instance, Fault> {
        let mut store = store(pre.module().engine(), memory_cap);
        let instance = pre.instantiate(&mut store).map_err(|e| stopped(&store, &e))?;
        let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| fault::invalid("the plugin exports no memory"))?;
        let abi = typed::<(), i32>(&instance, &mut store, "craft_abi")?;
        let alloc = typed::<i32, i32>(&instance, &mut store, "craft_alloc")?;
        let reset = typed::<(), ()>(&instance, &mut store, "craft_reset")?;
        let version = abi.call(&mut store, ()).map_err(|e| stopped(&store, &e))?;
        if version != ABI_VERSION {
            return Err(fault::invalid(format!("built for plugin ABI {version}; this worker supports {ABI_VERSION}")));
        }
        Ok(Instance { store, instance, memory, alloc, reset })
    }

    pub fn reset(&mut self) -> Result<(), Fault> {
        let reset = self.reset.clone();
        reset.call(&mut self.store, ()).map_err(|e| stopped(&self.store, &e))
    }

    pub fn call<P: WasmParams, R: WasmResults>(&mut self, name: &str, params: P) -> Result<R, Fault> {
        let func = typed::<P, R>(&self.instance, &mut self.store, name)?;
        func.call(&mut self.store, params).map_err(|e| stopped(&self.store, &e))
    }

    pub fn alloc(&mut self, len: usize) -> Result<(i32, usize), Fault> {
        let size = i32::try_from(len).map_err(|_| fault::budget("the plugin used too much memory"))?;
        let alloc = self.alloc.clone();
        let ptr = alloc.call(&mut self.store, size).map_err(|e| stopped(&self.store, &e))?;
        let start = usize::try_from(ptr).ok().filter(|p| *p > 0).ok_or_else(|| fault::budget("the plugin used too much memory"))?;
        if start.checked_add(len).is_none_or(|end| end > self.memory.data_size(&self.store)) {
            return Err(fault::invalid("craft_alloc returned a buffer out of bounds"));
        }
        Ok((ptr, start))
    }

    pub fn scratch(&mut self, bytes: &[u8]) -> Result<i32, Fault> {
        let (ptr, start) = self.alloc(bytes.len())?;
        self.memory_mut()[start..start + bytes.len()].copy_from_slice(bytes);
        Ok(ptr)
    }

    pub fn memory(&self) -> &[u8] {
        self.memory.data(&self.store)
    }

    pub fn memory_mut(&mut self) -> &mut [u8] {
        self.memory.data_mut(&mut self.store)
    }

    pub fn take_result(&mut self) -> Option<Vec<u8>> {
        self.store.data_mut().pending.take()
    }
}

pub fn store(engine: &wasmtime::Engine, memory_cap: usize) -> Store<Data> {
    let mut store = Store::new(engine, Data::new(memory_cap));
    store.limiter(|data| data);
    store.epoch_deadline_callback(|mut state| {
        let data = state.data_mut();
        let stop = if data.cancel.is_cancelled() {
            Stop::Cancelled
        } else if Instant::now() >= data.deadline {
            Stop::Late
        } else {
            return Ok(UpdateDeadline::Continue(1));
        };
        data.stop = Some(stop);
        Ok(UpdateDeadline::Interrupt)
    });
    store.data_mut().begin(Instant::now() + START_DEADLINE, Cancel::default(), Lent::default());
    store.set_epoch_deadline(1);
    store
}

pub fn begin(store: &mut Store<Data>, budget: &Budget) {
    store.data_mut().begin(budget.deadline, budget.cancel.clone(), budget.lent.clone());
    store.set_epoch_deadline(1);
}

fn typed<P: WasmParams, R: WasmResults>(instance: &wasmtime::Instance, store: &mut Store<Data>, name: &str) -> Result<TypedFunc<P, R>, Fault> {
    instance
        .get_typed_func::<P, R>(store, name)
        .map_err(|_| Fault { code: NOT_FOUND, message: format!("the plugin has no export {name} of the ABI {ABI_VERSION} type") })
}

pub fn stopped(store: &Store<Data>, error: &wasmtime::Error) -> Fault {
    match store.data().stop {
        Some(Stop::Cancelled) => Fault { code: CANCELLED, message: "cancelled".into() },
        Some(Stop::Late) => fault::budget("the plugin took too long"),
        Some(Stop::Memory) => fault::budget("the plugin used too much memory"),
        Some(Stop::Calls) => fault::budget(format!("the plugin made more than {MAX_CALLS} host calls")),
        None => match error.downcast_ref::<Trap>() {
            Some(trap) => fault::internal(format!("the plugin crashed: {trap}")),
            None => fault::internal(format!("the plugin crashed: {error}")),
        },
    }
}
