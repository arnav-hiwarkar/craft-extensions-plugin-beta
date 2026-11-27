use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use craft_plugin::Pixel;
use craft_plugin_helper::wire::{self, Kind};
use serde::de::DeserializeOwned;

use super::pixels::Pixels;
use super::serve::{self, HostCx};
use crate::cache::BUDGET;
use crate::plugin::{Io, PluginError};
use crate::registry::{Bundle, Refusal};

const CRASH_LIMIT: u8 = 4;
const QUARANTINED: &str = "its native helper stopped four times";
const CANCELLATION_POLL: Duration = Duration::from_millis(50);

pub(super) struct Helper {
    bundle: Bundle,
    digest: String,
    verified: OnceLock<()>,
    data: PathBuf,
    protected: Vec<PathBuf>,
    state: Mutex<State>,
    available: Condvar,
}

#[derive(Default)]
struct State {
    process: Option<Process>,
    crashes: u8,
    owner: Option<ThreadId>,
    task_waiting: bool,
}

impl Helper {
    pub fn new(bundle: &Bundle, digest: &str, data: &Path, protected: &[PathBuf]) -> Self {
        Self {
            bundle: bundle.clone(),
            digest: digest.to_string(),
            verified: OnceLock::new(),
            data: data.to_path_buf(),
            protected: protected.to_vec(),
            state: Mutex::default(),
            available: Condvar::new(),
        }
    }

    pub fn failure(&self) -> Option<String> {
        (self.state.lock().ok()?.crashes >= CRASH_LIMIT).then(|| Refusal::Quarantined(QUARANTINED.into()).to_string())
    }

    pub fn call(
        &self,
        request: &[u8],
        pixels: Io<'_>,
        cx: &mut HostCx<'_>,
        budget: Duration,
        cancelled: Option<&dyn Fn() -> bool>,
    ) -> Result<Vec<u8>, PluginError> {
        let mut lease = self.acquire(cancelled, budget)?;
        let deadline = || Instant::now().checked_add(budget).ok_or_else(|| PluginError::Protocol("invalid helper deadline".into()));
        let result = (|| {
            if lease.process.is_none() {
                let mut process = self.spawn()?;
                let warning = process.ready(deadline()?, cancelled)?;
                if let Some(warning) = warning {
                    cx.plugin.journal.push(craft_plugin::LogLevel::Warn, warning);
                }
                lease.process = Some(process);
            }
            let process = lease.process.as_mut().ok_or_else(|| PluginError::Trap("the helper is unavailable".into()))?;
            process.exchange(request, pixels, cx, deadline()?, cancelled, self)
        })();
        if let Err(error) = &result {
            lease.process.take();
            lease.crashed = matches!(error, PluginError::Trap(_));
        }
        result
    }

