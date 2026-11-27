use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use craft_plugin::{ABI, Pixel};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wasmtime::{
    AsContextMut, Caller, Config, Engine, Extern, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc, UpdateDeadline,
};

use sha2::{Digest, Sha256};

use craft_plugin_helper::wasm_cache;
use scoped_tls_hkt::scoped_thread_local;

use super::pixels::Pixels;
use super::serve::{self, HostCx};
use super::tasks::Slot;
use crate::plugin::{Io, PluginError};
pub(crate) use wasm_cache::{described, keep_described};

const TICK: Duration = Duration::from_millis(50);
const MEMORY_LIMIT: usize = 3 << 30;
const REPLY_LIMIT: usize = 64 << 20;
const TABLE_LIMIT: usize = 4;
const TABLE_ELEMENT_LIMIT: usize = 65_536;

type CallFn = TypedFunc<(u32, u32, u32, u32, u32, u32), ()>;
type AllocFn = TypedFunc<u32, u32>;
type FreeFn = TypedFunc<(u32, u32), ()>;

struct State {
    limits: StoreLimits,
    alloc: Option<AllocFn>,
    deadline: Option<Instant>,
    cancel: Option<Arc<AtomicBool>>,
}

fn engine() -> Result<&'static Engine, PluginError> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config.epoch_interruption(true);
            config.relaxed_simd_deterministic(true);
            let engine = Engine::new(&config).map_err(|e| e.to_string())?;
            let clock = engine.weak();
            std::thread::Builder::new()
                .name("craft-plugin-clock".into())
                .spawn(move || {
                    while let Some(engine) = clock.upgrade() {
                        engine.increment_epoch();
                        std::thread::sleep(TICK);
                    }
                })
                .map_err(|e| e.to_string())?;
            Ok(engine)
        })
        .as_ref()
        .map_err(|e| PluginError::Load(e.clone()))
}

pub(crate) struct WasmModule {
    module: Module,
    linker: Linker<State>,
}

impl WasmModule {
    pub fn load(name: &str, cache: &Path, read: impl FnOnce() -> Result<Vec<u8>, PluginError>) -> Result<WasmModule, PluginError> {
        let engine = engine()?;
        let module = wasm_cache::load(engine, name, cache, || read().map_err(|error| error.to_string())).map_err(PluginError::Load)?;
        let mut linker = Linker::new(engine);
        linker.func_wrap("craft", "host_call", host_call).map_err(load_error)?;
        Ok(WasmModule { module, linker })
    }

    pub fn instantiate(&self) -> Result<WasmGuest, PluginError> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MEMORY_LIMIT)
            .memories(1)
            .instances(1)
            .tables(TABLE_LIMIT)
            .table_elements(TABLE_ELEMENT_LIMIT)
            .build();
        let mut store = Store::new(self.module.engine(), State { limits, alloc: None, deadline: None, cancel: None });
        store.limiter(|state| &mut state.limits);
        store.set_epoch_deadline(ticks(Duration::from_secs(5)));
        let instance = self.linker.instantiate(&mut store, &self.module).map_err(load_error)?;
        let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| missing("memory"))?;
        let abi: TypedFunc<(), u32> = instance.get_typed_func(&mut store, "craft_plugin_abi").map_err(load_error)?;
        let found = abi.call(&mut store, ()).map_err(load_error)?;
        if found != ABI {
            return Err(PluginError::Load(format!("plugin speaks ABI {found}, this app speaks ABI {ABI}")));
        }
        let call: CallFn = instance.get_typed_func(&mut store, "craft_plugin_call").map_err(load_error)?;
        let alloc: AllocFn = instance.get_typed_func(&mut store, "craft_plugin_alloc").map_err(load_error)?;
        let free: FreeFn = instance.get_typed_func(&mut store, "craft_plugin_free").map_err(load_error)?;
        store.data_mut().alloc = Some(alloc.clone());
        let out = alloc.call(&mut store, 8).map_err(load_error)?;
        Ok(WasmGuest { store, memory, call, alloc, free, out, pixels: (0, 0) })
    }
}

