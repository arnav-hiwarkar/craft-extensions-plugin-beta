use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use craft_ext_gpu::{Digest, Gpu, GpuError, Graph, LOOP_ITERATIONS, Pass, Source};

const WIDTH: u32 = 600;
const HEIGHT: u32 = 300;

const GAIN: &str = "
struct Params { gain: f32, bias: f32 }
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: Params;
@group(1) @binding(0) var<uniform> tile: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = id.xy + tile.xy;
    if (p.x >= tile.z || p.y >= tile.w) { return; }
    let c = textureLoad(src, p, 0);
    textureStore(dst, p, vec4(c.rgb * params.gain + params.bias, c.a));
}
";

const SHAPE: &str = "
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(1) @binding(0) var<uniform> tile: vec4<u32>;
@compute @workgroup_size(16, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = id.xy + tile.xy;
    if (p.x >= tile.z || p.y >= tile.w) { return; }
    let c = textureLoad(src, p, 0);
    var acc = 0.0;
    for (var i = 0u; i < 4u; i++) { acc += c.r * 0.25; }
    textureStore(dst, p, vec4(acc, sqrt(c.g), 1.0 - c.b, c.a * 0.5));
}
";

const LONG: &str = "
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(1) @binding(0) var<uniform> tile: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = id.xy + tile.xy;
    var n = 0u;
    for (var i = 0u; i < 40000u; i++) { n += 1u; }
    for (var i = 0u; i < 40000u; i++) { n += 1u; }
    for (var y = 0u; y < 257u; y++) { for (var x = 0u; x < 257u; x++) { n += 1u; } }
    textureStore(dst, p, vec4(f32(n), 0.0, 0.0, 1.0));
}
";

const HALF: &str = "
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(1) @binding(0) var<uniform> tile: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = id.xy + tile.xy;
    if (p.x >= tile.z || p.y >= tile.w) { return; }
    textureStore(dst, p, textureLoad(src, p, 0));
}
";

const BLUR: &str = "
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var smp: sampler;
@group(1) @binding(0) var<uniform> tile: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = id.xy + tile.xy;
    if (p.x >= tile.z || p.y >= tile.w) { return; }
    let uv = (vec2<f32>(p) + vec2(0.0, 0.5)) / vec2<f32>(tile.zw);
    textureStore(dst, p, textureSampleLevel(src, smp, uv, 0.0));
}
";

const SCRATCH: &str = "
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<storage, read_write> acc: array<f32>;
@group(1) @binding(0) var<uniform> tile: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = id.xy + tile.xy;
    acc[0] = 1.0;
    textureStore(dst, p, vec4(acc[0]));
}
";

const SPIN: &str = "
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(1) @binding(0) var<uniform> tile: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = id.xy + tile.xy;
    var n = 0u;
    loop { n = n + 1u; }
    textureStore(dst, p, vec4(f32(n), 2.0, 3.0, 4.0));
}
";

fn gpu() -> (Gpu, wgpu::Device, wgpu::Queue) {
    let (device, queue) = device();
    (Gpu::new(device.clone(), queue.clone(), Arc::new(AtomicBool::new(false))), device, queue)
}

fn device() -> (wgpu::Device, wgpu::Queue) {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::METAL, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap()
}

fn single(shader: Digest, inputs: Vec<Source>, scratch: Vec<u64>) -> Graph {
    Graph { passes: vec![Pass { shader, entry: "main".into(), inputs, params: vec![], scratch }] }
}

fn texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn source_pixel(x: u32, y: u32) -> [f32; 4] {
    [x as f32 / WIDTH as f32, y as f32 / HEIGHT as f32, ((x + y) % 7) as f32 / 7.0, 1.0]
}

fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture) {
    let pixels: Vec<f32> = (0..HEIGHT).flat_map(|y| (0..WIDTH).flat_map(move |x| source_pixel(x, y))).collect();
    let bytes: Vec<u8> = pixels.iter().flat_map(|v| v.to_le_bytes()).collect();
    queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(WIDTH * 16), rows_per_image: None },
        texture.size(),
    );
}

