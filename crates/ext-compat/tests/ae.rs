use craft_ext_compat::{CEP_PAGE, PRELUDES};
use craft_ext_core::classes::{ClassTable, CommandClass};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use craft_ext_core::version::Version;
use craft_ext_runtime::caller::Identity;
use craft_ext_runtime::gate::{self, Activity, Caller, Cx, Grants};
use craft_ext_runtime::host::{AppEvent, AppHost, Code, Command, HookPoint, OpError, OpSpec, PixelRegion, SurfaceChange};
use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::{Context, Function, Module, Runtime};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

const GENERATED: &str = include_str!("../../../../effectcraft/crates/plugins/classes/effectcraft.toml");
const OVERRIDES: &str = include_str!("../../../../effectcraft/crates/plugins/classes/overrides.toml");
const LABEL: &str = "Ported AE script";

fn registry() -> Vec<&'static str> {
    GENERATED.lines().filter_map(|line| line.split('"').nth(1)).collect()
}

fn effectcraft_classes() -> ClassTable {
    let ids = registry();
    ClassTable::parse(GENERATED, &ids).unwrap().merge(ClassTable::parse(OVERRIDES, &ids).unwrap())
}

struct Prop {
    uid: u64,
    path: String,
    name: String,
    matched: String,
    kind: &'static str,
    options: &'static [&'static str],
    value: Value,
    keys: Vec<(f64, Value)>,
    expression: Option<String>,
}

impl Prop {
    fn new(uid: u64, path: &str, name: &str, matched: &str, kind: &'static str, value: Value) -> Prop {
        Prop { uid, path: path.into(), name: name.into(), matched: matched.into(), kind, options: &[], value, keys: Vec::new(), expression: None }
    }
}

struct Layer {
    id: u64,
    name: String,
    kind: &'static str,
    out: f64,
    parent: Option<u64>,
    props: Vec<Prop>,
    effects: Vec<(u64, String, String)>,
    markers: Vec<Value>,
}

struct Comp {
    id: u64,
    name: String,
    width: u64,
    height: u64,
    duration: f64,
    rate: f64,
    parent: Option<u64>,
    layers: Vec<Layer>,
    markers: Vec<Value>,
}

#[derive(Default)]
struct EffectCraft {
    commands: Vec<Command>,
    classes: ClassTable,
    comps: Vec<Comp>,
    folders: Vec<(u64, String, Option<u64>)>,
    selected: Vec<u64>,
    queue: Vec<(u64, u64, bool)>,
    next: u64,
    open: Option<bool>,
    undo: Vec<String>,
    edits: Vec<String>,
}

fn missing(what: &str) -> OpError {
    OpError::not_found(what)
}

fn number(args: &Value, key: &str) -> Result<f64, OpError> {
    args[key].as_f64().ok_or_else(|| OpError::invalid(format!("{key} must be a number")))
}

fn object_id(args: &Value, key: &str) -> Result<u64, OpError> {
    args[key].as_u64().ok_or_else(|| OpError::invalid(format!("{key} must be an id")))
}

fn sample(prop: &Prop, time: Option<f64>) -> Value {
    match (time, prop.keys.first()) {
        (_, None) => prop.value.clone(),
        (None, Some(_)) => prop.value.clone(),
        (Some(t), Some(first)) => prop.keys.iter().rev().find(|(at, _)| *at <= t).unwrap_or(first).1.clone(),
    }
}

fn layer_json(layer: &Layer, index: usize) -> Value {
    json!({ "id": layer.id, "index": index, "name": layer.name, "type": layer.kind, "in": 0.0, "out": layer.out, "start": 0.0, "stretch": 100.0, "parent": layer.parent })
}

fn options_json(prop: &Prop) -> Value {
    prop.options.iter().enumerate().map(|(value, label)| json!({ "value": value, "label": label })).collect()
}

fn prop_json(prop: &Prop) -> Value {
    let mut node = json!({ "path": prop.path, "uid": prop.uid, "match": prop.matched, "name": prop.name, "type": prop.kind, "value": prop.value });
    if !prop.keys.is_empty() {
        node["keys"] = prop.keys.iter().map(|(time, value)| json!({ "time": time, "value": value, "in": "linear", "out": "linear" })).collect();
    }
    if let Some(text) = &prop.expression {
        node["expression"] = json!(text);
    }
    if !prop.options.is_empty() {
        node["options"] = options_json(prop);
    }
    node
}

fn group_json(layer: &Layer, path: &str, uid: u64, matched: &str, name: &str) -> Value {
    let prefix = format!("{path}/");
    let children: Vec<Value> = layer.props.iter().filter(|prop| prop.path.starts_with(&prefix)).map(prop_json).collect();
    json!({ "path": path, "uid": uid, "match": matched, "name": name, "enabled": true, "children": children })
}

impl EffectCraft {
    fn new() -> EffectCraft {
        let commands = registry().into_iter().map(|id| Command { id: id.into(), label: id.into(), params: json!({}) }).collect();
        EffectCraft { commands, classes: effectcraft_classes(), next: 1, ..EffectCraft::default() }
    }

