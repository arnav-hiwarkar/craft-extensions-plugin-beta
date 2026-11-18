use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use crate::contract::{self, Contract, MAX_STORAGE_BUFFER_BYTES};
use crate::{Digest, GpuError};

pub const TILE: u32 = 512;
pub const MAX_PASSES: usize = 16;
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(2);
const TILE_BYTES: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Input(usize),
    Pass(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pass {
    pub shader: Digest,
    pub entry: String,
    pub inputs: Vec<Source>,
    pub params: Vec<u8>,
    pub scratch: Vec<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graph {
    pub passes: Vec<Pass>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub submits: Vec<Duration>,
}

struct Device {
    device: wgpu::Device,
    queue: wgpu::Queue,
    tile_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    lost: Arc<AtomicBool>,
}

struct Compiled {
    module: naga::Module,
    contract: Contract,
    layout: wgpu::BindGroupLayout,
    pipelines: HashMap<String, wgpu::ComputePipeline>,
}

pub struct Gpu {
    device: Device,
    shaders: HashMap<Digest, Compiled>,
    quarantined: HashSet<Digest>,
}

impl Gpu {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self { device: Device::new(device, queue), shaders: HashMap::new(), quarantined: HashSet::new() }
    }

    pub fn load(&mut self, wgsl: &str) -> Result<Digest, GpuError> {
        let digest = Digest::of(wgsl);
        if self.quarantined.contains(&digest) {
            return Err(GpuError::Quarantined(digest));
        }
        if self.shaders.contains_key(&digest) {
            return Ok(digest);
        }
        let compiled = contract::check(wgsl).and_then(|(module, contract)| self.device.compile(module, contract));
        match compiled {
            Ok(compiled) => {
                self.shaders.insert(digest, compiled);
                Ok(digest)
            }
            Err(error) => {
                self.quarantined.insert(digest);
                Err(error)
            }
        }
    }

    pub fn is_quarantined(&self, digest: &Digest) -> bool {
        self.quarantined.contains(digest)
    }

    pub fn is_lost(&self) -> bool {
        self.device.lost.load(Ordering::Acquire)
    }

    pub fn adopt(&mut self, device: wgpu::Device, queue: wgpu::Queue) {
        self.device = Device::new(device, queue);
        let shaders = std::mem::take(&mut self.shaders);
        for (digest, old) in shaders {
            match self.device.compile(old.module, old.contract) {
                Ok(compiled) => {
                    self.shaders.insert(digest, compiled);
                }
                Err(_) => {
                    self.quarantined.insert(digest);
                }
            }
        }
    }

    pub fn run(&mut self, graph: &Graph, inputs: &[&wgpu::TextureView], output: &wgpu::Texture, budget: Duration) -> Result<Report, GpuError> {
        if self.is_lost() {
            return Err(GpuError::DeviceLost);
        }
        self.admit(graph, inputs.len(), output)?;
        let size = output.size();
        let mut targets: Vec<wgpu::TextureView> = Vec::with_capacity(graph.passes.len());
        let mut report = Report { submits: Vec::new() };
        let mut spent = Duration::ZERO;
        for (index, pass) in graph.passes.iter().enumerate() {
            let shader = self.shaders.get(&pass.shader).ok_or(GpuError::Graph(format!("shader {} is not loaded", pass.shader)))?;
            let target = if index + 1 == graph.passes.len() {
                output.create_view(&wgpu::TextureViewDescriptor::default())
            } else {
                self.device.intermediate(size, shader.contract.output.1.texture_format())
            };
            let views: Vec<&wgpu::TextureView> = pass
                .inputs
                .iter()
                .map(|source| match *source {
                    Source::Input(at) => inputs[at],
                    Source::Pass(at) => &targets[at],
                })
                .collect();
            let outcome = self.device.dispatch(shader, pass, &views, &target, size, budget, &mut spent, &mut report);
            if let Err(error) = outcome {
                if !matches!(error, GpuError::DeviceLost) {
                    self.quarantined.insert(pass.shader);
                    self.shaders.remove(&pass.shader);
                }
                return Err(error);
            }
            targets.push(target);
        }
        Ok(report)
    }

    fn admit(&self, graph: &Graph, inputs: usize, output: &wgpu::Texture) -> Result<(), GpuError> {
        let refuse = |reason: String| Err(GpuError::Graph(reason));
        if graph.passes.is_empty() || graph.passes.len() > MAX_PASSES {
            return refuse(format!("a graph has 1 to {MAX_PASSES} passes"));
        }
        let mut last = None;
        for (index, pass) in graph.passes.iter().enumerate() {
            if self.quarantined.contains(&pass.shader) {
                return Err(GpuError::Quarantined(pass.shader));
            }
            let Some(shader) = self.shaders.get(&pass.shader) else {
                return refuse(format!("pass {index}: shader {} is not loaded", pass.shader));
            };
            let contract = &shader.contract;
            if !shader.pipelines.contains_key(&pass.entry) {
                return refuse(format!("pass {index}: no compute entry point `{}`", pass.entry));
            }
            if pass.inputs.len() != contract.inputs.len() {
                return refuse(format!("pass {index}: {} inputs given, the shader binds {}", pass.inputs.len(), contract.inputs.len()));
            }
            for source in &pass.inputs {
                let known = match *source {
                    Source::Input(at) => at < inputs,
                    Source::Pass(at) => at < index,
                };
                if !known {
                    return refuse(format!("pass {index}: input {source:?} does not exist"));
                }
            }
            let params = contract.params.map_or(0, |(_, bytes)| bytes as usize);
            if pass.params.len() != params {
                return refuse(format!("pass {index}: params are {} bytes, the shader takes {params}", pass.params.len()));
            }
            if pass.scratch.len() != contract.storage.len() {
                return refuse(format!("pass {index}: {} scratch buffers given, the shader binds {}", pass.scratch.len(), contract.storage.len()));
            }
            for (bytes, storage) in pass.scratch.iter().zip(&contract.storage) {
                if *bytes < storage.min_bytes.max(4) || *bytes > MAX_STORAGE_BUFFER_BYTES {
                    return refuse(format!(
                        "pass {index}: scratch buffer @binding({}) is {bytes} bytes, outside {} to {MAX_STORAGE_BUFFER_BYTES}",
                        storage.binding,
                        storage.min_bytes.max(4)
                    ));
                }
            }
            last = Some(contract.output.1.texture_format());
        }
        if last != Some(output.format()) {
            return refuse(format!("the output texture is {:?}, the last pass writes {:?}", output.format(), last));
        }
        if !output.usage().contains(wgpu::TextureUsages::STORAGE_BINDING) {
            return refuse("the output texture lacks STORAGE_BINDING usage".into());
        }
        Ok(())
    }
}

impl Device {
    fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let lost = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&lost);
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Release));
        let tile_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("craft-ext-gpu tile"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(TILE_BYTES),
                },
                count: None,
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("craft-ext-gpu sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { device, queue, tile_layout, sampler, lost }
    }

    fn compile(&self, module: naga::Module, contract: Contract) -> Result<Compiled, GpuError> {
        let (layout, pipelines) = self.scoped(|| {
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("craft-ext-gpu effect"),
                entries: &layout_entries(&contract),
            });
            let pipeline_layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("craft-ext-gpu effect"),
                bind_group_layouts: &[Some(&layout), Some(&self.tile_layout)],
                immediate_size: 0,
            });
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("craft-ext-gpu effect"),
                source: wgpu::ShaderSource::Naga(Cow::Owned(module.clone())),
            });
            let pipelines = contract
                .entries
                .iter()
                .map(|entry| {
                    let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                        label: Some(&entry.name),
                        layout: Some(&pipeline_layout),
                        module: &shader,
                        entry_point: Some(&entry.name),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        cache: None,
                    });
                    (entry.name.clone(), pipeline)
                })
                .collect();
            (layout, pipelines)
        })?;
        Ok(Compiled { module, contract, layout, pipelines })
    }

    fn intermediate(&self, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> wgpu::TextureView {
        self.device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("craft-ext-gpu intermediate"),
                size: wgpu::Extent3d { depth_or_array_layers: 1, ..size },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        &self,
        shader: &Compiled,
        pass: &Pass,
        inputs: &[&wgpu::TextureView],
        target: &wgpu::TextureView,
        size: wgpu::Extent3d,
        budget: Duration,
        spent: &mut Duration,
        report: &mut Report,
    ) -> Result<(), GpuError> {
        let contract = &shader.contract;
        let workgroup = contract.entries.iter().find(|entry| entry.name == pass.entry).map_or([1, 1, 1], |entry| entry.workgroup);
        let pipeline = shader.pipelines.get(&pass.entry).ok_or(GpuError::Graph(format!("no compute entry point `{}`", pass.entry)))?;
        let (group, tiles, tile_group) = self.scoped(|| {
            let params = contract.params.map(|(binding, bytes)| (binding, self.buffer(u64::from(bytes), wgpu::BufferUsages::UNIFORM, &pass.params)));
            let scratch: Vec<_> = contract
                .storage
                .iter()
                .zip(&pass.scratch)
                .map(|(storage, bytes)| (storage.binding, self.buffer(*bytes, wgpu::BufferUsages::STORAGE, &[])))
                .collect();
            let mut entries: Vec<wgpu::BindGroupEntry> = contract
                .inputs
                .iter()
                .zip(inputs)
                .map(|(binding, view)| wgpu::BindGroupEntry { binding: *binding, resource: wgpu::BindingResource::TextureView(view) })
                .collect();
            entries.push(wgpu::BindGroupEntry { binding: contract.output.0, resource: wgpu::BindingResource::TextureView(target) });
            if let Some((binding, buffer)) = &params {
                entries.push(wgpu::BindGroupEntry { binding: *binding, resource: buffer.as_entire_binding() });
            }
            if let Some(binding) = contract.sampler {
                entries.push(wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::Sampler(&self.sampler) });
            }
            for (binding, buffer) in &scratch {
                entries.push(wgpu::BindGroupEntry { binding: *binding, resource: buffer.as_entire_binding() });
            }
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("craft-ext-gpu effect"),
                layout: &shader.layout,
                entries: &entries,
            });
            let (tiles, tile_group) = self.tiles(size);
            (group, tiles, tile_group)
        })?;
        let stride = self.tile_stride();
        for (index, tile) in tiles.iter().enumerate() {
            let offset = u32::try_from(index as u64 * stride).map_err(|_| GpuError::Graph("too many tiles".into()))?;
            let elapsed = self.scoped(|| {
                let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("craft-ext-gpu tile") });
                {
                    let mut compute =
                        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("craft-ext-gpu tile"), timestamp_writes: None });
                    compute.set_pipeline(pipeline);
                    compute.set_bind_group(0, &group, &[]);
                    compute.set_bind_group(1, &tile_group, &[offset]);
                    compute.dispatch_workgroups(tile[2].div_ceil(workgroup[0]), tile[3].div_ceil(workgroup[1]), 1);
                }
                let started = Instant::now();
                let submission = self.queue.submit([encoder.finish()]);
                let waited = self.device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(SUBMIT_TIMEOUT) });
                (started.elapsed(), waited)
            })?;
            let (elapsed, waited) = elapsed;
            if self.lost.load(Ordering::Acquire) {
                return Err(GpuError::DeviceLost);
            }
            report.submits.push(elapsed);
            *spent += elapsed;
            if waited.is_err() || *spent > budget {
                return Err(GpuError::Overrun { digest: pass.shader, spent: *spent, budget });
            }
        }
        Ok(())
    }

    fn tile_stride(&self) -> u64 {
        u64::from(self.device.limits().min_uniform_buffer_offset_alignment).max(TILE_BYTES)
    }

    fn tiles(&self, size: wgpu::Extent3d) -> (Vec<[u32; 4]>, wgpu::BindGroup) {
        let mut tiles = Vec::new();
        for y in (0..size.height).step_by(TILE as usize) {
            for x in (0..size.width).step_by(TILE as usize) {
                tiles.push([x, y, TILE.min(size.width - x), TILE.min(size.height - y)]);
            }
        }
        let stride = self.tile_stride();
        let mut bytes = vec![0u8; tiles.len() * stride as usize];
        for (tile, slot) in tiles.iter().zip(bytes.chunks_mut(stride as usize)) {
            let words = [tile[0], tile[1], size.width, size.height];
            for (word, out) in words.iter().zip(slot.chunks_mut(4)) {
                out.copy_from_slice(&word.to_le_bytes());
            }
        }
        let buffer = self.buffer(bytes.len() as u64, wgpu::BufferUsages::UNIFORM, &bytes);
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("craft-ext-gpu tile"),
            layout: &self.tile_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buffer, offset: 0, size: NonZeroU64::new(TILE_BYTES) }),
            }],
        });
        (tiles, group)
    }

    fn buffer(&self, bytes: u64, usage: wgpu::BufferUsages, contents: &[u8]) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("craft-ext-gpu buffer"),
            size: bytes.next_multiple_of(4),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !contents.is_empty() {
            self.queue.write_buffer(&buffer, 0, contents);
        }
        buffer
    }

    fn scoped<T>(&self, work: impl FnOnce() -> T) -> Result<T, GpuError> {
        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let value = work();
        let errors = [self.ready(validation.pop()), self.ready(memory.pop()), self.ready(internal.pop())];
        if self.lost.load(Ordering::Acquire) {
            return Err(GpuError::DeviceLost);
        }
        match errors.into_iter().flatten().next() {
            Some(error) => Err(GpuError::Device(error.to_string())),
            None => Ok(value),
        }
    }

    fn ready<F: Future>(&self, future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            let _ = self.device.poll(wgpu::PollType::Poll);
            std::thread::yield_now();
        }
    }
}

fn layout_entries(contract: &Contract) -> Vec<wgpu::BindGroupLayoutEntry> {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
    let mut entries: Vec<_> = contract
        .inputs
        .iter()
        .map(|binding| {
            entry(
                *binding,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: contract.sampler.is_some() },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            )
        })
        .collect();
    entries.push(entry(
        contract.output.0,
        wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: contract.output.1.texture_format(),
            view_dimension: wgpu::TextureViewDimension::D2,
        },
    ));
    if let Some((binding, bytes)) = contract.params {
        entries.push(entry(
            binding,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(u64::from(bytes)),
            },
        ));
    }
    if let Some(binding) = contract.sampler {
        entries.push(entry(binding, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)));
    }
    for storage in &contract.storage {
        entries.push(entry(
            storage.binding,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: storage.read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        ));
    }
    entries
}
