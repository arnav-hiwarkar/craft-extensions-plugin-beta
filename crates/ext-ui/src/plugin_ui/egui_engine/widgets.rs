use super::{Cx, node, rows, with_hint};
use crate::plugin_ui::icons::paint_icon;
use crate::plugin_ui::paint::{Xf, paint_ops};
use craft_ext_core::ui::tree::{
    Axis, ColorWheel, CurveEditor, GradientEditor, ImageView, PointerButton, PointerEvent, PointerKind, Split, Stop, Tree, UiValue,
};
use craft_ext_core::ui::widgets::{
    Palette, WheelPart, curve_from_canvas, curve_scene, curve_to_canvas, gradient_scene, insert_curve_point, insert_stop, move_curve_point,
    move_stop, pick_point, pick_stop, remove_curve_point, remove_stop, split_ratio, split_sizes, wheel_part, wheel_pick, wheel_scene,
};
use egui::{Color32, Pos2, Rect, Response, RichText, Sense, Ui, pos2, vec2};
use std::collections::BTreeSet;

const GRAB: f32 = 8.0;

pub fn palette(v: &egui::Visuals) -> Palette {
    let f = |c: Color32| c.to_srgba_unmultiplied().map(|u| f32::from(u) / 255.0);
    Palette { bg: f(v.extreme_bg_color), grid: f(v.widgets.noninteractive.bg_stroke.color), ink: f(v.text_color()), accent: f(v.selection.bg_fill) }
}

fn local(origin: Pos2, p: Pos2) -> [f32; 2] {
    [p.x - origin.x, p.y - origin.y]
}

fn press_origin(ui: &Ui) -> Option<Pos2> {
    ui.input(|i| i.pointer.press_origin())
}

fn pointer(r: &Response) -> Option<Pos2> {
    r.interact_pointer_pos().or(r.hover_pos())
}

fn caption(ui: &mut Ui, label: &str, hint: Option<&str>) {
    with_hint(ui.label(RichText::new(label).strong()), hint);
}

fn surface(ui: &mut Ui, size: [f32; 2], enabled: bool) -> (Response, egui::Painter) {
    ui.allocate_painter(vec2(size[0], size[1]), if enabled { Sense::click_and_drag() } else { Sense::hover() })
}

pub(super) fn curve_editor(ui: &mut Ui, cx: &mut Cx<'_>, c: &CurveEditor) {
    let size = c.size();
    let sid = cx.id("curve", &c.id);
    let (mut pts, source, mut grab) = ui
        .ctx()
        .data_mut(|d| d.get_temp::<(Vec<[f32; 2]>, Vec<[f32; 2]>, Option<usize>)>(sid))
        .unwrap_or_else(|| (c.points.clone(), c.points.clone(), None));
    if source != c.points && grab.is_none() {
        pts = c.points.clone();
    }
    caption(ui, &c.label, c.hint.as_deref());
    let (r, painter) = surface(ui, size, !c.disabled);
    cx.widget(&c.id, &r, &c.label);
    let origin = r.rect.min;
    let on_canvas: Vec<[f32; 2]> = pts.iter().map(|p| curve_to_canvas(*p, size)).collect();
    let mut changed = false;
    if r.drag_started() {
        grab = press_origin(ui).and_then(|p| pick_point(&on_canvas, local(origin, p), GRAB));
    }
    if let (Some(i), Some(p)) = (grab, pointer(&r))
        && r.dragged()
    {
        move_curve_point(&mut pts, i, curve_from_canvas(local(origin, p), size));
    }
    if r.drag_stopped() && grab.take().is_some() {
        changed = true;
    }
    if r.double_clicked()
        && let Some(p) = pointer(&r)
        && pick_point(&on_canvas, local(origin, p), GRAB).is_none()
    {
        changed |= insert_curve_point(&mut pts, curve_from_canvas(local(origin, p), size)).is_some();
    }
    if r.secondary_clicked()
        && let Some(i) = pointer(&r).and_then(|p| pick_point(&on_canvas, local(origin, p), GRAB))
    {
        changed |= remove_curve_point(&mut pts, i);
    }
    paint_ops(&painter, Xf::new(origin, 1.0), r.rect, &curve_scene(&pts, size, palette(ui.visuals())), &|_| None);
    if changed {
        cx.emit(&c.id, UiValue::Points(pts.clone()));
    }
    ui.ctx().data_mut(|d| d.insert_temp(sid, (pts, c.points.clone(), grab)));
}

