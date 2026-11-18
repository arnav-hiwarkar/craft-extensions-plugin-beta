# T-sdktrust-32-craft-graph: craft-graph graph model and cook scheduler

New crate `craft-libs/crates/graph` (`craft-graph`). Generalises materialcraft-eval's `cook` (topo walk,
`only` roots, cancel flag between nodes, byte-bounded LRU of node outputs keyed by a hash of node + inputs)
into an app-neutral library. Nothing old is deleted in this task: materialcraft keeps its eval until a later
migration task; no app depends on craft-graph yet. Dep T-cmd-F1 is an ordering dep only (its merges are on
plugin-beta already); nothing it adds is used here.

## Design (why it is the simplest correct one)
- **Valid by construction.** Every mutation validates (node type known in the kind, port exists, port types
  connect, no cycle, depth and size bounds). So `topo_order`, `expand` and `cook` are infallible; the only
  `Result`s are on mutations. Fail closed: a refused mutation leaves the graph unchanged.
- **One authority for dirtiness and caching: the content key.** Each node's key is a Merkle hash (blake3) of
  kind id, node type id, params bytes, `Evaluate::extra_key`, and per input the source key + output index (or an
  "absent" marker). A change upstream changes every key downstream and nothing upstream, so "dirty" is simply
  "key not among the last cook's live results". No per-node stamps to keep in sync; identical sub-trees share a
  key and cook once; undoing an edit is a cache hit.
- **Subgraphs are flattened, not recursed.** `expand()` inlines subgraph nodes into one flat graph and records
  each flat node's path (`[outer, inner, ...]`). The scheduler cooks only flat graphs, so caching, dirtiness and
  parallelism work across subgraph boundaries with no second code path. Depth (`MAX_DEPTH = 8`) and flattened
  size (`MAX_NODES = 65_536`) are checked when a subgraph is added, which makes expansion infallible and bounds
  hostile input (no exponential blow-up).
- **Parallel cook = Kahn levels on rayon.** Per level: serial pass resolves live/cache hits (needs `&mut` LRU),
  misses evaluate with `par_iter` in the current rayon pool (hosts pick threads with `pool.install`), then a
  serial pass stores results. Simpler than a dataflow scheduler and deterministic in results.
- **Values are app-defined.** `Evaluate::Value` is generic; outputs are `Arc<V>` so downstream shares them.
  Params are opaque bytes (`Vec<u8>`): apps and graph.node@1 plugins already carry encoded params, and bytes hash
  canonically. Port types are strings declared by the graph kind (what a graph.node@1 manifest declares).

## Files and public API
`crates/graph/Cargo.toml`: name `craft-graph`, workspace package fields, `[lints] workspace = true`, deps
`blake3 = { version = "1.8", default-features = false, features = ["pure"] }` (same as craft-doc),
`rayon`, `serde`, `thiserror` (workspace).

`src/lib.rs`: deny attrs copied from craft-flow (`unwrap_used, expect_used, panic, unimplemented, todo,
unreachable`); `mod kind; mod graph; mod subgraph; mod cache; mod cook;`; re-exports below;
`pub const MAX_DEPTH: usize = 8; pub const MAX_NODES: usize = 65_536;`.

`src/kind.rs` (serde Serialize/Deserialize on all three, they come from manifests):
- `pub struct PortDecl { pub name: String, pub ty: String, pub required: bool }`
- `pub struct NodeType { pub id: String, pub inputs: Vec<PortDecl>, pub outputs: Vec<PortDecl> }`
- `pub struct GraphKind { pub id: String, pub node_types: BTreeMap<String, NodeType>, pub conversions: BTreeSet<(String, String)> }`
- `impl GraphKind { pub fn node_type(&self, id: &str) -> Option<&NodeType>; pub fn connects(&self, from: &str, to: &str) -> bool /* from == to || conversions has (from,to) */ }`

