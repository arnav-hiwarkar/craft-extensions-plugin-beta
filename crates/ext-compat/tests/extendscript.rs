use craft_ext_compat::PRELUDES;
use craft_ext_core::ui::surface::SurfaceSpec;
use craft_ext_core::ui::tree::Node;
use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::{Context, Module, Runtime};
use serde_json::{Value, json};

const HOST: &str = r#"
const disk = new Map();
const folders = new Set(["~", "/"]);
const calls = [];
const picks = [];
const parentOf = (path) => path.slice(0, path.lastIndexOf("/")) || "/";
const text = (bytes) => decodeURIComponent(escape(String.fromCharCode(...bytes)));
const fail = (code, message) => Promise.reject(Object.assign(new Error(message), { code }));
globalThis.seed = (files, dirs) => {
  for (const [path, body] of Object.entries(files)) disk.set(path, body);
  for (const dir of dirs) folders.add(dir);
};
globalThis.picks = picks;
globalThis.files = () => Object.fromEntries([...disk.entries()].sort());
globalThis.history = () => calls;
globalThis.craft = {
  call(op, args) {
    calls.push({ op, path: args.path ?? args.surface?.key ?? args.surface ?? null, tree: args.tree ?? null, spec: typeof args.surface === "object" ? args.surface : null, rev: args.rev ?? null });
    if (op.startsWith("fs.") && String(args.path ?? args.from ?? "").startsWith("/private")) return fail(-3, "permission needed: files.read");
    switch (op) {
      case "fs.stat":
        if (disk.has(args.path)) return Promise.resolve({ kind: "file", size: disk.get(args.path).length, modified: 0 });
        if (folders.has(args.path)) return Promise.resolve({ kind: "folder" });
        return fail(-2, `${args.path} does not exist`);
      case "fs.read":
        return disk.has(args.path) ? Promise.resolve(args.path.endsWith(".bin") ? new Uint8Array([104, 105]) : disk.get(args.path)) : fail(-2, `${args.path} does not exist`);
      case "fs.write":
        disk.set(args.path, text(args.data));
        return Promise.resolve(args.data.length);
      case "fs.list":
        return Promise.resolve(
          [...[...disk.keys()].map((p) => [p, "file"]), ...[...folders].map((p) => [p, "folder"])]
            .filter(([p]) => p !== args.path && parentOf(p) === args.path)
            .map(([p, kind]) => ({ name: p.slice(p.lastIndexOf("/") + 1), kind }))
            .sort((a, b) => (a.name < b.name ? -1 : 1)),
        );
      case "fs.mkdir":
        folders.add(args.path);
        return Promise.resolve(null);
      case "fs.remove":
        disk.delete(args.path);
        folders.delete(args.path);
        return Promise.resolve(null);
      case "fs.rename":
        disk.set(args.to, disk.get(args.from));
        disk.delete(args.from);
        return Promise.resolve(null);
      case "fs.pick":
        return Promise.resolve(picks.shift() ?? null);
      case "ui.show":
      case "ui.update":
      case "ui.close":
        return Promise.resolve(null);
      default:
        return fail(-3, `${op} is not served`);
    }
  },
};
"#;

const DRIVER: &str = r#"
import { session } from "craft:extendscript";
globalThis.start = (source, options) => {
  globalThis.current = session(source, options);
  globalThis.current.run().then((r) => { globalThis.result = r; }, (e) => { globalThis.result = { thrown: String(e) }; });
};
globalThis.send = (event) => {
  globalThis.current.dispatch(event).then((r) => { globalThis.result = r; }, (e) => { globalThis.result = { thrown: String(e) }; });
};
"#;

struct Es {
    context: Context,
    _runtime: Runtime,
}