pub(super) fn gradient_editor(ui: &mut Ui, cx: &mut Cx<'_>, g: &GradientEditor) {
    let size = g.size();
    let sid = cx.id("gradient", &g.id);
    type State = (Vec<Stop>, Vec<Stop>, Option<usize>, Option<usize>);
    let (mut stops, source, mut grab, mut selected) =
        ui.ctx().data_mut(|d| d.get_temp::<State>(sid)).unwrap_or_else(|| (g.stops.clone(), g.stops.clone(), None, None));
    if source != g.stops && grab.is_none() {
        stops = g.stops.clone();
        selected = selected.filter(|i| *i < stops.len());
    }
    caption(ui, &g.label, g.hint.as_deref());
    let (r, painter) = surface(ui, size, !g.disabled);
    cx.widget(&g.id, &r, &g.label);
    let origin = r.rect.min;
    let x_of = |p: Pos2| p.x - origin.x;
    let mut changed = false;
    if r.drag_started() {
        grab = press_origin(ui).and_then(|p| pick_stop(&stops, x_of(p), size[0], GRAB));
        selected = grab.or(selected);
    }
    if let (Some(i), Some(p)) = (grab, pointer(&r))
        && r.dragged()
    {
        let j = move_stop(&mut stops, i, x_of(p) / size[0]);
        grab = Some(j);
        selected = Some(j);
    }
    if r.drag_stopped() && grab.take().is_some() {
        changed = true;
    }
    if r.clicked()
        && let Some(p) = pointer(&r)
    {
        selected = pick_stop(&stops, x_of(p), size[0], GRAB).or(selected);
    }
    if r.double_clicked()
        && let Some(p) = pointer(&r)
        && pick_stop(&stops, x_of(p), size[0], GRAB).is_none()
        && let Some(i) = insert_stop(&mut stops, (x_of(p) / size[0]).clamp(0.0, 1.0))
    {
        selected = Some(i);
        changed = true;
    }
    if r.secondary_clicked()
        && let Some(i) = pointer(&r).and_then(|p| pick_stop(&stops, x_of(p), size[0], GRAB))
        && remove_stop(&mut stops, i)
    {
        selected = None;
        changed = true;
    }
    paint_ops(&painter, Xf::new(origin, 1.0), r.rect, &gradient_scene(&stops, size, selected, palette(ui.visuals())), &|_| None);
    if let Some(stop) = selected.and_then(|i| stops.get_mut(i)) {
        ui.add_enabled_ui(!g.disabled, |ui| {
            ui.horizontal(|ui| {
                ui.weak(format!("{:.0}%", stop.at * 100.0));
                if ui.color_edit_button_rgba_unmultiplied(&mut stop.rgba).changed() {
                    changed = true;
                }
            })
        });
    }
    if changed {
        cx.emit(&g.id, UiValue::Stops(stops.clone()));
    }
    ui.ctx().data_mut(|d| d.insert_temp::<State>(sid, (stops, g.stops.clone(), grab, selected)));
}

