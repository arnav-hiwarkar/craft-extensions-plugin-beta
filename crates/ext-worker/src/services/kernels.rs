use rayon::prelude::*;
use serde_json::{Value, json};

pub type Halt<'a> = dyn Fn() -> bool + Sync + 'a;

const MAX_RADIUS: f32 = 512.0;
const MAX_CONVOLVE: usize = 15;
const MAX_SPLATS: usize = 1_000_000;
const MAX_CURVE: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub px: Vec<f32>,
}

impl Image {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, px: vec![0.0; width * height * 4] }
    }
    fn at(&self, x: isize, y: isize) -> [f32; 4] {
        let x = x.clamp(0, self.width as isize - 1) as usize;
        let y = y.clamp(0, self.height as isize - 1) as usize;
        let i = (y * self.width + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }
    fn sample(&self, x: f32, y: f32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 || !x.is_finite() || !y.is_finite() {
            return [0.0; 4];
        }
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as isize, y0 as isize);
        let mut out = [0.0; 4];
        for (dx, dy, w) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
            let p = self.at(x0 + dx, y0 + dy);
            for c in 0..4 {
                out[c] += p[c] * w;
            }
        }
        out
    }
}

fn rows(stop: &Halt<'_>, out: &mut [f32], width: usize, f: impl Fn(usize, &mut [f32]) + Sync) {
    let stride = width * 4;
    if stride == 0 {
        return;
    }
    out.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
        if !stop() {
            f(y, row);
        }
    });
}

fn num(args: &Value, k: &str, default: f32) -> f32 {
    args.get(k).and_then(Value::as_f64).map_or(default, |v| v as f32)
}

fn floats(args: &Value, k: &str, max: usize) -> Result<Option<Vec<f32>>, String> {
    let Some(v) = args.get(k) else { return Ok(None) };
    let a = v.as_array().ok_or_else(|| format!("{k} must be a list of numbers"))?;
    if a.len() > max {
        return Err(format!("{k} has more than {max} values"));
    }
    a.iter()
        .map(|x| x.as_f64().map(|f| f as f32).filter(|f| f.is_finite()).ok_or_else(|| format!("{k} must hold finite numbers")))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn gaussian_weights(radius: f32) -> Vec<f32> {
    let r = radius.ceil() as isize;
    let sigma = (radius / 3.0).max(0.3);
    let mut w: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = w.iter().sum();
    w.iter_mut().for_each(|v| *v /= sum);
    w
}

fn separable(stop: &Halt<'_>, img: &mut Image, weights: &[f32]) {
    let r = (weights.len() / 2) as isize;
    let src = img.clone();
    rows(stop, &mut img.px, img.width, |y, row| {
        for x in 0..src.width {
            let mut acc = [0.0f32; 4];
            for (k, w) in weights.iter().enumerate() {
                let p = src.at(x as isize + k as isize - r, y as isize);
                for c in 0..4 {
                    acc[c] += p[c] * w;
                }
            }
            row[x * 4..x * 4 + 4].copy_from_slice(&acc);
        }
    });
    let src = img.clone();
    rows(stop, &mut img.px, img.width, |y, row| {
        for x in 0..src.width {
            let mut acc = [0.0f32; 4];
            for (k, w) in weights.iter().enumerate() {
                let p = src.at(x as isize, y as isize + k as isize - r);
                for c in 0..4 {
                    acc[c] += p[c] * w;
                }
            }
            row[x * 4..x * 4 + 4].copy_from_slice(&acc);
        }
    });
}

fn blur(stop: &Halt<'_>, img: &mut Image, radius: f32, kind: &str) -> Result<(), String> {
    if !(0.0..=MAX_RADIUS).contains(&radius) {
        return Err(format!("radius must be 0..={MAX_RADIUS}"));
    }
    if radius < 0.5 {
        return Ok(());
    }
    match kind {
        "gaussian" if radius <= 8.0 => separable(stop, img, &gaussian_weights(radius)),
        "gaussian" => {
            for r in box_radii_for_gaussian(radius / 3.0, 3) {
                box_blur(stop, img, r);
            }
        }
        "box" => box_blur(stop, img, radius.round() as usize),
        _ => return Err("kind must be gaussian or box".into()),
    }
    Ok(())
}

fn box_radii_for_gaussian(sigma: f32, passes: usize) -> Vec<usize> {
    let n = passes as f32;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1) as f32;
    let m = ((12.0 * sigma * sigma - n * lower * lower - 4.0 * n * lower - 3.0 * n) / (-4.0 * lower - 4.0)).round();
    (0..passes).map(|i| if (i as f32) < m { lower } else { lower + 2.0 }).map(|w| ((w - 1.0) / 2.0) as usize).collect()
}

