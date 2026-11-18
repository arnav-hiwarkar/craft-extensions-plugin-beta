use craft_ext_core::permission::Permission;
use craft_ext_ipc::Channel;
use craft_ext_store::state::AppSetup;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const WORKER_PROFILE: &str = include_str!("../../profiles/worker.sb");
const HOST_PROFILE: &str = include_str!("../../profiles/host.sb");
const SANDBOX: &str = "/usr/bin/sandbox-exec";
const CACHE_ENV: &str = "CRAFT_WORKER_CACHE";
pub const CACHE_FOLDER: &str = ".craft-worker-cache";
const PROBE_SHELL: &str = "/bin/bash";
const PROBE_SCRIPT: &str = r#"exec 3<>"/dev/tcp/127.0.0.1/$1" && echo connected; echo x > "$2" && echo outside; echo x > "$3" && echo inside"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Consent(());

impl Consent {
    pub(crate) fn native_full(setup: &AppSetup) -> Option<Consent> {
        (setup.full_access || setup.grants.contains(&Permission::NativeFull)).then_some(Consent(()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confinement {
    Worker,
    Host { folders: Vec<PathBuf> },
    Native(Consent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub exe: PathBuf,
    pub confinement: Confinement,
    pub package: PathBuf,
    pub data: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchError {
    Unsupported,
    Path { path: PathBuf, reason: String },
    SelfTest(String),
    Spawn(String),
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("confined plugin processes are not available on this operating system yet"),
            Self::Path { path, reason } => write!(f, "{}: {reason}", path.display()),
            Self::SelfTest(detail) => write!(f, "the sandbox self-test failed, so no plugin process starts: {detail}"),
            Self::Spawn(reason) => write!(f, "the plugin process did not start: {reason}"),
        }
    }
}

impl std::error::Error for LaunchError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Probe {
    pub connected: bool,
    pub wrote_outside: bool,
    pub wrote_inside: bool,
}

impl Probe {
    fn confined(self) -> Result<(), LaunchError> {
        if !self.connected && !self.wrote_outside && self.wrote_inside { Ok(()) } else { Err(LaunchError::SelfTest(format!("{self:?}"))) }
    }
}

impl Launch {
    pub fn spawn(&self) -> Result<(Channel, Child), LaunchError> {
        let mut command = self.command()?;
        command.stdout(Stdio::null());
        Channel::spawn(&mut command).map_err(|e| LaunchError::Spawn(e.to_string()))
    }

    fn command(&self) -> Result<Command, LaunchError> {
        match &self.confinement {
            Confinement::Native(_) => {
                let mut command = Command::new(real(&self.exe)?);
                command.current_dir(real(&self.data)?);
                Ok(command)
            }
            Confinement::Worker => {
                self_test()?;
                let cache = self.data.join(CACHE_FOLDER);
                fs::create_dir_all(&cache).map_err(|e| LaunchError::Path { path: cache.clone(), reason: e.to_string() })?;
                let mut command = seatbelt(&self.exe, &self.package, &self.data, &[], false)?;
                command.env(CACHE_ENV, real(&cache)?);
                Ok(command)
            }
            Confinement::Host { folders } => {
                self_test()?;
                seatbelt(&self.exe, &self.package, &self.data, folders, true)
            }
        }
    }
}

pub fn self_test() -> Result<(), LaunchError> {
    static RESULT: OnceLock<Result<(), LaunchError>> = OnceLock::new();
    RESULT.get_or_init(|| probe().and_then(Probe::confined)).clone()
}

pub fn probe() -> Result<Probe, LaunchError> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let root = std::env::temp_dir().join(format!("craft-ext-probe-{}-{nonce:x}", std::process::id()));
    let result = probe_in(&root);
    let _ = fs::remove_dir_all(&root);
    result
}

fn probe_in(root: &Path) -> Result<Probe, LaunchError> {
    let (package, data) = (root.join("package"), root.join("data"));
    for dir in [&package, &data] {
        fs::create_dir_all(dir).map_err(|e| LaunchError::Path { path: dir.clone(), reason: e.to_string() })?;
    }
    let (outside, inside) = (real(root)?.join("outside"), real(&data)?.join("inside"));
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| LaunchError::SelfTest(format!("no loopback listener: {e}")))?;
    let port = listener.local_addr().map_err(|e| LaunchError::SelfTest(e.to_string()))?.port();
    let mut command = seatbelt(Path::new(PROBE_SHELL), &package, &data, &[], false)?;
    command.args(["-c", PROBE_SCRIPT, "probe"]).arg(port.to_string()).arg(&outside).arg(&inside).stdin(Stdio::null()).stderr(Stdio::null());
    let output = command.output().map_err(|e| LaunchError::SelfTest(format!("the probe did not run: {e}")))?;
    let said = String::from_utf8_lossy(&output.stdout);
    listener.set_nonblocking(true).map_err(|e| LaunchError::SelfTest(e.to_string()))?;
    Ok(Probe {
        connected: said.contains("connected") || listener.accept().is_ok(),
        wrote_outside: said.contains("outside") || outside.exists(),
        wrote_inside: said.contains("inside") && inside.exists(),
    })
}

fn seatbelt(exe: &Path, package: &Path, data: &Path, folders: &[PathBuf], host: bool) -> Result<Command, LaunchError> {
    if !cfg!(target_os = "macos") || !Path::new(SANDBOX).exists() {
        return Err(LaunchError::Unsupported);
    }
    let exe = real(exe)?;
    let mut profile = WORKER_PROFILE.to_owned();
    let mut command = Command::new(SANDBOX);
    command.env_clear();
    for (key, path) in [("EXE", exe.clone()), ("PACKAGE", real(package)?), ("DATA", real(data)?)] {
        command.arg("-D").arg(define(key, &path));
    }
    if host {
        profile.push_str(HOST_PROFILE);
    }
    for (i, folder) in folders.iter().enumerate() {
        let key = format!("FOLDER_{i}");
        profile.push_str(&format!("(allow file-read* (subpath (param \"{key}\")))\n"));
        command.arg("-D").arg(define(&key, &real(folder)?));
    }
    command.arg("-p").arg(profile).arg(&exe);
    Ok(command)
}

fn define(key: &str, path: &Path) -> OsString {
    let mut define = OsString::from(format!("{key}="));
    define.push(path.as_os_str());
    define
}

fn real(path: &Path) -> Result<PathBuf, LaunchError> {
    fs::canonicalize(path).map_err(|e| LaunchError::Path { path: path.to_owned(), reason: e.to_string() })
}
