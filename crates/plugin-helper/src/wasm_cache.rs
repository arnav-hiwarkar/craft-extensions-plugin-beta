#![allow(unsafe_code)]

use std::path::Path;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};
use wasmtime::{Engine, Module};

const KEY_FILE: &str = "key";
const MAC_LEN: usize = 32;
const COMPILED_EXTENSION: &str = "cwasm";
const DESCRIBED_EXTENSION: &str = "described";
const COMPILED_LIMIT: u64 = 1 << 30;
const DESCRIBED_LIMIT: u64 = (64 << 20) + 256;

fn compile(engine: &Engine, wasm: &[u8]) -> Result<Vec<u8>, String> {
    static POOL: OnceLock<Result<rayon::ThreadPool, String>> = OnceLock::new();
    let pool = POOL
        .get_or_init(|| rayon::ThreadPoolBuilder::new().thread_name(|n| format!("craft-plugin-compile-{n}")).build().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| format!("the plugin compiler did not start: {e}"))?;
    std::thread::scope(|scope| {
        let compiling = std::thread::Builder::new()
            .name("craft-plugin-compile".into())
            .spawn_scoped(scope, || pool.install(|| engine.precompile_module(wasm)))
            .map_err(|e| format!("the plugin compiler did not start: {e}"))?;
        compiling.join().map_err(|_| "the plugin compiler stopped".to_string())?.map_err(|error| error.to_string())
    })
}

pub fn load(engine: &Engine, name: &str, cache: &Path, read: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Module, String> {
    let path = cache.join(format!("{name}.{COMPILED_EXTENSION}"));
    let key = match install_key(cache) {
        Ok(key) => key,
        Err(error) => {
            log::warn!("{}: the compiled plugin cache is off: {error}", cache.display());
            let compiled = compile(engine, &read()?)?;
            // SAFETY: compile just produced these bytes with the same engine.
            return unsafe { Module::deserialize(engine, &compiled) }.map_err(|error| error.to_string());
        }
    };
    if let Some(module) = signed_entry(&key, &path, COMPILED_LIMIT).and_then(|body| {
        // SAFETY: the owner-only cache key authenticated the entry name and bytes written by precompile_module.
        unsafe { Module::deserialize(engine, &body) }.ok()
    }) {
        return Ok(module);
    }
    let compiled = compile(engine, &read()?)?;
    // SAFETY: compile just produced these bytes with the same engine.
    let module = unsafe { Module::deserialize(engine, &compiled) }.map_err(|error| error.to_string())?;
    if let Err(error) = store(&key, &path, &compiled) {
        log::warn!("{}: the compiled plugin was not cached: {error}", path.display());
    }
    Ok(module)
}

pub fn described(cache: &Path, record: &str) -> Option<(String, Vec<u8>)> {
    let body = signed_entry(&install_key(cache).ok()?, &cache.join(format!("{record}.{DESCRIBED_EXTENSION}")), DESCRIBED_LIMIT)?;
    let split = body.iter().position(|&byte| byte == b'\n')?;
    Some((String::from_utf8(body[..split].to_vec()).ok()?, body[split + 1..].to_vec()))
}

pub fn keep_described(cache: &Path, record: &str, module: &str, reply: &[u8]) {
    let path = cache.join(format!("{record}.{DESCRIBED_EXTENSION}"));
    let body = [module.as_bytes(), b"\n", reply].concat();
    if let Err(error) = install_key(cache).and_then(|key| store(&key, &path, &body)) {
        log::warn!("{}: the plugin's description was not kept: {error}", path.display());
    }
}

fn mac_path(path: &Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".mac");
    name.into()
}

fn signed(key: &[u8; 32], path: &Path, body: &[u8]) -> [u8; 32] {
    hmac(key, &[path.file_name().unwrap_or_default().as_encoded_bytes(), &[0], body])
}

fn read_at_most(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > limit {
        return None;
    }
    let mut body = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, limit + 1), &mut body).ok()?;
    (body.len() as u64 <= limit).then_some(body)
}

fn signed_entry(key: &[u8; 32], path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mac = read_at_most(&mac_path(path), MAC_LEN as u64)?;
    let body = read_at_most(path, limit)?;
    let expected = signed(key, path, &body);
    let equal = mac.len() == MAC_LEN && mac.iter().zip(expected).fold(0, |differ, (a, b)| differ | (a ^ b)) == 0;
    equal.then_some(body)
}

fn store(key: &[u8; 32], path: &Path, body: &[u8]) -> std::io::Result<()> {
    let part = |path: &Path| {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.part", std::process::id()));
        std::path::PathBuf::from(name)
    };
    let (mac, staged, staged_mac) = (mac_path(path), part(path), part(&mac_path(path)));
    let stored = std::fs::write(&staged, body)
        .and_then(|()| std::fs::write(&staged_mac, signed(key, path, body)))
        .and_then(|()| std::fs::rename(&staged, path))
        .and_then(|()| std::fs::rename(&staged_mac, &mac));
    if stored.is_err() {
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_file(&staged_mac);
    }
    stored
}

fn hmac(key: &[u8], message: &[&[u8]]) -> [u8; 32] {
    let mut padded = [0u8; 64];
    padded[..key.len()].copy_from_slice(key);
    let pad = |byte: u8| padded.map(|k| k ^ byte);
    let inner = message.iter().fold(Sha256::new().chain_update(pad(0x36)), |digest, part| digest.chain_update(part)).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

fn install_key(cache: &Path) -> std::io::Result<[u8; 32]> {
    std::fs::create_dir_all(cache)?;
    let path = cache.join(KEY_FILE);
    match read_key(&path) {
        Ok(key) => return Ok(key),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            log::warn!("{}: replacing an unusable cache key: {error}", path.display());
            if let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error);
            }
        }
    }
    publish_key(&path)?;
    read_key(&path)
}

fn publish_key(path: &Path) -> std::io::Result<()> {
    let (mut key, mut tag) = ([0u8; 32], [0u8; 8]);
    getrandom::fill(&mut key).and_then(|()| getrandom::fill(&mut tag)).map_err(|e| std::io::Error::other(e.to_string()))?;
    let staged = path.with_extension(format!("{}.{:x}.part", std::process::id(), u64::from_le_bytes(tag)));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&staged).and_then(|mut file| std::io::Write::write_all(&mut file, &key));
    let published = written.and_then(|()| match std::fs::hard_link(&staged, path) {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        linked => linked,
    });
    let _ = std::fs::remove_file(&staged);
    published
}

fn read_key(path: &Path) -> std::io::Result<[u8; 32]> {
    #[cfg(unix)]
    let file = {
        use rustix::fs::{Mode, OFlags};
        std::fs::File::from(rustix::fs::open(path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?)
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    let private = {
        use std::os::unix::fs::MetadataExt;
        meta.uid() == rustix::process::getuid().as_raw() && meta.mode() & 0o077 == 0
    };
    #[cfg(not(unix))]
    let private = true;
    if !meta.is_file() || !private || meta.len() != 32 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "the key must be a 32-byte file only its owner can read"));
    }
    let mut key = [0u8; 32];
    std::io::Read::read_exact(&mut &file, &mut key)?;
    Ok(key)
}
