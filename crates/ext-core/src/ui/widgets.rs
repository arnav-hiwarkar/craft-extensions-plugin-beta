use super::tree::{
    CircleOp, DrawOp, Gradient, ImageOp, LineOp, Paint, PathCmd, PathOp, PolygonOp, RectOp, Selection, Stop, UiError, control, icon_name, id, label,
    limits::*, sample_stops, text_len,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_CURVE_POINTS: usize = 64;
pub const MAX_LEASE_SIDE: u32 = 16_384;
pub const MIN_SPLIT_RATIO: f32 = 0.05;
pub const CURVE_GAP: f32 = 0.001;

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: [f32; 4],
    pub grid: [f32; 4],
    pub ink: [f32; 4],
    pub accent: [f32; 4],
}

impl Default for Palette {
    fn default() -> Self {
        Self { bg: [0.1, 0.1, 0.1, 1.0], grid: [0.3, 0.3, 0.3, 1.0], ink: [0.9, 0.9, 0.9, 1.0], accent: [0.25, 0.5, 1.0, 1.0] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurveEditor {
    pub id: String,
    pub label: String,
    pub points: Vec<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradientEditor {
    pub id: String,
    pub label: String,
    pub stops: Vec<Stop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorWheel {
    pub id: String,
    pub label: String,
    pub rgba: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageView {
    pub id: String,
    pub label: String,
    pub lease: String,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tree {
    pub id: String,
    pub label: String,
    pub items: Vec<TreeItem>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub selection: Selection,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expanded: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeItem {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeItem>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Axis {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    pub id: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub axis: Axis,
    pub ratio: f32,
    pub first: Box<super::tree::Node>,
    pub second: Box<super::tree::Node>,
}

fn is_default<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}

fn unit(v: f32) -> bool {
    v.is_finite() && (0.0..=1.0).contains(&v)
}

fn size_ok(size: Option<[f32; 2]>) -> bool {
    size.is_none_or(|[w, h]| [w, h].iter().all(|v| v.is_finite() && *v > 0.0 && *v <= MAX_CANVAS_SIDE))
}

fn bad(owner: &str, what: &str) -> Result<(), UiError> {
    Err(UiError(format!("\"{owner}\" has {what}")))
}

pub fn stops_ok(stops: &[Stop]) -> bool {
    (2..=MAX_GRADIENT_STOPS).contains(&stops.len())
        && stops.iter().all(|s| unit(s.at) && s.rgba.iter().all(|v| v.is_finite()))
        && stops.windows(2).all(|w| w[0].at <= w[1].at)
}

pub fn curve_ok(points: &[[f32; 2]]) -> bool {
    (2..=MAX_CURVE_POINTS).contains(&points.len())
        && points.iter().all(|p| unit(p[0]) && unit(p[1]))
        && points.windows(2).all(|w| w[1][0] - w[0][0] >= CURVE_GAP * 0.5)
}

impl CurveEditor {
    pub const DEFAULT_SIZE: [f32; 2] = [200.0, 200.0];

    pub fn check(&self) -> Result<(), UiError> {
        control(&self.id, &self.label, self.hint.as_deref())?;
        if !curve_ok(&self.points) || !size_ok(self.size) {
            return bad(&self.id, "invalid curve points or size");
        }
        Ok(())
    }

    pub fn size(&self) -> [f32; 2] {
        self.size.unwrap_or(Self::DEFAULT_SIZE)
    }
}

pub fn curve_to_canvas(p: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    [p[0] * size[0], (1.0 - p[1]) * size[1]]
}

pub fn curve_from_canvas(p: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    [(p[0] / size[0]).clamp(0.0, 1.0), (1.0 - p[1] / size[1]).clamp(0.0, 1.0)]
}

pub fn pick_point(points: &[[f32; 2]], at: [f32; 2], radius: f32) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .map(|(i, p)| (i, (p[0] - at[0]).hypot(p[1] - at[1])))
        .filter(|(_, d)| *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

pub fn move_curve_point(points: &mut [[f32; 2]], i: usize, to: [f32; 2]) {
    let n = points.len();
    if i >= n {
        return;
    }
    let lo = if i == 0 { 0.0 } else { points[i - 1][0] + CURVE_GAP };
    let hi = if i + 1 == n { 1.0 } else { points[i + 1][0] - CURVE_GAP };
    let x = if lo <= hi { to[0].clamp(lo, hi) } else { points[i][0] };
    points[i] = [if x.is_finite() { x } else { points[i][0] }, if to[1].is_finite() { to[1].clamp(0.0, 1.0) } else { points[i][1] }];
}

pub fn insert_curve_point(points: &mut Vec<[f32; 2]>, at: [f32; 2]) -> Option<usize> {
    if points.len() >= MAX_CURVE_POINTS || !unit(at[0]) || !unit(at[1]) {
        return None;
    }
    let i = points.iter().position(|p| p[0] > at[0]).unwrap_or(points.len());
    let clear = |j: Option<usize>| j.and_then(|j| points.get(j)).is_none_or(|p| (p[0] - at[0]).abs() >= CURVE_GAP);
    if !(clear(i.checked_sub(1)) && clear(Some(i))) {
        return None;
    }
    points.insert(i, at);
    Some(i)
}

pub fn remove_curve_point(points: &mut Vec<[f32; 2]>, i: usize) -> bool {
    if i == 0 || i + 1 >= points.len() {
        return false;
    }
    points.remove(i);
    true
}

pub fn sample_curve(points: &[[f32; 2]], x: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return x };
    if points.len() == 1 || x <= first[0] {
        return first[1];
    }
    if x >= last[0] {
        return last[1];
    }
    let n = points.len();
    let d: Vec<f32> = points
        .windows(2)
        .map(|w| {
            let h = w[1][0] - w[0][0];
            if h <= f32::EPSILON { 0.0 } else { (w[1][1] - w[0][1]) / h }
        })
        .collect();
    let mut m = vec![0.0f32; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for i in 1..n - 1 {
        m[i] = if d[i - 1] * d[i] <= 0.0 { 0.0 } else { (d[i - 1] + d[i]) / 2.0 };
    }
    for k in 0..n - 1 {
        if d[k] == 0.0 {
            m[k] = 0.0;
            m[k + 1] = 0.0;
            continue;
        }
        let (a, b) = (m[k] / d[k], m[k + 1] / d[k]);
        let s = a * a + b * b;
        if s > 9.0 {
            let t = 3.0 / s.sqrt();
            m[k] = t * a * d[k];
            m[k + 1] = t * b * d[k];
        }
    }
    let k = points.windows(2).position(|w| x <= w[1][0]).unwrap_or(n - 2);
    let (p0, p1) = (points[k], points[k + 1]);
    let h = p1[0] - p0[0];
    if h <= f32::EPSILON {
        return p1[1];
    }
    let t = (x - p0[0]) / h;
    let (t2, t3) = (t * t, t * t * t);
    let y = (2.0 * t3 - 3.0 * t2 + 1.0) * p0[1] + (t3 - 2.0 * t2 + t) * h * m[k] + (-2.0 * t3 + 3.0 * t2) * p1[1] + (t3 - t2) * h * m[k + 1];
    y.clamp(0.0, 1.0)
}

pub fn curve_scene(points: &[[f32; 2]], size: [f32; 2], palette: Palette) -> Vec<DrawOp> {
    let [w, h] = size;
    let mut ops = vec![rect([0.0, 0.0], size, Paint::Solid(palette.bg), Some(palette.grid))];
    for k in 1..4 {
        let f = k as f32 / 4.0;
        ops.push(line([w * f, 0.0], [w * f, h], 1.0, palette.grid));
        ops.push(line([0.0, h * f], [w, h * f], 1.0, palette.grid));
    }
    ops.push(line([0.0, h], [w, 0.0], 1.0, palette.grid));
    let steps = 64;
    let mut path = Vec::with_capacity(steps + 1);
    for s in 0..=steps {
        let x = s as f32 / steps as f32;
        let p = curve_to_canvas([x, sample_curve(points, x)], size);
        path.push(if s == 0 { PathCmd::Move(p) } else { PathCmd::Line(p) });
    }
    ops.push(DrawOp::Path(PathOp { path, fill: None, stroke: Some(palette.ink), stroke_width: Some(2.0) }));
    for p in points {
        ops.push(DrawOp::Circle(CircleOp {
            center: curve_to_canvas(*p, size),
            radius: 4.0,
            fill: Paint::Solid(palette.accent),
            stroke: Some(palette.ink),
            stroke_width: Some(1.0),
        }));
    }
    ops
}

impl GradientEditor {
    pub const DEFAULT_SIZE: [f32; 2] = [200.0, 32.0];
    pub const MARKER: f32 = 10.0;

    pub fn check(&self) -> Result<(), UiError> {
        control(&self.id, &self.label, self.hint.as_deref())?;
        if !stops_ok(&self.stops) || !size_ok(self.size) || self.size()[1] <= Self::MARKER {
            return bad(&self.id, "invalid gradient stops or size");
        }
        Ok(())
    }

    pub fn size(&self) -> [f32; 2] {
        self.size.unwrap_or(Self::DEFAULT_SIZE)
    }
}

pub fn pick_stop(stops: &[Stop], x: f32, width: f32, radius: f32) -> Option<usize> {
    stops
        .iter()
        .enumerate()
        .map(|(i, s)| (i, (s.at * width - x).abs()))
        .filter(|(_, d)| *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

pub fn move_stop(stops: &mut [Stop], i: usize, at: f32) -> usize {
    if i >= stops.len() || !at.is_finite() {
        return i;
    }
    let mut stop = stops[i];
    stop.at = at.clamp(0.0, 1.0);
    let mut j = i;
    while j > 0 && stops[j - 1].at > stop.at {
        stops[j] = stops[j - 1];
        j -= 1;
    }
    while j + 1 < stops.len() && stops[j + 1].at < stop.at {
        stops[j] = stops[j + 1];
        j += 1;
    }
    stops[j] = stop;
    j
}

pub fn insert_stop(stops: &mut Vec<Stop>, at: f32) -> Option<usize> {
    if stops.len() >= MAX_GRADIENT_STOPS || !unit(at) {
        return None;
    }
    let rgba = sample_stops(stops, at);
    let i = stops.iter().position(|s| s.at > at).unwrap_or(stops.len());
    stops.insert(i, Stop { at, rgba });
    Some(i)
}

pub fn remove_stop(stops: &mut Vec<Stop>, i: usize) -> bool {
    if stops.len() <= 2 || i >= stops.len() {
        return false;
    }
    stops.remove(i);
    true
}

pub fn gradient_scene(stops: &[Stop], size: [f32; 2], selected: Option<usize>, palette: Palette) -> Vec<DrawOp> {
    let [w, h] = size;
    let bar = h - GradientEditor::MARKER;
    let fill = Paint::Gradient(Gradient::Linear { from: [0.0, 0.0], to: [w, 0.0], stops: stops.to_vec() });
    let mut ops = vec![rect([0.0, 0.0], [w, bar], fill, Some(palette.grid))];
    for (i, s) in stops.iter().enumerate() {
        let x = s.at * w;
        let ring = if selected == Some(i) { palette.accent } else { palette.ink };
        ops.push(DrawOp::Polygon(PolygonOp {
            points: vec![[x, bar], [x + 5.0, h], [x - 5.0, h]],
            fill: Some(Paint::Solid(s.rgba)),
            stroke: Some(ring),
            stroke_width: Some(1.0),
        }));
    }
    ops
}

impl ColorWheel {
    pub const DEFAULT_SIZE: f32 = 160.0;
    pub const BAR: f32 = 16.0;
    pub const GAP: f32 = 8.0;

    pub fn check(&self) -> Result<(), UiError> {
        control(&self.id, &self.label, self.hint.as_deref())?;
        if !self.rgba.iter().all(|v| unit(*v)) || self.size.is_some_and(|s| !(32.0..=MAX_CANVAS_SIDE).contains(&s)) {
            return bad(&self.id, "an invalid colour or size");
        }
        Ok(())
    }

    pub fn diameter(&self) -> f32 {
        self.size.unwrap_or(Self::DEFAULT_SIZE)
    }

    pub fn canvas_size(d: f32) -> [f32; 2] {
        [d + Self::GAP + Self::BAR, d]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelPart {
    Disc,
    Value,
}

pub fn hsv(rgba: [f32; 4]) -> [f32; 3] {
    let [r, g, b, _] = rgba;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max <= f32::EPSILON { 0.0 } else { d / max };
    [h, s, max]
}

pub fn rgb(h: f32, s: f32, v: f32, a: f32) -> [f32; 4] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let c = v * s;
    let x = c * (1.0 - (h6.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m, a]
}

pub fn wheel_part(at: [f32; 2], d: f32) -> WheelPart {
    if at[0] > d + ColorWheel::GAP / 2.0 { WheelPart::Value } else { WheelPart::Disc }
}

pub fn wheel_pick(rgba: [f32; 4], part: WheelPart, at: [f32; 2], d: f32) -> [f32; 4] {
    let [h, s, v] = hsv(rgba);
    match part {
        WheelPart::Disc => {
            let r = d / 2.0;
            let (dx, dy) = (at[0] - r, r - at[1]);
            let sat = (dx.hypot(dy) / r).clamp(0.0, 1.0);
            let hue = if sat <= f32::EPSILON { h } else { dy.atan2(dx) / std::f32::consts::TAU };
            rgb(hue, sat, if v <= f32::EPSILON { 1.0 } else { v }, rgba[3])
        }
        WheelPart::Value => rgb(h, s, (1.0 - at[1] / d).clamp(0.0, 1.0), rgba[3]),
    }
}

pub fn wheel_marker(rgba: [f32; 4], d: f32) -> [f32; 2] {
    let [h, s, _] = hsv(rgba);
    let r = d / 2.0;
    let a = h * std::f32::consts::TAU;
    [r + r * s * a.cos(), r - r * s * a.sin()]
}

pub fn wheel_scene(rgba: [f32; 4], d: f32, palette: Palette) -> Vec<DrawOp> {
    let [h, s, v] = hsv(rgba);
    let r = d / 2.0;
    let c = [r, r];
    let wedges = 36;
    let at = |a: f32| [c[0] + r * a.cos(), c[1] - r * a.sin()];
    let mut ops = Vec::with_capacity(wedges + 5);
    for k in 0..wedges {
        let step = std::f32::consts::TAU / wedges as f32;
        let a0 = k as f32 * step;
        let mid = a0 + step / 2.0;
        let stops = vec![Stop { at: 0.0, rgba: [v, v, v, 1.0] }, Stop { at: 1.0, rgba: rgb(mid / std::f32::consts::TAU, 1.0, v, 1.0) }];
        ops.push(DrawOp::Polygon(PolygonOp {
            points: vec![c, at(a0), at(mid), at(a0 + step)],
            fill: Some(Paint::Gradient(Gradient::Radial { center: c, radius: r, stops })),
            stroke: None,
            stroke_width: None,
        }));
    }
    ops.push(DrawOp::Circle(CircleOp { center: c, radius: r, fill: Paint::Solid([0.0; 4]), stroke: Some(palette.grid), stroke_width: Some(1.0) }));
    let x0 = d + ColorWheel::GAP;
    let top = rgb(h, s, 1.0, 1.0);
    let bar = Paint::Gradient(Gradient::Linear {
        from: [x0, 0.0],
        to: [x0, d],
        stops: vec![Stop { at: 0.0, rgba: top }, Stop { at: 1.0, rgba: [0.0, 0.0, 0.0, 1.0] }],
    });
    ops.push(rect([x0, 0.0], [x0 + ColorWheel::BAR, d], bar, Some(palette.grid)));
    ops.push(DrawOp::Circle(CircleOp {
        center: wheel_marker(rgba, d),
        radius: 5.0,
        fill: Paint::Solid([0.0; 4]),
        stroke: Some(palette.ink),
        stroke_width: Some(2.0),
    }));
    let y = (1.0 - v) * d;
    ops.push(line([x0 - 2.0, y], [x0 + ColorWheel::BAR + 2.0, y], 2.0, palette.ink));
    ops
}

impl ImageView {
    pub fn check(&self) -> Result<(), UiError> {
        control(&self.id, &self.label, self.hint.as_deref())?;
        id(&self.lease, "lease")?;
        if self.width == 0 || self.height == 0 || self.width > MAX_LEASE_SIDE || self.height > MAX_LEASE_SIDE || !size_ok(self.size) {
            return bad(&self.id, "an invalid image size");
        }
        Ok(())
    }

    pub fn size(&self) -> [f32; 2] {
        self.size.unwrap_or_else(|| {
            let (w, h) = (self.width as f32, self.height as f32);
            let k = (512.0 / w.max(h)).min(1.0);
            [w * k, h * k]
        })
    }

    pub fn to_pixels(&self, at: [f32; 2]) -> [f32; 2] {
        let [w, h] = self.size();
        [at[0] * self.width as f32 / w, at[1] * self.height as f32 / h]
    }

    pub fn scene(&self, palette: Palette) -> Vec<DrawOp> {
        let size = self.size();
        vec![
            rect([0.0, 0.0], size, Paint::Solid(palette.bg), None),
            DrawOp::Image(ImageOp { image: self.lease.clone(), min: [0.0, 0.0], max: size, uv: None, tint: None }),
            DrawOp::Rect(RectOp {
                min: [0.0, 0.0],
                max: size,
                fill: Paint::Solid([0.0; 4]),
                stroke: Some(palette.grid),
                stroke_width: Some(1.0),
                radius: None,
            }),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeRow<'a> {
    pub item: &'a TreeItem,
    pub depth: usize,
    pub open: bool,
}

impl Tree {
    pub fn check(&self) -> Result<usize, UiError> {
        control(&self.id, &self.label, self.hint.as_deref())?;
        super::tree::hint(self.empty.as_deref())?;
        let mut keys = BTreeSet::new();
        let mut parents = BTreeSet::new();
        let mut stack: Vec<(&TreeItem, usize)> = self.items.iter().map(|i| (i, 1)).collect();
        let mut count = 0usize;
        while let Some((item, depth)) = stack.pop() {
            count += 1;
            if depth > MAX_DEPTH || count > MAX_NODES {
                return bad(&self.id, "too many or too deeply nested items").map(|_| 0);
            }
            id(&item.key, "tree item key")?;
            label(&item.label, &self.id)?;
            icon_name(item.icon.as_deref())?;
            if let Some(d) = &item.detail {
                text_len(d, MAX_TEXT, &self.id)?;
            }
            if !keys.insert(item.key.as_str()) {
                return bad(&self.id, &format!("a duplicate key \"{}\"", item.key)).map(|_| 0);
            }
            if !item.children.is_empty() {
                parents.insert(item.key.as_str());
            }
            stack.extend(item.children.iter().map(|c| (c, depth + 1)));
        }
        let allowed = match self.selection {
            Selection::None => 0,
            Selection::Single => 1,
            Selection::Multi => usize::MAX,
        };
        if self.selected.len() > allowed || self.selected.iter().any(|k| !keys.contains(k.as_str())) {
            return bad(&self.id, "a selection it does not allow").map(|_| 0);
        }
        if self.expanded.iter().any(|k| !parents.contains(k.as_str())) {
            return bad(&self.id, "expanded items without children").map(|_| 0);
        }
        if self.max_height.is_some_and(|h| !(h.is_finite() && h > 0.0 && h <= MAX_HEIGHT)) {
            return bad(&self.id, "an invalid height").map(|_| 0);
        }
        Ok(count)
    }

    pub fn rows<'a>(&'a self, open: &BTreeSet<String>) -> Vec<TreeRow<'a>> {
        let mut out = Vec::new();
        let mut stack: Vec<(&TreeItem, usize)> = self.items.iter().rev().map(|i| (i, 0)).collect();
        while let Some((item, depth)) = stack.pop() {
            let is_open = !item.children.is_empty() && open.contains(&item.key);
            out.push(TreeRow { item, depth, open: is_open });
            if is_open {
                stack.extend(item.children.iter().rev().map(|c| (c, depth + 1)));
            }
        }
        out
    }
}

impl Split {
    pub fn check(&self) -> Result<(), UiError> {
        id(&self.id, "split id")?;
        if !(self.ratio.is_finite() && (MIN_SPLIT_RATIO..=1.0 - MIN_SPLIT_RATIO).contains(&self.ratio)) {
            return bad(&self.id, "a ratio outside 0.05..=0.95");
        }
        Ok(())
    }
}

pub fn split_ratio(at: f32, total: f32) -> f32 {
    if !(at.is_finite() && total.is_finite() && total > 0.0) {
        return 0.5;
    }
    (at / total).clamp(MIN_SPLIT_RATIO, 1.0 - MIN_SPLIT_RATIO)
}

pub fn split_sizes(total: f32, ratio: f32, gap: f32) -> [f32; 2] {
    let room = (total - gap).max(0.0);
    let first = room * ratio.clamp(MIN_SPLIT_RATIO, 1.0 - MIN_SPLIT_RATIO);
    [first, room - first]
}

fn rect(min: [f32; 2], max: [f32; 2], fill: Paint, stroke: Option<[f32; 4]>) -> DrawOp {
    DrawOp::Rect(RectOp { min, max, fill, stroke, stroke_width: stroke.map(|_| 1.0), radius: None })
}

fn line(from: [f32; 2], to: [f32; 2], width: f32, rgba: [f32; 4]) -> DrawOp {
    DrawOp::Line(LineOp { from, to, width, rgba })
}

#[cfg(test)]
mod tests;
