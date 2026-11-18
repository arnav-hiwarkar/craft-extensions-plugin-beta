# Integration of the eight area graphs (2026-11-19)

`python3 scripts/graph.py merge plans/graph-*.json` now reports 0 errors and 0 uncovered components:
376 tasks (371 planned, +10 new, -5 deduped) in 46 waves (was 52 with cycles). Every change is in the
`graph-*.json` files; each touched task says why in its `notes` field.

## Foundation tasks (waves 0 and 1)

| Need | Owner | Wave |
|---|---|---|
| M-1 briefing record | `T-cmd-00-ws0-briefing-r30` (unchanged) | 0 |
| (a) craft-libs plugin-beta holds every pinned rev | `T-cmd-F1-craft-libs-pin-merge` | 0 |
| (b) `[patch."https://github.com/storytold/craft-libs"]` to `../craft-libs` | `T-cmd-F2..F6-patch-*` (craft-extensions, effectcraft, photocraft, figcraft, craft-launcher) | 1 |
| (c) egui fork at e9711ca with on_wake, recreate_device, configure_surface | `T-uigpu-01-egui-fork` | 0 |
| (c) every app patches storytold egui to `../egui` | same F2..F6 tasks; craft-libs' own patch in `T-uigpu-02` | 1 |
| (d) unsafe_code=forbid with exemptions in one checked `unsafe.toml` | `T-cmd-F7-unsafe-exemptions` | 0 |

- F1 merges only the three pins that are not yet ancestors (82 of 85 already are): a6b9d9c (PhotoCraft
  and ext-ui-fw UI framework), cc23ffd (DesignCraft), cca00b2 (FilmCraft). It uses `git fetch upstream
  <rev>` only and declares the path `**`, so every craft-libs task orders after it.
- F2..F6 never edit storytold refs. Every task in those repos has its patch task as an ancestor.
- The fork task adds no remotes and pushes nothing; the orchestrator publishes to arnav-hiwarkar and Forgejo.
- F7 lists ext-shm, craft-command sink::fs, craft-gpu native/interop, ext-surface platform, ext-web,
  craft-plugin-web, craft-sandbox-launch, the native hosts and ext-wfp/craft-helper-svc. The C12 gate
  (`T-cmd-21`) reads this file and no longer owns it. `T-iso-01`, `T-uigpu-02` and `T-uigpu-11` set
  `[lints]` from it.
- Shrunk to match: `T-uigpu-02` (merge moved to F1), `T-uigpu-11` (patch moved to F2),
  `T-uigpu-40/41/42` (now only app-gpu-adapter wiring; the pin moved to F3/F4/F5).

## Dedupe decisions (one owner each)

| Work | Owner | Other task |
|---|---|---|
| ext-conformance `origin_carry.rs` (CMP-SEC-ext-conformance) | `T-cmd-20` | `T-rt-43` runs the lint and keeps only the adapter structural lint |
| craft-nn helper (CMP-COM-ext-nn = CMP-COM-craft-nn-helper) | `T-rt-37`; placement in `T-rt-38` | `T-sdktrust-38` removed |
| Switches and BUILD_DEFAULTS | `T-sdktrust-03` (ext-core) | `T-rt-05` applies organisation policy to them and owns the context table |
| ext-core `filetypes.rs`, `persist.rs` | `T-rt-02` | trust area never touches them |
| Meta draft and backfill tool | `T-cmd-07` (absorbs `--apply`) | `T-pc-02` removed; `T-fc-01` and `T-ec-01` xtasks are thin callers |
| `exposure()` | `T-cmd-05` | `T-pc-07`, `T-fc-05`, `T-ec-05` call it (notes) |
| `crates/ext-js/node-compat` | `T-sdktrust-20` (absorbs errno test) | `T-pc-40` removed |
| ext-host deletion | `T-rt-45` (absorbs bench-host retarget) | `T-iso-45` and `T-rt-44` removed; `native-protocol.md` goes to `T-sdktrust-42` |
| launcher off ext-host | `T-sdktrust-39` | `T-rt-44` removed |
| launcher WFP installer | `T-iso-41` | `T-sdktrust-39` drops `install/wfp.rs` |
| ext-core legacy code incl. `craft_ext_core::ui` | `T-sdktrust-45` | `T-uigpu-44` deletes ext-ui first |
| UI and web conformance families | `T-cmd-34` | `T-uigpu-43` runs them per app and owns the WS6 suite |
| web process lifecycle (start gate, charge, restart) | `T-iso-37` | `T-uigpu-31` keeps frame cache, discard order and benches |
| ext-core LIMITS | split out as `T-iso-01b` | `T-iso-01` keeps the crate scaffold |

## Cycle fixes

1. **Close tasks depended on too early.** CMP-COM-ext-conformance resolved to `T-cmd-44` (WS14 close),
   which needs the app adapters, which needed it. Adapters (`T-ec-08`, `T-pc-16`, `T-pc-37`, `T-fc-19`)
   and `T-rt-43` now depend on the harness `T-cmd-24`; `T-uigpu-43` depends on `T-cmd-34`. This breaks
   the four cmd/pc cycles.
2. **Docs generator waited on security adapters.** `T-cmd-23` reads the three `api.lock.json` files, so
   it depends on the lock tasks (`T-ec-05`, `T-pc-06`, `T-fc-05`), not on `T-pc-36`/`T-fc-09`.
