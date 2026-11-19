use craft_ext_compat::PRELUDES;
use craft_ext_compat_figma::{Command, Converted, ENTRY, convert};
use craft_ext_core::manifest::MANIFEST_NAME;
use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::{Context, Module, Runtime};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const FIGCRAFT: &str = include_str!("figcraft.js");
const DRIVER: &str = r#"
import * as plugin from "main.js";
import { coverage } from "craft:figma";
globalThis.coverage = coverage;
globalThis.invoke = (method, payload) => {
  globalThis.result = undefined;
  Promise.resolve()
    .then(() => plugin[method](payload))
    .then((ok) => { globalThis.result = { ok: ok ?? null }; }, (e) => { globalThis.result = { error: `${e.name}: ${e.message}` }; });
};
"#;

fn corpus(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus").join(name)
}

struct FigCraft {
    context: Context,
    _runtime: Runtime,
    package: TempDir,
}

impl FigCraft {
    fn install(source: &Path, pages: Value, selected: Value) -> (FigCraft, Converted) {
        let package = tempfile::tempdir().unwrap();
        let converted = convert(source, package.path()).unwrap();
        let runtime = Runtime::new().unwrap();
        let mut resolver = BuiltinResolver::default().with_module("driver").with_module(ENTRY);
        let mut loader =
            BuiltinLoader::default().with_module("driver", DRIVER).with_module(ENTRY, std::fs::read_to_string(package.path().join(ENTRY)).unwrap());
        for (name, source) in PRELUDES {
            resolver = resolver.with_module(format!("craft:{name}"));
            loader = loader.with_module(format!("craft:{name}"), *source);
        }
        runtime.set_loader(resolver, loader);
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            ctx.eval::<(), _>(FIGCRAFT).unwrap();
            ctx.eval::<(), _>(format!("seed({pages}, {selected})")).unwrap();
            let loading = Module::import(&ctx, "driver").unwrap_or_else(|_| panic!("{:?}", ctx.catch()));
            while ctx.execute_pending_job() {}
            if loading.result::<rquickjs::Value>().is_some_and(|r| r.is_err()) {
                panic!("the converted package did not load: {:?}", ctx.catch());
            }
        });
        (FigCraft { context, _runtime: runtime, package }, converted)
    }

    fn corpus(name: &str, pages: Value, selected: Value) -> FigCraft {
        FigCraft::install(&corpus(name), pages, selected).0
    }

    fn json(&self, expression: &str) -> Value {
        self.context.with(|ctx| {
            let text: String =
                ctx.eval(format!("JSON.stringify({expression}) ?? 'null'")).unwrap_or_else(|_| panic!("{expression}: {:?}", ctx.catch()));
            serde_json::from_str(&text).unwrap()
        })
    }

    fn invoke(&self, method: &str, payload: Value) -> Value {
        self.context.with(|ctx| {
            ctx.eval::<(), _>(format!("invoke({}, {payload})", json!(method))).unwrap();
            while ctx.execute_pending_job() {}
        });
        self.json("globalThis.result")
    }

    fn focus(&self, page: &str, selected: Value) -> Value {
        self.context.with(|ctx| {
            ctx.eval::<(), _>(format!("focus({}, {selected})", json!(page))).unwrap_or_else(|_| panic!("{:?}", ctx.catch()));
            while ctx.execute_pending_job() {}
        });
        self.json("globalThis.result")
    }

    fn app(&self) -> Value {
        self.json("figcraft()")
    }

    fn calls(&self) -> Value {
        self.json("calls()")
    }
}

fn page(children: Value) -> Value {
    json!([{ "name": "Page 1", "current": true, "children": children }, { "name": "Archive", "children": [{ "type": "RECTANGLE", "name": "Old", "width": 5, "height": 5 }] }])
}

fn rect(name: &str, x: i32, fills: Value) -> Value {
    json!({ "type": "RECTANGLE", "name": name, "x": x, "y": 0, "width": 10, "height": 10, "fills": fills })
}

const LOAD: [&str; 6] = ["document.info", "app.run page.list", "selection.get", "viewport.get", "app.run style.list", "app.run node.get"];