`src/graph.rs`:
- `pub struct NodeId(pub u32)` (Copy, Ord, Hash, Debug); `pub struct PortRef { pub node: NodeId, pub port: u32 }`;
  `pub struct Edge { pub from: PortRef, pub to: PortRef }`.
- `pub struct Op { pub ty: String, pub params: Vec<u8> }`; `pub enum Node { Op(Op), Subgraph(Arc<Subgraph>) }`.
- `pub enum GraphError` (thiserror, Clone, PartialEq, Eq): `UnknownNodeType(String)`, `UnknownNode(NodeId)`,
  `NoSuchPort(PortRef)`, `TypeMismatch { from: String, to: String }`, `Cycle`, `InputTaken(PortRef)`,
  `KindMismatch { expected: String, found: String }`, `TooDeep`, `TooLarge`.
- `pub struct Graph { kind: Arc<GraphKind>, nodes: BTreeMap<NodeId, Node>, edges: BTreeMap<PortRef, PortRef> /* to -> from */, next: u32, flat_len: usize, depth: usize }`
- `impl Graph`: `new(kind: Arc<GraphKind>) -> Self`; `kind(&self) -> &Arc<GraphKind>`;
  `add(&mut self, op: Op) -> Result<NodeId, GraphError>`; `add_subgraph(&mut self, sub: Subgraph) -> Result<NodeId, GraphError>`;
  `remove(&mut self, id: NodeId) -> Result<Node, GraphError>` (drops its edges);
  `set_params(&mut self, id: NodeId, params: Vec<u8>) -> Result<(), GraphError>` (subgraph node: `UnknownNodeType`);
  `connect(&mut self, from: PortRef, to: PortRef) -> Result<Option<Edge>, GraphError>` (replaces and returns the
  edge already on `to`, one editor undo step; `Cycle` when `from.node == to.node` or `to.node` reaches `from.node`);
  `disconnect(&mut self, to: PortRef) -> Option<Edge>`; `node(&self, NodeId) -> Option<&Node>`;
  `nodes(&self) -> impl Iterator<Item = (NodeId, &Node)>`; `edges(&self) -> impl Iterator<Item = Edge>`;
  `inputs(&self, NodeId) -> &[PortDecl]`; `outputs(&self, NodeId) -> &[PortDecl]` (subgraph: its interface decls);
  `topo_order(&self) -> Vec<NodeId>` (Kahn, ready set as BTreeSet so order is deterministic, smallest id first);
  `downstream(&self, NodeId) -> BTreeSet<NodeId>`; `expand(&self) -> Expanded`.
- `#[cfg(test)] mod tests;` -> `src/graph/tests.rs` (so test paths read `graph::tests::<name>`).

`src/subgraph.rs`:
- `pub struct Subgraph { pub graph: Graph, pub inputs: Vec<(PortDecl, Vec<PortRef>)>, pub outputs: Vec<(PortDecl, PortRef)> }`
  (input i feeds each listed inner input port; output j is the listed inner output port).
- `add_subgraph` validates: same kind id (`KindMismatch`), every target is an existing inner input port
  (`NoSuchPort`), not connected inside nor listed twice (`InputTaken`), `connects(decl.ty, port.ty)` and for
  outputs `connects(port.ty, decl.ty)` (`TypeMismatch`), `1 + inner.depth <= MAX_DEPTH` (`TooDeep`),
  `self.flat_len + inner.flat_len <= MAX_NODES` (`TooLarge`; `add` checks `flat_len + 1` the same way).
- `pub struct Expanded { graph: Graph, paths: BTreeMap<NodeId, Vec<NodeId>>, exports: BTreeMap<Vec<NodeId>, Vec<PortRef>> }`
  with `graph(&self) -> &Graph`, `path(&self, NodeId) -> Option<&[NodeId]>`. Flat ids are allocated in a
  deterministic walk; outer edges into a subgraph input fan out to its targets, edges out of a subgraph output
  start at the (recursively resolved) inner source.