fn box_rows(stop: &Halt<'_>, img: &mut Image, r: usize) {
    let width = img.width;
    let inv = 1.0 / (2 * r + 1) as f32;
    rows(stop, &mut img.px, width, |_, row| {
        let src = row.to_vec();
        let last = width as isize - 1;
        let at = |x: isize| x.clamp(0, last) as usize * 4;
        let mut sum = [0.0f32; 4];
        for i in -(r as isize)..=(r as isize) {
            for c in 0..4 {
                sum[c] += src[at(i) + c];
            }
        }
        for x in 0..width {
            for c in 0..4 {
                row[x * 4 + c] = sum[c] * inv;
            }
            let (add, sub) = (at(x as isize + r as isize + 1), at(x as isize - r as isize));
            for c in 0..4 {
                sum[c] += src[add + c] - src[sub + c];
            }
        }
    });
}

fn transpose(stop: &Halt<'_>, img: &Image) -> Image {
    let mut out = Image::new(img.height, img.width);
    let (w, h) = (img.width, img.height);
    rows(stop, &mut out.px, h, |x, row| {
        for y in 0..h {
            let i = (y * w + x) * 4;
            row[y * 4..y * 4 + 4].copy_from_slice(&img.px[i..i + 4]);
        }
    });
    out
}

fn box_blur(stop: &Halt<'_>, img: &mut Image, r: usize) {
    if r == 0 {
        return;
    }
    box_rows(stop, img, r);
    let mut t = transpose(stop, img);
    box_rows(stop, &mut t, r);
    *img = transpose(stop, &t);
}

fn directional_blur(stop: &Halt<'_>, img: &mut Image, angle_deg: f32, length: f32) -> Result<(), String> {
    if !(0.0..=2048.0).contains(&length) || !angle_deg.is_finite() {
        return Err("length must be 0..=2048 and angle finite".into());
    }
    let steps = length.ceil().max(1.0) as usize;
    let (dx, dy) = (angle_deg.to_radians().cos(), angle_deg.to_radians().sin());
    let src = img.clone();
    rows(stop, &mut img.px, img.width, |y, row| {
        for x in 0..src.width {
            let mut acc = [0.0f32; 4];
            for s in 0..=steps {
                let t = if steps == 0 { 0.0 } else { s as f32 / steps as f32 - 0.5 } * length;
                let p = src.sample(x as f32 + 0.5 + dx * t, y as f32 + 0.5 + dy * t);
                for c in 0..4 {
                    acc[c] += p[c];
                }
            }
            for c in 0..4 {
                row[x * 4 + c] = acc[c] / (steps + 1) as f32;
            }
        }
    });
    Ok(())
}

fn convolve(stop: &Halt<'_>, img: &mut Image, size: usize, weights: &[f32], divisor: f32, bias: f32) -> Result<(), String> {
    if size.is_multiple_of(2) || size == 0 || size > MAX_CONVOLVE || weights.len() != size * size {
        return Err(format!("size must be odd and at most {MAX_CONVOLVE}, with size×size weights"));
    }
    if divisor == 0.0 || !divisor.is_finite() {
        return Err("divisor must be non-zero".into());
    }
    let r = (size / 2) as isize;
    let src = img.clone();
    rows(stop, &mut img.px, img.width, |y, row| {
        for x in 0..src.width {
            let mut acc = [0.0f32; 4];
            for ky in 0..size {
                for kx in 0..size {
                    let w = weights[ky * size + kx];
                    let p = src.at(x as isize + kx as isize - r, y as isize + ky as isize - r);
                    for c in 0..4 {
                        acc[c] += p[c] * w;
                    }
                }
            }
            for c in 0..4 {
                row[x * 4 + c] = acc[c] / divisor + bias;
            }
        }
    });
    clamp_premultiplied(img);
    Ok(())
}

