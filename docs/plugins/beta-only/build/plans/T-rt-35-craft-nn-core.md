# T-rt-35-craft-nn-core: craft-nn tensors, model store, Backend trait, tract backend, S-N1 spike

Repo craft-libs, branch plugin-beta. New crate `crates/nn` (`craft-nn`). Dep T-cmd-F1 is done (f38c8e7f6).
Refs: DEC-COM-ai-backends (tract on CPU in the worker over read-only model segments), DEC-COM-cloud-ai-excluded,
OP nn.load / nn.infer, PERM models.install (enforced by ext-runtime, not here), CAP-COM-nn-models, TST-COM-s-n1.

## Design and why it is the simplest correct one
- One crate, four modules: `tensor` (dtype, shape, views, image conversion), `store` (content-addressed suite store),
  `backend` (Backend/Engine traits, LoadedModel, Backends selection), `tract` (the CPU backend). Callers (ext-worker,
  ext-nn, ext-runtime) see `ModelStore::install_*`, `ModelStore::map`, `LoadedModel::load`, `LoadedModel::infer`.
- Shared memory stays the caller's: a worker arena or segment is a `&[u8]`; `TensorView` borrows it after checking
  length == elements * dtype size. No craft-nn shm type, so no second authority over arenas (ext-worker owns them).
- Images: `TensorView::from_image` is zero-copy NHWC `[1,H,W,4]` when rows are packed (fails closed `NotContiguous`
  otherwise); `Tensor::from_image`/`to_image` do the one CPU conversion pass (NCHW/NHWC, 1/3/4 channels, mean/std).
- Store: `<root>/sha256/<64 lowercase hex>`, files chmod read-only after install. Identity is the sha256, so dedupe is
  the file name. Installs never touch the network: from package data (`impl Read` + the manifest's pinned sha256,
  single pass, hash while copying through `craft_atomic::atomic_write_with`, mismatch aborts the atomic write so no
  file appears) or a user-picked file (hash pass, then the same pinned install, which re-verifies, so a file changed
  between passes is refused). Size capped by `StoreLimits` (default 4 GiB, the package zip limit) via `take(max+1)`.
- Mapping: `filebuffer` 1.0.1 (Apache-2.0) maps PROT_READ/MAP_PRIVATE behind a safe API. The workspace forbids
  `unsafe` and design-lint's `contract/unsafe-allow` admits only craft-win32, so memmap2 (unsafe `Mmap::map`) is
  wrong here. `map` re-hashes before handing out a segment (hardware SHA on Apple silicon; fail closed on tampering)
  and caches `Weak<FileBuffer>` per id, so every load of one model in a process shares one mapping.
- Backends: `Backend::load(&[u8], &LoadSpec) -> Box<dyn Engine>`; `LoadedModel` wraps every engine and is the single
  place that validates input count/dtype/shape, caps output size, and turns a backend panic into
  `NnError::BackendPanicked` (`catch_unwind(AssertUnwindSafe)`): hostile models never crash the worker.
  `Backends::select(order)` returns the first kind in the manifest's order that is registered (CAP-COM-nn-backends).
  `BackendKind` names all six placements now (Wgsl, Tract, CandleOnnx, Candle, CoreMl, Ort); only Tract is implemented
  in this task, others register from their own crates (craft-gpu WGSL, craft-nn-helper).
- Tract: `tract-onnx =0.23.10`, `default-features = false` (drops tract-transformers). Load:
  `onnx().model_for_read(&mut bytes)`, apply `LoadSpec.input_shapes` with `with_input_fact`, `into_optimized()`,
  `into_runnable()`. Inputs: `Tensor::zero_dt(dt, shape)` then `as_bytes_mut().copy_from_slice` (safe, no
  `from_raw`); outputs: `as_bytes()` copied into `craft_nn::Tensor`. Single-threaded, so seeded runs are deterministic.