    fn fresh(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn comp(&mut self, args: &Value) -> Result<&mut Comp, OpError> {
        let wanted = object_id(args, "comp")?;
        self.comps.iter_mut().find(|comp| comp.id == wanted).ok_or_else(|| missing("comp"))
    }

    fn layer(&mut self, args: &Value) -> Result<&mut Layer, OpError> {
        let wanted = args["layer"].as_u64().or_else(|| args["layers"][0].as_u64()).ok_or_else(|| OpError::invalid("layer must be an id"))?;
        self.comp(args)?.layers.iter_mut().find(|layer| layer.id == wanted).ok_or_else(|| missing("layer"))
    }

    fn prop(&mut self, args: &Value) -> Result<&mut Prop, OpError> {
        let path = args["path"].as_str().unwrap_or_default().to_owned();
        self.layer(args)?.props.iter_mut().find(|prop| prop.path == path).ok_or_else(|| missing("property"))
    }

    fn markers(&mut self, args: &Value) -> Result<&mut Vec<Value>, OpError> {
        if args.get("layer").is_some() { Ok(&mut self.layer(args)?.markers) } else { Ok(&mut self.comp(args)?.markers) }
    }

    fn add_layer(&mut self, args: &Value, kind: &'static str, name: String) -> Result<Value, OpError> {
        let layer = self.fresh();
        let mut props = vec![
            Prop::new(self.fresh(), "transform/position", "Position", "ADBE Position", "vec2", json!([50, 50])),
            Prop::new(self.fresh(), "transform/opacity", "Opacity", "ADBE Opacity", "scalar", json!(100)),
        ];
        if kind == "Text" {
            props.push(Prop::new(self.fresh(), "text/sourceText", "Source Text", "ADBE Text Document", "text", json!(name)));
        }
        let comp = self.comp(args)?;
        let out = comp.duration;
        comp.layers.insert(0, Layer { id: layer, name, kind, out, parent: None, props, effects: Vec::new(), markers: Vec::new() });
        Ok(json!({ "layer": layer }))
    }

    fn apply_effect(&mut self, args: &Value) -> Result<Value, OpError> {
        let name = args["effect"].as_str().unwrap_or_default().to_owned();
        if name != "Test Effect" {
            return Err(OpError::invalid(format!("unknown effect `{name}`")));
        }
        let ids: Vec<u64> = (0..5).map(|_| self.fresh()).collect();
        let layer = self.layer(args)?;
        let path = format!("effects/#{}", layer.effects.len() + 1);
        let at = |leaf: &str| format!("{path}/{leaf}");
        let mut mode = Prop::new(ids[1], &at("mode"), "Mode", "mode", "enum", json!(0));
        mode.options = &["Normal", "Add", "Screen"];
        layer.props.extend([
            Prop::new(ids[2], &at("color"), "Color", "color", "color", json!([1.0, 0.0, 0.0, 1.0])),
            mode,
            Prop::new(ids[3], &at("layer"), "Layer", "layer", "layer", Value::Null),
            Prop::new(ids[4], &at("path"), "Path", "path", "path", json!({ "vertices": [] })),
        ]);
        layer.effects.push((ids[0], path.clone(), name));
        Ok(json!({ "effects": [ids[0]], "paths": [path], "effect": "ec.test" }))
    }

    fn tree(layer: &Layer, index: usize) -> Value {
        let mut groups = vec![group_json(layer, "transform", 1, "ADBE Transform Group", "Transform")];
        if layer.kind == "Text" {
            groups.push(group_json(layer, "text", 2, "ADBE Text Properties", "Text"));
        }
        let effects: Vec<Value> = layer.effects.iter().map(|(uid, path, name)| group_json(layer, path, *uid, name, name)).collect();
        groups.push(json!({ "path": "effects", "uid": 3, "match": "ADBE Effect Parade", "name": "Effects", "enabled": true, "children": effects }));
        let mut tree = layer_json(layer, index);
        tree["properties"] = json!({ "path": "", "uid": 0, "match": "", "name": "", "enabled": true, "children": groups });
        tree
    }

    fn read(&mut self, id: &str, args: &Value) -> Result<Value, OpError> {
        match id {
            "project.summary" => {
                let mut items: Vec<Value> = self.comps.iter().map(|comp| json!({ "id": comp.id, "name": comp.name, "type": "Composition", "label": "None", "parent": comp.parent, "size": [comp.width, comp.height], "duration": comp.duration, "layers": comp.layers.len(), "frameRate": comp.rate })).collect();
                items.extend(
                    self.folders
                        .iter()
                        .map(|(id, name, parent)| json!({ "id": id, "name": name, "type": "Folder", "label": "None", "parent": parent })),
                );
                Ok(json!({ "items": items, "activeComp": self.comps.first().map(|comp| comp.id), "selectedLayers": self.selected }))
            }
            "comp.info" => {
                let comp = self.comp(args)?;
                Ok(json!({
                    "id": comp.id, "name": comp.name, "width": comp.width, "height": comp.height, "frameRate": comp.rate, "duration": comp.duration,
                    "workArea": [0.0, comp.duration], "background": [0, 0, 0],
                    "layers": comp.layers.iter().enumerate().map(|(i, layer)| layer_json(layer, i + 1)).collect::<Vec<_>>(),
                }))
            }
            "layer.tree" => {
                let comp = self.comp(args)?;
                let wanted = object_id(args, "layer")?;
                let (index, layer) = comp.layers.iter().enumerate().find(|(_, layer)| layer.id == wanted).ok_or_else(|| missing("layer"))?;
                Ok(EffectCraft::tree(layer, index + 1))
            }
            "prop.get" => {
                let time = args["time"].as_f64();
                let prop = self.prop(args)?;
                let value = sample(prop, time);
                let mut reply = json!({ "value": value, "evaluated": value, "keys": prop.keys.len(), "type": prop.kind });
                if !prop.options.is_empty() {
                    reply["options"] = options_json(prop);
                }
                Ok(reply)
            }
            "markers.list" => Ok(Value::Array(self.markers(args)?.clone())),
            "renderQueue.list" => Ok(json!({
                "items": self.queue.iter().map(|(item, comp, render)| json!({ "id": item, "comp": comp, "render": render })).collect::<Vec<_>>(),
                "rendering": false,
            })),
            _ => Err(OpError::new(Code::Unsupported, format!("the test app does not read {id}"))),
        }
    }

    fn edit(&mut self, id: &str, args: &Value) -> Result<Value, OpError> {
        match id {
            "comp.new" => {
                let comp = self.fresh();
                self.comps.push(Comp {
                    id: comp,
                    name: args["name"].as_str().unwrap_or_default().into(),
                    width: id_or(args, "width"),
                    height: id_or(args, "height"),
                    duration: number(args, "duration")?,
                    rate: number(args, "frameRate")?,
                    parent: None,
                    layers: Vec::new(),
                    markers: Vec::new(),
                });
                Ok(json!({ "comp": comp }))
            }
            "project.newFolder" => {
                let folder = self.fresh();
                self.folders.push((folder, args["name"].as_str().unwrap_or_default().into(), None));
                Ok(json!({ "folder": folder }))
            }
            "project.move" => {
                let folder = args["folder"].as_u64();
                for item in args["items"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                    self.comps.iter_mut().filter(|comp| comp.id == item).for_each(|comp| comp.parent = folder);
                    self.folders.iter_mut().filter(|entry| entry.0 == item).for_each(|entry| entry.2 = folder);
                }
                Ok(json!({ "moved": 1 }))
            }
            "layer.newSolid" => self.add_layer(args, "Solid", args["name"].as_str().unwrap_or("Solid").into()),
            "layer.newNull" => self.add_layer(args, "Null", "Null 1".into()),
            "layer.newText" => self.add_layer(args, "Text", args["text"].as_str().unwrap_or_default().into()),
            "layer.newShape" if args["kind"] == "none" => self.add_layer(args, "Shape", "Shape Layer 1".into()),
            "layer.newCamera" if args["poi"] == json!([50, 50, 0]) => {
                self.add_layer(args, "Camera", args["name"].as_str().unwrap_or("Camera 1").into())
            }
            "effect.apply" => self.apply_effect(args),
            "project.rename" => {
                self.comp(&json!({ "comp": args["item"] }))?.name = args["name"].as_str().unwrap_or_default().into();
                Ok(Value::Null)
            }
            "layer.rename" => {
                let name = args["name"].as_str().unwrap_or_default();
                if name.trim().is_empty() {
                    return Err(OpError::invalid("the name is empty"));
                }
                self.layer(args)?.name = name.into();
                Ok(Value::Null)
            }
            "layer.timing" => {
                let out = args["out"].as_f64();
                let layer = self.layer(args)?;
                layer.out = out.unwrap_or(layer.out);
                Ok(Value::Null)
            }
            "layer.setParent" => {
                self.layer(args)?.parent = args["parent"].as_u64();
                Ok(Value::Null)
            }
            "edit.clear" => {
                let wanted = args["layers"][0].as_u64();
                self.comp(args)?.layers.retain(|layer| Some(layer.id) != wanted);
                Ok(Value::Null)
            }
            "prop.set" => {
                self.prop(args)?.value = args["value"].clone();
                Ok(Value::Null)
            }
            "prop.addKey" => {
                let time = number(args, "time")?;
                let prop = self.prop(args)?;
                let value = args.get("value").cloned().unwrap_or_else(|| sample(prop, Some(time)));
                prop.keys.retain(|(at, _)| (at - time).abs() > 1e-9);
                prop.keys.push((time, value));
                prop.keys.sort_by(|a, b| a.0.total_cmp(&b.0));
                Ok(Value::Null)
            }
            "keys.delete" => {
                let target = &args["__keys"][0];
                let scoped = json!({ "comp": args["comp"], "layer": target["layer"] });
                let uid = object_id(target, "prop")?;
                let index = usize::try_from(object_id(target, "index")?).unwrap_or(usize::MAX);
                let prop = self.layer(&scoped)?.props.iter_mut().find(|prop| prop.uid == uid).ok_or_else(|| missing("property"))?;
                if index >= prop.keys.len() {
                    return Err(missing("keyframe"));
                }
                prop.keys.remove(index);
                Ok(Value::Null)
            }
            "prop.setExpression" => {
                let prop = self.prop(args)?;
                if let Some(text) = args["expression"].as_str() {
                    prop.expression = (!text.is_empty()).then(|| text.to_owned());
                }
                if args["enabled"] == json!(false) {
                    prop.expression = None;
                }
                Ok(Value::Null)
            }
            "markers.set" => {
                let marker = json!({ "time": args["time"], "duration": args["duration"], "comment": args["comment"], "chapter": args["chapter"], "url": args["url"], "frameTarget": args["frameTarget"] });
                let markers = self.markers(args)?;
                match args["index"].as_u64().and_then(|index| usize::try_from(index).ok()) {
                    Some(index) if index < markers.len() => markers[index] = marker,
                    _ => markers.push(marker),
                }
                markers.sort_by(|a, b| a["time"].as_f64().unwrap_or_default().total_cmp(&b["time"].as_f64().unwrap_or_default()));
                Ok(Value::Null)
            }
            "renderQueue.add" => {
                let comp = object_id(args, "comp")?;
                let item = self.fresh();
                self.queue.push((item, comp, true));
                Ok(Value::Null)
            }
            "renderQueue.render" => Ok(json!({ "rendered": self.queue.iter().filter(|(_, _, render)| *render).count() })),
            _ => Err(OpError::new(Code::Unsupported, format!("the test app does not edit with {id}"))),
        }
    }

    fn raw(&self, layer: &str, path: &str) -> Value {
        let layer = self.comps.iter().flat_map(|comp| &comp.layers).find(|entry| entry.name == layer).unwrap();
        layer.props.iter().find(|prop| prop.path == path).unwrap().value.clone()
    }
}

fn id_or(args: &Value, key: &str) -> u64 {
    args[key].as_u64().unwrap_or_default()
}

impl AppHost for EffectCraft {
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
        if self.classes.class(id) == CommandClass::Read {
            return self.read(id, &args);
        }
        let value = self.edit(id, &args)?;
        self.edits.push(id.to_owned());
        match &mut self.open {
            Some(changed) => *changed = true,
            None => self.undo.push(id.to_owned()),
        }
        Ok(value)
    }

