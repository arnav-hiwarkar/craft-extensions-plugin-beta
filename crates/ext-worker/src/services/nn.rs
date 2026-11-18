use super::{Guest, Image, Stop};
use crate::wasm::CACHE_ENV;
use crate::wasm::fault::{self, Fault, NOT_FOUND};
use craft_nn::{
    DType, ImageLayout, ImageView, IoSpec, LoadSpec, LoadedModel, ModelId, ModelStore, Order, PixelFormat, Shape, StoreLimits, Tensor, TractBackend,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

pub const OPS: [&str; 3] = ["nn.load", "nn.unload", "nn.run"];

static STORE: LazyLock<Result<ModelStore, String>> = LazyLock::new(|| {
    let root =
        std::env::var_os(CACHE_ENV).map(PathBuf::from).ok_or_else(|| "nn.load needs the worker's data folder for its model store".to_owned())?;
    ModelStore::open(&root.join("models"), StoreLimits::default()).map_err(|e| format!("nn.load: the model store cannot be opened: {e}"))
});

static MODELS: LazyLock<Mutex<HashMap<String, Arc<LoadedModel>>>> = LazyLock::new(Mutex::default);

fn models() -> std::sync::MutexGuard<'static, HashMap<String, Arc<LoadedModel>>> {
    MODELS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn failed(op: &str, e: impl std::fmt::Display) -> Fault {
    fault::invalid(format!("{op}: {e}"))
}

fn dtype(d: DType) -> &'static str {
    match d {
        DType::F32 => "f32",
        DType::F16 => "f16",
        DType::U8 => "u8",
        DType::I32 => "i32",
        DType::I64 => "i64",
    }
}

fn specs(list: &[IoSpec]) -> Value {
    list.iter().map(|s| json!({ "name": s.name, "dtype": dtype(s.dtype), "dims": s.dims })).collect()
}

fn shapes(args: &Value) -> Result<Vec<Shape>, Fault> {
    let Some(list) = args.get("shapes") else { return Ok(Vec::new()) };
    let list = list.as_array().ok_or_else(|| failed("nn.load", "shapes must be a list of dimension lists"))?;
    list.iter()
        .map(|dims| {
            let dims = dims.as_array().and_then(|d| d.iter().map(|n| n.as_u64().and_then(|n| usize::try_from(n).ok())).collect::<Option<Vec<_>>>());
            let dims = dims.ok_or_else(|| failed("nn.load", "each shape must be a list of whole numbers"))?;
            Shape::new(&dims).map_err(|e| failed("nn.load", e))
        })
        .collect()
}

pub fn load(args: &Value, guest: &mut dyn Guest) -> Result<Value, Fault> {
    let bytes = guest.model(args.get("model").unwrap_or(&Value::Null))?;
    let id = ModelId::of(&bytes);
    if let Some(expected) = args.get("sha256") {
        let expected = expected.as_str().ok_or_else(|| failed("nn.load", "sha256 must be 64 hex digits"))?;
        if ModelId::parse(expected).map_err(|e| failed("nn.load", e))? != id {
            return Err(failed("nn.load", format!("the model's sha256 is {}, not {expected}", id.hex())));
        }
    }
    let shapes = shapes(args)?;
    let suffix: Vec<String> = shapes.iter().map(|s| s.dims().iter().map(usize::to_string).collect::<Vec<_>>().join("x")).collect();
    let handle = if suffix.is_empty() { id.hex() } else { format!("{}@{}", id.hex(), suffix.join(",")) };
    let cached = models().get(&handle).cloned();
    let model = match cached {
        Some(model) => model,
        None => {
            let store = STORE.as_ref().map_err(|e| fault::internal(e.clone()))?;
            store.install_from(&mut bytes.as_slice(), &id).map_err(|e| failed("nn.load", e))?;
            let segment = store.map(&id).map_err(|e| failed("nn.load", e))?;
            let model = Arc::new(LoadedModel::load(&TractBackend, segment, &LoadSpec { input_shapes: shapes }).map_err(|e| failed("nn.load", e))?);
            models().entry(handle.clone()).or_insert(model).clone()
        }
    };
    Ok(json!({ "model": handle, "backend": model.backend().name(), "inputs": specs(model.inputs()), "outputs": specs(model.outputs()) }))
}

