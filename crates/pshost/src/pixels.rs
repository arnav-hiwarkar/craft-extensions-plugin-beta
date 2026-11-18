use craft_ext_ipc::{Buffer, Format, Layout};

pub const PLANES: i16 = 4;
pub const MAX_SIDE: u32 = 300_000;
const PS_WHITE_16: u32 = 32768;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Eight,
    Sixteen,
    ThirtyTwo,
}

impl Depth {
    pub fn plane_bytes(self) -> usize {
        match self {
            Self::Eight => 1,
            Self::Sixteen => 2,
            Self::ThirtyTwo => 4,
        }
    }

    pub fn bits(self) -> i32 {
        8 * self.plane_bytes() as i32
    }

    fn of(format: Format) -> Depth {
        match format {
            Format::Rgba8 => Self::Eight,
            Format::Rgba16 => Self::Sixteen,
            Format::Rgba16F | Format::Rgba32F => Self::ThirtyTwo,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub pixels: Vec<u8>,
}

impl Image {
    pub fn read(buffer: &Buffer) -> Result<Image, String> {
        let layout = buffer.layout();
        check(layout)?;
        let depth = Depth::of(layout.format);
        let mut pixels = Vec::with_capacity(layout.width as usize * PLANES as usize * depth.plane_bytes() * layout.height as usize);
        for y in 0..layout.height {
            let row = buffer.row(y).ok_or("the source lease is shorter than its layout")?;
            match layout.format {
                Format::Rgba8 | Format::Rgba32F => pixels.extend_from_slice(row),
                Format::Rgba16 => pixels.extend(row.chunks_exact(2).flat_map(|v| to_ps16(u16::from_ne_bytes([v[0], v[1]])).to_ne_bytes())),
                Format::Rgba16F => pixels.extend(row.chunks_exact(2).flat_map(|v| half_to_f32(u16::from_ne_bytes([v[0], v[1]])).to_ne_bytes())),
            }
        }
        Ok(Image { width: layout.width, height: layout.height, format: layout.format, pixels })
    }

    pub fn write(&self, buffer: &mut Buffer) -> Result<(), String> {
        let row = self.row_bytes();
        for (y, line) in (0..self.height).zip(self.pixels.chunks_exact(row)) {
            let target = buffer.row_mut(y).map_err(|e| e.to_string())?;
            match self.format {
                Format::Rgba8 | Format::Rgba32F => target.copy_from_slice(line),
                Format::Rgba16 => {
                    for (out, v) in target.chunks_exact_mut(2).zip(line.chunks_exact(2)) {
                        out.copy_from_slice(&from_ps16(u16::from_ne_bytes([v[0], v[1]])).to_ne_bytes());
                    }
                }
                Format::Rgba16F => {
                    for (out, v) in target.chunks_exact_mut(2).zip(line.chunks_exact(4)) {
                        out.copy_from_slice(&f32_to_half(f32::from_ne_bytes([v[0], v[1], v[2], v[3]])).to_ne_bytes());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn fits(&self, layout: Layout) -> Result<(), String> {
        check(layout)?;
        if (layout.width, layout.height, layout.format) == (self.width, self.height, self.format) {
            Ok(())
        } else {
            Err(format!(
                "the target lease is {}x{} {:?}, the source {}x{} {:?}",
                layout.width, layout.height, layout.format, self.width, self.height, self.format
            ))
        }
    }

    pub fn depth(&self) -> Depth {
        Depth::of(self.format)
    }

    pub fn sample(&self, x: i32, y: i32, plane: i16) -> &[u8] {
        let at = self.offset(x, y, plane);
        &self.pixels[at..at + self.depth().plane_bytes()]
    }

    pub fn sample_mut(&mut self, x: i32, y: i32, plane: i16) -> &mut [u8] {
        let at = self.offset(x, y, plane);
        let bytes = self.depth().plane_bytes();
        &mut self.pixels[at..at + bytes]
    }

    fn row_bytes(&self) -> usize {
        self.width as usize * PLANES as usize * self.depth().plane_bytes()
    }

    fn offset(&self, x: i32, y: i32, plane: i16) -> usize {
        ((y as usize * self.width as usize + x as usize) * PLANES as usize + plane as usize) * self.depth().plane_bytes()
    }
}

fn check(layout: Layout) -> Result<(), String> {
    if layout.width > MAX_SIDE || layout.height > MAX_SIDE {
        return Err(format!("{}x{} is larger than {MAX_SIDE} pixels on a side", layout.width, layout.height));
    }
    Ok(())
}

fn to_ps16(value: u16) -> u16 {
    ((u32::from(value) * PS_WHITE_16 + 32767) / 65535) as u16
}

fn from_ps16(value: u16) -> u16 {
    ((u32::from(value).min(PS_WHITE_16) * 65535 + PS_WHITE_16 / 2) / PS_WHITE_16) as u16
}

fn half_to_f32(half: u16) -> f32 {
    let sign = u32::from(half >> 15) << 31;
    let exponent = u32::from((half >> 10) & 0x1f);
    let mantissa = u32::from(half & 0x3ff);
    match exponent {
        0 => {
            let magnitude = mantissa as f32 * f32::powi(2.0, -24);
            if sign == 0 { magnitude } else { -magnitude }
        }
        31 => f32::from_bits(sign | 0x7f80_0000 | mantissa << 13),
        _ => f32::from_bits(sign | (exponent + 112) << 23 | mantissa << 13),
    }
}

fn f32_to_half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32;
    let mantissa = bits & 0x7f_ffff;
    if exponent == 0xff {
        return sign | 0x7c00 | if mantissa == 0 { 0 } else { 0x200 };
    }
    let biased = exponent - 127 + 15;
    if biased >= 31 {
        return sign | 0x7c00;
    }
    let (full, shift, base) = if biased > 0 { (mantissa, 13, (biased as u32) << 10) } else { (mantissa | 0x80_0000, (14 - biased) as u32, 0) };
    if shift > 24 {
        return sign;
    }
    let kept = full >> shift;
    let rest = full & ((1 << shift) - 1);
    let half = 1 << (shift - 1);
    let round = u32::from(rest > half || (rest == half && kept & 1 == 1));
    sign | (base + kept + round) as u16
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
    pub lo: i16,
    pub hi: i16,
}

impl Window {
    pub fn is_empty(&self) -> bool {
        self.bottom <= self.top || self.right <= self.left
    }

    fn planes(&self) -> usize {
        usize::try_from(self.hi - self.lo + 1).unwrap_or(0)
    }

    fn fits(&self, image: &Image) -> bool {
        self.is_empty()
            || (0 <= self.top
                && 0 <= self.left
                && self.bottom <= image.height as i32
                && self.right <= image.width as i32
                && 0 <= self.lo
                && self.lo <= self.hi
                && self.hi < PLANES)
    }

    fn pixels(self) -> impl Iterator<Item = (i32, i32)> {
        let rows = if self.is_empty() { 0..0 } else { self.top..self.bottom };
        rows.flat_map(move |y| (self.left..self.right).map(move |x| (x, y)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    pub data: *mut u8,
    pub row_bytes: i32,
    pub column_bytes: i32,
}

pub struct Tiles {
    original: Image,
    output: Image,
    input: Vec<u8>,
    out: Vec<u8>,
    at: Window,
}

impl Tiles {
    pub fn new(original: Image) -> Tiles {
        Tiles { output: original.clone(), original, input: Vec::new(), out: Vec::new(), at: Window::default() }
    }

    pub fn original(&self) -> &Image {
        &self.original
    }

    pub fn output_mut(&mut self) -> &mut Image {
        &mut self.output
    }

    pub fn advance(&mut self, input: Window, output: Window) -> Result<(Plane, Plane), String> {
        self.flush();
        if !input.fits(&self.original) || !output.fits(&self.original) {
            let (width, height) = (self.original.width, self.original.height);
            return Err(format!("the requested tiles {input:?} and {output:?} fall outside the {width}x{height} image"));
        }
        self.input = gather(&self.original, input);
        self.out = gather(&self.output, output);
        self.at = output;
        let depth = self.original.depth();
        Ok((plane(&mut self.input, input, depth), plane(&mut self.out, output, depth)))
    }

    pub fn into_output(mut self) -> Image {
        self.flush();
        self.output
    }

    fn flush(&mut self) {
        let at = std::mem::take(&mut self.at);
        let span = at.planes() * self.output.depth().plane_bytes();
        let out = std::mem::take(&mut self.out);
        for ((x, y), chunk) in at.pixels().zip(out.chunks_exact(span.max(1))) {
            let start = self.output.offset(x, y, at.lo);
            self.output.pixels[start..start + span].copy_from_slice(chunk);
        }
    }
}

fn gather(image: &Image, window: Window) -> Vec<u8> {
    let span = window.planes() * image.depth().plane_bytes();
    window
        .pixels()
        .flat_map(|(x, y)| {
            let start = image.offset(x, y, window.lo);
            image.pixels[start..start + span].iter().copied()
        })
        .collect()
}

fn plane(bytes: &mut [u8], window: Window, depth: Depth) -> Plane {
    if window.is_empty() {
        Plane { data: std::ptr::null_mut(), row_bytes: 0, column_bytes: 0 }
    } else {
        let column = (window.planes() * depth.plane_bytes()) as i32;
        Plane { data: bytes.as_mut_ptr(), row_bytes: (window.right - window.left) * column, column_bytes: column }
    }
}
