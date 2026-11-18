use craft_ext_ipc::{Access, Buffer, Channel, EngineKind, Fault, Format, Layout, Message};
use serde_json::{Value, json};
use sha2::Digest;
use std::path::Path;
use std::process::{Child, Command};

const HEAP: usize = 1 << 24;
const FRAME: (u32, u32) = (1920, 1080);

struct Worker {
    channel: Channel,
    process: Child,
    _data: tempfile::TempDir,
}

impl Worker {
    fn start(engine: EngineKind, manifest: Vec<u8>, package: Vec<u8>) -> Worker {
        let data = tempfile::tempdir().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_craft-plugin-worker"));
        command.env("CRAFT_WORKER_CACHE", data.path());
        let (mut channel, process) = Channel::spawn(&mut command).unwrap();
        channel.hello().unwrap();
        channel.send(&Message::Load { engine, manifest, package }).unwrap();
        Worker { channel, process, _data: data }
    }

    fn call(&mut self, method: &str, args: Vec<u8>) -> Result<Vec<u8>, Fault> {
        self.channel.send(&Message::Call { id: 1, method: method.into(), args }).unwrap();
        loop {
            match self.channel.recv().unwrap() {
                Message::Reply { id: 1, result } => return result,
                Message::Log { .. } => {}
                other => panic!("the worker reached the host: {other:?}"),
            }
        }
    }

    fn shutdown(mut self) {
        self.channel.send(&Message::Shutdown).unwrap();
        assert!(self.process.wait().unwrap().success());
    }
}

fn pattern(width: u32, height: u32) -> Vec<f32> {
    (0..width * height)
        .flat_map(|i| {
            let (x, y) = (i % width, i / width);
            let a = [1.0, 0.5, 0.75][((x + y) % 3) as usize];
            [(x * 7 % 13) as f32 / 12.0 * a, (y % 17) as f32 / 16.0 * a, ((x + y) % 5) as f32 / 4.0 * a, a]
        })
        .collect()
}

fn lease(width: u32, height: u32, pixels: &[f32]) -> Buffer {
    let mut buffer = Buffer::create(Layout::packed(Format::Rgba32F, width, height).unwrap()).unwrap();
    buffer.pixels_mut().unwrap().copy_from_slice(&pixels.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    buffer
}

fn floats(buffer: &Buffer) -> Vec<f32> {
    buffer.pixels().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

fn settled(px: &[f32]) -> Vec<f32> {
    px.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = p[3].clamp(0.0, 1.0);
            if a == 0.0 { [0.0; 4] } else { [p[0], p[1], p[2], a] }
        })
        .collect()
}

fn cbor_json(json: &[u8]) -> Vec<u8> {
    let mut out = vec![0x5a];
    out.extend((json.len() as u32).to_be_bytes());
    out.extend_from_slice(json);
    out
}

fn text(cbor: &[u8]) -> Value {
    let (len, body) = match cbor[0] {
        head @ 0x60..0x78 => (usize::from(head - 0x60), &cbor[1..]),
        0x78 => (usize::from(cbor[1]), &cbor[2..]),
        0x79 => (usize::from(u16::from_be_bytes([cbor[1], cbor[2]])), &cbor[3..]),
        head => panic!("not a CBOR text string: {head:#x}"),
    };
    serde_json::from_slice(&body[..len]).unwrap()
}

fn wat_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

