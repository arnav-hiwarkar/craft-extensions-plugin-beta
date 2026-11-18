use crate::launch::{Confinement, Consent, Launch, LaunchError};
use crate::runtime::wire::Wire;
use craft_ext_core::contract::Provided;
use craft_ext_core::id::{AppId, ExtensionId};
use craft_ext_core::version::Version;
use craft_ext_ipc::{EngineKind, Error as IpcError, Fault, Level, Message, PROTOCOL, Reader};
use craft_ext_store::Store;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

pub const STRIKES: usize = 3;
pub const STRIKE_WINDOW: Duration = Duration::from_secs(60);
pub const STARTUP: Duration = Duration::from_secs(5);
pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(1);
pub const HEARTBEAT_LIMIT: Duration = Duration::from_secs(3);
pub const JOURNAL: usize = 64;
pub const QUARANTINE_REASON: &str = "crashed 3 times in 60 s";
const TICK: Duration = Duration::from_millis(100);
const LOG_BYTES: usize = 300;
const INVALID: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    UiEvent,
    Command,
    Hook,
    RenderTile,
}

impl Context {
    pub const fn deadline(self) -> Duration {
        match self {
            Self::UiEvent => Duration::from_secs(2),
            Self::Command => Duration::from_secs(30),
            Self::Hook => Duration::from_millis(50),
            Self::RenderTile => Duration::from_secs(5),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub id: ExtensionId,
    pub version: Version,
}

#[derive(Clone, Debug)]
pub enum Process {
    Worker { engine: EngineKind, manifest: Vec<u8>, archive: Vec<u8> },
    Host { exe: PathBuf, folders: Vec<PathBuf> },
    Native { exe: PathBuf },
}

#[derive(Clone, Debug)]
pub struct Plugin {
    pub key: Key,
    pub package: PathBuf,
    pub data: PathBuf,
    pub process: Process,
}

pub trait Serve: Send + Sync {
    fn serve(&self, plugin: &Key, method: &str, args: &[u8]) -> Result<Vec<u8>, Fault>;
}

pub struct Config {
    pub worker: PathBuf,
    pub store: Store,
    pub app: AppId,
    pub provided: Provided,
    pub serve: Arc<dyn Serve>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    Exited(String),
    Overrun(Context),
    Unresponsive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crash {
    pub key: Key,
    pub pid: u32,
    pub cause: Cause,
    pub log: Option<String>,
    pub at: SystemTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Active {
    pub key: Key,
    pub pid: u32,
    pub spare: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Launch(LaunchError),
    Store(String),
    Quarantined,
    NoConsent,
    Stopped,
    Crashed,
    Overrun(Context),
    Fault(Fault),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Launch(e) => e.fmt(f),
            Self::Store(e) => write!(f, "the plugin store could not be read: {e}"),
            Self::Quarantined => f.write_str("this plugin crashed too often and stays stopped until it is turned back on"),
            Self::NoConsent => f.write_str("this plugin runs its own program and needs full access, which has not been granted"),
            Self::Stopped => f.write_str("plugins are stopped"),
            Self::Crashed => f.write_str("the plugin process ended"),
            Self::Overrun(context) => write!(f, "the plugin took longer than {:?} for a {context:?} call and was stopped", context.deadline()),
            Self::Fault(fault) => write!(f, "{} ({})", fault.message, fault.code),
        }
    }
}

impl std::error::Error for Error {}

pub struct Supervisor {
    inner: Arc<Inner>,
}

struct Inner {
    config: Config,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    workers: BTreeMap<Key, Arc<Shared>>,
    spare: Option<Arc<Shared>>,
    strikes: BTreeMap<Key, VecDeque<Instant>>,
    held: BTreeSet<Key>,
    journal: VecDeque<Crash>,
    halted: bool,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Crash,
    Overrun(Context),
    Unresponsive,
    Retired,
}

enum Reply {
    Done(Result<Vec<u8>, Fault>),
    Progress,
}

struct Beat {
    seq: u64,
    waiting: Option<(u64, Instant)>,
    last: Instant,
}

struct Shared {
    key: Key,
    pid: u32,
    child: Mutex<Child>,
    outbox: Sender<Message>,
    pending: Mutex<Option<(u64, Sender<Reply>)>>,
    end: Mutex<Option<End>>,
    loaded: AtomicBool,
    beat: Mutex<Beat>,
    log: Mutex<Option<String>>,
    turn: Mutex<()>,
    next_call: AtomicU64,
}

impl Shared {
    fn alive(&self) -> bool {
        lock(&self.end).is_none()
    }

    fn kill(&self, end: End) {
        lock(&self.end).get_or_insert(end);
        let _ = lock(&self.child).kill();
    }

    fn failure(&self) -> Error {
        match *lock(&self.end) {
            Some(End::Retired) => Error::Stopped,
            Some(End::Overrun(context)) => Error::Overrun(context),
            _ => Error::Crashed,
        }
    }

    fn finish(&self, id: u64, result: Result<Vec<u8>, Fault>) {
        let mut pending = lock(&self.pending);
        if pending.as_ref().is_some_and(|(waiting, _)| *waiting == id)
            && let Some((_, tx)) = pending.take()
        {
            let _ = tx.send(Reply::Done(result));
        }
    }

    fn load(&self, process: &Process, config: &Config) {
        match process {
            Process::Worker { engine, manifest, archive } => {
                let _ = self.outbox.send(Message::Load { engine: *engine, manifest: manifest.clone(), package: archive.clone() });
            }
            Process::Native { .. } => {
                let hello = serde_json::json!({ "app": config.app.as_str(), "contracts": config.provided.contracts });
                let _ = self.outbox.send(Message::Event { name: "hello".to_owned(), payload: Wire::Json.encode(&hello) });
            }
            Process::Host { .. } => {}
        }
        self.loaded.store(true, Ordering::Release);
    }
}

impl Supervisor {
    pub fn new(config: Config) -> Supervisor {
        let inner = Arc::new(Inner { config, state: Mutex::new(State::default()) });
        let watched = Arc::downgrade(&inner);
        let _ = thread::Builder::new().name("craft-ext-watchdog".into()).spawn(move || watchdog(&watched));
        Supervisor { inner }
    }

    pub fn prewarm(&self, plugin: &Plugin) -> Result<u32, Error> {
        let (epoch, launch) = self.inner.admit(plugin)?;
        let worker = self.inner.start(&plugin.key, &launch)?;
        let mut state = lock(&self.inner.state);
        if state.halted || state.epoch != epoch {
            drop(state);
            worker.kill(End::Retired);
            return Err(Error::Stopped);
        }
        if let Some(old) = state.spare.replace(Arc::clone(&worker)) {
            old.kill(End::Retired);
        }
        Ok(worker.pid)
    }

    pub fn event(&self, plugin: &Plugin, name: &str, payload: &[u8]) -> Result<(), Error> {
        let worker = self.inner.worker_for(plugin)?;
        worker.outbox.send(Message::Event { name: name.to_owned(), payload: payload.to_vec() }).map_err(|_| worker.failure())
    }

    pub fn call(&self, plugin: &Plugin, context: Context, method: &str, args: &[u8]) -> Result<Vec<u8>, Error> {
        let worker = self.inner.worker_for(plugin)?;
        let _turn = lock(&worker.turn);
        let id = worker.next_call.fetch_add(1, Ordering::Relaxed);
        let (tx, replies) = mpsc::channel();
        *lock(&worker.pending) = Some((id, tx));
        if !worker.alive() || worker.outbox.send(Message::Call { id, method: method.to_owned(), args: args.to_vec() }).is_err() {
            return Err(worker.failure());
        }
        let mut deadline = Instant::now() + context.deadline();
        loop {
            match replies.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Reply::Done(result)) => return result.map_err(Error::Fault),
                Ok(Reply::Progress) if context == Context::Command => deadline = Instant::now() + context.deadline(),
                Ok(Reply::Progress) => {}
                Err(RecvTimeoutError::Timeout) => {
                    worker.kill(End::Overrun(context));
                    return Err(worker.failure());
                }
                Err(RecvTimeoutError::Disconnected) => return Err(worker.failure()),
            }
        }
    }