pub fn unload(args: &Value) -> Result<Value, Fault> {
    let handle = args.get("model").and_then(Value::as_str).ok_or_else(|| failed("nn.unload", "model must be a handle from nn.load"))?;
    models().remove(handle).map(|_| Value::Null).ok_or_else(|| Fault { code: NOT_FOUND, message: format!("nn.unload: no model {handle} is loaded") })
}

fn layout(at: Option<&Value>, fallback: ImageLayout) -> Result<ImageLayout, Fault> {
    let Some(at) = at else { return Ok(fallback) };
    let order = match at.get("order").and_then(Value::as_str) {
        None | Some("nchw") => Order::Nchw,
        Some("nhwc") => Order::Nhwc,
        Some(other) => return Err(failed("nn.run", format!("layout.order {other} is not nchw or nhwc"))),
    };
    let channels = at.get("channels").and_then(Value::as_u64).map_or(Ok(3), usize::try_from).map_err(|e| failed("nn.run", e))?;
    let four = |key: &str, default: f32| -> Result<[f32; 4], Fault> {
        let Some(list) = at.get(key) else { return Ok([default; 4]) };
        let list = list.as_array().filter(|l| l.len() <= 4).ok_or_else(|| failed("nn.run", format!("layout.{key} must list at most 4 numbers")))?;
        let mut out = [default; 4];
        for (slot, v) in out.iter_mut().zip(list) {
            *slot = v.as_f64().ok_or_else(|| failed("nn.run", format!("layout.{key} must list numbers")))? as f32;
        }
        Ok(out)
    };
    Ok(ImageLayout { order, channels, mean: four("mean", 0.0)?, std: four("std", 1.0)? })
}

pub fn run(args: &Value, guest: &mut dyn Guest, stop: &Stop<'_>) -> Result<Value, Fault> {
    let handle = args.get("model").and_then(Value::as_str).ok_or_else(|| failed("nn.run", "model must be a handle from nn.load"))?;
    let model = models().get(handle).cloned().ok_or_else(|| Fault { code: NOT_FOUND, message: format!("nn.run: no model {handle} is loaded") })?;
    let input = layout(args.get("layout"), ImageLayout::unit(Order::Nchw, 3))?;
    let output = layout(args.get("output_layout"), input)?;
    let image = guest.image(args.get("image").unwrap_or(&Value::Null), "image")?;
    let bytes: Vec<u8> = image.px.iter().flat_map(|v| v.to_ne_bytes()).collect();
    let view =
        ImageView::new(image.width as u32, image.height as u32, image.width * 16, PixelFormat::Rgba32F, &bytes).map_err(|e| failed("nn.run", e))?;
    let tensor = Tensor::from_image(&view, &input).map_err(|e| failed("nn.run", e))?;
    drop(bytes);
    if let Some(halt) = stop() {
        return Err(halt);
    }
    let outputs = model.infer(&[tensor.view()]).map_err(|e| failed("nn.run", e))?;
    if let Some(halt) = stop() {
        return Err(halt);
    }
    let first = outputs.first().ok_or_else(|| failed("nn.run", "the model produced no output"))?;
    let result = first.to_image(&output, PixelFormat::Rgba32F).map_err(|e| failed("nn.run", e))?;
    let px = result.bytes().as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b)).collect();
    let target = args.get("output").or_else(|| args.get("image")).unwrap_or(&Value::Null);
    guest.put(target, "output", &Image { width: result.width(), height: result.height(), px })?;
    Ok(json!({ "outputs": outputs.iter().map(|t| json!({ "dtype": dtype(t.dtype()), "dims": t.shape().dims() })).collect::<Vec<_>>() }))
}
