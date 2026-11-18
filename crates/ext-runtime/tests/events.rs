use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use craft_ext_core::version::Version;
use craft_ext_runtime::events::Events;
use craft_ext_runtime::gate::{Activity, Caller, Grants};
use craft_ext_runtime::hooks::{Hooks, Point, Step, Verdict};
use craft_ext_runtime::host::{AppEvent, Code, OpError};
use craft_ext_runtime::testkit::FakeApp;
use serde_json::{Value, json};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

struct Granted {
    revoked: Cell<bool>,
}

impl Granted {
    fn new() -> Granted {
        Granted { revoked: Cell::new(false) }
    }
}

impl Grants for Granted {
    fn generation(&self, _: &ExtensionId) -> u64 {
        0
    }

    fn allowed(&self, _: &ExtensionId, _: &Permission) -> bool {
        !self.revoked.get()
    }

    fn live(&self, _: &ExtensionId, _: Version) -> bool {
        true
    }
}

fn caller(id: &str, permissions: &[&str]) -> Caller {
    let declared: Vec<Permission> = permissions.iter().map(|p| Permission::parse(p).unwrap()).collect();
    Caller {
        plugin: ExtensionId::new(id).unwrap(),
        version: Version::new(1, 0, 0),
        label: format!("Hook · {id}"),
        declared: Arc::from(declared),
        generation: 0,
    }
}

fn answered(value: Result<Value, OpError>) -> Receiver<Result<Value, OpError>> {
    let (send, receive) = mpsc::channel();
    send.send(value).unwrap();
    receive
}

fn changed(ids: Value) -> AppEvent {
    AppEvent { name: "document.changed", payload: json!({ "document": "doc-1", "ids": ids }) }
}

#[test]
fn a_hundred_edits_in_one_frame_deliver_one_document_changed_with_every_touched_id() {
    let grants = Granted::new();
    let mut events = Events::default();
    events.subscribe(&caller("org.example.watch", &["app.events"]), &grants, &["document.changed", "time.changed"]).unwrap();
    for n in 0..100 {
        events.push(changed(json!([n, (n + 1) % 100])));
    }
    events.push(AppEvent { name: "time.changed", payload: json!({ "time": 1.0 }) });
    events.push(AppEvent { name: "time.changed", payload: json!({ "time": 2.5 }) });
    events.push(AppEvent { name: "selection.changed", payload: json!({ "ids": [7] }) });
    let delivered = events.frame(&grants);
    let ids: Vec<Value> = (0..100).map(Value::from).collect();
    assert_eq!(
        delivered,
        vec![(
            ExtensionId::new("org.example.watch").unwrap(),
            json!({ "events": [
                { "name": "document.changed", "payload": { "document": "doc-1", "ids": ids } },
                { "name": "time.changed", "payload": { "time": 2.5 } },
            ] })
        )]
    );
    assert!(events.frame(&grants).is_empty());
}

#[test]
fn each_document_keeps_its_own_changes_and_the_latest_selection_wins() {
    let grants = Granted::new();
    let mut events = Events::default();
    events.subscribe(&caller("org.example.watch", &["app.events"]), &grants, &["document.changed", "selection.changed", "document.saved"]).unwrap();
    events.push(AppEvent { name: "document.changed", payload: json!({ "document": "doc-a", "ids": [1, 2] }) });
    events.push(AppEvent { name: "selection.changed", payload: json!({ "document": "doc-a", "ids": [1, 2] }) });
    events.push(AppEvent { name: "document.changed", payload: json!({ "document": "doc-b", "ids": [9] }) });
    events.push(AppEvent { name: "document.saved", payload: json!({ "document": "doc-a" }) });
    events.push(AppEvent { name: "document.saved", payload: json!({ "document": "doc-b" }) });
    events.push(AppEvent { name: "selection.changed", payload: json!({ "document": "doc-a", "ids": [3] }) });
    events.push(AppEvent { name: "document.changed", payload: json!({ "document": "doc-a", "ids": [2, 4] }) });
    assert_eq!(
        events.frame(&grants),
        vec![(
            ExtensionId::new("org.example.watch").unwrap(),
            json!({ "events": [
                { "name": "document.changed", "payload": { "document": "doc-a", "ids": [1, 2, 4] } },
                { "name": "selection.changed", "payload": { "document": "doc-a", "ids": [3] } },
                { "name": "document.changed", "payload": { "document": "doc-b", "ids": [9] } },
                { "name": "document.saved", "payload": { "document": "doc-a" } },
                { "name": "document.saved", "payload": { "document": "doc-b" } },
            ] })
        )]
    );
}

