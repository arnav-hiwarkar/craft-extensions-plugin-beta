#![allow(unsafe_code)]

use super::{A_ERR_PARAMETER, ERR_NONE, Refuse, decline as refuse};
use crate::cmd::Ref;
use std::ffi::{CStr, c_char, c_void};

pub const GRAPHICS_WHITE_NITS: u16 = 100;

fn text(pointer: *const c_char) -> Option<String> {
    (!pointer.is_null()).then(|| unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned())
}

fn report(prefix: &str, pointer: *const c_char) -> i32 {
    match text(pointer) {
        Some(message) => {
            eprintln!("craft-aehost: {prefix}: {message}");
            ERR_NONE
        }
        None => A_ERR_PARAMETER,
    }
}

unsafe fn answer<T>(out: *mut T, value: T) -> i32 {
    match unsafe { out.as_mut() } {
        Some(out) => {
            *out = value;
            ERR_NONE
        }
        None => A_ERR_PARAMETER,
    }
}

unsafe extern "C" fn report_info(_plugin: i32, info: *const c_char) -> i32 {
    report("effect reports", info)
}

unsafe extern "C" fn quiet_errors(_state: *mut c_void) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn end_quiet_errors(_report: u8, _state: *mut c_void) -> i32 {
    ERR_NONE
}

unsafe extern "C" fn get_last_error_message(size: i32, buffer: *mut c_char, error: *mut i32) -> i32 {
    if size < 1 || buffer.is_null() {
        return A_ERR_PARAMETER;
    }
    unsafe { *buffer = 0 };
    unsafe { answer(error, ERR_NONE) }
}

unsafe extern "C" fn get_suppress_interactive_ui(out: *mut u8) -> i32 {
    unsafe { answer(out, 1) }
}

unsafe extern "C" fn write_to_os_console(message: *const c_char) -> i32 {
    report("console", message)
}

unsafe extern "C" fn write_to_debug_log(subsystem: *const c_char, event: *const c_char, info: *const c_char) -> i32 {
    let line = [subsystem, event, info].map(|p| text(p).unwrap_or_default()).join(" ");
    eprintln!("craft-aehost: debug log: {line}");
    ERR_NONE
}

unsafe extern "C" fn is_scripting_available(out: *mut u8) -> i32 {
    unsafe { answer(out, 0) }
}

unsafe extern "C" fn host_is_activated(out: *mut u8) -> i32 {
    unsafe { answer(out, 1) }
}

#[repr(C)]
pub struct UtilitySuite {
    pub report_info: unsafe extern "C" fn(i32, *const c_char) -> i32,
    pub report_info_unicode: Refuse,
    pub get_driver_plugin_init_func_version: Refuse,
    pub get_driver_implementation_version: Refuse,
    pub start_quiet_errors: unsafe extern "C" fn(*mut c_void) -> i32,
    pub end_quiet_errors: unsafe extern "C" fn(u8, *mut c_void) -> i32,
    pub get_last_error_message: unsafe extern "C" fn(i32, *mut c_char, *mut i32) -> i32,
    pub start_undo_group: Refuse,
    pub end_undo_group: Refuse,
    pub register_with_aegp: Refuse,
    pub get_main_hwnd: Refuse,
    pub show_hide_all_floaters: Refuse,
    pub paint_pal_get_fore_color: Refuse,
    pub paint_pal_get_back_color: Refuse,
    pub paint_pal_set_fore_color: Refuse,
    pub paint_pal_set_back_color: Refuse,
    pub char_pal_get_fill_color: Refuse,
    pub char_pal_get_stroke_color: Refuse,
    pub char_pal_set_fill_color: Refuse,
    pub char_pal_set_stroke_color: Refuse,
    pub char_pal_is_fill_color_ui_frontmost: Refuse,
    pub convert_fp_long_to_hsf_ratio: Refuse,
    pub convert_hsf_ratio_to_fp_long: Refuse,
    pub cause_idle_routines_to_be_called: Refuse,
    pub get_suppress_interactive_ui: unsafe extern "C" fn(*mut u8) -> i32,
    pub write_to_os_console: unsafe extern "C" fn(*const c_char) -> i32,
    pub write_to_debug_log: unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> i32,
    pub is_scripting_available: unsafe extern "C" fn(*mut u8) -> i32,
    pub execute_script: Refuse,
    pub host_is_activated: unsafe extern "C" fn(*mut u8) -> i32,
    pub get_plugin_platform_ref: Refuse,
    pub update_font_list: Refuse,
    pub get_plugin_paths: Refuse,
}

