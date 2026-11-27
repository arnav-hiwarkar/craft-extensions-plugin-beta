#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::apply;

#[cfg(target_os = "macos")]
pub(crate) fn apply(_: &std::path::Path, _: &std::path::Path, _: i32) -> Result<Option<String>, String> {
    Ok(None)
}
