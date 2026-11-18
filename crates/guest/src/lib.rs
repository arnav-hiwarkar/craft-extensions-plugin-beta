//! Author SDK for Craft plugins, wasm side. Implements guest ABI v1 (beta-design B4).
//!
//! Two kinds of code plugin exist, and each has one entry macro:
//!
//! - **Effects** (`raster.filter@1`): a pixel transform. Use [`filter!`].
//! - **Panels and commands** (`effectcraft.session@1`): event-driven code that reads the document
//!   and draws UI. Use [`session!`].
//!
//! Brushes paint dabs over tiles with [`brush!`], and GPU effects embed a WGSL shader with
//! [`effect!`] and [`GpuEffect`]. Every command in the app is reachable through [`app::run`] and
//! [`app::Batch`]; [`surface`] and [`widgets`] build the new surfaces and controls; [`events`] and
//! [`hooks`] subscribe to the app; [`nn`] and [`kernel`] are worker services. Off wasm,
//! [`MockHost`] stands in for the app in `cargo test`.
//!
//! Data kinds (`lut`, `preset`, `font`, `theme`, `data`) run no code. Declare them in
//! `craft-plugin.toml` only.
//!
//! Build with `cargo build --target wasm32-unknown-unknown --release`. Parameters, permissions and
//! contribution ids live in `craft-plugin.toml`; the code must match them.
//!
//! # Quick start: an effect
//!
//! ```rust,no_run
//! use craft_guest::{filter, FilterCtx, Image};
//!
//! // craft-plugin.toml declares: kind = "effect", contract = "raster.filter@1.0",
//! // module = "exposure.wasm", and a slider parameter with id "stops".
//! fn exposure(ctx: &FilterCtx, img: &mut Image<'_>) -> Result<(), String> {
//!     let gain = 2f32.powf(ctx.f("stops")? as f32);
//!     for px in img.pixels.chunks_exact_mut(4) {
//!         // Pixels are premultiplied RGBA f32. Scaling colour by a gain keeps alpha untouched.
//!         for channel in &mut px[..3] {
//!             *channel *= gain;
//!         }
//!     }
//!     Ok(())
//! }
//!
//! filter!(exposure);
//! # fn main() {}
//! ```
//!
//! Return `Err` for a bad parameter or input. The host logs the message and discards the result.
//!
//! # Quick start: a panel with a command
//!
//! ```rust,no_run
//! use craft_guest::{session, ui, CallError, Event};
//!
//! // craft-plugin.toml declares a panel with id "notes" and a command with id "add-marker"; both
//! // use contract = "effectcraft.session@1.0" and the same module.
//! fn handle(event: Event) -> Result<(), String> {
//!     match event {
//!         Event::Init | Event::Ui { .. } => {
//!             let tree = ui::column(vec![
//!                 ui::label("Notes"),
//!                 ui::button("add-marker", "Add note marker"),
//!             ]);
//!             ui::set_panel("notes", tree).map_err(|e| e.to_string())?;
//!         }
//!         Event::Command { id } if id == "add-marker" => match craft_guest::call("marker.add", craft_guest::json!({"label": "Note"})) {
//!             Ok(_) => {}
//!             // The person has not granted an optional permission: say so, do not fail the event.
//!             Err(CallError::PermissionNeeded(_)) => {}
//!             Err(e) => return Err(e.to_string()),
//!         },
//!         _ => {}
//!     }
//!     Ok(())
//! }
//!
//! session!(handle);
//! # fn main() {}
//! ```
//!
//! # Conventions
//!
//! - Effects must not depend on earlier calls: the host may create a new instance at any time.
//!   Keep per-call state in the call, and per-session state in the session's own heap.
//! - Everything an effect outputs must follow from its context and pixels. Use [`FilterCtx::seed`]
//!   for any randomness.
//! - Panic-free code is the rule. A panic traps the module, and the host counts it as a failure.

#![warn(missing_docs)]
#![deny(unsafe_code)]

#[allow(unsafe_code)]
mod abi;
pub mod app;
mod entry;
pub mod events;
mod filter;
mod form;
pub mod hooks;
pub use form::*;
pub mod data;
mod host;
pub mod job;
pub mod kernel;
#[cfg(not(target_arch = "wasm32"))]
pub mod mock;
pub mod nn;
mod session;
mod subscription;
pub mod surface;
mod tile;
pub mod ui;
pub mod widgets;

pub use filter::{FilterCtx, Image};
pub use host::{CallError, LogLevel, call, log};
#[cfg(not(target_arch = "wasm32"))]
pub use mock::MockHost;
pub use serde_json;
pub use serde_json::{Value as JsonValue, json};
pub use session::{Event, ToolDetails, command_params, current_event_json, tool_details};
pub use tile::{BrushCtx, GpuEffect};

/// Runtime glue for the macros. Not part of the author API.
#[doc(hidden)]
pub mod __private {
    pub use crate::entry::{ABI_VERSION, alloc, brush_entry, describe_entry, filter_entry, gpu_entry, job_entry, reset, session_entry, update_entry};
}

