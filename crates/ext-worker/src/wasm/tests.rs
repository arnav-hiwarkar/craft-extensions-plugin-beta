use super::Wasm;
use super::cache::{Origin, entry};
use sha2::Digest;

const MINIMAL: &str = r#"(module
  (memory (export "memory") 1)
  (func (export "craft_abi") (result i32) (i32.const 1))
  (func (export "craft_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "craft_reset")))"#;

fn origin(wasm: &[u8], dir: &std::path::Path) -> Origin {
    match Wasm::load(wasm, Some(dir)) {
        Ok((_, origin)) => origin,
        Err(e) => panic!("load failed: {e}"),
    }
}

#[test]
fn a_second_load_comes_from_the_cache_and_a_damaged_entry_is_compiled_again() {
    let dir = tempfile::tempdir().unwrap();
    let wasm = wat::parse_str(MINIMAL).unwrap();
    assert_eq!(origin(&wasm, dir.path()), Origin::Compiled);
    assert_eq!(origin(&wasm, dir.path()), Origin::Cached);
    let path = entry(&super::engine().unwrap(), dir.path(), &wasm);
    let mut bytes = std::fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(origin(&wasm, dir.path()), Origin::Compiled);
    assert_eq!(origin(&wasm, dir.path()), Origin::Cached);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_cache_entry_is_keyed_by_module_digest_and_engine() {
    let dir = std::path::Path::new("/cache");
    let wasm = wat::parse_str(MINIMAL).unwrap();
    let name = entry(&super::engine().unwrap(), dir, &wasm).file_name().unwrap().to_string_lossy().into_owned();
    let digest = sha2::Sha256::digest(&wasm).iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert!(name.starts_with(&format!("{digest}-")) && name.ends_with(".cwasm"), "{name}");
    assert_ne!(entry(&super::engine().unwrap(), dir, b"\0asm\x01\0\0\0"), entry(&super::engine().unwrap(), dir, &wasm));
}