- craft-ai is untouched and never a dependency (test below). Nothing old is deleted in craft-libs; the per-app model
  folders (LightCraft `crates/gpu/src/nn.rs`, craft-ai local GGUF) are retired by their own app/adapter tasks.
- Spike: candle-onnx sits behind the non-default feature `spike` (`dep:candle-onnx`, `dep:candle-core`), so the
  library and `lcargo test -p craft-nn` never build it (it needs protoc). Real model weights cannot be fetched, so the
  five target models are generated fixture graphs with the architectures of D22's targets (upscaler, denoiser,
  depth, matting, stem separation) and seeded weights; correctness is against an independent naive reference.

## Files
- `crates/nn/Cargo.toml`: workspace package fields, `[lints] workspace = true`. Deps: `thiserror` (workspace),
  `sha2 = "0.10"`, `filebuffer = "1.0.1"`, `half = "2"`, `dirs = "7"`, `craft-atomic` (workspace),
  `tract-onnx = { version = "=0.23.10", default-features = false }`; optional `candle-onnx = "=0.9.2"`,
  `candle-core = "0.9"`; `[features] spike = ["dep:candle-onnx", "dep:candle-core"]`;
  dev: `tempfile = "3"`, `serde_json` (workspace).
- `crates/nn/src/lib.rs`: deny attribute copied from crates/aep (`unwrap_used, expect_used, panic, unimplemented,
  todo, unreachable`); `mod tensor; mod store; mod backend; mod tract; mod error;` and `pub use` of the API below.
- `src/error.rs`: `pub enum NnError` (thiserror): `Io(io::Error)`, `HashMismatch { expected: ModelId, actual: ModelId }`,
  `TooLarge { limit: u64 }`, `Empty`, `NotFound(ModelId)`, `BadId`, `Rank(usize)`, `TooManyElements`,
  `LengthMismatch { expected: usize, actual: usize }`, `NotContiguous`, `Layout(&'static str)`,
  `InputCount { expected: usize, actual: usize }`, `InputMismatch { index: usize }`, `NoBackend`,
  `Backend(String)`, `BackendPanicked`.
- `src/tensor.rs`:
  `pub enum DType { F32, F16, U8, I32, I64 }` + `fn size(self) -> usize`;
  `pub const MAX_RANK: usize = 8; pub const MAX_ELEMENTS: usize = 1 << 30;`
  `pub struct Shape(Vec<usize>)`: `fn new(dims: &[usize]) -> Result<Shape, NnError>` (checked product), `dims()`, `elements()`;
  `pub struct TensorView<'a>`: `fn new(dtype, shape, bytes: &'a [u8]) -> Result<Self>`, `fn from_image(img: &ImageView<'a>) -> Result<Self>`, `dtype()`, `shape()`, `bytes()`;
  `pub struct Tensor`: `fn new(dtype, shape, bytes: Vec<u8>) -> Result<Self>`, `fn from_f32(shape, &[f32])`, `fn to_f32(&self) -> Result<Vec<f32>>` (F32/F16/U8), `fn view(&self) -> TensorView<'_>`,
  `fn from_image(img: &ImageView<'_>, layout: &ImageLayout) -> Result<Tensor>`, `fn to_image(&self, layout: &ImageLayout, format: PixelFormat) -> Result<Image>`;
  `pub enum PixelFormat { Rgba8, Rgba16F, Rgba32F }`; `pub struct ImageView<'a>` with `fn new(width: u32, height: u32, row_bytes: usize, format, bytes: &'a [u8]) -> Result<Self>`;
  `pub struct Image { width, height, format, bytes: Vec<u8> }` + `fn view(&self)`; `pub enum Order { Nchw, Nhwc }`;
  `pub struct ImageLayout { pub order: Order, pub channels: usize, pub mean: [f32; 4], pub std: [f32; 4] }` + `fn unit(order, channels) -> Self` (mean 0, std 1). u8 maps to [0,1] by /255; to_image clamps and rounds for Rgba8; missing alpha is 1, 1 channel broadcasts to RGB.
