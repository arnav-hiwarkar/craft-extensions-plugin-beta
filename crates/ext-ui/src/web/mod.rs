#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
mod panel;

#[cfg(target_os = "macos")]
pub use panel::{Placement, State, WebPanel};
