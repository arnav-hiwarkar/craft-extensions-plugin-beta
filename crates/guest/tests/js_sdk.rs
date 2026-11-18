use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::promise::PromiseState;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Module, Object, Promise, Runtime, Value};
use serde_json::{Value as Json, json};
use std::cell::RefCell;
use std::rc::Rc;

const SDK: &str = include_str!("../../../sdk/js/index.js");
const WORKER_BOOTSTRAP: &str = include_str!("../../ext-worker/src/js/craft.js");
const PLUGIN: &str = r#"
import craft, { app, events, gpu, hooks, ui, verdict } from "@craft/plugin";

export async function rename(name) {
  const renamed = await app.run("layer.rename", { name });
  const batch = app.batch();
  const added = batch.run("layer.add", { name: "Glow" });
  batch.op("layer.hide", { layer: added.at("/layer/id"), all: [added] });
  const results = await batch.commit();
  await ui.show(ui.dock("notes", "Notes"), 1, ui.column([ui.label(renamed.name)]));
  await events.on("selection.changed", () => {});
  await hooks.on("before-save", (payload) => (payload.save_as ? undefined : verdict.cancel("Name the file first")));
  const shader = gpu.effect({ wgsl: "fn main() {}", entry: "main", params: ["amount"] });
  return { renamed, results, shader, same: craft.app === app };
}

export async function refused() {
  try {
    await app.run("app.quit");
    return "ran";
  } catch (error) {
    return { code: error.code, message: error.message };
  }
}
"#;

struct Stub {
    asked: Rc<RefCell<Vec<(f64, String, Json)>>>,
}

fn stub<'js>(ctx: &Ctx<'js>) -> (Object<'js>, Stub) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let host = Object::new(ctx.clone()).unwrap();
    let sending = Rc::clone(&asked);
    let send = Function::new(ctx.clone(), move |ctx: Ctx<'js>, op: String, args: Value<'js>| -> rquickjs::Result<f64> {
        let text = ctx.json_stringify(args)?.map(|s| s.to_string()).transpose()?.unwrap_or_else(|| "null".into());
        let mut asked = sending.borrow_mut();
        let id = asked.len() as f64 + 1.0;
        asked.push((id, op, serde_json::from_str(&text).unwrap()));
        Ok(id)
    })
    .unwrap();
    host.set("send", send).unwrap();
    host.set("log", Function::new(ctx.clone(), |_: String, _: String| {}).unwrap()).unwrap();
    (host, Stub { asked })
}

fn host_reply(op: &str, args: &Json) -> Result<Json, Json> {
    match (op, args["id"].as_str()) {
        ("app.run", Some("layer.rename")) => Ok(json!({ "name": args["args"]["name"] })),
        ("app.run", Some(_)) => Err(json!({ "code": -3, "message": "not found" })),
        ("app.batch", _) => Ok(json!([{ "layer": { "id": 9 } }, null])),
        _ => Ok(Json::Null),
    }
}

fn drive(name: &str, arg: Json) -> (Json, Vec<(String, Json)>) {
    let runtime = Runtime::new().unwrap();
    runtime.set_loader(
        BuiltinResolver::default().with_module("@craft/plugin").with_module("main.js"),
        BuiltinLoader::default().with_module("@craft/plugin", SDK).with_module("main.js", PLUGIN),
    );
    let context = Context::full(&runtime).unwrap();
    context.with(|ctx| {
        let (host, stub) = stub(&ctx);
        let boot: Function = ctx.eval(WORKER_BOOTSTRAP).unwrap();
        let hooks: Object = boot.call((host,)).unwrap();
        let loading = Module::import(&ctx, "main.js").catch(&ctx).unwrap();
        while ctx.execute_pending_job() {}
        let exports: Object = loading.result::<Object>().unwrap().catch(&ctx).unwrap();
        let handler: Function = exports.get(name).unwrap();
        let running: Promise = handler.call((ctx.json_parse(arg.to_string()).unwrap(),)).catch(&ctx).unwrap();
        let settle: Function = hooks.get("settle").unwrap();
        let mut served = 0;
        loop {
            while ctx.execute_pending_job() {}
            let pending: Vec<_> = stub.asked.borrow()[served..].to_vec();
            if pending.is_empty() {
                break;
            }
            served += pending.len();
            for (id, op, args) in pending {
                let (ok, value) = match host_reply(&op, &args) {
                    Ok(v) => (true, v),
                    Err(v) => (false, v),
                };
                settle.call::<_, ()>((id, ok, ctx.json_parse(value.to_string()).unwrap())).unwrap();
            }
        }
        assert_eq!(running.state(), PromiseState::Resolved);
        let value: Value = running.result().unwrap().catch(&ctx).unwrap();
        let text = ctx.json_stringify(value).unwrap().unwrap().to_string().unwrap();
        let asked = stub.asked.borrow().iter().map(|(_, op, args)| (op.clone(), args.clone())).collect();
        (serde_json::from_str(&text).unwrap(), asked)
    })
}

#[test]
fn the_js_sdk_loads_as_an_es_module_in_quickjs_and_runs_app_commands_through_the_worker_bootstrap() {
    let (result, asked) = drive("rename", json!("Title"));
    assert_eq!(
        result,
        json!({
            "renamed": { "name": "Title" },
            "results": [{ "layer": { "id": 9 } }, null],
            "shader": { "wgsl": "fn main() {}", "entry": "main", "workgroup": [8, 8, 1], "params": ["amount"] },
            "same": true
        })
    );
    assert_eq!(
        asked,
        vec![
            ("app.run".to_owned(), json!({ "id": "layer.rename", "args": { "name": "Title" } })),
            (
                "app.batch".to_owned(),
                json!({ "steps": [
                    { "op": "app.run", "args": { "id": "layer.add", "args": { "name": "Glow" } } },
                    { "op": "layer.hide", "args": { "layer": { "$step": 0, "path": "/layer/id" }, "all": [{ "$step": 0 }] } },
                ] })
            ),
            (
                "ui.show".to_owned(),
                json!({ "surface": { "surface": "dock", "key": "notes", "title": "Notes" }, "rev": 1, "tree": { "type": "column", "children": [{ "type": "label", "text": "Title" }] } })
            ),
            ("events.subscribe".to_owned(), json!({ "names": ["selection.changed"] })),
            ("hooks.register".to_owned(), json!({ "hook": "before-save" })),
        ]
    );
}

#[test]
fn a_refused_command_rejects_with_the_host_code() {
    let (result, asked) = drive("refused", Json::Null);
    assert_eq!(result, json!({ "code": -3, "message": "not found" }));
    assert_eq!(asked, vec![("app.run".to_owned(), json!({ "id": "app.quit" }))]);
}
