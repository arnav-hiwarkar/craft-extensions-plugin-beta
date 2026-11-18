use super::tree::{DrawOp, Stop, UiError, control, limits::*, validate_draw_list};
use super::widgets::stops_ok;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_CANVAS_WIDGETS: usize = 256;
pub const GRAB_RADIUS: f32 = 8.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "widget", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CanvasWidget {
    Point { id: String, label: String, at: [f32; 2] },
    Segment { id: String, label: String, from: [f32; 2], to: [f32; 2] },
    Box { id: String, label: String, min: [f32; 2], max: [f32; 2] },
    Polygon { id: String, label: String, points: Vec<[f32; 2]> },
    Gradient { id: String, label: String, from: [f32; 2], to: [f32; 2], stops: Vec<Stop> },
    Curve { id: String, label: String, points: Vec<[f32; 2]> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HandlePhase {
    Start,
    Drag,
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HandleEvent {
    pub handle: u32,
    pub phase: HandlePhase,
    pub at: [f32; 2],
    pub geometry: CanvasWidget,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<DrawOp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<CanvasWidget>,
}

fn pt(p: [f32; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

fn lerp(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

impl CanvasWidget {
    pub fn id(&self) -> &str {
        match self {
            Self::Point { id, .. }
            | Self::Segment { id, .. }
            | Self::Box { id, .. }
            | Self::Polygon { id, .. }
            | Self::Gradient { id, .. }
            | Self::Curve { id, .. } => id,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Point { label, .. }
            | Self::Segment { label, .. }
            | Self::Box { label, .. }
            | Self::Polygon { label, .. }
            | Self::Gradient { label, .. }
            | Self::Curve { label, .. } => label,
        }
    }

    pub fn check(&self) -> Result<(), UiError> {
        control(self.id(), self.label(), None)?;
        let ok = match self {
            Self::Point { at, .. } => pt(*at),
            Self::Segment { from, to, .. } | Self::Box { min: from, max: to, .. } => pt(*from) && pt(*to),
            Self::Polygon { points, .. } => (3..=MAX_PATH_POINTS).contains(&points.len()) && points.iter().all(|p| pt(*p)),
            Self::Curve { points, .. } => (2..=MAX_PATH_POINTS).contains(&points.len()) && points.iter().all(|p| pt(*p)),
            Self::Gradient { from, to, stops, .. } => pt(*from) && pt(*to) && stops_ok(stops),
        };
        if ok { Ok(()) } else { Err(UiError(format!("canvas widget \"{}\" has invalid geometry", self.id()))) }
    }

    pub fn handles(&self) -> Vec<[f32; 2]> {
        match self {
            Self::Point { at, .. } => vec![*at],
            Self::Segment { from, to, .. } => vec![*from, *to],
            Self::Box { min, max, .. } => vec![*min, *max, lerp(*min, *max, 0.5)],
            Self::Polygon { points, .. } | Self::Curve { points, .. } => points.clone(),
            Self::Gradient { from, to, stops, .. } => [*from, *to].into_iter().chain(stops.iter().map(|s| lerp(*from, *to, s.at))).collect(),
        }
    }

    pub fn move_handle(&mut self, handle: usize, to: [f32; 2]) {
        if !pt(to) {
            return;
        }
        match self {
            Self::Point { at, .. } => *at = to,
            Self::Segment { from, to: end, .. } => match handle {
                0 => *from = to,
                1 => *end = to,
                _ => {}
            },
            Self::Box { min, max, .. } => match handle {
                0 => *min = to,
                1 => *max = to,
                2 => {
                    let c = lerp(*min, *max, 0.5);
                    let d = [to[0] - c[0], to[1] - c[1]];
                    *min = [min[0] + d[0], min[1] + d[1]];
                    *max = [max[0] + d[0], max[1] + d[1]];
                }
                _ => {}
            },
            Self::Polygon { points, .. } | Self::Curve { points, .. } => {
                if let Some(p) = points.get_mut(handle) {
                    *p = to;
                }
            }
            Self::Gradient { from, to: end, stops, .. } => match handle {
                0 => *from = to,
                1 => *end = to,
                n => {
                    let i = n - 2;
                    let d = [end[0] - from[0], end[1] - from[1]];
                    let len2 = d[0] * d[0] + d[1] * d[1];
                    if i < stops.len() && len2 > f32::EPSILON {
                        let t = ((to[0] - from[0]) * d[0] + (to[1] - from[1]) * d[1]) / len2;
                        let lo = if i == 0 { 0.0 } else { stops[i - 1].at };
                        let hi = stops.get(i + 1).map_or(1.0, |s| s.at);
                        stops[i].at = t.clamp(lo, hi);
                    }
                }
            },
        }
    }
}

impl Overlay {
    pub fn validate(&self) -> Result<(), UiError> {
        validate_draw_list(&self.ops)?;
        if self.widgets.len() > MAX_CANVAS_WIDGETS {
            return Err(UiError(format!("an overlay has at most {MAX_CANVAS_WIDGETS} canvas widgets")));
        }
        let mut ids = BTreeSet::new();
        let mut points = 0usize;
        for w in &self.widgets {
            w.check()?;
            points = points.saturating_add(w.handles().len());
            if !ids.insert(w.id()) {
                return Err(UiError(format!("two canvas widgets are called \"{}\"", w.id())));
            }
        }
        if points > MAX_TREE_POINTS {
            return Err(UiError("the overlay's canvas widgets have too many points".into()));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Grab {
    widget: usize,
    handle: usize,
    offset: [f32; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Handles {
    widgets: Vec<CanvasWidget>,
    grab: Option<Grab>,
}

impl Handles {
    pub fn new(widgets: Vec<CanvasWidget>) -> Self {
        Self { widgets, grab: None }
    }

    pub fn widgets(&self) -> &[CanvasWidget] {
        &self.widgets
    }

    pub fn dragging(&self) -> Option<(&str, usize)> {
        self.grab.and_then(|g| self.widgets.get(g.widget).map(|w| (w.id(), g.handle)))
    }

    pub fn replace(&mut self, widgets: Vec<CanvasWidget>) {
        let held = self.grab.and_then(|g| self.widgets.get(g.widget).cloned().map(|w| (g, w)));
        self.widgets = widgets;
        self.grab = None;
        if let Some((g, live)) = held
            && let Some(i) = self.widgets.iter().position(|w| w.id() == live.id())
        {
            self.widgets[i] = live;
            self.grab = Some(Grab { widget: i, ..g });
        }
    }

    pub fn hit(&self, at: [f32; 2], radius: f32) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize, f32)> = None;
        for (wi, w) in self.widgets.iter().enumerate().rev() {
            for (hi, h) in w.handles().into_iter().enumerate() {
                let d = (h[0] - at[0]).hypot(h[1] - at[1]);
                if d <= radius && best.is_none_or(|b| d < b.2) {
                    best = Some((wi, hi, d));
                }
            }
        }
        best.map(|(w, h, _)| (w, h))
    }

    pub fn press(&mut self, at: [f32; 2], radius: f32) -> Option<(String, HandleEvent)> {
        let (widget, handle) = self.hit(at, radius)?;
        let h = self.widgets[widget].handles()[handle];
        self.grab = Some(Grab { widget, handle, offset: [h[0] - at[0], h[1] - at[1]] });
        self.event(HandlePhase::Start, h)
    }

    pub fn drag(&mut self, at: [f32; 2]) -> Option<(String, HandleEvent)> {
        let g = self.grab?;
        let to = [at[0] + g.offset[0], at[1] + g.offset[1]];
        self.widgets.get_mut(g.widget)?.move_handle(g.handle, to);
        self.event(HandlePhase::Drag, to)
    }

    pub fn release(&mut self) -> Option<(String, HandleEvent)> {
        let g = self.grab?;
        let at = self.widgets.get(g.widget)?.handles().get(g.handle).copied()?;
        let out = self.event(HandlePhase::End, at);
        self.grab = None;
        out
    }

    fn event(&self, phase: HandlePhase, at: [f32; 2]) -> Option<(String, HandleEvent)> {
        let g = self.grab?;
        let w = self.widgets.get(g.widget)?;
        Some((w.id().to_string(), HandleEvent { handle: g.handle as u32, phase, at, geometry: w.clone() }))
    }
}
