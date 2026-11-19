use craft_ext_compat::PRELUDES;
use craft_ext_core::classes::{ClassTable, CommandClass};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use craft_ext_core::version::Version;
use craft_ext_runtime::caller::Identity;
use craft_ext_runtime::gate::{self, Activity, Call, Caller, Cx, Grants, Service};
use craft_ext_runtime::host::{AppEvent, AppHost, Command, HookPoint, OpError, OpKind, OpSpec, PixelRegion, SurfaceChange};
use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::{Context, Function, Module, Runtime};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

const GENERATED: &str = include_str!("../../../../photocraft/crates/plugins/classes/photocraft.toml");
const OVERRIDES: &str = include_str!("../../../../photocraft/crates/plugins/classes/overrides.toml");
const READS: [&str; 7] = ["document.info", "documents.list", "layer.list", "layer.get", "selection.get", "channels.list", "history.list"];

fn registry() -> Vec<&'static str> {
    GENERATED.lines().filter_map(|line| line.split('"').nth(1)).collect()
}

fn photocraft_classes() -> ClassTable {
    let ids = registry();
    ClassTable::parse(GENERATED, &ids).unwrap().merge(ClassTable::parse(OVERRIDES, &ids).unwrap())
}

fn document_read(_: &Value) -> Vec<Permission> {
    vec![Permission::parse("document.read:document").unwrap()]
}

#[derive(Clone)]
struct Layer {
    id: u64,
    name: String,
    visible: bool,
    opacity: f64,
    bounds: [i64; 4],
}

struct Doc {
    id: u64,
    name: String,
    width: u64,
    height: u64,
    layers: Vec<Layer>,
    active: u64,
    channels: Vec<String>,
    selection: Option<[i64; 4]>,
    dirty: bool,
}

struct PhotoCraft {
    commands: Vec<Command>,
    classes: ClassTable,
    ops: Vec<OpSpec>,
    docs: Vec<Doc>,
    active: usize,
    next: u64,
    edits: Vec<(String, Value)>,
}

fn invalid(why: &str) -> OpError {
    OpError::invalid(why)
}

impl PhotoCraft {
    fn new(width: u64, height: u64) -> PhotoCraft {
        let commands = registry().into_iter().map(|id| Command { id: id.into(), label: id.into(), params: json!({}) }).collect();
        let ops = READS
            .iter()
            .map(|id| OpSpec {
                id,
                kind: OpKind::Query,
                summary: "",
                args: "{}",
                result: "{}",
                requires: document_read,
                permission_rule: "document.read:document",
            })
            .collect();
        let mut app = PhotoCraft { commands, classes: photocraft_classes(), ops, docs: Vec::new(), active: 0, next: 1, edits: Vec::new() };
        app.open("photo.jpg", width, height);
        app
    }