- `src/store.rs`:
  `pub struct ModelId([u8; 32])`: `fn of(bytes: &[u8]) -> ModelId`, `fn parse(hex: &str) -> Result<ModelId>` (64 lowercase hex only), `fn hex(&self) -> String`, `Display`;
  `pub struct StoreLimits { pub max_model_bytes: u64 }` (Default 4 GiB);
  `pub struct ModelStore { root, limits, mapped: Mutex<HashMap<ModelId, Weak<FileBuffer>>> }`:
  `fn open(root: &Path, limits: StoreLimits) -> Result<Self>` (creates `<root>/sha256`), `fn suite_root() -> Option<PathBuf>` (`dirs::data_local_dir()/ArtCraft/models`, `artcraft` on Linux like craft-suite-account),
  `fn install_from(&self, source: &mut dyn Read, expect: &ModelId) -> Result<ModelId>`, `fn install_file(&self, path: &Path) -> Result<ModelId>`,
  `fn contains(&self, id) -> bool`, `fn map(&self, id) -> Result<ModelSegment>`, `fn remove(&self, id) -> Result<()>`, `fn path(&self, id) -> PathBuf`.
  Poisoned mutex: `unwrap_or_else(PoisonError::into_inner)`. Install into an existing id returns early (dedupe); a
  failed rename where the destination now exists and verifies counts as success (concurrent installers).
  `pub struct ModelSegment { id: ModelId, buf: Arc<FileBuffer> }` (Clone): `fn id()`, `fn bytes(&self) -> &[u8]`, `fn len()`.
