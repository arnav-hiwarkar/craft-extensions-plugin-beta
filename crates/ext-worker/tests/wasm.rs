use craft_ext_host::wasm::{Filter, LogFn, Plugin};
use craft_ext_ipc::{Access, Buffer, Channel, EngineKind, Error, Fault, Format, Layout, Level, Message};
use serde_json::{Value, json};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HALFTONE: &[u8] = include_bytes!("fixtures/wasm/halftone.wasm");
const VIGNETTE: &[u8] = include_bytes!("fixtures/wasm/cross_vignette.wasm");

const HOSTILE: &str = r#"(module
  (import "craft" "log" (func $log (param i32 i32 i32)))
  (import "craft" "result" (func $result (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 16) "null")
  (data (i32.const 32) "flood")
  (func (export "craft_abi") (result i32) (i32.const 1))
  (func (export "craft_alloc") (param i32) (result i32) (i32.const 4096))
  (func (export "craft_reset"))
  (func (export "craft_filter") (param i32 i32 i32 i32 i32) (result i32)
    (loop $spin (br $spin))
    (i32.const 0))
  (func (export "craft_describe") (result i32)
    (local $i i32)
    (loop $more
      (call $log (i32.const 1) (i32.const 32) (i32.const 5))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $more (i32.lt_u (local.get $i) (i32.const 100000))))
    (drop (call $result (i32.const 16) (i32.const 4)))
    (i32.const 0))
  (func (export "craft_update") (param i32 i32) (result i32)
    (loop $grow (br_if $grow (i32.ne (memory.grow (i32.const 16)) (i32.const -1))))
    unreachable))"#;

struct Worker {
    channel: Channel,
    process: Child,
    _cache: tempfile::TempDir,
}

impl Worker {
    fn start(package: &[u8]) -> Worker {
        let cache = tempfile::tempdir().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_craft-plugin-worker"));
        command.env("CRAFT_WORKER_CACHE", cache.path());
        let (mut channel, process) = Channel::spawn(&mut command).unwrap();
        channel.hello().unwrap();
        channel.send(&Message::Load { engine: EngineKind::Wasm, manifest: Vec::new(), package: package.to_vec() }).unwrap();
        Worker { channel, process, _cache: cache }
    }

    fn call(&mut self, id: u64, method: &str, args: &Value) {
        self.channel.send(&Message::Call { id, method: method.into(), args: cbor(&serde_json::to_vec(args).unwrap()) }).unwrap();
    }

