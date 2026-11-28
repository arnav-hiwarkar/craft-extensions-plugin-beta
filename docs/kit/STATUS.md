# Plugin system: where we are (stopped by the owner, 2026-11-28 evening)

Everything is stopped. Start nothing until the owner says so. This page is the single note: what the system is,
where the code is, what state each piece is in, and what is left. Older detail: `NEXT.md` (study findings),
`study/` (four studies), run files in `pluginkit/run-1128/` on the Mac (`units.tsv`, `decisions.tsv`,
`designs/`, `reports/`, `briefs/`, `preferences.md`).

## Decisions that hold

- One plugin system: the Craft plugin kit. Upstream EffectCraft's own plugin code (wasmi effect loader, Plug-in
  Library) and every older system are to be purged; no compatibility with them.
- Shared logic lives in the kit (craft-extensions, branch `kit`). EffectCraft holds only app wiring.
- Rust only. No Python, shell or other scripts in any repo.
- Only Forgejo `ash/*` and GitHub `arnav-hiwarkar/*`. Never storytold.
- The catalogue is signed only with the owner's key, which lives on archbox.
- Distribution work (TUF, CI signing, publishing flow) is deferred.

## Where the code is

| Repo | Branch | Head | What |
|---|---|---|---|
| craft-extensions-plugin-beta | `kit` | `6201ea9f` | The kit: 10 crates, about 37,000 lines of Rust plus 7,300 of tests |
| effectcraft-pluginkit | `kit` | `b4db6c323` | EffectCraft with the adapter and 13 reference plugins; pinned to kit `df49f49` |
| craft-launcher-plugin-beta | `kit` | `4ab4b28` | Launcher Plugins tab; still on an older kit |
| craft-plugins | `main` | `462ce8a` | Catalogue, serial 3, expires 2026-12-28 |
| craft-extensions-plugin-beta | `catalogue-tool` | `68091d8` | Rust `craft-ext catalogue verify/resign` (old CLI; to fold into the kit CLI) |

## History in five lines

1. 11-22 to 11-26: first plugin kit inside craft-libs and EffectCraft (branches `pluginkit`, `pk/*`).
2. 11-27: kit moved into craft-extensions; EffectCraft rejoined with upstream main; helper, store, manager,
   launcher tab, author CLI built. Paused 11-28 morning.
3. 11-28 morning: four read-only studies of the whole system (`study/`), plan in `NEXT.md`.
4. 11-28 day: parallel run on the Mac (`run-1128`): four designs, 17 units landed, catalogue re-signed.
5. 11-28 evening: owner stopped the run: too many parallel units, EffectCraft not yet using the new kit work.

## Landed on `kit` in the 11-28 run

Kit: atomic CPU render and per-row cancel; SDK reports its API version; load-time validation; store
compatibility, serial floor, shared release selection, manager UI fixes; lifecycle (`plugin-host/src/lifecycle`);
panel forwarding (`forward.rs`); typed `GpuProgram`; `craft-plugin-wgpu` crate; translation of all plugin text;
reply rule and row keys; author panel test kit; SIMD builds; `craft-ext pin`; tests robust under load; typed
document API (`craft_plugin::doc`); full mask data and coverage.
EffectCraft: prooffix and gpumeasure branches merged with fixes; one-file store migration fixes; kit pinned by rev.

## Stopped mid-work (all pushed unless noted; worktrees in `run-1128/wt/`)

| Branch | Repo | State |
|---|---|---|
| `k/ae-choices` | cx | Done (choices by id, ints, hidden params); merge into kit half done, uncommitted |
| `k/ae-invoke` | cx | Done (command context, events, timers); needs merge; duplicates id types from `doc.rs` |
| `k/ae-cx` | cx | Done (render context: seed, pixel aspect, working space, shutter, cancel; stretched-time fix); merge half done |
| `k/map` | cx | Map kernel: CPU half done; GPU lowering in progress (3 files uncommitted) |
| `k/caps2` | cx | Parameter supervision and value-to-text, kit side; five fixes in progress, mid-merge |
| `k/store-import` | cx | Safe migration (`try_bundles`, `import_release`), app version required by type; 21 commits |
| `k/ui-widgets` | cx | New widgets, opt-in canvas hover; 5 commits |
| `k/native` | cx | Native helper with shared memory and lanes; partway |
| `k/correct` | ec | Export hooks on every path, autosave identity, no phantom undo, GPU decline memory; 4 commits, 7 files uncommitted |
| `k/integrate` | ec | EffectCraft onto the current kit; just started |
| `k/plugins` | ec | Reference plugins onto the kit SDK; not started |

Known break on `kit`: five lifecycle tests fail because a test manifest lacks `"api": 2`.

## What is left, in order

1. Land the finished kit branches one at a time (choices, invoke, render context, store import, widgets).
2. EffectCraft onto the current kit on one branch: pin, lifecycle, GPU crate, forwarding, render context, masks,
   document API, choices, command context. Delete the EffectCraft code the kit now owns.
3. Reference plugins onto the kit SDK (they still build against craft-libs `9b93c99`).
4. Purge: upstream's plugin loader and Plug-in Library, the old scripts in `plugins/` (9 files), duplicate
   tooling (`xtask plugin`), old craft-extensions crates.
5. Prove it in the app: install and render 13 plugins, plugin vs built-in bench, windowed check.
6. Finish Map on GPU, supervision, native helper; then one mass review.
7. Plugin UI on the new UI framework (design not done).
8. Later: transitions, two-output effects, audio effects, importers/exporters, GPU fallback speed, distribution.

## Designs (accepted, in `run-1128/designs/`)

`D-PERF.md` (Map kernel, GPU fallback, memory, native), `D-ARCH.md` (kit/app boundary), `D-AE.md` (After Effects
parity), `D-UI.md` (plugin UI). Not finished: UI framework, purge.
