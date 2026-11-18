use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use craft_ext_core::version::Version;
use craft_ext_runtime::events::Events;
use craft_ext_runtime::gate::{Activity, Caller, Grants};
use craft_ext_runtime::hooks::{Hooks, Verdict as Ran};
use craft_ext_runtime::host::{AppEvent, OpError};
use craft_ext_runtime::testkit::FakeApp;
use craft_guest::hooks::{self, Hook, Verdict};
use craft_guest::{Event, MockHost, events};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

struct Granted;

impl Grants for Granted {
    fn generation(&self, _: &ExtensionId) -> u64 {
        0
    }

    fn allowed(&self, _: &ExtensionId, _: &Permission) -> bool {
        true
    }

    fn live(&self, _: &ExtensionId, _: Version) -> bool {
        true
    }
}

fn caller(permissions: &[&str]) -> Caller {
    Caller {
        plugin: ExtensionId::new("org.example.guard").unwrap(),
        version: Version::new(1, 0, 0),
        label: "Hook · org.example.guard".into(),
        declared: Arc::from(permissions.iter().map(|p| Permission::parse(p).unwrap()).collect::<Vec<_>>()),
        generation: 0,
    }
}

fn names(args: &Value) -> Vec<&str> {
    args["names"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect()
}

fn subscribed(host: &MockHost) -> Value {
    host.calls().last().unwrap().1.clone()
}

fn asked(verdict: Verdict) -> impl FnMut(&Caller, &Value) -> Receiver<Result<Value, OpError>> {
    move |_: &Caller, payload: &Value| {
        let (send, receive) = mpsc::channel();
        let answer = match Hook::from_value(payload) {
            Some(Hook::BeforeCommand { .. }) => Ok(verdict.to_value()),
            other => Err(OpError::invalid(format!("the SDK did not read the ask: {other:?}"))),
        };
        send.send(answer).unwrap();
        receive
    }
}

#[test]
fn the_sdk_verdicts_steer_the_runtime_before_command_hook() {
    let host = MockHost::new(|_, _| Ok(Value::Null));
    hooks::subscribe(&["before-command"]).unwrap();
    let mut runtime = Hooks::default();
    let guard = caller(&["app.hooks", "document.edit:document"]);
    runtime.subscribe(&guard, &Granted, &names(&subscribed(&host))).unwrap();
    let mut app = FakeApp::new();
    let mut activity = Activity::default();

    let before = runtime.before_command(
        &app,
        &Granted,
        &mut activity,
        "layer.add",
        json!({ "name": "Sky" }),
        &mut asked(Verdict::Cancel("Layers are locked".into())),
    );
    assert!(matches!(&before.verdict, Ran::Cancelled { by } if by.as_str() == "org.example.guard"), "{:?}", before.verdict);

    let rewrite = Verdict::Rewrite { id: None, args: json!({ "name": "Sky (copy)" }) };
    let before = runtime.before_command(&app, &Granted, &mut activity, "layer.add", json!({ "name": "Sky" }), &mut asked(rewrite));
    let Ran::Rewritten(admitted) = before.verdict else { panic!("expected a rewrite, got {:?}", before.verdict) };
    assert_eq!(admitted.execute(&mut app, &Granted), Ok(json!(1)));
    assert_eq!(app.layers, vec!["Background", "Sky (copy)"]);

    let renamed = Verdict::Rewrite { id: Some("layer.add".into()), args: json!({ "name": "Sea" }) };
    let before = runtime.before_command(&app, &Granted, &mut activity, "layer.count", json!({}), &mut asked(renamed));
    let Ran::Rewritten(admitted) = before.verdict else { panic!("expected a rewrite, got {:?}", before.verdict) };
    assert_eq!(admitted.execute(&mut app, &Granted), Ok(json!(2)));

    let before = runtime.before_command(&app, &Granted, &mut activity, "layer.count", json!({}), &mut asked(Verdict::Continue));
    let Ran::Run { id, args } = before.verdict else { panic!("expected the command to run, got {:?}", before.verdict) };
    assert_eq!((id.as_str(), args), ("layer.count", json!({})));
    assert!(before.failures.is_empty());
}

#[test]
fn the_sdk_subscription_set_is_the_runtime_set_and_its_frames_read_back_as_events() {
    let host = MockHost::new(|_, _| Ok(Value::Null));
    events::subscribe(&["document.changed"]).unwrap();
    events::subscribe(&["time.changed"]).unwrap();
    let mut runtime = Events::default();
    runtime.subscribe(&caller(&["app.events"]), &Granted, &names(&subscribed(&host))).unwrap();
    runtime.push(AppEvent { name: "document.changed", payload: json!({ "document": "doc-1", "ids": [4] }) });
    runtime.push(AppEvent { name: "time.changed", payload: json!({ "time": 2.5 }) });
    let frames = runtime.frame(&Granted);
    assert_eq!(frames.len(), 1);
    let delivered = events::delivered(&Event::from_value(frames[0].1.clone()));
    assert_eq!(
        delivered,
        vec![("document.changed".to_owned(), json!({ "document": "doc-1", "ids": [4] })), ("time.changed".to_owned(), json!({ "time": 2.5 }))]
    );
}