fn morphology(stop: &Halt<'_>, img: &mut Image, radius: f32, dilate: bool) -> Result<(), String> {
    if !(0.0..=MAX_RADIUS).contains(&radius) {
        return Err(format!("radius must be 0..={MAX_RADIUS}"));
    }
    let r = radius.round() as isize;
    if r == 0 {
        return Ok(());
    }
    let pick = |a: f32, b: f32| if dilate { a.max(b) } else { a.min(b) };
    for horizontal in [true, false] {
        let src = img.clone();
        rows(stop, &mut img.px, img.width, |y, row| {
            for x in 0..src.width {
                let mut acc = src.at(x as isize, y as isize);
                for k in -r..=r {
                    let p = if horizontal { src.at(x as isize + k, y as isize) } else { src.at(x as isize, y as isize + k) };
                    for c in 0..4 {
                        acc[c] = pick(acc[c], p[c]);
                    }
                }
                row[x * 4..x * 4 + 4].copy_from_slice(&acc);
            }
        });
    }
    Ok(())
}

fn per_pixel(stop: &Halt<'_>, img: &mut Image, f: impl Fn([f32; 4]) -> [f32; 4] + Sync) {
    let width = img.width;
    rows(stop, &mut img.px, width, |_, row| {
        for p in row.as_chunks_mut::<4>().0 {
            let a = p[3];
            let straight = if a > 0.0 { [p[0] / a, p[1] / a, p[2] / a, a] } else { [0.0, 0.0, 0.0, 0.0] };
            let o = f(straight);
            let oa = o[3].clamp(0.0, 1.0);
            p.copy_from_slice(&[o[0] * oa, o[1] * oa, o[2] * oa, oa]);
        }
    });
}

fn color_matrix(stop: &Halt<'_>, img: &mut Image, m: &[f32]) -> Result<(), String> {
    if m.len() != 20 {
        return Err("matrix must have 20 values (4 rows of r, g, b, a, offset)".into());
    }
    per_pixel(stop, img, |p| {
        let mut o = [0.0; 4];
        for (r, out) in o.iter_mut().enumerate() {
            *out = m[r * 5] * p[0] + m[r * 5 + 1] * p[1] + m[r * 5 + 2] * p[2] + m[r * 5 + 3] * p[3] + m[r * 5 + 4];
        }
        o
    });
    Ok(())
}

fn sample_curve(curve: &[f32], v: f32) -> f32 {
    let n = curve.len();
    if n < 2 {
        return v;
    }
    let t = v.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = (t.floor() as usize).min(n - 2);
    let f = t - i as f32;
    curve[i] * (1.0 - f) + curve[i + 1] * f
}

fn curves(stop: &Halt<'_>, img: &mut Image, args: &Value) -> Result<(), String> {
    let mut list = Vec::new();
    for k in ["rgb", "r", "g", "b", "a"] {
        let c = floats(args, k, MAX_CURVE)?;
        if c.as_ref().is_some_and(|c| c.len() < 2) {
            return Err(format!("{k} needs at least 2 values"));
        }
        list.push(c);
    }
    let [rgb, r, g, b, a]: [Option<Vec<f32>>; 5] = list.try_into().map_err(|_| "internal")?;
    per_pixel(stop, img, |p| {
        let mut o = p;
        if let Some(c) = &rgb {
            for v in o.iter_mut().take(3) {
                *v = sample_curve(c, *v);
            }
        }
        for (i, c) in [&r, &g, &b, &a].into_iter().enumerate() {
            if let Some(c) = c {
                o[i] = sample_curve(c, o[i]);
            }
        }
        o
    });
    Ok(())
}

const BLEND_MODES: &[&str] = &["normal", "add", "screen", "multiply", "overlay", "soft-light", "lighten", "darken", "difference"];