    fn fresh(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn open(&mut self, name: &str, width: u64, height: u64) {
        let (id, layer) = (self.fresh(), self.fresh());
        let background = Layer { id: layer, name: "Background".into(), visible: true, opacity: 100.0, bounds: [0, 0, width as i64, height as i64] };
        self.docs.push(Doc {
            id,
            name: name.into(),
            width,
            height,
            layers: vec![background],
            active: layer,
            channels: Vec::new(),
            selection: None,
            dirty: false,
        });
        self.active = self.docs.len() - 1;
    }

    fn doc(&mut self) -> Result<&mut Doc, OpError> {
        self.docs.get_mut(self.active).ok_or_else(|| OpError::not_found("document"))
    }

    fn target(&mut self, args: &Value) -> Result<u64, OpError> {
        let doc = self.doc()?;
        let id = args["layer"].as_u64().unwrap_or(doc.active);
        doc.layers.iter().any(|layer| layer.id == id).then_some(id).ok_or_else(|| OpError::not_found("layer"))
    }

    fn layer(&mut self, args: &Value) -> Result<&mut Layer, OpError> {
        let id = self.target(args)?;
        self.doc()?.layers.iter_mut().find(|layer| layer.id == id).ok_or_else(|| OpError::not_found("layer"))
    }

    fn edit(&mut self, id: &str, args: &Value) -> Result<Value, OpError> {
        match id {
            "layer.new.layer" => {
                let layer = self.fresh();
                let doc = self.doc()?;
                let name = args["name"].as_str().map_or_else(|| format!("Layer {}", doc.layers.len()), str::to_owned);
                let opacity = args["opacity"].as_f64().unwrap_or(1.0) * 100.0;
                doc.layers.insert(0, Layer { id: layer, name, visible: true, opacity, bounds: [0, 0, 0, 0] });
                doc.active = layer;
                Ok(json!({ "layer": layer }))
            }
            "layer.duplicate" => {
                let source = self.layer(args)?.clone();
                let layer = self.fresh();
                let doc = self.doc()?;
                doc.layers.insert(0, Layer { id: layer, name: format!("{} copy", source.name), ..source });
                doc.active = layer;
                Ok(json!({ "layer": layer }))
            }
            "layer.delete" => {
                let id = self.target(args)?;
                let doc = self.doc()?;
                doc.layers.retain(|layer| layer.id != id);
                doc.active = doc.layers.first().map_or(0, |layer| layer.id);
                Ok(Value::Null)
            }
            "layer.select" => {
                let id = args["layer"].as_u64().ok_or_else(|| invalid("layer is required"))?;
                let id = self.target(&json!({ "layer": id }))?;
                self.doc()?.active = id;
                Ok(Value::Null)
            }
            "layer.setProps" => {
                let layer = self.layer(args)?;
                if let Some(name) = args["name"].as_str() {
                    layer.name = name.into();
                }
                if let Some(visible) = args["visible"].as_bool() {
                    layer.visible = visible;
                }
                if let Some(opacity) = args["opacity"].as_f64() {
                    layer.opacity = (opacity * 100.0).round();
                }
                Ok(Value::Null)
            }
            "layer.hideLayers" | "layer.showLayers" => {
                self.layer(args)?.visible = id == "layer.showLayers";
                Ok(Value::Null)
            }
            "layer.translate" => {
                let (dx, dy) = (args["dx"].as_i64().ok_or_else(|| invalid("dx"))?, args["dy"].as_i64().ok_or_else(|| invalid("dy"))?);
                let layer = self.layer(args)?;
                layer.bounds[0] += dx;
                layer.bounds[1] += dy;
                Ok(Value::Null)
            }
            "document.activate" => {
                let index = args["document"].as_u64().ok_or_else(|| invalid("document is required"))? as usize;
                if index >= self.docs.len() {
                    return Err(OpError::not_found("document"));
                }
                self.active = index;
                Ok(json!({ "document": index }))
            }
            "file.new" => {
                let name = args["name"].as_str().unwrap_or("Untitled-1").to_owned();
                self.open(&name, args["width"].as_u64().unwrap_or(1920), args["height"].as_u64().unwrap_or(1080));
                Ok(Value::Null)
            }
            "file.close" => {
                match args["save"].as_str() {
                    Some("ask") if self.doc()?.dirty => return Err(invalid("the document has unsaved changes; save it or explicitly discard them")),
                    Some("ask" | "discard") => {}
                    _ => return Err(invalid("`save` must be ask or discard")),
                }
                self.docs.remove(self.active);
                self.active = 0;
                Ok(Value::Null)
            }
            "select.all" => {
                let doc = self.doc()?;
                doc.selection = Some([0, 0, doc.width as i64, doc.height as i64]);
                Ok(Value::Null)
            }
            "select.deselect" => {
                self.doc()?.selection = None;
                Ok(Value::Null)
            }
            "select.rect" => {
                let get = |key: &str| args[key].as_i64().ok_or_else(|| invalid(key));
                let rect = [get("x")?, get("y")?, get("width")?, get("height")?];
                self.doc()?.selection = Some(rect);
                Ok(Value::Null)
            }
            "channel.new" => {
                let doc = self.doc()?;
                let name = args["name"].as_str().map_or_else(|| format!("Alpha {}", doc.channels.len() + 1), str::to_owned);
                doc.channels.push(name);
                Ok(Value::Null)
            }
            "channel.delete" => {
                let name = args["channel"].as_str().ok_or_else(|| invalid("channel"))?.to_owned();
                self.doc()?.channels.retain(|channel| *channel != name);
                Ok(Value::Null)
            }
            "select.inverse" | "filter.blur.gaussianBlur" | "image.adjustments.invert" | "layer.flattenImage" | "layer.mergeVisible" => {
                Ok(Value::Null)
            }
            _ => Err(OpError::not_found(&format!("command {id}"))),
        }
    }

    fn read(&mut self, id: &str, args: &Value) -> Result<Value, OpError> {
        let layer_json = |layer: &Layer| {
            let [x, y, w, h] = layer.bounds;
            json!({ "id": layer.id, "name": layer.name, "kind": "pixel", "parent": null, "visible": layer.visible, "opacity": layer.opacity, "blend": "normal", "bounds": [x, y, w, h] })
        };
        if id == "documents.list" {
            let active = self.active;
            return Ok(self
                .docs
                .iter()
                .enumerate()
                .map(|(index, doc)| json!({ "id": doc.id, "name": doc.name, "width": doc.width, "height": doc.height, "active": index == active }))
                .collect());
        }
        let edits: Vec<String> = self.edits.iter().map(|(id, _)| id.clone()).collect();
        if id == "layer.get" {
            let layer = self.layer(args)?.clone();
            return Ok(layer_json(&layer));
        }
        let doc = self.doc()?;
        Ok(match id {
            "document.info" => {
                json!({ "id": doc.id, "name": doc.name, "width": doc.width, "height": doc.height, "mode": "rgb", "depth": 8, "resolution": 72, "active_layer": doc.active, "layer_count": doc.layers.len(), "has_selection": doc.selection.is_some() })
            }
            "layer.list" => doc.layers.iter().map(layer_json).collect(),
            "selection.get" => {
                json!({ "layers": [doc.active], "active": doc.active, "has_selection": doc.selection.is_some(), "bounds": doc.selection })
            }
            "channels.list" => ["Red", "Green", "Blue"]
                .iter()
                .map(|name| json!({ "name": name, "kind": "color" }))
                .chain(doc.channels.iter().map(|name| json!({ "name": name, "kind": "alpha" })))
                .enumerate()
                .map(|(index, mut entry)| {
                    entry["index"] = json!(index);
                    entry
                })
                .collect(),
            "history.list" => {
                let entries: Vec<String> = std::iter::once("Open".to_owned()).chain(edits).collect();
                json!({ "current": entries.len(), "entries": entries })
            }
            _ => return Err(OpError::not_found(&format!("operation {id}"))),
        })
    }
}

impl AppHost for PhotoCraft {
    type Gpu = ();