pub(super) fn color_wheel(ui: &mut Ui, cx: &mut Cx<'_>, w: &ColorWheel) {
    let d = w.diameter();
    let sid = cx.id("wheel", &w.id);
    let (mut rgba, source, mut part) = ui.ctx().data_mut(|m| m.get_temp::<([f32; 4], [f32; 4], Option<bool>)>(sid)).unwrap_or((w.rgba, w.rgba, None));
    if source != w.rgba && part.is_none() {
        rgba = w.rgba;
    }
    caption(ui, &w.label, w.hint.as_deref());
    let (r, painter) = surface(ui, ColorWheel::canvas_size(d), !w.disabled);
    cx.widget(&w.id, &r, &w.label);
    let origin = r.rect.min;
    let to_part = |v: bool| if v { WheelPart::Value } else { WheelPart::Disc };
    let mut changed = false;
    if r.drag_started() {
        part = press_origin(ui).map(|p| wheel_part(local(origin, p), d) == WheelPart::Value);
    }
    if let (Some(v), Some(p)) = (part, pointer(&r))
        && r.dragged()
    {
        rgba = wheel_pick(rgba, to_part(v), local(origin, p), d);
    }
    if r.drag_stopped() && part.take().is_some() {
        changed = true;
    }
    if r.clicked()
        && let Some(p) = pointer(&r)
    {
        let at = local(origin, p);
        rgba = wheel_pick(rgba, wheel_part(at, d), at, d);
        changed = true;
    }
    paint_ops(&painter, Xf::new(origin, 1.0), r.rect, &wheel_scene(rgba, d, palette(ui.visuals())), &|_| None);
    if changed {
        cx.emit(&w.id, UiValue::Color(rgba));
    }
    ui.ctx().data_mut(|m| m.insert_temp(sid, (rgba, w.rgba, part)));
}

pub(super) fn image_view(ui: &mut Ui, cx: &mut Cx<'_>, v: &ImageView) {
    let texture = cx.host.leased_image(ui.ctx(), &v.lease);
    let (r, painter) = surface(ui, v.size(), true);
    cx.widget(&v.id, &r, &v.label);
    let r = with_hint(r, v.hint.as_deref().or(Some(&v.label)));
    let origin = r.rect.min;
    paint_ops(&painter, Xf::new(origin, 1.0), r.rect, &v.scene(palette(ui.visuals())), &|name| (name == v.lease).then_some(texture).flatten());
    if texture.is_none() {
        let text = cx.host.tr("This image is not available.");
        painter.text(r.rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::default(), ui.visuals().weak_text_color());
    }
    let ev = |kind: PointerKind, p: Pos2, delta: Option<[f32; 2]>| {
        UiValue::Pointer(PointerEvent {
            kind,
            at: v.to_pixels(local(origin, p)),
            button: Some(PointerButton::Primary),
            mods: super::mods(ui.input(|i| i.modifiers)),
            delta,
            key: None,
        })
    };
    if r.drag_started()
        && let Some(p) = press_origin(ui)
    {
        cx.emit(&v.id, ev(PointerKind::Down, p, None));
    }
    if r.dragged()
        && let Some(p) = pointer(&r)
        && r.drag_delta() != egui::Vec2::ZERO
    {
        let d = v.to_pixels([r.drag_delta().x, r.drag_delta().y]);
        cx.emit(&v.id, ev(PointerKind::Drag, p, Some(d)));
    }
    if r.drag_stopped()
        && let Some(p) = pointer(&r)
    {
        cx.emit(&v.id, ev(PointerKind::Up, p, None));
    }
    if r.clicked()
        && let Some(p) = pointer(&r)
    {
        cx.emit(&v.id, ev(PointerKind::Down, p, None));
        cx.emit(&v.id, ev(PointerKind::Up, p, None));
    }
}

