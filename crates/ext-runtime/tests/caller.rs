#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_ext_core::classes::ClassTable;
use craft_ext_core::contract::Provided;
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::{DocScope, Permission};
use craft_ext_core::ui::Node;
use craft_ext_core::version::Version;
use craft_ext_ipc::Fault;
use craft_ext_runtime::caller::Identity;
use craft_ext_runtime::host::{AppEvent, AppHost, Code, Command, HookPoint, OpError, OpKind, OpSpec, PixelRegion};
use craft_ext_runtime::runtime::{Action, ActionKind, BUDGET};
use craft_ext_runtime::supervisor::{Config, Context, Key, Plugin, Process, Serve, Supervisor};
use craft_ext_runtime::testkit::{self, EDIT, End, FakeApp, Harness, legacy_plugin, pump_until, submit};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(20);

fn edit(_: &Value) -> Vec<Permission> {
    vec![Permission::DocumentEdit(DocScope::Document)]
}

static OPS: [OpSpec; 2] = [
    OpSpec { id: "project.data.get", kind: OpKind::Query, summary: "", args: "{key}", result: "value", requires: edit, permission_rule: "" },
    OpSpec { id: "project.data.set", kind: OpKind::Edit, summary: "", args: "{key,value}", result: "null", requires: edit, permission_rule: "" },
];

#[derive(Default)]
struct DataApp {
    app: FakeApp,
    data: BTreeMap<(String, String), Value>,
    callers: Vec<Identity>,
}

impl AppHost for DataApp {
    type Gpu = ();

    fn commands(&self) -> &[Command] {
        self.app.commands()
    }

    fn class_table(&self) -> &ClassTable {
        self.app.class_table()
    }

    fn adapter_ops(&self) -> &[OpSpec] {
        &OPS
    }

    fn run(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.app.run(id, args)
    }

    fn op(&mut self, id: &str, _args: Value) -> Result<Value, OpError> {
        Err(OpError::new(Code::Unsupported, format!("{id} needs the calling plugin")))
    }

    fn op_as(&mut self, caller: &Identity, id: &str, args: Value) -> Result<Value, OpError> {
        self.callers.push(caller.clone());
        let key = (caller.plugin.as_str().to_owned(), args["key"].as_str().unwrap_or_default().to_owned());
        match id {
            "project.data.set" => {
                self.data.insert(key, args["value"].clone());
                Ok(Value::Null)
            }
            _ => Ok(self.data.get(&key).cloned().unwrap_or(Value::Null)),
        }
    }

    fn begin(&mut self, label: &str) -> Result<(), OpError> {
        self.app.begin(label)
    }

    fn commit(&mut self) {
        self.app.commit();
    }

    fn abort(&mut self) {
        self.app.abort();
    }

    fn read_pixels(&self, region: &PixelRegion, into: &mut [u8]) -> Result<(), OpError> {
        self.app.read_pixels(region, into)
    }

    fn write_pixels(&mut self, region: &PixelRegion, from: &[u8]) -> Result<(), OpError> {
        self.app.write_pixels(region, from)
    }

    fn present(&mut self, plugin: &ExtensionId, surface: &str, tree: Node) -> Result<(), OpError> {
        self.app.present(plugin, surface, tree)
    }

    fn poll_events(&mut self, into: &mut Vec<AppEvent>) {
        self.app.poll_events(into);
    }

    fn hook_points(&self) -> &[HookPoint] {
        &[]
    }

    fn gpu(&self) -> Option<&()> {
        None
    }
}

fn set(key: &str, value: Value, spoofed: Option<&str>) -> (&'static str, Value) {
    let mut args = json!({ "key": key, "value": value });
    if let Some(plugin) = spoofed {
        args["plugin"] = json!(plugin);
    }
    ("project.data.set", args)
}

