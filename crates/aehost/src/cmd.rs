#![allow(unsafe_code)]

use crate::load::Library;
use crate::params::{self, Kind, Param, ParamDef, ParamUnion, Value};
use crate::world::{Depth, LRect, LayerDef, Rational, UNIT, World};
use craft_ext_ipc::{Cancel, Fault};
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, c_char, c_void};
use std::ptr::null_mut;

pub type Ref = *mut c_void;

pub type Entry = unsafe extern "C" fn(i32, *mut InData, *mut OutData, *mut *mut ParamDef, *mut LayerDef, *mut c_void) -> i32;

const GLOBAL_SETUP: i32 = 1;
const GLOBAL_SETDOWN: i32 = 3;
const PARAMS_SETUP: i32 = 4;
const SEQUENCE_SETUP: i32 = 5;
const SEQUENCE_SETDOWN: i32 = 8;
const FRAME_SETUP: i32 = 10;
const RENDER: i32 = 11;
const FRAME_SETDOWN: i32 = 12;
const SMART_PRE_RENDER: i32 = 23;
const SMART_RENDER: i32 = 24;
const EVENT: i32 = 15;

const ERR_NONE: i32 = 0;
const ERR_INVALID_INDEX: i32 = 513;
const ERR_BAD_CALLBACK_PARAM: i32 = 516;
const INTERRUPT_CANCEL: i32 = 517;
const SP_SUITE_NOT_FOUND: i32 = i32::from_be_bytes(*b"S!Fd");
const SP_OUT_OF_MEMORY: i32 = -108;

pub const OUT_DEEP_COLOR_AWARE: u32 = 1 << 25;
pub const OUT2_SUPPORTS_SMART_RENDER: u32 = 1 << 10;
pub const OUT2_FLOAT_COLOR_AWARE: u32 = 1 << 12;

pub const BAD_VALUE: i32 = -1;
pub const UNSUPPORTED: i32 = -6;

