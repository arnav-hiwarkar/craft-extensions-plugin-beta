mod wasm;
mod zip;

pub use wasm::{End, legacy_plugin};

use crate::caller::Identity;
use crate::host::{AppEvent, AppHost, Code, Command, HookPoint, OpError, OpSpec, PixelRegion, SurfaceChange};
use crate::runtime::{BUDGET, Options, Outcome, Runtime};
use craft_ext_core::classes::ClassTable;
use craft_ext_core::id::{AppId, ExtensionId};
use craft_ext_core::manifest::MANIFEST_NAME;
use craft_ext_core::permission::Permission;
use craft_ext_core::tier::Tier;
use craft_ext_ipc::Fault;
use craft_ext_store::Store;
use craft_ext_store::state::Origin;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const APP: &str = "photocraft";
pub const EDIT: &str = "document.edit:document";
const COMMANDS: [&str; 3] = ["layer.add", "layer.count", "debug.panic"];
const CLASSES: &str = "\"layer.add\" = \"edit\"\n\"layer.count\" = \"read\"\n\"debug.panic\" = \"edit\"\n";

pub struct FakeApp {
    pub layers: Vec<String>,
    pub undo: Vec<String>,
    commands: Vec<Command>,
    classes: ClassTable,
    open: Option<(String, usize)>,
}

impl Default for FakeApp {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeApp {
    pub fn new() -> FakeApp {
        let commands = COMMANDS.iter().map(|id| Command { id: (*id).into(), label: (*id).into(), params: json!({}) }).collect();
        let classes = ClassTable::parse(CLASSES, &COMMANDS).unwrap_or_else(|e| panic!("the fake class table is invalid: {e:?}"));
        FakeApp { layers: vec!["Background".into()], undo: Vec::new(), commands, classes, open: None }
    }
}

impl AppHost for FakeApp {
    type Gpu = ();

    fn commands(&self) -> &[Command] {
        &self.commands
    }

    fn class_table(&self) -> &ClassTable {
        &self.classes
    }

    fn adapter_ops(&self) -> &[OpSpec] {
        &[]
    }

    fn run(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        match id {
            "layer.add" => {
                let name = args["name"].as_str().ok_or_else(|| OpError::invalid("layer.add needs a name"))?;
                self.layers.push(name.to_owned());
                Ok(json!(self.layers.len() - 1))
            }
            "layer.count" => Ok(json!(self.layers.len())),
            "debug.panic" => panic!("the fake adapter panicked"),
            _ => Err(OpError::not_found(&format!("command {id}"))),
        }
    }

    fn op(&mut self, id: &str, _args: Value) -> Result<Value, OpError> {
        Err(OpError::not_found(&format!("operation {id}")))
    }

    fn begin(&mut self, label: &str) -> Result<(), OpError> {
        if self.open.is_some() {
            return Err(OpError::new(Code::Internal, "a transaction is already open"));
        }
        self.open = Some((label.to_owned(), self.layers.len()));
        Ok(())
    }

    fn commit(&mut self) {
        if let Some((label, before)) = self.open.take()
            && self.layers.len() != before
        {
            self.undo.push(label);
        }
    }

    fn abort(&mut self) {
        if let Some((_, before)) = self.open.take() {
            self.layers.truncate(before);
        }
    }

    fn read_pixels(&self, _region: &PixelRegion, _into: &mut [u8]) -> Result<(), OpError> {
        Err(OpError::new(Code::Unsupported, "the fake app has no pixels"))
    }

    fn write_pixels(&mut self, _region: &PixelRegion, _from: &[u8]) -> Result<(), OpError> {
        Err(OpError::new(Code::Unsupported, "the fake app has no pixels"))
    }

    fn present(&mut self, _caller: &Identity, _change: SurfaceChange) -> Result<(), OpError> {
        Ok(())
    }

    fn poll_events(&mut self, _into: &mut Vec<AppEvent>) {}

    fn hook_points(&self) -> &[HookPoint] {
        &[]
    }