impl Es {
    fn new(files: Value, folders: Value) -> Es {
        let runtime = Runtime::new().unwrap();
        let mut resolver = BuiltinResolver::default().with_module("driver");
        let mut loader = BuiltinLoader::default().with_module("driver", DRIVER);
        for (name, source) in PRELUDES {
            resolver = resolver.with_module(format!("craft:{name}"));
            loader = loader.with_module(format!("craft:{name}"), *source);
        }
        runtime.set_loader(resolver, loader);
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            ctx.eval::<(), _>(HOST).unwrap();
            ctx.eval::<(), _>(format!("seed({files}, {folders})")).unwrap();
            Module::import(&ctx, "driver").unwrap();
            while ctx.execute_pending_job() {}
        });
        Es { context, _runtime: runtime }
    }

    fn eval(&self, script: &str) -> Value {
        self.context.with(|ctx| {
            if ctx.eval::<(), _>(script).is_err() {
                panic!("{script}: {:?}", ctx.catch());
            }
            while ctx.execute_pending_job() {}
            let text: String = ctx.eval("JSON.stringify(globalThis.result ?? null)").unwrap();
            serde_json::from_str(&text).unwrap()
        })
    }

    fn run(&self, source: &str, options: Value) -> Value {
        self.eval(&format!("globalThis.result = undefined; start({}, {options})", json!(source)))
    }

    fn send(&self, surface: &str, rev: u64, widget: &str, value: Value) -> Value {
        let event = json!({ "surface": surface, "rev": rev, "widget": widget, "value": value });
        self.eval(&format!("globalThis.result = undefined; send({event})"))
    }

    fn json(&self, expression: &str) -> Value {
        self.context.with(|ctx| {
            let text: String = ctx.eval(format!("JSON.stringify({expression})")).unwrap_or_else(|_| panic!("{expression}: {:?}", ctx.catch()));
            serde_json::from_str(&text).unwrap()
        })
    }

    fn calls(&self, op: &str) -> Vec<Value> {
        self.json("history()").as_array().unwrap().iter().filter(|call| call["op"] == op).cloned().collect()
    }
}

fn seeded() -> Es {
    Es::new(
        json!({
            "~/notes.txt": "alpha\nbeta\ngamma",
            "~/data/a.txt": "1",
            "~/data/b.txt": "2",
            "~/data/c.csv": "3",
            "~/My Docs/a b.txt": "spaced",
            "~/scripts/lib/util.jsxinc": "function double(n) { return n * 2; }",
            "~/scripts/shared/greet.jsxinc": "function greet(n) { return 'hi ' + n; }",
            "~/extra.jsx": "var fromEval = 'evaluated'; fromEval.length",
            "~/config.xml": "<config version=\"2\"><entry name=\"a\">One</entry><entry name=\"b\">Two &amp; more</entry><!-- c --></config>",
            "/private/secret.txt": "no",
        }),
        json!(["~/data", "~/scripts", "~/scripts/lib", "~/scripts/shared", "~/My Docs"]),
    )
}

fn validated(call: &Value) -> Value {
    let spec: SurfaceSpec = serde_json::from_value(call["spec"].clone()).unwrap();
    spec.check().unwrap();
    let tree: Node = serde_json::from_value(call["tree"].clone()).unwrap();
    tree.validate().unwrap();
    call["tree"].clone()
}