    fn acquire(&self, cancelled: Option<&dyn Fn() -> bool>, budget: Duration) -> Result<Lease<'_>, PluginError> {
        let (owner, started) = (thread::current().id(), Instant::now());
        let mut state = self.state.lock().map_err(|_| stopped())?;
        loop {
            if cancelled.is_some_and(|check| check()) {
                return Err(PluginError::Cancelled);
            }
            if state.crashes >= CRASH_LIMIT {
                return Err(PluginError::Refused(Refusal::Quarantined(QUARANTINED.into())));
            }
            match state.owner {
                None => {
                    state.owner = Some(owner);
                    return Ok(Lease { helper: self, process: state.process.take(), crashed: false });
                }
                Some(active) if active == owner => return Err(PluginError::Failed("the native plugin is already serving this thread".into())),
                Some(_) if state.task_waiting => return Err(PluginError::Failed("the native plugin's task is waiting for the app".into())),
                Some(_) => {
                    let left = budget.saturating_sub(started.elapsed());
                    if left.is_zero() {
                        return Err(PluginError::Failed("the native plugin is busy".into()));
                    }
                    let wait = if cancelled.is_some() { left.min(CANCELLATION_POLL) } else { left };
                    state = self.available.wait_timeout(state, wait).map_err(|_| stopped())?.0;
                }
            }
        }
    }

    fn spawn(&self) -> Result<Process, PluginError> {
        crate::measure::add(|live| &live.helper_spawns, 1);
        if self.verified.get().is_none() {
            self.bundle.entry_if_unchanged(&self.digest).map_err(PluginError::Load)?;
            let _ = self.verified.set(());
        }
        let entry = self.bundle.entry_path().map_err(|error| PluginError::Load(error.to_string()))?;
        let plugins = self.bundle.roots().map(|roots| roots.plugins.as_path());
        let (entry, bundle, data) = paths(&entry, &self.bundle.dir, &self.data, &self.protected, plugins).map_err(load_error)?;
        let helper = executable()?;
        let (socket, child_socket) = UnixStream::pair().map_err(load_error)?;
        let mut command = sandboxed_command(&helper, &bundle, &data);
        let child = command
            .arg("--craft-plugin-helper")
            .args([&entry, &bundle, &data])
            .arg(std::process::id().to_string())
            .env_clear()
            .current_dir(&data)
            .stdin(Stdio::from(OwnedFd::from(child_socket)))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| PluginError::Load(format!("{}: {error}", helper.display())))?;
        Ok(Process { socket, child })
    }

    fn waiting_for_task_host(&self, waiting: bool) {
        if let Ok(mut state) = self.state.lock() {
            state.task_waiting = waiting;
            self.available.notify_all();
        }
    }
}

fn paths(entry: &Path, bundle: &Path, data: &Path, protected: &[PathBuf], plugins: Option<&Path>) -> io::Result<(PathBuf, PathBuf, PathBuf)> {
    std::fs::create_dir_all(data)?;
    let (entry, bundle, data) = (entry.canonicalize()?, bundle.canonicalize()?, data.canonicalize()?);
    if !entry.starts_with(&bundle) || bundle.starts_with(&data) || data.starts_with(&bundle) {
        return Err(wire::invalid("the helper needs a library inside its bundle and a separate data folder"));
    }
    let plugins = plugins.map(serve::canonical_target).transpose()?;
    for protected in protected {
        let protected = serve::canonical_target(protected)?;
        let designated = plugins.as_ref() == Some(&protected);
        let inside = |path: &Path| designated && path != protected && path.starts_with(&protected);
        let overlaps = |path: &Path| path.starts_with(&protected) || protected.starts_with(path);
        if (!inside(&data) && overlaps(&data)) || (protected != bundle && !inside(&bundle) && overlaps(&bundle)) {
            return Err(wire::invalid("the native helper's folders overlap a protected app path"));
        }
    }
    Ok((entry, bundle, data))
}

fn executable() -> Result<PathBuf, PluginError> {
    let path = match std::env::var_os("CRAFT_PLUGIN_HELPER") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe().map_err(load_error)?.with_file_name("craft-plugin-helper"),
    };
    path.canonicalize().map_err(|error| PluginError::Load(format!("{}: {error}", path.display())))
}

#[cfg(target_os = "linux")]
fn sandboxed_command(helper: &Path, _: &Path, _: &Path) -> Command {
    Command::new(helper)
}

#[cfg(target_os = "macos")]
const PROFILE: &str = r#"
(version 1)
(deny default)
(allow sysctl-read)
(allow file-read* (literal "/"))
(allow process-exec (literal (param "HELPER")))
(allow file-read* file-map-executable (literal (param "HELPER")))
(allow file-read* file-map-executable (subpath "/usr/lib") (subpath "/System/Library") (subpath (param "BUNDLE")))
(allow file-read* file-write* (subpath (param "DATA")))
"#;

