#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_ext_core::classes::ClassTable;
use craft_ext_core::id::ExtensionId;
use craft_ext_core::manifest::MANIFEST_NAME;
use craft_ext_core::manifest::v2::Kind;
use craft_ext_core::tier::Tier;
use craft_ext_core::ui::handles::{CanvasWidget, Overlay};
use craft_ext_core::ui::menu::{MenuItem, MenuPlace};
use craft_ext_core::ui::surface::SurfaceSpec;
use craft_ext_core::ui::tree::Node;
use craft_ext_runtime::caller::Identity;
use craft_ext_runtime::files::Pick;
use craft_ext_runtime::host::{AppEvent, AppHost, Code, Command, HookPoint, OpError, OpSpec, PixelRegion, SurfaceChange};
use craft_ext_runtime::runtime::{Action, ActionKind, BUDGET, Contribution, Runtime};
use craft_ext_runtime::testkit::{self, End, FakeApp, Harness, legacy_plugin, submit};
use craft_ext_store::state::Origin;
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;

#[derive(Default)]
struct Shell {
    app: FakeApp,
    presented: Vec<(ExtensionId, SurfaceChange)>,
    picks: Vec<(ExtensionId, Pick)>,
    chosen: Option<PathBuf>,
}

impl AppHost for Shell {
    type Gpu = ();

    fn commands(&self) -> &[Command] {
        self.app.commands()
    }

    fn class_table(&self) -> &ClassTable {
        self.app.class_table()
    }

    fn adapter_ops(&self) -> &[OpSpec] {
        &[]
    }

    fn run(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.app.run(id, args)
    }

