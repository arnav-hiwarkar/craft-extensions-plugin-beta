#![allow(unsafe_code)]

pub mod canvas;
pub mod drawbot;

use crate::cmd::{self, Instance};
use crate::params::{self, ParamDef, Pixel8, Value};
use crate::suites::{BAD_CALLBACK_PARAM, ERR_NONE, Refuse, refuse};
use crate::world::LRect;
use canvas::Canvas;
use craft_ext_ipc::{Fault, Session};
use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

pub const EVENTS_EFFECT: i32 = 4;
pub const PUI_CONTROL: i32 = 2;
pub const CONTEXT_MAGIC: u32 = 99_251_998;
pub const WINDOW_EFFECT: i32 = 2;
pub const AREA_CONTROL: i32 = 2;
pub const EVENT_DO_CLICK: i32 = 2;
pub const EVENT_DRAG: i32 = 3;
pub const EVENT_DRAW: i32 = 4;
pub const OUT_HANDLED: i32 = 1;
pub const OUT_ALWAYS_UPDATE: i32 = 2;
pub const OUT_UPDATE_NOW: i32 = 8;
pub const CHANGED_VALUE: i32 = 1;
pub const DRAW_DEPTH: i32 = 32;

#[repr(C)]
pub struct CustomUiInfo {
    pub reserved: i32,
    pub events: i32,
    pub comp_ui_width: i32,
    pub comp_ui_height: i32,
    pub comp_ui_alignment: i32,
    pub layer_ui_width: i32,
    pub layer_ui_height: i32,
    pub layer_ui_alignment: i32,
    pub preview_ui_width: i32,
    pub preview_ui_height: i32,
    pub preview_ui_alignment: i32,
}

