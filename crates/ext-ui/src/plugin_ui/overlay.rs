use super::Host;
use super::paint::{Xf, color, paint_ops};
use craft_ext_core::ui::handles::{CanvasWidget, GRAB_RADIUS, Handles, Overlay};
use craft_ext_core::ui::tree::{DrawOp, UiError, UiEvent, UiValue};
use egui::{Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, vec2};

pub struct OverlayView {
    key: String,
    rev: u64,
    ops: Vec<DrawOp>,
    handles: Handles,
    last: Option<[f32; 2]>,
}

impl OverlayView {
    pub fn new(key: &str, rev: u64, overlay: Overlay) -> Result<Self, UiError> {
        overlay.validate()?;
        Ok(Self { key: key.to_string(), rev, ops: overlay.ops, handles: Handles::new(overlay.widgets), last: None })
    }

    pub fn set(&mut self, rev: u64, overlay: Overlay) -> Result<(), UiError> {
        overlay.validate()?;
        self.rev = rev;
        self.ops = overlay.ops;
        self.handles.replace(overlay.widgets);
        Ok(())
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn handles(&self) -> &Handles {
        &self.handles
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect, xf: Xf, host: &mut dyn Host) -> Vec<UiEvent> {
        let id = ui.scope_id().with(("craft-plugin-overlay", &self.key));
        let reach = vec2(GRAB_RADIUS * 2.0, GRAB_RADIUS * 2.0);
        let mut claimed = false;
        for (wi, w) in self.handles.widgets().iter().enumerate() {
            for (hi, p) in w.handles().into_iter().enumerate() {
                let spot = Rect::from_center_size(xf.pt(p), reach).intersect(rect);
                if spot.is_positive() {
                    let r = ui.interact(spot, id.with((wi, hi)), Sense::drag());
                    claimed |= r.hovered() || r.dragged();
                }
            }
        }
        let (pressed, down, released, pos) =
            ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos()));
        let mut out = Vec::new();
        let at = pos.map(|p| xf.back(p));
        if pressed
            && claimed
            && let Some(a) = at
            && let Some(e) = self.handles.press(a, GRAB_RADIUS / xf.scale)
        {
            self.last = Some(a);
            out.push(e);
        }
        if down
            && let Some(a) = at
            && self.last != Some(a)
            && let Some(e) = self.handles.drag(a)
        {
            self.last = Some(a);
            out.push(e);
        }
        if (released || !down)
            && let Some(e) = self.handles.release()
        {
            self.last = None;
            out.push(e);
        }
        let painter = ui.painter_at(rect);
        paint_ops(&painter, xf, rect, &self.ops, &|_| None);
        let ink = ui.visuals().selection.stroke.color;
        let accent = ui.visuals().selection.bg_fill;
        for w in self.handles.widgets() {
            let pts: Vec<Pos2> = w.handles().into_iter().map(|p| xf.pt(p)).collect();
            paint_widget(&painter, w, xf, ink);
            for p in &pts {
                painter.add(Shape::rect_filled(Rect::from_center_size(*p, vec2(7.0, 7.0)), 1.0, accent));
                painter.add(Shape::rect_stroke(Rect::from_center_size(*p, vec2(7.0, 7.0)), 1.0, Stroke::new(1.0, ink), egui::StrokeKind::Outside));
            }
            if let Some(first) = pts.first() {
                let bounds = pts.iter().fold(Rect::from_min_max(*first, *first), |b, p| b.union(Rect::from_min_max(*p, *p))).expand(GRAB_RADIUS);
                host.widget(&self.key, w.id(), bounds, w.label());
            }
        }
        if self.handles.dragging().is_some() || claimed && at.is_some_and(|a| self.handles.hit(a, GRAB_RADIUS / xf.scale).is_some()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        out.into_iter().map(|(widget, e)| UiEvent { surface: self.key.clone(), rev: self.rev, widget, value: UiValue::Handle(e) }).collect()
    }
}

fn paint_widget(p: &Painter, w: &CanvasWidget, xf: Xf, ink: Color32) {
    let stroke = Stroke::new(1.5, ink);
    match w {
        CanvasWidget::Point { at, .. } => {
            p.circle_stroke(xf.pt(*at), 5.0, stroke);
        }
        CanvasWidget::Segment { from, to, .. } => {
            p.line_segment([xf.pt(*from), xf.pt(*to)], stroke);
        }
        CanvasWidget::Box { min, max, .. } => {
            p.rect_stroke(Rect::from_two_pos(xf.pt(*min), xf.pt(*max)), 0.0, stroke, egui::StrokeKind::Middle);
        }
        CanvasWidget::Polygon { points, .. } => {
            p.add(Shape::closed_line(points.iter().map(|q| xf.pt(*q)).collect(), stroke));
        }
        CanvasWidget::Curve { points, .. } => {
            p.add(Shape::line(points.iter().map(|q| xf.pt(*q)).collect(), stroke));
        }
        CanvasWidget::Gradient { from, to, stops, .. } => {
            let (a, b) = (xf.pt(*from), xf.pt(*to));
            p.line_segment([a, b], stroke);
            for s in stops {
                p.circle_filled(a + (b - a) * s.at, 4.0, color(s.rgba));
            }
        }
    }
}
