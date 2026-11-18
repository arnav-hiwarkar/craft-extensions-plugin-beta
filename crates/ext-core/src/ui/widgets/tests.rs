use super::super::handles::{CanvasWidget, HandlePhase, Handles, Overlay};
use super::super::menu::{Binding, Keymap, MenuItem, MenuPlace, Shortcut, Target};
use super::super::surface::{DockSide, PluginSurfaces, SurfaceSpec};
use super::super::tree::{Mods, Node, UI_LEVEL, UiValue};
use super::*;
use crate::limits::LIMITS;
use serde_json::{Value, json};

fn parse(v: Value) -> Result<Node, String> {
    Node::parse(&v).map_err(|e| e.0)
}

fn labels(n: usize) -> Value {
    json!({"type":"column","children":(0..n).map(|i| json!({"type":"label","text":format!("Row {i}")})).collect::<Vec<_>>()})
}

fn items(n: usize) -> Value {
    let kids: Vec<Value> = (1..n).map(|i| json!({"key":format!("k{i}"),"label":format!("Item {i}")})).collect();
    json!({"type":"tree","id":"layers","label":"Layers","items":[{"key":"k0","label":"Root","children":kids}],"expanded":["k0"]})
}

#[test]
fn a_20000_node_tree_validates_inside_limits_and_one_more_is_refused() {
    assert_eq!(LIMITS.surface_nodes, 20_000);
    parse(labels(19_999)).unwrap();
    assert_eq!(parse(labels(20_000)).unwrap_err(), "the plugin's interface is too large");
    parse(items(19_999)).unwrap();
    assert_eq!(parse(items(20_000)).unwrap_err(), "the plugin's interface is too large");
}

#[test]
fn new_widgets_parse_need_ui_1_2_and_round_trip() {
    let tree = json!({"type":"split","id":"main","axis":"vertical","ratio":0.3,
    "first":{"type":"curve-editor","id":"c","label":"Curve","points":[[0,0],[0.5,0.7],[1,1]]},
    "second":{"type":"column","children":[
        {"type":"gradient-editor","id":"g","label":"Ramp","stops":[{"at":0,"rgba":[0,0,0,1]},{"at":1,"rgba":[1,1,1,1]}]},
        {"type":"color-wheel","id":"w","label":"Colour","rgba":[1,0,0,1]},
        {"type":"image-view","id":"v","label":"Preview","lease":"buf-1","width":640,"height":480},
        {"type":"tabs","id":"t","tabs":[{"id":"a","label":"A","children":[]}]},
        items(3)
    ]}});
    let node = parse(tree.clone()).unwrap();
    assert_eq!(node.level(), UI_LEVEL);
    assert_eq!(node.first_1_2_feature(), Some("split"));
    assert_eq!(parse(serde_json::to_value(&node).unwrap()).unwrap(), node);
}

#[test]
fn invalid_new_widgets_explain_themselves() {
    let curve = json!({"type":"curve-editor","id":"c","label":"Curve","points":[[0.5,0],[0.2,1]]});
    assert_eq!(parse(curve).unwrap_err(), "\"c\" has invalid curve points or size");
    let ramp = json!({"type":"gradient-editor","id":"g","label":"Ramp","stops":[{"at":0,"rgba":[0,0,0,1]}]});
    assert_eq!(parse(ramp).unwrap_err(), "\"g\" has invalid gradient stops or size");
    let split = json!({"type":"split","id":"s","ratio":0.99,"first":{"type":"separator"},"second":{"type":"separator"}});
    assert_eq!(parse(split).unwrap_err(), "\"s\" has a ratio outside 0.05..=0.95");
    let tree = json!({"type":"tree","id":"t","label":"T","items":[{"key":"a","label":"A"},{"key":"a","label":"B"}]});
    assert_eq!(parse(tree).unwrap_err(), "\"t\" has a duplicate key \"a\"");
    let view = json!({"type":"image-view","id":"v","label":"V","lease":"","width":1,"height":1});
    assert_eq!(parse(view).unwrap_err(), "lease \"\" must be 1 to 64 bytes");
    let typo = json!({"type":"color-wheel","id":"w","label":"W","rgb":[1,0,0]});
    assert!(parse(typo).unwrap_err().starts_with("\"color-wheel\" node is not valid: unknown field `rgb`"));
}