#[test]
fn corpus_of_snippets_runs_to_the_expected_output() {
    let corpus: [(&str, &str); 23] = [
        ("$.writeln(\"Hello, World!\");", "Hello, World!\n"),
        ("var a = [3, 1, 2]; a.sort(); $.write(a.join(\",\")); $.writeln(\"!\");", "1,2,3!\n"),
        (
            "var u = new UnitValue(1, \"in\"); $.writeln(u.as(\"pt\")); $.writeln(UnitValue(\"2.54 cm\").as(\"in\").toFixed(4)); var v = UnitValue(36, \"pt\"); v.convert(\"in\"); $.writeln(v);",
            "72\n1.0000\n0.5 in\n",
        ),
        (
            "$.writeln(new UnitValue(144, \"px\").as(\"in\")); $.writeln(UnitValue(\"3 picas\").as(\"pt\")); $.writeln(UnitValue(\"5 furlongs\").type);",
            "2\n36\n?\n",
        ),
        ("$.writeln(localize(\"%1 of %2\", 3, 5)); $.writeln(localize({ en: \"Hello\", de: \"Hallo\" }));", "3 of 5\nHello\n"),
        (
            "var f = new File(\"~/notes.txt\"); var lines = []; try { f.open(\"r\"); while (!f.eof) lines.push(f.readln()); f.close(); } catch (e) { lines = [\"caught\"]; } $.writeln(lines.length + \" \" + lines[2]);",
            "3 gamma\n",
        ),
        (
            "var f = File(\"~/out.txt\"); f.open(\"w\"); f.writeln(\"one\"); f.write(\"two\"); f.close(); f.open(\"r\"); $.writeln(f.read().replace(\"\\n\", \"|\"));",
            "one|two\n",
        ),
        (
            "var f = File(\"~/notes.txt\"); f.open(\"a\"); f.write(\"\\ndelta\"); f.close(); f.open(\"r\"); f.seek(-5, 2); $.writeln(f.read());",
            "delta\n",
        ),
        (
            "var names = []; var list = Folder(\"~/data\").getFiles(\"*.txt\"); for (var i = 0; i < list.length; i++) names.push(list[i].name); $.writeln(names.join(\",\"));",
            "a.txt,b.txt\n",
        ),
        (
            "var f = File(\"~/My Docs/a b.txt\"); $.writeln(f.name); $.writeln(f.displayName); $.writeln(f.path); $.writeln(f.fsName); $.writeln(f.parent.exists); $.writeln(f.length);",
            "a%20b.txt\na b.txt\n~/My%20Docs\n~/My Docs/a b.txt\ntrue\n6\n",
        ),
        ("#include \"lib/util.jsxinc\"\n$.writeln(double(21));", "42\n"),
        ("#includepath \"shared;lib\"\n#include \"greet.jsxinc\"\n//@include \"util.jsxinc\"\n$.writeln(greet(double(2)));", "hi 4\n"),
        ("var n = $.evalFile(File(\"~/extra.jsx\")); $.writeln(n);", "9\n"),
        (
            "var x = new XML(File(\"~/config.xml\").open(\"r\") ? \"<a/>\" : \"\"); var f = File(\"~/config.xml\"); f.open(\"r\"); var c = new XML(f.read()); f.close(); $.writeln(c.attribute(\"version\")); $.writeln(c.entry.length()); $.writeln(c.entry[1].text()); $.writeln(c.entry[0][\"@name\"]); $.writeln(x.name());",
            "2\n2\nTwo & more\na\na\n",
        ),
        (
            "var doc = new XML(\"<list/>\"); doc.appendChild(new XML(\"<entry id=\\\"1\\\">x &lt; y</entry>\")); doc.appendChild(\"<entry id='2'/>\"); $.writeln(doc.toXMLString()); $.writeln(doc.descendants(\"entry\").length());",
            "<list><entry id=\"1\">x &lt; y</entry><entry id=\"2\"/></list>\n2\n",
        ),
        (
            "var f = File(\"~/missing.txt\"); $.writeln(f.exists); $.writeln(f.open(\"r\")); $.writeln(f.error); var p = File(\"/private/secret.txt\"); $.writeln(p.open(\"r\")); $.writeln(p.error);",
            "false\nfalse\n~/missing.txt does not exist\nfalse\npermission needed: files.read\n",
        ),
        (
            "try { null.x; } catch (e) { $.writeln(e.name); } try { throw new Error(\"boom\"); } catch (e) { $.writeln(e.message); }",
            "TypeError\nboom\n",
        ),
        (
            "var d = new Folder(\"~/made/inner\"); $.writeln(d.exists); $.writeln(d.create()); $.writeln(d.exists); $.writeln(d.parent.name);",
            "false\ntrue\ntrue\nmade\n",
        ),
        (
            "var r = Math.random(); var t = new Date().getTime(); var seen = File(\"~/notes.txt\").exists; var f = new File(\"~/rand.txt\"); f.open(\"w\"); f.write(r + \" \" + t); f.close(); $.writeln(r + \" \" + t);",
            "",
        ),
        (
            "$.writeln(File($.fileName).name); $.writeln(Folder.current.fsName); Folder.current = \"~/data\"; $.writeln(File(\"a.txt\").exists);",
            "corpus.jsx\n~/scripts\ntrue\n",
        ),
        (
            "counter = (typeof counter == \"undefined\") ? 0 : counter + 1; File(\"~/x.txt\").exists; File(\"~/y.txt\").exists; $.writeln(counter);",
            "0\n",
        ),
        (
            "var top = 5; function twice(n) { return n * 2; } $.writeln($.global.top); $.global.top = 6; $.writeln(top); $.writeln($.global.twice(top)); $.writeln(this === $.global); (function () { made = 3; })(); $.writeln($.global.made + \" \" + made); $.writeln(typeof missing);",
            "5\n6\n12\ntrue\n3 3\nundefined\n",
        ),
        (
            "$.evalFile(File(\"~/extra.jsx\")); $.writeln(fromEval); $.writeln($.global.fromEval); fromEval = \"changed\"; $.writeln($.global.fromEval);",
            "evaluated\nevaluated\nchanged\n",
        ),
    ];
    for (index, (source, expected)) in corpus.into_iter().enumerate() {
        let es = seeded();
        let result = es.run(source, json!({ "path": "~/scripts/corpus.jsx" }));
        assert_eq!(result["state"], "done", "snippet {index}: {result}");
        assert_eq!(result["errors"], json!([]), "snippet {index}: {result}");
        if index == 18 {
            let written = es.json("files()['~/rand.txt']");
            assert_eq!(result["output"], json!(format!("{}\n", written.as_str().unwrap())), "snippet {index}");
            assert_eq!(es.calls("fs.write").len(), 1);
        } else {
            assert_eq!(result["output"], expected, "snippet {index}");
        }
    }
}

