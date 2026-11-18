# T-sdktrust-33-mesh-buffers-plugin-windows: craft-mesh GPU buffers, craft-window plugin OS windows

Repo craft-libs, branch plugin-beta. Dep T-cmd-F1 is done (f38c8e7f6). Refs: CMP-COM-craft-mesh, CMP-COM-window,
OP-COM-ui.window.open (`{id, title, size, kind palette|floating, level?}`), PERM ui.window:floating and
ui.window:{modal,fullscreen,topmost,overlay} (granted and enforced by ext-core/ext-ui-fw, never here),
CAP-COM-surface-palette-window (above document windows, never above other apps, frame saved and clamped).
No code comments; craft-window's `#![warn(missing_docs)]` is met with `#![allow(missing_docs)]` atop `plugin.rs`
and `#[allow(missing_docs)]` on new fields (precedent: `Button`). No new dependencies.

## Part A: craft-mesh `buffer` (crates/mesh/src/buffer/mod.rs, buffer/tests.rs)
Design: one constructor turns a neutral `Mesh` into owned GPU-ready bytes; accessors borrow them (zero-copy; the
`Vec` heap pointer survives moves into `Arc`). De-indexing/triangulation stay with `Mesh::unified` (one authority).
No `bytemuck`: `to_le_bytes` into `Vec<u8>` is safe under `forbid(unsafe)` and testable byte for byte. Always
compiled (no feature). `pub mod buffer;` + one crate-doc line in lib.rs; Cargo.toml description mentions GPU buffers.
```rust
pub enum Semantic { Position, Normal, Tangent, TexCoord(u32), Color, Joints, Weights }   // Copy Eq Hash
pub enum Format { Float32x2, Float32x3, Float32x4, Uint16x4 }                              // + pub const fn size(self) -> u32
pub struct Attribute { pub semantic: Semantic, pub format: Format, pub offset: u32 }
pub struct Layout { pub stride: u32, pub attributes: Vec<Attribute> }                      // + pub fn get(&self, Semantic) -> Option<&Attribute>
pub enum IndexFormat { Uint16, Uint32 }                                                    // + pub const fn size(self) -> u32
pub struct Bounds { pub min: [f64; 3], pub max: [f64; 3] }
impl Bounds { pub fn of(points: &[[f64; 3]]) -> Option<Bounds>; pub fn union(self, other: Bounds) -> Bounds;
              pub fn transformed(&self, m: &Mat4) -> Bounds }                              // 8 corners via transform_point
pub struct Draw { pub first_index: u32, pub index_count: u32, pub material: Option<usize> }
pub struct MeshBuffers { layout, vertices: Vec<u8>, indices: Vec<u8>, index_format, vertex_count: u32,
                         index_count: u32, draws: Vec<Draw>, bounds: Option<Bounds> }      // fields private
impl MeshBuffers {
    pub fn new(mesh: &Mesh, limits: &Limits) -> Result<MeshBuffers>;
    pub fn layout(&self) -> &Layout;  pub fn vertex_bytes(&self) -> &[u8];  pub fn index_bytes(&self) -> &[u8];
    pub fn index_format(&self) -> IndexFormat;  pub fn vertex_count(&self) -> u32;  pub fn index_count(&self) -> u32;
    pub fn draws(&self) -> &[Draw];  pub fn bounds(&self) -> Option<Bounds>;
    pub fn draw_bytes(&self, draw: usize) -> Option<&[u8]>;                                // sub-slice of index_bytes
}
```
`MeshBuffers::new` steps: `mesh.validate()?` (fail closed); `let u = mesh.unified()`; attributes in this fixed order,
each present only when: Position always (Float32x3); Normal when `u.normals` non-empty (Float32x3); Tangent when
`mesh.tangents.len() == mesh.positions.len()` and every part `has_tangents` (Float32x4, looked up by
`corner.position`); TexCoord(0) when `u.uvs` non-empty, TexCoord(k) for k >= 1 from `mesh.uv_sets[k]` by `corner.uv`
(Float32x2); Color when `u.colors` non-empty (Float32x4); Joints (Uint16x4) and Weights (Float32x4) when their arrays
have the positions' length, by `corner.position`. Offsets accumulate, stride = sum. `vertex_count > limits.max_vertices`
or `stride*count + index bytes > limits.max_data_bytes` (checked_mul/checked_add; overflow is also TooLarge) gives
`Error::TooLarge("mesh buffers: ...")`. Each f64/f32 is written as f32 LE; a value that is not finite as f32 gives
`Error::Malformed("mesh `<name>`: <attribute> of vertex <i> is not finite")`. Index format Uint16 when
`vertex_count <= 65_536`, else Uint32. Draws: one per `u.parts` entry, consecutive `first_index`, material from
`mesh.parts[i].material`. Index bytes are zero-padded to a multiple of 4 (wgpu COPY_BUFFER_ALIGNMENT); `index_count`
excludes the pad. `bounds = Bounds::of(&u.positions)` (only referenced vertices; `None` for an empty mesh).
Nothing old is deleted: `Unified` stays the CPU triangle list; apps' own upload code moves over in their tasks.