    fn op(&mut self, id: &str, _args: Value) -> Result<Value, OpError> {
        Err(OpError::not_found(&format!("operation {id}")))
    }

    fn begin(&mut self, _label: &str) -> Result<(), OpError> {
        if self.open.is_some() {
            return Err(OpError::new(Code::Internal, "a transaction is already open"));
        }
        self.open = Some(false);
        Ok(())
    }

    fn commit(&mut self) {
        if self.open.take() == Some(true) {
            self.undo.push(LABEL.into());
        }
    }

    fn abort(&mut self) {
        self.open = None;
    }

    fn read_pixels(&self, _region: &PixelRegion, _into: &mut [u8]) -> Result<(), OpError> {
        Err(OpError::new(Code::Unsupported, "no pixels"))
    }

    fn write_pixels(&mut self, _region: &PixelRegion, _from: &[u8]) -> Result<(), OpError> {
        Err(OpError::new(Code::Unsupported, "no pixels"))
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
    app: EffectCraft,
    caller: Caller,
    grants: Granted,
    activity: Activity,
}

impl World {
    fn call(&mut self, op: &str, args: &str) -> String {
        let World { app, caller, grants, activity } = self;
        let mut cx = Cx { caller, grants: &*grants, activity };
        let result = gate::admit(app, &mut cx, op, args.as_bytes()).and_then(|admitted| admitted.execute(app, &*grants));
        match result {
            Ok(value) => json!({ "ok": true, "value": value }).to_string(),
            Err(error) => json!({ "ok": false, "value": error.to_json() }).to_string(),
        }
    }
}

const GLUE: &str = r#"
globalThis.craft = {
  call(op, args) {
    const reply = JSON.parse(globalThis.gateway(op, JSON.stringify(args)));
    return reply.ok ? Promise.resolve(reply.value) : Promise.reject(Object.assign(new Error(reply.value.message), { code: reply.value.error }));
  },
};
"#;

const DRIVER: &str = r#"
import { session } from "craft:ae";
import { panel } from "craft:ae/cep";
globalThis.start = (source) => {
  session(source, { path: "~/Scripts/port.jsx" }).run().then((r) => { globalThis.result = r; }, (e) => { globalThis.result = { thrown: String(e) }; });
};
globalThis.panel = panel;
"#;

const ARITHMETIC: &str = "@JSXBIN@ES@2.0@MyBbyBn0AHJAnAFeFiIjFjMjMjPJBnAFdIJCnAFeEhShVhVhVJDnAFdFJEnAFdkWJ\nFnAFd80DmAhYiAJGnAFdnI0DzABByB";

const NUMBERS: &str = "@JSXBIN@ES@2.0@MyBbyBn0ACJAnASzJjPjDjUjBjMiUjFjTjUByBndmfftJBnASzHjIjFjYiUjFjTjU\nCyBndnfftACB40BiAC4B0AiAACAzADByB";

struct Ae {
    world: Rc<RefCell<World>>,
    context: Context,
    _runtime: Runtime,
}

impl Ae {
    fn new() -> Ae {
        let permissions: Vec<Permission> = ["document.read:document", "document.edit:document", "files.read:picked", "files.write:picked"]
            .iter()
            .map(|p| Permission::parse(p).unwrap())
            .collect();
        let caller = Caller {
            plugin: ExtensionId::new("dev.craft.aeport").unwrap(),
            version: Version::new(1, 0, 0),
            label: LABEL.into(),
            declared: permissions.clone().into(),
            generation: 1,
        };
        let world = Rc::new(RefCell::new(World { app: EffectCraft::new(), caller, grants: Granted(permissions), activity: Activity::default() }));
        let runtime = Runtime::new().unwrap();
        let mut resolver = BuiltinResolver::default().with_module("driver");
        let mut loader = BuiltinLoader::default().with_module("driver", DRIVER);
        for (name, source) in PRELUDES {
            resolver = resolver.with_module(format!("craft:{name}"));
            loader = loader.with_module(format!("craft:{name}"), *source);
        }
        runtime.set_loader(resolver, loader);
        let context = Context::full(&runtime).unwrap();
        let shared = world.clone();
        context.with(|ctx| {
            let gateway = Function::new(ctx.clone(), move |op: String, args: String| shared.borrow_mut().call(&op, &args)).unwrap();
            ctx.globals().set("gateway", gateway).unwrap();
            ctx.eval::<(), _>(GLUE).unwrap();
            Module::import(&ctx, "driver").unwrap();
            while ctx.execute_pending_job() {}
        });
        Ae { world, context, _runtime: runtime }
    }

