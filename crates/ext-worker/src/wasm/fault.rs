pub use craft_ext_ipc::Fault;

pub const INVALID: i32 = -1;
pub const NOT_FOUND: i32 = -3;
pub const CANCELLED: i32 = -5;
pub const BUDGET: i32 = -6;
pub const INTERNAL: i32 = -7;

pub fn invalid(message: impl Into<String>) -> Fault {
    Fault { code: INVALID, message: message.into() }
}

pub fn budget(message: impl Into<String>) -> Fault {
    Fault { code: BUDGET, message: message.into() }
}

pub fn internal(message: impl Into<String>) -> Fault {
    Fault { code: INTERNAL, message: message.into() }
}
