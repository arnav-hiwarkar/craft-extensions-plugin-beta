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
import { decode } from "craft:extendscript/jsxbin";
globalThis.decoded = (source) => decode(source, "~/loop.jsxbin");
globalThis.start = (source, options) => {
  const alerts = [];
  let calls = 0;
  const globals = () => ({
    alert: (text) => { alerts.push(String(text)); },
    MyMethod: (n) => n * 2,
    AnotherMethod: (text) => text.length,
    callme: (n) => n - 2,
    document: { getElementById: (id) => `#${id}` },
    testMethod: () => {
      if (++calls > 3) throw new Error("testMethod stops the loop");
      return 60000;
    },
  });
  session(source, { ...options, globals }).run().then(
    (r) => { globalThis.result = { ...r, alerts }; },
    (e) => { globalThis.result = { thrown: String(e) }; },
  );
};
"#;

macro_rules! samples {
    ($version:literal: $($name:ident),* $(,)?) => {
        &[$((
            stringify!($name),
            include_str!(concat!("../src/jsxbin/samples/", $version, "/", stringify!($name), ".jsx")),
            include_str!(concat!("../src/jsxbin/samples/", $version, "/", stringify!($name), ".jsxbin")),
        )),*]
    };
}

type Sample = (&'static str, &'static str, &'static str);

const V2: &[Sample] = samples!("v2.0": arrays, assignment_operators, binary_arithmetic_operators, binary_bitwise_operators, comparison_operators, conditional_operator, do_while_loop, exceptions, for_in_loop, for_loop, functions, if_statement, labels, logical_operators, methods, number_systems, objects, regex, strings, switch_statement, unary_arithmetic_operators, unary_bitwise_operators, unicode_string, variables, while_loop, with_statement, xml);

const V1: &[Sample] = samples!("v1.0": arrays, assignment_operators, binary_bitwise_operators, comparison_operators, conditional_operator, do_while_loop, exceptions, for_in_loop, for_loop, functions, if_statement, labels, logical_operators, methods, objects, regex, strings, switch_statement, unary_arithmetic_operators, unary_bitwise_operators, unicode_string, variables, while_loop, with_statement, xml);

const NOT_ES_SOURCE: &[&str] = &["conditional_operator", "exceptions", "objects", "strings", "variables", "xml"];

const NEVER_ENDS: &[&str] = &["do_while_loop"];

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

    fn decode(&self, source: &str) -> String {
        self.context.with(|ctx| ctx.eval(format!("decoded({})", json!(source))).unwrap())
    }
}

fn sample(samples: &[Sample], name: &str) -> (&'static str, &'static str) {
    let (_, jsx, jsxbin) = samples.iter().find(|(n, _, _)| *n == name).unwrap();
    (jsx, jsxbin)
}

fn decoded(samples: &[Sample], name: &str) -> Value {
    Es::new(json!({})).run(sample(samples, name).1, &format!("~/{name}.jsxbin"))
}

fn finished(alerts: Value, errors: Value) -> Value {
    json!({ "state": "done", "output": "", "errors": errors, "windows": [], "alerts": alerts })
}

fn ran(alerts: Value, value: Value) -> Value {
    json!({ "state": "done", "output": "", "value": value, "errors": [], "windows": [], "alerts": alerts })
}

fn failed(error: &str) -> Value {
    finished(json!([]), json!([error]))
}

fn assert_runs_like_source(samples: &[Sample]) {
    for (name, jsx, jsxbin) in samples.iter().filter(|(name, _, _)| !NOT_ES_SOURCE.contains(name) && !NEVER_ENDS.contains(name)) {
        let compiled = Es::new(json!({})).run(jsxbin, &format!("~/{name}.jsxbin"));
        assert_eq!(compiled, Es::new(json!({})).run(jsx, &format!("~/{name}.jsx")), "{name}");
    }
}

#[test]
fn every_toolkit_compiled_v2_sample_runs_like_its_source() {
    assert_runs_like_source(V2);
}

#[test]
fn every_toolkit_compiled_v1_sample_runs_like_its_source() {
    assert_runs_like_source(V1);
}

#[test]
fn compiled_functions_and_methods_run() {
    assert_eq!(decoded(V2, "functions"), finished(json!([]), json!(["TypeError: not a function"])));
    assert_eq!(decoded(V2, "methods"), finished(json!(["foo1/2 a-Yb-Z", "m1/m3/m4 a-Xa-Xc-X"]), json!(["TypeError: not a function"])));
    assert_eq!(decoded(V1, "methods"), finished(json!(["foo1/2 a-Yb-Z", "m1/m3/m4 a-Xa-Xc-X"]), json!(["TypeError: not a function"])));
}

