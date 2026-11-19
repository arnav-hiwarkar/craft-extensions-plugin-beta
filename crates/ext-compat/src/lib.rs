pub const PRELUDES: &[(&str, &str)] = &[
    ("extendscript", include_str!("../js/extendscript/runtime.js")),
    ("extendscript/files", include_str!("../js/extendscript/files.js")),
    ("extendscript/units", include_str!("../js/extendscript/units.js")),
    ("extendscript/xml", include_str!("../js/extendscript/xml.js")),
    ("extendscript/jsxbin", include_str!("jsxbin/decode.js")),
    ("figma", include_str!("../../../sdk/js/figma-compat/figma.js")),
    ("scriptui", include_str!("../js/scriptui/scriptui.js")),
    ("ae", include_str!("../js/ae/ae.js")),
    ("ae/dom", include_str!("../js/ae/dom.js")),
    ("ae/cep", include_str!("../js/ae/cep.js")),
    ("ps", include_str!("../js/ps/ps.js")),
    ("ps/action", include_str!("../js/ps/action.js")),
    ("ps/descriptors", include_str!("../js/ps/descriptors.js")),
    ("ps/dom", include_str!("../js/ps/dom.js")),
    ("uxp", include_str!("../js/uxp/uxp.js")),
    ("uxp/photoshop", include_str!("../js/uxp/photoshop.js")),
];

pub const CEP_PAGE: &str = include_str!("../js/ae/cep-page.js");