fn blend_channel(mode: &str, b: f32, s: f32) -> f32 {
    match mode {
        "add" => b + s,
        "screen" => b + s - b * s,
        "multiply" => b * s,
        "overlay" => {
            if b <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        "soft-light" => {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }
        "lighten" => b.max(s),
        "darken" => b.min(s),
        "difference" => (b - s).abs(),
        _ => s,
    }
}

fn blend(stop: &Halt<'_>, img: &mut Image, src: &Image, mode: &str, opacity: f32) -> Result<(), String> {
    if !BLEND_MODES.contains(&mode) {
        return Err(format!("mode must be one of {}", BLEND_MODES.join(", ")));
    }
    if src.width != img.width || src.height != img.height {
        return Err("src must be the same size as image".into());
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let width = img.width;
    rows(stop, &mut img.px, width, |y, row| {
        for x in 0..width {
            let i = (y * width + x) * 4;
            let d = &mut row[x * 4..x * 4 + 4];
            let s = &src.px[i..i + 4];
            let (ab, as_) = (d[3], s[3] * opacity);
            let unb = |c: f32, a: f32| if a > 0.0 { c / a } else { 0.0 };
            for c in 0..3 {
                let (b, sc) = (unb(d[c], ab), unb(s[c], s[3]));
                let mixed = blend_channel(mode, b, sc);
                d[c] = (1.0 - as_) * d[c] + as_ * ((1.0 - ab) * sc + ab * mixed);
            }
            d[3] = as_ + ab * (1.0 - as_);
        }
    });
    clamp_premultiplied(img);
    Ok(())
}

fn hash(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 0x00ff_ffff as f32
}

fn value_noise(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let (x0, y0, z0) = (x.floor(), y.floor(), z.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (fx, fy, fz) = (s(x - x0), s(y - y0), s(z - z0));
    let (xi, yi, zi) = (x0 as i32, y0 as i32, z0 as i32);
    let mut v = 0.0;
    for (dz, wz) in [(0, 1.0 - fz), (1, fz)] {
        for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
            for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                v += hash(xi + dx, yi + dy, zi + dz, seed) * wx * wy * wz;
            }
        }
    }
    v
}

fn noise(stop: &Halt<'_>, img: &mut Image, scale: f32, octaves: u32, seed: u32, z: f32, multiply: bool) -> Result<(), String> {
    if !(scale.is_finite() && scale > 0.0) || !(1..=12).contains(&octaves) || !z.is_finite() {
        return Err("scale must be positive and octaves 1..=12".into());
    }
    let width = img.width;
    rows(stop, &mut img.px, width, |y, row| {
        for x in 0..width {
            let (mut amp, mut freq, mut sum, mut norm) = (1.0, 1.0 / scale, 0.0, 0.0);
            for o in 0..octaves {
                sum += amp * value_noise(x as f32 * freq, y as f32 * freq, z + o as f32 * 17.0, seed);
                norm += amp;
                amp *= 0.5;
                freq *= 2.0;
            }
            let n = sum / norm;
            let p = &mut row[x * 4..x * 4 + 4];
            if multiply {
                for c in p.iter_mut().take(3) {
                    *c *= n;
                }
            } else {
                p.copy_from_slice(&[n, n, n, 1.0]);
            }
        }
    });
    Ok(())
}

fn resample(stop: &Halt<'_>, src: &Image, dst: &mut Image) {
    let (sx, sy) = (src.width as f32 / dst.width as f32, src.height as f32 / dst.height as f32);
    let (tx, ty) = (sx.ceil().max(1.0) as usize, sy.ceil().max(1.0) as usize);
    let width = dst.width;
    rows(stop, &mut dst.px, width, |y, row| {
        for x in 0..width {
            let mut acc = [0.0f32; 4];
            for j in 0..ty {
                for i in 0..tx {
                    let p = src.sample((x as f32 + (i as f32 + 0.5) / tx as f32) * sx, (y as f32 + (j as f32 + 0.5) / ty as f32) * sy);
                    for c in 0..4 {
                        acc[c] += p[c];
                    }
                }
            }
            let n = (tx * ty) as f32;
            for c in 0..4 {
                row[x * 4 + c] = acc[c] / n;
            }
        }
    });
}

fn warp_affine(stop: &Halt<'_>, src: &Image, dst: &mut Image, m: &[f32]) -> Result<(), String> {
    if m.len() != 6 {
        return Err("matrix must have 6 values [a, b, c, d, e, f]".into());
    }
    let det = m[0] * m[4] - m[1] * m[3];
    if det.abs() < 1e-9 {
        return Err("matrix is not invertible".into());
    }
    let inv = [m[4] / det, -m[1] / det, (m[1] * m[5] - m[4] * m[2]) / det, -m[3] / det, m[0] / det, (m[3] * m[2] - m[0] * m[5]) / det];
    let width = dst.width;
    rows(stop, &mut dst.px, width, |y, row| {
        for x in 0..width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (u, v) = (inv[0] * px + inv[1] * py + inv[2], inv[3] * px + inv[4] * py + inv[5]);
            let inside = u >= 0.0 && v >= 0.0 && u <= src.width as f32 && v <= src.height as f32;
            let p = if inside { src.sample(u, v) } else { [0.0; 4] };
            row[x * 4..x * 4 + 4].copy_from_slice(&p);
        }
    });
    Ok(())
}

