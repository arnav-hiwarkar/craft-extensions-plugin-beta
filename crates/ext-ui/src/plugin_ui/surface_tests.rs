use super::*;
use craft_ext_core::ui::handles::{CanvasWidget, HandlePhase, Overlay};
use craft_ext_core::ui::tree::{DrawOp, Stop, Tree};
use craft_ext_core::ui::widgets::{ColorWheel, Palette, curve_scene, gradient_scene, split_sizes, wheel_scene};
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Sense, Shape, TextureHandle, epaint::ClippedShape, pos2, vec2};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
struct Leases {
    rects: BTreeMap<String, Rect>,
    textures: Vec<TextureHandle>,
}

impl Host for Leases {
    fn widget(&mut self, _surface: &str, id: &str, rect: Rect, _label: &str) {
        self.rects.insert(id.to_string(), rect);
    }
    fn leased_image(&mut self, ctx: &egui::Context, lease: &str) -> Option<egui::TextureId> {
        if lease != "frame-1" {
            return None;
        }
        if self.textures.is_empty() {
            let pixels = egui::ColorImage::from_rgba_unmultiplied([2, 2], &[255; 16]);
            self.textures.push(ctx.load_texture("lease", pixels, egui::TextureOptions::LINEAR));
        }
        self.textures.first().map(TextureHandle::id)
    }
}

fn input(time: f64, events: Vec<Event>) -> RawInput {
    RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 800.0))), time: Some(time), events, ..RawInput::default() }
}

fn count(shapes: &[Shape], into: &mut BTreeMap<&'static str, usize>) {
    for s in shapes {
        let kind = match s {
            Shape::Vec(v) => {
                count(v, into);
                continue;
            }
            Shape::Noop => continue,
            Shape::Circle(_) => "circle",
            Shape::Ellipse(_) => "ellipse",
            Shape::LineSegment { .. } => "line",
            Shape::Path(_) => "path",
            Shape::Band(_) => "band",
            Shape::Rect(_) => "rect",
            Shape::Text(_) => "text",
            Shape::Mesh(_) => "mesh",
            Shape::QuadraticBezier(_) | Shape::CubicBezier(_) => "bezier",
            Shape::Callback(_) => "callback",
        };
        *into.entry(kind).or_default() += 1;
    }
}

fn summary(map: BTreeMap<&'static str, usize>) -> String {
    map.into_iter().map(|(k, n)| format!("{k}:{n}")).collect::<Vec<_>>().join(" ")
}

fn egui_snapshot(tree: Value) -> String {
    let ctx = egui::Context::default();
    let (mut ui, mut host) = (PluginUi::default(), Leases::default());
    let mut shapes: Vec<ClippedShape> = Vec::new();
    for frame in 0..2 {
        let mut out = ctx.run_ui(input(f64::from(frame), vec![]), |root| {
            egui::CentralPanel::default().show(root, |pane| {
                ui.draw_json(pane, "panel", 1, Some(&tree), &mut host);
            });
        });
        shapes = std::mem::take(&mut out.shapes);
        out.drop_without_applying_deltas();
    }
    let mut map = BTreeMap::new();
    count(&shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>(), &mut map);
    summary(map)
}

fn scene_snapshot(ops: &[DrawOp]) -> String {
    let mut map = BTreeMap::new();
    for op in ops {
        let kind = match op {
            DrawOp::Line(_) => "line",
            DrawOp::Rect(_) => "rect",
            DrawOp::Circle(_) => "circle",
            DrawOp::Text(_) => "text",
            DrawOp::Path(_) => "path",
            DrawOp::Polygon(_) => "polygon",
            DrawOp::Image(_) => "image",
            DrawOp::Clip(_) => "clip",
            DrawOp::ResetClip => "reset-clip",
        };
        *map.entry(kind).or_default() += 1;
    }
    summary(map)
}

fn node(v: Value) -> Node {
    Node::parse(&v).unwrap()
}