    fn reply(&mut self, id: u64) -> (Vec<Message>, Result<Vec<u8>, Fault>) {
        let mut logs = Vec::new();
        loop {
            match self.channel.recv().unwrap() {
                Message::Reply { id: got, result } if got == id => return (logs, result),
                log @ Message::Log { .. } => logs.push(log),
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn run(&mut self, id: u64, input: &Value, mut host: impl FnMut(&str, Value) -> Result<Value, Fault>) -> (Vec<String>, Result<Value, Fault>) {
        self.call(id, "run", input);
        let mut asked = Vec::new();
        loop {
            match self.channel.recv().unwrap() {
                Message::Reply { id: got, result } if got == id => return (asked, result.map(|bytes| uncbor(&bytes))),
                Message::Call { id: call, method, args } => {
                    asked.push(method.clone());
                    let result = host(&method, uncbor(&args)).map(|value| cbor(&serde_json::to_vec(&value).unwrap()));
                    self.channel.send(&Message::Reply { id: call, result }).unwrap();
                }
                Message::Log { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn refused(package: &[u8]) -> String {
        let mut worker = Worker::start(package);
        let Message::Log { level: Level::Error, text } = worker.channel.recv().unwrap() else { panic!("expected an error log") };
        assert!(matches!(worker.channel.recv(), Err(Error::Closed)));
        assert_eq!(worker.process.wait().unwrap().code(), Some(1));
        text
    }

    fn shutdown(mut self) {
        self.channel.send(&Message::Shutdown).unwrap();
        assert!(self.process.wait().unwrap().success());
    }
}

fn cbor(json: &[u8]) -> Vec<u8> {
    let len = json.len();
    let mut out = match len {
        0..24 => vec![0x40 | len as u8],
        24..256 => vec![0x58, len as u8],
        _ => [&[0x59][..], &u16::try_from(len).unwrap().to_be_bytes()].concat(),
    };
    out.extend_from_slice(json);
    out
}

fn uncbor(bytes: &[u8]) -> Value {
    let body = match bytes[0] {
        head @ 0x40..0x58 => &bytes[1..][..usize::from(head - 0x40)],
        0x58 => &bytes[2..][..usize::from(bytes[1])],
        0x59 => &bytes[3..][..usize::from(u16::from_be_bytes([bytes[1], bytes[2]]))],
        head => panic!("not a short CBOR byte string: {head:#x}"),
    };
    serde_json::from_slice(body).unwrap()
}

fn image(width: u32, height: u32) -> Vec<f32> {
    (0..width * height)
        .flat_map(|i| {
            let (x, y) = (i % width, i / width);
            let a = [1.0, 0.5, 0.0, 0.75][(x as usize + y as usize) % 4];
            [(x * 7 % 13) as f32 / 12.0 * a, y as f32 / height as f32 * a, ((x + y) % 5) as f32 / 4.0 * a, a]
        })
        .collect()
}

fn wasmi(module: &[u8], ctx: &Value, width: u32, height: u32) -> Vec<u8> {
    let log: LogFn = Arc::new(|_, _, _| {});
    let mut filter = Filter::new(&Plugin::load("fixture", module).unwrap(), log).unwrap();
    let mut pixels = image(width, height);
    filter.run(ctx, &mut pixels, width, height, &|| Ok(())).unwrap();
    pixels.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn wasmtime(module: &[u8], ctx: &Value, layout: Layout, rows: Option<u32>) -> Vec<u8> {
    let mut buffer = Buffer::create(layout).unwrap();
    let source: Vec<u8> = image(layout.width, layout.height).iter().flat_map(|v| v.to_le_bytes()).collect();
    for (y, row) in source.chunks(layout.row_bytes()).enumerate() {
        buffer.row_mut(y as u32).unwrap().copy_from_slice(row);
    }
    let mut worker = Worker::start(module);
    worker.channel.send(&Message::Lease(buffer.lease(1, Access::ReadWrite))).unwrap();
    worker.call(1, "filter", &json!({ "ctx": ctx, "lease": 1, "rows": rows }));
    assert_eq!(worker.reply(1), (Vec::new(), Ok(cbor(b"null"))));
    worker.shutdown();
    (0..layout.height).flat_map(|y| buffer.row(y).unwrap().to_vec()).collect()
}

fn ctx(params: Value, width: u32, height: u32) -> Value {
    json!({
        "params": params, "time": 0, "scale": 1, "origin": [0, 0], "full": [width, height],
        "quality": "final", "seed": 0, "color": "linear-srgb"
    })
}

#[test]
fn halftone_and_vignette_render_byte_identical_to_the_wasmi_host() {
    let (width, height) = (96, 64);
    let halftone = ctx(json!({ "size": 6, "angle": 30, "mono": false }), width, height);
    let packed = Layout::packed(Format::Rgba32F, width, height).unwrap();
    assert_eq!(wasmtime(HALFTONE, &halftone, packed, None), wasmi(HALFTONE, &halftone, width, height));

    let vignette = ctx(json!({ "amount": 80, "shape": "oval", "radius": 40 }), width, height);
    let strided = Layout::strided(Format::Rgba32F, width, height, width * 16 + 32).unwrap();
    let expected = wasmi(VIGNETTE, &vignette, width, height);
    assert_ne!(expected, image(width, height).iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    assert_eq!(wasmtime(VIGNETTE, &vignette, strided, Some(7)), expected);
}

#[test]
fn endless_loops_log_floods_and_memory_hogs_end_in_error_replies_while_the_worker_keeps_serving() {
    let mut buffer = Buffer::create(Layout::packed(Format::Rgba32F, 1, 1).unwrap()).unwrap();
    buffer.pixels_mut().unwrap().fill(0);
    let mut worker = Worker::start(&wat::parse_str(HOSTILE).unwrap());
    worker.channel.send(&Message::Lease(buffer.lease(1, Access::ReadWrite))).unwrap();
    let filter = |deadline_ms: u64| json!({ "ctx": {}, "lease": 1, "deadline_ms": deadline_ms });

    let started = Instant::now();
    worker.call(1, "filter", &filter(200));
    assert_eq!(worker.reply(1), (Vec::new(), Err(Fault { code: -6, message: "the plugin took too long".into() })));
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(200) && took < Duration::from_millis(250), "{took:?}");

    worker.call(2, "describe", &json!({}));
    let (logs, result) = worker.reply(2);
    assert_eq!(result, Ok(cbor(b"null")));
    assert_eq!(logs.len(), 257);
    assert!(logs[..256].iter().all(|l| *l == Message::Log { level: Level::Info, text: "flood".into() }));
    assert_eq!(
        logs[256],
        Message::Log { level: Level::Warn, text: "the plugin logged more than this call's budget; further lines are dropped".into() }
    );

    worker.call(3, "filter", &filter(10_000));
    std::thread::sleep(Duration::from_millis(50));
    let cancelled = Instant::now();
    worker.channel.send(&Message::Cancel { id: 3 }).unwrap();
    assert_eq!(worker.reply(3), (Vec::new(), Err(Fault { code: -5, message: "cancelled".into() })));
    assert!(cancelled.elapsed() < Duration::from_millis(50));

    worker.call(4, "update", &json!({ "values": {}, "rev": 1 }));
    assert_eq!(worker.reply(4), (Vec::new(), Err(Fault { code: -6, message: "the plugin used too much memory".into() })));

    worker.call(5, "render", &json!({}));
    assert_eq!(worker.reply(5), (Vec::new(), Err(Fault { code: -3, message: "this plugin has no method render".into() })));

    worker.call(6, "describe", &json!({}));
    assert_eq!(worker.reply(6).1, Ok(cbor(b"null")));
    worker.shutdown();
}

#[test]
fn mangled_modules_and_foreign_imports_are_refused_at_load_without_a_panic() {
    let foreign = wat::parse_str(r#"(module (import "env" "f" (func)) (memory (export "memory") 1))"#).unwrap();
    for (package, expected) in [
        (foreign, "could not load the plugin: unknown import env::f"),
        (b"\0asm\x01\0\0\0\x01\xff".to_vec(), "could not load the plugin: "),
        (HALFTONE[..HALFTONE.len() / 2].to_vec(), "could not load the plugin: "),
    ] {
        let text = Worker::refused(&package);
        assert!(text.starts_with(expected), "{text}");
    }
}

fn legacy(call_from: &str, output_from: &str, entry: &str) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module
          (import "{call_from}" "call" (func $call (param i32 i32 i32 i32) (result i32)))
          (import "{output_from}" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "select.all") (data (i32.const 16) "ok")
          (func (export "{entry}") (param $n i32) (result i32)
            (drop (call $call (i32.const 0) (i32.const 10) (i32.const 0) (i32.const 0)))
            (call $set_output (i32.const 16) (i32.const 2))
            (i32.const 0)))"#
    ))
    .unwrap()
}

fn run_once(package: &[u8]) -> (Vec<String>, Result<Value, Fault>) {
    let mut worker = Worker::start(package);
    let outcome = worker.run(1, &json!({}), |_, _| Ok(json!({})));
    worker.shutdown();
    outcome
}

fn output(text: &str) -> Result<Value, Fault> {
    Ok(json!({ "output": text, "ui": null, "widget": null }))
}

#[test]
fn craft_and_figcraft_abi_6_modules_both_run_and_may_mix_both_import_names() {
    for (calls, outputs, entry) in [
        ("craft", "craft", "craft_run"),
        ("figcraft", "figcraft", "figcraft_run"),
        ("craft", "craft", "figcraft_run"),
        ("figcraft", "figcraft", "craft_run"),
        ("craft", "figcraft", "craft_run"),
    ] {
        assert_eq!(run_once(&legacy(calls, outputs, entry)), (vec!["select.all".to_string()], output("ok")), "{calls}/{outputs}/{entry}");
    }
}

#[test]
fn craft_run_wins_when_both_entry_points_are_exported() {
    let both = wat::parse_str(
        r#"(module
          (import "craft" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "new") (data (i32.const 8) "old")
          (func (export "craft_run") (param i32) (result i32) (call $set_output (i32.const 0) (i32.const 3)) (i32.const 0))
          (func (export "figcraft_run") (param i32) (result i32) (call $set_output (i32.const 8) (i32.const 3)) (i32.const 0)))"#,
    )
    .unwrap();
    assert_eq!(run_once(&both), (Vec::new(), output("new")));
}

#[test]
fn other_import_modules_wrong_signatures_and_bad_entry_points_are_refused_at_load() {
    for (wat, expected) in [
        (
            r#"(module (import "craftx" "call" (func (param i32 i32 i32 i32) (result i32))) (memory (export "memory") 1) (func (export "craft_run") (param i32) (result i32) (i32.const 0)))"#,
            "could not load the plugin: unknown import craftx::call",
        ),
        (
            r#"(module (import "figcraft" "log" (func (param i32 i32 i32))) (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) (i32.const 0)))"#,
            "could not load the plugin: figcraft::log is imported with the wrong signature",
        ),
        (
            r#"(module (memory (export "memory") 1) (func (export "craft_run") (result i32) (i32.const 0)) (func (export "figcraft_run") (param i32) (result i32) (i32.const 0)))"#,
            "could not load the plugin: missing export craft_run(input_len: i32) -> i32",
        ),
        (
            r#"(module (memory (export "memory") 1) (func (export "run") (param i32) (result i32) (i32.const 0)))"#,
            "could not load the plugin: missing export craft_run(input_len: i32) -> i32",
        ),
    ] {
        assert_eq!(Worker::refused(&wat::parse_str(wat).unwrap()), expected);
    }
}

#[test]
fn an_abi_6_run_reads_its_input_and_host_answers_from_the_reply_and_keeps_its_memory_between_runs() {
    let module = wat::parse_str(
        r#"(module
          (import "figcraft" "call" (func $call (param i32 i32 i32 i32) (result i32)))
          (import "figcraft" "reply_len" (func $len (result i32)))
          (import "figcraft" "reply_read" (func $read (param i32 i32) (result i32)))
          (import "figcraft" "set_output" (func $out (param i32 i32)))
          (import "figcraft" "notify" (func $notify (param i32 i32)))
          (import "craft" "selection" (func $selection (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "doc.get")
          (global $runs (mut i32) (i32.const 0))
          (func (export "figcraft_run") (param $n i32) (result i32)
            (local $m i32)
            (global.set $runs (i32.add (global.get $runs) (i32.const 1)))
            (drop (call $read (i32.const 1024) (local.get $n)))
            (call $notify (i32.const 1024) (local.get $n))
            (drop (call $selection))
            (local.set $m (call $len))
            (drop (call $read (i32.const 2048) (local.get $m)))
            (drop (call $call (i32.const 0) (i32.const 7) (i32.const 2048) (local.get $m)))
            (local.set $m (call $len))
            (drop (call $read (i32.const 4096) (local.get $m)))
            (call $out (i32.const 4096) (local.get $m))
            (i32.sub (global.get $runs) (i32.const 1))))"#,
    )
    .unwrap();
    let mut worker = Worker::start(&module);
    let mut seen = Vec::new();
    let mut host = |method: &str, args: Value| {
        seen.push(args.clone());
        match method {
            "legacy.selection" => Ok(json!(["1:2"])),
            "doc.get" => Ok(json!({ "title": "A", "selected": args })),
            _ => Err(Fault { code: -3, message: format!("no {method}") }),
        }
    };
    assert_eq!(
        worker.run(1, &json!({ "command": "go" }), &mut host),
        (vec!["legacy.notify".to_string(), "legacy.selection".into(), "doc.get".into()], output(r#"{"selected":["1:2"],"title":"A"}"#))
    );
    assert_eq!(
        worker.run(2, &json!({ "command": "again" }), &mut host),
        (
            vec!["legacy.notify".to_string(), "legacy.selection".into(), "doc.get".into()],
            Err(Fault { code: -7, message: r#"{"selected":["1:2"],"title":"A"}"#.into() })
        )
    );
    assert_eq!(seen[0], json!({ "message": r#"{"command":"go"}"# }));
    assert_eq!(seen[1], Value::Null);
    worker.shutdown();
}

#[test]
fn an_endless_abi_6_run_ends_at_its_deadline_and_the_next_run_gets_a_fresh_instance() {
    let module = wat::parse_str(
        r#"(module
          (memory (export "memory") 1)
          (func (export "craft_run") (param $n i32) (result i32)
            (loop $spin (br_if $spin (i32.gt_u (local.get $n) (i32.const 2))))
            (i32.const 0)))"#,
    )
    .unwrap();
    let mut worker = Worker::start(&module);
    let started = Instant::now();
    assert_eq!(
        worker.run(1, &json!({ "deadline_ms": 100 }), |_, _| Ok(Value::Null)),
        (Vec::new(), Err(Fault { code: -6, message: "the plugin took too long".into() }))
    );
    assert!(started.elapsed() < Duration::from_millis(150), "{:?}", started.elapsed());
    assert_eq!(worker.run(2, &json!({}), |_, _| Ok(Value::Null)), (Vec::new(), output("")));
    worker.shutdown();
}