Tests (crates/mesh/src/buffer/tests.rs, `#[cfg(test)] mod tests;` in buffer/mod.rs; fixtures generated inline):
- `layout_and_bounds_from_gltf_and_obj_fixtures` (`#[cfg(all(feature = "gltf", feature = "obj"))]`):
  glTF: a GLB from `crate::gltf::glb_container` of a JSON triangle (POSITION `[0,0,0],[2,0,0],[0,3,-1]`, NORMAL
  `[0,0,1]` x3, TEXCOORD_0 `[0,0],[1,0],[0,1]`, u16 indices `[0,1,2]`), read with `gltf::read(.., &mut no_external)`.
  `layout() == Layout { stride: 32, attributes: [(Position, Float32x3, 0), (Normal, Float32x3, 12), (TexCoord(0),
  Float32x2, 24)] }`; `index_format() == IndexFormat::Uint16`; `index_bytes() == [0,0,1,0,2,0,0,0]`;
  `index_count() == 3`; `&vertex_bytes()[32..44] == [2f32, 0f32, 0f32]` as LE bytes; `bounds() == Some(Bounds { min:
  [0.0, 0.0, -1.0], max: [2.0, 3.0, 0.0] })`.
  OBJ: `"o Quad\nv 0 0 0\nv 2 0 0\nv 2 3 0\nv 0 3 -1\nusemtl a\nf 1 2 3\nusemtl b\nf 1 3 4\n"` via `obj::read`:
  `layout() == Layout { stride: 12, attributes: [(Position, Float32x3, 0)] }`, `vertex_count() == 4`,
  `index_bytes() == [0,0,1,0,2,0,0,0,2,0,3,0]`, `draws() == [Draw { first_index: 0, index_count: 3, material: Some(0) },
  Draw { first_index: 3, index_count: 3, material: Some(1) }]`, same bounds as the glTF triangle.
- `byte_view_is_zero_copy`: on the OBJ buffers, `std::ptr::eq(b.vertex_bytes(), b.vertex_bytes())`;
  `b.draw_bytes(1).unwrap().as_ptr() == b.index_bytes()[6..].as_ptr()`; `b.draw_bytes(2) == None`; take
  `p = b.vertex_bytes().as_ptr()`, `let shared = std::sync::Arc::new(b)`, `shared.vertex_bytes().as_ptr() == p`.
- `every_attribute_in_order`: a hand-built mesh with normals, tangents (`has_tangents`), two UV sets, colours, joints,
  weights: offsets `[0, 12, 24, 40, 48, 56, 72, 80]`, stride 96, Joints bytes of vertex 0 equal `[1,0,2,0,3,0,4,0]`.
- `wide_meshes_take_u32_indices_and_limits_fail_closed`: 65_538 distinct positions, corners `Corner::at(i)` ->
  `IndexFormat::Uint32`, `index_bytes().len() == 65_538 * 4`; `Limits { max_vertices: 2, ..Default }` ->
  `Err(Error::TooLarge(_))`; a position `[1e300, 0.0, 0.0]` -> `Err(Error::Malformed(_))`; an empty mesh ->
  `bounds() == None`, `vertex_bytes().is_empty()`.
- `bounds_transform_and_union`: unit box with `m[12] = 5.0` -> `min [5,0,0] max [6,1,1]`; union with a `[-1,..]` box.