fn module(calls: &[(&str, Option<&str>)], extra: &str) -> Vec<u8> {
    let mut data = extra.to_owned();
    let mut body = String::new();
    for (i, (op, args)) in calls.iter().enumerate() {
        let at = 256 + i * 1024;
        data += &format!("(data (i32.const {at}) \"{op}\")");
        let (ptr, len) = match args {
            Some(args) => {
                data += &format!("(data (i32.const {}) \"{}\")", at + 64, wat_bytes(args.as_bytes()));
                (format!("(i32.const {})", at + 64), format!("(i32.const {})", args.len()))
            }
            None => ("(local.get $ctx)".into(), "(local.get $len)".into()),
        };
        body += &format!(
            "(local.set $r (call $call (i32.const {at}) (i32.const {}) {ptr} {len}))
             (if (i64.lt_s (local.get $r) (i64.const 0)) (then (return (i32.wrap_i64 (local.get $r)))))",
            op.len()
        );
    }
    wat::parse_str(format!(
        r#"(module
          (import "craft" "call" (func $call (param i32 i32 i32 i32) (result i64)))
          (memory (export "memory") 800)
          {data}
          (func (export "craft_abi") (result i32) (i32.const 1))
          (func (export "craft_alloc") (param $n i32) (result i32)
            (select (i32.const {HEAP}) (i32.const 65536) (i32.gt_u (local.get $n) (i32.const 4096))))
          (func (export "craft_reset"))
          (func (export "craft_filter") (param $ctx i32) (param $len i32) (param i32 i32 i32) (result i32)
            (local $r i64)
            {body}
            (i32.const 0)))"#
    ))
    .unwrap()
}

fn wasm_run(wasm: &[u8], ctx: &Value, buffer: &Buffer, lent: &[(u64, &Buffer)]) -> Result<Vec<u8>, Fault> {
    let mut worker = Worker::start(EngineKind::Wasm, Vec::new(), wasm.to_vec());
    worker.channel.send(&Message::Lease(buffer.lease(1, Access::ReadWrite))).unwrap();
    for (id, file) in lent {
        worker.channel.send(&Message::Lease(file.lease(*id, Access::Read))).unwrap();
    }
    let args = json!({ "ctx": ctx, "lease": 1, "deadline_ms": 120_000 });
    let reply = worker.call("filter", cbor_json(&serde_json::to_vec(&args).unwrap()));
    worker.shutdown();
    reply
}

fn wasm_filter(wasm: &[u8], ctx: &Value, buffer: &Buffer) {
    assert_eq!(wasm_run(wasm, ctx, buffer, &[]), Ok(b"\x44null".to_vec()));
}

fn lent_file(bytes: &[u8]) -> Buffer {
    let mut buffer = Buffer::create(Layout::packed(Format::Rgba8, bytes.len().div_ceil(4) as u32, 1).unwrap()).unwrap();
    buffer.pixels_mut().unwrap()[..bytes.len()].copy_from_slice(bytes);
    buffer
}

const MAIN_JS: &str = r#"
export async function blur() {
  return JSON.stringify(await craft.call("kernel.blur", { image: 1, radius: 5 }));
}

export async function resample() {
  return JSON.stringify(await craft.call("kernel.resample", { image: 1, src: 2 }));
}

export async function infer() {
  const loaded = await craft.call("nn.load", { model: { path: "models/scale.onnx" } });
  const ran = await craft.call("nn.run", { model: loaded.model, image: 1 });
  return JSON.stringify({ loaded, ran });
}

export async function readonly() {
  try {
    await craft.call("kernel.blur", { image: 2, radius: 1 });
    return JSON.stringify("wrote");
  } catch (error) {
    return JSON.stringify({ code: error.code, message: error.message });
  }
}
"#;

const MANIFEST: &str = r#"schema = 3
id = "io.github.craft.services-probe"
name = "Services probe"
version = "1.0.0"
license = "MIT"
source = "https://github.com/craft/services-probe"
summary = "Calls worker services"
apps = ["photocraft"]

[runtime]
kind = "js"
entry = "main.js"

[[contribution]]
id = "probe"
kind = "command"
contract = "photocraft.session@1.0"
label = "Probe"
permissions = []
"#;

fn js_worker(package: &Path) -> Worker {
    std::fs::write(package.join("main.js"), MAIN_JS).unwrap();
    std::fs::write(package.join("craft-plugin.toml"), MANIFEST).unwrap();
    std::fs::create_dir_all(package.join("models")).unwrap();
    std::fs::write(package.join("models/scale.onnx"), scale_model()).unwrap();
    Worker::start(EngineKind::Js, MANIFEST.as_bytes().to_vec(), package.to_str().unwrap().as_bytes().to_vec())
}

fn reference(op: &str, args: Value, images: Vec<(u32, u32, Vec<f32>)>) -> Vec<f32> {
    let mut images: Vec<_> = images.into_iter().map(|(w, h, px)| craft_ext_kernels::Image { width: w as usize, height: h as usize, px }).collect();
    craft_ext_kernels::run(op, &args, &mut images, &[]).unwrap();
    images.swap_remove(0).px
}

