use craft_ext_core::classes::ClassTable;
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use craft_ext_core::version::Version;
use craft_ext_runtime::caller::Identity;
use craft_ext_runtime::gate::{self, Activity, Caller, Cx, Grants};
use craft_ext_runtime::host::{AppEvent, AppHost, Code, Command, HookPoint, OpError, OpKind, OpSpec, PixelRegion, SurfaceChange, none};
use serde_json::{Value, json};

fn edit_needed(_: &Value) -> Vec<Permission> {
    vec![perm("document.edit:document")]
}

fn rename_needed(args: &Value) -> Vec<Permission> {
    match args.get("layer") {
        Some(Value::String(_)) => vec![perm("document.edit:document")],
        _ => Vec::new(),
    }
}

static OPS: &[OpSpec] = &[
    OpSpec { id: "node.get", kind: OpKind::Query, summary: "", args: "", result: "", requires: none, permission_rule: "free" },
    OpSpec { id: "node.set", kind: OpKind::Edit, summary: "", args: "", result: "", requires: edit_needed, permission_rule: "document.edit" },
    OpSpec { id: "node.rename", kind: OpKind::Edit, summary: "", args: "", result: "", requires: rename_needed, permission_rule: "document.edit" },
];

struct FakeApp {
    commands: Vec<Command>,
    classes: ClassTable,
    layers: Vec<String>,
    saved: Option<Vec<String>>,
    ran: Vec<String>,
    aborts: usize,
}

impl FakeApp {
    fn new(registered: &[&str], classes: &str) -> Self {
        let commands = registered.iter().map(|id| Command { id: id.to_string(), label: format!("Label {id}"), params: json!({}) }).collect();
        Self {
            commands,
            classes: ClassTable::parse(classes, registered).unwrap(),
            layers: vec!["Background".into()],
            saved: None,
            ran: Vec::new(),
            aborts: 0,
        }
    }

    fn standard() -> Self {
        Self::new(
            &["layer.add", "layer.count", "edit.fail", "script.eval"],
            "\"layer.add\" = \"edit\"\n\"layer.count\" = \"read\"\n\"edit.fail\" = \"edit\"\n\"script.eval\" = \"never\"\n",
        )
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
        OPS
    }

    fn run(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.ran.push(id.to_string());
        match id {
            "layer.add" => {
                let name = args["name"].as_str().ok_or_else(|| OpError::invalid("name"))?.to_string();
                self.layers.push(name.clone());
                Ok(json!({ "layer": { "name": name, "index": self.layers.len() - 1 } }))
            }
            "layer.count" => Ok(json!(self.layers.len())),
            _ => Err(OpError::new(Code::Internal, "the edit failed")),
        }
    }

    fn op(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.ran.push(id.to_string());
        match id {
            "node.set" => {
                self.layers.push(args["name"].as_str().unwrap_or("").to_string());
                Ok(Value::Null)
            }
            _ => Ok(json!(self.layers)),
        }
    }

    fn begin(&mut self, _label: &str) -> Result<(), OpError> {
        self.saved = Some(self.layers.clone());
        Ok(())
    }

    fn commit(&mut self) {
        self.saved = None;
    }

    fn abort(&mut self) {
        self.aborts += 1;
        if let Some(saved) = self.saved.take() {
            self.layers = saved;
        }
    }

    fn read_pixels(&self, _region: &PixelRegion, _into: &mut [u8]) -> Result<(), OpError> {
        Ok(())
    }

