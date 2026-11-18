use naga::{AddressSpace, ImageClass, ImageDimension, ScalarKind, StorageAccess, StorageFormat, TypeInner, VectorSize};

use crate::GpuError;

pub const MAX_INPUTS: usize = 8;
pub const MAX_PARAMS_BYTES: u32 = 4096;
pub const MAX_STORAGE_BUFFERS: usize = 4;
pub const MAX_STORAGE_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Rgba16Float,
    Rgba32Float,
}

impl OutputFormat {
    pub fn texture_format(self) -> wgpu::TextureFormat {
        match self {
            Self::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
            Self::Rgba32Float => wgpu::TextureFormat::Rgba32Float,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StorageBinding {
    pub binding: u32,
    pub min_bytes: u64,
    pub read_only: bool,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub workgroup: [u32; 3],
}

#[derive(Clone, Debug)]
pub struct Contract {
    pub inputs: Vec<u32>,
    pub output: (u32, OutputFormat),
    pub params: Option<(u32, u32)>,
    pub sampler: Option<u32>,
    pub storage: Vec<StorageBinding>,
    pub entries: Vec<Entry>,
}

pub fn check(source: &str) -> Result<(naga::Module, Contract), GpuError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(GpuError::Shader(format!("source is larger than {MAX_SOURCE_BYTES} bytes")));
    }
    let module = naga::front::wgsl::parse_str(source).map_err(|e| GpuError::Shader(e.emit_to_string(source)))?;
    validate(&module, |e| e.emit_to_string(source))?;
    let entries = entries(&module)?;
    let contract = bindings(&module, entries)?;
    let module = crate::guard::cap_loops(module);
    validate(&module, |e| format!("loop guard: {}", e.as_inner()))?;
    Ok((module, contract))
}

fn validate(module: &naga::Module, explain: impl FnOnce(naga::WithSpan<naga::valid::ValidationError>) -> String) -> Result<(), GpuError> {
    let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default());
    validator.validate(module).map(drop).map_err(|e| GpuError::Shader(explain(e)))
}

fn entries(module: &naga::Module) -> Result<Vec<Entry>, GpuError> {
    if module.entry_points.is_empty() {
        return Err(GpuError::Shader("no compute entry point".into()));
    }
    module
        .entry_points
        .iter()
        .map(|entry| {
            if entry.stage != naga::ShaderStage::Compute {
                return Err(GpuError::Shader(format!("entry point `{}` is not a compute entry point", entry.name)));
            }
            if entry.workgroup_size_overrides.is_some() {
                return Err(GpuError::Shader(format!("entry point `{}` sizes its workgroup with an override", entry.name)));
            }
            Ok(Entry { name: entry.name.clone(), workgroup: entry.workgroup_size })
        })
        .collect()
}

fn bindings(module: &naga::Module, entries: Vec<Entry>) -> Result<Contract, GpuError> {
    let mut inputs = Vec::new();
    let mut output = None;
    let mut params = None;
    let mut sampler = None;
    let mut storage = Vec::new();
    let mut tile = false;
    let mut globals: Vec<_> = module.global_variables.iter().filter_map(|(_, var)| var.binding.as_ref().map(|b| (b, var))).collect();
    globals.sort_by_key(|(b, _)| (b.group, b.binding));
    for (at, var) in globals {
        let refuse = |reason: String| GpuError::Binding { name: var.name.clone().unwrap_or_default(), group: at.group, binding: at.binding, reason };
        let inner = &module.types[var.ty].inner;
        if at.group == 1 {
            let is_tile = at.binding == 0
                && var.space == AddressSpace::Uniform
                && *inner == TypeInner::Vector { size: VectorSize::Quad, scalar: naga::Scalar::U32 };
            if !is_tile {
                return Err(refuse("group 1 holds only the host tile, @binding(0) var<uniform> vec4<u32>".into()));
            }
            tile = true;
            continue;
        }
        if at.group != 0 {
            return Err(refuse("only groups 0 and 1 are available".into()));
        }
        match (var.space, inner) {
            (AddressSpace::Handle, TypeInner::Image { dim: ImageDimension::D2, arrayed: false, class }) => match *class {
                ImageClass::Sampled { kind: ScalarKind::Float, multi: false } => {
                    if inputs.len() == MAX_INPUTS {
                        return Err(refuse(format!("more than {MAX_INPUTS} input textures")));
                    }
                    inputs.push(at.binding);
                }
                ImageClass::Storage { format, access } => {
                    if output.is_some() {
                        return Err(refuse("a second storage texture output".into()));
                    }
                    let format = match format {
                        StorageFormat::Rgba16Float => OutputFormat::Rgba16Float,
                        StorageFormat::Rgba32Float => OutputFormat::Rgba32Float,
                        other => return Err(refuse(format!("output format {other:?} is not rgba16float or rgba32float"))),
                    };
                    if access != StorageAccess::STORE {
                        return Err(refuse("the output storage texture must be write-only".into()));
                    }
                    output = Some((at.binding, format));
                }
                _ => return Err(refuse("textures must be texture_2d<f32> inputs or one storage output".into())),
            },
            (AddressSpace::Handle, TypeInner::Sampler { comparison: false }) => {
                if sampler.is_some() {
                    return Err(refuse("a second sampler".into()));
                }
                sampler = Some(at.binding);
            }
            (AddressSpace::Uniform, _) => {
                if params.is_some() {
                    return Err(refuse("a second params uniform".into()));
                }
                let bytes = inner.size(module.to_ctx());
                if bytes > MAX_PARAMS_BYTES {
                    return Err(refuse(format!("params uniform is {bytes} bytes, more than {MAX_PARAMS_BYTES}")));
                }
                params = Some((at.binding, bytes));
            }
            (AddressSpace::Storage { access }, _) => {
                if storage.len() == MAX_STORAGE_BUFFERS {
                    return Err(refuse(format!("more than {MAX_STORAGE_BUFFERS} storage buffers")));
                }
                storage.push(StorageBinding {
                    binding: at.binding,
                    min_bytes: u64::from(inner.size(module.to_ctx())),
                    read_only: !access.contains(StorageAccess::STORE),
                });
            }
            _ => return Err(refuse("this binding type is outside the contract".into())),
        }
    }
    if !tile {
        return Err(GpuError::Shader("missing the host tile, @group(1) @binding(0) var<uniform> tile: vec4<u32>".into()));
    }
    let output = output.ok_or_else(|| GpuError::Shader("missing the storage texture output".into()))?;
    Ok(Contract { inputs, output, params, sampler, storage, entries })
}