/// Exports shared by every plugin kind: `craft_abi`, `craft_alloc` and `craft_reset`.
#[doc(hidden)]
#[macro_export]
macro_rules! __craft_exports {
    () => {
        #[unsafe(no_mangle)]
        pub extern "C" fn craft_abi() -> i32 {
            $crate::__private::ABI_VERSION
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_alloc(len: i32) -> i32 {
            $crate::__private::alloc(len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_reset() {
            $crate::__private::reset()
        }
    };
}

/// Exports an effect: `craft_abi`, `craft_alloc`, `craft_reset` and `craft_filter`.
///
/// `$entry` is a function `fn(&FilterCtx, &mut Image) -> Result<(), String>`. Use this macro once,
/// at the crate root, in a crate that builds a single effect module.
#[macro_export]
macro_rules! filter {
    (describe = $describe:path, update = $update:path, apply = $apply:path) => {
        $crate::filter!(describe = $describe, apply = $apply);
        #[unsafe(no_mangle)]
        pub extern "C" fn craft_update(ptr: i32, len: i32) -> i32 {
            $crate::__private::update_entry(ptr, len, $update)
        }
    };
    (describe = $describe:path, apply = $apply:path) => {
        $crate::filter!($apply);
        #[unsafe(no_mangle)]
        pub extern "C" fn craft_describe() -> i32 {
            $crate::__private::describe_entry($describe)
        }
    };
    ($entry:path) => {
        $crate::__craft_exports!();

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_filter(ctx: i32, ctx_len: i32, px: i32, w: i32, h: i32) -> i32 {
            $crate::__private::filter_entry(ctx, ctx_len, px, w, h, $entry)
        }
    };
}

/// Exports an effect over tiles, on the GPU, or both: `craft_filter` for the CPU entry and
/// `craft_gpu` for the embedded shader, next to `craft_abi`, `craft_alloc` and `craft_reset`.
///
/// `cpu` is a function `fn(&FilterCtx, &mut Image) -> Result<(), String>`, called per tile like a
/// [`filter!`]. `gpu` is a [`GpuEffect`] constant. Use this macro once, at the crate root.
#[macro_export]
macro_rules! effect {
    (cpu = $cpu:path, gpu = $gpu:expr) => {
        $crate::filter!($cpu);
        $crate::effect!(@gpu $gpu);
    };
    (gpu = $gpu:expr) => {
        $crate::__craft_exports!();
        $crate::effect!(@gpu $gpu);
    };
    (cpu = $cpu:path) => {
        $crate::filter!($cpu);
    };
    (@gpu $gpu:expr) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn craft_gpu() -> i32 {
            $crate::__private::gpu_entry(&$gpu)
        }
    };
}

/// Exports a brush: `craft_abi`, `craft_alloc`, `craft_reset` and `craft_brush`.
///
/// `$entry` is a function `fn(&BrushCtx, &mut Image) -> Result<(), String>` that paints one dab into
/// one tile. Use this macro once, at the crate root.
#[macro_export]
macro_rules! brush {
    ($entry:path) => {
        $crate::__craft_exports!();

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_brush(ctx: i32, ctx_len: i32, px: i32, w: i32, h: i32) -> i32 {
            $crate::__private::brush_entry(ctx, ctx_len, px, w, h, $entry)
        }
    };
}

/// Exports a session: `craft_abi`, `craft_alloc`, `craft_reset` and `craft_event`.
///
/// `$entry` is a function `fn(Event) -> Result<(), String>`. Each call is one transaction: `Err`
/// rolls back everything the event did. Use this macro once, at the crate root.
#[macro_export]
macro_rules! session {
    ($entry:path) => {
        $crate::__craft_exports!();

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_event(ev: i32, ev_len: i32) -> i32 {
            $crate::__private::session_entry(ev, ev_len, $entry)
        }
    };
}

/// Exports a background job entry, `craft_job`, next to a [`session!`] in the same module.
///
/// `$entry` is a function `fn(JsonValue) -> Result<JsonValue, String>` that receives the input given
/// to [`job::start`] and returns the result delivered in [`Event::Job`].
#[macro_export]
macro_rules! job {
    ($entry:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn craft_job(ptr: i32, len: i32) -> i32 {
            $crate::__private::job_entry(ptr, len, $entry)
        }
    };
}

// Export attributes generated by the entry macro require this allowance; no raw memory access.
#[cfg(test)]
#[allow(unsafe_code)]
mod form_macro_tests {
    fn describe() -> crate::Form {
        crate::Form::new("test", crate::t!("Test"))
    }
    fn update(input: crate::Update) -> crate::Patch {
        crate::Patch::none(input.rev).set("amount", crate::Value::Number(0.5))
    }
    fn apply(_: &crate::FilterCtx, _: &mut crate::Image<'_>) -> Result<(), String> {
        Ok(())
    }
    crate::filter!(describe = describe, update = update, apply = apply);
    #[test]
    fn full_macro_exports_abi() {
        assert_eq!(craft_abi(), 1);
    }
}
