use craft_plugin::{Outcome, Pixel, Rect, Rendered};

use crate::plugin::{Io, drawn_in};

pub(super) struct Pixels<'a> {
    input: [&'a [Pixel]; 2],
    output: &'a mut [Pixel],
    at: Option<Rect>,
    skip: usize,
    target: Target,
}

#[derive(PartialEq, Eq)]
enum Target {
    InInput,
    Copy,
    Blank,
    Pass,
}

impl<'a> From<Io<'a>> for Pixels<'a> {
    fn from(io: Io<'a>) -> Self {
        match io {
            Io::None => Self::new([&[], &[]], &mut [], None, 0, Target::InInput),
            Io::InPlace(output) => Self::new([&[], &[]], output, None, 0, Target::Copy),
            Io::Region { input, output, skip } => Self::new([input, &[]], output, None, skip, Target::InInput),
            Io::Render { input, out, at, blank } => {
                Self::new([input, &[]], out, Some(at), input.len(), if blank { Target::Blank } else { Target::Copy })
            }
            Io::Draw { out, at } => Self::new([&[], &[]], out, Some(at), 0, Target::Blank),
            Io::Pass { src, aux, out } => Self::new([src, aux], out, None, src.len() + aux.len(), Target::Pass),
        }
    }
}

impl<'a> Pixels<'a> {
    fn new(input: [&'a [Pixel]; 2], output: &'a mut [Pixel], at: Option<Rect>, skip: usize, target: Target) -> Self {
        Self { input, output, at, skip, target }
    }

    pub fn parts(&self, keep_target: bool) -> ([&[Pixel]; 3], usize) {
        let (target, reserved): (&[Pixel], usize) = match self.target {
            Target::InInput => (&[], 0),
            Target::Blank => (&[], size_of_val(self.output)),
            Target::Pass if !keep_target => (&[], size_of_val(self.output)),
            _ => (self.output, 0),
        };
        crate::measure::pixels_to_plugin(self.input[0].len() + self.input[1].len() + target.len());
        ([self.input[0], self.input[1], target], reserved)
    }

    /// Where the output sits in the staged buffer (inputs, then the target), in pixels.
    #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), expect(dead_code, reason = "only native helpers stage by range"))]
    pub fn returned(&self) -> std::ops::Range<usize> {
        self.skip..self.skip + self.output.len()
    }

    pub fn clear_target(&self) -> bool {
        matches!(self.target, Target::Blank | Target::Pass)
    }

    pub fn written(&mut self, reply: &[u8]) -> Option<(usize, &mut [Pixel])> {
        if self.output.is_empty() || !matches!(serde_json::from_slice::<Outcome<serde::de::IgnoredAny>>(reply), Ok(Outcome::Ok(_))) {
            return None;
        }
        let rows = self.at.map_or(0..self.output.len(), |at| drawn_rows(reply, at));
        crate::measure::pixels_from_plugin(rows.len());
        Some((self.skip + rows.start, &mut self.output[rows]))
    }
}

fn drawn_rows(reply: &[u8], at: Rect) -> std::ops::Range<usize> {
    let rendered = match serde_json::from_slice::<Outcome<Option<Rendered>>>(reply) {
        Ok(Outcome::Ok(rendered)) => rendered,
        _ => None,
    };
    let drawn = drawn_in(rendered, at);
    let (width, top) = (at.width() as usize, (drawn.top - at.top) as usize);
    if drawn.is_empty() { 0..0 } else { top * width..(top + drawn.height() as usize) * width }
}
