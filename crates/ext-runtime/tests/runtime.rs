use craft_ext_core::id::ExtensionId;
use craft_ext_core::manifest::v2::Kind;
use craft_ext_core::permission::Permission;
use craft_ext_runtime::host::{Code, OpError};
use craft_ext_runtime::runtime::{Action, ActionId, ActionKind, BUDGET, Contribution, Outcome, Runtime};
use craft_ext_runtime::testkit::{self, EDIT, End, FakeApp, Harness, legacy_plugin, pump_until, settle, submit};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(20);

fn add(name: &str) -> (&'static str, Value) {
    ("app.run", json!({ "id": "layer.add", "args": { "name": name } }))
}

fn run(plugin: &ExtensionId) -> Action {
    Action { plugin: plugin.clone(), contribution: "run".into(), kind: ActionKind::Command, payload: json!({}) }
}

fn started(harness: &Harness, id: &str, calls: &[(&str, Value)], end: End) -> (Runtime<FakeApp>, ExtensionId) {
    let plugin = harness.install(id, &legacy_plugin(calls, end), &[EDIT]);
    (harness.runtime(FakeApp::new()), plugin)
}

#[test]
fn new_loads_the_enabled_contributions_and_safe_mode_loads_none() {
    let harness = Harness::new();
    let plugin = harness.install("org.example.listed", &legacy_plugin(&[], End::Return), &[EDIT]);
    let runtime = harness.runtime(FakeApp::new());
    assert_eq!(runtime.contributions(), vec![Contribution { plugin: plugin.clone(), id: "run".into(), label: "Run".into(), kind: Kind::Command }]);
    assert!(runtime.problems().is_empty());
    let mut safe = Runtime::new(FakeApp::new(), harness.options(true)).unwrap();
    assert!(safe.safe_mode());
    assert!(safe.contributions().is_empty());
    assert_eq!(safe.dispatch(run(&plugin)).unwrap_err().code, Code::NotFound);
}

#[test]
fn one_plugin_action_with_several_edits_is_one_undo_step_from_a_real_worker() {
    let harness = Harness::new();
    let (mut runtime, plugin) = started(&harness, "org.example.three", &[add("A"), add("B"), add("C")], End::Return);
    let action = runtime.dispatch(run(&plugin)).unwrap();
    let outcomes = settle(&mut runtime, LIMIT);
    assert_eq!(outcomes.len(), 1);
    assert_eq!((outcomes[0].action, &outcomes[0].label), (action, &"Run · Probe".to_string()));
    assert_eq!(outcomes[0].result.as_ref().map(|v| v["output"].clone()), Ok(json!("")));
    assert_eq!(runtime.host().layers, vec!["Background", "A", "B", "C"]);
    assert_eq!(runtime.host().undo, vec!["Run · Probe"]);
    let ops: Vec<String> = runtime.activity().entries().map(|e| e.op.clone()).collect();
    assert_eq!(ops, vec!["app.run layer.add"; 3]);
}

#[test]
fn a_trap_after_an_edit_and_a_batch_leaves_the_document_unchanged() {
    let harness = Harness::new();
    let batch = (
        "app.batch",
        json!({ "steps": [{ "op": "app.run", "args": { "id": "layer.add", "args": { "name": "B" } } }, { "op": "app.run", "args": { "id": "layer.add", "args": { "name": "C" } } }] }),
    );
    let (mut runtime, plugin) = started(&harness, "org.example.trap", &[add("A"), batch], End::Trap);
    runtime.dispatch(run(&plugin)).unwrap();
    let outcomes = settle(&mut runtime, LIMIT);
    assert_eq!(outcomes.len(), 1);
    let error = outcomes[0].result.clone().unwrap_err();
    assert_eq!(error.code, Code::Internal);
    assert!(error.message.contains("unreachable"), "{}", error.message);
    assert_eq!(runtime.host().layers, vec!["Background"]);
    assert!(runtime.host().undo.is_empty());
    assert_eq!(runtime.activity().len(), 2);
}

#[test]
fn revoking_the_grant_mid_action_aborts_its_transaction() {
    let harness = Harness::new();
    let (mut runtime, plugin) = started(&harness, "org.example.revoked", &[add("A"), add("B")], End::Return);
    runtime.dispatch(run(&plugin)).unwrap();
    assert!(pump_until(&mut runtime, LIMIT, |runtime| runtime.host().layers.len() == 2));
    harness.store().revoke(&testkit::app(), &plugin, &Permission::parse(EDIT).unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let outcomes = settle(&mut runtime, LIMIT);
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].result, Err(OpError::denied("permissions changed while this was running")));
    assert_eq!(runtime.host().layers, vec!["Background"]);
    assert!(runtime.host().undo.is_empty());
}

