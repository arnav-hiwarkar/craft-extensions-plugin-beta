use craft_ext_ipc::{Buffer, Fault, Format};

pub const SUBSAMPLES: usize = 4;
pub const JOIN_SIDES: usize = 12;
pub const MAX_SIDE: u32 = 8192;
pub const MIN_DASH: f32 = 0.25;

pub type Point = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    pub fn apply(&self, (x, y): Point) -> Point {
        (self.a * x + self.c * y + self.tx, self.b * x + self.d * y + self.ty)
    }

    pub fn then(&self, outer: &Matrix) -> Matrix {
        Matrix {
            a: self.a * outer.a + self.b * outer.c,
            b: self.a * outer.b + self.b * outer.d,
            c: self.c * outer.a + self.d * outer.c,
            d: self.c * outer.b + self.d * outer.d,
            tx: self.tx * outer.a + self.ty * outer.c + outer.tx,
            ty: self.tx * outer.b + self.ty * outer.d + outer.ty,
        }
    }

    pub fn scale(&self) -> f32 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    pub fn invert(&self) -> Option<Matrix> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < f32::EPSILON {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Matrix { a, b, c, d, tx: -(self.tx * a + self.ty * c), ty: -(self.tx * b + self.ty * d) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clip {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy)]
struct State {
    matrix: Matrix,
    clip: Clip,
}

pub struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
    state: State,
    stack: Vec<State>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub subpaths: Vec<(Vec<Point>, bool)>,
}

impl Path {
    pub fn points(&self) -> usize {
        self.subpaths.iter().map(|(p, _)| p.len()).sum()
    }

    fn current(&self) -> Option<Point> {
        self.subpaths.last().and_then(|(p, closed)| if *closed { p.first() } else { p.last() }).copied()
    }

    fn open(&mut self) -> &mut Vec<Point> {
        if self.subpaths.last().is_none_or(|(_, closed)| *closed) {
            let start = self.current();
            self.subpaths.push((start.into_iter().collect(), false));
        }
        let last = self.subpaths.len() - 1;
        &mut self.subpaths[last].0
    }

    pub fn move_to(&mut self, p: Point) {
        self.subpaths.push((vec![p], false));
    }

    pub fn line_to(&mut self, p: Point) {
        self.open().push(p);
    }

    pub fn cubic_to(&mut self, p1: Point, p2: Point, p3: Point) {
        let p0 = self.current().unwrap_or(p1);
        let points = self.open();
        if points.is_empty() {
            points.push(p0);
        }
        for i in 1..=16 {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            points.push((w[0] * p0.0 + w[1] * p1.0 + w[2] * p2.0 + w[3] * p3.0, w[0] * p0.1 + w[1] * p1.1 + w[2] * p2.1 + w[3] * p3.1));
        }
    }

    pub fn rect(&mut self, left: f32, top: f32, width: f32, height: f32) {
        let (right, bottom) = (left + width, top + height);
        self.subpaths.push((vec![(left, top), (right, top), (right, bottom), (left, bottom)], true));
    }

    pub fn arc(&mut self, center: Point, radius: f32, start: f32, sweep: f32) {
        let steps = ((sweep.abs() / 10.0).ceil() as usize).clamp(4, 72);
        let at = |deg: f32| {
            let r = deg.to_radians();
            (center.0 + radius * r.cos(), center.1 + radius * r.sin())
        };
        if self.current().is_none() {
            self.move_to(at(start));
        }
        let points = self.open();
        for i in 0..=steps {
            points.push(at(start + sweep * i as f32 / steps as f32));
        }
    }

    pub fn close(&mut self) {
        if let Some((_, closed)) = self.subpaths.last_mut() {
            *closed = true;
        }
    }
}

