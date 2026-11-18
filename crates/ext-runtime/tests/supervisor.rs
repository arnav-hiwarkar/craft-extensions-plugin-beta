#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_ext_core::id::{AppId, ExtensionId};
use craft_ext_core::manifest::MANIFEST_NAME;
use craft_ext_core::permission::Permission;
use craft_ext_core::tier::Tier;
use craft_ext_core::version::Version;
use craft_ext_ipc::{EngineKind, Fault};
use craft_ext_runtime::launch::{self, Consent, Probe};
use craft_ext_runtime::supervisor::{Cause, Config, Context, Error, Key, Plugin, Process, Serve, Supervisor};
use craft_ext_store::Store;
use craft_ext_store::state::Origin;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const MANIFEST: &str = r#"schema = 2
id = "org.example.crashy"
name = "Crashy"
version = "1.0.0"
license = "MIT"
source = "https://github.com/example/crashy"
summary = "Crashes on load"
apps = ["photocraft"]
[[contribution]]
id = "run"
kind = "command"
contract = "app.session@1.0"
label = "Run"
module = "run.wasm"
"#;

struct NoCalls;

impl Serve for NoCalls {
    fn serve(&self, _: &Key, method: &str, _: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(Fault { code: -3, message: format!("this app has no {method}") })
    }
}

struct Fixture {
    dir: TempDir,
    store: Store,
    supervisor: Supervisor,
}

fn worker() -> PathBuf {
    let built = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("craft-plugin-worker");
    let path = std::env::var_os("CRAFT_PLUGIN_WORKER").map_or(built, PathBuf::from);
    assert!(path.exists(), "the real worker binary is missing at {}; build it with `lcargo run -p craft-ext-worker`", path.display());
    path
}

fn app() -> AppId {
    AppId::new("photocraft").unwrap()
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("store"));
    let config = Config { worker: worker(), store: store.clone(), app: app(), serve: Arc::new(NoCalls) };
    Fixture { dir, store, supervisor: Supervisor::new(config) }
}

impl Fixture {
    fn plugin(&self, id: &str) -> Plugin {
        let root = self.dir.path().join(id);
        let (package, data) = (root.join("package"), root.join("data"));
        std::fs::create_dir_all(&package).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let process = Process::Worker { engine: EngineKind::Wasm, manifest: MANIFEST.as_bytes().to_vec(), archive: b"not wasm".to_vec() };
        Plugin { key: Key { id: ExtensionId::new(id).unwrap(), version: Version::new(1, 0, 0) }, package, data, process }
    }

    fn installed(&self) -> Plugin {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in [(MANIFEST_NAME, MANIFEST.as_bytes()), ("run.wasm", b"not wasm".as_slice())] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let archive = zip.finish().unwrap().into_inner();
        self.store.install_bytes(&archive, Tier::Community, Origin::Catalogue { vendor: "example".into(), repo: "crashy".into() }).unwrap();
        self.plugin("org.example.crashy")
    }
}

fn until(limit: Duration, done: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    done()
}

fn signal(pid: u32, signal: &str) -> bool {
    Command::new("/bin/kill").arg(signal).arg(pid.to_string()).stderr(std::process::Stdio::null()).status().unwrap().success()
}

#[test]
fn the_worker_profile_refuses_tcp_and_writes_outside_the_data_folder() {
    assert_eq!(launch::probe(), Ok(Probe { connected: false, wrote_outside: false, wrote_inside: true }));
    assert_eq!(launch::self_test(), Ok(()));
}

#[test]
fn a_confined_real_worker_answers_hello_and_native_processes_need_full_consent() {
    let f = fixture();
    let plugin = f.plugin("org.example.warm");
    let pid = f.supervisor.prewarm(&plugin).unwrap();
    let active = f.supervisor.active();
    assert_eq!(active.len(), 1);
    assert_eq!((active[0].pid, active[0].spare, &active[0].key), (pid, true, &plugin.key));
    assert_eq!(Consent::native_full(&[Permission::UiWindow]), None);
    assert!(Consent::native_full(&[Permission::NativeFull]).is_some());
}