pub(super) fn tree(ui: &mut Ui, cx: &mut Cx<'_>, t: &Tree) {
    let sid = cx.id("tree", &t.id);
    let (mut open, source) = ui
        .ctx()
        .data_mut(|d| d.get_temp::<(BTreeSet<String>, Vec<String>)>(sid))
        .unwrap_or_else(|| (t.expanded.iter().cloned().collect(), t.expanded.clone()));
    if source != t.expanded {
        open = t.expanded.iter().cloned().collect();
    }
    let visible = t.rows(&open);
    let keys: Vec<&str> = visible.iter().map(|r| r.item.key.as_str()).collect();
    let indent = ui.spacing().indent;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = ui.available_width().max(120.0);
    let paint = |p: &egui::Painter, rect: Rect, i: usize, ink: Color32| {
        let Some(row) = visible.get(i) else { return };
        let side = rect.height() * 0.6;
        let mut x = rect.left() + 4.0 + indent * row.depth as f32;
        if !row.item.children.is_empty() {
            let icon = if row.open { "chevron_down" } else { "chevron_right" };
            paint_icon(p, Rect::from_center_size(pos2(x + side / 2.0, rect.center().y), vec2(side, side)), icon, ink);
        }
        x += side + 4.0;
        if let Some(icon) = &row.item.icon {
            paint_icon(p, Rect::from_center_size(pos2(x + side / 2.0, rect.center().y), vec2(side, side)), icon, ink);
            x += side + 6.0;
        }
        let g = p.layout_no_wrap(row.item.label.clone(), font.clone(), ink);
        let w = g.size().x;
        p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, ink);
        if let Some(d) = &row.item.detail {
            let weak = ink.gamma_multiply(0.6);
            let g = p.layout_no_wrap(d.clone(), font.clone(), weak);
            p.galley(pos2(x + w + 8.0, rect.center().y - g.size().y / 2.0), g, weak);
        }
    };
    let clicked = rows(ui, cx, &t.id, &t.label, t.hint.as_deref(), &keys, t.selection, &t.selected, t.max_height, width, None, &paint);
    if let Some((i, x)) = clicked
        && let Some(row) = visible.get(i)
        && !row.item.children.is_empty()
    {
        let chevron_end = 4.0 + indent * row.depth as f32 + ui.spacing().interact_size.y * 0.6 + 4.0;
        if x <= chevron_end && !open.remove(&row.item.key) {
            open.insert(row.item.key.clone());
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(sid, (open, t.expanded.clone())));
}

pub(super) fn split(ui: &mut Ui, cx: &mut Cx<'_>, s: &Split, depth: usize) {
    let sid = cx.id("split", &s.id);
    let (mut ratio, source, mut held) = ui.ctx().data_mut(|d| d.get_temp::<(f32, f32, bool)>(sid)).unwrap_or((s.ratio, s.ratio, false));
    if source != s.ratio && !held {
        ratio = s.ratio;
    }
    let gap = 8.0;
    let avail = ui.available_size();
    let horizontal = s.axis == Axis::Horizontal;
    let total = if horizontal {
        avail.x
    } else if avail.y.is_finite() && avail.y > 64.0 {
        avail.y
    } else {
        320.0
    };
    let [a, b] = split_sizes(total, ratio, gap);
    let origin = ui.cursor().min;
    let layout = if horizontal { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
    let cross = if horizontal { avail.y.clamp(24.0, 4096.0) } else { avail.x };
    let sized = |main: f32| if horizontal { vec2(main, cross) } else { vec2(cross, main) };
    let mut divider = None;
    ui.allocate_ui_with_layout(sized(total), layout, |ui| {
        ui.allocate_ui(sized(a), |ui| {
            ui.set_min_size(sized(a));
            ui.push_id("first", |ui| node(ui, cx, &s.first, depth + 1));
        });
        let (rect, r) = ui.allocate_exact_size(sized(gap), Sense::drag());
        let stroke = if r.hovered() || r.dragged() { ui.visuals().widgets.hovered.fg_stroke } else { ui.visuals().widgets.noninteractive.bg_stroke };
        if horizontal {
            ui.painter().vline(rect.center().x, rect.y_range(), stroke);
        } else {
            ui.painter().hline(rect.x_range(), rect.center().y, stroke);
        }
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(if horizontal { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
        }
        divider = Some(r);
        ui.allocate_ui(sized(b), |ui| {
            ui.set_min_size(sized(b));
            ui.push_id("second", |ui| node(ui, cx, &s.second, depth + 1));
        });
    });
    if let Some(r) = divider {
        cx.widget(&s.id, &r, &s.id);
        if r.dragged()
            && let Some(p) = pointer(&r)
        {
            held = true;
            let at = if horizontal { p.x - origin.x } else { p.y - origin.y };
            ratio = split_ratio(at - gap / 2.0, total - gap);
        }
        if r.drag_stopped() {
            held = false;
            cx.emit(&s.id, UiValue::Number(f64::from(ratio)));
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(sid, (ratio, s.ratio, held)));
}