#[test]
fn kernels_run_inside_the_worker_from_wasm_and_js_and_match_ext_kernels() {
    let (w, h) = (64, 48);
    let blurred = reference("kernel.blur", json!({ "radius": 5 }), vec![(w, h, pattern(w, h))]);
    assert_ne!(blurred, pattern(w, h));

    let buffer = lease(w, h, &pattern(w, h));
    let ctx = json!({ "image": { "ptr": HEAP, "width": w, "height": h }, "radius": 5 });
    wasm_filter(&module(&[("kernel.blur", None)], ""), &ctx, &buffer);
    assert_eq!(floats(&buffer), settled(&blurred));

    let (sw, sh) = (32, 24);
    let source = pattern(w, h);
    let resampled = reference("kernel.resample", json!({}), vec![(sw, sh, vec![0.0; (sw * sh * 4) as usize]), (w, h, source.clone())]);
    let mut staged: Vec<f32> = [vec![0.0; (sw * sh * 4) as usize], source.clone()].concat();
    staged.resize((w * h * 2 * 4) as usize, 0.0);
    let buffer = lease(w, h * 2, &staged);
    let ctx =
        json!({ "image": { "ptr": HEAP, "width": sw, "height": sh }, "src": { "ptr": HEAP + (sw * sh * 16) as usize, "width": w, "height": h } });
    wasm_filter(&module(&[("kernel.resample", None)], ""), &ctx, &buffer);
    assert_eq!(floats(&buffer)[..(sw * sh * 4) as usize], settled(&resampled)[..]);

    let package = tempfile::tempdir().unwrap();
    let mut worker = js_worker(package.path());
    let image = lease(w, h, &pattern(w, h));
    worker.channel.send(&Message::Lease(image.lease(1, Access::ReadWrite))).unwrap();
    assert_eq!(worker.call("blur", vec![0xf6]).map(|reply| text(&reply)), Ok(Value::Null));
    assert_eq!(floats(&image), blurred);

    let small = lease(sw, sh, &vec![0.0; (sw * sh * 4) as usize]);
    let src = lease(w, h, &source);
    worker.channel.send(&Message::Lease(small.lease(1, Access::ReadWrite))).unwrap();
    worker.channel.send(&Message::Lease(src.lease(2, Access::Read))).unwrap();
    assert_eq!(worker.call("resample", vec![0xf6]).map(|reply| text(&reply)), Ok(Value::Null));
    assert_eq!(floats(&small), resampled);
    assert_eq!(worker.call("readonly", vec![0xf6]).map(|reply| text(&reply)), Ok(json!({ "code": -1, "message": "image is a read-only lease" })));
    assert_eq!(floats(&src), source);
    worker.shutdown();
}

fn scale_model() -> Vec<u8> {
    fn varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            out.push(v as u8 | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }
    fn int(out: &mut Vec<u8>, field: u64, v: u64) {
        varint(out, field << 3);
        varint(out, v);
    }
    fn bytes(out: &mut Vec<u8>, field: u64, v: &[u8]) {
        varint(out, field << 3 | 2);
        varint(out, v.len() as u64);
        out.extend_from_slice(v);
    }
    fn info(name: &str) -> Vec<u8> {
        let mut shape = Vec::new();
        for d in [1, 3, FRAME.1, FRAME.0] {
            let mut dim = Vec::new();
            int(&mut dim, 1, u64::from(d));
            bytes(&mut shape, 1, &dim);
        }
        let mut tensor = Vec::new();
        int(&mut tensor, 1, 1);
        bytes(&mut tensor, 2, &shape);
        let mut ty = Vec::new();
        bytes(&mut ty, 1, &tensor);
        let mut out = Vec::new();
        bytes(&mut out, 1, name.as_bytes());
        bytes(&mut out, 2, &ty);
        out
    }
    fn scalar(name: &str, v: f32) -> Vec<u8> {
        let mut out = Vec::new();
        int(&mut out, 1, 1);
        int(&mut out, 2, 1);
        bytes(&mut out, 8, name.as_bytes());
        bytes(&mut out, 9, &v.to_le_bytes());
        out
    }
    fn node(op: &str, inputs: [&str; 2], output: &str) -> Vec<u8> {
        let mut out = Vec::new();
        inputs.iter().for_each(|i| bytes(&mut out, 1, i.as_bytes()));
        bytes(&mut out, 2, output.as_bytes());
        bytes(&mut out, 3, op.as_bytes());
        bytes(&mut out, 4, op.as_bytes());
        out
    }
    let mut graph = Vec::new();
    bytes(&mut graph, 1, &node("Mul", ["x", "half"], "m"));
    bytes(&mut graph, 1, &node("Add", ["m", "quarter"], "y"));
    bytes(&mut graph, 2, b"scale");
    bytes(&mut graph, 5, &scalar("half", 0.5));
    bytes(&mut graph, 5, &scalar("quarter", 0.25));
    bytes(&mut graph, 11, &info("x"));
    bytes(&mut graph, 12, &info("y"));
    let mut opset = Vec::new();
    bytes(&mut opset, 1, b"");
    int(&mut opset, 2, 17);
    let mut model = Vec::new();
    int(&mut model, 1, 8);
    bytes(&mut model, 7, &graph);
    bytes(&mut model, 8, &opset);
    model
}