- `src/backend.rs`: `pub enum BackendKind { Wgsl, Tract, CandleOnnx, Candle, CoreMl, Ort }` + `fn name(self) -> &'static str`
  ("wgsl","tract","candle-onnx","candle","coreml","ort") + `fn parse(&str) -> Option<Self>`;
  `pub struct IoSpec { pub name: String, pub dtype: DType, pub dims: Vec<Option<usize>> }`;
  `pub struct LoadSpec { pub input_shapes: Vec<Shape> }` (Default empty = model's declared facts);
  `pub trait Backend: Send + Sync { fn kind(&self) -> BackendKind; fn load(&self, model: &[u8], spec: &LoadSpec) -> Result<Box<dyn Engine>, NnError>; }`;
  `pub trait Engine: Send + Sync { fn inputs(&self) -> &[IoSpec]; fn outputs(&self) -> &[IoSpec]; fn run(&self, inputs: &[TensorView<'_>]) -> Result<Vec<Tensor>, NnError>; }`;
  `pub struct LoadedModel { segment: ModelSegment, backend: BackendKind, engine: Box<dyn Engine> }`:
  `fn load(backend: &dyn Backend, segment: ModelSegment, spec: &LoadSpec) -> Result<Self>`, `fn infer(&self, inputs: &[TensorView<'_>]) -> Result<Vec<Tensor>>`, `inputs()`, `outputs()`, `backend()`, `id()`;
  `pub struct Backends(Vec<Box<dyn Backend>>)`: `fn new(list) -> Self`, `fn select(&self, order: &[BackendKind]) -> Result<&dyn Backend, NnError>`.
- `src/tract.rs`: `pub struct TractBackend;` implementing `Backend` (kind Tract); private `TractEngine { plan: Arc<TypedRunnableModel>, inputs, outputs }`. DType map F32/F16/U8/I32/I64 both ways; any other tract datum is `NnError::Backend`.
- Tests (shared helpers via `mod support;`): `tests/support/mod.rs`, `tests/support/onnx.rs` (a minimal protobuf
  writer for ModelProto: opset 17, nodes with int/ints/float/string attributes, float/int64 initializers via raw_data,
  fixed-shape inputs/outputs; independent of tract's and candle's prost versions), `tests/support/fixtures.rs`
  (`pub enum Scale { Test, Spike }`, `pub struct Fixture { name, onnx: Vec<u8>, inputs: Vec<Tensor>, expected: Vec<Tensor>, tolerance: f32 }`,
  `pub fn fixtures(scale) -> Vec<Fixture>`; splitmix64 seeded weights scaled 1/sqrt(fan_in)), `tests/support/reference.rs`
  (naive conv2d NCHW stride/pad, relu, sigmoid, depth_to_space DCR, resize nearest asymmetric floor, concat, matmul,
  softmax, broadcast mul). Five fixtures: `upscale2x` Conv3x3 3->12, Relu, DepthToSpace 2;
  `denoise` Conv3x3 3->8, Relu, Conv3x3 8->3, Add input; `depth` Conv3x3 stride 2 3->8, Relu, Resize x2, Conv1x1 8->1, Sigmoid;
  `matting` inputs image [1,3,H,W] + trimap [1,1,H,W], Concat, Conv3x3 4->8, Relu, Conv3x3 8->1, Sigmoid;
  `stems` [1,T,F] MatMul F->H + Add bias, Relu, MatMul H->2F, Reshape [1,T,2,F], Softmax axis 2, Mul by input reshaped [1,T,1,F].
  Test scale H=W=8, T=4, F=8, H=16, tolerance 1e-4; spike scale H=W=256, T=512, F=257, H=256, tolerance 1e-3.
- `tests/tensor.rs`, `tests/store.rs`, `tests/tract.rs`, `tests/spike_s_n1.rs` (`#![cfg(feature = "spike")]`).
- `crates/nn/spike-s-n1.json`: committed output of the spike run.
- Extra paths: root `Cargo.toml` (one line `craft-nn = { path = "crates/nn" }` in `[workspace.dependencies]`;
  members is the `crates/*` glob) and `Cargo.lock` (new tract/filebuffer entries; commit it as cargo leaves it).

## Tests (literal assertions)
- store.rs `model_store_dedupes_by_sha256_and_maps_read_only`: bytes `b"craft-nn"`; `install_from(&mut &b[..], &ModelId::of(b))`
  and `install_file(<tempfile with the same bytes>)` both return id with `hex() == "7026711f575ba2db1841b608889fea8783dc57df47c03fd576af43a048f02660"`;
  `read_dir(root/sha256).count() == 1`; `metadata(path).permissions().readonly() == true`; on unix
  `OpenOptions::new().write(true).open(path)` errs with `ErrorKind::PermissionDenied`; two `map` calls give
  `a.bytes() == b"craft-nn"` and `a.bytes().as_ptr() == b.bytes().as_ptr()`.
- `install_refuses_wrong_sha256`: expect `ModelId::of(b"other")` -> `Err(NnError::HashMismatch { .. })`, `contains == false`, sha256 dir empty (no temp left).
- `install_refuses_oversize`: limits 4 bytes, 5 bytes -> `Err(NnError::TooLarge { limit: 4 })`, dir empty. `install_refuses_empty` -> `Err(NnError::Empty)`.
- `map_refuses_tampered_file`: install, set writable, write `b"craft-nX"`, `map` -> `Err(NnError::HashMismatch { .. })`.
- `map_unknown_is_not_found`; `model_id_parse_rejects_uppercase_and_short` (`parse("ABC")` and 64 uppercase -> `Err(NnError::BadId)`, round trip `parse(id.hex()) == id`).
- tensor.rs `tensor_view_rejects_length_mismatch` (F32 [1,2] with 7 bytes -> `LengthMismatch { expected: 8, actual: 7 }`);
  `shape_rejects_overflow_and_rank` (`[1<<20, 1<<20]` -> `TooManyElements`, 9 dims -> `Rank(9)`);
  `image_view_is_zero_copy_nhwc` (2x2 Rgba8: `dims() == [1,2,2,4]`, `dtype() == DType::U8`, same `as_ptr`; row_bytes 12 -> `NotContiguous`);
  `from_image_nchw_normalizes`: 2x1 Rgba8 `[255,0,0,255, 0,128,255,255]`, `ImageLayout::unit(Nchw, 3)` -> dims `[1,3,1,2]`, `to_f32 == [1.0, 0.0, 0.0, 128.0/255.0, 0.0, 1.0]`;
  `to_image_round_trips_rgba8` (back to the same 8 bytes); `rgba16f_view_is_f16` (dtype F16, `to_f32` of 1.0 halves `== [1.0; 4]`).
- tract.rs `tract_add_relu_literal`: one-node model `Relu(Add(x, c))`, x `[-2,-0.5,0.5,2]`, c `[1;4]` -> `[0.0, 0.5, 1.5, 3.0]`;
  `tract_backend_matches_reference_outputs_within_tolerance`: names `== ["upscale2x","denoise","depth","matting","stems"]`, each output
  shape equal and max abs error `< fixture.tolerance`, loading through `ModelStore::install_from` + `map` + `LoadedModel::load`;
  `tract_refuses_wrong_input_shape` (`Err(NnError::InputMismatch { index: 0 })`), `infer_refuses_wrong_input_count`
  (`InputCount { expected: 2, actual: 1 }` on matting), `tract_refuses_garbage_model` (`b"not onnx"` -> `Err(NnError::Backend(_))`);
  `backends_select_first_registered_in_manifest_order` (`[Wgsl, Tract]` -> kind Tract; `[CoreMl]` -> `Err(NnError::NoBackend)`);
  `backend_kind_names_round_trip` (all six); `craft_nn_never_depends_on_craft_ai`
  (`!include_str!("../Cargo.toml").contains("craft-ai")`).
- spike_s_n1.rs `#[test] #[ignore] fn s_n1_spike_writes_report()`: Scale::Spike fixtures; per backend (tract via
  craft-nn, candle-onnx via `candle_onnx::onnx::ModelProto` from `read_file` of a tempfile + `simple_eval`): load ms,
  1 warmup + 5 runs median infer ms, max abs error, ok, error text when an op is unsupported (candle-onnx 0.9.2 has no
  DepthToSpace, which is recorded, not hidden). Writes `concat!(env!("CARGO_MANIFEST_DIR"), "/spike-s-n1.json")`:
  `{"test":"TST-COM-s-n1","profile":"test, deps opt-level 2","models":[{"name","model_bytes","input_dims",
  "tract":{"ok","max_abs_err","load_ms","infer_ms"},"candle_onnx":{...}}],"choice":"tract"|"candle-onnx"}` where
  choice is the backend correct on 5/5 with the lower total infer ms. Asserts the file parses and `models.len() == 5`.

## Scoped checks (from /Users/ash/Projects/plugin-beta/craft-libs)
- `L=/Users/ash/Projects/plugin-beta/craft-extensions/docs/plugins/beta-only/build/bin/lcargo`
- `$L check -p craft-nn --all-targets`
- `$L clippy -p craft-nn --all-targets -- -D warnings` and `$L clippy -p craft-nn --all-targets --features spike -- -D warnings`
- `$L test -p craft-nn`
- `$L test -p craft-nn --features spike --test spike_s_n1 -- --ignored` (writes and then commit crates/nn/spike-s-n1.json)
- `rustfmt --edition 2024 crates/nn/src/*.rs crates/nn/tests/*.rs crates/nn/tests/support/*.rs`
- Commit: `git add crates/nn Cargo.toml Cargo.lock` then commit `-m "T-rt-35-craft-nn-core: craft-nn tensors, model store, tract backend, S-N1 spike [skip ci]"` with the explicit paths and the Co-Authored-By line.