pub static UTILITY: UtilitySuite = UtilitySuite {
    report_info,
    report_info_unicode: refuse,
    get_driver_plugin_init_func_version: refuse,
    get_driver_implementation_version: refuse,
    start_quiet_errors: quiet_errors,
    end_quiet_errors,
    get_last_error_message,
    start_undo_group: refuse,
    end_undo_group: refuse,
    register_with_aegp: refuse,
    get_main_hwnd: refuse,
    show_hide_all_floaters: refuse,
    paint_pal_get_fore_color: refuse,
    paint_pal_get_back_color: refuse,
    paint_pal_set_fore_color: refuse,
    paint_pal_set_back_color: refuse,
    char_pal_get_fill_color: refuse,
    char_pal_get_stroke_color: refuse,
    char_pal_set_fill_color: refuse,
    char_pal_set_stroke_color: refuse,
    char_pal_is_fill_color_ui_frontmost: refuse,
    convert_fp_long_to_hsf_ratio: refuse,
    convert_hsf_ratio_to_fp_long: refuse,
    cause_idle_routines_to_be_called: refuse,
    get_suppress_interactive_ui,
    write_to_os_console,
    write_to_debug_log,
    is_scripting_available,
    execute_script: refuse,
    host_is_activated,
    get_plugin_platform_ref: refuse,
    update_font_list: refuse,
    get_plugin_paths: refuse,
};

#[repr(C)]
pub struct UtilitySuite5 {
    pub report_info: unsafe extern "C" fn(i32, *const c_char) -> i32,
    pub get_driver_plugin_init_func_version: Refuse,
    pub get_driver_implementation_version: Refuse,
    pub start_quiet_errors: unsafe extern "C" fn(*mut c_void) -> i32,
    pub end_quiet_errors: unsafe extern "C" fn(u8, *mut c_void) -> i32,
    pub get_last_error_message: unsafe extern "C" fn(i32, *mut c_char, *mut i32) -> i32,
    pub start_undo_group: Refuse,
    pub end_undo_group: Refuse,
    pub register_with_aegp: Refuse,
    pub get_main_hwnd: Refuse,
    pub show_hide_all_floaters: Refuse,
    pub paint_pal_get_fore_color: Refuse,
    pub paint_pal_get_back_color: Refuse,
    pub paint_pal_set_fore_color: Refuse,
    pub paint_pal_set_back_color: Refuse,
    pub char_pal_get_fill_color: Refuse,
    pub char_pal_get_stroke_color: Refuse,
    pub char_pal_set_fill_color: Refuse,
    pub char_pal_set_stroke_color: Refuse,
    pub char_pal_is_fill_color_ui_frontmost: Refuse,
    pub convert_fp_long_to_hsf_ratio: Refuse,
    pub convert_hsf_ratio_to_fp_long: Refuse,
    pub cause_idle_routines_to_be_called: Refuse,
    pub get_suppress_interactive_ui: unsafe extern "C" fn(*mut u8) -> i32,
    pub write_to_os_console: unsafe extern "C" fn(*const c_char) -> i32,
    pub write_to_debug_log: unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> i32,
    pub is_scripting_available: unsafe extern "C" fn(*mut u8) -> i32,
    pub execute_script: Refuse,
    pub host_is_activated: unsafe extern "C" fn(*mut u8) -> i32,
    pub get_plugin_platform_ref: Refuse,
    pub update_font_list: Refuse,
}