fn read(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let size = texture.size();
    let row = (size.width * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * size.height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mapped = buffer.slice(..).get_mapped_range().unwrap();
    (0..size.height)
        .flat_map(|y| (0..size.width).map(move |x| (y, x)))
        .map(|(y, x)| {
            let at = (y * row + x * 16) as usize;
            let mut pixel = [0.0; 4];
            for (c, value) in pixel.iter_mut().enumerate() {
                *value = f32::from_le_bytes(mapped[at + c * 4..at + c * 4 + 4].try_into().unwrap());
            }
            pixel
        })
        .collect()
}

fn gain_params(gain: f32, bias: f32) -> Vec<u8> {
    [gain, bias].iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn chain(gain: Digest, shape: Digest) -> Graph {
    Graph {
        passes: vec![
            Pass { shader: gain, entry: "main".into(), inputs: vec![Source::Input(0)], params: gain_params(1.5, 0.25), scratch: vec![] },
            Pass { shader: shape, entry: "main".into(), inputs: vec![Source::Pass(0)], params: vec![], scratch: vec![] },
        ],
    }
}

#[test]
fn a_two_pass_graph_matches_its_cpu_reference() {
    let (mut gpu, device, queue) = gpu();
    let gain = gpu.load(GAIN).unwrap();
    let shape = gpu.load(SHAPE).unwrap();
    assert_eq!(gain, Digest::of(GAIN));
    let input = texture(&device, WIDTH, HEIGHT);
    upload(&queue, &input);
    let output = texture(&device, WIDTH, HEIGHT);
    let view = input.create_view(&wgpu::TextureViewDescriptor::default());
    let report = gpu.run(&chain(gain, shape), &[&view], &output, Duration::from_secs(5)).unwrap();
    assert_eq!(report.submits.len(), 4);
    let pixels = read(&device, &queue, &output);
    let mut worst = 0.0f32;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let [r, g, b, a] = source_pixel(x, y);
            let [r, g, b] = [r, g, b].map(|v| v * 1.5 + 0.25);
            let expected = [r, g.sqrt(), 1.0 - b, a * 0.5];
            let got = pixels[(y * WIDTH + x) as usize];
            for c in 0..4 {
                worst = worst.max((got[c] - expected[c]).abs());
            }
        }
    }
    assert!(worst < 1e-4, "worst error {worst}");
}

#[test]
fn an_unbounded_loop_stops_at_the_guard_and_is_quarantined() {
    let (mut gpu, device, queue) = gpu();
    let spin = gpu.load(SPIN).unwrap();
    let output = texture(&device, 64, 64);
    let error = gpu.run(&single(spin, vec![], vec![]), &[], &output, Duration::from_secs(5)).unwrap_err();
    assert_eq!(error, GpuError::LoopGuard(spin));
    assert_eq!(error.to_string(), format!("shader {spin} ran a loop past 65536 iterations and was stopped"));
    assert!(gpu.is_quarantined(&spin));
    let pixels = read(&device, &queue, &output);
    assert_eq!(LOOP_ITERATIONS, 65_536);
    assert_eq!(pixels[0], [65_536.0, 2.0, 3.0, 4.0]);
    assert_eq!(pixels[64 * 64 - 1], [65_536.0, 2.0, 3.0, 4.0]);
}

#[test]
fn long_legitimate_loops_each_run_to_completion() {
    let (mut gpu, device, queue) = gpu();
    let long = gpu.load(LONG).unwrap();
    let output = texture(&device, 16, 16);
    let report = gpu.run(&single(long, vec![], vec![]), &[], &output, Duration::from_secs(5)).unwrap();
    assert_eq!(report.submits.len(), 1);
    assert_eq!(report.passes.len(), 1);
    let pixels = read(&device, &queue, &output);
    assert_eq!(pixels[0], [146_049.0, 0.0, 0.0, 1.0]);
    assert_eq!(pixels[255], [146_049.0, 0.0, 0.0, 1.0]);
    assert!(!gpu.is_quarantined(&long));
}

#[test]
fn a_sampler_filters_a_half_float_pass_and_refuses_an_unfilterable_input() {
    let (mut gpu, device, queue) = gpu();
    let half = gpu.load(HALF).unwrap();
    let blur = gpu.load(BLUR).unwrap();
    let input = texture(&device, WIDTH, HEIGHT);
    upload(&queue, &input);
    let view = input.create_view(&wgpu::TextureViewDescriptor::default());
    let output = texture(&device, WIDTH, HEIGHT);
    assert_eq!(
        gpu.run(&single(blur, vec![Source::Input(0)], vec![]), &[&view], &output, Duration::from_secs(5)).unwrap_err().to_string(),
        "graph refused: pass 0: input Input(0) is Rgba32Float, which this device cannot filter, and the shader declares a sampler"
    );
    assert!(!gpu.is_quarantined(&blur));
    let graph = Graph {
        passes: vec![
            Pass { shader: half, entry: "main".into(), inputs: vec![Source::Input(0)], params: vec![], scratch: vec![] },
            Pass { shader: blur, entry: "main".into(), inputs: vec![Source::Pass(0)], params: vec![], scratch: vec![] },
        ],
    };
    gpu.run(&graph, &[&view], &output, Duration::from_secs(5)).unwrap();
    let pixels = read(&device, &queue, &output);
    let mut worst = 0.0f32;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let left = source_pixel(x.saturating_sub(1), y);
            let here = source_pixel(x, y);
            let got = pixels[(y * WIDTH + x) as usize];
            for c in 0..4 {
                worst = worst.max((got[c] - (left[c] + here[c]) / 2.0).abs());
            }
        }
    }
    assert!(worst < 2e-3, "worst error {worst}");
}

