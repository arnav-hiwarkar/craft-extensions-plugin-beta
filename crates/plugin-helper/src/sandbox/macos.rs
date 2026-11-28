#![allow(unsafe_code)]

use std::io;
use std::path::Path;

pub(crate) fn apply(_: &Path, _: &Path, first_closed: i32) -> Result<Option<String>, String> {
    // SAFETY: the helper has started, and getdtablesize takes no arguments.
    let limit = unsafe { libc::getdtablesize() };
    if limit < 0 {
        return Err(format!("reading the helper descriptor limit: {}", io::Error::last_os_error()));
    }
    for fd in first_closed..limit {
        // SAFETY: the launcher reserved stdin, stdout, stderr and the lane sockets below `first_closed`. Higher descriptors are unused by the helper.
        unsafe { libc::close(fd) };
    }
    Ok(None)
}
