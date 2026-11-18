# Build system (beta only)

How the v3 architecture gets built. The owner's rules are in [../owner-instructions.md](../owner-instructions.md).

| Path | Role |
|---|---|
| `lean-plan.md` | The current plan (2026-11-20): lean architecture, cuts, reuse |
| `tasks-v3.jsonl` | The superseded 388-task v3 graph, reference only |
| `tasks.jsonl` | The task graph: one record per coder-sized task, with owned paths, the spec components and tests it completes, dependencies and status |
| `plans/graph-<area>.json` | Planner output per area, merged into `tasks.jsonl` |
| `plans/<task>.md` | The implementation plan each task's planner writes |
| `ledger.jsonl` | Review findings left open or minor, and blockers |
| `scripts/brief.py` | Prints the spec records a task needs (`--task <id>`) |
| `scripts/graph.py` | `merge`, `status`, `ready`, `batch`, `apply`, `set` |
| `bin/lcargo` | The only local cargo: scoped to one crate, two global build slots, low priority, no `build`, `--workspace` or `--release` |
| `bin/watch.py` | Watchdog over a running workflow's journal: interval report and stall detection |
| `workflow-build.js` | The build workflow |

## Loop

1. `graph.py batch [areas]` produces the workflow input.
2. `workflow-build.js` schedules ready tasks: dependencies done, no path overlap with running tasks. Each
   task runs:
   1. Plan, by Opus 5.5 at high effort.
   2. Implement and commit, by Opus 5.5 at medium effort.
   3. Review, by Opus 5.5 at high effort. If needed, up to two fix-and-review rounds follow.
3. `graph.py apply <results.json>` records the outcomes. Open findings go to `ledger.jsonl`.
4. At milestone gates, Sol 6.2 at high effort gives an independent second review.
5. Full builds and the Windows and Linux runs happen last, in CI on the forks.