pub static UTILITY5: UtilitySuite5 = UtilitySuite5 {
    report_info,
    get_driver_plugin_init_func_version: refuse,
    get_driver_implementation_version: refuse,
    start_quiet_errors: quiet_errors,
    end_quiet_errors,
    get_last_error_message,
    start_undo_group: refuse,
    end_undo_group: refuse,
    register_with_aegp: refuse,
    get_main_hwnd: refuse,
    show_hide_all_floaters: refuse,
    paint_pal_get_fore_color: refuse,
    paint_pal_get_back_color: refuse,
    paint_pal_set_fore_color: refuse,
    paint_pal_set_back_color: refuse,
    char_pal_get_fill_color: refuse,
    char_pal_get_stroke_color: refuse,
    char_pal_set_fill_color: refuse,
    char_pal_set_stroke_color: refuse,
    char_pal_is_fill_color_ui_frontmost: refuse,
    convert_fp_long_to_hsf_ratio: refuse,
    convert_hsf_ratio_to_fp_long: refuse,
    cause_idle_routines_to_be_called: refuse,
    get_suppress_interactive_ui,
    write_to_os_console,
    write_to_debug_log,
    is_scripting_available,
    execute_script: refuse,
    host_is_activated,
    get_plugin_platform_ref: refuse,
    update_font_list: refuse,
};

#[repr(C)]
pub struct UtilitySuite3 {
    pub report_info: unsafe extern "C" fn(i32, *const c_char) -> i32,
    pub get_driver_plugin_init_func_version: Refuse,
    pub get_driver_implementation_version: Refuse,
    pub start_quiet_errors: unsafe extern "C" fn(*mut c_void) -> i32,
    pub end_quiet_errors: unsafe extern "C" fn(u8, *mut c_void) -> i32,
    pub start_undo_group: Refuse,
    pub end_undo_group: Refuse,
    pub register_with_aegp: Refuse,
    pub get_main_hwnd: Refuse,
    pub show_hide_all_floaters: Refuse,
    pub paint_pal_get_fore_color: Refuse,
    pub paint_pal_get_back_color: Refuse,
    pub paint_pal_set_fore_color: Refuse,
    pub paint_pal_set_back_color: Refuse,
    pub char_pal_get_fill_color: Refuse,
    pub char_pal_get_stroke_color: Refuse,
    pub char_pal_set_fill_color: Refuse,
    pub char_pal_set_stroke_color: Refuse,
    pub char_pal_is_fill_color_ui_frontmost: Refuse,
    pub convert_fp_long_to_hsf_ratio: Refuse,
    pub convert_hsf_ratio_to_fp_long: Refuse,
    pub cause_idle_routines_to_be_called: Refuse,
    pub get_suppress_interactive_ui: unsafe extern "C" fn(*mut u8) -> i32,
    pub write_to_os_console: unsafe extern "C" fn(*const c_char) -> i32,
    pub write_to_debug_log: unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> i32,
}

pub static UTILITY3: UtilitySuite3 = UtilitySuite3 {
    report_info,
    get_driver_plugin_init_func_version: refuse,
    get_driver_implementation_version: refuse,
    start_quiet_errors: quiet_errors,
    end_quiet_errors,
    start_undo_group: refuse,
    end_undo_group: refuse,
    register_with_aegp: refuse,
    get_main_hwnd: refuse,
    show_hide_all_floaters: refuse,
    paint_pal_get_fore_color: refuse,
    paint_pal_get_back_color: refuse,
    paint_pal_set_fore_color: refuse,
    paint_pal_set_back_color: refuse,
    char_pal_get_fill_color: refuse,
    char_pal_get_stroke_color: refuse,
    char_pal_set_fill_color: refuse,
    char_pal_set_stroke_color: refuse,
    char_pal_is_fill_color_ui_frontmost: refuse,
    convert_fp_long_to_hsf_ratio: refuse,
    convert_hsf_ratio_to_fp_long: refuse,
    cause_idle_routines_to_be_called: refuse,
    get_suppress_interactive_ui,
    write_to_os_console,
    write_to_debug_log,
};

unsafe extern "C" fn view_has_xform(_view: *mut c_void, out: *mut u8) -> i32 {
    unsafe { answer(out, 0) }
}

unsafe extern "C" fn plugin_flag_off(_plugin: i32, out: *mut u8) -> i32 {
    unsafe { answer(out, 0) }
}

