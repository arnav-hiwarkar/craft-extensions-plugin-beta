use craft_plugin::{MaskMode, MaskPath};

#[derive(Clone, Debug, PartialEq)]
pub struct Coverage {
    pub width: u32,
    pub height: u32,
    pub values: Vec<f32>,
}

pub fn combine(masks: &[MaskPath], mask: Option<u32>, frame: [u32; 2], rows: Option<[u32; 2]>, size: Option<[u32; 2]>) -> Option<Coverage> {
    let [width, height] = size.unwrap_or(frame);
    let [first, count] = rows.unwrap_or([0, height]);
    let rows = first.min(height)..first.saturating_add(count).min(height);
    let grid = Grid { frame, width, height, rows: rows.clone() };
    let values = match mask {
        Some(index) => grid.shape(masks.get(index as usize)?),
        None => {
            let shown: Vec<&MaskPath> = masks.iter().filter(|mask| mask.closed && mask.mode != MaskMode::None).collect();
            let start = if shown.first()?.mode == MaskMode::Subtract { 1.0 } else { 0.0 };
            let mut acc = vec![start; grid.len()];
            for (at, mask) in shown.into_iter().enumerate() {
                let mode = if at == 0 && matches!(mask.mode, MaskMode::Intersect | MaskMode::Darken) { MaskMode::Add } else { mask.mode };
                acc.iter_mut().zip(grid.shape(mask)).for_each(|(a, c)| *a = mixed(mode, *a, c));
            }
            acc
        }
    };
    Some(Coverage { width, height: rows.len() as u32, values })
}

fn mixed(mode: MaskMode, a: f32, c: f32) -> f32 {
    match mode {
        MaskMode::None => a,
        MaskMode::Add => a + c - a * c,
        MaskMode::Subtract => a * (1.0 - c),
        MaskMode::Intersect => a * c,
        MaskMode::Lighten => a.max(c),
        MaskMode::Darken => a.min(c),
        MaskMode::Difference => (a - c).abs(),
    }
}

struct Grid {
    frame: [u32; 2],
    width: u32,
    height: u32,
    rows: std::ops::Range<u32>,
}

impl Grid {
    fn len(&self) -> usize {
        self.width as usize * self.rows.len()
    }

    fn shape(&self, mask: &MaskPath) -> Vec<f32> {
        let (sx, sy) = (f64::from(self.frame[0]) / f64::from(self.width.max(1)), f64::from(self.frame[1]) / f64::from(self.height.max(1)));
        let opacity = mask.opacity.clamp(0.0, 1.0) as f32;
        self.rows
            .clone()
            .flat_map(|y| (0..self.width).map(move |x| [(f64::from(x) + 0.5) * sx, (f64::from(y) + 0.5) * sy]))
            .map(|at| {
                let inside = mask.closed && inside(&mask.points, at);
                f32::from(u8::from(inside != mask.inverted)) * opacity
            })
            .collect()
    }
}

fn inside(points: &[[f64; 2]], [x, y]: [f64; 2]) -> bool {
    let edges = points.iter().zip(points.iter().cycle().skip(1));
    edges.filter(|([ax, ay], [bx, by])| (*ay > y) != (*by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay)).count() % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(mode: MaskMode, from: f64, to: f64) -> MaskPath {
        MaskPath { mode, ..MaskPath::polyline("m", &[[from, from], [to, from], [to, to], [from, to]], true) }
    }

    #[test]
    fn masks_combine_by_their_modes_and_a_single_mask_ignores_the_others() {
        let masks = [square(MaskMode::Add, 0.0, 4.0), square(MaskMode::Subtract, 2.0, 4.0)];
        let all = combine(&masks, None, [4, 4], None, None).unwrap();
        let at = |plane: &Coverage, x: usize, y: usize| plane.values[y * plane.width as usize + x];
        assert!(at(&all, 0, 0) > at(&all, 3, 3), "the subtracted corner is cut out");
        let second = combine(&masks, Some(1), [4, 4], None, None).unwrap();
        assert!(at(&second, 3, 3) > at(&second, 0, 0), "one mask alone is its own shape");
        let inverted = MaskPath { inverted: true, opacity: 0.5, ..square(MaskMode::Add, 0.0, 2.0) };
        let plane = combine(&[inverted], None, [4, 4], None, None).unwrap();
        assert!(at(&plane, 3, 3) > at(&plane, 0, 0) && at(&plane, 3, 3) < 1.0, "inverted at half opacity");
        assert_eq!(combine(&[], None, [4, 4], None, None), None);
        assert_eq!(combine(&masks, Some(2), [4, 4], None, None), None);
    }

    #[test]
    fn a_band_on_a_smaller_grid_holds_only_its_rows() {
        let masks = [square(MaskMode::Add, 0.0, 4.0)];
        let band = combine(&masks, None, [8, 8], Some([1, 2]), Some([4, 4])).unwrap();
        let whole = combine(&masks, None, [8, 8], None, Some([4, 4])).unwrap();
        assert_eq!((band.width, band.height), (4, 2));
        assert_eq!(band.values, whole.values[4..12]);
    }
}
