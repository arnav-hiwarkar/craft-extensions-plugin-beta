pub const PRELUDES: &[(&str, &str)] = &[
    ("extendscript", include_str!("../js/extendscript/runtime.js")),
    ("extendscript/files", include_str!("../js/extendscript/files.js")),
    ("extendscript/units", include_str!("../js/extendscript/units.js")),
    ("extendscript/xml", include_str!("../js/extendscript/xml.js")),
    ("extendscript/jsxbin", include_str!("jsxbin/decode.js")),
    ("figma", include_str!("../../../sdk/js/figma-compat/figma.js")),
    ("scriptui", include_str!("../js/scriptui/scriptui.js")),
];