unsafe extern "C" fn lut_interpolation(_plugin: i32, out: *mut u16) -> i32 {
    unsafe { answer(out, 0) }
}

unsafe extern "C" fn graphics_white(_plugin: i32, out: *mut u16) -> i32 {
    unsafe { answer(out, GRAPHICS_WHITE_NITS) }
}

#[repr(C)]
pub struct ColorSettingsSuite {
    pub get_blending_tables: Refuse,
    pub does_view_have_color_space_xform: unsafe extern "C" fn(*mut c_void, *mut u8) -> i32,
    pub xform_working_to_view_color_space: Refuse,
    pub get_new_working_space_color_profile: Refuse,
    pub get_new_color_profile_from_icc_profile: Refuse,
    pub get_new_icc_profile_from_color_profile: Refuse,
    pub get_new_color_profile_description: Refuse,
    pub dispose_color_profile: Refuse,
    pub get_color_profile_approximate_gamma: Refuse,
    pub is_rgb_color_profile: Refuse,
    pub set_working_color_space: Refuse,
    pub is_ocio_color_management_used: unsafe extern "C" fn(i32, *mut u8) -> i32,
    pub get_ocio_configuration_file: Refuse,
    pub get_ocio_configuration_file_path: Refuse,
    pub get_ocio_working_color_space: Refuse,
    pub get_ocio_display_color_space: Refuse,
    pub is_color_space_aware_effects_enabled: unsafe extern "C" fn(i32, *mut u8) -> i32,
    pub get_lut_interpolation_method: unsafe extern "C" fn(i32, *mut u16) -> i32,
    pub get_graphics_white_luminance: unsafe extern "C" fn(i32, *mut u16) -> i32,
    pub get_working_color_space_id: Refuse,
}

pub static COLOR_SETTINGS: ColorSettingsSuite = ColorSettingsSuite {
    get_blending_tables: refuse,
    does_view_have_color_space_xform: view_has_xform,
    xform_working_to_view_color_space: refuse,
    get_new_working_space_color_profile: refuse,
    get_new_color_profile_from_icc_profile: refuse,
    get_new_icc_profile_from_color_profile: refuse,
    get_new_color_profile_description: refuse,
    dispose_color_profile: refuse,
    get_color_profile_approximate_gamma: refuse,
    is_rgb_color_profile: refuse,
    set_working_color_space: refuse,
    is_ocio_color_management_used: plugin_flag_off,
    get_ocio_configuration_file: refuse,
    get_ocio_configuration_file_path: refuse,
    get_ocio_working_color_space: refuse,
    get_ocio_display_color_space: refuse,
    is_color_space_aware_effects_enabled: plugin_flag_off,
    get_lut_interpolation_method: lut_interpolation,
    get_graphics_white_luminance: graphics_white,
    get_working_color_space_id: refuse,
};

#[repr(C)]
pub struct Time {
    pub value: i32,
    pub scale: u32,
}

unsafe extern "C" fn convert_effect_to_comp_time(_effect: Ref, time: i32, scale: u32, out: *mut Time) -> i32 {
    if scale == 0 {
        return A_ERR_PARAMETER;
    }
    unsafe { answer(out, Time { value: time, scale }) }
}

unsafe extern "C" fn get_effect_camera(_effect: Ref, _time: *const Time, camera: *mut *mut c_void) -> i32 {
    unsafe { answer(camera, std::ptr::null_mut()) }
}

#[repr(C)]
pub struct PfInterfaceSuite {
    pub get_effect_layer: Refuse,
    pub get_new_effect_for_effect: Refuse,
    pub convert_effect_to_comp_time: unsafe extern "C" fn(Ref, i32, u32, *mut Time) -> i32,
    pub get_effect_camera: unsafe extern "C" fn(Ref, *const Time, *mut *mut c_void) -> i32,
    pub get_effect_camera_matrix: Refuse,
}

pub static PF_INTERFACE: PfInterfaceSuite = PfInterfaceSuite {
    get_effect_layer: refuse,
    get_new_effect_for_effect: refuse,
    convert_effect_to_comp_time,
    get_effect_camera,
    get_effect_camera_matrix: refuse,
};