    fn commands(&self) -> &[Command] {
        &self.commands
    }

    fn class_table(&self) -> &ClassTable {
        &self.classes
    }

    fn adapter_ops(&self) -> &[OpSpec] {
        &self.ops
    }

    fn run(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        let value = self.edit(id, &args)?;
        if !matches!(id, "file.new" | "file.close" | "document.activate") {
            self.doc()?.dirty = true;
        }
        self.edits.push((id.to_owned(), args));
        Ok(value)
    }

    fn op(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.read(id, &args)
    }

    fn begin(&mut self, _label: &str) -> Result<(), OpError> {
        Ok(())
    }

    fn commit(&mut self) {}

    fn abort(&mut self) {}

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

struct Granted(Vec<Permission>);

impl Grants for Granted {
    fn generation(&self, _plugin: &ExtensionId) -> u64 {
        1
    }

    fn allowed(&self, _plugin: &ExtensionId, permission: &Permission) -> bool {
        self.0.iter().any(|granted| granted.covers(permission))
    }

    fn live(&self, _plugin: &ExtensionId, _version: Version) -> bool {
        true
    }
}

struct World {
    app: PhotoCraft,
    caller: Caller,
    grants: Granted,
    activity: Activity,
    files: BTreeMap<String, Vec<u8>>,
    leases: BTreeMap<u64, Value>,
    wire: Vec<(String, usize)>,
}

impl World {
    fn serve(&mut self, op: &str, args: &Value) -> Result<Value, OpError> {
        let path = || args["path"].as_str().unwrap_or_default().to_owned();
        match op {
            "pixels.read" => {
                let id = self.leases.len() as u64 + 1;
                let width = args["width"].as_u64().ok_or_else(|| invalid("width"))?;
                let height = args["height"].as_u64().ok_or_else(|| invalid("height"))?;
                self.leases
                    .insert(id, json!({ "width": width, "height": height, "stride": width * 4, "format": args["format"], "target": args["target"] }));
                Ok(json!({ "lease": id }))
            }
            "fs.pick" => Ok(json!({ "path": "/Users/me/Exports" })),
            "fs.write" => {
                let data: Vec<u8> =
                    args["data"].as_array().ok_or_else(|| invalid("data"))?.iter().map(|byte| byte.as_u64().unwrap_or_default() as u8).collect();
                let bytes = data.len();
                self.files.insert(path(), data);
                Ok(json!({ "path": path(), "bytes": bytes }))
            }
            "fs.read" => self.files.get(&path()).map(|data| json!({ "data": data })).ok_or_else(|| OpError::not_found(&path())),
            "fs.stat" => self
                .files
                .get(&path())
                .map(|data| json!({ "path": path(), "size": data.len(), "dir": false, "modified": 0 }))
                .ok_or_else(|| OpError::not_found(&path())),
            "fs.list" => {
                let prefix = format!("{}/", path());
                Ok(self
                    .files
                    .keys()
                    .filter_map(|key| key.strip_prefix(&prefix))
                    .map(|name| json!({ "name": name, "dir": false, "link": false }))
                    .collect())
            }
            _ => Err(OpError::not_found(&format!("operation {op}"))),
        }
    }

