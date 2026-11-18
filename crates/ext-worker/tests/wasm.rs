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
        let mut worker = Worker::start(&package);
        let Message::Log { level: Level::Error, text } = worker.channel.recv().unwrap() else { panic!("expected an error log") };
        assert!(text.starts_with(expected), "{text}");
        assert!(matches!(worker.channel.recv(), Err(Error::Closed)));
        assert_eq!(worker.process.wait().unwrap().code(), Some(1));
    }
}