`src/cache.rs`: `pub struct Key([u8; 32])` (Copy, Eq, Hash, Ord, Debug); `pub(crate) struct Cache<V>`: byte-bounded
LRU (`entries: HashMap<Key, (Outputs<V>, usize, u64)>`, `order: BTreeMap<u64, Key>`, `bytes`, `cap`, `tick`,
`MAX_ENTRIES = 8192`), `get(&mut self, Key)`, `put(&mut self, Key, Outputs<V>, bytes)`; zero-byte or over-cap
results are not stored (materialcraft rule). `pub type Outputs<V> = Arc<[Arc<V>]>`.

`src/cook.rs`:
- `pub struct CancelToken(Arc<AtomicBool>)` (Clone, Default): `new()`, `cancel(&self)`, `is_cancelled(&self) -> bool`.
- `pub trait Evaluate: Sync { type Value: Send + Sync;`
  `fn evaluate(&self, op: &Op, inputs: &[Option<Arc<Self::Value>>], cancel: &CancelToken) -> Result<Vec<Self::Value>, String>;`
  `fn conforms(&self, value: &Self::Value, ty: &str) -> bool; fn bytes(&self, value: &Self::Value) -> usize;`
  `fn extra_key(&self, op: &Op) -> Vec<u8> { Vec::new() } }` (rustdoc: evaluate must be pure in op, inputs and extra_key).
- `pub enum NodeError { Failed(String), MissingInput(u32), Upstream, Arity { expected: usize, got: usize }, OutputType(u32) }` (Clone, PartialEq, Eq, Debug).
- `pub struct Cooked<V> { pub results: BTreeMap<Vec<NodeId>, Result<Outputs<V>, NodeError>>, pub evaluated: usize, pub cache_hits: usize, pub cancelled: bool }`
  with `output(&self, path: &[NodeId], port: usize) -> Option<&Arc<V>>`. Subgraph node paths get the composed
  result of their exports (any export error -> `Upstream`).
- `pub struct Scheduler<V> { cache: Cache<V>, live: HashMap<Key, Outputs<V>> }`:
  `new(cache_bytes: usize) -> Self`; `cook<E: Evaluate<Value = V>>(&mut self, graph: &Graph, eval: &E, only: Option<&[NodeId]>, cancel: &CancelToken) -> Cooked<V>`;
  `dirty<E: Evaluate<Value = V>>(&self, graph: &Graph, eval: &E) -> Vec<NodeId>` (top-level ids, ascending, whose
  flat keys are not all live); `clear(&mut self)`.
- Cook steps: expand; keys in topo order; restrict to ancestors of `only` (a subgraph target means all flat nodes
  under it); levels; per node: cancelled -> stop (no result, `cancelled = true`); upstream error -> `Upstream`;
  required input absent -> `MissingInput(i)`; live hit, else cache hit (`cache_hits += 1`), else evaluate
  (`evaluated += 1`), check arity and `conforms` against the node type's output decls. Errors are never cached.
  After the cook, live = (old live restricted to current keys) + new results; dropped live entries go to the cache.

## Tests (`src/graph/tests.rs`; test kind "num" (+ "text"), types `const` (out num, params = i64 LE), `add` (in num
required, out num, adds params), `stop` (in num, cancels the token then passes through), `fail`, `slow`; evaluator
`Arith` counts calls in an AtomicUsize; helper `num(&cooked, &[id]) -> Option<i64>`)
- `cycle_refused`: a=const 1 -> b=add -> c=add; `assert_eq!(g.connect(out(c), inp(b)), Err(GraphError::Cycle))`;
  `assert_eq!(g.connect(out(b), inp(b)), Err(GraphError::Cycle))`; `assert_eq!(g.edges().count(), 2)`;
  `assert_eq!(g.topo_order(), vec![a, b, c])`.