    pub fn stop_all(&self) {
        let killed: Vec<Arc<Shared>> = {
            let mut state = lock(&self.inner.state);
            state.halted = true;
            state.epoch += 1;
            let spare = state.spare.take();
            std::mem::take(&mut state.workers).into_values().chain(spare).collect()
        };
        killed.iter().for_each(|worker| worker.kill(End::Retired));
    }

    pub fn resume(&self) {
        lock(&self.inner.state).halted = false;
    }

    pub fn journal(&self) -> Vec<Crash> {
        lock(&self.inner.state).journal.iter().cloned().collect()
    }

    pub fn active(&self) -> Vec<Active> {
        let state = lock(&self.inner.state);
        let running = state.workers.values().map(|w| (w, false));
        running
            .chain(state.spare.iter().map(|w| (w, true)))
            .filter(|(w, _)| w.alive())
            .map(|(w, spare)| Active { key: w.key.clone(), pid: w.pid, spare })
            .collect()
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop_all();
    }
}

impl Inner {
    fn admit(&self, plugin: &Plugin) -> Result<(u64, Launch), Error> {
        let key = &plugin.key;
        let epoch = {
            let state = lock(&self.state);
            if state.halted {
                return Err(Error::Stopped);
            }
            if state.held.contains(key) {
                return Err(Error::Quarantined);
            }
            state.epoch
        };
        let store = self.config.store.state().map_err(|e| Error::Store(e.to_string()))?;
        let setup = store.apps.get(&self.config.app).and_then(|app| app.get(&key.id));
        if setup.and_then(|s| s.quarantine.as_ref()).is_some_and(|q| q.version == key.version) {
            return Err(Error::Quarantined);
        }
        let (exe, confinement) = match &plugin.process {
            Process::Worker { .. } => (self.config.worker.clone(), Confinement::Worker),
            Process::Host { exe, folders } => (exe.clone(), Confinement::Host { folders: folders.clone() }),
            Process::Native { exe } => (exe.clone(), Confinement::Native(setup.and_then(Consent::native_full).ok_or(Error::NoConsent)?)),
        };
        Ok((epoch, Launch { exe, confinement, package: plugin.package.clone(), data: plugin.data.clone() }))
    }