#[test]
fn a_crashing_worker_restarts_on_the_next_event_and_the_third_crash_in_a_minute_quarantines_it() {
    let f = fixture();
    let plugin = f.installed();
    for crashes in 1..=3 {
        assert_eq!(f.supervisor.event(&plugin, "go", b""), Ok(()));
        assert!(until(Duration::from_secs(5), || f.supervisor.journal().len() == crashes));
        assert!(f.supervisor.active().is_empty());
    }
    let journal = f.supervisor.journal();
    assert_eq!(journal.iter().map(|c| &c.cause).collect::<Vec<_>>(), vec![&Cause::Exited("exit status: 1".into()); 3]);
    assert!(journal.iter().all(|c| c.key == plugin.key && c.log.is_some()));
    assert!(journal[0].pid != journal[1].pid && journal[1].pid != journal[2].pid);
    let quarantined = || f.store.state().unwrap().apps.get(&app()).and_then(|a| a.get(&plugin.key.id)).and_then(|s| s.quarantine.clone());
    assert!(until(Duration::from_secs(2), || quarantined().is_some()));
    let quarantine = quarantined().unwrap();
    assert_eq!((quarantine.version, quarantine.reason.as_str()), (plugin.key.version, "crashed 3 times in 60 s"));
    assert_eq!(f.supervisor.event(&plugin, "go", b""), Err(Error::Quarantined));
    assert_eq!(f.supervisor.call(&plugin, Context::Command, "run", b""), Err(Error::Quarantined));
}

#[test]
fn a_hung_worker_is_killed_at_its_call_deadline() {
    let f = fixture();
    let plugin = f.plugin("org.example.hung");
    let pid = f.supervisor.prewarm(&plugin).unwrap();
    assert!(signal(pid, "-STOP"));
    let start = Instant::now();
    let result = f.supervisor.call(&plugin, Context::Hook, "run", b"");
    let took = start.elapsed();
    assert_eq!(result, Err(Error::Overrun(Context::Hook)));
    assert!(took >= Duration::from_millis(50) && took < Duration::from_millis(500), "took {took:?}");
    assert!(until(Duration::from_secs(2), || f.supervisor.journal().len() == 1));
    let crash = &f.supervisor.journal()[0];
    assert_eq!((crash.pid, &crash.cause), (pid, &Cause::Overrun(Context::Hook)));
    assert!(!signal(pid, "-0"));
}

#[test]
fn a_worker_that_stops_answering_heartbeats_is_killed() {
    let f = fixture();
    let plugin = f.plugin("org.example.silent");
    let pid = f.supervisor.prewarm(&plugin).unwrap();
    assert!(signal(pid, "-STOP"));
    assert_eq!(f.supervisor.event(&plugin, "go", b""), Ok(()));
    assert!(until(Duration::from_secs(8), || f.supervisor.journal().len() == 1));
    assert_eq!(f.supervisor.journal()[0].cause, Cause::Unresponsive);
    assert!(!signal(pid, "-0"));
}

#[test]
fn stop_all_with_eight_busy_workers_returns_within_100_ms() {
    let f = fixture();
    let plugins: Vec<Plugin> = (0..8).map(|i| f.plugin(&format!("org.example.busy{i}"))).collect();
    let supervisor = &f.supervisor;
    thread::scope(|scope| {
        let busy: Vec<_> = plugins
            .iter()
            .map(|plugin| {
                let pid = supervisor.prewarm(plugin).unwrap();
                assert!(signal(pid, "-STOP"));
                let call = scope.spawn(move || supervisor.call(plugin, Context::Command, "run", b""));
                assert!(until(Duration::from_secs(5), || supervisor.active().iter().any(|a| a.pid == pid && !a.spare)));
                (pid, call)
            })
            .collect();
        assert_eq!(supervisor.active().len(), 8);
        let start = Instant::now();
        supervisor.stop_all();
        let took = start.elapsed();
        assert!(took < Duration::from_millis(100), "stop_all took {took:?}");
        let pids: Vec<u32> = busy
            .into_iter()
            .map(|(pid, call)| {
                assert_eq!(call.join().unwrap(), Err(Error::Stopped));
                pid
            })
            .collect();
        assert!(until(Duration::from_secs(2), || pids.iter().all(|pid| !signal(*pid, "-0"))));
    });
    assert!(supervisor.active().is_empty());
    assert!(supervisor.journal().is_empty());
    assert_eq!(supervisor.event(&plugins[0], "go", b""), Err(Error::Stopped));
}
