use craft_ext_compat::PRELUDES;
use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::{Context, Module, Runtime};
use serde_json::{Value, json};

const HOST: &str = r#"
const disk = new Map();
globalThis.seed = (files) => {
  for (const [path, body] of Object.entries(files)) disk.set(path, body);
};
globalThis.craft = {
  call(op, args) {
    if (op === "fs.read" && disk.has(args.path)) return Promise.resolve(disk.get(args.path));
    if (op === "fs.stat" && disk.has(args.path)) return Promise.resolve({ kind: "file", size: disk.get(args.path).length, modified: 0 });
    return Promise.reject(Object.assign(new Error(`${args.path} does not exist`), { code: -2 }));
  },
};
"#;

const DRIVER: &str = r#"
import { session } from "craft:extendscript";
globalThis.start = (source, options) => {
  session(source, options).run().then((r) => { globalThis.result = r; }, (e) => { globalThis.result = { thrown: String(e) }; });
};
"#;

const FUNCTIONS: &str = "@JSXBIN@ES@2.0@BBDMBzFjHjSjFjFjUBBzEjOjBjNjFCBBBbBCzBhLDCDFeHiIjFjMjMjPhMhAVCFeBhBDBBzDjBjEjEENnCzBjBFzBjCGBBBbBCDVFVGJBCDCDEVBBFeDiBjOjOnFeBhAEVECFdCFdDn";
const FUNCTIONS_JSX: &str = r#"function greet(name) { return "Hello, " + name + "!"; }
var add = function (a, b) { return a + b; };
greet("Ann") + " " + add(2, 3);"#;

const LOOPS: &str = "@JSXBIN@ES@2.0@BBIDBBzFjUjPjUjBjMBFdALBDBBzBjJCFdACzBhcDVCFdKQzChLhLEnVCBBCOBCzChdhdFVCFdFaBnnJBSzChLhdGVBVCDBBzBjOHFdAfBFbyBBCJBQEnVHOBCzBheIVHFdDKBnnDBCzEjLjFjZjTJFeAzBjPKWCBjBFdBBjCFdCGBDBBzBjLLnVKJBSGVJVLHBBBBJBSzChNhdMVBFdBCIVBFdhGJBEXADVBVHVJzEjKjPjJjONBFeBhMn";
const LOOPS_JSX: &str = r#"var total = 0;
for (var i = 0; i < 10; i++) { if (i == 5) continue; total += i; }
var n = 0;
while (true) { n++; if (n > 3) break; }
var keys = "", o = { a: 1, b: 2 };
for (var k in o) keys += k;
do { total -= 1; } while (total > 38);
[total, n, keys].join(",");"#;

const TRY_CATCH: &str = "@JSXBIN@ES@2.0@BBFDBBzDjMjPjHBAAeBBBBdBEVzFiFjSjSjPjSCBFeEjCjPjPjNyyzBjFDBBBJBEXVBzEjQjVjTjIEBXVDzHjNjFjTjTjBjHjFFnyBBBJBEXVBEBFeEjEjPjOjFnDBBzFjQjPjJjOjUGWCBjYFdDFjUjIjFhAjZFdEJBEXVBEBCzBhKHXVGzBjYIRVGFeFjUjIjFhAjZnJBEXVBzEjKjPjJjOJBFeBjcn";
const TRY_CATCH_JSX: &str = r#"var log = [];
try { throw new Error("boom"); } catch (e) { log.push(e.message); } finally { log.push("done"); }
var point = { x: 3, "the y": 4 };
log.push(point.x * point["the y"]);
log.join("|");"#;

const STRINGS: &str = "@JSXBIN@ES@2.0@BBDMBzEjLjJjOjEBBzBjWCBBBcBPzGjUjZjQjFjPjGDVCDnFeGjOjVjNjCjFjSBbBFeBjOnFeGjTjUjSjJjOjHBbBFeBjTyBbBFeBhfJBEXVzBhEEzHjXjSjJjUjFjMjOFBCzBhLGCGEVBBFdBnEVBBFeBjYnEVBBFannJBUEXZCjChLBjHzEjUjFjTjUHBFeHjBjCnJ2DhGhCKjDnFd8AAAAAAnYlfFdA";
const STRINGS_JSX: &str = r#"function kind(v) {
  switch (typeof v) { case "number": return "n"; case "string": return "s"; default: return "?"; }
}
$.writeln(kind(1) + kind("x") + kind(null));
/b+/g.test("ab\u00e9\u2603\x22\nc") ? -1.5 : 0;"#;