fn splat(stop: &Halt<'_>, img: &mut Image, splats: &[f32]) -> Result<(), String> {
    if !splats.len().is_multiple_of(8) || splats.len() / 8 > MAX_SPLATS {
        return Err(format!("points must be groups of 8 floats, at most {MAX_SPLATS} groups"));
    }
    if splats.iter().any(|v| !v.is_finite()) {
        return Err("points must be finite".into());
    }
    let width = img.width;
    rows(stop, &mut img.px, width, |y, row| {
        let yc = y as f32 + 0.5;
        for s in splats.as_chunks::<8>().0 {
            let (sx, sy, r) = (s[0], s[1], s[2].clamp(0.0, MAX_RADIUS));
            if r <= 0.0 || (yc - sy).abs() > r {
                continue;
            }
            let hard = s[7].clamp(0.0, 1.0);
            let x0 = ((sx - r).floor().max(0.0) as usize).min(width);
            let x1 = ((sx + r).ceil().max(0.0) as usize).min(width);
            for x in x0..x1 {
                let d = ((x as f32 + 0.5 - sx).powi(2) + (yc - sy).powi(2)).sqrt() / r;
                if d >= 1.0 {
                    continue;
                }
                let fall = if d <= hard { 1.0 } else { 1.0 - (d - hard) / (1.0 - hard).max(1e-6) };
                let w = fall * fall * (3.0 - 2.0 * fall) * s[6].clamp(0.0, 1.0);
                let p = &mut row[x * 4..x * 4 + 4];
                for c in 0..3 {
                    p[c] += s[3 + c].max(0.0) * w;
                }
                p[3] = (p[3] + w).min(1.0);
            }
        }
    });
    Ok(())
}

fn histogram(img: &Image) -> Value {
    let mut bins = vec![[0u64; 256]; 4];
    for p in img.px.as_chunks::<4>().0 {
        let a = p[3];
        let v = if a > 0.0 { [p[0] / a, p[1] / a, p[2] / a, a] } else { [0.0; 4] };
        for c in 0..4 {
            bins[c][(v[c].clamp(0.0, 1.0) * 255.0).round() as usize] += 1;
        }
    }
    json!({ "r": bins[0].to_vec(), "g": bins[1].to_vec(), "b": bins[2].to_vec(), "a": bins[3].to_vec() })
}

fn clamp_premultiplied(img: &mut Image) {
    for p in img.px.as_chunks_mut::<4>().0 {
        p[3] = if p[3].is_finite() { p[3].clamp(0.0, 1.0) } else { 0.0 };
        for c in 0..3 {
            p[c] = if p[c].is_finite() { p[c].clamp(0.0, p[3].max(0.0) * 64.0) } else { 0.0 };
        }
    }
}

pub struct Spec {
    pub op: &'static str,
    pub reads: &'static [&'static str],
    pub writes: bool,
}

const fn spec(op: &'static str, reads: &'static [&'static str], writes: bool) -> Spec {
    Spec { op, reads, writes }
}

const KERNELS: &[Spec] = &[
    spec("kernel.blur", &["image"], true),
    spec("kernel.directional_blur", &["image"], true),
    spec("kernel.convolve", &["image"], true),
    spec("kernel.morphology", &["image"], true),
    spec("kernel.bilateral", &["image"], true),
    spec("kernel.color_matrix", &["image"], true),
    spec("kernel.curves", &["image"], true),
    spec("kernel.blend", &["image", "src"], true),
    spec("kernel.mix", &["image", "src"], true),
    spec("kernel.mix_masked", &["image", "src", "mask"], true),
    spec("kernel.noise", &["image"], true),
    spec("kernel.hsl_range", &["image"], true),
    spec("kernel.resample", &["image", "src"], true),
    spec("kernel.warp_affine", &["image", "src"], true),
    spec("kernel.splat", &["image"], true),
    spec("kernel.histogram", &["image"], false),
];

pub fn lookup(op: &str) -> Option<&'static Spec> {
    KERNELS.iter().find(|k| k.op == op)
}

const MAX_BILATERAL: f32 = 32.0;