#[test]
fn rename_layers_numbers_the_selection_and_lowercases_every_layer() {
    let layers = json!([
        rect("Hero IMAGE", 0, json!([])),
        { "type": "FRAME", "name": "Card", "x": 20, "y": 0, "width": 50, "height": 50, "children": [rect("Title", 0, json!([])), rect("Body Text", 0, json!([]))] }
    ]);
    let figcraft = FigCraft::corpus("rename-layers", page(layers), json!(["Title", "Body Text"]));
    assert_eq!(figcraft.invoke("number", json!({})), json!({ "ok": { "closed": true, "message": "Renamed 2 layers" } }));
    assert_eq!(
        figcraft.app()["layers"][1]["children"],
        json!([
            { "name": "Layer 1", "type": "RECTANGLE", "x": 0, "y": 0, "width": 10, "height": 10 },
            { "name": "Layer 2", "type": "RECTANGLE", "x": 0, "y": 0, "width": 10, "height": 10 }
        ])
    );
    let mut expected: Vec<&str> = LOAD.to_vec();
    expected.extend(["app.run node.get", "app.run node.set", "app.run node.set", "ui.notify"]);
    assert_eq!(figcraft.calls(), json!(expected));

    assert_eq!(figcraft.invoke("lowercase", json!({})), json!({ "ok": { "closed": true, "message": null } }));
    let names: Vec<Value> = figcraft.app()["layers"].as_array().unwrap().iter().map(|l| l["name"].clone()).collect();
    assert_eq!(names, vec![json!("hero image"), json!("card")]);
    assert_eq!(figcraft.app()["notes"], json!(["Renamed 2 layers", "Lowercased 4 layers"]));
    assert_eq!(figcraft.app()["layers"][1]["children"][0]["name"], json!("layer 1"));
}

#[test]
fn create_shapes_builds_a_frame_of_coloured_boxes_with_a_label() {
    let figcraft = FigCraft::corpus("create-shapes", page(json!([])), json!([]));
    assert_eq!(figcraft.invoke("c_run", json!({})), json!({ "ok": { "closed": true, "message": "Created 5 layers in Shapes" } }));
    let app = figcraft.app();
    assert_eq!(
        app["layers"],
        json!([{
            "name": "Shapes", "type": "FRAME", "x": 50, "y": 60, "width": 400, "height": 200, "fills": ["#ffffff"],
            "children": [
                { "name": "Box 1", "type": "RECTANGLE", "x": 10, "y": 20, "width": 100, "height": 100, "fills": ["#ff0000"], "cornerRadius": 8 },
                { "name": "Box 2", "type": "RECTANGLE", "x": 130, "y": 20, "width": 100, "height": 100, "fills": ["#00ff00"], "cornerRadius": 8 },
                { "name": "Box 3", "type": "RECTANGLE", "x": 250, "y": 20, "width": 100, "height": 100, "fills": ["#0000ff"], "cornerRadius": 8 },
                { "name": "Ellipse", "type": "ELLIPSE", "x": 370, "y": 10, "width": 20, "height": 20, "fills": ["#d9d9d9"] },
                { "name": "Text", "type": "TEXT", "x": 10, "y": 140, "width": 0, "height": 0, "fills": ["#000000"], "characters": "Shapes", "font": "Inter Bold 24" }
            ]
        }])
    );
    assert_eq!(app["selection"], json!(["Shapes"]));
    assert_eq!(app["view"], json!({ "cx": 250, "cy": 160, "zoom": 2.5, "vw": 1000, "vh": 800 }));
}

