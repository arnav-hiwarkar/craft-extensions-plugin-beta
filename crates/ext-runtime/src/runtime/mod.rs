mod inbox;
mod load;
pub(crate) mod wire;

pub use inbox::Wake;

use crate::caller::{Acting, Identity};
use crate::gate::{self, Activity, Caller, Cx, Grants};
use crate::host::{AppHost, Code, OpError};
use crate::services::Services;
use crate::supervisor::{self, Config, Context, Crash, Key, Supervisor};
use crate::txn::Txn;
use craft_ext_core::id::{AppId, ExtensionId};
use craft_ext_core::manifest::v2::Kind;
use craft_ext_core::permission::Permission;
use craft_ext_core::version::Version;
use craft_ext_ipc::Fault;
use craft_ext_store::Store;
use craft_ext_store::view::GrantView;
use inbox::{Answer, Inbound, Inbox, Job};
use load::{Loaded, Problems};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use wire::Wire;

pub const BUDGET: Duration = Duration::from_millis(2);
pub const SAFE_MODE_ENV: &str = "CRAFT_SAFE_MODE";

pub fn safe_mode(requested: bool) -> bool {
    requested || std::env::var_os(SAFE_MODE_ENV).is_some_and(|value| value == "1")
}

impl Grants for GrantView {
    fn generation(&self, plugin: &ExtensionId) -> u64 {
        GrantView::generation(self, plugin)
    }

    fn allowed(&self, plugin: &ExtensionId, permission: &Permission) -> bool {
        GrantView::allowed(self, plugin, permission)
    }

    fn live(&self, plugin: &ExtensionId, version: Version) -> bool {
        !self.stopped(plugin, version)
    }
}

pub struct Options {
    pub store: PathBuf,
    pub app: AppId,
    pub worker: PathBuf,
    pub safe_mode: bool,
    pub wake: Wake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Command,
    UiEvent,
    Tool,
    Hook,
}