fn assert_scaled(buffer: &Buffer, source: &[f32]) {
    let seen = floats(buffer);
    assert_eq!(seen.len(), source.len());
    for (i, (got, was)) in seen.iter().zip(source).enumerate() {
        let want = if i % 4 == 3 { 1.0 } else { was * 0.5 + 0.25 };
        assert!((got - want).abs() < 1e-6, "value {i}: {got} != {want}");
    }
}

#[test]
fn a_small_onnx_model_runs_on_a_1080p_tile_from_wasm_and_js() {
    let (w, h) = FRAME;
    let model = scale_model();
    let source = pattern(w, h);
    let hex: String = sha2::Sha256::digest(&model).iter().map(|b| format!("{b:02x}")).collect();

    let at = 256 + 2 * 1024;
    let load = json!({ "model": { "ptr": at, "len": model.len() }, "sha256": hex }).to_string();
    let wasm = module(&[("nn.load", Some(&load)), ("nn.run", None)], &format!("(data (i32.const {at}) \"{}\")", wat_bytes(&model)));
    let buffer = lease(w, h, &source);
    wasm_filter(&wasm, &json!({ "model": hex, "image": { "ptr": HEAP, "width": w, "height": h } }), &buffer);
    assert_scaled(&buffer, &source);

    let file = lent_file(&model);
    let load = json!({ "model": { "lease": 2, "bytes": model.len() }, "sha256": hex }).to_string();
    let wasm = module(&[("nn.load", Some(&load)), ("nn.run", None)], "");
    let ctx = json!({ "model": hex, "image": { "ptr": HEAP, "width": w, "height": h } });
    let buffer = lease(w, h, &source);
    assert_eq!(wasm_run(&wasm, &ctx, &buffer, &[(2, &file)]), Ok(b"\x44null".to_vec()));
    assert_scaled(&buffer, &source);

    let buffer = lease(w, h, &source);
    assert_eq!(wasm_run(&wasm, &ctx, &buffer, &[]), Err(Fault { code: -7, message: "the plugin reported an error (-1)".into() }));
    assert_eq!(floats(&buffer), source);

    let package = tempfile::tempdir().unwrap();
    let mut worker = js_worker(package.path());
    let image = lease(w, h, &source);
    worker.channel.send(&Message::Lease(image.lease(1, Access::ReadWrite))).unwrap();
    let dims = json!([1, 3, h, w]);
    assert_eq!(
        worker.call("infer", vec![0xf6]).map(|reply| text(&reply)),
        Ok(json!({
            "loaded": {
                "model": hex, "backend": "tract",
                "inputs": [{ "name": "x", "dtype": "f32", "dims": dims }],
                "outputs": [{ "name": "y", "dtype": "f32", "dims": dims }],
            },
            "ran": { "outputs": [{ "dtype": "f32", "dims": dims }] },
        }))
    );
    assert_scaled(&image, &source);
    worker.shutdown();
}
