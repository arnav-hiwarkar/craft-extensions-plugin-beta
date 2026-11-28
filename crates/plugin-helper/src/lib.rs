#![deny(unsafe_code)]

#[cfg(any(feature = "testing", all(feature = "native", any(target_os = "linux", target_os = "macos"))))]
mod abi;

#[cfg(all(feature = "launch", unix))]
pub mod launch;
#[cfg(all(feature = "native", any(target_os = "linux", target_os = "macos")))]
mod native;
#[cfg(all(feature = "native", any(target_os = "linux", target_os = "macos")))]
mod sandbox;
#[cfg(all(any(feature = "launch", feature = "native"), any(target_os = "linux", target_os = "macos")))]
pub mod shared;
#[cfg(feature = "testing")]
pub mod testing;
#[cfg(all(feature = "wasm-cache", not(target_family = "wasm")))]
pub mod wasm_cache;
#[cfg(unix)]
pub mod wire;

#[cfg(feature = "native")]
pub fn main() {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if native::run().is_ok() {
        return;
    }
    std::process::exit(1);
}
