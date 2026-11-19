use crate::caller::Identity;
use crate::files::Pick;
use craft_ext_core::classes::ClassTable;
use craft_ext_core::contract::Provided;
use craft_ext_core::permission::Permission;
use craft_ext_core::ui::handles::Overlay;
use craft_ext_core::ui::menu::MenuItem;
use craft_ext_core::ui::surface::SurfaceSpec;
use craft_ext_core::ui::tree::Node;
use serde_json::{Value, json};
use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Code {
    Invalid = -1,
    Denied = -2,
    NotFound = -3,
    Stale = -4,
    Cancelled = -5,
    Budget = -6,
    Internal = -7,
    Unsupported = -8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpError {
    pub code: Code,
    pub message: String,
}

impl OpError {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(Code::Invalid, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(Code::Denied, message)
    }

    pub fn not_found(what: &str) -> Self {
        Self::new(Code::NotFound, format!("this app has no {what}"))
    }

    pub fn to_json(&self) -> Value {
        json!({ "error": self.code as i32, "message": self.message })
    }
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code as i32)
    }
}

impl std::error::Error for OpError {}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub params: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Query,
    Edit,
    Ui,
    Effect,
}

pub struct OpSpec {
    pub id: &'static str,
    pub kind: OpKind,
    pub summary: &'static str,
    pub args: &'static str,
    pub result: &'static str,
    pub requires: fn(&Value) -> Vec<Permission>,
    pub permission_rule: &'static str,
}

pub fn none(_: &Value) -> Vec<Permission> {
    Vec::new()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba8,
    Rgba16,
    Rgba16F,
    Rgba32F,
}

impl PixelFormat {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Rgba16 | Self::Rgba16F => 8,
            Self::Rgba32F => 16,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelRegion {
    pub target: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
}

impl PixelRegion {
    pub fn byte_len(&self) -> Option<usize> {
        usize::try_from(self.width).ok()?.checked_mul(usize::try_from(self.height).ok()?)?.checked_mul(self.format.bytes_per_pixel())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppEvent {
    pub name: &'static str,
    pub payload: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceChange {
    Show { spec: SurfaceSpec, rev: u64, tree: Node },
    Update { key: String, rev: u64, tree: Node },
    Overlay { key: String, rev: u64, overlay: Overlay },
    Close { key: String },
    Menu(Vec<MenuItem>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookPoint {
    pub name: &'static str,
    pub cancellable: bool,
}

pub trait AppHost {
    type Gpu;

    fn commands(&self) -> &[Command];
    fn class_table(&self) -> &ClassTable;
    fn adapter_ops(&self) -> &[OpSpec];
    fn run(&mut self, id: &str, args: Value) -> Result<Value, OpError>;
    fn op(&mut self, id: &str, args: Value) -> Result<Value, OpError>;
    fn op_as(&mut self, _caller: &Identity, id: &str, args: Value) -> Result<Value, OpError> {
        self.op(id, args)
    }
    fn begin(&mut self, label: &str) -> Result<(), OpError>;
    fn commit(&mut self);
    fn abort(&mut self);
    fn read_pixels(&self, region: &PixelRegion, into: &mut [u8]) -> Result<(), OpError>;
    fn write_pixels(&mut self, region: &PixelRegion, from: &[u8]) -> Result<(), OpError>;
    fn present(&mut self, caller: &Identity, change: SurfaceChange) -> Result<(), OpError>;
    fn pick(&mut self, _caller: &Identity, _mode: Pick, _title: &str) -> Option<PathBuf> {
        None
    }
    fn service(&mut self, op: &str, _args: Value) -> Result<Value, OpError> {
        Err(OpError::new(Code::Unsupported, format!("{op} is served by the plugin runtime, not the app")))
    }
    fn poll_events(&mut self, into: &mut Vec<AppEvent>);
    fn hook_points(&self) -> &[HookPoint];
    fn gpu(&self) -> Option<&Self::Gpu>;
    fn provided(&self) -> Provided {
        Provided::default()
    }
}