#[cfg(target_os = "macos")]
fn sandboxed_command(helper: &Path, bundle: &Path, data: &Path) -> Command {
    use std::ffi::OsString;
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", PROFILE]);
    for (key, path) in [("HELPER=", helper), ("BUNDLE=", bundle), ("DATA=", data)] {
        let mut param = OsString::from(key);
        param.push(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
        command.arg("-D").arg(param);
    }
    command.arg(helper);
    command
}

struct Lease<'a> {
    helper: &'a Helper,
    process: Option<Process>,
    crashed: bool,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut state = self.helper.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.owner = None;
        state.task_waiting = false;
        if self.crashed {
            state.crashes += 1;
            if state.crashes == CRASH_LIMIT
                && let Err(error) = self.helper.bundle.quarantine(QUARANTINED)
            {
                log::error!("could not quarantine plugin {}: {error}", self.helper.bundle.manifest.id);
            }
        }
        if !thread::panicking() {
            state.process = self.process.take();
        }
        self.helper.available.notify_all();
    }
}

struct Process {
    socket: UnixStream,
    child: Child,
}

impl Process {
    fn ready(&mut self, deadline: Instant, cancelled: Option<&dyn Fn() -> bool>) -> Result<Option<String>, PluginError> {
        let mut socket = Timed { socket: &self.socket, deadline, cancelled };
        let header = wire::read_header(&mut socket).map_err(call_error)?;
        if header.bulk != 0 {
            return Err(call_error(wire::invalid("unexpected startup data")));
        }
        let body = wire::read_bytes(&mut socket, header.json).map_err(call_error)?;
        match header.kind {
            Kind::Ready => decode(&body),
            Kind::LoadError => Err(PluginError::Load(decode(&body)?)),
            _ => Err(call_error(wire::invalid("expected a helper startup reply"))),
        }
    }

    fn exchange(
        &mut self,
        request: &[u8],
        pixels: Io<'_>,
        cx: &mut HostCx<'_>,
        deadline: Instant,
        cancelled: Option<&dyn Fn() -> bool>,
        helper: &Helper,
    ) -> Result<Vec<u8>, PluginError> {
        let mut socket = Timed { socket: &self.socket, deadline, cancelled };
        let mut pixels = Pixels::from(pixels);
        let payload = pixels.parts(true).0.map(bytemuck::cast_slice::<Pixel, u8>);
        let result: usize = payload.iter().map(|part| part.len()).sum();
        wire::write_message(&mut socket, Kind::Call, request, &payload).map_err(call_error)?;
        loop {
            let header = wire::read_header(&mut socket).map_err(call_error)?;
            match header.kind {
                Kind::Reply if header.bulk == result => {
                    let reply = wire::read_bytes(&mut socket, header.json).map_err(call_error)?;
                    receive_pixels(&mut socket, result, pixels.written(&reply)).map_err(call_error)?;
                    return Ok(reply);
                }
                Kind::HostCall if header.bulk <= BUDGET => Self::answer_host(&mut socket, header, cx, helper).map_err(call_error)?,
                _ => return Err(call_error(wire::invalid("unexpected reply from the native helper"))),
            }
        }
    }