impl ActionKind {
    fn name(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::UiEvent => "ui",
            Self::Tool => "tool",
            Self::Hook => "hook",
        }
    }

    fn serves(self, kind: Kind) -> bool {
        match self {
            Self::Command => kind == Kind::Command,
            Self::Tool => kind == Kind::Tool,
            Self::Hook => kind == Kind::Hook,
            Self::UiEvent => matches!(kind, Kind::Command | Kind::Panel | Kind::Window | Kind::Overlay | Kind::Tool | Kind::Menu),
        }
    }

    fn context(self) -> Context {
        match self {
            Self::Command => Context::Command,
            Self::UiEvent | Self::Tool => Context::UiEvent,
            Self::Hook => Context::Hook,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contribution {
    pub plugin: ExtensionId,
    pub id: String,
    pub label: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub plugin: ExtensionId,
    pub contribution: String,
    pub kind: ActionKind,
    pub payload: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ActionId(u64);

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub action: ActionId,
    pub plugin: ExtensionId,
    pub label: String,
    pub result: Result<Value, OpError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub ran: usize,
    pub waiting: usize,
    pub repaint: bool,
}

struct Running {
    caller: Caller,
    contribution: String,
    wire: Wire,
    txn: Txn,
}

pub struct Runtime<A: AppHost> {
    host: A,
    store: Store,
    app: AppId,
    view: GrantView,
    safe_mode: bool,
    supervisor: Arc<Supervisor>,
    inbox: Arc<Inbox>,
    inbound: Receiver<Inbound>,
    queue: VecDeque<Inbound>,
    plugins: BTreeMap<ExtensionId, Loaded>,
    problems: Problems,
    lanes: BTreeMap<Key, Sender<Job>>,
    actions: BTreeMap<u64, Running>,
    next: u64,
    outcomes: Vec<Outcome>,
    activity: Activity,
    services: Services,
}

impl<A: AppHost> Runtime<A> {
    pub fn new(host: A, options: Options) -> Result<Runtime<A>, OpError> {
        let view = GrantView::open(&options.store, options.app.clone())
            .map_err(|e| OpError::new(Code::Internal, format!("the plugin store could not be read: {e}")))?;
        let store = Store::at(&options.store);
        let safe_mode = safe_mode(options.safe_mode);
        let (plugins, problems) = if safe_mode { Default::default() } else { load::load(&store, &view, &options.app) };
        let services = Services::open(&options.store.join("files").join(format!("{}.json", options.app.as_str())))?;
        let (inbox, inbound) = Inbox::new(options.wake);
        let serve: Arc<dyn supervisor::Serve> = inbox.clone();
        let provided = host.provided();
        let supervisor = Arc::new(Supervisor::new(Config { worker: options.worker, store: store.clone(), app: options.app.clone(), provided, serve }));
        Ok(Runtime {
            host,
            store,
            app: options.app,
            view,
            safe_mode,
            supervisor,
            inbox,
            inbound,
            queue: VecDeque::new(),
            plugins,
            problems,
            lanes: BTreeMap::new(),
            actions: BTreeMap::new(),
            next: 1,
            outcomes: Vec::new(),
            activity: Activity::default(),
            services,
        })
    }

    pub fn host(&self) -> &A {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut A {
        &mut self.host
    }

    pub fn safe_mode(&self) -> bool {
        self.safe_mode
    }

    pub fn contributions(&self) -> Vec<Contribution> {
        self.plugins
            .iter()
            .flat_map(|(plugin, loaded)| {
                loaded.contributions.iter().map(|(id, (label, kind))| Contribution {
                    plugin: plugin.clone(),
                    id: id.clone(),
                    label: label.clone(),
                    kind: *kind,
                })
            })
            .collect()
    }

    pub fn problems(&self) -> &[(ExtensionId, String)] {
        &self.problems
    }

    pub fn activity(&self) -> &Activity {
        &self.activity
    }

    pub fn journal(&self) -> Vec<Crash> {
        self.supervisor.journal()
    }

    pub fn outcomes(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.outcomes)
    }

    pub fn dispatch(&mut self, action: Action) -> Result<ActionId, OpError> {
        let loaded = self.plugins.get(&action.plugin).ok_or_else(|| OpError::not_found(&format!("plugin {}", action.plugin.as_str())))?;
        let (label, kind) =
            loaded.contributions.get(&action.contribution).ok_or_else(|| OpError::not_found(&format!("contribution {}", action.contribution)))?;
        if !action.kind.serves(*kind) {
            return Err(OpError::invalid(format!("{} is not a contribution that takes {} actions", action.contribution, action.kind.name())));
        }
        let key = loaded.plugin.key.clone();
        if !Grants::live(&self.view, &key.id, key.version) {
            return Err(OpError::denied("this plugin has been turned off"));
        }
        let label = format!("{label} · {}", loaded.name);
        let caller = Caller {
            plugin: key.id.clone(),
            version: key.version,
            label: label.clone(),
            declared: Arc::clone(&loaded.declared),
            generation: self.view.generation(&key.id),
        };
        let (method, args) = match loaded.wire {
            Wire::Json => ("run".to_owned(), json!({ "contribution": action.contribution, "kind": action.kind.name(), "payload": action.payload })),
            Wire::Cbor => (action.contribution.clone(), action.payload),
        };
        let job = Job { action: self.next, context: action.kind.context(), method, args: loaded.wire.encode(&args) };
        let wire = loaded.wire;
        let lane = match self.lanes.get(&key) {
            Some(lane) => lane.clone(),
            None => {
                let lane = inbox::lane(&self.supervisor, &self.inbox, loaded.plugin.clone())
                    .ok_or_else(|| OpError::new(Code::Internal, "the plugin lane could not start"))?;
                self.lanes.insert(key, lane.clone());
                lane
            }
        };
        let id = self.next;
        lane.send(job).map_err(|_| OpError::new(Code::Internal, "the plugin lane has stopped"))?;
        self.next += 1;
        self.actions.insert(id, Running { caller, contribution: action.contribution, wire, txn: Txn::new(label) });
        Ok(ActionId(id))
    }

    pub fn pump(&mut self, budget: Duration) -> Frame {
        let start = Instant::now();
        self.refresh();
        self.queue.extend(self.inbound.try_iter());
        let mut later = VecDeque::new();
        let mut ran = 0;
        while start.elapsed() < budget {
            let Some(item) = self.queue.pop_front() else { break };
            if held(&item, self.owner()) {
                later.push_back(item);
                continue;
            }
            self.handle(item);
            ran += 1;
        }
        later.append(&mut self.queue);
        self.queue = later;
        let owner = self.owner();
        for (plugin, problem) in self.services.present(&mut self.host) {
            self.problems.push((plugin, problem));
        }
        let waiting = self.queue.iter().filter(|item| matches!(item, Inbound::Call { .. })).count();
        Frame { ran, waiting, repaint: self.queue.iter().any(|item| !held(item, owner)) }
    }

    pub fn stop_all(&mut self) {
        self.supervisor.stop_all();
        self.services.retain(|_| false);
        for (plugin, problem) in self.services.present(&mut self.host) {
            self.problems.push((plugin, problem));
        }
        let stopped = OpError::new(Code::Cancelled, "plugins were stopped");
        for running in self.actions.values_mut() {
            running.txn.end(&mut self.host, stopped.clone());
        }
        self.queue.extend(self.inbound.try_iter());
        self.queue.retain(|item| match item {
            Inbound::Call { reply, .. } => {
                let _ = reply.send(Err(fault(&stopped)));
                false
            }
            Inbound::Finished { .. } => true,
        });
    }

    pub fn resume(&self) {
        self.supervisor.resume();
    }

    pub(crate) fn submit(&self, plugin: &ExtensionId, method: &str, args: &Value) -> Option<(Receiver<Answer>, Wire)> {
        let loaded = self.plugins.get(plugin)?;
        Some((self.inbox.submit(&loaded.plugin.key, method, loaded.wire.encode(args)), loaded.wire))
    }

    pub(crate) fn package(&self, plugin: &ExtensionId) -> Option<&std::path::Path> {
        self.plugins.get(plugin).map(|loaded| loaded.plugin.package.as_path())
    }

    fn refresh(&mut self) {
        if matches!(self.view.refresh_if_changed(), Ok(true)) && !self.safe_mode {
            (self.plugins, self.problems) = load::load(&self.store, &self.view, &self.app);
            let plugins = &self.plugins;
            self.services.retain(|plugin| plugins.contains_key(plugin));
        }
        let revoked = OpError::denied("permissions changed while this was running");
        for running in self.actions.values_mut() {
            if !running.txn.ended() && stale(&self.view, &running.caller) {
                running.txn.end(&mut self.host, revoked.clone());
            }
        }
    }

    fn owner(&self) -> Option<u64> {
        self.actions.iter().find(|(_, running)| running.txn.open()).map(|(id, _)| *id)
    }

    fn handle(&mut self, item: Inbound) {
        match item {
            Inbound::Call { action, key, method, args, reply } => {
                let _ = reply.send(self.call(action, &key, &method, &args));
            }
            Inbound::Finished { action, result } => {
                let Some(running) = self.actions.remove(&action) else { return };
                let result = result.map_err(|e| failure(&e)).and_then(|bytes| running.wire.value(&bytes));
                let (plugin, label) = (running.caller.plugin.clone(), running.caller.label.clone());
                let result = running.txn.finish(&mut self.host, result);
                self.outcomes.push(Outcome { action: ActionId(action), plugin, label, result });
            }
        }
    }

    fn call(&mut self, action: Option<u64>, key: &Key, method: &str, args: &[u8]) -> Answer {
        let Some(loaded) = self.plugins.get(&key.id).filter(|loaded| loaded.plugin.key == *key) else {
            return Err(fault(&OpError::denied("this plugin has been turned off")));
        };
        let wire = loaded.wire;
        let json = wire.json(args).map_err(|e| fault(&e))?;
        let Runtime { host, view, activity, actions, services, .. } = self;
        let view = &*view;
        let mut identity = Identity {
            plugin: key.id.clone(),
            name: loaded.name.clone(),
            contribution: None,
            contributions: loaded.contributions.keys().cloned().collect(),
            granted: loaded.declared.iter().filter(|permission| view.allowed(&key.id, permission)).cloned().collect(),
        };
        let result = match action {
            Some(action) => {
                let Some(running) = actions.get_mut(&action) else {
                    return Err(fault(&OpError::new(Code::Cancelled, "this action has already finished")));
                };
                if !running.txn.ended() && stale(view, &running.caller) {
                    running.txn.end(host, OpError::denied("permissions changed while this was running"));
                }
                identity.contribution = Some(running.contribution.clone());
                let caller = &running.caller;
                let mut host = Acting { host, caller: &identity, services };
                running.txn.run(&mut host, |host| gate::admit(&*host, &mut Cx { caller, grants: view, activity }, method, &json)?.execute(host, view))
            }
            None => {
                let caller = Caller {
                    plugin: key.id.clone(),
                    version: key.version,
                    label: format!("{method} · {}", loaded.name),
                    declared: Arc::clone(&loaded.declared),
                    generation: view.generation(&key.id),
                };
                let mut txn = Txn::new(caller.label.clone());
                let mut host = Acting { host, caller: &identity, services };
                let result = txn.run(&mut host, |host| {
                    gate::admit(&*host, &mut Cx { caller: &caller, grants: view, activity }, method, &json)?.execute(host, view)
                });
                txn.finish(&mut host, result)
            }
        };
        result.map(|value| wire.encode(&value)).map_err(|e| fault(&e))
    }
}

impl<A: AppHost> Drop for Runtime<A> {
    fn drop(&mut self) {
        self.supervisor.stop_all();
    }
}

fn held(item: &Inbound, owner: Option<u64>) -> bool {
    match item {
        Inbound::Call { action, .. } => owner.is_some_and(|owner| *action != Some(owner)),
        Inbound::Finished { .. } => false,
    }
}

fn stale(view: &GrantView, caller: &Caller) -> bool {
    !Grants::live(view, &caller.plugin, caller.version) || view.generation(&caller.plugin) != caller.generation
}

fn fault(error: &OpError) -> Fault {
    Fault { code: error.code as i32, message: error.message.clone() }
}

pub(crate) fn code(code: i32) -> Code {
    [Code::Invalid, Code::Denied, Code::NotFound, Code::Stale, Code::Cancelled, Code::Budget, Code::Internal, Code::Unsupported]
        .into_iter()
        .find(|known| *known as i32 == code)
        .unwrap_or(Code::Internal)
}

fn failure(error: &supervisor::Error) -> OpError {
    let code = match error {
        supervisor::Error::Fault(fault) => return OpError::new(code(fault.code), fault.message.clone()),
        supervisor::Error::Stopped => Code::Cancelled,
        supervisor::Error::Overrun(_) => Code::Budget,
        supervisor::Error::Quarantined | supervisor::Error::NoConsent => Code::Denied,
        supervisor::Error::Crashed | supervisor::Error::Launch(_) | supervisor::Error::Store(_) => Code::Internal,
    };
    OpError::new(code, error.to_string())
}