#[test]
fn swap_colours_rewrites_red_fills_and_keeps_gradients() {
    let gradient = json!({ "type": "linearGradient", "stops": ["#ff0000", "#000000"] });
    let layers = json!([
        rect("Red", 0, json!(["#ff0000"])),
        rect("Mixed", 20, json!([gradient, "#FF0000"])),
        rect("Green", 40, json!(["#00ff00"])),
        { "type": "TEXT", "name": "Caption", "x": 60, "y": 0, "width": 30, "height": 10, "characters": "hi", "fills": ["#ff0000"] }
    ]);
    let figcraft = FigCraft::corpus("swap-colours", page(layers), json!(["Green"]));
    assert_eq!(figcraft.invoke("swap", json!({})), json!({ "ok": { "closed": true, "message": "Swapped 3 layers" } }));
    let fills: Vec<Value> = figcraft.app()["layers"].as_array().unwrap().iter().map(|l| l["fills"].clone()).collect();
    assert_eq!(fills, vec![json!(["#0066ff"]), json!(["linearGradient", "#0066ff"]), json!(["#00ff00"]), json!(["#0066ff"])]);
    assert_eq!(figcraft.json("figcraft().layers && calls().filter((c) => c.endsWith('node.set')).length"), json!(3));

    assert_eq!(figcraft.invoke("make_style", json!({})), json!({ "ok": { "closed": true, "message": "Brand/Green applied to 2 layers" } }));
    let app = figcraft.app();
    assert_eq!(app["styles"], json!([{ "id": "S:1", "name": "Brand/Green", "paints": ["#00ff00"] }]));
    let styled: Vec<Value> = app["layers"].as_array().unwrap().iter().map(|l| json!([l["name"], l["fillStyle"], l["fills"]])).collect();
    assert_eq!(
        styled,
        vec![
            json!(["Red", "S:1", ["#00ff00"]]),
            json!(["Mixed", "S:1", ["#00ff00"]]),
            json!(["Green", null, ["#00ff00"]]),
            json!(["Caption", null, ["#0066ff"]])
        ]
    );
}

const NO_WINDOW: &str = "FigmaUnsupportedError: figma.showUI is not supported in FigCraft: the plugin runtime has no operation that opens a plugin's HTML window from plugin code";

#[test]
fn export_selection_stops_at_show_ui_with_a_named_error_before_touching_the_document() {
    let figcraft = FigCraft::corpus("export-selection", page(json!([rect("Logo", 0, json!(["#123456"]))])), json!(["Logo"]));
    assert_eq!(figcraft.invoke("c_run", json!({})), json!({ "error": NO_WINDOW }));
    assert_eq!(figcraft.calls(), json!(LOAD));
    assert_eq!(figcraft.app()["notes"], json!([]));
}

#[test]
fn ui_panel_stops_at_show_ui_with_a_named_error_before_touching_the_document() {
    let figcraft = FigCraft::corpus("ui-panel", page(json!([])), json!([]));
    assert_eq!(figcraft.invoke("c_run", json!({})), json!({ "error": NO_WINDOW }));
    assert_eq!(figcraft.calls(), json!(LOAD));
    assert_eq!(figcraft.app()["layers"], json!([]));
    assert_eq!(figcraft.app()["data"], json!({}));
}

#[test]
fn export_async_hands_png_bytes_and_svg_text_to_async_plugin_code() {
    let figcraft = probe(
        "(async () => {
            const box = figma.currentPage.children[0];
            const png = await box.exportAsync({ format: 'PNG', constraint: { type: 'SCALE', value: 2 } });
            const svg = await box.exportAsync({ format: 'SVG_STRING' });
            figma.closePlugin(String.fromCharCode(...png) + ' ' + svg);
        })()",
    );
    assert_eq!(figcraft.invoke("c_run", json!({})), json!({ "ok": { "closed": true, "message": "png:101@2 <svg data-layers=\"101\"/>" } }));
}

#[test]
fn selection_and_page_changes_after_the_command_reach_figma_on_with_fresh_state() {
    let code = "figma.on('currentpagechange', () => figma.notify('page ' + figma.currentPage.name));
        figma.on('selectionchange', () => {
            const picked = figma.currentPage.selection;
            if (picked.length === 0) return figma.closePlugin('bye');
            for (const node of picked) node.name = node.name + '!';
        });";
    let layers = json!([rect("Box", 0, json!([])), rect("Other", 20, json!([]))]);
    let figcraft = probe_with(code, layers, json!(["Box"]));
    assert_eq!(figcraft.invoke("c_run", json!({})), json!({ "ok": { "closed": false, "message": null } }));
    assert_eq!(figcraft.app()["subscribed"], json!(["selection.changed"]));
    let mut expected: Vec<&str> = LOAD.to_vec();
    expected.push("events.subscribe");
    assert_eq!(figcraft.calls(), json!(expected));

    assert_eq!(figcraft.focus("Page 1", json!(["Other"])), json!({ "ok": [{ "closed": false, "message": null }] }));
    let names: Vec<Value> = figcraft.app()["layers"].as_array().unwrap().iter().map(|l| l["name"].clone()).collect();
    assert_eq!(names, vec![json!("Box"), json!("Other!")]);
    assert_eq!(figcraft.calls(), json!(["app.run page.list", "selection.get", "app.run node.set"]));

    assert_eq!(figcraft.focus("Archive", json!(["Old"])), json!({ "ok": [{ "closed": false, "message": null }] }));
    let app = figcraft.app();
    assert_eq!(app["page"], json!("Archive"));
    assert_eq!(app["layers"][0]["name"], json!("Old!"));
    assert_eq!(app["notes"], json!(["page Archive"]));

    assert_eq!(figcraft.focus("Archive", json!([])), json!({ "ok": [{ "closed": true, "message": "bye" }] }));
    assert_eq!(figcraft.app()["subscribed"], json!([]));
    assert_eq!(figcraft.focus("Archive", json!(["Old!"])), json!({ "ok": [null] }));
    assert_eq!(figcraft.app()["layers"][0]["name"], json!("Old!"));
}

