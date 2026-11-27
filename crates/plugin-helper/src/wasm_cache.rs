#![allow(unsafe_code)]

use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::OnceLock;

use craft_plugin::ABI;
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

struct DigestHasher(Sha256);

impl Hasher for DigestHasher {
    fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    fn finish(&self) -> u64 {
        0
    }
}

pub fn name(engine: &Engine, bytes: &[u8]) -> String {
    let mut hasher = DigestHasher(Sha256::new());
    hasher.write(bytes);
    hasher.write(std::env::consts::ARCH.as_bytes());
    hasher.write(std::env::consts::OS.as_bytes());
    hasher.write(&ABI.to_le_bytes());
    hasher.write(env!("CARGO_PKG_VERSION").as_bytes());
    engine.precompile_compatibility_hash().hash(&mut hasher);
    hasher.0.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::{KEY_FILE, hmac, install_key, name, signed_entry};

    fn cached(engine: &wasmtime::Engine, bytes: &[u8], cache: &std::path::Path) -> Result<wasmtime::Module, String> {
        super::load(engine, &name(engine, bytes), cache, || Ok(bytes.to_vec()))
    }

    const EMPTY: &[u8] = &[0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
    const ONE_IMPORT: &[u8] = &[0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 1, 4, 1, 0x60, 0, 0, 2, 7, 1, 1, b'a', 1, b'b', 0, 0];

    #[test]
    fn hmac_sha256_matches_rfc_4231_test_case_2() {
        let mac = hmac(b"Jefe", &[b"what do ya ", b"want for nothing?"]);
        let hex: String = mac.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn a_planted_compiled_module_is_recompiled_and_a_signed_one_is_reused() {
        let engine = &wasmtime::Engine::default();
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join(format!("{}.cwasm", name(engine, EMPTY)));
        std::fs::write(&entry, engine.precompile_module(ONE_IMPORT).unwrap()).unwrap();
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(dir.path().join(KEY_FILE)).unwrap().permissions()) & 0o777, 0o600);
        let signed = std::fs::read(&entry).unwrap();
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
        assert_eq!(std::fs::read(&entry).unwrap(), signed);
    }

    #[test]
    fn a_signed_entry_copied_over_another_plugins_entry_is_recompiled_not_loaded() {
        let engine = &wasmtime::Engine::default();
        let dir = tempfile::tempdir().unwrap();
        let entry = |bytes: &[u8]| dir.path().join(format!("{}.cwasm", name(engine, bytes)));
        assert_eq!(cached(engine, ONE_IMPORT, dir.path()).unwrap().imports().len(), 1);
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
        std::fs::copy(entry(ONE_IMPORT), entry(EMPTY)).unwrap();
        assert_eq!(cached(engine, EMPTY, dir.path()).unwrap().imports().len(), 0);
    }

    #[test]
    fn an_untouched_entry_is_reused_without_a_rewrite_and_one_with_a_flipped_byte_is_recompiled() {
        let engine = &wasmtime::Engine::default();
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join(format!("{}.cwasm", name(engine, ONE_IMPORT)));
        cached(engine, ONE_IMPORT, dir.path()).unwrap();
        let (written, body) = (std::fs::metadata(&entry).unwrap().modified().unwrap(), std::fs::read(&entry).unwrap());
        let unread = || Err("the wasm was read again".into());
        assert_eq!(super::load(engine, &name(engine, ONE_IMPORT), dir.path(), unread).unwrap().imports().len(), 1);
        assert_eq!(std::fs::metadata(&entry).unwrap().modified().unwrap(), written);
        let key = install_key(dir.path()).unwrap();
        let mut corrupted = body.clone();
        corrupted[body.len() / 2] ^= 1;
        let mut file = std::fs::OpenOptions::new().write(true).open(&entry).unwrap();
        std::io::Write::write_all(&mut file, &corrupted).unwrap();
        file.set_modified(written).unwrap();
        drop(file);
        assert!(signed_entry(&key, &entry, super::COMPILED_LIMIT).is_none(), "a corrupted entry was accepted");
        assert_eq!(cached(engine, ONE_IMPORT, dir.path()).unwrap().imports().len(), 1);
        assert!(std::fs::read(&entry).unwrap() == body, "the corrupted entry was not replaced by a fresh compile");
    }

    #[test]
    fn processes_that_make_the_key_at_the_same_time_all_end_up_with_the_one_key_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(16);
        let keys: Vec<_> = std::thread::scope(|scope| {
            let racers: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        install_key(dir.path()).map_err(|e| e.to_string())
                    })
                })
                .collect();
            racers.into_iter().map(|racer| racer.join().unwrap()).collect()
        });
        let on_disk: [u8; 32] = std::fs::read(dir.path().join(KEY_FILE)).unwrap().try_into().unwrap();
        assert_eq!(keys, vec![Ok(on_disk); 16]);
    }

    #[cfg(unix)]
    #[test]
    fn a_key_others_can_read_or_a_link_in_its_place_is_never_used() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KEY_FILE);
        let planted = dir.path().join("planted");
        std::fs::write(&planted, [7u8; 32]).unwrap();
        std::fs::set_permissions(&planted, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&planted, &path).unwrap();
        assert_ne!(install_key(dir.path()).unwrap(), [7u8; 32]);
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, [9u8; 32]).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        assert_ne!(install_key(dir.path()).unwrap(), [9u8; 32]);
        let key = install_key(dir.path()).unwrap();
        assert_eq!(install_key(dir.path()).unwrap(), key);
    }
}