fn stops() -> Vec<Stop> {
    vec![Stop { at: 0.0, rgba: [0.0, 0.0, 0.0, 1.0] }, Stop { at: 0.5, rgba: [1.0, 0.0, 0.0, 1.0] }, Stop { at: 1.0, rgba: [1.0; 4] }]
}

#[test]
fn curve_editor_snapshots_in_both_engines() {
    let tree = json!({"type":"curve-editor","id":"c","label":"Curve","points":[[0,0],[0.5,0.7],[1,1]]});
    assert_eq!(
        scene_snapshot(&curve_scene(&[[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]], [200.0, 200.0], Palette::default())),
        "circle:3 line:7 path:1 rect:1"
    );
    assert_eq!(egui_snapshot(tree), "circle:6 line:7 path:1 rect:3 text:1");
}

#[test]
fn gradient_editor_snapshots_in_both_engines() {
    let tree = json!({"type":"gradient-editor","id":"g","label":"Ramp","stops":stops()});
    assert_eq!(scene_snapshot(&gradient_scene(&stops(), [200.0, 32.0], None, Palette::default())), "polygon:3 rect:1");
    assert_eq!(egui_snapshot(tree), "mesh:1 path:6 rect:2 text:1");
}

#[test]
fn color_wheel_snapshots_in_both_engines() {
    let tree = json!({"type":"color-wheel","id":"w","label":"Colour","rgba":[1,0,0,1]});
    assert_eq!(scene_snapshot(&wheel_scene([1.0, 0.0, 0.0, 1.0], ColorWheel::DEFAULT_SIZE, Palette::default())), "circle:2 line:1 polygon:36 rect:1");
    assert_eq!(egui_snapshot(tree), "circle:4 line:1 mesh:37 rect:2 text:1");
}

#[test]
fn image_view_snapshots_in_both_engines_with_and_without_its_lease() {
    let view = json!({"type":"image-view","id":"v","label":"Preview","lease":"frame-1","width":640,"height":480});
    let Node::ImageView(v) = node(view.clone()) else { panic!("not an image view") };
    assert_eq!(scene_snapshot(&v.scene(Palette::default())), "image:1 rect:2");
    assert_eq!(egui_snapshot(view), "mesh:1 rect:4");
    let missing = json!({"type":"image-view","id":"v","label":"Preview","lease":"gone","width":640,"height":480});
    assert_eq!(egui_snapshot(missing), "rect:4 text:1");
}

#[test]
fn tree_snapshots_in_both_engines() {
    let tree = json!({"type":"tree","id":"t","label":"Layers","expanded":["g"],"items":[
        {"key":"g","label":"Group","icon":"folder","children":[{"key":"a","label":"A"},{"key":"b","label":"B","detail":"hidden"}]},
        {"key":"c","label":"C","children":[{"key":"d","label":"D"}]}]});
    let Node::Tree(t) = node(tree.clone()) else { panic!("not a tree") };
    let rows =
        |t: &Tree| t.rows(&t.expanded.iter().cloned().collect()).iter().map(|r| format!("{}@{}", r.item.key, r.depth)).collect::<Vec<_>>().join(" ");
    assert_eq!(rows(&t), "g@0 a@1 b@1 c@0");
    assert_eq!(egui_snapshot(tree), "path:3 rect:4 text:6");
}

#[test]
fn split_and_tabs_snapshot_in_both_engines() {
    let tree = json!({"type":"split","id":"s","ratio":0.25,
        "first":{"type":"label","text":"Left"},
        "second":{"type":"tabs","id":"t","tabs":[{"id":"a","label":"A","children":[{"type":"label","text":"In A"}]},{"id":"b","label":"B","children":[]}]}});
    assert_eq!(split_sizes(784.0, 0.25, 8.0), [194.0, 582.0]);
    assert_eq!(egui_snapshot(tree), "line:2 rect:3 text:4");
}