#[test]
fn the_value_of_the_last_expression_is_the_result() {
    let es = seeded();
    let result = es.run("var x = 20; x + 22;", json!({}));
    assert_eq!(result, json!({ "state": "done", "output": "", "value": 42, "errors": [], "windows": [] }));
}

#[test]
fn a_jsxbin_script_is_refused_with_a_clear_error() {
    let es = seeded();
    let result = es.run("@JSXBIN@ES@2.0@MyBbyBn0AB", json!({ "path": "~/tool.jsxbin" }));
    assert_eq!(result["state"], "done");
    assert_eq!(
        result["errors"],
        json!(["Error: ~/tool.jsxbin is a compiled .jsxbin script, which this runtime cannot decode yet; run its .jsx source"])
    );
}

#[test]
fn a_missing_include_fails_closed() {
    let es = seeded();
    let result = es.run("#include \"nowhere.jsx\"\n$.writeln(1);", json!({ "path": "~/a.jsx" }));
    assert_eq!(result["errors"], json!(["Error: #include nowhere.jsx was not found from ~/a.jsx"]));
    assert_eq!(result["output"], "");
}

#[test]
fn a_dialog_with_groups_sliders_and_buttons_renders_as_a_tree_and_its_callbacks_fire() {
    let es = seeded();
    let source = r#"
var w = new Window("dialog", "Adjust");
var g = w.add("group");
g.add("statictext", undefined, "Amount");
var s = g.add("slider", undefined, 50, 0, 100);
s.helpTip = "Amount";
var shown = g.add("statictext", undefined, "50");
s.onChanging = function () { shown.text = String(Math.round(this.value)); };
var b = w.add("group");
var reset = b.add("button", undefined, "Reset");
reset.onClick = function () { s.value = 0; shown.text = "zero"; };
b.add("button", undefined, "OK", { name: "ok" });
b.add("button", undefined, "Cancel", { name: "cancel" });
var result = w.show();
$.writeln("result " + result + " amount " + s.value);
"#;
    let first = es.run(source, json!({}));
    assert_eq!(first, json!({ "state": "waiting", "output": "", "errors": [], "windows": ["script-1"] }));
    let shows = es.calls("ui.show");
    assert_eq!(shows.len(), 1);
    assert_eq!(shows[0]["spec"], json!({ "surface": "window", "key": "script-1", "title": "Adjust", "kind": "modal" }));
    assert_eq!(shows[0]["rev"], 1);
    assert_eq!(
        validated(&shows[0]),
        json!({ "type": "column", "children": [
            { "type": "row", "children": [
                { "type": "label", "text": "Amount" },
                { "type": "slider", "id": "script-1.3", "label": "Amount", "value": 50, "min": 0, "max": 100, "hint": "Amount" },
                { "type": "label", "text": "50" },
            ] },
            { "type": "row", "children": [
                { "type": "button", "id": "script-1.6", "label": "Reset" },
                { "type": "button", "id": "script-1.7", "label": "OK", "variant": "primary" },
                { "type": "button", "id": "script-1.8", "label": "Cancel" },
            ] },
        ] })
    );

    assert_eq!(es.send("script-1", 1, "script-1.3", json!(75.4))["state"], "waiting");
    let updates = es.calls("ui.update");
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0]["rev"], 2);
    assert_eq!(updates[0]["tree"]["children"][0]["children"][1]["value"], 75.4);
    assert_eq!(updates[0]["tree"]["children"][0]["children"][2], json!({ "type": "label", "text": "75" }));

    assert_eq!(es.send("script-1", 1, "script-1.6", Value::Null)["state"], "waiting");
    assert_eq!(es.calls("ui.update").len(), 1);

    es.send("script-1", 2, "script-1.6", Value::Null);
    let updates = es.calls("ui.update");
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[1]["tree"]["children"][0]["children"][2], json!({ "type": "label", "text": "zero" }));

    let done = es.send("script-1", 3, "script-1.7", Value::Null);
    assert_eq!(done, json!({ "state": "done", "output": "result 1 amount 0\n", "errors": [], "windows": [] }));
    assert_eq!(es.calls("ui.show").len(), 1);
    assert_eq!(es.calls("ui.close").len(), 1);
}