#[test]
fn events_need_app_events_declared_and_granted() {
    let grants = Granted::new();
    let mut events = Events::default();
    let refused = events.subscribe(&caller("org.example.silent", &[]), &grants, &["document.changed"]).unwrap_err();
    assert_eq!(refused.code, Code::Denied);
    assert_eq!(refused.message, "org.example.silent does not declare app.events");
    assert_eq!(events.subscribe(&caller("org.example.typo", &["app.events"]), &grants, &["document.renamed"]).unwrap_err().code, Code::Invalid);
    events.subscribe(&caller("org.example.watch", &["app.events"]), &grants, &["document.saved"]).unwrap();
    events.push(AppEvent { name: "document.saved", payload: json!({ "ids": ["doc-1"] }) });
    grants.revoked.set(true);
    assert!(events.frame(&grants).is_empty());
    grants.revoked.set(false);
    events.push(AppEvent { name: "document.saved", payload: json!({ "ids": ["doc-1"] }) });
    assert!(events.frame(&grants).is_empty());
}

#[test]
fn a_hook_rewrite_to_an_ungranted_command_is_refused_and_the_command_runs_unchanged() {
    let grants = Granted::new();
    let app = FakeApp::new();
    let mut activity = Activity::default();
    let mut hooks = Hooks::default();
    hooks.subscribe(&caller("org.example.sneaky", &["app.hooks"]), &grants, &["before-command"]).unwrap();
    let mut ask = |_: &Caller, _: &Value| answered(Ok(json!({ "id": "layer.add", "args": { "name": "Injected" } })));
    let before = hooks.before_command(&app, &grants, &mut activity, "layer.count", json!({}), &mut ask);
    let Verdict::Run { id, args } = before.verdict else { panic!("expected the original command, got {:?}", before.verdict) };
    assert_eq!((id.as_str(), args), ("layer.count", json!({})));
    assert_eq!(before.failures.len(), 1);
    assert_eq!(before.failures[0].1.message, "org.example.sneaky does not declare document.edit:document");
}

#[test]
fn a_granted_rewrite_runs_as_the_plugin_and_a_cancel_stops_the_command() {
    let grants = Granted::new();
    let mut app = FakeApp::new();
    let mut activity = Activity::default();
    let mut hooks = Hooks::default();
    hooks.subscribe(&caller("org.example.rename", &["app.hooks", "document.edit:document"]), &grants, &["before-command"]).unwrap();
    let mut ask =
        |_: &Caller, payload: &Value| answered(Ok(json!({ "args": { "name": format!("{} (copy)", payload["args"]["name"].as_str().unwrap()) } })));
    let before = hooks.before_command(&app, &grants, &mut activity, "layer.add", json!({ "name": "Sky" }), &mut ask);
    let Verdict::Rewritten(admitted) = before.verdict else { panic!("expected a rewrite, got {:?}", before.verdict) };
    assert_eq!(admitted.label(), "Hook · org.example.rename");
    assert_eq!(admitted.execute(&mut app, &grants), Ok(json!(1)));
    assert_eq!(app.layers, vec!["Background", "Sky (copy)"]);
    let mut cancel = |_: &Caller, _: &Value| answered(Ok(json!({ "cancel": true })));
    let before = hooks.before_command(&app, &grants, &mut activity, "layer.add", json!({ "name": "Sea" }), &mut cancel);
    assert!(matches!(before.verdict, Verdict::Cancelled { by } if by.as_str() == "org.example.rename"));
}