    fn worker_for(self: &Arc<Self>, plugin: &Plugin) -> Result<Arc<Shared>, Error> {
        let key = &plugin.key;
        if let Some(worker) = lock(&self.state).workers.get(key).filter(|w| w.alive()) {
            return Ok(Arc::clone(worker));
        }
        let (epoch, launch) = self.admit(plugin)?;
        let spare = lock(&self.state).spare.take_if(|w| w.key == *key && w.alive());
        let worker = match spare {
            Some(worker) => worker,
            None => self.start(key, &launch)?,
        };
        let mut state = lock(&self.state);
        if state.halted || state.epoch != epoch {
            drop(state);
            worker.kill(End::Retired);
            return Err(Error::Stopped);
        }
        if let Some(existing) = state.workers.get(key).filter(|w| w.alive()).cloned() {
            drop(state);
            worker.kill(End::Retired);
            return Ok(existing);
        }
        state.workers.insert(key.clone(), Arc::clone(&worker));
        drop(state);
        worker.load(&plugin.process, &self.config);
        Ok(worker)
    }

    fn start(self: &Arc<Self>, key: &Key, launch: &Launch) -> Result<Arc<Shared>, Error> {
        let (channel, child) = launch.spawn().map_err(Error::Launch)?;
        let (reader, mut writer) = channel.split();
        let (outbox, queue) = mpsc::channel::<Message>();
        let shared = Arc::new(Shared {
            key: key.clone(),
            pid: child.id(),
            child: Mutex::new(child),
            outbox,
            pending: Mutex::new(None),
            end: Mutex::new(None),
            loaded: AtomicBool::new(false),
            beat: Mutex::new(Beat { seq: 0, waiting: None, last: Instant::now() }),
            log: Mutex::new(None),
            turn: Mutex::new(()),
            next_call: AtomicU64::new(1),
        });
        let sender = Arc::downgrade(&shared);
        let spawned = thread::Builder::new().name("craft-ext-send".into()).spawn(move || {
            while let Ok(message) = queue.recv() {
                match writer.send(&message) {
                    Ok(()) => {}
                    Err(e @ (IpcError::Limit(_) | IpcError::Malformed)) => {
                        if let (Message::Call { id, .. }, Some(shared)) = (&message, sender.upgrade()) {
                            shared.finish(*id, Err(Fault { code: INVALID, message: e.to_string() }));
                        }
                    }
                    Err(_) => return,
                }
            }
        });
        let (ready, hello) = mpsc::sync_channel(1);
        let spawned = spawned.and_then(|_| {
            let (shared, inner) = (Arc::clone(&shared), Arc::downgrade(self));
            thread::Builder::new().name("craft-ext-recv".into()).spawn(move || receive(reader, &shared, &inner, &ready))
        });
        let greeted = spawned.is_ok() && shared.outbox.send(Message::Hello { protocol: PROTOCOL }).is_ok() && hello.recv_timeout(STARTUP) == Ok(true);
        if greeted {
            Ok(shared)
        } else {
            shared.kill(End::Retired);
            Err(Error::Launch(LaunchError::Spawn(format!("the process did not answer hello within {STARTUP:?}"))))
        }
    }

