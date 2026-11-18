use craft_ext_ipc::Engine;

pub fn load(_manifest: &[u8], _package: &[u8]) -> Result<Box<dyn Engine>, String> {
    Err("the wasm engine is not in this worker build".into())
}
