# Kit build (2026-11-27)

This file is the plan and the rules for the plugin kit build. Every worker reads it first. It lives on archbox at
`/home/ash/projects/plugin-beta/build-1127/BUILD.md` and in craft-extensions at `docs/kit/BUILD.md`.

## Goal

Finish the plugin system base for EffectCraft:
- the kit (SDK, host, egui painter) moved into craft-extensions;
- EffectCraft rejoined with upstream main, on the new dock UI;
- native plugins run only in a helper process;
- a small set of missing capabilities;
- an author CLI;
- a signed store with a manager in EffectCraft and in the Craft Launcher.

Other apps, importers and exporters, file types, AI models, audio, web runtime and TUF come later. Write them in
your notes file, don't build them.

The engine is Wasmtime with compiled wasm. Not wasmi.

## Repos and branches (archbox, `B=/home/ash/projects/plugin-beta/build-1127`)

| Dir | Repo (Forgejo `forgejo:ash/<name>`, GitHub `arnav-hiwarkar/<name>`) | Integration branch | Upstream (read-only remote `up`) |
|---|---|---|---|
| `$B/ec` | effectcraft-pluginkit | `kit` (made by the rejoin unit from `pluginkit` + `up/main`) | storytold/effectcraft |
| `$B/cx` | craft-extensions-plugin-beta | `kit` (from `up/main`) | storytold/craft-extensions |
| `$B/launcher` | craft-launcher-plugin-beta | `kit` (from `up/main`) | storytold/craft-launcher |
| `$B/catalog` | craft-plugins | `main` | none |

The kit crates leave craft-libs. EffectCraft uses upstream craft-libs pins, the same as upstream EffectCraft, and
gets the kit from craft-extensions:

```toml
craft-plugin = { git = "https://github.com/arnav-hiwarkar/craft-extensions-plugin-beta", branch = "kit" }
```

Run `cargo update -p craft-plugin -p craft-plugin-host -p craft-plugin-ui` (through `$B/bin/cargo`) to pick up
landed kit changes. A kit change reaches EffectCraft only after it lands on cx `kit`, which pushes to GitHub.

## Tools (use these, not raw commands)

- `$B/bin/wt <repo> <unit> [base]` makes or reuses your worktree `$B/wt/<repo>-<unit>` on branch `kit-<unit>`.
  Work only there. The base defaults to `kit`.
- `$B/bin/cargo ...` is the only way to run cargo. It takes a machine-wide lock, uses `-j 4`, and a target dir
  shared per repo. Other agents share the machine (8 cores, 7 GB). Always pass `-p <crate>`. Allowed:
  `check`, `clippy`, `nextest run`, `test` on named crates, `fmt`. Never a whole-workspace build, never
  `--release`, never a wasm build of all plugins.
- `$B/bin/land <repo> kit-<unit>` merges your branch into `kit` and pushes it to Forgejo and GitHub, under a lock.
  If it says LAND FAILED, merge `forgejo/kit` into your branch in your worktree, fix, check, and land again.

## Rules (standing orders)

1. Commit as you go. Every commit message ends with `[skip ci]` and the line
   `Co-Authored-By: <your model name> <noreply@anthropic.com>` (Claude) or `Co-Authored-By: <your model name> <noreply@openai.com>` (GPT).
   Commit author is already set per repo. No secrets, keys, binaries, `target/` or caches in commits.
2. Never push to storytold, never open PRs or issues, never message anyone. Push only through `bin/land`, or
   `git push forgejo kit-<unit>` to save work. Never force-push. Never rebase shared branches.
3. No code comments, except `// SAFETY:` on `unsafe` blocks and `///` doc comments on public items. The code is the
   proof. `unsafe` is allowed only where needed (helper process, OS sandbox, OS pen hooks, shared memory), each block
   with a `// SAFETY:` line.
4. Don't launch windowed apps, `osascript`, or screen capture. Use kittest and unit tests.
5. Keep it small. Prefer deleting and reusing over adding. Reuse code from any of the repos and PRs freely. No
   credits or attribution lines for reused code.
6. Tests call the code the way users do and assert literal values. A test must fail if the feature is removed.
7. Done means: your scoped `check` and `nextest` pass, the branch is landed, and you reported. Don't run CI.
8. If something outside your scope is broken: fix it if it is a few lines, otherwise write it in your notes file.
9. Notes go in `$B/notes/<unit>.md`: what you did, what you deferred, open problems. Short lines.
10. Plugins get no network. The store downloads with the system `curl`, never with an HTTP crate in the app.

## Target design

### Crates in craft-extensions (`$B/cx/crates/`)

