use craft_ext_ipc::{Access, Buffer, Channel, EngineKind, Fault, Format, Layout, Level, Message};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

fn probe() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/js/probe")
}

struct Worker {
    channel: Channel,
    process: Child,
}

struct Exchange {
    logs: Vec<(Level, String)>,
    asked: Vec<(String, Value)>,
    result: Result<Vec<u8>, Fault>,
}

impl Worker {
    fn start() -> Worker {
        let manifest = std::fs::read(probe().join("craft-plugin.toml")).unwrap();
        let package = probe().to_str().unwrap().as_bytes().to_vec();
        let (mut channel, process) = Channel::spawn(&mut Command::new(env!("CARGO_BIN_EXE_craft-plugin-worker"))).unwrap();
        channel.hello().unwrap();
        channel.send(&Message::Load { engine: EngineKind::Js, manifest, package }).unwrap();
        Worker { channel, process }
    }

    fn call(&mut self, id: u64, method: &str, args: &Value) -> Exchange {
        self.channel.send(&Message::Call { id, method: method.into(), args: cbor(args) }).unwrap();
        self.until(|message| matches!(message, Message::Reply { id: got, .. } if *got == id))
    }

    fn until(&mut self, done: impl Fn(&Message) -> bool) -> Exchange {
        let mut exchange = Exchange { logs: Vec::new(), asked: Vec::new(), result: Ok(Vec::new()) };
        loop {
            let message = self.channel.recv().unwrap();
            if done(&message) {
                match message {
                    Message::Reply { result, .. } => exchange.result = result,
                    Message::Log { level, text } => exchange.logs.push((level, text)),
                    other => panic!("unexpected {other:?}"),
                }
                return exchange;
            }
            match message {
                Message::Log { level, text } => exchange.logs.push((level, text)),
                Message::Call { id, method, args } => {
                    let args = json(&args);
                    let result = stub_host(&method, &args);
                    exchange.asked.push((method, args));
                    self.channel.send(&Message::Reply { id, result }).unwrap();
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn shutdown(mut self) {
        self.channel.send(&Message::Shutdown).unwrap();
        assert!(self.process.wait().unwrap().success());
    }
}

fn stub_host(method: &str, args: &Value) -> Result<Vec<u8>, Fault> {
    match (method, args["id"].as_str()) {
        ("app.run", Some("layer.rename")) => Ok(cbor(&json!({ "renamed": args["args"]["name"], "undo": 1 }))),
        ("app.run", Some(_)) => Err(Fault { code: -3, message: "no such command".into() }),
        ("app.commands", None) => Ok(cbor(&json!([{ "id": "layer.rename", "class": "Edit" }]))),
        ("app.batch", None) => Ok(cbor(&json!([{ "hidden": args["steps"][0]["args"]["id"] }]))),
        _ => Err(Fault { code: -3, message: format!("unknown {method}") }),
    }
}

fn cbor(value: &Value) -> Vec<u8> {
    fn head(out: &mut Vec<u8>, major: u8, n: u64) {
        match n {
            0..24 => out.push(major << 5 | n as u8),
            24..256 => out.extend([major << 5 | 24, n as u8]),
            256..65536 => out.extend([&[major << 5 | 25][..], &(n as u16).to_be_bytes()].concat()),
            _ => out.extend([&[major << 5 | 27][..], &n.to_be_bytes()].concat()),
        }
    }
    fn put(out: &mut Vec<u8>, value: &Value) {
        match value {
            Value::Null => out.push(0xf6),
            Value::Bool(b) => out.push(if *b { 0xf5 } else { 0xf4 }),
            Value::Number(n) if n.is_u64() => head(out, 0, n.as_u64().unwrap()),
            Value::Number(n) if n.is_i64() => head(out, 1, (-1 - n.as_i64().unwrap()) as u64),
            Value::Number(n) => out.extend([&[0xfb][..], &n.as_f64().unwrap().to_be_bytes()].concat()),
            Value::String(s) => {
                head(out, 3, s.len() as u64);
                out.extend(s.as_bytes());
            }
            Value::Array(items) => {
                head(out, 4, items.len() as u64);
                items.iter().for_each(|item| put(out, item));
            }
            Value::Object(fields) => {
                head(out, 5, fields.len() as u64);
                for (key, item) in fields {
                    put(out, &Value::String(key.clone()));
                    put(out, item);
                }
            }
        }
    }
    let mut out = Vec::new();
    put(&mut out, value);
    out
}

fn json(bytes: &[u8]) -> Value {
    fn take(bytes: &[u8], at: &mut usize) -> Value {
        let (major, info) = (bytes[*at] >> 5, bytes[*at] & 0x1f);
        *at += 1;
        let width = match info {
            24 => 1,
            25 => 2,
            26 => 4,
            27 => 8,
            _ => 0,
        };
        let n = if width == 0 { u64::from(info) } else { bytes[*at..*at + width].iter().fold(0, |acc, &b| acc << 8 | u64::from(b)) };
        *at += width;
        match major {
            0 => json!(n),
            1 => json!(-1 - n as i64),
            3 => {
                *at += n as usize;
                json!(std::str::from_utf8(&bytes[*at - n as usize..*at]).unwrap())
            }
            4 => Value::Array((0..n).map(|_| take(bytes, at)).collect()),
            5 => Value::Object((0..n).map(|_| (take(bytes, at).as_str().unwrap().to_owned(), take(bytes, at))).collect()),
            7 if info == 27 => json!(f64::from_bits(n)),
            7 => [json!(false), json!(true), Value::Null][info as usize - 20].clone(),
            _ => panic!("unsupported cbor {major}"),
        }
    }
    take(bytes, &mut 0)
}

#[test]
fn a_module_awaiting_craft_app_run_gets_the_stub_hosts_reply() {
    let mut worker = Worker::start();
    let exchange = worker.call(1, "rename", &json!({ "name": "Title" }));
    assert_eq!(exchange.asked, [("app.run".to_owned(), json!({ "id": "layer.rename", "args": { "name": "Title" } }))]);
    assert_eq!(exchange.result.map(|bytes| json(&bytes)), Ok(json!({ "renamed": { "renamed": "Title", "undo": 1 }, "twice": 42 })));

    let exchange = worker.call(2, "together", &Value::Null);
    assert_eq!(
        exchange.asked,
        [("app.commands".to_owned(), Value::Null), ("app.batch".to_owned(), json!({ "steps": [{ "op": "layer.hide", "args": { "id": 3 } }] }))]
    );
    assert_eq!(exchange.result.map(|bytes| json(&bytes)), Ok(json!([[{ "id": "layer.rename", "class": "Edit" }], [{ "hidden": 3 }]])));

    let exchange = worker.call(3, "refused", &Value::Null);
    assert_eq!(exchange.result.map(|bytes| json(&bytes)), Ok(json!({ "code": -3, "message": "no such command" })));

    let exchange = worker.call(4, "missing", &Value::Null);
    assert_eq!(exchange.result, Err(Fault { code: -3, message: "the plugin exports no function missing".into() }));
    worker.shutdown();
}

#[test]
fn events_reach_subscribers_and_pump_their_host_calls() {
    let mut worker = Worker::start();
    worker.channel.send(&Message::Event { name: "doc.changed".into(), payload: cbor(&json!({ "name": "Layer 2" })) }).unwrap();
    let exchange = worker.until(|message| matches!(message, Message::Log { level: Level::Warn, .. }));
    assert_eq!(exchange.asked, [("app.run".to_owned(), json!({ "id": "layer.rename", "args": { "name": "Layer 2" } }))]);
    assert_eq!(exchange.logs, [(Level::Warn, r#"renamed {"renamed":"Layer 2","undo":1}"#.to_owned())]);

    let exchange = worker.call(1, "ping", &Value::Null);
    assert_eq!(exchange.logs, [(Level::Info, r#"ping {"n":1}"#.to_owned())]);
    assert_eq!(exchange.result.map(|bytes| json(&bytes)), Ok(json!("pong")));
    worker.shutdown();
}

#[test]
fn modules_load_only_from_the_package() {
    let mut worker = Worker::start();
    for (name, message) in [
        (
            "fs",
            "Error resolving module 'fs' from 'main.js': fs is not a module in the package; only package files and craft: preludes can be imported",
        ),
        (
            "node:child_process",
            "Error resolving module 'node:child_process' from 'main.js': node:child_process is not a module in the package; only package files and craft: preludes can be imported",
        ),
        ("../../js.rs", "Error resolving module '../../js.rs' from 'main.js': ../../js.rs reaches outside the package"),
        ("craft:extendscript", "loaded"),
        ("craft:nothing", "Error resolving module 'craft:nothing' from 'main.js': no prelude module named nothing is available"),
        ("./lib/math.js", "loaded"),
    ] {
        assert_eq!(worker.call(1, "reach", &json!(name)).result.map(|bytes| json(&bytes)), Ok(json!(message)), "{name}");
    }
    worker.shutdown();
}

#[test]
fn while_true_is_interrupted_and_the_memory_cap_errors_while_the_worker_survives() {
    let mut worker = Worker::start();
    worker.channel.send(&Message::Call { id: 1, method: "spin".into(), args: cbor(&Value::Null) }).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let asked = Instant::now();
    worker.channel.send(&Message::Cancel { id: 1 }).unwrap();
    let exchange = worker.until(|message| matches!(message, Message::Reply { id: 1, .. }));
    assert_eq!(exchange.result, Err(Fault { code: -5, message: "cancelled".into() }));
    assert!(asked.elapsed() < Duration::from_millis(50), "{:?}", asked.elapsed());

    let sent = Instant::now();
    worker.channel.send(&Message::Event { name: "spin".into(), payload: cbor(&Value::Null) }).unwrap();
    let exchange = worker.until(|message| matches!(message, Message::Log { level: Level::Error, .. }));
    assert_eq!(exchange.logs, [(Level::Error, "event spin failed (-6): ran past its 2000 ms deadline".to_owned())]);
    assert!(sent.elapsed() < Duration::from_millis(2050), "{:?}", sent.elapsed());

    let exchange = worker.call(2, "hog", &Value::Null);
    assert_eq!(exchange.result, Err(Fault { code: -6, message: "ran out of its 256 MiB memory".into() }));

    assert_eq!(worker.call(3, "ping", &Value::Null).result.map(|bytes| json(&bytes)), Ok(json!("pong")));
    worker.shutdown();
}

#[test]
fn a_float32_array_over_a_leased_buffer_changes_bytes_the_host_sees() {
    let mut buffer = Buffer::create(Layout::packed(Format::Rgba32F, 2, 1).unwrap()).unwrap();
    let source: Vec<u8> = [0.0f32, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5].iter().flat_map(|v| v.to_le_bytes()).collect();
    buffer.pixels_mut().unwrap().copy_from_slice(&source);
    let mut worker = Worker::start();
    worker.channel.send(&Message::Lease(buffer.lease(7, Access::ReadWrite))).unwrap();
    let exchange = worker.call(1, "brighten", &json!({ "lease": 7 }));
    assert_eq!(exchange.result.map(|bytes| json(&bytes)), Ok(json!({ "width": 2, "height": 1, "format": "rgba32f", "writable": true })));
    let seen: Vec<f32> = buffer.pixels().chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    assert_eq!(seen, [0.25, 1.25, 2.25, 3.25, 4.25, 5.25, 6.25, 7.25]);
    assert_eq!(worker.call(2, "stale", &Value::Null).result.map(|bytes| json(&bytes)), Ok(json!(0)));
    worker.shutdown();
}

#[test]
fn a_leased_buffer_cannot_be_transferred_out_of_its_call() {
    let buffer = Buffer::create(Layout::packed(Format::Rgba32F, 2, 1).unwrap()).unwrap();
    let mut worker = Worker::start();
    worker.channel.send(&Message::Lease(buffer.lease(7, Access::ReadWrite))).unwrap();
    let exchange = worker.call(1, "escape", &json!({ "lease": 7 }));
    assert_eq!(
        exchange.result.map(|bytes| json(&bytes)),
        Ok(json!({
            "moved": [
                "TypeError: a leased buffer cannot be moved by transfer; copy it with slice",
                "TypeError: a leased buffer cannot be moved by transferToFixedLength; copy it with slice",
                "TypeError: a leased buffer cannot be moved by transferToImmutable; copy it with slice",
            ],
            "replaced": "TypeError",
            "own": 8,
            "length": 8,
        }))
    );
    assert_eq!(worker.call(2, "held", &Value::Null).result.map(|bytes| json(&bytes)), Ok(json!([0, true])));
    worker.shutdown();
}