#[test]
fn curve_points_move_between_neighbours_insert_in_order_and_keep_their_ends() {
    let mut pts = vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]];
    move_curve_point(&mut pts, 1, [2.0, -1.0]);
    assert_eq!(pts[1], [1.0 - CURVE_GAP, 0.0]);
    assert_eq!(insert_curve_point(&mut pts, [0.25, 0.75]), Some(1));
    assert_eq!(pts[1], [0.25, 0.75]);
    assert_eq!(insert_curve_point(&mut pts, [0.2505, 0.1]), None);
    assert!(!remove_curve_point(&mut pts, 0));
    assert!(remove_curve_point(&mut pts, 1));
    assert_eq!(pts.len(), 3);
    assert_eq!(sample_curve(&[[0.0, 0.0], [1.0, 1.0]], 0.25), 0.25);
    assert_eq!(sample_curve(&[[0.0, 0.2], [0.5, 0.2], [1.0, 0.2]], 0.7), 0.2);
}

#[test]
fn gradient_stops_reorder_while_dragged_and_new_stops_take_the_sampled_colour() {
    let mut stops = vec![Stop { at: 0.0, rgba: [0.0, 0.0, 0.0, 1.0] }, Stop { at: 1.0, rgba: [1.0, 1.0, 1.0, 1.0] }];
    assert_eq!(insert_stop(&mut stops, 0.5), Some(1));
    assert_eq!(stops[1].rgba, [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(move_stop(&mut stops, 0, 0.8), 1);
    assert_eq!(stops.iter().map(|s| s.at).collect::<Vec<_>>(), vec![0.5, 0.8, 1.0]);
    assert_eq!(pick_stop(&stops, 160.0, 200.0, 6.0), Some(1));
    assert!(remove_stop(&mut stops, 0));
    assert!(!remove_stop(&mut stops, 0));
}

#[test]
fn the_colour_wheel_picks_hue_and_saturation_on_the_disc_and_value_on_the_bar() {
    let red = [1.0, 0.0, 0.0, 1.0];
    assert_eq!(hsv(red), [0.0, 1.0, 1.0]);
    assert_eq!(wheel_part([100.0, 50.0], 100.0), WheelPart::Disc);
    assert_eq!(wheel_part([110.0, 50.0], 100.0), WheelPart::Value);
    assert_eq!(wheel_pick(red, WheelPart::Disc, [50.0, 50.0], 100.0), [1.0, 1.0, 1.0, 1.0]);
    let cyan = wheel_pick(red, WheelPart::Disc, [0.0, 50.0], 100.0);
    assert_eq!(cyan.map(|v| (v * 100.0).round() / 100.0), [0.0, 1.0, 1.0, 1.0]);
    assert_eq!(wheel_pick(red, WheelPart::Value, [110.0, 75.0], 100.0), [0.25, 0.0, 0.0, 1.0]);
    assert_eq!(wheel_marker(red, 100.0), [100.0, 50.0]);
}

#[test]
fn tree_rows_follow_expansion_and_split_sizes_follow_the_ratio() {
    let Node::Tree(t) = parse(items(3)).unwrap() else { panic!("not a tree") };
    let keys =
        |open: &[&str]| t.rows(&open.iter().map(|s| s.to_string()).collect()).iter().map(|r| (r.item.key.clone(), r.depth)).collect::<Vec<_>>();
    assert_eq!(keys(&[]), vec![("k0".to_string(), 0)]);
    assert_eq!(keys(&["k0"]), vec![("k0".to_string(), 0), ("k1".to_string(), 1), ("k2".to_string(), 1)]);
    assert_eq!(split_sizes(108.0, 0.25, 8.0), [25.0, 75.0]);
    assert_eq!(split_ratio(1.0, 100.0), MIN_SPLIT_RATIO);
    assert_eq!(split_ratio(40.0, 100.0), 0.4);
}

#[test]
fn shortcuts_parse_canonically_and_conflicts_are_refused() {
    let s: Shortcut = "shift+cmd+k".parse().unwrap();
    assert_eq!(s.to_string(), "Cmd+Shift+K");
    assert_eq!(serde_json::to_value(&s).unwrap(), json!("Cmd+Shift+K"));
    assert_eq!("Alt+f12".parse::<Shortcut>().unwrap().to_string(), "Alt+F12");
    assert!("Cmd+Cmd+K".parse::<Shortcut>().is_err());
    assert!("Hyper+K".parse::<Shortcut>().is_err());
    assert_eq!("Tab".parse::<Shortcut>().unwrap_err().0, "shortcut \"Tab\" would take a key the app needs for typing and navigation");
    let mut keys = Keymap::default();
    keys.bind(&"Cmd+S".parse().unwrap(), "app", Target::Command("save".into())).unwrap();
    let item = |cmd: &str, sc: &str| MenuItem {
        command: cmd.into(),
        label: "Do it".into(),
        place: MenuPlace::App(vec!["Filter".into(), "Blur".into()]),
        shortcut: Some(sc.parse().unwrap()),
    };
    assert_eq!(
        keys.bind_menu("acme.blur", &[item("blur", "Cmd+B"), item("save-as", "Cmd+S")]).unwrap_err().0,
        "Cmd+S is already used by the app for \"save\""
    );
    assert_eq!(keys.lookup(Mods { cmd: true, ..Mods::default() }, "B"), None);
    keys.bind_menu("acme.blur", &[item("blur", "Cmd+B")]).unwrap();
    assert_eq!(
        keys.bind(&"cmd+b".parse().unwrap(), "other", Target::Command("x".into())).unwrap_err().0,
        "Cmd+B is already used by \"acme.blur\" for \"blur\""
    );
    assert_eq!(keys.lookup(Mods { cmd: true, ..Mods::default() }, "B").map(|b| &b.target), Some(&Target::Command("blur".into())));
    keys.release("acme.blur");
    assert_eq!(keys.lookup(Mods { cmd: true, ..Mods::default() }, "B"), None);
    let context = MenuItem { command: "c".into(), label: "Copy id".into(), place: MenuPlace::Context("layer".into()), shortcut: None };
    assert_eq!(serde_json::to_value(&context).unwrap(), json!({"command":"c","label":"Copy id","place":{"context":"layer"}}));
    let deep = MenuItem { place: MenuPlace::App(vec!["M".into(); 7]), ..context };
    assert!(deep.check().is_err());
}

#[test]
fn surfaces_open_within_limits_and_docks_group_into_tabs() {
    let mut keys = Keymap::default();
    let mut s = PluginSurfaces::new("acme.lasso");
    let dock = |key: &str, tab: Option<&str>| SurfaceSpec::Dock {
        key: key.into(),
        title: "Panel".into(),
        side: DockSide::Left,
        tab_with: tab.map(Into::into),
    };
    s.open(dock("a", None), &mut keys).unwrap();
    s.open(dock("b", Some("a")), &mut keys).unwrap();
    s.open(dock("c", None), &mut keys).unwrap();
    assert_eq!(s.dock_tabs(DockSide::Left), vec![vec!["a", "b"], vec!["c"]]);
    for i in 0..8 {
        let spec: SurfaceSpec =
            serde_json::from_value(json!({"surface":"window","key":format!("w{i}"),"title":"Win","host":"viewport","kind":"palette"})).unwrap();
        s.open(spec, &mut keys).unwrap();
    }
    let ninth: SurfaceSpec = serde_json::from_value(json!({"surface":"window","key":"w8","title":"Win"})).unwrap();
    assert_eq!(s.open(ninth, &mut keys).unwrap_err().0, "a plugin can have at most 8 windows open");
    assert!(s.close("w0", &mut keys));
    let tool: SurfaceSpec = serde_json::from_value(json!({"surface":"tool","key":"lasso","label":"Lasso","icon":"pencil","cursor":"crosshair",
        "shortcut":"Shift+L","options":{"type":"row","children":[{"type":"slider","id":"feather","label":"Feather","value":0,"min":0,"max":100}]}}))
    .unwrap();
    s.open(tool, &mut keys).unwrap();
    let clash: SurfaceSpec = serde_json::from_value(json!({"surface":"overlay","key":"lasso","target":"canvas"})).unwrap();
    assert_eq!(s.open(clash, &mut keys).unwrap_err().0, "surface \"lasso\" is already open as another kind");
}

#[test]
fn canvas_widgets_move_their_handles_and_report_the_new_geometry() {
    let overlay: Overlay = serde_json::from_value(json!({"widgets":[
        {"widget":"box","id":"crop","label":"Crop","min":[10,10],"max":[50,30]},
        {"widget":"gradient","id":"ramp","label":"Ramp","from":[0,100],"to":[100,100],"stops":[{"at":0,"rgba":[0,0,0,1]},{"at":0.5,"rgba":[1,0,0,1]},{"at":1,"rgba":[1,1,1,1]}]}
    ]}))
    .unwrap();
    overlay.validate().unwrap();
    let mut h = Handles::new(overlay.widgets);
    let (id, start) = h.press([31.0, 21.0], 8.0).unwrap();
    assert_eq!((id.as_str(), start.handle, start.phase), ("crop", 2, HandlePhase::Start));
    let (_, moved) = h.drag([41.0, 21.0]).unwrap();
    assert_eq!(moved.geometry, CanvasWidget::Box { id: "crop".into(), label: "Crop".into(), min: [20.0, 10.0], max: [60.0, 30.0] });
    let (_, end) = h.release().unwrap();
    assert_eq!((end.phase, end.at), (HandlePhase::End, [40.0, 20.0]));
    assert_eq!(h.dragging(), None);
    h.press([50.0, 100.0], 4.0).unwrap();
    h.drag([90.0, 120.0]).unwrap();
    let CanvasWidget::Gradient { stops, .. } = &h.widgets()[1] else { panic!("not a gradient") };
    assert_eq!(stops[1].at, 0.9);
    h.drag([150.0, 100.0]).unwrap();
    let CanvasWidget::Gradient { stops, .. } = &h.widgets()[1] else { panic!("not a gradient") };
    assert_eq!(stops[1].at, 1.0);
    let replaced: Overlay = serde_json::from_value(json!({"widgets":[{"widget":"point","id":"ramp","label":"Ramp","at":[0,0]}]})).unwrap();
    h.replace(replaced.widgets);
    assert_eq!(h.dragging(), Some(("ramp", 3)));
    assert!(matches!(h.widgets()[0], CanvasWidget::Gradient { .. }));
}

#[test]
fn new_event_values_have_stable_json() {
    let pts = UiValue::Points(vec![[0.0, 0.0], [1.0, 1.0]]);
    assert_eq!(serde_json::to_value(&pts).unwrap(), json!([[0.0, 0.0], [1.0, 1.0]]));
    assert_eq!(serde_json::from_value::<UiValue>(json!([[0.0, 0.0], [1.0, 1.0]])).unwrap(), pts);
    let stops = UiValue::Stops(vec![Stop { at: 0.0, rgba: [0.0; 4] }, Stop { at: 1.0, rgba: [1.0; 4] }]);
    assert_eq!(serde_json::from_value::<UiValue>(serde_json::to_value(&stops).unwrap()).unwrap(), stops);
    let mut h = Handles::new(vec![CanvasWidget::Point { id: "p".into(), label: "Pin".into(), at: [1.0, 2.0] }]);
    let (_, ev) = h.press([1.0, 2.0], 1.0).unwrap();
    let json = serde_json::to_value(UiValue::Handle(ev.clone())).unwrap();
    assert_eq!(json, json!({"handle":0,"phase":"start","at":[1.0,2.0],"geometry":{"widget":"point","id":"p","label":"Pin","at":[1.0,2.0]}}));
    assert_eq!(serde_json::from_value::<UiValue>(json).unwrap(), UiValue::Handle(ev));
}

#[test]
fn a_tool_shortcut_binds_through_the_keymap_and_refuses_a_clash() {
    let shift_l = Mods { shift: true, ..Mods::default() };
    let mut keys = Keymap::default();
    keys.bind(&"Cmd+S".parse().unwrap(), "app", Target::Command("save".into())).unwrap();
    let tool = |key: &str, shortcut: &str| -> SurfaceSpec {
        serde_json::from_value(json!({"surface":"tool","key":key,"label":"Lasso","icon":"pencil","shortcut":shortcut})).unwrap()
    };
    let mut s = PluginSurfaces::new("acme.lasso");
    assert_eq!(s.open(tool("lasso", "Cmd+S"), &mut keys).unwrap_err().0, "Cmd+S is already used by the app for \"save\"");
    assert_eq!(s.get("lasso"), None);
    s.open(tool("lasso", "Shift+L"), &mut keys).unwrap();
    let held = Binding { owner: "acme.lasso".into(), target: Target::Tool("lasso".into()) };
    assert_eq!(keys.lookup(shift_l, "L"), Some(&held));
    let mut other = PluginSurfaces::new("other.brush");
    assert_eq!(other.open(tool("brush", "Shift+L"), &mut keys).unwrap_err().0, "Shift+L is already used by \"acme.lasso\" for the tool \"lasso\"");
    s.open(tool("lasso", "Shift+K"), &mut keys).unwrap();
    assert_eq!(keys.lookup(shift_l, "L"), None);
    assert_eq!(keys.lookup(shift_l, "K"), Some(&held));
    assert!(s.close("lasso", &mut keys));
    assert_eq!(keys.lookup(shift_l, "K"), None);
    other.open(tool("brush", "Shift+L"), &mut keys).unwrap();
    assert_eq!(keys.lookup(Mods { cmd: true, ..Mods::default() }, "S").map(|b| &b.target), Some(&Target::Command("save".into())));
}

#[test]
fn pressing_a_gradient_endpoint_grabs_the_endpoint_not_the_stop_under_it() {
    let ramp = || CanvasWidget::Gradient {
        id: "ramp".into(),
        label: "Ramp".into(),
        from: [0.0, 100.0],
        to: [100.0, 100.0],
        stops: vec![Stop { at: 0.0, rgba: [0.0; 4] }, Stop { at: 1.0, rgba: [1.0; 4] }],
    };
    let mut h = Handles::new(vec![ramp()]);
    let (_, start) = h.press([0.0, 100.0], 8.0).unwrap();
    assert_eq!(start.handle, 0);
    let (_, moved) = h.drag([0.0, 0.0]).unwrap();
    let CanvasWidget::Gradient { from, to, stops, .. } = moved.geometry else { panic!("not a gradient") };
    assert_eq!((from, to, stops[0].at, stops[1].at), ([0.0, 0.0], [100.0, 100.0], 0.0, 1.0));
    h.release().unwrap();
    let (_, end) = h.press([100.0, 100.0], 8.0).unwrap();
    assert_eq!(end.handle, 1);
    let mut stacked = Handles::new(vec![ramp(), CanvasWidget::Point { id: "pin".into(), label: "Pin".into(), at: [0.0, 100.0] }]);
    assert_eq!(stacked.press([0.0, 100.0], 8.0).map(|(id, e)| (id, e.handle)), Some(("pin".to_string(), 0)));
}