| Dir | Package | Job |
|---|---|---|
| `plugin-sdk` | `craft-plugin` | Wire types, manifest, SDK for authors. serde only. Builds for wasm32. |
| `plugin-macros` | `craft-plugin-macros` | `#[derive(Params)]`. Re-exported by `craft-plugin` behind feature `derive`. |
| `plugin-host` | `craft-plugin-host` | Wasmtime runtime, plans, kernels, panels, registry, helper client. |
| `plugin-helper` | `craft-plugin-helper` | The helper binary. The only place native plugin code is loaded. |
| `plugin-ui` | `craft-plugin-ui` | egui painter for plugin panels, forms and controls. |
| `ext-core` | `craft-ext-core` | Ids, versions, tiers, the signed index types and checks. serde only. |
| `ext-store` | `craft-ext-store` | The suite store on disk: installs, per-app enable and grants, revocations, user presets. |
| `ext-market` | `craft-ext-market` | Catalogue client: fetch with `curl`, verify signature, cache, download, update check. |
| `ext-manager` | `craft-ext-manager` | Toolkit-free manager model, plus an egui view behind feature `ui`. Used by apps and the launcher. |
| `cli` | `craft-ext-cli` (binary `craft-ext`) | Author commands (`new`, `build`, `pack`, `check`) and store commands (`index sign/verify`, `install`, `list`). |

The package names `craft-plugin*` stay as they are for now.

### One manifest: `plugin.json`, version 2

`craft_plugin::Manifest` is the only manifest. The store, the host and the CLI all use it. All new fields default,
so every v1 `plugin.json` still parses.

```rust
pub const API: u32 = 2;

pub struct Manifest {
    pub id: String,                 // reverse-DNS, e.g. "io.github.alice.glow"
    pub name: String,
    pub version: String,            // semver
    pub author: String,
    pub description: String,
    pub entry: Entry,
    pub contributes: Contributes,
    pub permissions: BTreeSet<Permission>,
    // new in v2, all #[serde(default)]
    pub api: u32,                                 // 0 means 1; the host refuses api > API
    pub apps: BTreeMap<String, String>,           // app id -> semver range, e.g. {"effectcraft": ">=0.9"}; empty = any app
    pub reasons: BTreeMap<Permission, String>,    // why each permission is asked; shown in the consent sheet
    pub license: String,                          // SPDX expression
    pub source: String,                           // public source repo URL
    pub help: Option<String>,                     // bundle path of a Markdown help page
    pub changes: Option<String>,                  // bundle path of a Markdown change log
    pub strings: BTreeMap<String, String>,        // locale -> bundle path of a JSON {key: text} table
    pub settings: Option<String>,                 // id of one of the plugin's panels, shown as its settings page
}
```

`Manifest::validate` checks: id shape, semver version, every `apps` value parses as a semver range, every
`reasons` key is in `permissions`, every `help`/`changes`/`strings` path is a safe relative path. The host checks
`supports(app_id, app_version)` before loading.

### New capabilities (kit)

1. **Hooks.** A plugin lists `hooks: Vec<HookKind>` in its contributions, where `HookKind` is `BeforeSave` or
   `BeforeExport`. The host calls `Call::Hook { kind, path }`, and the plugin replies
   `HookReply::Continue` or `HookReply::Veto { reason }`. A veto stops an export. A save always continues and shows
   the reason as a notice. Host API: `Plugin::hook(&mut self, host, kind, path) -> Result<HookReply, PluginError>`.
2. **Identity skip.** `EffectSpec.identity: Vec<IdentityRule>` with `IdentityRule { when: BTreeMap<String, Value> }`.
   When every param named in one rule equals its value, the host passes the input through and never calls the
   plugin. Host API: `EffectSpec::is_identity(&ParamValues) -> bool`.
3. **Saved identity.** `PluginRef { plugin: String, item: String, version: String }` is what an app saves in a
   project for each plugin effect, panel or data blob. `MissingPolicy` per kind: an effect passes its input
   through, a panel or tool is hidden, plugin data is kept unchanged. Projects always open and save without loss.
4. **Localisation.** A label may be `"@key"`. On load the host replaces each `@key` in the plugin's contributions
   with the text for the app's locale, falling back to `en`, then to the key.
5. **Settings page.** `Manifest.settings` names a panel. Managers show an "Open settings" action that asks the app
   to open that panel as a floating panel.
6. **Help and changes.** The manager shows the bundle's `help` and `changes` Markdown files as plain text.
7. **Shared presets.** `craft_ext_store::presets` keeps user presets for every app in one place:
   `<suite>/presets/<plugin-id>/<effect-id>/<name>.json`, a JSON map of param id to `craft_plugin::Value`.
   `list`, `save`, `delete`, `load`. Bundled presets (`Contributes.presets`) are read-only and listed first.

Commands with arguments and app events already exist. Don't add them again.

### Helper process