struct Es {
    context: Context,
    _runtime: Runtime,
}

impl Es {
    fn new(files: Value) -> Es {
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
            ctx.eval::<(), _>(format!("seed({files})")).unwrap();
            Module::import(&ctx, "driver").unwrap();
            while ctx.execute_pending_job() {}
        });
        Es { context, _runtime: runtime }
    }

    fn run(&self, source: &str, path: &str) -> Value {
        self.context.with(|ctx| {
            let script = format!("globalThis.result = undefined; start({}, {})", json!(source), json!({ "path": path }));
            if ctx.eval::<(), _>(script).is_err() {
                panic!("{:?}", ctx.catch());
            }
            while ctx.execute_pending_job() {}
            let text: String = ctx.eval("JSON.stringify(globalThis.result ?? null)").unwrap();
            serde_json::from_str(&text).unwrap()
        })
    }
}

fn done(output: &str, value: Value) -> Value {
    json!({ "state": "done", "output": output, "value": value, "errors": [], "windows": [] })
}

fn failed(error: &str) -> Value {
    json!({ "state": "done", "output": "", "errors": [error], "windows": [] })
}

fn round_trip(jsxbin: &str, jsx: &str) -> Value {
    let es = Es::new(json!({}));
    let decoded = es.run(jsxbin, "~/script.jsxbin");
    assert_eq!(decoded, es.run(jsx, "~/script.jsx"));
    decoded
}

#[test]
fn functions_decode_and_run_like_their_source() {
    assert_eq!(round_trip(FUNCTIONS, FUNCTIONS_JSX), done("", json!("Hello, Ann! 5")));
}

#[test]
fn loops_decode_and_run_like_their_source() {
    assert_eq!(round_trip(LOOPS, LOOPS_JSX), done("", json!("38,4,ab")));
}

#[test]
fn try_catch_and_objects_decode_and_run_like_their_source() {
    assert_eq!(round_trip(TRY_CATCH, TRY_CATCH_JSX), done("", json!("boom|done|12")));
}

#[test]
fn strings_switches_and_regexps_decode_and_run_like_their_source() {
    assert_eq!(round_trip(STRINGS, STRINGS_JSX), done("ns?\n", json!(-1.5)));
}

#[test]
fn included_and_evaluated_jsxbin_files_run() {
    let es = Es::new(json!({ "~/lib/functions.jsxbin": FUNCTIONS }));
    assert_eq!(es.run("#include \"lib/functions.jsxbin\"\ngreet(\"Bo\");", "~/main.jsx"), done("", json!("Hello, Bo!")));
    assert_eq!(es.run("$.evalFile(\"~/lib/functions.jsxbin\");", "~/main.jsx"), done("", json!("Hello, Ann! 5")));
}

#[test]
fn an_unknown_node_fails_with_a_named_error() {
    let es = Es::new(json!({}));
    assert_eq!(
        es.run("@JSXBIN@ES@2.0@BBBq", "~/odd.jsxbin"),
        failed("JsxbinError: ~/odd.jsxbin: the jsxbin node \"q\" is not one this decoder knows at offset 4")
    );
}

#[test]
fn an_unknown_version_fails_with_a_named_error() {
    let es = Es::new(json!({}));
    assert_eq!(
        es.run("@JSXBIN@ES@1.0@BBA", "~/old.jsxbin"),
        failed("JsxbinError: ~/old.jsxbin is jsxbin version 1.0, and this decoder reads version 2.0")
    );
}

#[test]
fn a_symbol_used_before_its_definition_fails_with_a_named_error() {
    let es = Es::new(json!({}));
    assert_eq!(
        es.run("@JSXBIN@ES@2.0@BBBJBVC", "~/broken.jsxbin"),
        failed("JsxbinError: ~/broken.jsxbin: symbol 2 is used before it is defined at offset 7")
    );
}