    fn eval(&self, script: &str) {
        self.context.with(|ctx| {
            if ctx.eval::<(), _>(script).is_err() {
                panic!("{script}: {:?}", ctx.catch());
            }
            while ctx.execute_pending_job() {}
        });
    }

    fn json(&self, expression: &str) -> Value {
        self.context.with(|ctx| {
            let text: String = ctx.eval(format!("JSON.stringify({expression})")).unwrap_or_else(|_| panic!("{expression}: {:?}", ctx.catch()));
            serde_json::from_str(&text).unwrap()
        })
    }

    fn run(&self, source: &str) -> Value {
        self.eval(&format!("globalThis.result = undefined; start({})", json!(source)));
        self.json("globalThis.result ?? null")
    }

    fn action(&self, source: &str) -> Value {
        self.world.borrow_mut().app.begin(LABEL).unwrap();
        let result = self.run(source);
        self.world.borrow_mut().app.commit();
        result
    }

    fn undo(&self) -> Vec<String> {
        self.world.borrow().app.undo.clone()
    }

    fn edits(&self) -> Vec<String> {
        self.world.borrow().app.edits.clone()
    }
}

#[test]
fn a_ported_script_drives_effectcraft_through_the_dom() {
    let ae = Ae::new();
    let source = r#"
var comp = app.project.items.addComp("Main", 1920, 1080, 1, 10, 30);
var solid = comp.layers.addSolid([1, 0, 0], "Red", 1920, 1080, 1);
var label = comp.layers.addText("Title");
$.writeln(app.project.numItems + " " + comp.name + " " + comp.width + "x" + comp.height + " " + comp.frameRate + " " + comp.duration + " " + comp.typeName);
$.writeln(comp.numLayers + " " + comp.layer(1).name + " " + comp.layer(2).name + " " + (comp.layer(1) instanceof TextLayer) + " " + (solid instanceof AVLayer) + " " + (comp instanceof CompItem));
solid.name = "Hero";
var opacity = solid.property("Transform").property("Opacity");
opacity.setValue(50);
$.writeln(opacity.value + " " + solid.transform.opacity.value + " " + opacity.matchName + " " + comp.layer("Hero").index + " " + (app.project.item(1) === comp));
var pos = solid.transform.position;
pos.setValueAtTime(0, [0, 0]);
pos.setValueAtTime(2, [100, 50]);
$.writeln(pos.numKeys + " " + pos.keyTime(2) + " " + pos.keyValue(2) + " " + pos.valueAtTime(1, false));
pos.removeKey(1);
pos.expression = "wiggle(2, 10)";
$.writeln(pos.numKeys + " " + pos.expression + " " + pos.isTimeVarying + " " + pos.parentProperty.name);
var intro = new MarkerValue("Intro");
intro.duration = 1;
comp.markerProperty.setValueAtTime(0.5, intro);
solid.marker.setValueAtTime(1, new MarkerValue("Hit"));
$.writeln(comp.markerProperty.numKeys + " " + comp.markerProperty.keyValue(1).comment + " " + comp.markerProperty.keyValue(1).duration + " " + solid.marker.keyTime(1));
solid.parent = label;
$.writeln(solid.parent.name);
var queued = app.project.renderQueue.items.add(comp);
$.writeln(app.project.renderQueue.numItems + " " + queued.comp.name + " " + queued.render);
app.project.renderQueue.render();
label.remove();
comp.numLayers;
"#;
    let result = ae.run(source);
    assert_eq!(
        result,
        json!({
            "state": "done",
            "output": "1 Main 1920x1080 30 10 Composition\n2 Title Red true true true\n50 50 ADBE Opacity 2 true\n2 2 100,50 0,0\n1 wiggle(2, 10) true Transform\n1 Intro 1 1\nTitle\n1 Main true\n",
            "value": 1,
            "errors": [],
            "windows": [],
        })
    );
    let edits = [
        "comp.new",
        "layer.newSolid",
        "layer.newText",
        "layer.rename",
        "prop.set",
        "prop.addKey",
        "prop.addKey",
        "keys.delete",
        "prop.setExpression",
        "markers.set",
        "markers.set",
        "layer.setParent",
        "renderQueue.add",
        "renderQueue.render",
        "edit.clear",
    ];
    assert_eq!(ae.edits(), edits);
    assert_eq!(ae.undo(), edits);
}

const SETUP: &str = r#"
var comp = app.project.items.addComp("Fade", 100, 100, 1, 5, 25);
comp.layers.addNull();
"#;

const FADE: &str = r#"
var opacity = app.project.item(1).layer(1).transform.opacity;
app.beginUndoGroup("Fade in");
for (var i = 0; i < 50; i++) opacity.setValueAtTime(i / 10, i * 2);
app.endUndoGroup();
opacity.numKeys + " " + opacity.keyValue(50) + " " + opacity.keyTime(50);
"#;

#[test]
fn an_undo_group_of_fifty_edits_is_one_undo_step() {
    let ae = Ae::new();
    assert_eq!(ae.action(SETUP)["errors"], json!([]));
    let result = ae.action(FADE);
    assert_eq!(result["errors"], json!([]));
    assert_eq!(result["value"], "50 98 4.9");
    assert_eq!(ae.undo(), [LABEL, LABEL]);
    assert_eq!(ae.edits().len(), 52);
}

#[test]
fn an_edit_that_fails_inside_an_undo_group_throws_at_its_own_statement_and_keeps_the_others() {
    let ae = Ae::new();
    let source = r#"
var comp = app.project.items.addComp("Sky", 100, 100, 1, 5, 25);
app.beginUndoGroup("Build");
var sky = comp.layers.addSolid([0, 0, 1], "Blue", 100, 100, 1, 3);
sky.name = "Sky";
var caught = "nothing";
try { sky.name = ""; } catch (e) { caught = e.message; }
var title = comp.layers.addText("Hello");
sky.parent = title;
app.endUndoGroup();
caught + " | " + comp.layer(2).name + " " + comp.layer(2).outPoint + " " + comp.layer(2).parent.name;
"#;
    let result = ae.action(source);
    assert_eq!(result["errors"], json!([]));
    assert_eq!(result["value"], "layer.rename: the name is empty | Sky 3 Hello");
    assert_eq!(ae.undo(), [LABEL]);
    assert_eq!(ae.edits(), ["comp.new", "layer.newSolid", "layer.timing", "layer.rename", "layer.newText", "layer.setParent"]);
}

#[test]
fn property_values_convert_between_after_effects_and_effectcraft() {
    let ae = Ae::new();
    let source = r#"
var comp = app.project.items.addComp("Map", 100, 100, 1, 5, 25);
var title = comp.layers.addText("Hello");
var plate = comp.layers.addSolid([0, 0, 0], "Plate", 100, 100, 1);
var fx = plate.property("ADBE Effect Parade").addProperty("Test Effect");
var source = title.property("Text").property("Source Text");
var seen = [];
function attempt(f) { try { seen.push(String(f())); } catch (e) { seen.push(e.name + ": " + e.message); } }
seen.push(fx.name + " " + fx.parentProperty.name + " " + plate.property("ADBE Effect Parade").numProperties);
seen.push(fx.property("Mode").value + " " + fx.property("Color").value + " " + fx.property("Layer").value);
fx.property("Mode").setValue(3);
fx.property("Color").setValue([0, 1, 0]);
fx.property("Layer").setValue(2);
seen.push(fx.property("Mode").value + " " + fx.property("Color").value + " " + fx.property("Layer").value);
fx.property("Layer").setValue(plate);
seen.push(fx.property("Layer").value);
seen.push((source.value instanceof TextDocument) + " " + source.value.text);
source.setValue("Bye");
seen.push(source.value.text);
source.setValue(new TextDocument("Doc"));
fx.property("Mode").setValueAtTime(1, 2);
seen.push(source.value.text + " " + fx.property("Mode").keyValue(1));
attempt(function () { return fx.property("Path").value; });
attempt(function () { fx.property("Path").setValue([]); });
attempt(function () { fx.property("Mode").setValue(4); });
attempt(function () { plate.transform.position.setValue([1, 2, 3, 4]); });
attempt(function () { plate.transform.opacity.setValue([1, 2]); });
attempt(function () { return source.value.fontSize; });
seen.join("\n");
"#;
    let result = ae.run(source);
    assert_eq!(result["errors"], json!([]));
    assert_eq!(
        result["value"],
        "Test Effect Effects 1\n\
         1 1,0,0,1 0\n\
         3 0,1,0,1 2\n\
         1\n\
         true Hello\n\
         Bye\n\
         Doc 2\n\
         UnsupportedError: Property.value on a path property is not supported in EffectCraft's After Effects DOM\n\
         UnsupportedError: Property.setValue on a path property is not supported in EffectCraft's After Effects DOM\n\
         RangeError: Mode value 4 is out of range 1..3\n\
         RangeError: Position value must have 2 dimensions, not 4\n\
         TypeError: Opacity value must be a number\n\
         UnsupportedError: TextDocument.fontSize is not supported in EffectCraft's After Effects DOM"
    );
    let app = &ae.world.borrow().app;
    let plate = app.comps[0].layers[0].id;
    assert_eq!(app.raw("Plate", "effects/#1/mode"), json!(2));
    assert_eq!(app.raw("Plate", "effects/#1/color"), json!([0, 1, 0, 1]));
    assert_eq!(app.raw("Plate", "effects/#1/layer"), json!(plate));
    assert_eq!(app.raw("Hello", "text/sourceText"), json!("Doc"));
    let keyed = app.comps[0].layers[0].props.iter().find(|prop| prop.path == "effects/#1/mode").unwrap();
    assert_eq!(keyed.keys, [(1.0, json!(1))]);
}

#[test]
fn shape_and_camera_layers_folders_selection_and_effects_map_to_effectcraft_commands() {
    let ae = Ae::new();
    let setup = r#"
var comp = app.project.items.addComp("Scene", 100, 100, 1, 5, 25);
var shape = comp.layers.addShape();
var camera = comp.layers.addCamera("Eye", [50, 50]);
var folder = app.project.items.addFolder("Shots");
comp.parentFolder = folder;
[shape instanceof ShapeLayer, camera instanceof CameraLayer, camera.name, comp.parentFolder.name, folder.numItems, app.project.rootFolder.numItems].join(" ");
"#;
    let result = ae.run(setup);
    assert_eq!(result["errors"], json!([]));
    assert_eq!(result["value"], "true true Eye Shots 1 1");
    let ids: Vec<u64> = ae.world.borrow().app.comps[0].layers.iter().map(|layer| layer.id).collect();
    ae.world.borrow_mut().app.selected = vec![ids[1]];
    let check = r#"
var comp = app.project.item(2).item(1);
var seen = [comp.selectedLayers.length + " " + comp.selectedLayers[0].name];
try { comp.layer(1).transform.addProperty("ADBE Gaussian Blur 2"); } catch (e) { seen.push(e.name + ": " + e.message); }
try { comp.layer(1).property("ADBE Effect Parade").addProperty("Missing"); } catch (e) { seen.push(e.message); }
seen.join("\n");
"#;
    let result = ae.run(check);
    assert_eq!(result["errors"], json!([]));
    assert_eq!(
        result["value"],
        "1 Shape Layer 1\n\
         UnsupportedError: PropertyGroup.addProperty on Transform is not supported in EffectCraft's After Effects DOM\n\
         effect.apply: unknown effect `Missing`"
    );
    assert_eq!(ae.edits(), ["comp.new", "layer.newShape", "layer.newCamera", "project.newFolder", "project.move"]);
}

#[test]
fn a_jsxbin_script_runs_through_the_after_effects_session() {
    let ae = Ae::new();
    let result = ae.run(ARITHMETIC);
    assert_eq!(result, json!({ "state": "done", "output": "", "value": 232, "errors": [], "windows": [] }));
}

#[test]
fn unsupported_dom_members_raise_a_named_error() {
    let ae = Ae::new();
    let source = r#"
var comp = app.project.items.addComp("C", 100, 100, 1, 5, 25);
var layer = comp.layers.addNull();
var seen = [];
function attempt(f) { try { f(); seen.push("no error"); } catch (e) { seen.push(e.name + ": " + e.message); } }
attempt(function () { return comp.proxySource; });
attempt(function () { comp.width = 5; });
attempt(function () { comp.madeUp = 1; });
attempt(function () { app.executeCommand(2004); });
attempt(function () { return new CompItem(); });
attempt(function () { return layer.transform.notAProperty; });
attempt(function () { return comp.layer(3); });
attempt(function () { return new MarkerValue("x").getParameters(); });
$.writeln(seen.join("\n"));
$.writeln(layer.property("Transform").property("Bogus") === null);
app.project.bogus;
"#;
    let result = ae.run(source);
    assert_eq!(
        result["output"],
        "UnsupportedError: CompItem.proxySource is not supported in EffectCraft's After Effects DOM\n\
         UnsupportedError: CompItem.width cannot be set in EffectCraft's After Effects DOM\n\
         UnsupportedError: CompItem.madeUp is not supported in EffectCraft's After Effects DOM\n\
         UnsupportedError: Application.executeCommand is not supported in EffectCraft's After Effects DOM\n\
         UnsupportedError: new CompItem() is not supported in EffectCraft's After Effects DOM\n\
         UnsupportedError: PropertyGroup.notAProperty is not supported in EffectCraft's After Effects DOM\n\
         RangeError: LayerCollection index 3 is out of range 1..1\n\
         UnsupportedError: MarkerValue.getParameters is not supported in EffectCraft's After Effects DOM\n\
         true\n"
    );
    assert_eq!(result["errors"], json!(["UnsupportedError: Project.bogus is not supported in EffectCraft's After Effects DOM"]));
}

#[test]
fn every_command_the_dom_issues_is_in_effectcraft_s_class_table() {
    let dom = PRELUDES.iter().find(|(name, _)| *name == "ae/dom").map(|(_, source)| *source).unwrap();
    let mut quoted: Vec<&str> = dom
        .split('"')
        .filter(|text| {
            text.starts_with(|c: char| c.is_ascii_lowercase()) && text.contains('.') && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
        })
        .collect();
    quoted.sort_unstable();
    quoted.dedup();
    let ids = registry();
    let (commands, other): (Vec<&str>, Vec<&str>) = quoted.into_iter().partition(|text| ids.contains(text));
    assert_eq!(other, ["ae.child", "ae.index", "ae.state", "ae.token", "app.run"]);
    let classes = effectcraft_classes();
    let refused: Vec<&str> = commands.iter().copied().filter(|id| classes.class(id) == CommandClass::Never).collect();
    assert_eq!(refused, Vec::<&str>::new());
    assert_eq!(commands.len(), 35, "{commands:?}");
}

const PANEL: &str = r#"
globalThis.window = globalThis;
globalThis.location = { protocol: "craft-web:", host: "dev.craft.aeport" };
globalThis.answers = [];
globalThis.ask = (scripts) => {
  const cep = window.__adobe_cep__;
  const next = (i) => {
    if (i < scripts.length) cep.evalScript(scripts[i], (answer) => { answers.push(answer); next(i + 1); });
  };
  next(0);
};
"#;

#[test]
fn a_cep_panel_keeps_one_host_engine_across_eval_script_calls() {
    let ae = Ae::new();
    ae.run("app.project.items.addComp(\"Panel\", 640, 360, 1, 2, 24);");
    ae.eval(PANEL);
    ae.eval(
        r#"
const host = panel({ path: "~/cep/host.jsx", host: "var calls = 0;\napp.project.items.addFolder(\"Loaded\");\nfunction compName(i) { calls++; return app.project.item(i).name + \" \" + calls; }" });
globalThis.craft.post = (message) => host.serve(message);
"#,
    );
    ae.eval(CEP_PAGE);
    ae.eval(
        r#"
const cep = window.__adobe_cep__;
answers.push(JSON.parse(cep.getHostEnvironment()).appName, cep.getSystemPath("extension"));
try { cep.invokeSync("x", "y"); } catch (e) { answers.push(e.name + ": " + e.message); }
ask([
  "compName(1)",
  "var kept = 'state'; compName(1) + ' ' + app.project.item(1).width",
  "app.project.item(1).proxySource",
  "app.beginUndoGroup('Rename'); app.project.item(1).name = 'Renamed'; app.endUndoGroup(); compName(1) + ' ' + kept + ' ' + app.project.numItems",
]);
"#,
    );
    assert_eq!(
        ae.json("answers"),
        json!([
            "AEFT",
            "craft-web://dev.craft.aeport",
            "UnsupportedError: __adobe_cep__.invokeSync is not supported by EffectCraft's CEP panels",
            "Panel 1",
            "Panel 2 640",
            "EvalScript error.",
            "Renamed 3 state 2",
        ])
    );
    assert_eq!(ae.edits(), ["comp.new", "project.newFolder", "project.rename"]);
}

#[test]
fn a_cep_panel_runs_a_jsxbin_host_script() {
    let ae = Ae::new();
    ae.run("app.project.items.addComp(\"Panel\", 640, 360, 1, 2, 24);");
    ae.eval(PANEL);
    ae.eval(&format!(
        "const host = panel({{ path: \"~/cep/host.jsxbin\", host: {} }}); globalThis.craft.post = (message) => host.serve(message);",
        json!(NUMBERS)
    ));
    ae.eval(CEP_PAGE);
    ae.eval("ask([\"app.project.item(1).name + ' ' + (hexTest + octalTest)\", \"hexTest = 1; hexTest\", \"hexTest\"]);");
    assert_eq!(ae.json("answers"), json!(["Panel 478", "1", "1"]));
}