#[test]
fn stop_all_mid_action_rolls_it_back() {
    let harness = Harness::new();
    let (mut runtime, plugin) = started(&harness, "org.example.stopped", &[add("A"), add("B")], End::Return);
    runtime.dispatch(run(&plugin)).unwrap();
    assert!(pump_until(&mut runtime, LIMIT, |runtime| runtime.host().layers.len() == 2));
    runtime.stop_all();
    assert_eq!(runtime.host().layers, vec!["Background"]);
    let outcomes = settle(&mut runtime, LIMIT);
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].result, Err(OpError::new(Code::Cancelled, "plugins were stopped")));
    assert_eq!(runtime.host().layers, vec!["Background"]);
    assert!(runtime.host().undo.is_empty());
}

#[test]
fn with_ten_thousand_queued_calls_no_frame_exceeds_its_budget() {
    let harness = Harness::new();
    let (mut runtime, plugin) = started(&harness, "org.example.flood", &[], End::Return);
    let pending: Vec<_> =
        (0..10_000).map(|i| submit(&runtime, &plugin, "app.run", &json!({ "id": "layer.add", "args": { "name": format!("L{i}") } }))).collect();
    let (mut frames, mut slowest) = (0, Duration::ZERO);
    loop {
        let start = Instant::now();
        let frame = runtime.pump(BUDGET);
        slowest = slowest.max(start.elapsed());
        frames += 1;
        if !frame.repaint {
            break;
        }
    }
    assert!(slowest < BUDGET + Duration::from_millis(2), "the slowest frame took {slowest:?}");
    assert!(frames > 1);
    assert!(pending.iter().all(|p| matches!(p.answer(), Some(Ok(_)))));
    assert_eq!(runtime.host().layers.len(), 10_001);
}

#[test]
fn a_panic_in_the_adapter_returns_internal_and_the_runtime_keeps_serving() {
    let harness = Harness::new();
    let (mut runtime, plugin) = started(&harness, "org.example.panic", &[add("A")], End::Return);
    let panicked = submit(&runtime, &plugin, "app.run", &json!({ "id": "debug.panic" }));
    runtime.pump(BUDGET);
    let answer = panicked.answer().unwrap().unwrap_err();
    assert_eq!((answer.code, answer.code as i32), (Code::Internal, -7));
    assert_eq!(runtime.host().layers, vec!["Background"]);
    runtime.dispatch(run(&plugin)).unwrap();
    let outcomes = settle(&mut runtime, LIMIT);
    assert!(outcomes[0].result.is_ok(), "{:?}", outcomes[0].result);
    assert_eq!(runtime.host().layers, vec!["Background", "A"]);
    assert_eq!(runtime.host().undo, vec!["Run · Probe"]);
}

fn overlapped(a_end: End) -> (Runtime<FakeApp>, Vec<Outcome>, ActionId, ActionId) {
    let harness = Harness::new();
    let a = harness.install("org.example.first", &legacy_plugin(&[add("A1"), add("A2"), add("A3"), add("A4")], a_end), &[EDIT]);
    let b = harness.install("org.example.second", &legacy_plugin(&[add("B1"), add("B2")], End::Return), &[EDIT]);
    let mut runtime = harness.runtime(FakeApp::new());
    let first = runtime.dispatch(run(&a)).unwrap();
    assert!(pump_until(&mut runtime, LIMIT, |runtime| runtime.host().layers.contains(&"A1".to_string())));
    let second = runtime.dispatch(run(&b)).unwrap();
    let start = Instant::now();
    while runtime.pump(Duration::ZERO).waiting < 2 {
        assert!(start.elapsed() < LIMIT, "the second plugin never called while the first was open");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut outcomes = Vec::new();
    assert!(pump_until(&mut runtime, LIMIT, |runtime| {
        outcomes.extend(runtime.outcomes());
        outcomes.len() == 2
    }));
    outcomes.sort_by_key(|outcome| outcome.action);
    (runtime, outcomes, first, second)
}

#[test]
fn two_overlapping_plugin_actions_are_two_undo_steps_in_order() {
    let (runtime, outcomes, first, second) = overlapped(End::Return);
    assert_eq!(outcomes.iter().map(|o| (o.action, o.result.is_ok())).collect::<Vec<_>>(), vec![(first, true), (second, true)]);
    assert_eq!(runtime.host().layers, vec!["Background", "A1", "A2", "A3", "A4", "B1", "B2"]);
    assert_eq!(runtime.host().undo, vec!["Run · Probe", "Run · Probe"]);
}

#[test]
fn rolling_back_one_plugin_action_keeps_an_overlapping_action_from_another_plugin() {
    let (runtime, outcomes, first, second) = overlapped(End::Trap);
    assert_eq!(outcomes.iter().map(|o| (o.action, o.result.is_ok())).collect::<Vec<_>>(), vec![(first, false), (second, true)]);
    assert_eq!(outcomes[0].result.as_ref().unwrap_err().code, Code::Internal);
    assert_eq!(runtime.host().layers, vec!["Background", "B1", "B2"]);
    assert_eq!(runtime.host().undo, vec!["Run · Probe"]);
}
