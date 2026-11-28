use serde::{Deserialize, Serialize};

/// How a mask combines with the masks above it into the layer's coverage.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MaskMode {
    None,
    #[default]
    Add,
    Subtract,
    Intersect,
    Lighten,
    Darken,
    Difference,
}

/// A Bézier path: each vertex with its incoming and outgoing tangent, relative to the vertex.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct BezierPath {
    pub vertices: Vec<[f64; 2]>,
    pub ins: Vec<[f64; 2]>,
    pub outs: Vec<[f64; 2]>,
    pub closed: bool,
}

/// A mask on the layer being rendered, in frame pixels.
///
/// `points` is the flattened polyline; `vertices`, `ins` and `outs` are the same path in Bézier form
/// on the same grid, empty when the app sends only the polyline. `feather` is in pixels per axis,
/// `expansion` in pixels and `opacity` from 0 to 1.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MaskPath {
    pub name: String,
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    pub inverted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vertices: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ins: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outs: Vec<[f64; 2]>,
    #[serde(default)]
    pub mode: MaskMode,
    #[serde(default)]
    pub feather: [f64; 2],
    #[serde(default)]
    pub expansion: f64,
    #[serde(default = "full")]
    pub opacity: f64,
}

fn full() -> f64 {
    1.0
}

impl Default for MaskPath {
    fn default() -> Self {
        MaskPath {
            name: String::new(),
            points: Vec::new(),
            closed: false,
            inverted: false,
            vertices: Vec::new(),
            ins: Vec::new(),
            outs: Vec::new(),
            mode: MaskMode::Add,
            feather: [0.0; 2],
            expansion: 0.0,
            opacity: 1.0,
        }
    }
}

impl MaskPath {
    /// A hard-edged, added mask through `points`.
    pub fn polyline(name: &str, points: &[[f64; 2]], closed: bool) -> Self {
        MaskPath { name: name.into(), points: points.to_vec(), closed, ..MaskPath::default() }
    }

    /// The Bézier form, or `None` when the app sent only the polyline or the tangents do not match the vertices.
    pub fn bezier(&self) -> Option<BezierPath> {
        let n = self.vertices.len();
        (n > 0 && self.ins.len() == n && self.outs.len() == n).then(|| BezierPath {
            vertices: self.vertices.clone(),
            ins: self.ins.clone(),
            outs: self.outs.clone(),
            closed: self.closed,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaneDesc {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub first_row: u32,
}

/// One value per pixel for the rows `first_row..first_row + height` of a `width`-wide grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub first_row: usize,
    values: Vec<f32>,
}

impl Plane {
    pub(crate) fn of(desc: PlaneDesc, bytes: &[u8]) -> Plane {
        let (width, height) = (desc.width as usize, desc.height as usize);
        let mut values: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|chunk| f32::from_le_bytes(*chunk)).take(width * height).collect();
        values.resize(width * height, 0.0);
        Plane { width, height, first_row: desc.first_row as usize, values }
    }

    pub fn values(&self) -> &[f32] {
        &self.values
    }

    /// The value at frame row `y`, or `None` outside the rows held.
    pub fn at(&self, x: usize, y: usize) -> Option<f32> {
        let y = y.checked_sub(self.first_row)?;
        (x < self.width && y < self.height).then(|| self.values[y * self.width + x])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_mask_without_tangents_reads_as_a_polyline() {
        let old = r#"{"name":"Mask 1","points":[[0.0,0.0],[4.0,0.0],[4.0,4.0]],"closed":true,"inverted":false}"#;
        let mask: MaskPath = serde_json::from_str(old).unwrap();
        assert_eq!(mask, MaskPath::polyline("Mask 1", &[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]], true));
        assert_eq!((mask.mode, mask.opacity, mask.feather, mask.expansion, mask.bezier()), (MaskMode::Add, 1.0, [0.0; 2], 0.0, None));
        assert_eq!(serde_json::from_str::<MaskPath>(&serde_json::to_string(&mask).unwrap()).unwrap(), mask);
    }

    #[test]
    fn a_full_mask_keeps_its_bezier_form_and_mismatched_tangents_give_none() {
        let mut mask = MaskPath {
            vertices: vec![[0.0, 0.0], [8.0, 0.0]],
            ins: vec![[0.0, 0.0], [-2.0, 1.0]],
            outs: vec![[2.0, 1.0], [0.0, 0.0]],
            mode: MaskMode::Subtract,
            feather: [3.0, 1.0],
            opacity: 0.5,
            ..MaskPath::polyline("m", &[[0.0, 0.0], [8.0, 0.0]], false)
        };
        let back: MaskPath = serde_json::from_str(&serde_json::to_string(&mask).unwrap()).unwrap();
        assert_eq!(back, mask);
        assert_eq!(back.bezier().map(|path| (path.vertices.len(), path.outs[0], path.closed)), Some((2, [2.0, 1.0], false)));
        mask.ins.pop();
        assert_eq!(mask.bezier(), None);
    }

    #[test]
    fn a_plane_reads_by_frame_rows_and_is_none_outside_them() {
        let bytes: Vec<u8> = (0..6).flat_map(|i| (i as f32).to_le_bytes()).collect();
        let plane = Plane::of(PlaneDesc { width: 3, height: 2, first_row: 4 }, &bytes);
        assert_eq!([plane.at(0, 4), plane.at(2, 5), plane.at(0, 3), plane.at(3, 4), plane.at(0, 6)], [Some(0.0), Some(5.0), None, None, None]);
        assert_eq!(Plane::of(PlaneDesc { width: 2, height: 2, first_row: 0 }, &bytes[..8]).values(), [0.0, 1.0, 0.0, 0.0]);
    }
}
