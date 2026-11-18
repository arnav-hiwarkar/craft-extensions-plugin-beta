# Lean plugin plan (2026-11-19)

This plan replaces `tasks.jsonl` (388 tasks, 35 waves) with `tasks-lean.jsonl`: 54 records, of which
48 are open tasks and 6 are reused done tasks. The dependency depth is 8. At 25/45/75 minutes for
S/M/L the open work is about 56 agent-hours, or about 14 to 15 hours of wall-clock time with 4
tasks in parallel. `tasks.jsonl` and `architecture-v3/` stay as reference only. Nothing in them is
scheduled unless a lean task names it.

## Goal

From [owner-instructions.md](../owner-instructions.md): plugins in EffectCraft, PhotoCraft and FigCraft
can do anything the app can, with the freedom the MCP server and CLI have. That covers every app
command; docked panels, windows, menus, tools and overlays; behaviour hooks; effects and filters with
fast pixels and GPU; and file access with permission. Plugins are written in Rust/Wasm or JS/TS.
Permissions are approved once at setup, with a risk level and a third-party disclaimer. Plugins
cannot crash the app and they are fast. AE- and Photoshop-class plugins can be built and ported, and
beta builds can host real `.8bf` and AE plug-in binaries. Plugins have no network access.

## The architecture in plain words

Each need has exactly one mechanism.

```text
 app process                                       one process per plugin (confined)
 ┌──────────────────────────────────────────┐      ┌─────────────────────────────────┐
 │ adapter (AppHost) ◀── gate ◀── Runtime   │ IPC  │ craft-plugin-worker             │
 │   registry, undo, pixels, UI, events     │◀────▶│  Wasmtime (Rust/Wasm)           │
 │ ext-gpu: WGSL on the app's wgpu device   │ shm  │  QuickJS (JS/TS, compat shims)  │
 │ plugin_ui: panels, windows, overlays     │      │  services: nn, pixel kernels    │
 └──────────────────────────────────────────┘      └─────────────────────────────────┘
                     ▲ same IPC: craft-pshost (.8bf), craft-aehost (AE effects), native helpers
```

### Isolation

- **No plugin code runs in the app.** Each plugin version runs in its own worker process
  (`ext-worker`): Wasmtime for Wasm, QuickJS for JS. TypeScript is compiled at build time.
- **One protocol.** `ext-ipc` carries postcard frames over a socket pair, with pixels in
  shared-memory leases. The worker, native helpers and the two Adobe hosts all speak it.