3. **CMP-COM-ext-ui-fw resolved to its conformance task.** Consumers now name the slice they use:
   input `T-uigpu-19` (`T-cmd-30`), windows `T-uigpu-22` (`T-ec-x14`), manager `T-uigpu-21`
   (`T-sdktrust-39`), manager+media (`T-cmd-33`, `T-ec-09`, `T-pc-32`, `T-fc-24`), full (`T-sdktrust-45`).
4. **Web process vs web library.** `T-uigpu-27` is the CEF library that `craft-plugin-web` links, so
   `T-iso-37` depends on `T-uigpu-28` (engine plus bridge), and the docked (default) and window modes
   (`T-uigpu-29`, `T-uigpu-30`) build on `T-iso-37`. This breaks both web cycles.
5. **GPU cache vs GT4.** `T-rt-23` needs only ext-gpu's resource table, so it depends on `T-uigpu-33`;
   GT1/GT2 (`T-uigpu-34`) then build on the cache. Same pattern: `T-iso-20` needs only the validator
   (`T-uigpu-32`), and the GT3 proxy (`T-uigpu-36`) consumes the worker's lists.

## Overlap ordering

- craft-libs root: F1, then `T-uigpu-02`, then the craft-command chain `T-cmd-01..14`, then preserve
  (`T-cmd-16/17`, moved off the critical path), then `T-cmd-15`. `T-iso-42` precedes `T-sdktrust-34`.
- craft-extensions root `Cargo.toml` and `xtask/src/main.rs` follow one scaffold chain: F2/F7, then
  `T-sdktrust-01`, `T-iso-01`, `T-uigpu-11`, then `T-rt-01` and `T-iso-10`, then `T-cmd-19`, `T-ec-x01`, `T-pc-50`,
  `T-uigpu-44`, `T-rt-45`. `T-cmd-23` and `T-uigpu-45` come after `T-cmd-19`.
- ext-core chain: `T-iso-01b`, `T-rt-02`, `T-sdktrust-02..05`, `T-rt-33`, `T-pc-27`.
  `T-sdktrust-04` precedes the new ext-ui-fw modules (`T-uigpu-18`).
- Workflows: `T-cmd-38` precedes `T-iso-43`, `T-sdktrust-46`, `T-uigpu-45`, `T-cmd-39`.
- SDK output: `T-pc-53` (paths corrected to craft-guest/craft-native) follows `T-sdktrust-18/19`.
  `T-sdktrust-46` regenerates after `T-fc-39`, `T-fc-44`, `T-pc-53`.
- App files: `T-uigpu-40/41/42` precede `T-ec-10`, `T-pc-29`, `T-fc-26`. `T-rt-30` follows `T-ec-x02`.

## Global ordering principles

1. Foundation first: pins, patches, fork and unsafe policy in waves 0 and 1, ancestors of their repo.
2. A CMP dependency names the slice a task uses. Close, gate and conformance tasks are never
   dependencies of the tasks they verify.
3. Shared registration files (root `Cargo.toml`, `Cargo.lock`, `lib.rs` mod lists, `xtask/src/main.rs`)
   have one explicit chain per repo, in the order the crates are needed.
4. Libraries before the processes that link them; processes before the modes built on them.
5. Deletions wait for their CUT gate: `T-ec-10`, `T-ec-27`, `T-pc-37`, `T-fc-20`, `T-uigpu-44` and
   `T-rt-45` depend on `T-cmd-39`, as that task states. Then ext-ui goes before ext-host, ext-host
   before ABI 1, and ext-core legacy last.
6. The build verifies on the Mac only. `T-iso-43` lost its owner-approved-run criterion.
   `T-cmd-46-final-ci-full` (all workflows) depends on every terminal task, and
   `T-cmd-47-final-ci-windows-linux-hardware` follows it. They are waves 44 and 45.
7. Owner decisions: CefDocked stays default (`T-uigpu-29`), and pshost, aehost and OFX tasks are
   noted as full-capability, beta-only builds. No task adds plugin network, and none defers work.

## Five riskiest cross-area seams

1. **One local craft-libs for every pin (F1, then F2..F6).** EffectCraft pins five craft-libs revs and
   FigCraft six. Path patches replace all of them with plugin-beta HEAD, so API drift between those revs
   breaks app checks inside the foundation tasks. The F1 merges of a6b9d9c, cc23ffd and cca00b2 may
   conflict.
2. **egui unification.** EffectCraft, FigCraft and craft-libs move from 6d518fc to e9711ca plus the fork
   commits. Cargo may not apply a `[patch]` to a source reached only through `[patch.crates-io]`. In
   that case the egui `[patch.crates-io]` lines are the only storytold lines that change. The
   `craft::egui_fork` check switches from a rev to a path source.
3. **The ext-core chain.** `T-sdktrust-02/04` repoint imports across ext-host, ext-ui, ext-ui-fw, store,
   cli and manager. The M1 permission-risk-notice-policy interface feeds `T-rt-05`, `T-cmd-23`,
   `T-uigpu-20` and the gate, so a change there invalidates several areas.
4. **The web stack across iso and uigpu.** It runs engine library, then bridge, then confined process,
   then docked and window modes, then cache. Lifecycle is split between `T-iso-37` and `T-uigpu-31`.
   The web stack must be offline by construction, and `T-ec-09` and `T-fc-38` sit on it.
5. **One GPU device.** craft-gpu broker and interop (`T-uigpu-03..06`) and the fork's
   `recreate_device` feed app-gpu-adapter, ext-gpu, the runtime cache (`T-rt-23`) and the three app GPU
   paths. Device loss and single-flight caching have to agree across five areas.