#[repr(C)]
pub struct Context {
    pub magic: u32,
    pub w_type: i32,
    pub reserved_flt: *mut c_void,
    pub plugin_state: [isize; 4],
    pub reserved_drawref: *mut c_void,
    pub reserved_pane: *mut c_void,
    pub reserved_job_manager: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub h: i32,
    pub v: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DoClick {
    pub when: u32,
    pub screen_point: Point,
    pub num_clicks: i32,
    pub modifiers: i32,
    pub continue_refcon: [isize; 4],
    pub send_drag: u8,
    pub last_time: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawInfo {
    pub update_rect: LRect,
    pub depth: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KeyDown {
    pub when: u32,
    pub screen_point: Point,
    pub keycode: u32,
    pub modifiers: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AdjustCursor {
    pub screen_point: Point,
    pub modifiers: i32,
    pub set_cursor: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union EventUnion {
    pub do_click: DoClick,
    pub draw: DrawInfo,
    pub key_down: KeyDown,
    pub adjust_cursor: AdjustCursor,
}

#[repr(C)]
pub struct EffectWindow {
    pub index: i32,
    pub area: i32,
    pub current_frame: LRect,
    pub param_title_frame: LRect,
    pub horiz_offset: i32,
}

#[repr(C)]
pub struct FloatMatrix {
    pub mat: [[f64; 3]; 3],
}

pub type ContextH = *mut *mut Context;
type Convert = unsafe extern "C" fn(*mut c_void, ContextH, i32, i32, *mut [i32; 2]) -> i32;
type Frame = unsafe extern "C" fn(*mut c_void, ContextH, *mut [i32; 2]) -> i32;

#[repr(C)]
pub struct EventCallbacks {
    pub refcon: *mut c_void,
    pub layer_to_comp: Convert,
    pub comp_to_layer: Convert,
    pub get_comp2layer_xform: unsafe extern "C" fn(*mut c_void, ContextH, i32, i32, *mut i32, *mut FloatMatrix) -> i32,
    pub get_layer2comp_xform: unsafe extern "C" fn(*mut c_void, ContextH, i32, i32, *mut FloatMatrix) -> i32,
    pub source_to_frame: Frame,
    pub frame_to_source: Frame,
    pub info_draw_color: unsafe extern "C" fn(*mut c_void, Pixel8) -> i32,
    pub info_draw_text: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> i32,
}

#[repr(C)]
pub struct EventExtra {
    pub context: ContextH,
    pub e_type: i32,
    pub u: EventUnion,
    pub effect_win: EffectWindow,
    pub cbs: EventCallbacks,
    pub evt_in_flags: i32,
    pub evt_out_flags: i32,
}

const IDENTITY: FloatMatrix = FloatMatrix { mat: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };

unsafe extern "C" fn same_point(_: *mut c_void, _: ContextH, _: i32, _: i32, point: *mut [i32; 2]) -> i32 {
    if point.is_null() { BAD_CALLBACK_PARAM } else { ERR_NONE }
}

unsafe extern "C" fn same_frame(_: *mut c_void, _: ContextH, point: *mut [i32; 2]) -> i32 {
    if point.is_null() { BAD_CALLBACK_PARAM } else { ERR_NONE }
}

unsafe extern "C" fn comp_to_layer_xform(_: *mut c_void, _: ContextH, _: i32, _: i32, exists: *mut i32, out: *mut FloatMatrix) -> i32 {
    match (unsafe { exists.as_mut() }, unsafe { out.as_mut() }) {
        (Some(exists), Some(out)) => {
            (*exists, *out) = (1, IDENTITY);
            ERR_NONE
        }
        _ => BAD_CALLBACK_PARAM,
    }
}

unsafe extern "C" fn layer_to_comp_xform(_: *mut c_void, _: ContextH, _: i32, _: i32, out: *mut FloatMatrix) -> i32 {
    match unsafe { out.as_mut() } {
        Some(out) => {
            *out = IDENTITY;
            ERR_NONE
        }
        None => BAD_CALLBACK_PARAM,
    }
}

unsafe extern "C" fn info_draw_color(_: *mut c_void, _: Pixel8) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn info_draw_text(_: *mut c_void, _: *const c_char, _: *const c_char) -> i32 {
    ERR_NONE
}

fn callbacks() -> EventCallbacks {
    EventCallbacks {
        refcon: null_mut(),
        layer_to_comp: same_point,
        comp_to_layer: same_point,
        get_comp2layer_xform: comp_to_layer_xform,
        get_layer2comp_xform: layer_to_comp_xform,
        source_to_frame: same_frame,
        frame_to_source: same_frame,
        info_draw_color,
        info_draw_text,
    }
}

unsafe extern "C" fn get_drawing_reference(context: ContextH, out: *mut *mut c_void) -> i32 {
    let drawref = unsafe { context.as_ref().and_then(|c| c.as_ref()) }.map(|c| c.reserved_drawref);
    match (drawref, unsafe { out.as_mut() }) {
        (Some(drawref), Some(out)) if !drawref.is_null() => {
            *out = drawref;
            ERR_NONE
        }
        _ => BAD_CALLBACK_PARAM,
    }
}

#[repr(C)]
pub struct CustomUiSuite {
    pub get_drawing_reference: unsafe extern "C" fn(ContextH, *mut *mut c_void) -> i32,
    pub get_context_async_manager: Refuse,
}

pub static CUSTOM_UI: CustomUiSuite = CustomUiSuite { get_drawing_reference, get_context_async_manager: refuse };

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub enum Event {
    Draw { surface: u64 },
    Down { x: i32, y: i32, clicks: i32, modifiers: i32 },
    Drag { x: i32, y: i32, modifiers: i32 },
    Up { x: i32, y: i32, modifiers: i32 },
}

#[derive(Debug, Deserialize)]
pub struct Request {
    pub param: u16,
    pub event: Event,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Reply {
    pub handled: bool,
    pub redraw: bool,
    pub drag: bool,
    pub values: Vec<(u16, Value)>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Control {
    pub param: u16,
    pub width: i16,
    pub height: i16,
}

pub fn layout(effect: &mut Instance) -> Vec<Control> {
    if effect.custom_events() & EVENTS_EFFECT == 0 {
        return Vec::new();
    }
    effect
        .params_mut()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.ui_flags & PUI_CONTROL != 0)
        .filter_map(|(i, p)| Some(Control { param: u16::try_from(i).ok()?, width: p.ui_width, height: p.ui_height }))
        .collect()
}

pub struct Controls {
    context: Box<Context>,
    handle: Box<*mut Context>,
    drag: Option<(u16, [isize; 4])>,
}

impl Default for Controls {
    fn default() -> Controls {
        let context = Box::new(Context {
            magic: CONTEXT_MAGIC,
            w_type: WINDOW_EFFECT,
            reserved_flt: null_mut(),
            plugin_state: [0; 4],
            reserved_drawref: null_mut(),
            reserved_pane: null_mut(),
            reserved_job_manager: null_mut(),
        });
        Controls { context, handle: Box::new(null_mut()), drag: None }
    }
}

struct Sent {
    out_flags: i32,
    drag: Option<[isize; 4]>,
    values: Vec<(u16, Value)>,
}

impl Controls {
    pub fn dispatch(&mut self, effect: &mut Instance, request: Request, session: &mut Session<'_>) -> Result<Reply, Fault> {
        let Request { param, event } = request;
        let Some(control) = layout(effect).into_iter().find(|c| c.param == param) else {
            return Err(Fault { code: cmd::UNSUPPORTED, message: format!("parameter {param} has no custom effect control") });
        };
        let frame = LRect { left: 0, top: 0, right: i32::from(control.width), bottom: i32::from(control.height) };
        let sent = match event {
            Event::Draw { surface } => {
                let buffer = session.buffer(surface).ok_or_else(|| bad(format!("lease {surface} is not open")))?;
                let draw = DrawInfo { update_rect: frame, depth: DRAW_DEPTH };
                let (sent, canvas) =
                    drawbot::drawing(Canvas::load(buffer)?, || self.send(effect, param, EVENT_DRAW, EventUnion { draw }, frame, drawbot::draw_ref()));
                let sent = sent?;
                canvas.ok_or_else(|| bad("the drawing surface was lost".to_owned()))?.store(buffer)?;
                sent
            }
            Event::Down { x, y, clicks, modifiers } => {
                self.drag = None;
                let sent = self.send(effect, param, EVENT_DO_CLICK, click(x, y, clicks, modifiers, None, false), frame, null_mut())?;
                self.drag = sent.drag.map(|refcon| (param, refcon));
                sent
            }
            Event::Drag { x, y, modifiers } | Event::Up { x, y, modifiers } => {
                let last = matches!(event, Event::Up { .. });
                let Some((_, refcon)) = self.drag.filter(|(p, _)| *p == param) else {
                    return if last {
                        Ok(Reply { handled: false, redraw: false, drag: false, values: Vec::new() })
                    } else {
                        Err(bad(format!("parameter {param} did not ask for drag events")))
                    };
                };
                let sent = self.send(effect, param, EVENT_DRAG, click(x, y, 1, modifiers, Some(refcon), last), frame, null_mut())?;
                self.drag = sent.drag.filter(|_| !last).map(|refcon| (param, refcon));
                sent
            }
        };
        Ok(Reply {
            handled: sent.out_flags & OUT_HANDLED != 0,
            redraw: sent.out_flags & (OUT_ALWAYS_UPDATE | OUT_UPDATE_NOW) != 0 || !sent.values.is_empty(),
            drag: self.drag.is_some(),
            values: sent.values,
        })
    }

    fn send(&mut self, effect: &mut Instance, param: u16, e_type: i32, u: EventUnion, frame: LRect, drawref: *mut c_void) -> Result<Sent, Fault> {
        self.context.reserved_drawref = drawref;
        *self.handle = &raw mut *self.context;
        let mut extra = EventExtra {
            context: &raw mut *self.handle,
            e_type,
            u,
            effect_win: EffectWindow {
                index: i32::from(param),
                area: AREA_CONTROL,
                current_frame: frame,
                param_title_frame: LRect::default(),
                horiz_offset: 0,
            },
            cbs: callbacks(),
            evt_in_flags: 0,
            evt_out_flags: 0,
        };
        let ids: Vec<i32> = effect.params_mut().iter_mut().map(|p| std::mem::replace(&mut p.id, 0)).collect();
        let result = effect.event((&raw mut extra).cast());
        let mut values = Vec::new();
        for (index, (def, id)) in effect.params_mut().iter_mut().zip(ids).enumerate() {
            let changed = std::mem::replace(&mut def.id, id) & CHANGED_VALUE != 0;
            if let (true, Ok(index), Some(value)) = (changed, u16::try_from(index), value(def)) {
                values.push((index, value));
            }
        }
        self.context.reserved_drawref = null_mut();
        result?;
        let click = if e_type == EVENT_DRAW { None } else { Some(unsafe { extra.u.do_click }) };
        let drag = click.filter(|c| c.send_drag != 0).map(|c| c.continue_refcon);
        Ok(Sent { out_flags: extra.evt_out_flags, drag, values })
    }
}

fn click(x: i32, y: i32, clicks: i32, modifiers: i32, dragging: Option<[isize; 4]>, last: bool) -> EventUnion {
    EventUnion {
        do_click: DoClick {
            when: 0,
            screen_point: Point { h: x, v: y },
            num_clicks: clicks,
            modifiers,
            continue_refcon: dragging.unwrap_or_default(),
            send_drag: u8::from(dragging.is_some()),
            last_time: u8::from(last),
        },
    }
}

fn bad(message: String) -> Fault {
    Fault { code: cmd::BAD_VALUE, message }
}

fn value(def: &ParamDef) -> Option<Value> {
    unsafe {
        Some(match def.param_type {
            params::SLIDER => Value::Int(def.u.sd.value),
            params::POPUP => Value::Int(def.u.pd.value),
            params::FIX_SLIDER => Value::Float(params::from_fixed(def.u.fs.value)),
            params::ANGLE => Value::Float(params::from_fixed(def.u.ad.value)),
            params::FLOAT_SLIDER => Value::Float(def.u.fd.value),
            params::CHECKBOX => Value::Bool(def.u.bd.value != 0),
            params::COLOR => Value::Color(params::rgba(def.u.cd.value)),
            params::POINT => Value::Point([params::from_fixed(def.u.td.x_value), params::from_fixed(def.u.td.y_value)]),
            params::POINT_3D => Value::Point3d([def.u.point3d.x_value, def.u.point3d.y_value, def.u.point3d.z_value]),
            _ => return None,
        })
    }
}
