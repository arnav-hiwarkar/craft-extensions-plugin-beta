# T-uigpu-02-craft-libs-framework-base: plan

Repo `/Users/ash/Projects/plugin-beta/craft-libs` (branch plugin-beta). Deps are met: `git merge-base --is-ancestor a6b9d9c986f7c4c399632d72d9a4a8c8ea0b86e9 HEAD`
succeeds, T-cmd-F7 put the `craft-gpu` row in `craft-extensions/unsafe.toml` (modules `src/native`, `src/interop`, level deny), and
`../egui` is on plugin-beta at d75a3985, which is e9711ca9 (the current git pin) plus the two T-uigpu-01 commits. Those commits only add API, so
moving to the path source needs no source edits in ui-*, behavior, color-ui or draw.

## 1. egui family from ../egui (root `Cargo.toml`)
Replace the 14 `[patch.crates-io]` git entries (ecolor ... egui_inspection) with `name = { path = "../egui/crates/<name>" }`. These are the same
lines photocraft uses after T-cmd-F4. Keep `winit` (storytold/winit git pin), the vendor patches and the order. Add to `[workspace.dependencies]`:
`craft-gpu = { path = "crates/gpu" }`, `ui-editors-core = { path = "crates/ui-editors-core" }`, `wgpu = "30.0.1"` (DEC-COM-one-wgpu-host: the
one wgpu requirement in craft-libs, which craft-nn's wgsl backend also uses later).
Another agent has an uncommitted `craft-media-codec` line in this file. Do not stage it (see section 6).

## 2. `craft::egui_fork`: one check that the egui family comes from a path under ../egui
The current module pins a git URL and rev (`GIT`, `REV`, `check_lockfile` over Cargo.lock). Nothing outside craft uses GIT, REV or check_lockfile
(rg over plugin-beta: photocraft's xtask uses only `PACKAGES`, and figcraft has its own module). A Cargo.lock cannot show where a path package
lives, so the check reads `cargo metadata`, the same source the apps' xtasks read. The module becomes the one authority the apps' `xtask egui-fork`
can call:

```rust
pub const DIR: &str = "../egui";                       // the sibling fork checkout, relative to a workspace root
pub const PACKAGES: &[&str] = &[/* the 14 names, unchanged */];
pub fn check(workspace_root: &Path) -> Result<(), String>;
pub(crate) fn strays(metadata: &serde_json::Value, fork: &Path) -> Vec<String>;
```
`check`: `fork = workspace_root.join(DIR).canonicalize()`. On failure it returns `Err(format!("{}: {e}", workspace_root.join(DIR).display()))`.
Then it runs `$CARGO` (default `cargo`) `metadata --format-version 1 --locked --manifest-path <root>/Cargo.toml`. A non-zero exit returns
`Err("cargo metadata --locked failed: <stderr trimmed>")`. It parses stdout with serde_json and calls `strays`. A non-empty result returns
`Err(format!("egui packages must resolve to {}:\n  {}", fork.join("crates").display(), strays.join("\n  ")))`.
`strays` skips packages not in PACKAGES. A package passes only when `source` is null and `manifest_path` starts with `fork.join("crates")`. Any
other package gives `"{name} {version}: {place}"`, where place is `source` when present and `manifest_path` otherwise. If no package is named
`egui`, the last entry is `"egui is not in the crate graph"`. The check fails closed and has no panics (the house deny list below covers this).
Delete `GIT`, `REV` and `check_lockfile`. Rewrite the module rustdoc and the items' rustdoc in place: the crate has `#![warn(missing_docs)]`, so
removing them would add warnings, and the pub item count stays the same. `crates/craft/Cargo.toml` gains `serde_json = { workspace = true }`.

## 3. craft-gpu skeleton (`crates/gpu`)
`Cargo.toml`: `name = "craft-gpu"`, workspace package fields, description "Device broker, memory accounts, scheduler, journal, loss recovery and
interop of the suite's one wgpu host". For `[lints]`, copy the workspace lints but use `unsafe_code = "deny"` (the unsafe.toml row; the
same shape as crates/platform): `[lints.rust] unsafe_code = "deny"` plus `[lints.clippy]` with the workspace's five entries.
Dependencies, the full external set for T-uigpu-03..06, T-ec-l01 and T-rt-36:
- all targets: `wgpu = { workspace = true }` (default features: metal, dx12, vulkan, gles, webgpu, wgsl; `wgpu::hal` is re-exported, so
  there is no separate wgpu-hal dependency), `eframe = { version = "0.37", default-features = false, features = ["wgpu", "x11"] }` (the
  adopted RenderState and `eframe::PainterRequest::recreate_device` for LossRecovery; the same feature line ui-shell uses),
  `thiserror = { workspace = true }`, `log = { workspace = true }`, `smallvec = { workspace = true }`
- `[target.'cfg(target_vendor = "apple")'.dependencies]`: `objc2 = "0.6.4"`, `objc2-metal = "0.3.2"`, `objc2-io-surface = "0.3.2"`,
  `block2 = "0.6.2"` (MTLDevice, MTLSharedEvent listener, IOSurface; the versions wgpu-hal 30.0.1 already locks)
- `[target.'cfg(windows)'.dependencies]`: `windows = { version = "0.62.2", features = ["Win32_Foundation", "Win32_Graphics_Direct3D12",
  "Win32_Graphics_Dxgi", "Win32_Graphics_Dxgi_Common", "Win32_Security", "Win32_System_Threading"] }`
- `[target.'cfg(all(not(target_vendor = "apple"), not(target_arch = "wasm32")))'.dependencies]`: `ash = "0.38"`
- `[dev-dependencies]`: `pollster = "0.4"`, `proptest = { workspace = true }`
`src/lib.rs`: the house deny line `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo,
clippy::unreachable)]`, then `pub mod account; pub mod broker; pub mod budgets; pub mod health; pub mod journal; pub mod loss; pub mod paged;
pub mod pool; pub mod scheduler;`. Each has an empty `src/<m>/mod.rs` (extra paths, inside the later tasks' module directories).
`native` and `interop` are not declared, and no file is created for them. unsafe.toml activates the row when a row module exists. An empty
`src/native` would fail craft-extensions `xtask unsafe-policy` with "row module src/native holds no unsafe", and T-uigpu-11 runs that check. So
T-uigpu-03 adds `mod native;` and T-uigpu-06 adds `pub mod interop;` as registration lines together with their first unsafe code. The S-G1 bench
is not registered either: `[[bench]]` with a missing file breaks every cargo command. T-uigpu-06 adds `[[bench]] name = "s_g1" harness = false`,
which does not change Cargo.lock because pollster is already a dev-dependency.

## 4. ui-editors-core skeleton (`crates/ui-editors-core`)
The package is named `ui-editors-core` (CMP-COM-ui-editors-core, and every later accept item says `-p ui-editors-core`). This is the one
documented exception to craft-<dir> naming. `[lints] workspace = true`. Dependencies: `craft-behavior`, `craft-keymap`, `craft-theme`, `kurbo`,
`smallvec`, `thiserror` (all `{ workspace = true }`) and `accesskit = "0.25"` (behavior's version). Dev-dependency: `proptest`. None of these
pulls in egui: keymap's `egui` feature stays off, theme uses ecolor only, behavior uses emath only.
`src/lib.rs`: the house deny line, then `pub mod` for access, curve, gradient, graph, hit, keygraph, keys, meter, painter, path, scope, select,
snap, timeline, undo, wheel. Each has an empty `src/<m>/mod.rs`.
Consumers, so T-uigpu-09 leaves Cargo.lock unchanged: add `ui-editors-core = { workspace = true }` to `[dependencies]` of
`crates/ui-widgets/Cargo.toml` and `crates/color-ui/Cargo.toml`. Unused crate dependencies are not linted, and there is no cycle.

## 5. Facade registration (`crates/craft`)
`tests/common/mod.rs` `members()` panics on any `crates/<dir>` that is not named `craft-<dir>` and is not in `NOT_IN_FACADE`.
- Add `("ui-editors-core", "renderer-neutral T3 editor state machines; craft-ui's editors and ext-ui-paint draw them")` to NOT_IN_FACADE, in
  alphabetical order after `ui-contract`.
- craft-gpu joins the facade: `craft-gpu = { workspace = true, optional = true }` in `[dependencies]`, `gpu = ["dep:craft-gpu"]` as its own
  group between `gif-frames` and `gridcraft-format` in `[features]`, and `#[cfg(feature = "gpu")] pub use craft_gpu as gpu;` after the gif
  re-export in `src/lib.rs`. These are the lines that `UPDATE_FACADE=1` would write. Hand-edit them and do not run the rewrite, because the
  working tree holds another agent's crates/media-codec.

## 6. Tests (`crates/craft/tests/egui_fork.rs`, built into the lib test binary as `integration::egui_fork`)
`crates/craft` has `autotests = false`, and `src/lib.rs` mounts `tests/main.rs` as `#[cfg(test)] mod integration`. The accept item
"`--test egui_fork`" therefore runs as `lcargo test -p craft --lib -- integration::egui_fork`. A separate `[[test]]` target would compile the module
twice and break the crate's one-binary convention.
- `patch_takes_every_package_from_the_fork_path`: read the root Cargo.toml `[patch.crates-io]`. Every entry whose `path` starts with `"../egui/"`
  must satisfy `assert_eq!(entry["path"].as_str(), Some(format!("{DIR}/crates/{name}").as_str()))`, and the collected names must satisfy
  `assert_eq!(names, PACKAGES)`. Also `assert!(patch.values().all(|e| !e.get("git").and_then(|g| g.as_str()).is_some_and(|g| g.contains("egui"))))`.
- `workspace_resolves_every_egui_package_under_the_fork`: `assert_eq!(craft::egui_fork::check(&workspace_root()), Ok(()))`. This runs real
  cargo metadata and is the accept item "cargo metadata resolves every egui-family crate under ../egui".
- `strays_accept_path_packages_under_the_fork`: the metadata is `{"packages":[{"name":"egui","version":"0.37.0","source":null,"manifest_path":
  "/w/egui/crates/egui/Cargo.toml"},{"name":"serde","version":"1.0.0","source":"registry+https://github.com/rust-lang/crates.io-index",
  "manifest_path":"/r/serde/Cargo.toml"}]}`, with fork `/w/egui`. The result is `Vec::<String>::new()`.
- `strays_name_git_and_foreign_path_sources`: egui as above, plus eframe with source
  `"git+https://github.com/storytold/egui.git?rev=e9711ca9#e9711ca9"`, plus ecolor with a null source and `/w/other/ecolor/Cargo.toml`. The result
  is `vec!["eframe 0.37.0: git+https://github.com/storytold/egui.git?rev=e9711ca9#e9711ca9", "ecolor 0.37.0: /w/other/ecolor/Cargo.toml"]`.
- `strays_refuse_a_graph_without_egui`: `{"packages":[]}` gives `vec!["egui is not in the crate graph"]`.
- `#[cfg(unix)] check_fails_closed_without_a_fork_checkout`: `assert_eq!(check(Path::new("/no/such/root")), Err("/no/such/root/../egui: No such
  file or directory (os error 2)".to_string()))`.
Delete the old `constants_equal_the_workspace_patch`. Its replacement is the first test above.

## 7. Checks (Mac, scoped; M = `--manifest-path /Users/ash/Projects/plugin-beta/craft-libs/Cargo.toml`, L = `.../build/bin/lcargo`)
1. `git -C /Users/ash/Projects/plugin-beta/craft-libs merge-base --is-ancestor a6b9d9c986f7c4c399632d72d9a4a8c8ea0b86e9 HEAD`
2. `L check M -p craft-ui -p craft-gpu -p ui-editors-core`. This also refreshes Cargo.lock: the egui family loses its `source` and craft-gpu and
   ui-editors-core are added. Then run `L check M -p craft-color-ui -p craft-ui-widgets -p craft-behavior -p craft-draw` and `L check M -p craft --features gpu`.
3. `L test M -p craft --lib -- integration::egui_fork`, then `L test M -p craft --lib -- integration::` (the facade membership and features
   tests). A failure there that names only another agent's crate, such as media-codec, is pre-existing or theirs.
4. `L metadata M --format-version 1 --locked | python3 -c "import json,sys; m=json.load(sys.stdin); bad=[p['name'] for p in m['packages'] if
   p['name'] in {'ecolor','eframe','egui','egui-wgpu','egui-winit','egui_demo_lib','egui_extras','egui_glow','egui_inspection','egui_kittest',
   'egui_system_font_provider','emath','epaint','epaint_default_fonts'} and (p['source'] or '/plugin-beta/egui/crates/' not in p['manifest_path'])];
   print(bad); sys.exit(bool(bad))"` must print `[]`.
5. `L tree M -p ui-editors-core -e normal | rg egui` must print nothing (exit 1).
6. `L clippy M -p craft -p craft-gpu -p ui-editors-core --all-targets --no-deps -- -D warnings`
7. `rustfmt --edition 2024` on only the .rs files listed below.

## 8. Commit
The files are: root Cargo.toml (own hunks only), Cargo.lock, `crates/craft/{Cargo.toml,src/lib.rs,src/egui_fork.rs,tests/egui_fork.rs,
tests/common/mod.rs}`, `crates/gpu/{Cargo.toml,src/lib.rs,src/*/mod.rs}`, `crates/ui-editors-core/{Cargo.toml,src/lib.rs,src/*/mod.rs}`,
`crates/ui-widgets/Cargo.toml` and `crates/color-ui/Cargo.toml`.
Stage the root Cargo.toml with `git diff Cargo.toml`, deleting the other agent's craft-media-codec hunk, then `git apply --cached`. If Cargo.lock
holds another agent's uncommitted packages, such as craft-media-codec, wait 2 minutes for their commit and retry once, then report. Commit with
`git -c user.name='Arnav Hiwarkar' -c user.email='arnav-hiwarkar@users.noreply.github.com' commit -m "T-uigpu-02-craft-libs-framework-base: egui
from ../egui, path-source egui_fork check, craft-gpu and ui-editors-core skeletons [skip ci]" -m "Co-Authored-By: Claude Opus 5.5
<noreply@anthropic.com>" -- <paths>`. Do not push.
docs/craft-framework.md still describes the git pin (sections 3.7 and 816). It is outside this task's paths, so leave it.