fn bilateral(stop: &Halt<'_>, img: &mut Image, radius: f32, tolerance: f32) -> Result<(), String> {
    if !(0.0..=MAX_BILATERAL).contains(&radius) || !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(format!("radius must be 0..={MAX_BILATERAL} and tolerance positive"));
    }
    let r = radius.round() as isize;
    if r == 0 {
        return Ok(());
    }
    let sigma_space = (radius / 2.0).max(0.5);
    let space: Vec<f32> =
        (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (-((dx * dx + dy * dy) as f32) / (2.0 * sigma_space * sigma_space)).exp())).collect();
    let range = 1.0 / (2.0 * tolerance * tolerance);
    let cutoff = 16.0 / range;
    let steps = 4096.0 / cutoff;
    let table: Vec<f32> = (0..=4096).map(|i| (-(i as f32 / steps) * range).exp()).collect();
    let src = img.clone();
    rows(stop, &mut img.px, img.width, |y, row| {
        for x in 0..src.width {
            let centre = src.at(x as isize, y as isize);
            let (mut acc, mut total) = ([0.0f32; 4], 0.0f32);
            for (k, w_space) in space.iter().enumerate() {
                let (dx, dy) = ((k as isize % (2 * r + 1)) - r, (k as isize / (2 * r + 1)) - r);
                let p = src.at(x as isize + dx, y as isize + dy);
                let d = (0..3).map(|c| (p[c] - centre[c]).powi(2)).sum::<f32>();
                if d >= cutoff {
                    continue;
                }
                let w = w_space * table[(d * steps) as usize];
                for c in 0..4 {
                    acc[c] += p[c] * w;
                }
                total += w;
            }
            for c in 0..4 {
                row[x * 4 + c] = acc[c] / total.max(f32::MIN_POSITIVE);
            }
        }
    });
    Ok(())
}

fn luminance(p: &[f32]) -> f32 {
    let a = p[3];
    if a <= 0.0 {
        return 0.0;
    }
    ((0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) / a).clamp(0.0, 1.0) * a
}

fn mix(stop: &Halt<'_>, img: &mut Image, src: &Image, amount: f32, mask: Option<&Image>) -> Result<(), String> {
    if !(0.0..=1.0).contains(&amount) {
        return Err("amount must be 0..=1".into());
    }
    if src.width != img.width || src.height != img.height || mask.is_some_and(|m| m.width != img.width || m.height != img.height) {
        return Err("src and mask must be the same size as image".into());
    }
    let width = img.width;
    rows(stop, &mut img.px, width, |y, row| {
        for x in 0..width {
            let i = (y * width + x) * 4;
            let t = amount * mask.map_or(1.0, |m| luminance(&m.px[i..i + 4]));
            for c in 0..4 {
                row[x * 4 + c] += (src.px[i + c] - row[x * 4 + c]) * t;
            }
        }
    });
    Ok(())
}

fn hsl(r: f32, g: f32, b: f32) -> [f32; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= f32::EPSILON {
        return [0.0, 0.0, l];
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON);
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    [h, s.clamp(0.0, 1.0), l]
}

fn soft_band(v: f32, lo: f32, hi: f32, soft: f32) -> f32 {
    let inside = (v - lo).min(hi - v);
    (inside / soft.max(f32::EPSILON) + 1.0).clamp(0.0, 1.0)
}

fn hue_band(h: f32, lo: f32, hi: f32, soft: f32) -> f32 {
    let width = (hi - lo).rem_euclid(360.0);
    let offset = (h - lo).rem_euclid(360.0);
    let inside = if offset <= width { offset.min(width - offset) } else { -(offset - width).min(360.0 - offset) };
    (inside / soft.max(f32::EPSILON) + 1.0).clamp(0.0, 1.0)
}

fn hsl_range(stop: &Halt<'_>, img: &mut Image, hue: [f32; 2], saturation: [f32; 2], lightness: [f32; 2], softness: f32) -> Result<(), String> {
    let ok = |r: [f32; 2], max: f32| r.iter().all(|v| v.is_finite() && (0.0..=max).contains(v));
    if !ok(hue, 360.0) || !ok(saturation, 1.0) || !ok(lightness, 1.0) || !(0.0..=1.0).contains(&softness) {
        return Err("hue must be within 0..=360, saturation and lightness within 0..=1, softness 0..=1".into());
    }
    let width = img.width;
    rows(stop, &mut img.px, width, |_, row| {
        for p in row.as_chunks_mut::<4>().0 {
            let a = p[3];
            let m = if a > 0.0 {
                let [h, s, l] = hsl(p[0] / a, p[1] / a, p[2] / a);
                hue_band(h, hue[0], hue[1], softness * 360.0)
                    * soft_band(s, saturation[0], saturation[1], softness)
                    * soft_band(l, lightness[0], lightness[1], softness)
                    * a
            } else {
                0.0
            };
            p.copy_from_slice(&[m, m, m, 1.0]);
        }
    });
    Ok(())
}

