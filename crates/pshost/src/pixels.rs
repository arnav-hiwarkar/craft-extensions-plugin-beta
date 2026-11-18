use craft_ext_ipc::{Buffer, Format, Layout};

pub const PLANES: i16 = 4;
pub const MAX_SIDE: u32 = i16::MAX as u32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Image {
    pub fn read(buffer: &Buffer) -> Result<Image, String> {
        let layout = buffer.layout();
        check(layout)?;
        let mut pixels = Vec::with_capacity(layout.row_bytes() * layout.height as usize);
        for y in 0..layout.height {
            pixels.extend_from_slice(buffer.row(y).ok_or("the source lease is shorter than its layout")?);
        }
        Ok(Image { width: layout.width, height: layout.height, pixels })
    }

    pub fn write(&self, buffer: &mut Buffer) -> Result<(), String> {
        let row = self.width as usize * PLANES as usize;
        for (y, line) in (0..self.height).zip(self.pixels.chunks_exact(row)) {
            buffer.row_mut(y).map_err(|e| e.to_string())?.copy_from_slice(line);
        }
        Ok(())
    }

    pub fn fits(&self, layout: Layout) -> Result<(), String> {
        check(layout)?;
        if (layout.width, layout.height) == (self.width, self.height) {
            Ok(())
        } else {
            Err(format!("the target lease is {}x{}, the source {}x{}", layout.width, layout.height, self.width, self.height))
        }
    }

    fn offset(&self, x: i32, y: i32, plane: i16) -> usize {
        (y as usize * self.width as usize + x as usize) * PLANES as usize + plane as usize
    }
}

fn check(layout: Layout) -> Result<(), String> {
    if layout.format != Format::Rgba8 {
        return Err(format!("{:?} tiles are not supported; the filter host takes Rgba8", layout.format));
    }
    if layout.width > MAX_SIDE || layout.height > MAX_SIDE {
        return Err(format!("{}x{} is larger than {MAX_SIDE} pixels on a side", layout.width, layout.height));
    }
    Ok(())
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

    fn planes(&self) -> i32 {
        i32::from(self.hi - self.lo + 1)
    }

    fn row_bytes(&self) -> i32 {
        if self.is_empty() { 0 } else { (self.right - self.left) * self.planes() }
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

    fn cells(self) -> impl Iterator<Item = (i32, i32, i16)> {
        let rows = if self.is_empty() { 0..0 } else { self.top..self.bottom };
        rows.flat_map(move |y| (self.left..self.right).flat_map(move |x| (self.lo..=self.hi).map(move |p| (x, y, p))))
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

    pub fn width(&self) -> u32 {
        self.original.width
    }

    pub fn height(&self) -> u32 {
        self.original.height
    }

    pub fn advance(&mut self, input: Window, output: Window) -> Result<(Plane, Plane), String> {
        self.flush();
        if !input.fits(&self.original) || !output.fits(&self.original) {
            return Err(format!("the requested tiles {input:?} and {output:?} fall outside the {}x{} image", self.width(), self.height()));
        }
        self.input = input.cells().map(|(x, y, p)| self.original.pixels[self.original.offset(x, y, p)]).collect();
        self.out = output.cells().map(|(x, y, p)| self.output.pixels[self.output.offset(x, y, p)]).collect();
        self.at = output;
        Ok((plane(&mut self.input, input), plane(&mut self.out, output)))
    }

    pub fn into_output(mut self) -> Image {
        self.flush();
        self.output
    }

    fn flush(&mut self) {
        let at = std::mem::take(&mut self.at);
        for ((x, y, p), value) in at.cells().zip(std::mem::take(&mut self.out)) {
            let offset = self.output.offset(x, y, p);
            self.output.pixels[offset] = value;
        }
    }
}

fn plane(bytes: &mut [u8], window: Window) -> Plane {
    if window.is_empty() {
        Plane { data: std::ptr::null_mut(), row_bytes: 0, column_bytes: 0 }
    } else {
        Plane { data: bytes.as_mut_ptr(), row_bytes: window.row_bytes(), column_bytes: window.planes() }
    }
}
