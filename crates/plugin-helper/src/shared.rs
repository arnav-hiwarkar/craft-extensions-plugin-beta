#![allow(unsafe_code)]

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;

/// Memory mapped by the app and by one helper lane. A call's pixels are staged here instead of crossing the
/// socket; the two sides take turns, the app before sending the call and after its reply, the helper in between.
pub struct Shared {
    at: NonNull<u8>,
    len: usize,
    fd: OwnedFd,
}

// SAFETY: the mapping is owned by this value, and access goes through `&mut self`.
unsafe impl Send for Shared {}

impl Shared {
    /// New zeroed memory of `len` bytes. Pages are reserved lazily, so only the bytes a call touches cost memory.
    pub fn create(len: usize) -> io::Result<Self> {
        let fd = anonymous()?;
        let size = libc::off_t::try_from(len).map_err(io::Error::other)?;
        // SAFETY: the descriptor is a fresh shared memory object owned by `fd`.
        if unsafe { libc::ftruncate(fd.as_raw_fd(), size) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Self::map(fd, len)
    }

    /// Maps `len` bytes of the shared memory object `fd`.
    pub fn map(fd: OwnedFd, len: usize) -> io::Result<Self> {
        if len == 0 {
            return Err(io::Error::other("empty shared memory"));
        }
        // SAFETY: a new read-write shared mapping of an open descriptor; the kernel picks the address.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
        if at == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let at = NonNull::new(at.cast()).ok_or_else(|| io::Error::other("shared memory mapped at null"))?;
        Ok(Self { at, len, fd })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// A descriptor for the same memory, to hand to the helper.
    pub fn share(&self) -> io::Result<OwnedFd> {
        self.fd.try_clone()
    }

    pub fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the mapping is `len` bytes, page aligned, lives as long as `self`, and `&mut self` is the only access
        // on this side while the other process is not between a call and its reply.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.len) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: this unmaps exactly the mapping made in `map`, which no slice outlives.
        unsafe { libc::munmap(self.at.as_ptr().cast(), self.len) };
    }
}

#[cfg(target_os = "linux")]
fn anonymous() -> io::Result<OwnedFd> {
    // SAFETY: the name is a valid C string and the flags ask for a close-on-exec descriptor.
    let fd = unsafe { libc::memfd_create(c"craft-plugin-lane".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: memfd_create returned a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(target_os = "macos")]
fn anonymous() -> io::Result<OwnedFd> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!("/craft-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let name = std::ffi::CString::new(name).map_err(io::Error::other)?;
    // SAFETY: the name is a valid C string; O_EXCL makes this a new object only this process can name.
    let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600 as libc::c_uint) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: shm_open returned a new descriptor that nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: the name is a valid C string; unlinking leaves the object alive while descriptors and mappings exist.
    unsafe { libc::shm_unlink(name.as_ptr()) };
    // SAFETY: fcntl on an owned descriptor with a flag argument.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd)
}