#[test]
fn the_converter_writes_a_figcraft_package_with_one_command_per_menu_item() {
    let (figcraft, converted) = FigCraft::install(&corpus("swap-colours"), page(json!([])), json!([]));
    let command =
        |contribution: &str, figma: &str, label: &str| Command { contribution: contribution.into(), figma: figma.into(), label: label.into() };
    assert_eq!(
        converted.commands,
        vec![command("swap", "swap", "Swap red for blue"), command("make_style", "make-style", "Make a style from the selection")]
    );
    assert_eq!(converted.manifest.id.as_str(), "com.figma.p1001003");
    let written = std::fs::read_to_string(figcraft.package.path().join(MANIFEST_NAME)).unwrap();
    let manifest: Value = toml::from_str(&written).unwrap();
    assert_eq!(manifest["runtime"], json!({ "kind": "js", "entry": ENTRY }));
    assert_eq!(
        manifest["contribution"][1],
        json!({
            "id": "make_style", "kind": "command", "contract": "figcraft.session@1.0", "label": "Make a style from the selection",
            "permissions": ["document.read:document", "document.edit:document", "app.events"], "optional_permissions": ["files.write:picked"]
        })
    );
    assert_eq!(manifest["contribution"].as_array().unwrap().len(), 2);

    let (with_ui, converted) = FigCraft::install(&corpus("ui-panel"), page(json!([])), json!([]));
    assert_eq!(converted.commands, vec![command("c_run", "", "Rectangle Maker")]);
    let files: Vec<String> = std::fs::read_dir(with_ui.package.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(files, vec![MANIFEST_NAME.to_owned(), ENTRY.to_owned()]);
    assert_eq!(converted.manifest.contributions.len(), 1);
}

#[test]
fn the_converter_refuses_plugins_it_cannot_run() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let write = |manifest: Value| std::fs::write(dir.path().join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.path().join("code.js"), "figma.closePlugin()").unwrap();
    write(json!({ "name": "Escape", "id": "9", "main": "../code.js" }));
    assert_eq!(convert(dir.path(), out.path()).err(), Some("../code.js is not a path inside the plugin folder".into()));
    write(json!({ "name": "Board", "id": "9", "main": "code.js", "editorType": ["figjam"] }));
    assert_eq!(
        convert(dir.path(), out.path()).err(),
        Some("Board is made for [String(\"figjam\")], not the Figma design editor that FigCraft follows".into())
    );
    write(json!({ "id": "9", "main": "code.js" }));
    assert_eq!(convert(dir.path(), out.path()).err(), Some("manifest.json has no name".into()));
}

fn probe(code: &str) -> FigCraft {
    probe_with(code, json!([rect("Box", 0, json!(["#ff0000"]))]), json!([]))
}

fn probe_with(code: &str, layers: Value, selected: Value) -> FigCraft {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("manifest.json"), json!({ "name": "Probe", "id": "77", "main": "code.js" }).to_string()).unwrap();
    std::fs::write(dir.path().join("code.js"), code).unwrap();
    FigCraft::install(dir.path(), page(layers), selected).0
}