#[test]
fn project_data_set_reaches_the_adapter_as_its_own_plugin_and_never_another() {
    let harness = Harness::new();
    let mine = harness.install("org.example.mine", &legacy_plugin(&[set("theme", json!("dark"), None)], End::Return), &[EDIT]);
    let other = harness.install("org.example.other", &legacy_plugin(&[set("theme", json!("light"), Some("org.example.mine"))], End::Return), &[EDIT]);
    let mut runtime = harness.runtime(DataApp::default());
    for plugin in [&mine, &other] {
        runtime.dispatch(Action { plugin: plugin.clone(), contribution: "run".into(), kind: ActionKind::Command, payload: json!({}) }).unwrap();
    }
    let mut outcomes = Vec::new();
    assert!(pump_until(&mut runtime, LIMIT, |runtime| {
        outcomes.extend(runtime.outcomes());
        outcomes.len() == 2
    }));
    assert!(outcomes.iter().all(|outcome| outcome.result.is_ok()), "{outcomes:?}");
    let stored: Vec<_> = runtime.host().data.iter().map(|((plugin, key), value)| (plugin.as_str(), key.as_str(), value.clone())).collect();
    assert_eq!(stored, vec![("org.example.mine", "theme", json!("dark")), ("org.example.other", "theme", json!("light"))]);
    let mut callers = runtime.host().callers.clone();
    callers.sort_by(|a, b| a.plugin.cmp(&b.plugin));
    let identity = |plugin: &ExtensionId| Identity {
        plugin: plugin.clone(),
        name: "Probe".into(),
        contribution: Some("run".into()),
        contributions: vec!["run".into()],
        granted: vec![Permission::parse(EDIT).unwrap()],
    };
    assert_eq!(callers, vec![identity(&mine), identity(&other)]);
    let read = submit(&runtime, &other, "project.data.get", &json!({ "key": "theme" }));
    runtime.pump(BUDGET);
    assert_eq!(read.answer(), Some(Ok(json!("light"))));
    assert_eq!(runtime.host().callers.last().map(|caller| caller.contribution.clone()), Some(None));
}

struct Seen(Mutex<Vec<(String, Value)>>);

impl Serve for Seen {
    fn serve(&self, _: &Key, method: &str, args: &[u8]) -> Result<Vec<u8>, Fault> {
        let skip = match args.first() {
            Some(0x40..=0x57) => 1,
            Some(0x58) => 2,
            Some(0x59) => 3,
            _ => args.len(),
        };
        let json = serde_json::from_slice(&args[skip..]).unwrap_or(Value::Null);
        self.0.lock().unwrap().push((method.to_owned(), json));
        Ok(b"\x44null".to_vec())
    }
}

fn helper() -> PathBuf {
    let path = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("craft-native-hello");
    assert!(
        path.exists(),
        "the native helper is missing at {}; build it with `lcargo run -p craft-ext-worker --bin craft-native-hello`",
        path.display()
    );
    path
}

#[test]
fn a_native_helper_is_sent_hello_at_launch_and_then_serves_an_action() {
    let harness = Harness::new();
    let id = harness.install("org.example.native", &legacy_plugin(&[], End::Return), &[]);
    harness.store().set_full_access(&testkit::app(), &id, true).unwrap();
    let seen = Arc::new(Seen(Mutex::new(Vec::new())));
    let provided = Provided::new(&[("photocraft.session", 1, 0)]);
    let supervisor =
        Supervisor::new(Config { worker: testkit::worker(), store: harness.store().clone(), app: testkit::app(), provided, serve: seen.clone() });
    let (package, data) = (harness.root().join("package"), harness.root().join("data"));
    std::fs::create_dir_all(&package).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let plugin = Plugin { key: Key { id, version: Version::new(1, 0, 0) }, package, data, process: Process::Native { exe: helper() } };
    let action = json!({ "contribution": "stamp", "kind": "command", "payload": {} }).to_string();
    let args = [&[0x58, u8::try_from(action.len()).unwrap()][..], action.as_bytes()].concat();
    assert_eq!(supervisor.call(&plugin, Context::Command, "run", &args), Ok(b"\x44null".to_vec()));
    let seen = seen.0.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![("hello.seen".to_owned(), json!({ "app": "photocraft", "contracts": [["photocraft.session", "1.0"]], "command": "stamp" }))]
    );
}
