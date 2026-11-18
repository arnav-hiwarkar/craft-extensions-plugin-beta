//! Rich widgets of UI level 1.1: curve and gradient editors, a colour wheel, an image view over a
//! leased buffer, a tree and a split. Each builder returns a [`Node`] for any tree. The shape comes
//! from the host's own types, so what you build is exactly what the host parses.

use crate::ui::Node;
use craft_ext_core::ui::tree::Node as Wire;
pub use craft_ext_core::ui::tree::Stop;
pub use craft_ext_core::ui::widgets::{Axis, ColorWheel, CurveEditor, GradientEditor, ImageView, Split, Tree, TreeItem};
use serde_json::Value;

fn node(wire: Wire) -> Node {
    serde_json::to_value(wire).unwrap_or(Value::Null)
}

/// A curve editor over `points` in 0..=1, sorted by x.
pub fn curve_editor(id: &str, label: &str, points: &[[f32; 2]]) -> Node {
    node(Wire::CurveEditor(CurveEditor { id: id.into(), label: label.into(), points: points.to_vec(), size: None, hint: None, disabled: false }))
}

/// A gradient editor over `stops`.
pub fn gradient_editor(id: &str, label: &str, stops: Vec<Stop>) -> Node {
    node(Wire::GradientEditor(GradientEditor { id: id.into(), label: label.into(), stops, size: None, hint: None, disabled: false }))
}

/// A colour wheel showing straight RGBA `rgba`.
pub fn color_wheel(id: &str, label: &str, rgba: [f32; 4]) -> Node {
    node(Wire::ColorWheel(ColorWheel { id: id.into(), label: label.into(), rgba, size: None, hint: None, disabled: false }))
}

/// A view of the leased pixel buffer `lease`, `width` by `height` pixels.
pub fn image_view(id: &str, label: &str, lease: &str, width: u32, height: u32) -> Node {
    node(Wire::ImageView(ImageView { id: id.into(), label: label.into(), lease: lease.into(), width, height, size: None, hint: None }))
}

/// A tree of `items`, nothing selected and everything collapsed.
pub fn tree(id: &str, label: &str, items: Vec<TreeItem>) -> Node {
    node(Wire::Tree(Tree {
        id: id.into(),
        label: label.into(),
        items,
        selection: Default::default(),
        selected: Vec::new(),
        expanded: Vec::new(),
        max_height: None,
        hint: None,
        empty: None,
    }))
}

/// One row of a [`tree`], with its children.
pub fn tree_item(key: &str, label: &str, children: Vec<TreeItem>) -> TreeItem {
    TreeItem { key: key.into(), label: label.into(), icon: None, detail: None, children }
}

/// Two trees side by side (`Axis::Horizontal`) or stacked, the first taking `ratio` of the room.
/// A child that is not a valid tree makes the split invalid, and the host refuses it.
pub fn split(id: &str, axis: Axis, ratio: f32, first: Node, second: Node) -> Node {
    match (Wire::parse(&first), Wire::parse(&second)) {
        (Ok(first), Ok(second)) => node(Wire::Split(Split { id: id.into(), axis, ratio, first: Box::new(first), second: Box::new(second) })),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui;
    use serde_json::json;

    #[test]
    fn rich_widgets_build_trees_the_host_accepts() {
        let curve = curve_editor("tone", "Tone", &[[0.0, 0.0], [1.0, 1.0]]);
        assert_eq!(curve, json!({ "type": "curve-editor", "id": "tone", "label": "Tone", "points": [[0.0, 0.0], [1.0, 1.0]] }));
        let side = ui::column(vec![
            curve,
            gradient_editor("ramp", "Ramp", vec![Stop { at: 0.0, rgba: [0.0; 4] }, Stop { at: 1.0, rgba: [1.0; 4] }]),
            color_wheel("tint", "Tint", [1.0, 0.5, 0.0, 1.0]),
            image_view("preview", "Preview", "lease-1", 64, 32),
        ]);
        let outline = tree("layers", "Layers", vec![tree_item("bg", "Background", vec![tree_item("fx", "Glow", vec![])])]);
        let both = split("main", Axis::Vertical, 0.25, outline, side);
        assert_eq!(both["type"], "split");
        assert_eq!(both["first"]["items"][0]["children"][0]["key"], "fx");
        ui::check(&both).unwrap();
        assert_eq!(split("bad", Axis::Horizontal, 0.5, json!({ "type": "column" }), ui::label("x")), Value::Null);
    }
}