#[test]
fn unsupported_calls_throw_an_error_that_names_the_call() {
    let cases = [
        ("figma.createVideoAsync(new Uint8Array())", "figma.createVideoAsync is not supported in FigCraft"),
        ("figma.currentPage.children[0].relativeTransform", "node.relativeTransform is not supported in FigCraft"),
        ("figma.on('documentchange', () => {})", "figma.on(\"documentchange\") is not supported in FigCraft"),
        ("figma.fooBar", "figma.fooBar is not supported in FigCraft: it is not part of the Figma plugin API FigCraft knows"),
        (
            "figma.ui.postMessage({ type: 'hello' })",
            "figma.ui is not supported in FigCraft: the plugin runtime has no operation that opens a plugin's HTML window from plugin code",
        ),
        ("(async () => { await null; figma.createVideoAsync(new Uint8Array()); })()", "figma.createVideoAsync is not supported in FigCraft"),
        (
            "async function main() { await figma.loadAllPagesAsync(); return figma.currentPage.children[0].relativeTransform; }\nmain().then(() => figma.closePlugin());",
            "node.relativeTransform is not supported in FigCraft",
        ),
        (
            "(async () => { const box = figma.currentPage.children[0]; await box.exportAsync({ format: 'JSON_REST_V1' }); figma.closePlugin(); })()",
            "exportAsync({ format: \"JSON_REST_V1\" }) is not supported in FigCraft",
        ),
        ("figma.currentPage.children[0].fills = [{ type: 'IMAGE', imageHash: 'x' }]", "node.fills with a IMAGE paint is not supported in FigCraft"),
        (
            "figma.currentPage.children[0].exportAsync({ format: 'JSON_REST_V1' })",
            "exportAsync({ format: \"JSON_REST_V1\" }) is not supported in FigCraft",
        ),
    ];
    for (code, message) in cases {
        assert_eq!(probe(code).invoke("c_run", json!({})), json!({ "error": format!("FigmaUnsupportedError: {message}") }), "{code}");
    }
}

#[test]
fn every_unsupported_api_in_the_coverage_table_throws_instead_of_returning_undefined() {
    let figcraft = probe("globalThis.box = figma.currentPage.children[0]; figma.notify('kept open')");
    assert_eq!(figcraft.invoke("c_run", json!({})), json!({ "ok": { "closed": false, "message": null } }));
    let silent = figcraft.json(
        r#"coverage().filter((row) => row.status === "unsupported").filter((row) => {
            const event = /^figma\.on\("(.*)"\)$/.exec(row.api);
            const [owner, name] = [row.api.slice(0, row.api.lastIndexOf(".")), row.api.slice(row.api.lastIndexOf(".") + 1)];
            const target = { figma, "figma.viewport": figma.viewport, node: box }[owner];
            try { event ? figma.on(event[1], () => {}) : target[name]; return true; } catch (e) { return e.name !== "FigmaUnsupportedError" || !e.message.startsWith(row.api + " is not supported"); }
        }).map((row) => row.api)"#,
    );
    assert_eq!(silent, json!([]));
    assert!(figcraft.json("coverage().filter((row) => row.status === 'unsupported').length").as_u64().unwrap() > 70);
}

#[test]
fn the_checked_in_coverage_table_matches_the_shim() {
    let figcraft = probe("figma.closePlugin()");
    let rows = figcraft.json("coverage()");
    let rows = rows.as_array().unwrap();
    let count = |status: &str| rows.iter().filter(|row| row["status"] == status).count();
    let mut table = format!(
        "# figma.* coverage in FigCraft\n\nGenerated from `figma.js` by `the_checked_in_coverage_table_matches_the_shim` in `crates/ext-compat-figma/tests/corpus.rs`; run it with `FIGMA_COVERAGE=write` to rewrite this file.\n\n{} covered, {} unsupported. An unsupported call throws `FigmaUnsupportedError` naming the call; it never returns `undefined`.\n\n| API | Status | Kind |\n|---|---|---|\n",
        count("covered"),
        count("unsupported")
    );
    for row in rows {
        table.push_str(&format!(
            "| `{}` | {} | {} |\n",
            row["api"].as_str().unwrap(),
            row["status"].as_str().unwrap(),
            row["kind"].as_str().unwrap()
        ));
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/js/figma-compat/COVERAGE.md");
    if std::env::var("FIGMA_COVERAGE").as_deref() == Ok("write") {
        std::fs::write(&path, &table).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), table);
}