impl Canvas {
    pub fn load(buffer: &Buffer) -> Result<Canvas, Fault> {
        let layout = buffer.layout();
        if layout.format != Format::Rgba8 || layout.width == 0 || layout.height == 0 || layout.width > MAX_SIDE || layout.height > MAX_SIDE {
            return Err(fault(format!("a control surface is a non-empty Rgba8 lease of at most {MAX_SIDE} pixels a side")));
        }
        let (width, height) = (layout.width as usize, layout.height as usize);
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..layout.height {
            let row = buffer.row(y).ok_or_else(|| fault("the control surface is shorter than its layout".to_owned()))?;
            pixels.extend(row.chunks_exact(4).take(width).map(|p| {
                let a = f32::from(p[3]) / 255.0;
                [f32::from(p[0]) / 255.0 * a, f32::from(p[1]) / 255.0 * a, f32::from(p[2]) / 255.0 * a, a]
            }));
        }
        let clip = Clip { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        Ok(Canvas { width, height, pixels, state: State { matrix: Matrix::IDENTITY, clip }, stack: Vec::new() })
    }

    pub fn store(&self, buffer: &mut Buffer) -> Result<(), Fault> {
        for (y, line) in self.pixels.chunks_exact(self.width).enumerate() {
            let row = buffer.row_mut(y as u32).map_err(|e| fault(format!("the control surface refused a row: {e}")))?;
            for (out, p) in row.chunks_exact_mut(4).zip(line) {
                let a = p[3].clamp(0.0, 1.0);
                let straight = |c: f32| if a > 0.0 { (c / a).clamp(0.0, 1.0) } else { 0.0 };
                out.copy_from_slice(&[straight(p[0]), straight(p[1]), straight(p[2]), a].map(|v| (v * 255.0).round() as u8));
            }
        }
        Ok(())
    }

    pub fn push(&mut self) {
        self.stack.push(self.state);
    }

    pub fn pop(&mut self) -> bool {
        self.stack.pop().map(|s| self.state = s).is_some()
    }

    pub fn transform(&mut self, m: Matrix) {
        self.state.matrix = m.then(&self.state.matrix);
    }

    pub fn device_bounds(&self, left: f32, top: f32, width: f32, height: f32) -> Clip {
        let corners = [(left, top), (left + width, top), (left, top + height), (left + width, top + height)].map(|p| self.state.matrix.apply(p));
        let fold = |f: fn(f32, f32) -> f32, i: usize| corners.iter().map(|p| if i == 0 { p.0 } else { p.1 }).reduce(f).unwrap_or(0.0);
        Clip {
            left: fold(f32::min, 0).floor() as i32,
            top: fold(f32::min, 1).floor() as i32,
            right: fold(f32::max, 0).ceil() as i32,
            bottom: fold(f32::max, 1).ceil() as i32,
        }
    }

    pub fn clip(&mut self, left: f32, top: f32, width: f32, height: f32) {
        let c = self.visible(self.device_bounds(left, top, width, height));
        self.state.clip = Clip { right: c.right.max(c.left), bottom: c.bottom.max(c.top), ..c };
    }

    pub fn clip_bounds(&self) -> Clip {
        self.state.clip
    }

    pub fn fill(&mut self, path: &Path, even_odd: bool, color: [f32; 4]) {
        let m = self.state.matrix;
        let polys: Vec<Vec<Point>> = path.subpaths.iter().map(|(p, _)| p.iter().map(|&q| m.apply(q)).collect()).collect();
        self.raster(&polys, even_odd, color);
    }

    pub fn stroke(&mut self, path: &Path, width: f32, dashes: &[f32], color: [f32; 4]) {
        let m = self.state.matrix;
        let half = (width.max(0.0) * m.scale()).max(1.0) / 2.0;
        let pattern: Vec<f32> = dashes.iter().map(|d| (d * m.scale()).max(MIN_DASH)).collect();
        let mut shapes = Vec::new();
        for (points, closed) in &path.subpaths {
            let mut line: Vec<Point> = points.iter().map(|&q| m.apply(q)).collect();
            if *closed && let Some(&first) = line.first() {
                line.push(first);
            }
            for piece in dash(&line, &pattern) {
                for pair in piece.windows(2) {
                    shapes.extend(segment(pair[0], pair[1], half));
                }
                shapes.extend(piece.iter().map(|&p| disc(p, half)));
            }
        }
        self.raster(&shapes, false, color);
    }

    pub fn image(&mut self, width: usize, height: usize, pixels: &[[f32; 4]], origin: Point, scale: f32, alpha: f32) {
        let Some(inverse) = self.state.matrix.invert() else { return };
        let bounds = self.device_bounds(origin.0, origin.1, width as f32 / scale, height as f32 / scale);
        let area = self.visible(bounds);
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let (ux, uy) = inverse.apply((x as f32 + 0.5, y as f32 + 0.5));
                let (u, v) = (((ux - origin.0) * scale).floor(), ((uy - origin.1) * scale).floor());
                if u >= 0.0 && v >= 0.0 && (u as usize) < width && (v as usize) < height {
                    let p = pixels[v as usize * width + u as usize];
                    self.blend(x, y, p.map(|c| c * alpha), 1.0);
                }
            }
        }
    }

    fn visible(&self, r: Clip) -> Clip {
        let c = self.state.clip;
        Clip { left: r.left.max(c.left), top: r.top.max(c.top), right: r.right.min(c.right), bottom: r.bottom.min(c.bottom) }
    }

    fn blend(&mut self, x: i32, y: i32, premultiplied: [f32; 4], coverage: f32) {
        let dst = &mut self.pixels[y as usize * self.width + x as usize];
        let keep = 1.0 - premultiplied[3] * coverage;
        for (d, s) in dst.iter_mut().zip(premultiplied) {
            *d = s * coverage + *d * keep;
        }
    }

    fn raster(&mut self, polys: &[Vec<Point>], even_odd: bool, color: [f32; 4]) {
        let edges: Vec<(Point, Point)> = polys
            .iter()
            .filter(|p| p.len() > 1)
            .flat_map(|p| p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| (*a, *b)))
            .filter(|(a, b)| a.1 != b.1)
            .collect();
        let Some((top, bottom)) = edges.iter().flat_map(|(a, b)| [a.1, b.1]).fold(None, |acc: Option<(f32, f32)>, y| match acc {
            None => Some((y, y)),
            Some((lo, hi)) => Some((lo.min(y), hi.max(y))),
        }) else {
            return;
        };
        let area = self.visible(Clip { left: i32::MIN, top: top.floor() as i32, right: i32::MAX, bottom: bottom.ceil() as i32 });
        let area = Clip { right: area.right.min(self.width as i32), bottom: area.bottom.min(self.height as i32), ..area };
        if area.left >= area.right {
            return;
        }
        let premultiplied = [color[0] * color[3], color[1] * color[3], color[2] * color[3], color[3]];
        let mut cover = vec![0.0f32; (area.right - area.left) as usize];
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        for y in area.top..area.bottom {
            cover.iter_mut().for_each(|c| *c = 0.0);
            for s in 0..SUBSAMPLES {
                let sy = y as f32 + (s as f32 + 0.5) / SUBSAMPLES as f32;
                crossings.clear();
                crossings.extend(
                    edges
                        .iter()
                        .filter(|(a, b)| a.1.min(b.1) <= sy && sy < a.1.max(b.1))
                        .map(|(a, b)| (a.0 + (sy - a.1) * (b.0 - a.0) / (b.1 - a.1), if b.1 > a.1 { 1 } else { -1 })),
                );
                crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
                let mut winding = 0;
                for k in 0..crossings.len().saturating_sub(1) {
                    winding += crossings[k].1;
                    let inside = if even_odd { winding % 2 != 0 } else { winding != 0 };
                    if inside {
                        span(&mut cover, area.left, crossings[k].0, crossings[k + 1].0);
                    }
                }
            }
            for (i, c) in cover.iter().enumerate() {
                if *c > 0.0 {
                    self.blend(area.left + i as i32, y, premultiplied, c.min(1.0));
                }
            }
        }
    }
}