    fn gpu(&self) -> Option<&()> {
        None
    }
}

pub fn worker() -> PathBuf {
    let built = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("craft-plugin-worker"))).unwrap_or_default();
    std::env::var_os("CRAFT_PLUGIN_WORKER").map_or(built, PathBuf::from)
}

pub fn app() -> AppId {
    AppId::new(APP).unwrap_or_else(|e| panic!("{e:?}"))
}

pub struct Harness {
    root: PathBuf,
    store: Store,
}

impl Default for Harness {
    fn default() -> Self {
        Self::new()
    }
}

impl Harness {
    pub fn new() -> Harness {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("craft-ext-testkit-{}-{n}-{nonce:x}", std::process::id()));
        let store = Store::at(root.join("store"));
        Harness { root, store }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn install(&self, id: &str, module: &[u8], permissions: &[&str]) -> ExtensionId {
        let quoted: Vec<String> = permissions.iter().map(|p| format!("\"{p}\"")).collect();
        let manifest = format!(
            "schema = 2\nid = \"{id}\"\nname = \"Probe\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\nsource = \"https://github.com/example/probe\"\nsummary = \"Runtime probe\"\napps = [\"{APP}\"]\n[[contribution]]\nid = \"run\"\nkind = \"command\"\ncontract = \"app.session@1.0\"\nlabel = \"Run\"\nmodule = \"run.wasm\"\npermissions = [{}]\n",
            quoted.join(", ")
        );
        let archive = zip::stored(&[(MANIFEST_NAME, manifest.as_bytes()), ("run.wasm", module)]);
        let fail = |e: &dyn std::fmt::Display| -> ! { panic!("installing {id} failed: {e}") };
        let installed = self
            .store
            .install_bytes(&archive, Tier::Community, Origin::Catalogue { vendor: "example".into(), repo: "probe".into() })
            .unwrap_or_else(|e| fail(&e));
        let id = installed.manifest.id.clone();
        self.store.set_active(&app(), &id, installed.version).unwrap_or_else(|e| fail(&e));
        for permission in permissions {
            let permission = Permission::parse(permission).unwrap_or_else(|e| fail(&format!("{e:?}")));
            self.store.grant(&app(), &id, permission).unwrap_or_else(|e| fail(&e));
        }
        self.store.set_enabled(&app(), &id, "run", true).unwrap_or_else(|e| fail(&e));
        id
    }

    pub fn options(&self, safe_mode: bool) -> Options {
        Options { store: self.store.root().to_path_buf(), app: app(), worker: worker(), safe_mode, wake: Arc::new(|| {}) }
    }

    pub fn runtime<A: AppHost>(&self, host: A) -> Runtime<A> {
        Runtime::new(host, self.options(false)).unwrap_or_else(|e| panic!("the runtime did not start: {e}"))
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn pump_until<A: AppHost>(runtime: &mut Runtime<A>, limit: Duration, mut done: impl FnMut(&mut Runtime<A>) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        runtime.pump(BUDGET);
        if done(runtime) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

pub fn settle<A: AppHost>(runtime: &mut Runtime<A>, limit: Duration) -> Vec<Outcome> {
    let mut outcomes = Vec::new();
    pump_until(runtime, limit, |runtime| {
        outcomes.extend(runtime.outcomes());
        !outcomes.is_empty()
    });
    outcomes
}

pub struct Pending {
    answer: Receiver<Result<Vec<u8>, Fault>>,
    wire: crate::runtime::wire::Wire,
}

impl Pending {
    pub fn answer(&self) -> Option<Result<Value, OpError>> {
        let answer = self.answer.try_recv().ok()?;
        Some(match answer {
            Ok(bytes) => self.wire.value(&bytes),
            Err(fault) => Err(OpError::new(crate::runtime::code(fault.code), fault.message)),
        })
    }
}

pub fn submit<A: AppHost>(runtime: &Runtime<A>, plugin: &ExtensionId, op: &str, args: &Value) -> Pending {
    match runtime.submit(plugin, op, args) {
        Some((answer, wire)) => Pending { answer, wire },
        None => panic!("{} is not loaded", plugin.as_str()),
    }
}