    fn write_pixels(&mut self, _region: &PixelRegion, _from: &[u8]) -> Result<(), OpError> {
        Ok(())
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

struct FakeGrants {
    generation: u64,
    granted: Vec<Permission>,
    live: bool,
}

impl Grants for FakeGrants {
    fn generation(&self, _plugin: &ExtensionId) -> u64 {
        self.generation
    }

    fn allowed(&self, _plugin: &ExtensionId, permission: &Permission) -> bool {
        self.granted.iter().any(|granted| granted.covers(permission))
    }

    fn live(&self, _plugin: &ExtensionId, _version: Version) -> bool {
        self.live
    }
}

fn perm(text: &str) -> Permission {
    Permission::parse(text).unwrap()
}

fn caller(declared: &[&str]) -> Caller {
    Caller {
        plugin: ExtensionId::new("dev.craft.probe").unwrap(),
        version: Version::new(1, 0, 0),
        label: "Probe".into(),
        declared: declared.iter().map(|p| perm(p)).collect::<Vec<_>>().into(),
        generation: 7,
    }
}

fn grants(granted: &[&str]) -> FakeGrants {
    FakeGrants { generation: 7, granted: granted.iter().map(|p| perm(p)).collect(), live: true }
}

fn call(app: &mut FakeApp, caller: &Caller, grants: &FakeGrants, activity: &mut Activity, op: &str, args: Value) -> Result<Value, OpError> {
    let mut cx = Cx { caller, grants, activity };
    gate::admit(app, &mut cx, op, args.to_string().as_bytes())?.execute(app, grants)
}

fn reply(result: Result<Value, OpError>) -> Vec<u8> {
    serde_json::to_vec(&result.unwrap_err().to_json()).unwrap()
}

#[test]
fn granted_edit_command_runs_and_is_recorded() {
    let mut app = FakeApp::standard();
    let mut activity = Activity::default();
    let edit = caller(&["document.edit:document"]);
    let result = call(
        &mut app,
        &edit,
        &grants(&["document.edit:document"]),
        &mut activity,
        "app.run",
        json!({ "id": "layer.add", "args": { "name": "Glow" } }),
    );
    assert_eq!(result, Ok(json!({ "layer": { "name": "Glow", "index": 1 } })));
    assert_eq!(app.layers, vec!["Background", "Glow"]);
    let entries: Vec<(&str, &str)> = activity.entries().map(|e| (e.plugin.as_str(), e.op.as_str())).collect();
    assert_eq!(entries, vec![("dev.craft.probe", "app.run layer.add")]);
}

#[test]
fn ungranted_or_undeclared_edit_is_denied_before_run() {
    let mut app = FakeApp::standard();
    let mut activity = Activity::default();
    let args = json!({ "id": "layer.add", "args": { "name": "Glow" } });
    let ungranted =
        call(&mut app, &caller(&["document.edit:document"]), &grants(&["document.read:all"]), &mut activity, "app.run", args.clone()).unwrap_err();
    assert_eq!((ungranted.code as i32, ungranted.message.as_str()), (-2, "permission needed: document.edit:document"));
    let undeclared =
        call(&mut app, &caller(&["document.read:document"]), &grants(&["document.edit:all"]), &mut activity, "app.run", args).unwrap_err();
    assert_eq!((undeclared.code as i32, undeclared.message.as_str()), (-2, "dev.craft.probe does not declare document.edit:document"));
    let adapter = call(&mut app, &caller(&[]), &grants(&[]), &mut activity, "node.set", json!({ "name": "x" })).unwrap_err();
    assert_eq!(adapter.code as i32, -2);
    assert!(app.ran.is_empty());
    assert_eq!(app.layers, vec!["Background"]);
    assert!(activity.is_empty());
}

#[test]
fn never_command_and_unknown_id_give_identical_replies() {
    let mut activity = Activity::default();
    let all = caller(&["document.edit:all"]);
    let granted = grants(&["document.edit:all"]);
    let mut never = FakeApp::standard();
    let mut unknown = FakeApp::new(&["layer.add"], "\"layer.add\" = \"edit\"\n");
    for op in ["app.run", "app.describe"] {
        let args = json!({ "id": "script.eval", "args": { "code": "1" } });
        let refused = reply(call(&mut never, &all, &granted, &mut activity, op, args.clone()));
        let absent = reply(call(&mut unknown, &all, &granted, &mut activity, op, args));
        assert_eq!(refused, absent);
        assert_eq!(refused, br#"{"error":-3,"message":"this app has no command script.eval"}"#.to_vec());
    }
    assert!(never.ran.is_empty());
    let listed = call(&mut never, &all, &granted, &mut activity, "app.commands", json!({})).unwrap();
    let ids: Vec<&str> = listed.as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec!["layer.add", "layer.count", "edit.fail"]);
}

#[test]
fn failing_batch_step_rolls_back_every_earlier_step() {
    let mut app = FakeApp::standard();
    let mut activity = Activity::default();
    let steps = json!({ "steps": [
        { "op": "app.run", "args": { "id": "layer.add", "args": { "name": "One" } } },
        { "op": "node.set", "args": { "name": "Two" } },
        { "op": "app.run", "args": { "id": "edit.fail" } },
    ] });
    let error =
        call(&mut app, &caller(&["document.edit:document"]), &grants(&["document.edit:document"]), &mut activity, "app.batch", steps).unwrap_err();
    assert_eq!((error.code as i32, error.message.as_str()), (-7, "app.batch step 2: the edit failed"));
    assert_eq!(app.ran, vec!["layer.add", "node.set", "edit.fail"]);
    assert_eq!(app.layers, vec!["Background"]);
    assert_eq!(app.aborts, 1);
}

#[test]
fn batch_step_uses_an_earlier_result() {
    let mut app = FakeApp::standard();
    let mut activity = Activity::default();
    let steps = json!({ "steps": [
        { "op": "app.run", "args": { "id": "layer.add", "args": { "name": "Glow" } } },
        { "op": "app.run", "args": { "id": "layer.add", "args": { "name": { "$step": 0, "path": "/layer/name" } } } },
        { "op": "app.run", "args": { "id": "layer.count" } },
    ] });
    let result = call(&mut app, &caller(&["document.edit:document"]), &grants(&["document.edit:document"]), &mut activity, "app.batch", steps);
    assert_eq!(result, Ok(json!([{ "layer": { "name": "Glow", "index": 1 } }, { "layer": { "name": "Glow", "index": 2 } }, 3])));
    assert_eq!(app.saved, None);
    let forward = json!({ "steps": [{ "op": "app.run", "args": { "id": "layer.add", "args": { "name": { "$step": 0 } } } }] });
    let error =
        call(&mut app, &caller(&["document.edit:document"]), &grants(&["document.edit:document"]), &mut activity, "app.batch", forward).unwrap_err();
    assert_eq!((error.code as i32, error.message.as_str()), (-1, "app.batch: step 0 refers to a step that has not run"));
    let entries: Vec<&str> = activity.entries().map(|e| e.op.as_str()).collect();
    assert_eq!(entries, vec!["app.batch 3"]);
}

#[test]
fn stale_generation_dead_plugin_and_oversized_args_are_refused() {
    let mut app = FakeApp::standard();
    let mut activity = Activity::default();
    let edit = caller(&["document.edit:document"]);
    let args = json!({ "id": "layer.count" });
    let stale = FakeGrants { generation: 8, ..grants(&["document.edit:document"]) };
    let error = call(&mut app, &edit, &stale, &mut activity, "app.run", args.clone()).unwrap_err();
    assert_eq!((error.code as i32, error.message.as_str()), (-2, "permissions changed while this was running"));
    let stopped = FakeGrants { live: false, ..grants(&["document.edit:document"]) };
    let error = call(&mut app, &edit, &stopped, &mut activity, "app.run", args).unwrap_err();
    assert_eq!((error.code as i32, error.message.as_str()), (-2, "this plugin has been turned off"));
    let deep = format!("{{\"id\":\"layer.count\",\"args\":{}{}}}", "[".repeat(65), "]".repeat(65));
    let mut cx = Cx { caller: &edit, grants: &grants(&["document.edit:document"]), activity: &mut activity };
    let error = gate::admit(&app, &mut cx, "app.run", deep.as_bytes()).unwrap_err();
    assert_eq!((error.code as i32, error.message.as_str()), (-1, "app.run: the arguments are nested deeper than 64 levels"));
    assert!(app.ran.is_empty());
    assert!(activity.is_empty());
}

#[test]
fn service_ops_derive_their_permission_and_unknown_ops_are_not_found() {
    let mut app = FakeApp::standard();
    let mut activity = Activity::default();
    let none = caller(&[]);
    let nothing = grants(&[]);
    let mut cx = Cx { caller: &none, grants: &nothing, activity: &mut activity };
    assert_eq!(gate::admit(&app, &mut cx, "fs.read", b"{}").unwrap_err().message, "dev.craft.probe does not declare files.read:picked");
    assert_eq!(gate::admit(&app, &mut cx, "pixels.write", b"{}").unwrap_err().code as i32, -2);
    assert_eq!(
        gate::admit(&app, &mut cx, "ui.show", b"{}").unwrap().call(),
        &gate::Call::Service { service: gate::Service::Ui, op: "ui.show", args: json!({}) }
    );
    let missing = gate::admit(&app, &mut cx, "app.erase", b"{}").unwrap_err();
    assert_eq!((missing.code as i32, missing.message.as_str()), (-3, "this app has no operation app.erase"));
    assert_eq!(gate::admit(&app, &mut cx, "node.get", b"{}").unwrap().execute(&mut app, &nothing), Ok(json!(["Background"])));
}

#[test]
fn batch_adapter_step_is_rechecked_after_its_references_are_filled() {
    let mut app = FakeApp::standard();
    let mut activity = Activity::default();
    let steps = json!({ "steps": [
        { "op": "node.get" },
        { "op": "node.rename", "args": { "layer": { "$step": 0, "path": "/0" } } },
    ] });
    let error = call(&mut app, &caller(&[]), &grants(&[]), &mut activity, "app.batch", steps.clone()).unwrap_err();
    assert_eq!((error.code as i32, error.message.as_str()), (-2, "app.batch step 1: dev.craft.probe does not declare document.edit:document"));
    assert_eq!(app.ran, vec!["node.get"]);
    assert_eq!(app.aborts, 1);
    let error = call(&mut app, &caller(&["document.edit:document"]), &grants(&[]), &mut activity, "app.batch", steps.clone()).unwrap_err();
    assert_eq!((error.code as i32, error.message.as_str()), (-2, "app.batch step 1: permission needed: document.edit:document"));
    let edit = caller(&["document.edit:document"]);
    let result = call(&mut app, &edit, &grants(&["document.edit:document"]), &mut activity, "app.batch", steps);
    assert_eq!(result, Ok(json!([["Background"], ["Background"]])));
    assert_eq!(app.ran, vec!["node.get", "node.get", "node.get", "node.rename"]);
}

#[test]
fn fs_pick_derives_its_permission_from_the_mode() {
    let app = FakeApp::standard();
    let mut activity = Activity::default();
    let reader = caller(&["files.read:picked", "files.write:picked"]);
    let read_only = grants(&["files.read:picked"]);
    let mut cx = Cx { caller: &reader, grants: &read_only, activity: &mut activity };
    assert!(gate::admit(&app, &mut cx, "fs.pick", br#"{"mode":"open"}"#).is_ok());
    for args in [&br#"{"mode":"save"}"#[..], br#"{"mode":"folder"}"#, br#"{"mode":"other"}"#, b"{}"] {
        let error = gate::admit(&app, &mut cx, "fs.pick", args).unwrap_err();
        assert_eq!((error.code as i32, error.message.as_str()), (-2, "permission needed: files.write:picked"));
    }
}