    fn call(&mut self, op: &str, args: &str) -> String {
        let World { app, caller, grants, activity, .. } = self;
        let mut cx = Cx { caller, grants: &*grants, activity };
        let result = gate::admit(app, &mut cx, op, args.as_bytes()).and_then(|admitted| match admitted.call() {
            Call::Service { service: Service::Pixels | Service::Fs, op, args, .. } => {
                let (op, args) = (*op, args.clone());
                self.serve(op, &args)
            }
            _ => admitted.execute(&mut self.app, &self.grants),
        });
        let reply = match result {
            Ok(value) => json!({ "ok": true, "value": value }).to_string(),
            Err(error) => json!({ "ok": false, "value": error.to_json() }).to_string(),
        };
        self.wire.push((op.to_owned(), reply.len()));
        reply
    }
}

const GLUE: &str = r#"
const leased = new Map();
globalThis.craft = {
  call(op, args) {
    const reply = JSON.parse(globalThis.gateway(op, JSON.stringify(args ?? {})));
    return reply.ok ? Promise.resolve(reply.value) : Promise.reject(Object.assign(new Error(reply.value.message), { code: reply.value.error }));
  },
  batch(steps) {
    return globalThis.craft.call("app.batch", { steps });
  },
  lease(id) {
    if (!leased.has(id)) {
      const layout = JSON.parse(globalThis.layoutOf(id));
      leased.set(id, { ...layout, buffer: new ArrayBuffer(layout.stride * layout.height), writable: false });
    }
    return leased.get(id);
  },
};
globalThis.leased = leased;
"#;

const DRIVER: &str = r#"
import { session } from "craft:ps";
import { require, handle, entrypoints } from "craft:uxp";
globalThis.start = (source) => {
  globalThis.result = undefined;
  session(source, { path: "~/Scripts/port.jsx" }).run().then((r) => { globalThis.result = r; }, (e) => { globalThis.result = { thrown: String(e) }; });
};
const settle = (promise) => {
  globalThis.result = undefined;
  promise.then((value) => { globalThis.result = { value: value ?? null }; }, (e) => { globalThis.result = { error: `${e.name}: ${e.message}` }; });
};
globalThis.uxp = (body) => settle(Promise.resolve().then(() => body(require)));
globalThis.panel = (message) => settle(handle(message));
globalThis.entrypoints = entrypoints;
"#;

struct Ps {
    world: Rc<RefCell<World>>,
    context: Context,
    _runtime: Runtime,
}

impl Ps {
    fn new(width: u64, height: u64, permissions: &[&str]) -> Ps {
        let permissions: Vec<Permission> = permissions.iter().map(|p| Permission::parse(p).unwrap()).collect();
        let caller = Caller {
            plugin: ExtensionId::new("dev.craft.psport").unwrap(),
            version: Version::new(1, 0, 0),
            label: "Ported Photoshop plugin".into(),
            declared: permissions.clone().into(),
            generation: 1,
        };
        let world = World {
            app: PhotoCraft::new(width, height),
            caller,
            grants: Granted(permissions),
            activity: Activity::default(),
            files: BTreeMap::new(),
            leases: BTreeMap::new(),
            wire: Vec::new(),
        };
        let world = Rc::new(RefCell::new(world));
        let runtime = Runtime::new().unwrap();
        let mut resolver = BuiltinResolver::default().with_module("driver");
        let mut loader = BuiltinLoader::default().with_module("driver", DRIVER);
        for (name, source) in PRELUDES {
            resolver = resolver.with_module(format!("craft:{name}"));
            loader = loader.with_module(format!("craft:{name}"), *source);
        }
        runtime.set_loader(resolver, loader);
        let context = Context::full(&runtime).unwrap();
        let (calls, layouts) = (world.clone(), world.clone());
        context.with(|ctx| {
            let gateway = Function::new(ctx.clone(), move |op: String, args: String| calls.borrow_mut().call(&op, &args)).unwrap();
            let layout = Function::new(ctx.clone(), move |id: f64| {
                layouts.borrow().leases.get(&(id as u64)).map_or_else(|| "null".to_owned(), Value::to_string)
            })
            .unwrap();
            ctx.globals().set("gateway", gateway).unwrap();
            ctx.globals().set("layoutOf", layout).unwrap();
            ctx.eval::<(), _>(GLUE).unwrap();
            if Module::import(&ctx, "driver").is_err() {
                panic!("driver: {:?}", ctx.catch());
            }
            while ctx.execute_pending_job() {}
        });
        Ps { world, context, _runtime: runtime }
    }

    fn standard(width: u64, height: u64) -> Ps {
        Ps::new(width, height, &["document.read:document", "document.edit:document", "files.read:picked", "files.write:picked"])
    }