pub(crate) struct WasmGuest {
    store: Store<State>,
    memory: Memory,
    call: CallFn,
    alloc: AllocFn,
    free: FreeFn,
    out: u32,
    pixels: (u32, u32),
}

impl WasmGuest {
    pub fn call(
        &mut self,
        request: &[u8],
        io: Io,
        cx: &mut HostCx,
        budget: Duration,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<Vec<u8>, PluginError> {
        if cancel.is_some() {
            self.store.epoch_deadline_callback(called_off_or_late);
            self.store.set_epoch_deadline(1);
        } else {
            self.store.epoch_deadline_trap();
            self.store.set_epoch_deadline(ticks(budget));
        }
        self.store.data_mut().cancel = cancel;
        let reply = self.run(request, io, cx, Instant::now().checked_add(budget));
        self.store.data_mut().cancel = None;
        reply
    }

    pub fn run_task(&mut self, request: &[u8], cx: &mut HostCx, slot: Arc<Slot>) -> Result<Vec<u8>, PluginError> {
        self.store.epoch_deadline_callback(move |_| {
            if slot.overdue() {
                return Err(wasmtime::format_err!("the task was cancelled"));
            }
            Ok(UpdateDeadline::Continue(1))
        });
        self.store.set_epoch_deadline(1);
        self.run(request, Io::None, cx, None)
    }

    fn run(&mut self, request: &[u8], io: Io, cx: &mut HostCx, deadline: Option<Instant>) -> Result<Vec<u8>, PluginError> {
        self.store.data_mut().deadline = deadline;
        let mut respond = |request: &[u8], bulk: &[u8]| {
            let (reply, bulk) = serve::guarded(cx, request, bulk);
            (reply, bulk, std::mem::take(&mut cx.paused))
        };
        let reply = HOST.set(&mut respond, || self.exchange(request, io));
        self.store.data_mut().deadline = None;
        reply.map_err(|e| {
            log::warn!(target: "plugin", "{e:#}");
            PluginError::Trap(e.root_cause().to_string())
        })
    }

    fn exchange(&mut self, request: &[u8], io: Io) -> wasmtime::Result<Vec<u8>> {
        let mut io = Pixels::from(io);
        let (inputs, out_bytes) = io.parts(false);
        let inputs = inputs.map(bytemuck::cast_slice::<Pixel, u8>);
        let pixel_bytes = inputs.iter().map(|part| part.len()).sum::<usize>() + out_bytes;
        let pixels = self.pixel_buffer(pixel_bytes)?;
        let place = self.memory.data_mut(&mut self.store).get_mut(pixels as usize..).and_then(|tail| tail.get_mut(..pixel_bytes));
        let mut place = place.ok_or_else(|| wasmtime::format_err!("the frame does not fit in plugin memory"))?;
        for source in inputs {
            let (dest, rest) = place.split_at_mut(source.len());
            dest.copy_from_slice(source);
            place = rest;
        }
        if io.clear_target() {
            place.fill(0);
        }

        let request_at = self.alloc.call(&mut self.store, len(request)?)?;
        if request_at == 0 {
            wasmtime::bail!("the plugin could not allocate the request");
        }
        self.memory.write(&mut self.store, request_at as usize, request)?;
        self.memory.write(&mut self.store, self.out as usize, &[0; 8])?;
        let args = (0, request_at, len(request)?, pixels, u32::try_from(pixel_bytes)?, self.out);
        self.call.call(&mut self.store, args)?;
        self.free.call(&mut self.store, (request_at, len(request)?))?;

        let mut out = [0u32; 2];
        self.memory.read(&self.store, self.out as usize, bytemuck::cast_slice_mut(&mut out))?;
        let reply = reply_bytes(self.memory.data(&self.store), out)?.to_vec();
        self.free.call(&mut self.store, (out[0], out[1]))?;
        if let Some((skip, output)) = io.written(&reply) {
            let output = bytemuck::cast_slice_mut(output);
            let from = pixels as usize + skip * size_of::<Pixel>();
            let rendered = self.memory.data(&self.store).get(from..).and_then(|tail| tail.get(..output.len()));
            output.copy_from_slice(rendered.ok_or_else(|| wasmtime::format_err!("the frame does not fit in plugin memory"))?);
        }
        Ok(reply)
    }

    fn pixel_buffer(&mut self, bytes: usize) -> wasmtime::Result<u32> {
        let wanted = u32::try_from(bytes)?;
        if self.pixels.1 < wanted {
            if self.pixels.1 > 0 {
                self.free.call(&mut self.store, self.pixels)?;
            }
            self.pixels = (0, 0);
            let at = self.alloc.call(&mut self.store, wanted)?;
            if at == 0 {
                wasmtime::bail!("the plugin could not allocate a {bytes} byte frame");
            }
            self.pixels = (at, wanted);
        }
        Ok(self.pixels.0)
    }
}

type Respond<'a> = dyn FnMut(&[u8], &[u8]) -> (Vec<u8>, serve::Bulk, Duration) + 'a;

scoped_thread_local!(static mut HOST: for<'a> &'a mut Respond<'a>);

fn host_call(mut caller: Caller<'_, State>, _ctx: u32, request: u32, request_len: u32, bulk: u32, bulk_len: u32, out: u32) -> wasmtime::Result<()> {
    let memory = caller.get_export("memory").and_then(Extern::into_memory).ok_or_else(|| wasmtime::format_err!("no memory"))?;
    let slice = |at: u32, len: u32| -> wasmtime::Result<Vec<u8>> {
        let (start, end) = (at as usize, at as usize + len as usize);
        memory.data(&caller).get(start..end).map(<[u8]>::to_vec).ok_or_else(|| wasmtime::format_err!("host call reads outside memory"))
    };
    let request = slice(request, request_len)?;
    let (reply, bulk_out, paused) = match serve::refuse_oversized(&request, bulk_len as usize) {
        Some((reply, bulk_out)) => (reply, bulk_out, Duration::ZERO),
        None if HOST.is_set() => {
            let bulk = slice(bulk, bulk_len)?;
            HOST.with(|respond| respond(&request, &bulk))
        }
        None => {
            let (reply, bulk) = serve::refusal("host calls are only available during a call from the app");
            (reply, bulk, Duration::ZERO)
        }
    };
    if !paused.is_zero()
        && let Some(deadline) = caller.data().deadline.and_then(|deadline| deadline.checked_add(paused))
    {
        caller.data_mut().deadline = Some(deadline);
        if caller.data().cancel.is_none() {
            caller.as_context_mut().set_epoch_deadline(ticks(deadline.saturating_duration_since(Instant::now())));
        }
    }
    if caller.data().deadline.is_some_and(|deadline| Instant::now() > deadline) {
        wasmtime::bail!("the plugin passed its time limit while the host served a call");
    }
    let alloc = caller.data().alloc.clone().ok_or_else(|| wasmtime::format_err!("host call before start"))?;
    let mut place = |bytes: &[u8]| -> wasmtime::Result<[u32; 2]> {
        if bytes.is_empty() {
            return Ok([0, 0]);
        }
        let at = alloc.call(&mut caller, len(bytes)?)?;
        if at == 0 {
            wasmtime::bail!("the plugin could not allocate {} bytes", bytes.len());
        }
        memory.write(&mut caller, at as usize, bytes)?;
        Ok([at, len(bytes)?])
    };
    let [reply_at, reply_len] = place(&reply)?;
    let [bulk_at, bulk_len] = place(bulk_out.bytes())?;
    memory.write(&mut caller, out as usize, bytemuck::cast_slice(&[reply_at, reply_len, bulk_at, bulk_len]))?;
    Ok(())
}

struct DigestHasher(Sha256);

impl Hasher for DigestHasher {
    fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    fn finish(&self) -> u64 {
        0
    }
}

pub(crate) fn name_of(bytes: &[u8]) -> Result<String, PluginError> {
    Ok(cache_name(engine()?, bytes))
}

fn cache_name(engine: &Engine, bytes: &[u8]) -> String {
    let mut hasher = DigestHasher(Sha256::new());
    hasher.write(bytes);
    hasher.write(std::env::consts::ARCH.as_bytes());
    hasher.write(std::env::consts::OS.as_bytes());
    hasher.write(&ABI.to_le_bytes());
    hasher.write(env!("CARGO_PKG_VERSION").as_bytes());
    engine.precompile_compatibility_hash().hash(&mut hasher);
    hasher.0.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn reply_bytes(memory: &[u8], [at, len]: [u32; 2]) -> wasmtime::Result<&[u8]> {
    if len as usize > REPLY_LIMIT {
        wasmtime::bail!(
            "the plugin's reply is {len} bytes; replies over {REPLY_LIMIT} bytes are refused, so return less (a smaller overlay or fewer items)"
        );
    }
    let end = (at as usize).checked_add(len as usize);
    end.and_then(|end| memory.get(at as usize..end)).filter(|_| at != 0).ok_or_else(|| wasmtime::format_err!("the plugin returned no reply"))
}

fn len(bytes: &[u8]) -> wasmtime::Result<u32> {
    Ok(u32::try_from(bytes.len())?)
}

fn called_off_or_late(store: wasmtime::StoreHookState<State>) -> wasmtime::Result<UpdateDeadline> {
    if store.data().cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        wasmtime::bail!("the render was called off");
    }
    if store.data().deadline.is_some_and(|deadline| Instant::now() > deadline) {
        wasmtime::bail!("the plugin passed its time limit");
    }
    Ok(UpdateDeadline::Continue(1))
}

fn ticks(budget: Duration) -> u64 {
    (budget.as_millis() / TICK.as_millis()).max(1) as u64
}

fn load_error(error: wasmtime::Error) -> PluginError {
    PluginError::Load(format!("{error:#}"))
}

fn missing(export: &str) -> PluginError {
    PluginError::Load(format!("the module does not export `{export}`"))
}

#[cfg(test)]
mod tests {
    use super::{KEY_FILE, WasmModule, cache_name, engine, hmac, install_key, reply_bytes, signed_entry};
    use crate::plugin::PluginError;

    fn cached(engine: &wasmtime::Engine, bytes: &[u8], cache: &std::path::Path) -> Result<wasmtime::Module, PluginError> {
        super::cached(engine, &cache_name(engine, bytes), cache, || Ok(bytes.to_vec()))
    }

    const EMPTY: &[u8] = &[0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
    const ONE_IMPORT: &[u8] = &[0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 1, 4, 1, 0x60, 0, 0, 2, 7, 1, 1, b'a', 1, b'b', 0, 0];

    fn tables_module(tables: &[u32]) -> Vec<u8> {
        let mut body = vec![tables.len() as u8];
        for &min in tables {
            body.extend([0x70, 0x00]);
            let mut rest = min;
            loop {
                let byte = (rest & 0x7f) as u8;
                rest >>= 7;
                if rest == 0 {
                    body.push(byte);
                    break;
                }
                body.push(byte | 0x80);
            }
        }
        let mut module = vec![0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 4, body.len() as u8];
        module.extend(body);
        module
    }

    fn instantiate_error(module: &[u8]) -> String {
        let dir = tempfile::tempdir().unwrap();
        match WasmModule::load("tables", dir.path(), || Ok(module.to_vec())).unwrap().instantiate() {
            Ok(_) => panic!("the module has no exports and cannot instantiate"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn a_table_of_100000_elements_is_refused_and_four_small_tables_pass_the_limit() {
        let refused = instantiate_error(&tables_module(&[100_000]));
        assert!(refused.contains("table") && refused.contains("limit"), "{refused}");
        let passed = instantiate_error(&tables_module(&[10, 10, 10, 10]));
        assert!(passed.contains("does not export `memory`"), "{passed}");
        let too_many = instantiate_error(&tables_module(&[1, 1, 1, 1, 1]));
        assert!(too_many.contains("table") && too_many.contains("limit"), "{too_many}");
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_test_case_2() {
        let mac = hmac(b"Jefe", &[b"what do ya ", b"want for nothing?"]);
        let hex: String = mac.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn a_planted_compiled_module_is_recompiled_and_a_signed_one_is_reused() {
        let engine = engine().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join(format!("{}.cwasm", cache_name(engine, EMPTY)));
        std::fs::write(&entry, engine.precompile_module(ONE_IMPORT).unwrap()).unwrap();
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(dir.path().join(KEY_FILE)).unwrap().permissions()) & 0o777, 0o600);
        let signed = std::fs::read(&entry).unwrap();
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
        assert_eq!(std::fs::read(&entry).unwrap(), signed);
    }

    #[test]
    fn a_signed_entry_copied_over_another_plugins_entry_is_recompiled_not_loaded() {
        let engine = engine().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let entry = |bytes: &[u8]| dir.path().join(format!("{}.cwasm", cache_name(engine, bytes)));
        assert_eq!(cached(engine, ONE_IMPORT, dir.path()).unwrap().imports().len(), 1);
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
        std::fs::copy(entry(ONE_IMPORT), entry(EMPTY)).unwrap();
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
    }

    #[test]
    fn an_untouched_entry_is_reused_without_a_rewrite_and_one_with_a_flipped_byte_is_recompiled() {
        let engine = engine().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join(format!("{}.cwasm", cache_name(engine, ONE_IMPORT)));
        cached(engine, ONE_IMPORT, dir.path()).unwrap();
        let (written, body) = (std::fs::metadata(&entry).unwrap().modified().unwrap(), std::fs::read(&entry).unwrap());
        let unread = || Err(PluginError::Load("the wasm was read again".into()));
        assert_eq!(super::cached(engine, &cache_name(engine, ONE_IMPORT), dir.path(), unread).unwrap().imports().len(), 1);
        assert_eq!(std::fs::metadata(&entry).unwrap().modified().unwrap(), written);
        let key = install_key(dir.path()).unwrap();
        let mut corrupted = body.clone();
        corrupted[body.len() / 2] ^= 1;
        let mut file = std::fs::OpenOptions::new().write(true).open(&entry).unwrap();
        std::io::Write::write_all(&mut file, &corrupted).unwrap();
        file.set_modified(written).unwrap();
        drop(file);
        assert!(signed_entry(&key, &entry, super::COMPILED_LIMIT).is_none(), "a corrupted entry was accepted");
        assert_eq!(cached(engine, ONE_IMPORT, dir.path()).unwrap().imports().len(), 1);
        assert!(std::fs::read(&entry).unwrap() == body, "the corrupted entry was not replaced by a fresh compile");
    }

    #[test]
    fn processes_that_make_the_key_at_the_same_time_all_end_up_with_the_one_key_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(16);
        let keys: Vec<_> = std::thread::scope(|scope| {
            let racers: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        install_key(dir.path()).map_err(|e| e.to_string())
                    })
                })
                .collect();
            racers.into_iter().map(|racer| racer.join().unwrap()).collect()
        });
        let on_disk: [u8; 32] = std::fs::read(dir.path().join(KEY_FILE)).unwrap().try_into().unwrap();
        assert_eq!(keys, vec![Ok(on_disk); 16]);
    }

    #[cfg(unix)]
    #[test]
    fn a_key_others_can_read_or_a_link_in_its_place_is_never_used() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KEY_FILE);
        let planted = dir.path().join("planted");
        std::fs::write(&planted, [7u8; 32]).unwrap();
        std::fs::set_permissions(&planted, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&planted, &path).unwrap();
        assert_ne!(install_key(dir.path()).unwrap(), [7u8; 32]);
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, [9u8; 32]).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        assert_ne!(install_key(dir.path()).unwrap(), [9u8; 32]);
        let key = install_key(dir.path()).unwrap();
        assert_eq!(install_key(dir.path()).unwrap(), key);
    }

    #[test]
    fn a_reply_over_the_byte_cap_is_refused_before_it_is_copied() {
        let memory = [7u8; 16];
        assert_eq!(reply_bytes(&memory, [4, 3]).unwrap(), &[7, 7, 7]);
        let refused = reply_bytes(&memory, [4, u32::MAX]).unwrap_err().to_string();
        assert_eq!(
            refused,
            "the plugin's reply is 4294967295 bytes; replies over 67108864 bytes are refused, so return less (a smaller overlay or fewer items)"
        );
        assert_eq!(reply_bytes(&memory, [0, 3]).unwrap_err().to_string(), "the plugin returned no reply");
    }
}
