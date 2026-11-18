#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod error;
mod frame;
mod message;
mod serve;
mod shm;

pub use error::Error;
pub use frame::{Channel, PROTOCOL, Reader, Writer, decode, encode, read_frame};
pub use message::{EngineKind, Fault, Level, Message, NAME_BYTES};
pub use serve::{Cancel, Engine, Session, serve};
pub use shm::{Access, Buffer, Format, Layout, Lease, MAX_BUFFER_BYTES};