fn span(cover: &mut [f32], left: i32, from: f32, to: f32) {
    let (from, to) = ((from - left as f32).max(0.0), (to - left as f32).min(cover.len() as f32));
    if from >= to {
        return;
    }
    for px in from.floor() as usize..(to.ceil() as usize).min(cover.len()) {
        let overlap = to.min(px as f32 + 1.0) - from.max(px as f32);
        cover[px] += overlap.max(0.0) / SUBSAMPLES as f32;
    }
}

fn segment(a: Point, b: Point, half: f32) -> Option<Vec<Point>> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len == 0.0 {
        return None;
    }
    let (nx, ny) = (-dy / len * half, dx / len * half);
    Some(vec![(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)])
}

fn disc(center: Point, radius: f32) -> Vec<Point> {
    (0..JOIN_SIDES)
        .map(|i| {
            let t = -(i as f32) * std::f32::consts::TAU / JOIN_SIDES as f32;
            (center.0 + radius * t.cos(), center.1 + radius * t.sin())
        })
        .collect()
}

fn dash(line: &[Point], pattern: &[f32]) -> Vec<Vec<Point>> {
    if pattern.iter().sum::<f32>() <= 0.0 {
        return vec![line.to_vec()];
    }
    let mut pieces = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let (mut index, mut left, mut on) = (0, pattern[0], true);
    for pair in line.windows(2) {
        let (mut a, b) = (pair[0], pair[1]);
        let mut remaining = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        while remaining > 0.0 {
            let step = remaining.min(left);
            let t = step / remaining;
            let next = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            if on {
                if current.is_empty() {
                    current.push(a);
                }
                current.push(next);
            }
            (a, remaining, left) = (next, remaining - step, left - step);
            if left <= 0.0 {
                if on && !current.is_empty() {
                    pieces.push(std::mem::take(&mut current));
                }
                index = (index + 1) % pattern.len();
                (left, on) = (pattern[index], !on);
            }
        }
    }
    if !current.is_empty() {
        pieces.push(current);
    }
    pieces
}

fn fault(message: String) -> Fault {
    Fault { code: crate::cmd::BAD_VALUE, message }
}