#[test]
fn a_dockable_panel_from_a_resource_string_docks_and_its_callbacks_write_once_per_click() {
    let es = seeded();
    let source = r#"
(function (thisObj) {
  var pal = thisObj instanceof Panel ? thisObj : new Window("palette", "Tools");
  var res = "group { orientation:'column', field: EditText { text:'Layer' }, go: Button { text:'Rename' }, list: DropDownList { properties:{ items:['A','B'] } }, flag: Checkbox { text:'Keep' } }";
  pal.grp = pal.add(res);
  pal.grp.go.onClick = function () {
    var f = new File("~/log.txt");
    f.open("a");
    f.writeln(pal.grp.field.text + ":" + pal.grp.list.selection.text + ":" + pal.grp.flag.value);
    f.close();
  };
  pal.grp.list.selection = 0;
  if (pal instanceof Window) pal.show();
})(this);
"#;
    let first = es.run(source, json!({ "dock": { "title": "Renamer" } }));
    assert_eq!(first["state"], "waiting");
    let shows = es.calls("ui.show");
    assert_eq!(shows[0]["spec"], json!({ "surface": "dock", "key": "script-1", "title": "Renamer" }));
    assert_eq!(
        validated(&shows[0]),
        json!({ "type": "column", "children": [ { "type": "column", "children": [
            { "type": "text-input", "id": "script-1.2", "label": "Text", "value": "Layer" },
            { "type": "button", "id": "script-1.3", "label": "Rename" },
            { "type": "select", "id": "script-1.4", "label": "Choice", "options": ["A", "B"], "selected": 0 },
            { "type": "checkbox", "id": "script-1.5", "label": "Keep", "value": false },
        ] } ] })
    );
    es.send("script-1", 1, "script-1.2", json!("Hero"));
    es.send("script-1", 2, "script-1.4", json!(1));
    es.send("script-1", 3, "script-1.5", json!(true));
    es.send("script-1", 4, "script-1.3", Value::Null);
    let again = es.send("script-1", 4, "script-1.3", Value::Null);
    assert_eq!(again["state"], "waiting");
    assert_eq!(es.json("files()['~/log.txt']"), "Hero:B:true\nHero:B:true\n");
    assert_eq!(es.calls("fs.write").len(), 2);
    assert_eq!(es.calls("ui.show").len(), 1);
}

