use crate::pipl::{self, FILTER, Pipl};
use crate::refused;
use crate::suites::rosetta;
use craft_ext_ipc::Fault;
use std::ffi::{CStr, CString, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub type Entry = unsafe extern "C" fn(selector: i16, record: *mut c_void, data: *mut isize, result: *mut i16);

pub struct Plugin {
    pub pipl: Pipl,
    pub entry: Entry,
}

pub fn open(bundle: &Path) -> Result<Plugin, Fault> {
    let label = bundle.file_name().map_or_else(|| bundle.display().to_string(), |n| n.to_string_lossy().into_owned());
    let executable = executable(bundle).ok_or_else(|| refused(format!("{label} has no executable in Contents/MacOS")))?;
    let pipl = resources(bundle, &executable).ok_or_else(|| refused(format!("{label} has no PiPL resource")))?.map_err(refused)?;
    if pipl.kind != FILTER {
        let kind = String::from_utf8_lossy(&pipl.kind);
        return Err(refused(format!("{label} is a {kind} plug-in, not a filter (8BFM)")));
    }
    let name = rosetta::entry(&pipl, &label)?;
    let entry = link(&executable, &name).map_err(|e| refused(format!("{label}: {e}")))?;
    Ok(Plugin { pipl, entry })
}

fn executable(bundle: &Path) -> Option<PathBuf> {
    let folder = bundle.join("Contents/MacOS");
    let named = bundle.file_stem().map(|stem| folder.join(stem)).filter(|path| path.is_file());
    named.or_else(|| {
        let mut files = std::fs::read_dir(&folder).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_file());
        let only = files.next()?;
        files.next().is_none().then_some(only)
    })
}

fn resources(bundle: &Path, executable: &Path) -> Option<Result<Pipl, String>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(bundle.join("Contents/Resources"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "rsrc"))
        .collect();
    files.sort();
    files.push(executable.join("..namedfork/rsrc"));
    files.iter().filter_map(|file| std::fs::read(file).ok()).find_map(|bytes| pipl::from_resource_file(&bytes).transpose())
}

fn link(executable: &Path, name: &str) -> Result<Entry, String> {
    let path = CString::new(executable.as_os_str().as_bytes()).map_err(|_| "the executable path holds a NUL byte")?;
    let symbol = CString::new(name).map_err(|_| "the entry point name holds a NUL byte")?;
    let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if library.is_null() {
        return Err(last_error("dlopen"));
    }
    let address = unsafe { libc::dlsym(library, symbol.as_ptr()) };
    if address.is_null() {
        return Err(last_error(&format!("dlsym {name}")));
    }
    Ok(unsafe { std::mem::transmute::<*mut c_void, Entry>(address) })
}

fn last_error(step: &str) -> String {
    let error = unsafe { libc::dlerror() };
    if error.is_null() { format!("{step} failed") } else { format!("{step} failed: {}", unsafe { CStr::from_ptr(error) }.to_string_lossy()) }
}