#[test]
fn compiled_loops_and_labels_run() {
    let inner = ["b = 0", "b = 1", "b = 2", "b = 4", "b = 5"];
    let mut alerts = vec![];
    for a in 0..4 {
        alerts.push(format!("a = {a}"));
        alerts.extend(inner.iter().map(|b| b.to_string()));
    }
    alerts.extend(["Hello".to_string(), "World".to_string()]);
    alerts.extend((0..10).map(|a| format!("a = {a}")));
    assert_eq!(decoded(V2, "labels"), finished(json!(alerts), json!([])));
    assert_eq!(decoded(V2, "while_loop"), ran(json!([]), json!(1)));
    assert_eq!(decoded(V2, "for_loop"), finished(json!([]), json!(["Error: testMethod stops the loop"])));
}

#[test]
fn compiled_try_catch_objects_and_strings_run() {
    assert_eq!(decoded(V2, "exceptions"), finished(json!([]), json!(["Error: test error throw"])));
    assert_eq!(decoded(V2, "for_in_loop"), ran(json!([]), json!("fifty")));
    assert_eq!(decoded(V2, "assignment_operators"), ran(json!([]), json!("[object Object]")));
    assert_eq!(decoded(V2, "regex"), ran(json!([]), json!("ratutum")));
    assert_eq!(decoded(V2, "binary_arithmetic_operators"), ran(json!([]), json!(232)));
}

#[test]
fn included_and_evaluated_jsxbin_files_run() {
    let (_, library) = sample(V2, "methods");
    let es = Es::new(json!({ "~/lib/methods.jsxbin": library }));
    assert_eq!(
        es.run("#include \"lib/methods.jsxbin\"\n", "~/main.jsx"),
        finished(json!(["foo1/2 a-Yb-Z", "m1/m3/m4 a-Xa-Xc-X"]), json!(["TypeError: not a function"]))
    );
    assert_eq!(
        es.run("try { $.evalFile(\"~/lib/methods.jsxbin\"); } catch (e) {}\nnew Foo(1).pyz() + px.call({ prefix: \"q-\" });", "~/main.jsx"),
        ran(json!(["foo1/2 a-Yb-Z", "m1/m3/m4 a-Xa-Xc-X"]), json!("a-Yq-X"))
    );
}

#[test]
fn a_compiled_do_while_loop_decodes_to_its_loop() {
    assert_eq!(
        Es::new(json!({})).decode(sample(V2, "do_while_loop").1),
        "var cond, test1;\nvar cond = \"50\";\nvar test1 = \"test\";\ndo {\n(test1 = \"nothing\");\n} while (cond);"
    );
}

#[test]
fn e4x_syntax_fails_with_a_named_error() {
    assert_eq!(decoded(V2, "xml"), failed("JsxbinError: ~/xml.jsxbin: the script uses E4X XML syntax, which this runtime does not run at offset 33"));
}

#[test]
fn an_unknown_node_fails_with_a_named_error() {
    let es = Es::new(json!({}));
    assert_eq!(
        es.run("@JSXBIN@ES@2.0@MyBbyBn0ABJAnAvzBjBBf0DzACByB", "~/odd.jsxbin"),
        failed("JsxbinError: ~/odd.jsxbin: the jsxbin node \"v\" is not one this decoder knows at offset 15")
    );
}

#[test]
fn an_unknown_version_fails_with_a_named_error() {
    let es = Es::new(json!({}));
    assert_eq!(
        es.run("@JSXBIN@ES@3.0@MyBn0DzABByB", "~/new.jsxbin"),
        failed("JsxbinError: ~/new.jsxbin is jsxbin version 3.0, and this decoder reads versions 1.0 and 2.0")
    );
}

#[test]
fn a_symbol_used_before_its_definition_fails_with_a_named_error() {
    let es = Es::new(json!({}));
    assert_eq!(
        es.run("@JSXBIN@ES@2.0@MyBbyBn0ABJAnAjCf0DzACByB", "~/broken.jsxbin"),
        failed("JsxbinError: ~/broken.jsxbin: symbol 2 is used before it is defined at offset 16")
    );
}

#[test]
fn a_truncated_file_fails_with_a_named_error() {
    let es = Es::new(json!({}));
    assert_eq!(
        es.run("@JSXBIN@ES@2.0@MyBbyBn0AB", "~/cut.jsxbin"),
        failed("JsxbinError: ~/cut.jsxbin: the count 1 does not fit the data at offset 10")
    );
}