- `dirty_propagates_only_downstream`: a=const 1 -> b=add 1 -> c=add 1, d=const 5; first cook `evaluated == 4`;
  `g.set_params(b, 10i64.to_le_bytes().to_vec())`; `assert_eq!(s.dirty(&g, &e), vec![b, c])`; recook
  `assert_eq!(cooked.evaluated, 2)`, `assert_eq!(num(&cooked, &[c]), Some(12))`, `assert_eq!(s.dirty(&g, &e), vec![])`.
- `cache_hit_skips_cook`: a=const 1 -> b=add 1; cook (evaluated 2); params 2 -> cook, `num(b) == Some(3)`; params 1
  -> cook: `assert_eq!(cooked.evaluated, 0)`, `assert_eq!(cooked.cache_hits, 1)`, `num(b) == Some(2)`,
  `assert_eq!(e.calls(), 3)`.
- `cancel_stops_cook`: const 1 -> add 1 -> stop -> add 1 -> add 1 (n0..n4); `assert!(cooked.cancelled)`,
  `assert_eq!(cooked.evaluated, 3)`, `assert_eq!(num(&cooked, &[n3]), None)`; recook with a fresh token:
  `assert!(!cooked.cancelled)`, `assert_eq!(cooked.evaluated, 2)`, `assert_eq!(num(&cooked, &[n4]), Some(4))`.
- `subgraph_expands`: inner add 1 -> add 1 with input 0 -> first add, output 0 <- second add; outer const 5 -> s ->
  t=add 0; `assert_eq!(x.graph().nodes().count(), 4)`; all flat nodes are `Node::Op`; `assert_eq!(x.path(id), Some(&[s, i2][..]))`
  for the flat copy of the second inner add; cook: `num(&[s]) == Some(7)`, `num(&[s, i2]) == Some(7)`, `num(&[t]) == Some(7)`.
- `nesting_beyond_max_depth_refused`: wrapping a subgraph 8 times succeeds, the 9th `== Err(GraphError::TooDeep)`.
- `type_mismatch_refused`: num -> text port `== Err(GraphError::TypeMismatch { from: "num".into(), to: "text".into() })`, edges unchanged.
- `failure_blocks_downstream`: const -> fail -> add: `results[&vec![f]] == Err(NodeError::Failed("boom".into()))`,
  `results[&vec![a]] == Err(NodeError::Upstream)`; unconnected required input -> `Err(NodeError::MissingInput(0))`.
- `independent_nodes_cook_in_parallel`: two `slow` nodes in a 2-thread `rayon::ThreadPoolBuilder` pool via
  `install`; each bumps an in-flight counter and spins until it reads 2 or 2 s pass; `assert_eq!(max_in_flight, 2)`.
- `only_cooks_ancestors`: a -> b, c independent; `cook(.., Some(&[b]), ..)` gives `evaluated == 2`, `num(&[c]) == None`.

## Registration and checks
- `craft-libs/Cargo.toml` `[workspace.dependencies]`: add `craft-graph = { path = "crates/graph" }` (members are
  `crates/*`). `Cargo.lock` gains the package entry when the test runs.
- `cd /Users/ash/Projects/plugin-beta/craft-libs && /Users/ash/Projects/plugin-beta/craft-extensions/docs/plugins/beta-only/build/bin/lcargo test -p craft-graph`
- `... lcargo clippy -p craft-graph --all-targets -- -D warnings`
- `rustfmt --edition 2024 crates/graph/src/*.rs crates/graph/src/graph/tests.rs` (repo rustfmt.toml applies).
- Commit: `git add crates/graph Cargo.toml Cargo.lock` with the task's commit form; message
  `T-sdktrust-32-craft-graph: graph model and cook scheduler [skip ci]`. Stage only the craft-graph hunks of
  Cargo.toml/Cargo.lock if others have edits pending there (`git diff` first; never revert theirs).