    fn op(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.app.op(id, args)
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

    fn present(&mut self, caller: &Identity, change: SurfaceChange) -> Result<(), OpError> {
        self.presented.push((caller.plugin.clone(), change));
        Ok(())
    }

    fn pick(&mut self, caller: &Identity, mode: Pick, _title: &str) -> Option<PathBuf> {
        self.picks.push((caller.plugin.clone(), mode));
        self.chosen.clone()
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

fn call(runtime: &mut Runtime<Shell>, plugin: &ExtensionId, op: &str, args: Value) -> Result<Value, OpError> {
    let pending = submit(runtime, plugin, op, &args);
    runtime.pump(BUDGET);
    pending.answer().unwrap()
}

fn idle() -> Vec<u8> {
    legacy_plugin(&[], End::Return)
}

#[test]
fn ui_calls_reach_present_once_per_frame_as_the_calling_plugin() {
    let harness = Harness::new();
    let mine = harness.install("org.example.mine", &idle(), &[]);
    let other = harness.install("org.example.other", &idle(), &[]);
    let mut runtime = harness.runtime(Shell::default());
    let label = json!({ "type": "label", "text": "Guides" });
    let overlay = json!({ "widgets": [{ "widget": "point", "id": "centre", "label": "Centre", "at": [4.0, 8.0] }] });
    let menu = json!([{ "command": "run", "label": "Run probe", "place": { "app": ["Plugins", "Probe"] }, "shortcut": "Cmd+Shift+J" }]);
    let show = json!({ "surface": { "surface": "overlay", "key": "guides", "target": "viewport" }, "rev": 1, "tree": label });

    for (op, args) in
        [("ui.show", show), ("ui.overlay", json!({ "surface": "guides", "rev": 2, "overlay": overlay })), ("ui.menu", json!({ "items": menu }))]
    {
        let pending = submit(&runtime, &mine, op, &args);
        runtime.pump(BUDGET);
        assert_eq!(pending.answer(), Some(Ok(Value::Null)), "{op}");
    }

    let tree = Node::parse(&label).unwrap();
    let point = CanvasWidget::Point { id: "centre".into(), label: "Centre".into(), at: [4.0, 8.0] };
    let item = MenuItem {
        command: "run".into(),
        label: "Run probe".into(),
        place: MenuPlace::App(vec!["Plugins".into(), "Probe".into()]),
        shortcut: Some("Cmd+Shift+J".parse().unwrap()),
    };
    assert_eq!(
        runtime.host().presented,
        vec![
            (mine.clone(), SurfaceChange::Show { spec: SurfaceSpec::Overlay { key: "guides".into(), target: "viewport".into() }, rev: 1, tree }),
            (mine.clone(), SurfaceChange::Overlay { key: "guides".into(), rev: 2, overlay: Overlay { ops: vec![], widgets: vec![point] } }),
            (mine.clone(), SurfaceChange::Menu(vec![item])),
        ]
    );

    let stale = call(&mut runtime, &mine, "ui.overlay", json!({ "surface": "guides", "rev": 2, "overlay": {} })).unwrap_err();
    assert_eq!((stale.code, stale.message.as_str()), (Code::Stale, "ui.overlay: revision 2 is not newer than 2"));
    let foreign = call(&mut runtime, &other, "ui.close", json!({ "surface": "guides" })).unwrap_err();
    assert_eq!((foreign.code, foreign.message.as_str()), (Code::NotFound, "this app has no surface guides open for this plugin"));
    let borrowed = json!({ "items": [{ "command": "layer.add", "label": "Add", "place": { "context": "layers" } }] });
    let refused = call(&mut runtime, &other, "ui.menu", borrowed).unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), (Code::Denied, "ui.menu: layer.add is not a contribution of org.example.other"));
    let window = json!({ "surface": { "surface": "window", "key": "w", "title": "W" }, "rev": 1, "tree": { "type": "separator" } });
    let undeclared = call(&mut runtime, &mine, "ui.show", window).unwrap_err();
    assert_eq!((undeclared.code, undeclared.message.as_str()), (Code::Denied, "org.example.mine does not declare ui.window"));
    assert_eq!(call(&mut runtime, &mine, "ui.close", json!({ "surface": "guides" })), Ok(Value::Null));
    assert_eq!(runtime.host().presented.last(), Some(&(mine.clone(), SurfaceChange::Close { key: "guides".into() })));
    assert_eq!(runtime.host().presented.len(), 4);
}

#[test]
fn fs_read_serves_a_picked_file_and_refuses_one_never_picked() {
    let harness = Harness::new();
    let plugin = harness.install("org.example.reader", &idle(), &["files.read:picked"]);
    let folder = harness.root().join("docs");
    std::fs::create_dir_all(&folder).unwrap();
    let (picked, secret) = (folder.join("picked.txt"), folder.join("secret.txt"));
    std::fs::write(&picked, "hi").unwrap();
    std::fs::write(&secret, "no").unwrap();
    let picked = picked.canonicalize().unwrap();
    let mut runtime = harness.runtime(Shell { chosen: Some(picked.clone()), ..Shell::default() });

    let shown = picked.to_string_lossy().into_owned();
    assert_eq!(call(&mut runtime, &plugin, "fs.pick", json!({ "mode": "open", "title": "Open" })), Ok(json!({ "path": shown })));
    assert_eq!(runtime.host().picks, vec![(plugin.clone(), Pick::Open)]);
    assert_eq!(call(&mut runtime, &plugin, "fs.read", json!({ "path": shown })), Ok(json!({ "data": [104, 105] })));
    let refused = call(&mut runtime, &plugin, "fs.read", json!({ "path": secret.canonicalize().unwrap() })).unwrap_err();
    assert_eq!(refused.code, Code::Denied);
    assert!(refused.message.ends_with("secret.txt is outside the files and folders you granted this plugin"), "{}", refused.message);
    let write = call(&mut runtime, &plugin, "fs.write", json!({ "path": shown, "text": "x" })).unwrap_err();
    assert_eq!(write.message, "org.example.reader does not declare files.write:picked");
}

fn install_command_and_panel(harness: &Harness) -> ExtensionId {
    let manifest = format!(
        "schema = 2\nid = \"org.example.kinds\"\nname = \"Kinds\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\nsource = \"https://github.com/example/kinds\"\nsummary = \"Kinds probe\"\napps = [\"{}\"]\n[[contribution]]\nid = \"run\"\nkind = \"command\"\ncontract = \"app.session@1.0\"\nlabel = \"Run\"\nmodule = \"run.wasm\"\n[[contribution]]\nid = \"notes\"\nkind = \"panel\"\ncontract = \"app.session@1.0\"\nlabel = \"Notes\"\nmodule = \"run.wasm\"\n",
        testkit::APP
    );
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in [(MANIFEST_NAME, manifest.into_bytes()), ("run.wasm", idle())] {
        archive.start_file(name, stored).unwrap();
        archive.write_all(&bytes).unwrap();
    }
    let archive = archive.finish().unwrap().into_inner();
    let store = harness.store();
    let installed = store.install_bytes(&archive, Tier::Community, Origin::Catalogue { vendor: "example".into(), repo: "kinds".into() }).unwrap();
    let id = installed.manifest.id.clone();
    store.set_active(&testkit::app(), &id, installed.version).unwrap();
    for contribution in ["run", "notes"] {
        store.set_enabled(&testkit::app(), &id, contribution, true).unwrap();
    }
    id
}

#[test]
fn contributions_report_their_kind_and_command_actions_only_reach_commands() {
    let harness = Harness::new();
    let plugin = install_command_and_panel(&harness);
    let mut runtime = harness.runtime(Shell::default());
    let contribution = |id: &str, label: &str, kind| Contribution { plugin: plugin.clone(), id: id.into(), label: label.into(), kind };
    assert_eq!(runtime.contributions(), vec![contribution("notes", "Notes", Kind::Panel), contribution("run", "Run", Kind::Command)]);
    let action = |contribution: &str, kind| Action { plugin: plugin.clone(), contribution: contribution.into(), kind, payload: json!({}) };
    let refused = runtime.dispatch(action("notes", ActionKind::Command)).unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), (Code::Invalid, "notes is not a contribution that takes command actions"));
    let refused = runtime.dispatch(action("run", ActionKind::Tool)).unwrap_err();
    assert_eq!(refused.message, "run is not a contribution that takes tool actions");
}