## Part B: craft-window plugin OS windows (crates/window/src/plugin.rs, menu.rs, lib.rs, tests.rs, README.md)
Design: a pure, egui-free module answering for plugin windows what the crate answers for app windows: frame (the
app's `Decision.frame` plus `policy::tool_frame`, no second policy), title (one `label`, shared with the Window menu),
placement (always via `craft_behavior::placement::place`, which owns clamping) and menu entry. Ownership checks live
in `PluginWindows`; ui-contract/ext-ui-fw check grants, then open the OS window from the `Plan`.
```rust
pub struct Owner { pub id: String, pub name: String }            // Owner::new(id, name); name cleaned
pub enum Surface { Palette, Floating, Modal, Fullscreen, Topmost, Overlay }   // ext-ui-fw maps {kind, level?}; level wins
pub enum Stack { Normal, Palette, Modal, Topmost }
pub struct PluginWindow { owner: Owner, key: String, title: String, surface: Surface }
impl PluginWindow {
    pub fn new(owner: Owner, key: &str, title: &str, surface: Surface) -> PluginWindow;
    pub fn owner(&self) -> &Owner;  pub fn key(&self) -> &str;  pub fn surface(&self) -> Surface;
    pub fn label(&self) -> String;            // "<title> — <owner.name>", or owner.name when the title is empty
    pub fn placement_key(&self) -> String;    // "plugin/<owner.id>/<key>"
    pub fn plan(&self, app: &Frame, os: Os, runtime: Runtime) -> Plan;
    pub fn place(&self, saved: Option<&Placement>, around: &Around<'_>, defaults: &Defaults) -> Placement;
}
pub struct Plan { pub kind: WindowKind, pub frame: Frame, pub stack: Stack, pub taskbar: bool, pub title: String,
                  pub title_bar: bool, pub click_through: bool, pub blocks_app: bool, pub saves_placement: bool }
pub struct Around<'a> { pub parent: &'a Placement, pub monitors: &'a [Monitor], pub cascade_step: f32 }
pub enum By<'a> { Plugin(&'a str), Host }
pub struct NotOwned;                                              // also for unknown ids: no existence leak
pub struct PluginWindows { list: WindowList<PluginWindow> }      // Default
impl PluginWindows { pub fn new() -> Self; pub fn open(&mut self, w: PluginWindow) -> WindowId;  // same (owner.id,key) -> existing id
    pub fn get(&self, id: WindowId) -> Option<&PluginWindow>; pub fn owns(&self, id: WindowId, plugin: &str) -> bool;
    pub fn set_title(&mut self, id: WindowId, by: By<'_>, title: &str) -> Result<(), NotOwned>;
    pub fn close(&mut self, id: WindowId, by: By<'_>) -> Result<PluginWindow, NotOwned>;
    pub fn close_plugin(&mut self, plugin: &str) -> Vec<WindowId>;                   // Stop all / disable
    pub fn iter(&self) -> impl Iterator<Item = (WindowId, &PluginWindow)>; }
```
Private `clean(text)` (titles, owner names): control and bidi chars (U+202A..E, U+2066..9) become spaces, runs
collapse, trimmed, at most 120 chars. Plan table:
Palette: kind Tool, `tool_frame(os, runtime)`, Stack::Palette, taskbar false, saves. Floating: kind Dialog, `app`
frame, Normal, taskbar true, saves. Modal: Dialog, `app` frame with Integrated captions kept to Close only, Stack::Modal,
taskbar false, blocks_app, not saved. Fullscreen: Dialog, `app`, Normal, taskbar true, not saved. Topmost: Dialog,
`app`, Topmost, taskbar true, saves. Overlay: Tool, Integrated with no captions (Native on Runtime::Web), Topmost,
taskbar false, title_bar false, click_through, not saved. `title` is always `label()`.
Placement: parent's monitor = key match on `parent.monitor`, else `monitor_of` its rect, else the first (`home`
index). Size is `defaults.size`. Palette/Floating/Topmost with `saved`: `place(saved,..)`.
Without: Palette wanted at the parent's top-right inset 16 pt (`x = px + (pw - w - 16) * scale`, `y = py + 16 *
scale`); Floating/Topmost one `cascade_step` right and down of the parent. Modal ignores `saved`: centred over the
parent. Each wanted `Placement` (built with `Placement::new` + field writes; parent position `None` keeps `None`)
goes through `place(Some(&wanted), monitors, home, defaults)`. Fullscreen: wanted on the parent's monitor with
`fullscreen = true`, placed with `defaults.clone().with_restore_fullscreen(true)`. Overlay: the whole monitor
(`position_px = pos_px`, size = `size_px / scale`), not passed through `place` (it would subtract the work area).
menu.rs: `MenuEntry` gains `pub owner: Option<String>` (None for documents; rg finds no external users);
`WindowMenu::with_plugins(self, &PluginWindows) -> Self` appends plugin entries in opening order (`title = label()`,
`owner = Some(name)`, not dirty, not active: the check mark stays on the window menu commands go to). lib.rs:
`pub mod plugin;`, re-export `PluginWindow, PluginWindows`, `#[cfg(test)] mod tests;`; README "Plugin windows" note.