#[test]
fn alert_confirm_and_prompt_are_modal_dialogs() {
    let es = seeded();
    let source = "alert(\"Saved\"); var name = prompt(\"Name?\", \"Ada\"); $.writeln(name + \" \" + confirm(\"Sure?\"));";
    assert_eq!(es.run(source, json!({}))["state"], "waiting");
    let alert = &es.calls("ui.show")[0];
    assert_eq!(
        validated(alert),
        json!({ "type": "column", "children": [
            { "type": "label", "text": "Saved" },
            { "type": "button", "id": "script-1.2", "label": "OK", "variant": "primary" },
        ] })
    );
    es.send("script-1", 1, "script-1.2", Value::Null);
    let prompt = &es.calls("ui.show")[1];
    assert_eq!(prompt["spec"]["key"], "script-2");
    validated(prompt);
    es.send("script-2", 1, "script-2.2", json!("Grace"));
    es.send("script-2", 2, "script-2.5", Value::Null);
    es.send("script-3", 1, "script-3", json!({ "activate": "close" }));
    let done = es.json("globalThis.result");
    assert_eq!(done["output"], "Grace false\n");
    assert_eq!(done["state"], "done");
}

#[test]
fn file_dialogs_go_through_fs_pick() {
    let es = seeded();
    es.eval("picks.push('~/notes.txt', null)");
    let result = es.run("var f = File.openDialog(\"Pick\"); $.writeln(f.displayName); $.writeln(Folder.selectDialog(\"Where?\"));", json!({}));
    assert_eq!(result["output"], "notes.txt\nnull\n");
    assert_eq!(es.calls("fs.pick").len(), 2);
}

#[test]
fn every_prelude_is_named_for_the_worker() {
    let names: Vec<&str> = PRELUDES.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["extendscript", "extendscript/files", "extendscript/units", "extendscript/xml", "scriptui"]);
}

#[test]
fn implicit_globals_stay_inside_their_session() {
    let es = seeded();
    let first = es.run("counter = (typeof counter == \"undefined\") ? 0 : counter + 1; File(\"~/x.txt\").exists; $.writeln(counter);", json!({}));
    assert_eq!(first["output"], "0\n");
    assert_eq!(es.json("typeof globalThis.counter"), "undefined");
    let second = es.run("$.writeln(typeof counter);", json!({}));
    assert_eq!(second["output"], "undefined\n");
}