const SPEC_MAJOR: i16 = 13;
const SPEC_MINOR: i16 = 28;
const APPL_ID: i32 = i32::from_be_bytes(*b"FXTC");
const QUALITY_HI: i32 = 1;
const CHANNELS_ARGB: i32 = 15;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpecVersion {
    pub major: i16,
    pub minor: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SoundFormat {
    pub rate: f64,
    pub num_channels: i16,
    pub format: i16,
    pub sample_size: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SoundWorld {
    pub fi: SoundFormat,
    pub num_samples: i32,
    pub data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Interact {
    pub checkout_param: unsafe extern "C" fn(Ref, i32, i32, i32, u32, *mut ParamDef) -> i32,
    pub checkin_param: unsafe extern "C" fn(Ref, *mut ParamDef) -> i32,
    pub add_param: unsafe extern "C" fn(Ref, i32, *mut ParamDef) -> i32,
    pub abort: unsafe extern "C" fn(Ref) -> i32,
    pub progress: unsafe extern "C" fn(Ref, i32, i32) -> i32,
    pub register_ui: unsafe extern "C" fn(Ref, *mut c_void) -> i32,
    pub checkout_layer_audio: *mut c_void,
    pub checkin_layer_audio: *mut c_void,
    pub get_audio_data: *mut c_void,
    pub reserved_str: [*mut c_void; 3],
    pub reserved: [*mut c_void; 10],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InData {
    pub inter: Interact,
    pub utils: *mut c_void,
    pub effect_ref: Ref,
    pub quality: i32,
    pub version: SpecVersion,
    pub serial_num: i32,
    pub appl_id: i32,
    pub num_params: i32,
    pub reserved: i32,
    pub what_cpu: i32,
    pub what_fpu: i32,
    pub current_time: i32,
    pub time_step: i32,
    pub total_time: i32,
    pub local_time_step: i32,
    pub time_scale: u32,
    pub field: i32,
    pub shutter_angle: i32,
    pub width: i32,
    pub height: i32,
    pub extent_hint: LRect,
    pub output_origin_x: i32,
    pub output_origin_y: i32,
    pub downsample_x: Rational,
    pub downsample_y: Rational,
    pub pixel_aspect_ratio: Rational,
    pub in_flags: i32,
    pub global_data: *mut c_void,
    pub sequence_data: *mut c_void,
    pub frame_data: *mut c_void,
    pub start_samp: i32,
    pub dur_samp: i32,
    pub total_samp: i32,
    pub src_snd: SoundWorld,
    pub pica_basic: *const BasicSuite,
    pub pre_effect_source_origin_x: i32,
    pub pre_effect_source_origin_y: i32,
    pub shutter_phase: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OutData {
    pub my_version: u32,
    pub name: [c_char; 32],
    pub global_data: *mut c_void,
    pub num_params: i32,
    pub sequence_data: *mut c_void,
    pub flat_sdata_size: i32,
    pub frame_data: *mut c_void,
    pub width: i32,
    pub height: i32,
    pub origin_h: i32,
    pub origin_v: i32,
    pub out_flags: u32,
    pub return_msg: [c_char; 256],
    pub start_samp: i32,
    pub dur_samp: i32,
    pub dest_snd: SoundWorld,
    pub out_flags2: u32,
}

#[repr(C)]
pub struct BasicSuite {
    pub acquire_suite: unsafe extern "C" fn(*const c_char, i32, *mut *const c_void) -> i32,
    pub release_suite: unsafe extern "C" fn(*const c_char, i32) -> i32,
    pub is_equal: unsafe extern "C" fn(*const c_char, *const c_char) -> i32,
    pub allocate_block: unsafe extern "C" fn(usize, *mut *mut c_void) -> i32,
    pub free_block: unsafe extern "C" fn(*mut c_void) -> i32,
    pub reallocate_block: unsafe extern "C" fn(*mut c_void, usize, *mut *mut c_void) -> i32,
    pub undefined: unsafe extern "C" fn() -> i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RenderRequest {
    pub rect: LRect,
    pub field: i32,
    pub channel_mask: i32,
    pub preserve_rgb_of_zero_alpha: u8,
    pub unused: [c_char; 3],
    pub reserved: [i32; 4],
}

#[repr(C)]
pub struct CheckoutResult {
    pub result_rect: LRect,
    pub max_result_rect: LRect,
    pub par: Rational,
    pub solid: i32,
    pub reserved_b: [u8; 3],
    pub ref_width: i32,
    pub ref_height: i32,
    pub reserved: [i32; 6],
}

#[repr(C)]
pub struct PreRenderInput {
    pub output_request: RenderRequest,
    pub bitdepth: i16,
    pub gpu_data: *const c_void,
    pub what_gpu: i32,
    pub device_index: u32,
}

#[repr(C)]
pub struct PreRenderOutput {
    pub result_rect: LRect,
    pub max_result_rect: LRect,
    pub solid: u8,
    pub reserved: u8,
    pub flags: i16,
    pub pre_render_data: *mut c_void,
    pub delete_pre_render_data: Option<unsafe extern "C" fn(*mut c_void)>,
}

#[repr(C)]
pub struct PreRenderCallbacks {
    pub checkout_layer: unsafe extern "C" fn(Ref, i32, i32, *const RenderRequest, i32, i32, u32, *mut CheckoutResult) -> i32,
    pub guid_mix_in: unsafe extern "C" fn(Ref, u32, *const c_void) -> i32,
}

#[repr(C)]
pub struct PreRenderExtra {
    pub input: *mut PreRenderInput,
    pub output: *mut PreRenderOutput,
    pub cb: *const PreRenderCallbacks,
}

#[repr(C)]
pub struct SmartRenderInput {
    pub output_request: RenderRequest,
    pub bitdepth: i16,
    pub pre_render_data: *mut c_void,
    pub gpu_data: *const c_void,
    pub what_gpu: i32,
    pub device_index: u32,
}

#[repr(C)]
pub struct SmartRenderCallbacks {
    pub checkout_layer_pixels: unsafe extern "C" fn(Ref, i32, *mut *mut LayerDef) -> i32,
    pub checkin_layer_pixels: unsafe extern "C" fn(Ref, i32) -> i32,
    pub checkout_output: unsafe extern "C" fn(Ref, *mut *mut LayerDef) -> i32,
}

#[repr(C)]
pub struct SmartRenderExtra {
    pub input: *mut SmartRenderInput,
    pub cb: *const SmartRenderCallbacks,
}

static BASIC: BasicSuite = BasicSuite { acquire_suite, release_suite, is_equal, allocate_block, free_block, reallocate_block, undefined };

static PRE_RENDER: PreRenderCallbacks = PreRenderCallbacks { checkout_layer, guid_mix_in };

static SMART: SmartRenderCallbacks = SmartRenderCallbacks { checkout_layer_pixels, checkin_layer_pixels, checkout_output };

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub time: i32,
    pub step: i32,
    pub scale: u32,
}

struct State {
    in_data: InData,
    out_data: OutData,
    params: Vec<ParamDef>,
    checkouts: Vec<(i32, i32)>,
    input: *mut LayerDef,
    output: *mut LayerDef,
    cancel: Cancel,
    custom_events: i32,
}

pub struct Instance {
    state: Box<State>,
    library: Library,
    schema: Vec<Param>,
    global: bool,
    sequence: bool,
}

impl Instance {
    pub fn open(library: Library) -> Result<Instance, Fault> {
        let mut state = Box::new(State {
            in_data: in_data(),
            out_data: out_data(),
            params: vec![ParamDef::layer(empty_layer())],
            checkouts: Vec::new(),
            input: null_mut(),
            output: null_mut(),
            cancel: Cancel::default(),
            custom_events: 0,
        });
        state.in_data.effect_ref = (&raw mut *state).cast();
        let mut instance = Instance { state, library, schema: Vec::new(), global: false, sequence: false };
        instance.send(GLOBAL_SETUP, false, null_mut(), null_mut())?;
        instance.global = true;
        instance.state.in_data.global_data = instance.state.out_data.global_data;
        instance.send(PARAMS_SETUP, false, null_mut(), null_mut())?;
        let declared = instance.state.out_data.num_params;
        if usize::try_from(declared).ok() != Some(instance.state.params.len()) {
            return Err(Fault {
                code: BAD_VALUE,
                message: format!("PARAMS_SETUP declared {declared} parameters but added {}", instance.state.params.len()),
            });
        }
        instance.schema = instance.state.params.iter().map(describe).collect();
        instance.send(SEQUENCE_SETUP, false, null_mut(), null_mut())?;
        instance.sequence = true;
        instance.state.in_data.sequence_data = instance.state.out_data.sequence_data;
        Ok(instance)
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    pub fn schema(&self) -> &[Param] {
        &self.schema
    }

    pub fn flags(&self) -> (u32, u32, u32) {
        (self.state.out_data.my_version, self.state.out_data.out_flags, self.state.out_data.out_flags2)
    }

    pub fn custom_events(&self) -> i32 {
        self.state.custom_events
    }

    pub fn params_mut(&mut self) -> &mut [ParamDef] {
        &mut self.state.params
    }

    pub fn event(&mut self, extra: *mut c_void) -> Result<(), Fault> {
        self.send(EVENT, true, null_mut(), extra)
    }

    pub fn render(&mut self, frame: Frame, values: &[(u16, Value)], input: &mut World, output: &mut World, cancel: Cancel) -> Result<(), Fault> {
        if !input.same_shape(output) {
            return Err(Fault { code: BAD_VALUE, message: "the input and output leases differ in format or size".to_owned() });
        }
        let (_, flags, flags2) = self.flags();
        let smart = flags2 & OUT2_SUPPORTS_SMART_RENDER != 0;
        let supported = match input.depth() {
            Depth::Eight => true,
            Depth::Sixteen => flags & OUT_DEEP_COLOR_AWARE != 0,
            Depth::ThirtyTwo => smart && flags2 & OUT2_FLOAT_COLOR_AWARE != 0,
        };
        if !supported {
            return Err(Fault { code: UNSUPPORTED, message: format!("the effect does not render {} bpc", input.depth().bits()) });
        }
        for (index, value) in values {
            self.assign(usize::from(*index), value)?;
        }
        let world = input.def();
        let state = &mut *self.state;
        state.params[0].u = ParamUnion { ld: world };
        state.in_data.current_time = frame.time;
        state.in_data.time_step = frame.step;
        state.in_data.local_time_step = frame.step;
        state.in_data.time_scale = frame.scale;
        state.in_data.width = world.width;
        state.in_data.height = world.height;
        state.in_data.extent_hint = world.extent_hint;
        state.out_data.width = world.width;
        state.out_data.height = world.height;
        state.cancel = cancel;
        state.input = &raw mut state.params[0].u.ld;
        state.output = output.def_mut();
        let result = if smart { self.smart(input.depth(), world.extent_hint) } else { self.classic(output.def_mut()) };
        let state = &mut *self.state;
        state.input = null_mut();
        state.output = null_mut();
        state.checkouts.clear();
        state.cancel = Cancel::default();
        result
    }

    fn classic(&mut self, output: *mut LayerDef) -> Result<(), Fault> {
        let (width, height) = (self.state.out_data.width, self.state.out_data.height);
        self.send(FRAME_SETUP, true, null_mut(), null_mut())?;
        let out = &self.state.out_data;
        if (out.width, out.height, out.origin_h, out.origin_v) != (width, height, 0, 0) {
            let message = format!("FRAME_SETUP asked for a {}x{} output at {},{}", out.width, out.height, out.origin_h, out.origin_v);
            let _ = self.send(FRAME_SETDOWN, true, null_mut(), null_mut());
            return Err(Fault { code: UNSUPPORTED, message });
        }
        let rendered = self.send(RENDER, true, output, null_mut());
        let setdown = self.send(FRAME_SETDOWN, true, null_mut(), null_mut());
        rendered.and(setdown)
    }

    fn smart(&mut self, depth: Depth, rect: LRect) -> Result<(), Fault> {
        let request = RenderRequest { rect, field: 0, channel_mask: CHANNELS_ARGB, preserve_rgb_of_zero_alpha: 0, unused: [0; 3], reserved: [0; 4] };
        let mut pre_input = PreRenderInput { output_request: request, bitdepth: depth.bits(), gpu_data: null_mut(), what_gpu: 0, device_index: 0 };
        let mut pre_output = PreRenderOutput {
            result_rect: LRect::default(),
            max_result_rect: LRect::default(),
            solid: 0,
            reserved: 0,
            flags: 0,
            pre_render_data: null_mut(),
            delete_pre_render_data: None,
        };
        let mut pre = PreRenderExtra { input: &raw mut pre_input, output: &raw mut pre_output, cb: &raw const PRE_RENDER };
        self.send(SMART_PRE_RENDER, false, null_mut(), (&raw mut pre).cast())?;
        let mut input = SmartRenderInput {
            output_request: request,
            bitdepth: depth.bits(),
            pre_render_data: pre_output.pre_render_data,
            gpu_data: null_mut(),
            what_gpu: 0,
            device_index: 0,
        };
        let mut extra = SmartRenderExtra { input: &raw mut input, cb: &raw const SMART };
        let rendered = self.send(SMART_RENDER, false, null_mut(), (&raw mut extra).cast());
        if let Some(delete) = pre_output.delete_pre_render_data {
            unsafe { delete(pre_output.pre_render_data) };
        }
        rendered
    }

    fn assign(&mut self, index: usize, value: &Value) -> Result<(), Fault> {
        let admitted = self.schema.get(index).is_some_and(|p| p.kind.admits(value));
        if admitted && self.state.params[index].set(value) {
            return Ok(());
        }
        Err(Fault { code: BAD_VALUE, message: format!("parameter {index} does not take {value:?}") })
    }

    fn send(&mut self, cmd: i32, with_params: bool, output: *mut LayerDef, extra: *mut c_void) -> Result<(), Fault> {
        let entry = self.library.entry();
        let state: *mut State = &raw mut *self.state;
        let mut pointers: Vec<*mut ParamDef> = Vec::new();
        let code = unsafe {
            (*state).out_data.return_msg = [0; 256];
            (*state).in_data.num_params = (*state).params.len() as i32;
            if with_params {
                pointers = (*state).params.iter_mut().map(|p| p as *mut ParamDef).collect();
            }
            let list = if with_params { pointers.as_mut_ptr() } else { null_mut() };
            entry(cmd, &raw mut (*state).in_data, &raw mut (*state).out_data, list, output, extra)
        };
        drop(pointers);
        if code == ERR_NONE {
            return Ok(());
        }
        let said = params::text(&self.state.out_data.return_msg);
        let detail = if said.is_empty() { String::new() } else { format!(": {said}") };
        Err(Fault { code, message: format!("{} returned PF_Err {code}{detail}", name(cmd)) })
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        if self.sequence {
            let _ = self.send(SEQUENCE_SETDOWN, false, null_mut(), null_mut());
        }
        if self.global {
            let _ = self.send(GLOBAL_SETDOWN, false, null_mut(), null_mut());
        }
    }
}

fn name(cmd: i32) -> &'static str {
    match cmd {
        GLOBAL_SETUP => "PF_Cmd_GLOBAL_SETUP",
        GLOBAL_SETDOWN => "PF_Cmd_GLOBAL_SETDOWN",
        PARAMS_SETUP => "PF_Cmd_PARAMS_SETUP",
        SEQUENCE_SETUP => "PF_Cmd_SEQUENCE_SETUP",
        SEQUENCE_SETDOWN => "PF_Cmd_SEQUENCE_SETDOWN",
        FRAME_SETUP => "PF_Cmd_FRAME_SETUP",
        RENDER => "PF_Cmd_RENDER",
        FRAME_SETDOWN => "PF_Cmd_FRAME_SETDOWN",
        SMART_PRE_RENDER => "PF_Cmd_SMART_PRE_RENDER",
        SMART_RENDER => "PF_Cmd_SMART_RENDER",
        EVENT => "PF_Cmd_EVENT",
        _ => "PF_Cmd",
    }
}

fn describe(def: &ParamDef) -> Param {
    let kind = unsafe {
        match def.param_type {
            params::LAYER => Kind::Layer,
            params::SLIDER => Kind::Slider { min: def.u.sd.valid_min, max: def.u.sd.valid_max, default: def.u.sd.dephault },
            params::FIX_SLIDER => Kind::FixedSlider {
                min: params::from_fixed(def.u.fs.valid_min),
                max: params::from_fixed(def.u.fs.valid_max),
                default: params::from_fixed(def.u.fs.dephault),
                precision: def.u.fs.precision,
            },
            params::ANGLE => Kind::Angle { default: params::from_fixed(def.u.ad.dephault) },
            params::CHECKBOX => Kind::Checkbox { label: c_text(def.u.bd.nameptr), default: def.u.bd.dephault != 0 },
            params::COLOR => Kind::Color { default: params::rgba(def.u.cd.dephault) },
            params::POINT => Kind::Point { default: [params::from_fixed(def.u.td.x_dephault), params::from_fixed(def.u.td.y_dephault)] },
            params::POPUP => Kind::Popup { choices: params::choices(&c_text(def.u.pd.namesptr)), default: i32::from(def.u.pd.dephault) },
            params::FLOAT_SLIDER => Kind::FloatSlider {
                min: f64::from(def.u.fd.valid_min),
                max: f64::from(def.u.fd.valid_max),
                default: f64::from(def.u.fd.dephault),
                precision: def.u.fd.precision,
            },
            params::GROUP_START => Kind::GroupStart,
            params::GROUP_END => Kind::GroupEnd,
            params::BUTTON => Kind::Button { label: c_text(def.u.button.namesptr) },
            params::POINT_3D => Kind::Point3d { default: [def.u.point3d.x_dephault, def.u.point3d.y_dephault, def.u.point3d.z_dephault] },
            params::ARBITRARY => Kind::Arbitrary,
            code => Kind::Other { code },
        }
    };
    Param { name: params::text(&def.name), id: def.id, kind }
}

fn c_text(pointer: *const c_char) -> String {
    if pointer.is_null() { String::new() } else { unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned() }
}

fn empty_layer() -> LayerDef {
    LayerDef {
        reserved0: null_mut(),
        reserved1: null_mut(),
        world_flags: 0,
        data: null_mut(),
        rowbytes: 0,
        width: 0,
        height: 0,
        extent_hint: LRect::default(),
        platform_ref: null_mut(),
        reserved_long1: 0,
        reserved_long4: null_mut(),
        pix_aspect_ratio: UNIT,
        reserved_long2: null_mut(),
        origin_x: 0,
        origin_y: 0,
        reserved_long3: 0,
        dephault: 0,
    }
}

fn silence() -> SoundWorld {
    SoundWorld { fi: SoundFormat { rate: 0.0, num_channels: 0, format: 0, sample_size: 0 }, num_samples: 0, data: null_mut() }
}

fn in_data() -> InData {
    InData {
        inter: Interact {
            checkout_param,
            checkin_param,
            add_param,
            abort,
            progress,
            register_ui,
            checkout_layer_audio: null_mut(),
            checkin_layer_audio: null_mut(),
            get_audio_data: null_mut(),
            reserved_str: [null_mut(); 3],
            reserved: [null_mut(); 10],
        },
        utils: crate::suites::utils(),
        effect_ref: null_mut(),
        quality: QUALITY_HI,
        version: SpecVersion { major: SPEC_MAJOR, minor: SPEC_MINOR },
        serial_num: 0,
        appl_id: APPL_ID,
        num_params: 0,
        reserved: 0,
        what_cpu: 0,
        what_fpu: 0,
        current_time: 0,
        time_step: 1,
        total_time: 1,
        local_time_step: 1,
        time_scale: 1,
        field: 0,
        shutter_angle: 0,
        width: 0,
        height: 0,
        extent_hint: LRect::default(),
        output_origin_x: 0,
        output_origin_y: 0,
        downsample_x: UNIT,
        downsample_y: UNIT,
        pixel_aspect_ratio: UNIT,
        in_flags: 0,
        global_data: null_mut(),
        sequence_data: null_mut(),
        frame_data: null_mut(),
        start_samp: 0,
        dur_samp: 0,
        total_samp: 0,
        src_snd: silence(),
        pica_basic: &raw const BASIC,
        pre_effect_source_origin_x: 0,
        pre_effect_source_origin_y: 0,
        shutter_phase: 0,
    }
}

fn out_data() -> OutData {
    OutData {
        my_version: 0,
        name: [0; 32],
        global_data: null_mut(),
        num_params: 0,
        sequence_data: null_mut(),
        flat_sdata_size: 0,
        frame_data: null_mut(),
        width: 0,
        height: 0,
        origin_h: 0,
        origin_v: 0,
        out_flags: 0,
        return_msg: [0; 256],
        start_samp: 0,
        dur_samp: 0,
        dest_snd: silence(),
        out_flags2: 0,
    }
}

unsafe fn state<'a>(effect_ref: Ref) -> Option<&'a mut State> {
    unsafe { effect_ref.cast::<State>().as_mut() }
}

unsafe extern "C" fn checkout_param(effect_ref: Ref, index: i32, _time: i32, _step: i32, _scale: u32, param: *mut ParamDef) -> i32 {
    let Some(state) = (unsafe { state(effect_ref) }) else { return ERR_BAD_CALLBACK_PARAM };
    let Some(def) = usize::try_from(index).ok().and_then(|i| state.params.get(i)) else { return ERR_INVALID_INDEX };
    match unsafe { param.as_mut() } {
        Some(out) => {
            *out = *def;
            ERR_NONE
        }
        None => ERR_BAD_CALLBACK_PARAM,
    }
}

unsafe extern "C" fn checkin_param(_effect_ref: Ref, _param: *mut ParamDef) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn add_param(effect_ref: Ref, index: i32, def: *mut ParamDef) -> i32 {
    let Some(state) = (unsafe { state(effect_ref) }) else { return ERR_BAD_CALLBACK_PARAM };
    let Some(def) = (unsafe { def.as_ref() }) else { return ERR_BAD_CALLBACK_PARAM };
    if index != -1 && usize::try_from(index).ok() != Some(state.params.len()) {
        return ERR_INVALID_INDEX;
    }
    state.params.push(*def);
    ERR_NONE
}

unsafe extern "C" fn abort(effect_ref: Ref) -> i32 {
    match unsafe { state(effect_ref) } {
        Some(state) if state.cancel.is_cancelled() => INTERRUPT_CANCEL,
        Some(_) => ERR_NONE,
        None => ERR_BAD_CALLBACK_PARAM,
    }
}

unsafe extern "C" fn progress(effect_ref: Ref, _current: i32, _total: i32) -> i32 {
    unsafe { abort(effect_ref) }
}

unsafe extern "C" fn register_ui(effect_ref: Ref, info: *mut c_void) -> i32 {
    let (Some(state), Some(info)) = (unsafe { state(effect_ref) }, unsafe { info.cast::<crate::ui::CustomUiInfo>().as_ref() }) else {
        return ERR_BAD_CALLBACK_PARAM;
    };
    state.custom_events |= info.events;
    ERR_NONE
}

unsafe extern "C" fn checkout_layer(
    effect_ref: Ref,
    index: i32,
    checkout_id: i32,
    request: *const RenderRequest,
    _time: i32,
    _step: i32,
    _scale: u32,
    result: *mut CheckoutResult,
) -> i32 {
    let Some(state) = (unsafe { state(effect_ref) }) else { return ERR_BAD_CALLBACK_PARAM };
    let (Some(request), Some(result)) = (unsafe { request.as_ref() }, unsafe { result.as_mut() }) else { return ERR_BAD_CALLBACK_PARAM };
    if usize::try_from(index).ok().and_then(|i| state.params.get(i)).is_none_or(|p| p.param_type != params::LAYER) {
        return ERR_INVALID_INDEX;
    }
    let bounds = match (index, unsafe { state.input.as_ref() }) {
        (0, Some(world)) => world.extent_hint,
        _ => LRect::default(),
    };
    let r = request.rect;
    let clip =
        LRect { left: r.left.max(bounds.left), top: r.top.max(bounds.top), right: r.right.min(bounds.right), bottom: r.bottom.min(bounds.bottom) };
    let visible = if clip.left < clip.right && clip.top < clip.bottom { clip } else { LRect::default() };
    *result = CheckoutResult {
        result_rect: visible,
        max_result_rect: bounds,
        par: UNIT,
        solid: 0,
        reserved_b: [0; 3],
        ref_width: bounds.right - bounds.left,
        ref_height: bounds.bottom - bounds.top,
        reserved: [0; 6],
    };
    state.checkouts.retain(|(id, _)| *id != checkout_id);
    state.checkouts.push((checkout_id, index));
    ERR_NONE
}

unsafe extern "C" fn guid_mix_in(_effect_ref: Ref, _len: u32, _buf: *const c_void) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn checkout_layer_pixels(effect_ref: Ref, checkout_id: i32, pixels: *mut *mut LayerDef) -> i32 {
    let Some(state) = (unsafe { state(effect_ref) }) else { return ERR_BAD_CALLBACK_PARAM };
    let Some(out) = (unsafe { pixels.as_mut() }) else { return ERR_BAD_CALLBACK_PARAM };
    match state.checkouts.iter().find(|(id, _)| *id == checkout_id) {
        Some((_, 0)) => *out = state.input,
        Some(_) => *out = null_mut(),
        None => return ERR_BAD_CALLBACK_PARAM,
    }
    ERR_NONE
}

unsafe extern "C" fn checkin_layer_pixels(_effect_ref: Ref, _checkout_id: i32) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn checkout_output(effect_ref: Ref, output: *mut *mut LayerDef) -> i32 {
    let Some(state) = (unsafe { state(effect_ref) }) else { return ERR_BAD_CALLBACK_PARAM };
    match unsafe { output.as_mut() } {
        Some(out) if !state.output.is_null() => {
            *out = state.output;
            ERR_NONE
        }
        _ => ERR_BAD_CALLBACK_PARAM,
    }
}

unsafe extern "C" fn acquire_suite(name: *const c_char, version: i32, suite: *mut *const c_void) -> i32 {
    let found = (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }).and_then(|name| crate::suites::acquire(name, version));
    if let Some(out) = unsafe { suite.as_mut() } {
        *out = found.unwrap_or(std::ptr::null());
    }
    if found.is_some() { ERR_NONE } else { SP_SUITE_NOT_FOUND }
}

unsafe extern "C" fn release_suite(_name: *const c_char, _version: i32) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn is_equal(a: *const c_char, b: *const c_char) -> i32 {
    i32::from(!a.is_null() && !b.is_null() && unsafe { CStr::from_ptr(a) == CStr::from_ptr(b) })
}

unsafe extern "C" fn allocate_block(size: usize, block: *mut *mut c_void) -> i32 {
    let Some(out) = (unsafe { block.as_mut() }) else { return SP_OUT_OF_MEMORY };
    *out = unsafe { libc::malloc(size.max(1)) };
    if out.is_null() { SP_OUT_OF_MEMORY } else { ERR_NONE }
}

unsafe extern "C" fn free_block(block: *mut c_void) -> i32 {
    unsafe { libc::free(block) };
    ERR_NONE
}

unsafe extern "C" fn reallocate_block(block: *mut c_void, size: usize, moved: *mut *mut c_void) -> i32 {
    let Some(out) = (unsafe { moved.as_mut() }) else { return SP_OUT_OF_MEMORY };
    let grown = unsafe { libc::realloc(block, size.max(1)) };
    if grown.is_null() {
        return SP_OUT_OF_MEMORY;
    }
    *out = grown;
    ERR_NONE
}

unsafe extern "C" fn undefined() -> i32 {
    ERR_NONE
}