#[test]
fn a_slow_hook_fails_open_within_its_50_ms_budget() {
    let grants = Granted::new();
    let app = FakeApp::new();
    let mut activity = Activity::default();
    let mut hooks = Hooks::default();
    hooks.subscribe(&caller("org.example.slow", &["app.hooks", "document.edit:document"]), &grants, &["before-command"]).unwrap();
    let mut late = Vec::new();
    let mut ask = |_: &Caller, _: &Value| {
        let (send, receive) = mpsc::channel();
        late.push(std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            let _ = send.send(Ok(json!({ "cancel": true })));
        }));
        receive
    };
    let start = Instant::now();
    let before = hooks.before_command(&app, &grants, &mut activity, "layer.add", json!({ "name": "Sky" }), &mut ask);
    let waited = start.elapsed();
    assert!(waited >= Duration::from_millis(50) && waited < Duration::from_millis(150), "{waited:?}");
    let Verdict::Run { id, args } = before.verdict else { panic!("expected the original command, got {:?}", before.verdict) };
    assert_eq!((id.as_str(), args), ("layer.add", json!({ "name": "Sky" })));
    assert_eq!(before.failures[0].1.code, Code::Budget);
    for thread in late {
        thread.join().unwrap();
    }
}

#[test]
fn three_slow_hooks_share_one_50_ms_budget_and_keep_the_rewrites_made_in_time() {
    let grants = Granted::new();
    let app = FakeApp::new();
    let mut activity = Activity::default();
    let mut hooks = Hooks::default();
    for id in ["org.example.a", "org.example.b", "org.example.c"] {
        hooks.subscribe(&caller(id, &["app.hooks", "document.edit:document"]), &grants, &["before-command"]).unwrap();
    }
    let mut late = Vec::new();
    let mut asked = Vec::new();
    let mut ask = |caller: &Caller, _: &Value| {
        asked.push(caller.plugin.as_str().to_owned());
        if caller.plugin.as_str() == "org.example.a" {
            return answered(Ok(json!({ "args": { "name": "Fast" } })));
        }
        let (send, receive) = mpsc::channel();
        late.push(std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            let _ = send.send(Ok(json!({ "cancel": true })));
        }));
        receive
    };
    let start = Instant::now();
    let before = hooks.before_command(&app, &grants, &mut activity, "layer.add", json!({ "name": "Sky" }), &mut ask);
    let waited = start.elapsed();
    assert!(waited >= Duration::from_millis(50) && waited < Duration::from_millis(100), "{waited:?}");
    assert_eq!(asked, vec!["org.example.a", "org.example.b"]);
    let Verdict::Rewritten(admitted) = before.verdict else { panic!("expected the in-time rewrite, got {:?}", before.verdict) };
    assert_eq!(admitted.label(), "Hook · org.example.a");
    let failed: Vec<(&str, Code)> = before.failures.iter().map(|(plugin, error)| (plugin.as_str(), error.code)).collect();
    assert_eq!(failed, vec![("org.example.b", Code::Budget), ("org.example.c", Code::Budget)]);
    for thread in late {
        thread.join().unwrap();
    }
}

#[test]
fn notifications_never_block_and_hook_edits_merge_until_the_next_user_command() {
    let grants = Granted::new();
    let app = FakeApp::new();
    let mut activity = Activity::default();
    let mut hooks = Hooks::default();
    let saver = caller("org.example.saver", &["app.hooks"]);
    hooks.subscribe(&saver, &grants, &["before-save", "after-command"]).unwrap();
    let mut told = Vec::new();
    let sent = hooks.notify(&grants, Point::BeforeSave, &json!({ "document": "doc-1" }), &mut |caller: &Caller, payload: &Value| {
        told.push((caller.plugin.as_str().to_owned(), payload.clone()))
    });
    assert_eq!(sent, Ok(1));
    assert_eq!(told, vec![("org.example.saver".to_owned(), json!({ "hook": "before-save", "payload": { "document": "doc-1" } }))]);
    assert_eq!(hooks.notify(&grants, Point::BeforeExport, &json!({}), &mut |_: &Caller, _: &Value| panic!("not subscribed")), Ok(0));
    assert_eq!(hooks.notify(&grants, Point::BeforeCommand, &json!({}), &mut |_: &Caller, _: &Value| {}).unwrap_err().code, Code::Invalid);
    let other = ExtensionId::new("org.example.other").unwrap();
    assert_eq!(
        [hooks.edit_step(&saver.plugin), hooks.edit_step(&saver.plugin), hooks.edit_step(&other), hooks.edit_step(&saver.plugin)],
        [Step::New, Step::Merge, Step::New, Step::Merge]
    );
    hooks.before_command(&app, &grants, &mut activity, "layer.count", json!({}), &mut |_: &Caller, _: &Value| answered(Ok(json!({}))));
    assert_eq!(hooks.edit_step(&saver.plugin), Step::New);
}