#[test]
fn scratch_past_the_device_limit_is_refused_without_quarantine() {
    let (mut gpu, device, _) = gpu();
    let scratch = gpu.load(SCRATCH).unwrap();
    let output = texture(&device, 16, 16);
    let error = gpu.run(&single(scratch, vec![], vec![200 << 20]), &[], &output, Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.to_string(), "graph refused: pass 0: scratch buffer @binding(2) is 209715200 bytes, outside 4 to 134217728");
    assert!(!gpu.is_quarantined(&scratch));
    gpu.run(&single(scratch, vec![], vec![1024]), &[], &output, Duration::from_secs(5)).unwrap();
}

#[test]
fn a_lost_device_quarantines_nothing_and_an_adopted_device_renders() {
    let (device, queue) = device();
    let lost = Arc::new(AtomicBool::new(false));
    let mut gpu = Gpu::new(device.clone(), queue.clone(), Arc::clone(&lost));
    let shape = gpu.load(SHAPE).unwrap();
    lost.store(true, Ordering::Release);
    assert!(gpu.is_lost());
    assert_eq!(gpu.load(GAIN), Err(GpuError::DeviceLost));
    assert!(!gpu.is_quarantined(&Digest::of(GAIN)));
    let output = texture(&device, WIDTH, HEIGHT);
    let view = output.create_view(&wgpu::TextureViewDescriptor::default());
    assert_eq!(gpu.run(&single(shape, vec![Source::Input(0)], vec![]), &[&view], &output, Duration::from_secs(5)), Err(GpuError::DeviceLost));
    let (device, queue) = self::device();
    gpu.adopt(device.clone(), queue.clone(), Arc::new(AtomicBool::new(false)));
    assert!(!gpu.is_lost());
    let gain = gpu.load(GAIN).unwrap();
    let input = texture(&device, WIDTH, HEIGHT);
    upload(&queue, &input);
    let view = input.create_view(&wgpu::TextureViewDescriptor::default());
    let output = texture(&device, WIDTH, HEIGHT);
    gpu.run(&chain(gain, shape), &[&view], &output, Duration::from_secs(5)).unwrap();
    let pixels = read(&device, &queue, &output);
    assert_eq!(pixels[0], [0.25, 0.5, 0.75, 0.5]);
}

#[test]
fn binding_contract_violations_are_refused_at_load_with_the_binding_named() {
    let (mut gpu, _, _) = gpu();
    let big_params = GAIN
        .replace("var<uniform> params: Params", "var<uniform> weights: array<vec4<f32>, 512>")
        .replace("params.gain + params.bias", "weights[0].x");
    let error = gpu.load(&big_params).unwrap_err();
    assert_eq!(error.to_string(), "binding `weights` (@group(0) @binding(2)): params uniform is 8192 bytes, more than 4096");
    assert!(gpu.is_quarantined(&Digest::of(&big_params)));
    let unorm = GAIN.replace("rgba32float", "rgba8unorm");
    assert_eq!(
        gpu.load(&unorm).unwrap_err().to_string(),
        "binding `dst` (@group(0) @binding(1)): output format Rgba8Unorm is not rgba16float or rgba32float"
    );
    let second_group = GAIN.replace("@group(0) @binding(2)", "@group(2) @binding(0)");
    assert_eq!(gpu.load(&second_group).unwrap_err().to_string(), "binding `params` (@group(2) @binding(0)): only groups 0 and 1 are available");
    let vertex = format!("{GAIN}\n@vertex fn vs() -> @builtin(position) vec4<f32> {{ return vec4(0.0); }}");
    assert_eq!(gpu.load(&vertex).unwrap_err().to_string(), "shader refused: entry point `vs` is not a compute entry point");
}

#[test]
fn a_forced_overrun_quarantines_the_digest_and_the_next_frame_renders() {
    let (mut gpu, device, queue) = gpu();
    let gain = gpu.load(GAIN).unwrap();
    let shape = gpu.load(SHAPE).unwrap();
    let input = texture(&device, WIDTH, HEIGHT);
    upload(&queue, &input);
    let view = input.create_view(&wgpu::TextureViewDescriptor::default());
    let output = texture(&device, WIDTH, HEIGHT);
    let overrun = gpu.run(&chain(gain, shape), &[&view], &output, Duration::ZERO).unwrap_err();
    assert!(matches!(overrun, GpuError::Overrun { digest, budget: Duration::ZERO, .. } if digest == gain), "{overrun}");
    assert!(gpu.is_quarantined(&gain));
    assert_eq!(gpu.load(GAIN), Err(GpuError::Quarantined(gain)));
    assert_eq!(gpu.run(&chain(gain, shape), &[&view], &output, Duration::from_secs(5)), Err(GpuError::Quarantined(gain)));
    gpu.run(&single(shape, vec![Source::Input(0)], vec![]), &[&view], &output, Duration::from_secs(5)).unwrap();
    let pixels = read(&device, &queue, &output);
    assert_eq!(pixels[0], [0.0, 0.0, 1.0, 0.5]);
    assert!(!gpu.is_quarantined(&shape));
}
