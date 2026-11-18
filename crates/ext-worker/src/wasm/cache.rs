use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use wasmtime::{Engine, Module};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Compiled,
    Cached,
}

pub fn module(engine: &Engine, dir: Option<&Path>, wasm: &[u8]) -> Result<(Module, Origin), String> {
    let Some(path) = dir.map(|dir| entry(engine, dir, wasm)) else {
        return compile(engine, wasm).map(|m| (m, Origin::Compiled));
    };
    if let Some(module) = read(engine, &path) {
        return Ok((module, Origin::Cached));
    }
    let module = compile(engine, wasm)?;
    let _ = write(&path, &module);
    Ok((module, Origin::Compiled))
}

fn compile(engine: &Engine, wasm: &[u8]) -> Result<Module, String> {
    Module::new(engine, wasm).map_err(|e| e.to_string())
}

pub fn entry(engine: &Engine, dir: &Path, wasm: &[u8]) -> PathBuf {
    let mut engine_hash = DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut engine_hash);
    let mut name = Sha256::digest(wasm).iter().fold(String::with_capacity(96), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    });
    let _ = write!(name, "-{:016x}.cwasm", engine_hash.finish());
    dir.join(name)
}

fn read(engine: &Engine, path: &Path) -> Option<Module> {
    let bytes = std::fs::read(path).ok()?;
    let (digest, artifact) = bytes.split_at_checked(32)?;
    if Sha256::digest(artifact).as_slice() != digest {
        return None;
    }
    unsafe { Module::deserialize(engine, artifact) }.ok()
}

fn write(path: &Path, module: &Module) -> Result<(), String> {
    let artifact = module.serialize().map_err(|e| e.to_string())?;
    let mut bytes = Sha256::digest(&artifact).to_vec();
    bytes.extend_from_slice(&artifact);
    let staged = path.with_extension(format!("{}.part", std::process::id()));
    path.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(|e| e.to_string())?;
    std::fs::write(&staged, bytes).and_then(|()| std::fs::rename(&staged, path)).map_err(|e| {
        let _ = std::fs::remove_file(&staged);
        e.to_string()
    })
}
