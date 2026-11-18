#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod contract;
mod gpu;
mod guard;

use std::fmt;
use std::time::Duration;

pub use contract::{MAX_INPUTS, MAX_PARAMS_BYTES, MAX_SOURCE_BYTES, MAX_STORAGE_BUFFER_BYTES, MAX_STORAGE_BUFFERS};
pub use gpu::{Gpu, Graph, MAX_PASSES, Pass, Report, Source, TILE};
pub use guard::LOOP_ITERATIONS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Digest(pub [u8; 32]);

impl Digest {
    pub fn of(source: &str) -> Self {
        use sha2::Digest as _;
        Self(sha2::Sha256::digest(source.as_bytes()).into())
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuError {
    Shader(String),
    Binding { name: String, group: u32, binding: u32, reason: String },
    Quarantined(Digest),
    Overrun { digest: Digest, spent: Duration, budget: Duration },
    LoopGuard(Digest),
    Graph(String),
    Device(String),
    DeviceLost,
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shader(reason) => write!(f, "shader refused: {reason}"),
            Self::Binding { name, group, binding, reason } => {
                write!(f, "binding `{name}` (@group({group}) @binding({binding})): {reason}")
            }
            Self::Quarantined(digest) => write!(f, "shader {digest} is quarantined"),
            Self::Overrun { digest, spent, budget } => {
                write!(f, "shader {digest} overran the frame budget: {spent:?} spent of {budget:?}")
            }
            Self::LoopGuard(digest) => {
                write!(f, "shader {digest} ran a loop past {} iterations and was stopped", guard::LOOP_ITERATIONS)
            }
            Self::Graph(reason) => write!(f, "graph refused: {reason}"),
            Self::Device(reason) => write!(f, "device error: {reason}"),
            Self::DeviceLost => f.write_str("the GPU device was lost; recreate it and adopt the new one"),
        }
    }
}

impl std::error::Error for GpuError {}
