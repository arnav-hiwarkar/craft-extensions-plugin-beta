//! The suite store on disk: where it lives, the installed plugins and per-app consents, and the
//! user presets every app shares. Never opens a network connection.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod location;