#[test]
fn turning_a_plugin_off_retracts_its_surfaces_and_menu() {
    let harness = Harness::new();
    let plugin = harness.install("org.example.mine", &idle(), &[]);
    let mut runtime = harness.runtime(Shell::default());
    let show = json!({ "surface": { "surface": "overlay", "key": "guides", "target": "viewport" }, "rev": 1, "tree": { "type": "separator" } });
    let menu = json!({ "items": [{ "command": "run", "label": "Run", "place": { "app": ["Plugins"] }, "shortcut": "Cmd+Shift+J" }] });
    assert_eq!(call(&mut runtime, &plugin, "ui.show", show), Ok(Value::Null));
    assert_eq!(call(&mut runtime, &plugin, "ui.menu", menu), Ok(Value::Null));
    runtime.host_mut().presented.clear();

    harness.store().set_enabled(&testkit::app(), &plugin, "run", false).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    runtime.pump(BUDGET);
    assert_eq!(
        runtime.host().presented,
        vec![(plugin.clone(), SurfaceChange::Close { key: "guides".into() }), (plugin.clone(), SurfaceChange::Menu(vec![]))]
    );
    runtime.pump(BUDGET);
    assert_eq!(runtime.host().presented.len(), 2);
}

#[test]
fn stopping_all_plugins_retracts_their_surfaces() {
    let harness = Harness::new();
    let plugin = harness.install("org.example.mine", &idle(), &[]);
    let mut runtime = harness.runtime(Shell::default());
    let show = json!({ "surface": { "surface": "overlay", "key": "guides", "target": "viewport" }, "rev": 1, "tree": { "type": "separator" } });
    assert_eq!(call(&mut runtime, &plugin, "ui.show", show), Ok(Value::Null));
    runtime.host_mut().presented.clear();

    runtime.stop_all();
    assert_eq!(runtime.host().presented, vec![(plugin.clone(), SurfaceChange::Close { key: "guides".into() })]);
}

#[test]
fn fs_read_over_the_inline_limit_is_refused_and_ranged_reads_serve_it() {
    let harness = Harness::new();
    let plugin = harness.install("org.example.reader", &idle(), &["files.read:picked"]);
    let folder = harness.root().join("docs");
    std::fs::create_dir_all(&folder).unwrap();
    let large = folder.join("large.bin");
    std::fs::write(&large, vec![7u8; 70_000]).unwrap();
    let large = large.canonicalize().unwrap();
    let mut runtime = harness.runtime(Shell { chosen: Some(large.clone()), ..Shell::default() });
    let shown = large.to_string_lossy().into_owned();
    assert_eq!(call(&mut runtime, &plugin, "fs.pick", json!({ "mode": "open" })), Ok(json!({ "path": shown })));

    for _ in 0..2 {
        let refused = call(&mut runtime, &plugin, "fs.read", json!({ "path": shown })).unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (Code::Budget, "fs.read: 70000 bytes is more than the 65536 a reply carries; fs.read takes an offset and length")
        );
    }
    let tail = call(&mut runtime, &plugin, "fs.read", json!({ "path": shown, "offset": 65_536, "length": 65_536 })).unwrap();
    assert_eq!(tail, json!({ "data": vec![7u8; 70_000 - 65_536] }));
    let head = call(&mut runtime, &plugin, "fs.read", json!({ "path": shown, "offset": 0, "length": 65_536 })).unwrap();
    assert_eq!(head["data"].as_array().map(Vec::len), Some(65_536));
}
