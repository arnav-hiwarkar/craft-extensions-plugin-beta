#![allow(unsafe_code)]

use crate::cmd::Entry;
use crate::pipl::{self, Pipl};
use craft_ext_ipc::Fault;
use std::ffi::{CStr, CString, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub const LOAD_FAILED: i32 = -4;

pub struct Library {
    handle: *mut c_void,
    entry: Entry,
    pipl: Pipl,
}

impl Library {
    pub fn open(bundle: &Path) -> Result<Library, Fault> {
        let contents = bundle.join("Contents");
        let pipl = pipl::from_fork(&std::fs::read(resource_fork(&contents)?).map_err(|e| fail(format!("cannot read the PiPL: {e}")))?)
            .map_err(|e| fail(e.to_string()))?;
        let binary = executable(bundle, &contents.join("MacOS"))?;
        let path = CString::new(binary.as_os_str().as_bytes()).map_err(|_| fail("the bundle path holds a NUL".to_owned()))?;
        let symbol = CString::new(pipl.entry.as_str()).map_err(|_| fail("the entry point name holds a NUL".to_owned()))?;
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            return Err(fail(format!("dlopen {}: {}", binary.display(), dl_error())));
        }
        let address = unsafe { libc::dlsym(handle, symbol.as_ptr()) };
        if address.is_null() {
            let message = format!("the bundle exports no {}: {}", pipl.entry, dl_error());
            unsafe { libc::dlclose(handle) };
            return Err(fail(message));
        }
        let entry = unsafe { std::mem::transmute::<*mut c_void, Entry>(address) };
        Ok(Library { handle, entry, pipl })
    }

    pub fn entry(&self) -> Entry {
        self.entry
    }

    pub fn pipl(&self) -> &Pipl {
        &self.pipl
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { libc::dlclose(self.handle) };
    }
}

fn resource_fork(contents: &Path) -> Result<PathBuf, Fault> {
    let resources = contents.join("Resources");
    let entries = std::fs::read_dir(&resources).map_err(|e| fail(format!("{}: {e}", resources.display())))?;
    let mut forks: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rsrc")).collect();
    forks.sort();
    match forks.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(fail(format!("{} holds no .rsrc", resources.display()))),
        _ => Err(fail(format!("{} holds more than one .rsrc", resources.display()))),
    }
}

fn executable(bundle: &Path, macos: &Path) -> Result<PathBuf, Fault> {
    if let Some(named) = bundle.file_stem().map(|stem| macos.join(stem)).filter(|p| p.is_file()) {
        return Ok(named);
    }
    let entries = std::fs::read_dir(macos).map_err(|e| fail(format!("{}: {e}", macos.display())))?;
    let files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    match files.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(fail(format!("{} does not hold exactly one executable", macos.display()))),
    }
}

fn dl_error() -> String {
    let message = unsafe { libc::dlerror() };
    if message.is_null() { "unknown error".to_owned() } else { unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned() }
}

fn fail(message: String) -> Fault {
    Fault { code: LOAD_FAILED, message }
}