#[test]
fn a_canvas_widget_drag_updates_every_frame_with_no_plugin_round_trip() {
    let ctx = egui::Context::default();
    let overlay: Overlay = serde_json::from_value(json!({"ops":[{"op":"rect","min":[0,0],"max":[300,300],"fill":[0,0,0,0.2]}],
        "widgets":[{"widget":"point","id":"pin","label":"Pin","at":[100,100]}]}))
    .unwrap();
    let mut view = OverlayView::new("overlay", 1, overlay).unwrap();
    let mut host = Leases::default();
    let origin = std::cell::Cell::new(Pos2::ZERO);
    let mut time = 0.0;
    let mut frame = |view: &mut OverlayView, events: Vec<Event>| {
        time += 0.016;
        let mut events_out = Vec::new();
        let mut circles = Vec::new();
        let mut out = ctx.run_ui(input(time, events), |root| {
            egui::CentralPanel::default().show(root, |pane| {
                let rect = pane.max_rect();
                origin.set(rect.min);
                events_out = view.show(pane, rect, Xf::new(rect.min, 1.0), &mut host);
            });
        });
        for c in std::mem::take(&mut out.shapes) {
            if let Shape::Circle(s) = c.shape {
                circles.push(s.center - origin.get());
            }
        }
        out.drop_without_applying_deltas();
        (events_out, circles)
    };
    frame(&mut view, vec![]);
    let at = |x: f32| origin.get() + vec2(x, 100.0);
    frame(&mut view, vec![Event::PointerMoved(at(100.0))]);
    let (start, _) =
        frame(&mut view, vec![Event::PointerButton { pos: at(100.0), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    assert_eq!(start.len(), 1);
    for step in 1..=5 {
        let x = 100.0 + 10.0 * step as f32;
        let (events, circles) = frame(&mut view, vec![Event::PointerMoved(at(x))]);
        assert_eq!(view.handles().widgets()[0], CanvasWidget::Point { id: "pin".into(), label: "Pin".into(), at: [x, 100.0] });
        assert_eq!(circles, vec![vec2(x, 100.0)]);
        let [e] = events.as_slice() else { panic!("one event per frame: {events:?}") };
        let UiValue::Handle(h) = &e.value else { panic!("not a handle event") };
        assert_eq!((e.widget.as_str(), e.rev, h.phase, h.at), ("pin", 1, HandlePhase::Drag, [x, 100.0]));
    }
    let (end, _) =
        frame(&mut view, vec![Event::PointerButton { pos: at(150.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    let UiValue::Handle(h) = &end[0].value else { panic!("not a handle event") };
    assert_eq!((h.phase, h.at), (HandlePhase::End, [150.0, 100.0]));
    assert_eq!(view.rev(), 1);
    assert!(host.rects.contains_key("pin"));
}

#[test]
fn a_plugin_window_draws_in_an_egui_viewport() {
    let ctx = egui::Context::default();
    let (mut ui, mut host) = (PluginUi::default(), Leases::default());
    let tree = json!({"type":"column","children":[{"type":"button","id":"go","label":"Go"}]});
    let mut open = true;
    for frame in 0..2 {
        ctx.run_ui(input(f64::from(frame), vec![]), |root| {
            let events = ui.viewport(root.ctx(), "win", "Plugin window", 1, Some(&tree), Some([300.0, 200.0]), &mut open, &mut host);
            assert!(events.is_empty());
        })
        .drop_without_applying_deltas();
    }
    assert!(open);
    assert!(host.rects.contains_key("go"));
}

#[test]
fn a_curve_point_drag_sends_the_new_points_once_on_release() {
    let ctx = egui::Context::default();
    let (mut ui, mut host) = (PluginUi::default(), Leases::default());
    let tree = json!({"type":"curve-editor","id":"c","label":"Curve","points":[[0,0],[0.5,0.5],[1,1]]});
    let mut time = 0.0;
    let mut run = |ui: &mut PluginUi, host: &mut Leases, events: Vec<Event>| {
        time += 0.016;
        let mut got = Vec::new();
        ctx.run_ui(input(time, events), |root| {
            egui::CentralPanel::default().show(root, |pane| got = ui.draw_json(pane, "panel", 1, Some(&tree), host));
        })
        .drop_without_applying_deltas();
        got
    };
    run(&mut ui, &mut host, vec![]);
    run(&mut ui, &mut host, vec![]);
    let r = host.rects["c"];
    let mid = pos2(r.left() + 100.0, r.top() + 100.0);
    let mut all = run(&mut ui, &mut host, vec![Event::PointerMoved(mid)]);
    all.extend(run(
        &mut ui,
        &mut host,
        vec![Event::PointerButton { pos: mid, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
    ));
    for i in 1..=5 {
        all.extend(run(&mut ui, &mut host, vec![Event::PointerMoved(mid + vec2(0.0, -10.0 * i as f32))]));
    }
    assert!(all.is_empty(), "{all:?}");
    let up = mid + vec2(0.0, -50.0);
    let done =
        run(&mut ui, &mut host, vec![Event::PointerButton { pos: up, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    assert_eq!(done.len(), 1, "{done:?}");
    assert_eq!(done[0].value, UiValue::Points(vec![[0.0, 0.0], [0.5, 0.75], [1.0, 1.0]]));
}

#[test]
fn the_host_canvas_under_an_overlay_keeps_drags_that_start_off_a_handle() {
    let ctx = egui::Context::default();
    let overlay: Overlay = serde_json::from_value(json!({"widgets":[{"widget":"point","id":"pin","label":"Pin","at":[100,100]}]})).unwrap();
    let mut view = OverlayView::new("overlay", 1, overlay).unwrap();
    let mut host = Leases::default();
    let origin = std::cell::Cell::new(Pos2::ZERO);
    let mut time = 0.0;
    let mut frame = |view: &mut OverlayView, events: Vec<Event>| {
        time += 0.016;
        let mut got = (Vec::new(), false);
        ctx.run_ui(input(time, events), |root| {
            egui::CentralPanel::default().show(root, |pane| {
                let rect = pane.max_rect();
                origin.set(rect.min);
                let canvas = pane.interact(rect, pane.scope_id().with("host-canvas"), Sense::drag());
                got.0 = view.show(pane, rect, Xf::new(rect.min, 1.0), &mut host);
                got.1 = canvas.dragged();
            });
        })
        .drop_without_applying_deltas();
        got
    };
    let at = |x: f32, y: f32| origin.get() + vec2(x, y);
    let press = |p: Pos2, pressed: bool| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frame(&mut view, vec![]);
    frame(&mut view, vec![Event::PointerMoved(at(300.0, 300.0))]);
    let mut off = frame(&mut view, vec![press(at(300.0, 300.0), true)]).0;
    let mut canvas_dragged = false;
    for step in 1..=3 {
        let (events, dragged) = frame(&mut view, vec![Event::PointerMoved(at(300.0 + 10.0 * step as f32, 300.0))]);
        off.extend(events);
        canvas_dragged |= dragged;
    }
    off.extend(frame(&mut view, vec![press(at(330.0, 300.0), false)]).0);
    assert!(off.is_empty(), "{off:?}");
    assert!(canvas_dragged);
    frame(&mut view, vec![Event::PointerMoved(at(100.0, 100.0))]);
    let (start, _) = frame(&mut view, vec![press(at(100.0, 100.0), true)]);
    assert_eq!(start.len(), 1);
    let mut canvas_dragged = false;
    let mut last = None;
    for step in 1..=3 {
        let (events, dragged) = frame(&mut view, vec![Event::PointerMoved(at(100.0 + 10.0 * step as f32, 100.0))]);
        canvas_dragged |= dragged;
        last = events.last().cloned();
    }
    assert!(!canvas_dragged);
    let Some(UiEvent { value: UiValue::Handle(h), .. }) = last else { panic!("no handle drag") };
    assert_eq!((h.phase, h.at), (HandlePhase::Drag, [130.0, 100.0]));
}