#[test]
fn window_events_run_on_the_live_script_and_only_new_host_reads_replay_it() {
    let es = seeded();
    let source = r#"
var w = new Window("dialog", "Live");
var s = w.add("slider", undefined, 0, 0, 100);
var seen = w.add("statictext", undefined, "0");
var moves = 0;
s.onChanging = function () { moves++; seen.text = String(moves); };
var b = w.add("button", undefined, "Read");
b.onClick = function () { var f = File("~/notes.txt"); f.open("r"); seen.text = f.readln(); f.close(); };
w.add("button", undefined, "OK", { name: "ok" });
$.writeln(File("~/notes.txt").exists);
w.show();
$.writeln(moves + " " + seen.text);
"#;
    es.eval(&format!(
        "globalThis.attempts = 0; globalThis.result = undefined; start({}, {{ globals: () => {{ globalThis.attempts++; return {{}}; }} }})",
        json!(source)
    ));
    assert_eq!(es.json("globalThis.result.state"), "waiting");
    assert_eq!(es.json("attempts"), 2);
    for rev in 1..=30 {
        assert_eq!(es.send("script-1", rev, "script-1.1", json!(rev))["state"], "waiting");
    }
    assert_eq!(es.json("attempts"), 2);
    assert_eq!(es.calls("ui.update").len(), 30);
    assert_eq!(es.calls("ui.update")[29]["tree"]["children"][1], json!({ "type": "label", "text": "30" }));
    es.send("script-1", 31, "script-1.3", Value::Null);
    assert_eq!(es.json("attempts"), 5);
    assert_eq!(es.calls("ui.update")[30]["tree"]["children"][1], json!({ "type": "label", "text": "alpha" }));
    let done = es.send("script-1", 32, "script-1.4", Value::Null);
    assert_eq!(done, json!({ "state": "done", "output": "true\n30 alpha\n", "errors": [], "windows": [] }));
    assert_eq!(es.json("attempts"), 6);
    assert_eq!(es.calls("ui.show").len(), 1);
    assert_eq!(es.calls("ui.update").len(), 31);
    assert_eq!(es.calls("ui.close").len(), 1);
}

#[test]
fn a_failed_write_replays_the_script_into_its_error_path() {
    let es = seeded();
    let result = es.run(
        "var f = File(\"/private/out.txt\"); f.open(\"w\"); f.write(\"x\"); $.writeln(f.close()); $.writeln(f.error); $.writeln(Folder(\"~/kept\").create());",
        json!({}),
    );
    assert_eq!(result, json!({ "state": "done", "output": "false\npermission needed: files.read\ntrue\n", "errors": [], "windows": [] }));
    assert_eq!(es.calls("fs.write").len(), 1);
    assert_eq!(es.calls("fs.mkdir").len(), 1);
    assert_eq!(es.json("files()['/private/out.txt'] ?? null"), Value::Null);
}

#[test]
fn a_session_that_records_too_much_host_data_stops_with_a_clear_error() {
    let es = seeded();
    es.eval("seed({ '~/big.txt': 'x'.repeat(40 * 1024 * 1024) }, [])");
    let result = es.run(
        "var f = File(\"~/big.txt\"); f.open(\"r\"); var s = f.read(); f.close(); File(\"~/notes.txt\").exists; $.writeln(s.length);",
        json!({}),
    );
    assert_eq!(
        result,
        json!({ "state": "done", "output": "", "errors": ["Error: the ExtendScript session was stopped: it waited on the host so often that replaying it passed 1000000 recorded steps, or it recorded more than 64 MiB of host data"], "windows": [] })
    );
}

#[test]
fn a_session_that_waits_on_the_host_too_often_stops_and_closes_its_windows() {
    let es = seeded();
    let result = es.run("var p = new Window(\"palette\", \"Busy\"); p.add(\"button\", undefined, \"Go\"); p.show(); for (var i = 0; i < 5000; i++) File(\"~/n\" + i + \".txt\").exists; $.writeln(\"never\");", json!({}));
    assert_eq!(result["output"], "");
    assert_eq!(
        result["errors"],
        json!([
            "Error: the ExtendScript session was stopped: it waited on the host so often that replaying it passed 1000000 recorded steps, or it recorded more than 64 MiB of host data"
        ])
    );
    assert_eq!(result["state"], "done");
    assert_eq!(es.calls("ui.show").len(), 1);
    assert_eq!(es.calls("ui.close"), [json!({ "op": "ui.close", "path": "script-1", "tree": null, "spec": null, "rev": null })]);
}