    fn json(&self, expression: &str) -> Value {
        self.context.with(|ctx| {
            if ctx.eval::<(), _>(format!("globalThis.probe = {expression}")).is_err() {
                panic!("{expression}: {:?}", ctx.catch());
            }
            while ctx.execute_pending_job() {}
            let text: String = ctx.eval("JSON.stringify(globalThis.probe ?? null)").unwrap_or_else(|_| panic!("{expression}: {:?}", ctx.catch()));
            serde_json::from_str(&text).unwrap()
        })
    }

    fn settle(&self, call: &str) -> Value {
        self.json(call);
        self.json("globalThis.result")
    }

    fn jsx(&self, source: &str) -> Value {
        self.settle(&format!("start({})", json!(source)))
    }

    fn uxp(&self, body: &str) -> Value {
        self.settle(&format!("uxp(async (require) => {{ {body} }})"))
    }

    fn edits(&self) -> Vec<(String, Value)> {
        self.world.borrow().app.edits.clone()
    }

    fn clear(&self) {
        self.world.borrow_mut().app.edits.clear();
    }
}

#[test]
fn a_ported_jsx_script_edits_photocraft_through_the_dom() {
    let ps = Ps::standard(1920, 1080);
    let source = r#"
var doc = app.activeDocument;
$.writeln(doc.name + " " + doc.width.as("px") + "x" + doc.height + " " + app.documents.length + " " + doc.layers.length);
var sky = doc.artLayers.add();
sky.name = "Sky";
sky.opacity = 40;
sky.visible = false;
sky.translate(10, -5);
$.writeln(doc.layers.length + " " + doc.layers[0].name + " " + doc.activeLayer.name + " " + sky.opacity + " " + sky.visible + " " + sky.bounds[0] + " " + sky.bounds[1]);
var copy = sky.duplicate();
doc.activeLayer = doc.layers.getByName("Background");
$.writeln(copy.name + " " + doc.activeLayer.name);
doc.selection.select([[10, 20], [110, 20], [110, 70], [10, 70]]);
var b = doc.selection.bounds;
$.writeln(b[0].as("px") + "," + b[1].as("px") + "," + b[2].as("px") + "," + b[3].as("px"));
doc.selection.invert();
doc.selection.deselect();
sky.applyGaussianBlur(2.5);
var alpha = doc.channels.add();
$.writeln(doc.channels.length + " " + alpha.name + " " + alpha.kind);
alpha.remove();
copy.remove();
$.writeln(doc.channels.length + " " + doc.layers.length + " " + doc.historyStates.length + " " + doc.historyStates[0].name + " " + doc.activeHistoryState.name);
"#;
    let result = ps.jsx(source);
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(
        result["output"],
        "photo.jpg 1920x1080 1 1\n2 Sky Sky 40 false 10 -5\nSky copy Background\n10,20,110,70\n4 Alpha 1 ChannelType.MASKEDAREA\n3 2 16 Open layer.delete\n"
    );
    let ids: Vec<String> = ps.edits().into_iter().map(|(id, _)| id).collect();
    assert_eq!(
        ids,
        [
            "layer.new.layer",
            "layer.setProps",
            "layer.setProps",
            "layer.hideLayers",
            "layer.translate",
            "layer.duplicate",
            "layer.select",
            "select.rect",
            "select.inverse",
            "select.deselect",
            "layer.select",
            "filter.blur.gaussianBlur",
            "channel.new",
            "channel.delete",
            "layer.delete",
        ]
    );
    assert_eq!(ps.edits()[2].1, json!({ "layer": 4, "opacity": 0.4 }));
    assert_eq!(ps.edits()[7].1, json!({ "x": 10, "y": 20, "width": 100, "height": 50 }));
}

#[test]
fn batch_play_and_execute_action_that_share_a_descriptor_reach_the_same_command() {
    let ps = Ps::standard(1920, 1080);
    let source = r##"
var make = new ActionDescriptor();
var where = new ActionReference();
where.putClass(charIDToTypeID("Lyr "));
make.putReference(charIDToTypeID("null"), where);
var using = new ActionDescriptor();
using.putString(charIDToTypeID("Nm  "), "Glow");
using.putUnitDouble(charIDToTypeID("Opct"), charIDToTypeID("#Prc"), 60);
make.putObject(stringIDToTypeID("using"), charIDToTypeID("Lyr "), using);
var made = executeAction(charIDToTypeID("Mk  "), make, DialogModes.NO);
var blur = new ActionDescriptor();
blur.putUnitDouble(charIDToTypeID("Rds "), charIDToTypeID("#Pxl"), 3.5);
executeAction(stringIDToTypeID("gaussianBlur"), blur, DialogModes.NO);
var ref = new ActionReference();
ref.putEnumerated(charIDToTypeID("Lyr "), charIDToTypeID("Ordn"), charIDToTypeID("Trgt"));
var got = executeActionGet(ref);
$.writeln(made.getInteger(stringIDToTypeID("layerID")) + " " + got.getString(charIDToTypeID("Nm  ")) + " " + got.getUnitDoubleValue(charIDToTypeID("Opct")));
$.writeln(typeIDToStringID(charIDToTypeID("Mk  ")) + " " + (stringIDToTypeID("make") === charIDToTypeID("Mk  ")) + " " + typeIDToCharID(stringIDToTypeID("layer")));
JSON.stringify(make.toJSON());
"##;
    let jsx = ps.jsx(source);
    assert_eq!(jsx["errors"], json!([]), "{jsx}");
    assert_eq!(jsx["output"], "4 Glow 60\nmake true Lyr \n");
    assert_eq!(
        jsx["value"],
        "{\"_target\":[{\"_ref\":\"layer\"}],\"using\":{\"_obj\":\"layer\",\"name\":\"Glow\",\"opacity\":{\"_unit\":\"percentUnit\",\"_value\":60}}}"
    );
    let from_jsx = ps.edits();
    ps.clear();
    let played = ps.uxp(
        r#"
const { core, action } = require("photoshop");
return core.executeAsModal(async () => {
  const [made] = await action.batchPlay([
    { _obj: "make", _target: [{ _ref: "layer" }], using: { _obj: "layer", name: "Glow", opacity: { _unit: "percentUnit", _value: 60 } } },
    { _obj: "gaussianBlur", radius: { _unit: "pixelsUnit", _value: 3.5 } },
  ], {});
  const [got] = await action.batchPlay([{ _obj: "get", _target: [{ _property: "name" }, { _ref: "layer", _id: made.layerID }] }], {});
  return [made, got];
});
"#,
    );
    assert_eq!(played, json!({ "value": [{ "layerID": 5 }, { "name": "Glow" }] }));
    let from_uxp = ps.edits();
    assert_eq!(from_jsx, from_uxp);
    assert_eq!(
        from_uxp,
        [
            ("layer.new.layer".to_owned(), json!({ "name": "Glow", "opacity": 0.6 })),
            ("filter.blur.gaussianBlur".to_owned(), json!({ "radius": 3.5 })),
        ]
    );
}

#[test]
fn imaging_get_pixels_on_a_4k_layer_uses_a_lease_not_json() {
    let ps = Ps::standard(3840, 2160);
    let read = ps.uxp(
        r#"
const { imaging, app, core } = require("photoshop");
const layerID = await core.executeAsModal(async () => app.activeDocument.layers[0].id);
const { imageData, sourceBounds } = await imaging.getPixels({ layerID, componentSize: 8 });
const data = await imageData.getData();
const lent = globalThis.craft.lease(1);
return { width: imageData.width, height: imageData.height, length: data.length, kind: data.constructor.name, shared: data.buffer === lent.buffer, sourceBounds };
"#,
    );
    assert_eq!(
        read,
        json!({ "value": { "width": 3840, "height": 2160, "length": 33177600, "kind": "Uint8Array", "shared": true, "sourceBounds": { "left": 0, "top": 0, "right": 3840, "bottom": 2160 } } })
    );
    let world = ps.world.borrow();
    assert_eq!(world.leases[&1], json!({ "width": 3840, "height": 2160, "stride": 15360, "format": "rgba8", "target": "3" }));
    let pixel_replies: Vec<&(String, usize)> = world.wire.iter().filter(|(op, _)| op.starts_with("pixels.")).collect();
    assert_eq!(pixel_replies.len(), 1);
    assert_eq!(pixel_replies[0].0, "pixels.read");
    assert!(pixel_replies[0].1 < 64, "{pixel_replies:?}");
    assert!(world.wire.iter().all(|(_, size)| *size < 4096), "{:?}", world.wire);
}

#[test]
fn every_command_the_descriptor_table_reaches_is_in_photocraft_s_class_table() {
    let ps = Ps::standard(64, 64);
    let commands = ps.settle("import('craft:ps/descriptors').then((m) => { globalThis.result = m.commands; })");
    let commands: Vec<String> = serde_json::from_value(commands).unwrap();
    let ids = registry();
    let classes = photocraft_classes();
    let refused: Vec<&String> = commands.iter().filter(|id| !ids.contains(&id.as_str()) || classes.class(id) == CommandClass::Never).collect();
    assert_eq!(refused, Vec::<&String>::new());
    assert_eq!(
        commands,
        [
            "channel.delete",
            "channel.new",
            "document.activate",
            "file.close",
            "file.new",
            "filter.blur.gaussianBlur",
            "image.adjustments.invert",
            "layer.delete",
            "layer.duplicate",
            "layer.flattenImage",
            "layer.hideLayers",
            "layer.mergeVisible",
            "layer.new.layer",
            "layer.select",
            "layer.setProps",
            "layer.showLayers",
            "layer.translate",
            "select.all",
            "select.deselect",
            "select.inverse",
            "select.rect",
        ]
    );
}

#[test]
fn unsupported_members_and_unmodal_edits_fail_with_named_errors() {
    let ps = Ps::standard(64, 64);
    let jsx = ps.jsx("app.activeDocument.bogus;");
    assert_eq!(jsx["errors"], json!(["UnsupportedError: Document.bogus is not supported in PhotoCraft's Photoshop DOM"]));
    let jsx = ps.jsx("app.activeDocument.activeHistoryState = app.activeDocument.historyStates[0];");
    assert_eq!(
        jsx["errors"],
        json!([
            "UnsupportedError: Document.activeHistoryState cannot be set: plugins cannot step through PhotoCraft's history in PhotoCraft's Photoshop DOM"
        ])
    );
    let jsx = ps.jsx("executeAction(stringIDToTypeID(\"crystallize\"), new ActionDescriptor(), DialogModes.NO);");
    assert_eq!(jsx["errors"], json!(["UnsupportedError: the action crystallize is not supported in PhotoCraft's Photoshop DOM"]));
    let outside = ps.uxp("return require('photoshop').action.batchPlay([{ _obj: 'invert' }], {});");
    assert_eq!(outside, json!({ "error": "Error: batchPlay changes the document, so it must run inside core.executeAsModal" }));
    let unknown = ps.uxp("return require('photoshop').imaging.encodeImageData({});");
    assert_eq!(unknown, json!({ "error": "UnsupportedError: imaging.encodeImageData is not supported in PhotoCraft's Photoshop DOM" }));
    let fill = ps.uxp(
        "const { app, core } = require('photoshop'); return core.executeAsModal(async () => { app.activeDocument.layers[0].fillOpacity = 50; });",
    );
    assert_eq!(fill, json!({ "error": "UnsupportedError: Layer.fillOpacity is not supported in PhotoCraft's Photoshop DOM" }));
    let id = ps.uxp("const { app } = require('photoshop'); app.activeDocument.id = 9;");
    assert_eq!(id, json!({ "error": "UnsupportedError: Document.id cannot be set in PhotoCraft's Photoshop DOM" }));
    let module = ps.uxp("return require('os');");
    assert_eq!(module, json!({ "error": "UnsupportedError: require('os') is not available in PhotoCraft's Photoshop DOM" }));
    assert_eq!(ps.edits(), Vec::<(String, Value)>::new());
}

#[test]
fn closing_a_changed_document_never_discards_it_unless_told_to() {
    let ps = Ps::standard(64, 64);
    let unsaved = "the document has unsaved changes; save it or explicitly discard them";
    let jsx = ps.jsx("app.activeDocument.artLayers.add(); app.activeDocument.close(SaveOptions.SAVECHANGES);");
    assert_eq!(jsx["errors"], json!(["UnsupportedError: saving a document while closing it is not supported in PhotoCraft's Photoshop DOM"]));
    let jsx = ps.jsx("app.activeDocument.close();");
    assert_eq!(jsx["errors"].as_array().unwrap().len(), 1, "{jsx}");
    assert!(jsx["errors"][0].as_str().unwrap().ends_with(unsaved), "{jsx}");
    let played =
        ps.uxp("const { core, action } = require('photoshop'); return core.executeAsModal(() => action.batchPlay([{ _obj: 'close' }], {}));");
    assert!(played["error"].as_str().unwrap().ends_with(unsaved), "{played}");
    let asked = ps.uxp("const { core, action } = require('photoshop'); return core.executeAsModal(() => action.batchPlay([{ _obj: 'close', saving: { _enum: 'yesNo', _value: 'maybe' } }], {}));");
    assert_eq!(asked, json!({ "error": "UnsupportedError: closing a document with saving maybe is not supported in PhotoCraft's Photoshop DOM" }));
    assert_eq!(ps.world.borrow().app.docs.len(), 1);
    let jsx = ps.jsx("app.activeDocument.close(SaveOptions.DONOTSAVECHANGES); app.documents.length;");
    assert_eq!(jsx["errors"], json!([]), "{jsx}");
    assert_eq!(ps.world.borrow().app.docs.len(), 0);
    let closes: Vec<Value> = ps.edits().into_iter().filter(|(id, _)| id == "file.close").map(|(_, args)| args).collect();
    assert_eq!(closes, [json!({ "save": "discard" })]);
    let clean = Ps::standard(64, 64);
    let jsx = clean.jsx("app.activeDocument.close();");
    assert_eq!(jsx["errors"], json!([]), "{jsx}");
    assert_eq!(clean.edits(), [("file.close".to_owned(), json!({ "save": "ask" }))]);
}

#[test]
fn uxp_storage_with_a_write_only_grant_never_overwrites_a_file_it_cannot_read() {
    let ps = Ps::new(64, 64, &["files.write:picked"]);
    ps.world.borrow_mut().files.insert("/Users/me/Exports/notes.txt".into(), b"keep".to_vec());
    let appended =
        ps.uxp("const { storage } = require('uxp'); return new storage.File('/Users/me/Exports/notes.txt').write(' more', { append: true });");
    assert_eq!(appended["error"].as_str().unwrap().split(": ").take(2).collect::<Vec<_>>(), ["Error", "fs.read"], "{appended}");
    let created = ps
        .uxp("const { storage } = require('uxp'); const folder = await storage.localFileSystem.getFolder(); return folder.createFile('notes.txt');");
    assert_eq!(created["error"].as_str().unwrap().split(": ").take(2).collect::<Vec<_>>(), ["Error", "fs.stat"], "{created}");
    assert_eq!(ps.world.borrow().files["/Users/me/Exports/notes.txt"], b"keep");
}

#[test]
fn uxp_setters_inside_execute_as_modal_flush_through_the_same_table() {
    let ps = Ps::standard(64, 64);
    let result = ps.uxp(
        r#"
const { app, core } = require("photoshop");
return core.executeAsModal(async () => {
  const doc = app.activeDocument;
  const layer = await doc.createLayer({ name: "Ink" });
  layer.name = "Inked";
  layer.opacity = 25;
  layer.visible = false;
  await doc.selection.selectAll();
  return [doc.title, doc.layers.map((l) => `${l.name}:${l.opacity}:${l.visible}`)];
});
"#,
    );
    assert_eq!(result, json!({ "value": ["photo.jpg", ["Inked:25:false", "Background:100:true"]] }));
    let ids: Vec<String> = ps.edits().into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ["layer.new.layer", "layer.setProps", "layer.setProps", "layer.hideLayers", "select.all"]);
}

#[test]
fn uxp_storage_goes_through_fs_with_permission() {
    let ps = Ps::standard(64, 64);
    let result = ps.uxp(
        r#"
const { storage } = require("uxp");
const folder = await storage.localFileSystem.getFolder();
const file = await folder.createFile("notes.txt");
await file.write("hello");
await file.write(" world", { append: true });
const entries = await folder.getEntries();
return [folder.nativePath, await file.read(), entries.map((e) => `${e.name}:${e.isFile}`), new Uint8Array(await file.read({ format: storage.formats.binary })).length];
"#,
    );
    assert_eq!(result, json!({ "value": ["/Users/me/Exports", "hello world", ["notes.txt:true"], 11] }));
    let denied = Ps::new(64, 64, &["document.read:document"]);
    let refused = denied.uxp("const { storage } = require('uxp'); return storage.localFileSystem.getFolder();");
    assert_eq!(refused["error"].as_str().unwrap().split(": ").take(2).collect::<Vec<_>>(), ["Error", "fs.pick"]);
    assert!(denied.world.borrow().files.is_empty());
}

#[test]
fn html_panel_messages_reach_entrypoints_and_the_photoshop_module() {
    let ps = Ps::standard(64, 64);
    ps.json(
        r#"entrypoints.setup({
  panels: { main: { shown: 0, show() { this.shown++; return this.shown; }, invokeMenu(id) { return `menu ${id}`; } } },
})"#,
    );
    assert_eq!(ps.settle("panel({ uxp: 'panel', panel: 'main', event: 'show' })"), json!({ "value": 1 }));
    assert_eq!(ps.settle("panel({ uxp: 'panel', panel: 'main', event: 'invokeMenu', menuId: 'reset' })"), json!({ "value": "menu reset" }));
    let got = ps.settle("panel({ uxp: 'call', module: 'photoshop', path: 'action.batchPlay', args: [[{ _obj: 'get', _target: [{ _ref: 'document', _enum: 'ordinal', _value: 'targetEnum' }] }]] })");
    assert_eq!(
        got,
        json!({ "value": [{ "title": "photo.jpg", "documentID": 2, "width": { "_unit": "pixelsUnit", "_value": 64 }, "height": { "_unit": "pixelsUnit", "_value": 64 }, "resolution": { "_unit": "densityUnit", "_value": 72 }, "numberOfLayers": 1, "depth": 8 }] })
    );
    let hidden = ps.settle("panel({ uxp: 'call', module: 'photoshop', path: 'constructor', args: [] })");
    assert_eq!(hidden, json!({ "error": "UnsupportedError: photoshop.constructor is not supported in PhotoCraft's Photoshop DOM" }));
    assert_eq!(ps.settle("panel({ uxp: 'panel', panel: 'other', event: 'show' })"), json!({ "error": "Error: no panel other was set up" }));
}