pub fn run(stop: &Halt<'_>, op: &str, args: &Value, images: &mut [Image], splats: &[f32]) -> Result<Value, String> {
    let spec = lookup(op).ok_or_else(|| format!("unknown kernel {op}"))?;
    if images.len() != spec.reads.len() {
        return Err(format!("{op} reads {} images", spec.reads.len()));
    }
    let (target, others) = images.split_first_mut().ok_or("an image is required")?;
    let other = |i: usize| others.get(i).ok_or_else(|| format!("{} is required", spec.reads.get(i + 1).copied().unwrap_or("an image")));
    let s = |k: &str, d: &'static str| args.get(k).and_then(Value::as_str).unwrap_or(d).to_owned();
    match op {
        "kernel.blur" => blur(stop, target, num(args, "radius", 0.0), &s("kind", "gaussian"))?,
        "kernel.directional_blur" => directional_blur(stop, target, num(args, "angle", 0.0), num(args, "length", 0.0))?,
        "kernel.convolve" => {
            let w = floats(args, "weights", MAX_CONVOLVE * MAX_CONVOLVE)?.ok_or("weights are required")?;
            let size = args.get("size").and_then(Value::as_u64).unwrap_or(3) as usize;
            convolve(stop, target, size, &w, num(args, "divisor", 1.0), num(args, "bias", 0.0))?;
        }
        "kernel.morphology" => {
            let dilate = match s("op", "dilate").as_str() {
                "dilate" => true,
                "erode" => false,
                _ => return Err("op must be dilate or erode".into()),
            };
            morphology(stop, target, num(args, "radius", 0.0), dilate)?;
        }
        "kernel.bilateral" => bilateral(stop, target, num(args, "radius", 0.0), num(args, "tolerance", 0.1))?,
        "kernel.color_matrix" => color_matrix(stop, target, &floats(args, "matrix", 20)?.ok_or("matrix is required")?)?,
        "kernel.curves" => curves(stop, target, args)?,
        "kernel.blend" => blend(stop, target, other(0)?, &s("mode", "normal"), num(args, "opacity", 1.0))?,
        "kernel.mix" => mix(stop, target, other(0)?, num(args, "amount", 1.0), None)?,
        "kernel.mix_masked" => mix(stop, target, other(0)?, num(args, "amount", 1.0), Some(other(1)?))?,
        "kernel.noise" => {
            let multiply = match s("mode", "fill").as_str() {
                "fill" => false,
                "multiply" => true,
                _ => return Err("mode must be fill or multiply".into()),
            };
            let octaves = args.get("octaves").and_then(Value::as_u64).unwrap_or(4) as u32;
            let seed = args.get("seed").and_then(Value::as_u64).unwrap_or(0) as u32;
            noise(stop, target, num(args, "scale", 32.0), octaves, seed, num(args, "z", 0.0), multiply)?;
        }
        "kernel.hsl_range" => {
            let pair = |k: &str, max: f32| -> Result<[f32; 2], String> {
                let v = floats(args, k, 2)?.unwrap_or_else(|| vec![0.0, max]);
                <[f32; 2]>::try_from(v).map_err(|_| format!("{k} must be [low, high]"))
            };
            hsl_range(stop, target, pair("hue", 360.0)?, pair("saturation", 1.0)?, pair("lightness", 1.0)?, num(args, "softness", 0.1))?;
        }
        "kernel.resample" => resample(stop, other(0)?, target),
        "kernel.warp_affine" => warp_affine(stop, other(0)?, target, &floats(args, "matrix", 6)?.ok_or("matrix is required")?)?,
        "kernel.splat" => splat(stop, target, splats)?,
        "kernel.histogram" => return Ok(histogram(target)),
        _ => return Err(format!("unknown kernel {op}")),
    }
    Ok(Value::Null)
}
