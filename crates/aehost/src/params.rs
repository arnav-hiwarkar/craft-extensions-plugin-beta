use crate::world::LayerDef;
use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_void};

pub const NAME_LEN: usize = 32;

pub const LAYER: i32 = 0;
pub const SLIDER: i32 = 1;
pub const FIX_SLIDER: i32 = 2;
pub const ANGLE: i32 = 3;
pub const CHECKBOX: i32 = 4;
pub const COLOR: i32 = 5;
pub const POINT: i32 = 6;
pub const POPUP: i32 = 7;
pub const FLOAT_SLIDER: i32 = 10;
pub const ARBITRARY: i32 = 11;
pub const GROUP_START: i32 = 13;
pub const GROUP_END: i32 = 14;
pub const BUTTON: i32 = 15;
pub const POINT_3D: i32 = 18;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SliderDef {
    pub value: i32,
    pub value_str: [c_char; NAME_LEN],
    pub value_desc: [c_char; NAME_LEN],
    pub valid_min: i32,
    pub valid_max: i32,
    pub slider_min: i32,
    pub slider_max: i32,
    pub dephault: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FixedSliderDef {
    pub value: i32,
    pub value_str: [c_char; NAME_LEN],
    pub value_desc: [c_char; NAME_LEN],
    pub valid_min: i32,
    pub valid_max: i32,
    pub slider_min: i32,
    pub slider_max: i32,
    pub dephault: i32,
    pub precision: i16,
    pub display_flags: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FloatSliderDef {
    pub value: f64,
    pub phase: f64,
    pub value_desc: [c_char; NAME_LEN],
    pub valid_min: f32,
    pub valid_max: f32,
    pub slider_min: f32,
    pub slider_max: f32,
    pub dephault: f32,
    pub precision: i16,
    pub display_flags: i16,
    pub fs_flags: u32,
    pub curve_tolerance: f32,
    pub use_exponent: u8,
    pub exponent: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AngleDef {
    pub value: i32,
    pub dephault: i32,
    pub valid_min: i32,
    pub valid_max: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CheckboxDef {
    pub value: i32,
    pub dephault: u8,
    pub reserved: c_char,
    pub reserved1: i16,
    pub nameptr: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Pixel8 {
    pub alpha: u8,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ColorDef {
    pub value: Pixel8,
    pub dephault: Pixel8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointDef {
    pub x_value: i32,
    pub y_value: i32,
    pub reserved: [c_char; 3],
    pub restrict_bounds: u8,
    pub x_dephault: i32,
    pub y_dephault: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PopupDef {
    pub value: i32,
    pub num_choices: i16,
    pub dephault: i16,
    pub namesptr: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ButtonDef {
    pub value: i32,
    pub namesptr: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point3dDef {
    pub x_value: f64,
    pub y_value: f64,
    pub z_value: f64,
    pub x_dephault: f64,
    pub y_dephault: f64,
    pub z_dephault: f64,
    pub reserved: [c_char; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ArbitraryDef {
    pub id: i16,
    pub pad: i16,
    pub dephault: *mut c_void,
    pub value: *mut c_void,
    pub refcon: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ParamUnion {
    pub ld: LayerDef,
    pub sd: SliderDef,
    pub fs: FixedSliderDef,
    pub ad: AngleDef,
    pub bd: CheckboxDef,
    pub cd: ColorDef,
    pub td: PointDef,
    pub pd: PopupDef,
    pub fd: FloatSliderDef,
    pub button: ButtonDef,
    pub point3d: Point3dDef,
    pub arb: ArbitraryDef,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ParamDef {
    pub id: i32,
    pub ui_flags: i32,
    pub ui_width: i16,
    pub ui_height: i16,
    pub param_type: i32,
    pub name: [c_char; NAME_LEN],
    pub flags: i32,
    pub unused: i32,
    pub u: ParamUnion,
}

impl ParamDef {
    pub fn layer(world: LayerDef) -> ParamDef {
        ParamDef {
            id: 0,
            ui_flags: 0,
            ui_width: 0,
            ui_height: 0,
            param_type: LAYER,
            name: [0; NAME_LEN],
            flags: 0,
            unused: 0,
            u: ParamUnion { ld: world },
        }
    }

    pub fn set(&mut self, value: &Value) -> bool {
        match (self.param_type, value) {
            (SLIDER, Value::Int(v)) => self.u.sd.value = *v,
            (POPUP, Value::Int(v)) => self.u.pd.value = *v,
            (FIX_SLIDER, Value::Float(v)) => self.u.fs.value = to_fixed(*v),
            (ANGLE, Value::Float(v)) => self.u.ad.value = to_fixed(*v),
            (FLOAT_SLIDER, Value::Float(v)) => self.u.fd.value = *v,
            (CHECKBOX, Value::Bool(v)) => self.u.bd.value = i32::from(*v),
            (COLOR, Value::Color(v)) => self.u.cd.value = argb(*v),
            (POINT, Value::Point([x, y])) => (self.u.td.x_value, self.u.td.y_value) = (to_fixed(*x), to_fixed(*y)),
            (POINT_3D, Value::Point3d([x, y, z])) => (self.u.point3d.x_value, self.u.point3d.y_value, self.u.point3d.z_value) = (*x, *y, *z),
            _ => return false,
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub id: i32,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Layer,
    Slider { min: i32, max: i32, default: i32 },
    FixedSlider { min: f64, max: f64, default: f64, precision: i16 },
    Angle { default: f64 },
    Checkbox { label: String, default: bool },
    Color { default: [u8; 4] },
    Point { default: [f64; 2] },
    Popup { choices: Vec<String>, default: i32 },
    FloatSlider { min: f64, max: f64, default: f64, precision: i16 },
    GroupStart,
    GroupEnd,
    Button { label: String },
    Point3d { default: [f64; 3] },
    Arbitrary,
    Other { code: i32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Int(i32),
    Float(f64),
    Bool(bool),
    Color([u8; 4]),
    Point([f64; 2]),
    Point3d([f64; 3]),
}

impl Kind {
    pub fn admits(&self, value: &Value) -> bool {
        match (self, value) {
            (Kind::Slider { min, max, .. }, Value::Int(v)) => (min..=max).contains(&v),
            (Kind::Popup { choices, .. }, Value::Int(v)) => usize::try_from(*v).is_ok_and(|v| (1..=choices.len()).contains(&v)),
            (Kind::FixedSlider { min, max, .. } | Kind::FloatSlider { min, max, .. }, Value::Float(v)) => (min..=max).contains(&v),
            (Kind::Angle { .. }, Value::Float(v)) => v.is_finite(),
            (Kind::Checkbox { .. }, Value::Bool(_)) | (Kind::Color { .. }, Value::Color(_)) => true,
            (Kind::Point { .. }, Value::Point(p)) => p.iter().all(|v| v.is_finite()),
            (Kind::Point3d { .. }, Value::Point3d(p)) => p.iter().all(|v| v.is_finite()),
            _ => false,
        }
    }
}

pub fn from_fixed(value: i32) -> f64 {
    f64::from(value) / 65536.0
}

pub fn to_fixed(value: f64) -> i32 {
    (value * 65536.0).round() as i32
}

pub fn text(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn choices(names: &str) -> Vec<String> {
    names.split('|').map(str::to_owned).collect()
}

pub fn rgba(pixel: Pixel8) -> [u8; 4] {
    [pixel.red, pixel.green, pixel.blue, pixel.alpha]
}

pub fn argb([red, green, blue, alpha]: [u8; 4]) -> Pixel8 {
    Pixel8 { alpha, red, green, blue }
}