- **Supervision.** The supervisor (`ext-runtime`) starts each worker under a Mac Seatbelt profile
  (no network, writes only in the plugin's data folder, no exec). It sends heartbeats, enforces
  per-call deadlines, restarts a crashed worker and quarantines one that crashes 3 times in 60 s.
- **Stop all** kills every plugin process within 100 ms; safe mode keeps the existing flags. Linux
  and Windows get the same rules (landlock and seccomp; job object and AppContainer) at the end.

### App bridge

- **Every command is reachable.** `app.run`, `app.batch`, `app.commands` and `app.describe` reach
  every command in the app's MCP/CLI registry. There is no per-command Meta rewrite.
- **One class per command.** Each app checks in `crates/plugins/classes/<app>.toml`, generated from
  its registry by `ext-core::classify`, plus a short `overrides.toml`. The classes are Read, Edit,
  FileRead, FileWrite, Clipboard, Ui and Never, and each maps to one existing permission. A test
  fails when a registered command has no class, so a new command cannot slip past the gate.
- **The existing ops stay** as adapter ops: the 35, 37 and 85 typed ops keep their `requires`.
- **One gate.** `gate::admit` resolves the op, checks sizes against LIMITS, derives the permissions
  and requires them declared and granted with an unchanged grant generation. A Never command returns
  `-3`, exactly like an unknown id. `app.batch` is one transaction.

### Permissions and setup

- **The setup sheet** shows every permission as a sentence, a risk level (Low, Medium, High or Full)
  and, for third-party tiers, the disclaimer. One approval grants all of it; an update asks again
  only when it widens permissions. The manager gains Stop all, activity, crashes and quarantine reset.

### Events and undo

- **One undo step per action.** One plugin action (command, UI event, tool gesture or hook) is one
  transaction and one undo step, labelled with the plugin's name. Errors, traps, timeouts,
  revocation and Stop all roll it back.
- **Events** carry the ids an edit touched, coalesced to one per frame. Before-command hooks may cancel a command or rewrite its arguments; the rewritten call
  goes through the gate. Hooks have a 50 ms budget and fail open. After-command and save/export
  notifications never block.
- **The UI thread never waits.** `Runtime::pump` runs plugin calls for at most 2 ms a frame.

### Files

Plugins read and write picked files, or folders the user granted, through `fs.*` under `files.read`
and `files.write`. Large reads arrive as leases, and `media.decode` uses craft-media byte streams.
There is no network operation.

### UI

- **The app draws everything** from the existing declarative trees with the shared `plugin_ui`
  renderer: docked panels, windows (craft-window), overlays, tools with options bars, and menu items
  at any menu path.
- **Canvas widgets** (points, boxes, gradient and curve handles) are dragged by the host at frame rate.
- **Web panels only for ports.** The platform webview serves only ported UXP and CEP HTML panels.
  It loads from the package, with every request off the package blocked.

### GPU

`ext-gpu` validates WGSL compute shaders with naga against one binding contract and guards every
loop. Shaders run tiled on the app's own wgpu device under a per-frame time budget, with a pipeline
cache. An overrun quarantines the shader, not the app, and device loss uses the egui fork's
`recreate_device`. CPU pixels use shared-memory tiles rendered in parallel in the worker.

### Per-app adapters

- **EffectCraft.** Bridge; docked UI, comp-viewer overlays and hooks; an effect host inside the
  render pipeline (CPU tiles or WGSL on render textures, cache keys with the plugin digest); AE
  plug-in hosting and `.jsx` scripts; then the hard cut.
- **PhotoCraft.** Bridge; UI and hooks; filters with live preview and smart filters; brush engines;
  `.8bf` hosting, UXP and `.jsx`; then the hard cut.
- **FigCraft.** Bridge; docked UI and node-anchored canvas widgets; batched node ops, change events,
  hooks and image effects; then the hard cut.

### Native hosts

`craft-pshost` hosts `.8bf` filters (PiPL, FilterRecord, suites, descriptors, the plug-in's own
dialog). `craft-aehost` hosts AE effects (PF_Cmd lifecycle, smart render, suites, custom UI drawn
into a lease). Both are confined helpers that use the worker's IPC protocol and sandbox profile, plus
read access to the plug-in folders the user chose. x86_64 builds run Intel-only plug-ins under
Rosetta. Both are beta only until the owner settles Adobe licensing.

### Compat

One ExtendScript runtime ($ globals, File and Folder over `fs.*`, a `.jsxbin` decoder) and one
ScriptUI-to-tree converter run in QuickJS. The AE DOM and the Photoshop DOM (with UXP `photoshop`,
`batchPlay` and `uxp`) are thin JS shims over `app.run` and `app.batch`.

### SDK

`craft-guest` (Rust) and `@craft/plugin` (JS/TS) keep the ABI 1 entry points, so existing plugins
build unchanged. `craft-ext` gains TS builds (an in-process oxc transform to ES modules), `test` on a
real worker, `dev` with hot reload, and generated per-app `.d.ts` files.

### Hard cut

Each app deletes its in-process wasmi path only after the e2e task and its own features pass.
`ext-host` and `ext-kernels` are deleted last (`L-core-16-hard-cut-and-ci`). The launcher builds
unchanged through a re-export.

## What was cut and why

| Cut | Why |
|---|---|
| Four sandbox engines (V8, wasmi, iOS in-process, separate session/media Wasmtime engines) | One Wasmtime engine and one QuickJS engine cover Rust/Wasm and JS/TS. Heavy JS work goes to Wasm, WGSL or worker services, so a JIT for JS buys little. |
| CEF and the web process stack | Panels are declarative trees. The platform webview is used only for ported HTML panels. |
| TUF catalogue | The signed catalogue, kill list and manager already work. TUF changes nothing a plugin can do. |
| Collaboration protocol 4 | Plugin edits are ordinary commands, so they sync like user edits. |
| Windows LPAC and WFP, Linux-specific broker work | The build and tests are Mac-first. Simpler OS confinement lands in the final CI task. |
| GPU tiers GT1 to GT4, probation device, DeviceBroker | One validated WGSL path on the app device with time budgets and quarantine. |
| Meta census of about 2,000 commands | A generated class table per app, plus overrides and a coverage test, gives the same gate coverage. |
| ABI 2, CBOR rings, zygote pool, OwnerFrame scheduler, graft/rebase transactions | postcard frames, shared-memory leases, one warm spare worker, a 2 ms pump and one transaction per action. |
| Other apps (FilmCraft and the rest), OFX, VST/AU/CLAP, Figma API shim | Not part of this goal. The owner's order puts other apps after these three; each then needs one adapter on the same AppHost trait. |
| Organisation policy, switch tables, agent principals, cut-parity gate tooling | They don't change what a plugin can do or how fast it runs. |

## What is reused

| Reused | Where it is used |
|---|---|
| ext-core (ids, manifest v1, permissions, contracts, UI tree, LIMITS) | Extended with manifest v2, classes and risk (`L-core-02`) |
| ext-store, ext-manager, ext-ui manager, setup sheet, kill list, safe mode | Kept; extended in `L-core-12` |
| ext-ui `plugin_ui` renderer, form and draw-list validation | Extended with surfaces and widgets (`L-core-10`) |
| ext-host `authorize`, OpSpec tables, the three adapters' ops | Moved into the gate as adapter ops (`L-core-07`, the bridge tasks) |
| ext-kernels | Moved into worker services (`L-core-13`) |
| craft-guest ABI 1, native-sdk, examples (glide, tonemask, emberfield, cross-*) | Run unchanged; extended by flagships |
| App command registries (`cmd::all_commands`) and each app's MCP/CLI | The bridge's single source of commands |
| Done: `T-iso-01b` LIMITS, `T-cmd-F7` unsafe.toml | IPC bounds and FFI exemptions |
| Done: `T-uigpu-01` egui fork | `recreate_device` for GPU recovery, `on_wake` for the pump |
| Done: `T-sdktrust-33` craft-window and mesh buffers | Plugin windows; Ember sprites |
| Done: `T-rt-35` craft-nn, `T-iso-42` craft-media byte streams | Worker inference (Lumina); `media.decode` |
| Done: craft-text, craft-graph, craft-audio-dsp | Pure Rust, linked into guest plugins directly; no host task needed |

## Flagships

Ten plugins prove the system. They follow the adapters and are measured on the Mac:

- **EffectCraft:** Ember (Particular-class particles), Glide (Flow), Halo (Optical Flares), Tracer
  (Mocha), Seam (Universe).
- **PhotoCraft:** Lumina (Topaz), Argent (Silver Efex), Tonemask (luminosity masks), Oilworks
  (wet-media brushes).
- **Cross-app:** Prism, a gradient and grading package for all three apps that exercises FigCraft's
  canvas widgets and image effects.

Ported scripts, UXP plugins, `.8bf` filters and AE effects are acceptance criteria of the compat and
hosting tasks.

## Order

Levels: (1) scaffold; (2) ext-core, ext-ipc, UI surfaces, ext-gpu; (3) engines, supervisor, gate,
setup sheet, Adobe host cores; (4) runtime, worker services, guest SDKs, host suites, ExtendScript
runtime; (5) the three bridge adapters, events/hooks/files, webview, AE DOM; (6) **the early e2e in
all three real apps** (permitted edit, refused edit, undo, perf baseline), app features, Photoshop
DOM/UXP, tooling; (7) flagships, per-app hosting, scripts and cut; (8) delete ext-host, Linux and
Windows confinement, CI matrix. App features run beside the e2e task; every hard cut waits for it.

## Build rules

- **One local cargo.** The only local cargo is `bin/lcargo`, scoped to one crate with `-p`. Full
  builds, release builds and the Linux and Windows runs happen in Actions on the forks, only with the
  owner's approval.
- **Pinned craft-libs.** Apps keep their pinned craft-libs revisions, and only egui is patched. New
  platform crates live in `craft-extensions` and reach the apps as path dependencies, like the
  existing `craft-ext-*` crates. They depend on no drifted craft-libs crate (see
  [plans/integration.md](plans/integration.md#craft-libs-decision-orchestrator-2026-11-19)).
- **One owner for the manifests.** `L-core-01-scaffold` declares every new dependency, so later
  craft-extensions tasks do not touch the root `Cargo.toml` or `Cargo.lock`.
- **No code comments;** deterministic tests are the proof. Commits carry `[skip ci]`. Each task owns
  its paths in one repository, and no two tasks on the same level overlap.