- Native plugins (`Entry.native`) never load in the app process. `libloading` is removed from `craft-plugin-host`.
- The host starts one `craft-plugin-helper` process per native plugin, found next to the app's executable or at
  `CRAFT_PLUGIN_HELPER`. Calls go over a Unix socket (named pipe on Windows later) with the same `Call`/`HostCall`
  messages the wasm runtime uses. Pixels go through shared memory.
- A call that runs past its time limit kills the helper. The plugin is marked crashed and restarts on the next
  call, at most 3 times, then it is quarantined.
- Sandbox: macOS `sandbox-exec` profile (no network, writes only to the plugin's data folder); Linux user and
  network namespaces plus landlock. Windows and wasm-in-helper come later.
- The prototype is in `/home/ash/projects/plugin-beta/study-1127/context/pluginkit/kit/helper-proto`, with the
  design in the EffectCraft fork at `docs/plugin-helper.md`.

### Store and marketplace

- **Package.** One `.craftplugin` zip per release: `plugin.json` at the root plus the files it names. `craft-ext pack`
  makes it deterministic (sorted entries, fixed times). The bundle digest is the sha256 of the sorted file table.
- **Suite store.** One user-local folder for all apps (`craft_ext_store::location`). A release installs once into
  `<suite>/store/<id>/<version>/`. State in `<suite>/state.json`: per app, which plugins are enabled at which
  version, and the grants (permissions and "full access") bound to the bundle digest. Install enables nothing.
  Enable asks for consent in each app. A new version that asks for more permissions waits for consent again.
  The previous version stays until the new one is enabled, so rollback is one action.
- **Catalogue.** The `craft-plugins` repo builds `dist/index.json` and `dist/index.json.sig`, an ed25519 signature
  over the exact bytes. The client pins the public keys, refuses a lower `serial` than its cached one, refuses an
  expired index, and keeps the last good index for offline use. Each release pins url, sha256 and size. Downloads
  are from the author's GitHub Releases through the system `curl`.
- **Revocations** are in the signed index: `warn`, `block` (no new installs or enables) and `disable` (turned off
  in every app). Checked at install, enable and load.
- **Tiers.** Vendors by numeric GitHub id, tier `official`, `verified` or `community`.
- **Manager.** `craft_ext_manager::Model` takes `Action`s and returns `Effect`s; the app or launcher carries out the
  effects (download, open panel, restart plugin). Tabs: Discover, Installed, Updates, Problems. A details view shows
  permissions with reasons, help, changes, settings. The egui view is one function, `ui::show(&mut Model, ui)`.
  Scope is one app (`Scope::App("effectcraft")`) or all installed apps (`Scope::Suite`, the launcher).
- **Later (notes only):** TUF with 2-of-3 root keys, build attestations, two-maintainer review for native.

### EffectCraft

- Rejoined with upstream main. Plugin panels live in upstream's `DockArea<PanelKind>` as
  `PanelKind::Plugin(PanelId)`, where `PanelId` is an interned id saved as the string `plugin.<id>.<panel>[#inst]`.
  Forms open through `DialogHost`. Keys route through the runtime.
- Upstream's own plugin systems (wasmi effect plugins, the Plug-in Library, helper-host plugins) stay removed. Our
  kit and store replace them. ExtendScript-style scripts stay.
- A Plugins menu: Find plugins, Manage plugins, Report a problem. The manager window replaces `plugin_manager.rs`.
- Projects save `PluginRef`s. A missing plugin shows a placeholder on its layer and an action to find it in the store.
- The macOS pen hook may keep its `unsafe` blocks with `// SAFETY:` lines.

### Craft Launcher

A Plugins tab shows the manager with `Scope::Suite` over the same suite store. It installs once and lets the user
enable per app.

## Units

| Wave | Unit | Repo | Depends on |
|---|---|---|---|
| 1 | `move`: kit crates into craft-extensions | cx | none |
| 1 | `rejoin`: EffectCraft onto upstream main and the dock UI | ec | none (switches kit deps once `move` lands) |
| 2 | `caps`: manifest v2, hooks, identity skip, saved identity, localisation | cx | move |
| 2 | `helper`: helper process, sandbox, remove libloading | cx | move |
| 2 | `store`: ext-core, ext-store, ext-market, presets, store CLI | cx | move, caps (manifest) |
| 2 | `sdk`: derive(Params), typed errors, author CLI | cx | move |
| 3 | `manager`: manager model and egui view | cx | store |
| 3 | `ec-caps`: EffectCraft uses caps and helper, saved identity, missing placeholders | ec | rejoin, caps, helper |
| 3 | `ec-store`: Plugins menu and manager window in EffectCraft | ec | rejoin, manager |
| 3 | `launcher`: Plugins tab | launcher | manager |
| 4 | reviews and fixes | all | all |