    fn ended(&self, worker: &Arc<Shared>, status: String) {
        let at = Instant::now();
        let quarantine = {
            let mut state = lock(&self.state);
            if state.spare.as_ref().is_some_and(|w| Arc::ptr_eq(w, worker)) {
                state.spare = None;
            }
            if !state.workers.get(&worker.key).is_some_and(|w| Arc::ptr_eq(w, worker)) {
                return;
            }
            state.workers.remove(&worker.key);
            let cause = match lock(&worker.end).unwrap_or(End::Crash) {
                End::Retired => return,
                End::Crash => Cause::Exited(status),
                End::Overrun(context) => Cause::Overrun(context),
                End::Unresponsive => Cause::Unresponsive,
            };
            if state.journal.len() == JOURNAL {
                state.journal.pop_front();
            }
            let log = lock(&worker.log).clone();
            state.journal.push_back(Crash { key: worker.key.clone(), pid: worker.pid, cause, log, at: SystemTime::now() });
            let strikes = state.strikes.entry(worker.key.clone()).or_default();
            strikes.retain(|t| at.duration_since(*t) < STRIKE_WINDOW);
            strikes.push_back(at);
            let quarantine = strikes.len() >= STRIKES;
            if quarantine {
                state.strikes.remove(&worker.key);
                state.held.insert(worker.key.clone());
            }
            quarantine
        };
        if quarantine && self.config.store.quarantine(&self.config.app, &worker.key.id, worker.key.version, QUARANTINE_REASON).is_ok() {
            lock(&self.state).held.remove(&worker.key);
        }
    }

    fn route(&self, worker: &Shared, message: Message) -> bool {
        match message {
            Message::Reply { id, result } => worker.finish(id, result),
            Message::Progress { id, .. } => {
                if let Some((_, tx)) = lock(&worker.pending).as_ref().filter(|(waiting, _)| *waiting == id) {
                    let _ = tx.send(Reply::Progress);
                }
            }
            Message::Heartbeat { seq } => {
                let mut beat = lock(&worker.beat);
                if beat.waiting.is_some_and(|(waiting, _)| waiting == seq) {
                    beat.waiting = None;
                }
            }
            Message::Log { level, text } => {
                if level == Level::Error {
                    *lock(&worker.log) = Some(text.chars().take(LOG_BYTES).collect());
                }
            }
            Message::Call { id, method, args } => {
                let result = self.config.serve.serve(&worker.key, &method, &args);
                let _ = worker.outbox.send(Message::Reply { id, result });
            }
            Message::Release { .. } => {}
            _ => return false,
        }
        true
    }

    fn watch(&self) {
        let workers: Vec<Arc<Shared>> = lock(&self.state).workers.values().filter(|w| w.loaded.load(Ordering::Acquire)).cloned().collect();
        for worker in workers {
            let mut beat = lock(&worker.beat);
            match beat.waiting {
                Some((_, sent)) if sent.elapsed() > HEARTBEAT_LIMIT => {
                    drop(beat);
                    worker.kill(End::Unresponsive);
                }
                None if beat.last.elapsed() >= HEARTBEAT_EVERY => {
                    beat.seq += 1;
                    let now = Instant::now();
                    beat.waiting = Some((beat.seq, now));
                    beat.last = now;
                    let _ = worker.outbox.send(Message::Heartbeat { seq: beat.seq });
                }
                _ => {}
            }
        }
    }
}

fn receive(mut reader: Reader, worker: &Arc<Shared>, inner: &Weak<Inner>, ready: &SyncSender<bool>) {
    let greeted = matches!(reader.recv(), Ok(Message::Hello { protocol }) if protocol == PROTOCOL);
    let _ = ready.send(greeted);
    if greeted {
        serve(&mut reader, worker, inner);
    }
    worker.kill(End::Crash);
    let status = lock(&worker.child).wait().map_or_else(|e| e.to_string(), |s: ExitStatus| s.to_string());
    lock(&worker.pending).take();
    if let Some(inner) = inner.upgrade() {
        inner.ended(worker, status);
    }
}

fn serve(reader: &mut Reader, worker: &Shared, inner: &Weak<Inner>) {
    while let Ok(message) = reader.recv() {
        let Some(inner) = inner.upgrade() else { return };
        if !inner.route(worker, message) {
            return;
        }
    }
}

fn watchdog(inner: &Weak<Inner>) {
    loop {
        thread::sleep(TICK);
        match inner.upgrade() {
            Some(inner) => inner.watch(),
            None => return,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