    fn answer_host(socket: &mut Timed<'_>, header: wire::Header, cx: &mut HostCx<'_>, helper: &Helper) -> io::Result<()> {
        let request = wire::read_bytes(&mut *socket, header.json)?;
        let (reply, bulk) = match serve::refuse_oversized(&request, header.bulk) {
            Some(refusal) => {
                discard(socket, header.bulk)?;
                refusal
            }
            None => {
                let bulk = wire::read_bytes(&mut *socket, header.bulk)?;
                helper.waiting_for_task_host(cx.on_task_thread);
                cx.deadline = Some(socket.deadline);
                let answer = serve::guarded(cx, &request, &bulk);
                helper.waiting_for_task_host(false);
                socket.deadline =
                    socket.deadline.checked_add(std::mem::take(&mut cx.paused)).ok_or_else(|| wire::invalid("invalid helper deadline"))?;
                answer
            }
        };
        wire::write_message(socket, Kind::HostReply, &reply, &[bulk.bytes()])
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}

fn receive_pixels(socket: &mut impl Read, total: usize, written: Option<(usize, &mut [Pixel])>) -> io::Result<()> {
    let Some((first, output)) = written else { return discard(socket, total) };
    let start = first * size_of::<Pixel>();
    let output = bytemuck::cast_slice_mut(output);
    let tail = total.checked_sub(start + output.len()).ok_or_else(|| wire::invalid("the helper's reply is missing pixels"))?;
    discard(socket, start)?;
    let staged = wire::read_bytes(&mut *socket, output.len())?;
    discard(socket, tail)?;
    output.copy_from_slice(&staged);
    Ok(())
}

fn discard(socket: &mut impl Read, len: usize) -> io::Result<()> {
    if io::copy(&mut socket.take(len as u64), &mut io::sink())? != len as u64 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

struct Timed<'a> {
    socket: &'a UnixStream,
    deadline: Instant,
    cancelled: Option<&'a dyn Fn() -> bool>,
}

impl Timed<'_> {
    fn attempt<T>(&self, mut op: impl FnMut(&UnixStream, Duration) -> io::Result<T>) -> io::Result<T> {
        loop {
            if self.cancelled.is_some_and(|check| check()) {
                return Err(io::Error::other(Cancelled));
            }
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let timeout = if self.cancelled.is_some() { left.min(CANCELLATION_POLL) } else { left };
            match op(self.socket, timeout) {
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
                result => return result,
            }
        }
    }
}

impl Read for Timed<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.attempt(|mut socket, timeout| {
            socket.set_read_timeout(Some(timeout))?;
            socket.read(bytes)
        })
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.attempt(|mut socket, timeout| {
            socket.set_write_timeout(Some(timeout))?;
            socket.write(bytes)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the native plugin call was cancelled")]
struct Cancelled;

fn call_error(error: io::Error) -> PluginError {
    if error.get_ref().is_some_and(|error| error.is::<Cancelled>()) {
        PluginError::Cancelled
    } else if error.kind() == io::ErrorKind::TimedOut {
        PluginError::Trap("the native helper exceeded its time limit".into())
    } else {
        PluginError::Trap(format!("the native helper disconnected: {error}"))
    }
}

fn load_error(error: io::Error) -> PluginError {
    PluginError::Load(error.to_string())
}

fn stopped() -> PluginError {
    PluginError::Trap("the native helper state is unavailable".into())
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, PluginError> {
    serde_json::from_slice(bytes).map_err(|_| call_error(wire::invalid("malformed helper startup reply")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_designated_plugins_root_may_hold_the_helper_folders() {
        let suite = tempfile::tempdir().unwrap();
        let (plugins, apps) = (suite.path().join("plugins"), suite.path().join("apps"));
        let bundle = plugins.join("glow");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(bundle.join("glow.so"), b"").unwrap();
        let entry = bundle.join("glow.so");
        let data = plugins.join(".data/glow");
        assert!(paths(&entry, &bundle, &data, &[plugins.clone(), apps.clone()], Some(&plugins)).is_ok());
        let refused = "the native helper's folders overlap a protected app path";
        let undesignated = paths(&entry, &bundle, &data, std::slice::from_ref(&plugins), None).unwrap_err();
        assert_eq!(undesignated.to_string(), refused);
        let ancestor = paths(&entry, &bundle, &data, &[suite.path().to_path_buf()], Some(&plugins)).unwrap_err();
        assert_eq!(ancestor.to_string(), refused);
        let in_apps = paths(&entry, &bundle, &apps.join("effectcraft/data"), std::slice::from_ref(&apps), Some(&plugins)).unwrap_err();
        assert_eq!(in_apps.to_string(), refused);
    }
}