Tests (crates/window/src/tests.rs -> `tests::...`; owner `Owner::new("com.example.color", "Color Tools")`):
- `plugin_window_in_menu_with_owner_label`: docs `WindowList` with one window named "Book1"; plugin palette
  "Mixer". Menu entries as `(title, owner)` == `[("Book1", None), ("Mixer — Color Tools", Some("Color Tools"))]`;
  `menu.title(p) == Some("Mixer — Color Tools")`; `set_title(p, By::Plugin("com.example.color"), "Save\u{202E}\nNow")`
  -> `Ok(())` and label "Save Now — Color Tools"; `set_title(p, By::Plugin("com.other"), "x") == Err(NotOwned)`;
  `close(p, By::Plugin("com.other")).is_err()`; empty title label == "Color Tools"; opening the same key again returns
  `p`; `close_plugin("com.example.color") == vec![p]` and the menu then lists only "Book1".
- `plugin_window_uses_app_frame_policy`: `app = policy::decide(Os::Windows, Runtime::Native, Backend::X11, &desktop
  Other, WindowKind::Main, TitleBarPref::Integrated, None).frame`; Floating/Topmost/Fullscreen `plan.frame == app`;
  Palette `== tool_frame(Os::Windows, Runtime::Native)` with `kind == WindowKind::Tool`, `taskbar == false`; Modal ==
  `Frame::Integrated(Captions { family: Windows, layout: Layout { left: vec![], right: vec![Button::Close] } })`,
  `blocks_app`, `Stack::Modal`; with `TitleBarPref::System` floating `== Frame::Native`; macOS `Inset` app frame stays
  `Inset` for Floating; Overlay `click_through && !title_bar && stack == Stack::Topmost`.
- `modal_and_palette_placement`: one monitor `Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0,0], [1920,1080],
  1.0)`; parent `Placement::new([1200.0, 800.0], 1.0)` with `position_px = Some([100, 100])`, monitor DP-1. Modal,
  defaults size [400, 200]: `position_px == Some([500, 400])`, and still `[500, 400]` with a saved `[5, 5]`. Palette,
  size [240, 480], no saved: `Some([1044, 116])`; saved at `[5000, 5000]`: `Some([1680, 600])` (clamped by `place`).
  Floating with step 24: `Some([124, 124])`. Fullscreen: `fullscreen == true`, `monitor == Some(DP-1 key)`. Overlay:
  `position_px == Some([0, 0])`, `normal.size == [1920.0, 1080.0]`. Parent with `position_px None` -> modal `None`.
Confirm each literal against the real `place` once; a mismatch means the plan's arithmetic is wrong, not the test.

## Checks (Mac, scoped; L = /Users/ash/Projects/plugin-beta/craft-extensions/docs/plugins/beta-only/build/bin/lcargo)
- `L test -p craft-mesh`; `L test -p craft-mesh --no-default-features --lib`; `L test -p craft-window`
- `L clippy -p craft-mesh --all-targets -- -D warnings`; `L clippy -p craft-window --all-targets -- -D warnings`
- `rustfmt --edition 2024 crates/mesh/src/buffer/mod.rs crates/mesh/src/buffer/tests.rs crates/mesh/src/lib.rs
  crates/window/src/plugin.rs crates/window/src/tests.rs crates/window/src/menu.rs crates/window/src/lib.rs`
- Commit: `git add` exactly those files plus crates/mesh/Cargo.toml and crates/window/README.md; message
  `T-sdktrust-33-mesh-buffers-plugin-windows: craft-mesh GPU buffers and craft-window plugin windows [skip ci]`.
