Vendored from luminal-ai/egglog commit 1bb30831e11121bd639caf93d84465d8d110e3f7.

The SymbolGen fresh-name encoding now length-prefixes the hint and separates its
counter. Previously the second temporary for `v1` collided with the first for
`v11`. An imported 512-stage add/multiply chain lost 50 stages before saturation.
The backend deep-arithmetic regression and symbol_collision_tests cover this.
The original MIT license and source tests are retained.

ExecutionState mutation buffers use a sparse, table-id-ordered map. Large
captured graphs introduce many global binding tables, while each action writes
only a few. This avoids allocating and dropping a dense table-id-sized array
for every action, retaining buffer flush order and mutation notifications.

The optional `egglog::query` trace target brackets individual query execution
with its rule description and elapsed time. Logging is off by default; the
host-only `pt2_saturation` tool enables it to attribute stalled compiler joins.
`EGGLOG_PROFILE_QUERY_TASKS=1` also sums elapsed time inside forked join and
action tasks by rule. Parent query timers otherwise omit that work. This is a
diagnostic sum of concurrent task durations, not elapsed compilation time.

Serialization interns canonical class IDs for one immutable snapshot, reuses
primitive nodes, and builds class metadata once. Container edge rotation is
preserved. `refresh_serialized_subsumption` validates all existing function
rows and visible global bindings before updating subsumption flags in place.
It permits only explicitly named new annotation relations to be omitted and
fails closed on structural changes. Snapshot node IDs stay stable even when
subsumption moves the live table's offsets. The backend's `compile_snapshot`
regressions cover unions, insertion, deletion, annotations and global metadata.

Consecutive proof-free check commands share one read-only backend query round;
mutating commands remain strict execution boundaries. Failures are returned in
source order and temporary rules/external callbacks are released on failure.
Rule/check shadowing uses a borrowed global table and a local name map, retaining
global alias and duplicate-local rejection without cloning every global name.
The backend's batched_checks tests cover success/failure order, command boundaries,
state preservation, scope isolation and the upstream shadowing fixtures.

Free-join probes borrow a column index from a cache scoped to a single rule-set
execution. Only tables referenced by its plans receive entries. The cache drops
before merging writes so index reset retains unique ownership; the core relation
suite exercises serial/parallel joins, updates, rebuilds and query intersections.

Rule-set construction also shares immutable timestamp/literal constraint subsets
across seminaive variants. Its cache exists only while the builder holds the
database; a new builder refreshes it after execution/rebuild. Plan headers share
these subsets and diagnostic symbol maps use Arc ownership. The cached-constraint
regression covers repeated atoms, sparse/empty subsets, deletion, insertion and
report generation; the core relation and bridge suites pass.

Dynamic column probes identify the cached index by column ID and borrow it
through the probe's owned trie node. Index storage uses OnceLock values rather
than per-probe Arc clones, removing shared atomic reference-count contention.
Execution-only program loading no longer retains a duplicate resolved AST;
resolve-only calls and proof history keep their original command inventories.

Constructor ingestion now interprets total constructor trees and fresh internal
let initialization without building a temporary join query for every fact.
The fast path admits only literals, constructors and initialized internal let
reads, retains a flush per action, and excludes term encoding/proof execution.
A regression compares canonical retained rows against compiled evaluation.
Incremental rebuild also skips reverse-index refresh on an empty representative
delta; the index's version tracker retains intervening row changes until needed.

Ground constructor facts resolve their sorts directly from declared constructor
signatures. Primitive calls, unknown names, invalid inputs and general constraints
retain the normal type solver. Constructor-action ingestion uses a checked flush
so illegal merge failures are reported at the same action boundary. Differential
type-resolution/action tests compare the shortcut against the general evaluator.

Serialization retains singleton class representatives inline and advances a
cursor for multi-node edge rotation, preserving the exact rotate-before-read
sequence. Sort-cache lookups borrow names once, and ordered output maps reserve
space for known rows before insertion. A differential representative-sequence
test covers singleton and multi-node classes; snapshot tests cover projection,
subsumption, global bindings and structural invalidation.

## External snapshot ownership

The compact format, exporter, refresh policy and associated tests are owned by
`luminal-ai/luminal_trainium` in `crates/trainium-snapshot`. Egglog retains a
read-only `SnapshotReader` for canonical values, function rows, schema costs,
container representations and database/table versions. This interface does
not depend on any compiler snapshot format. Egglog continues to depend on the
unmodified crates.io `egraph-serialize` 0.3.0 diagnostic format.

These patches were extracted from Trainium commit
`f39babf9a2f7f2998b5226fbc5745c117cef5f77` on top of
`1bb30831e11121bd639caf93d84465d8d110e3f7`, including Luminal's subsumed-insert
support. Upstream files omitted from the Trainium vendor tree remain intact.

Cached rule plans no longer keep the table subsets computed while planning.
`RuleSet::build_cached_plan` stores `Plan::without_planning_subsets()`: atoms and
headers keep their fast/slow constraints, and their subsets are empty, because
`add_rule_from_cached_plan` reprocesses fast constraints against the live
database each time. Before this, every constant-constrained atom of every rule
pinned two copies (atom + header) of the matching row offsets as of the rule's
first run. With ~61K backend rules this was 19 GB on an empty graph and
~150 GB for an 8-layer DeepSeek graph. `cached_plans_drop_planning_subsets_and_still_see_new_rows`
covers it. `(hc as _)` in two removal paths is spelled `HashCode` so the lib test
target infers the type.

## Patches moved from luminal_trainium's vendored copies (2026-11-28)

These were carried in `luminal_trainium/vendor/{egglog,egglog-bridge,egglog-core-relations}`
on top of `9d21524350313264a39abcf74eda7323fb8f51e4` and patched in with
`[patch."https://github.com/luminal-ai/egglog"]`. They now live here, so every
egglog consumer pins one revision.

### core-relations

`Database::merge_all` collects each stratum's pending tables by walking the
(small) set of tables to merge and testing stratum membership, instead of
walking every table of the stratum and testing membership in the pending set,
and keeps them in a sparse table-id-ordered list instead of a map dense over
all table ids. A captured graph binds every value with a `let`, so loading the
40-layer DeepSeek V4.1 program's 1.4M facts was quadratic (each 10k-command
chunk 0.4 s -> 1.2 s and growing); with this, fact loading went 53.6 s -> 22 s
and stays linear. The same tables are merged, in the same table-id order.

`RuleSetBuilder` keeps a separate header cache for a single constraint (every
seminaive timestamp bound), keyed by (table, constraint) instead of a freshly
collected constraint list. Same headers.

`ExecutionState`'s shared early-stop flag sits in its own
`crossbeam::utils::CachePadded` cell, off the cache line of its `Arc`'s
reference count. The parallel join clones and drops handles per drained batch
while every match loop reads the flag; sharing a line cost ~8.7 s of the
40-layer saturation profile. Semantics unchanged; schedule 50 s -> ~42 s.

### egglog

Eq-sort globals are rows of one table per sort instead of one table each
(marked `LUMINAL PATCH`).

- `ast/remove_globals.rs`: `(let name expr)` of an eq-sort is
  `(set (@let-table:<Sort> key) expr)` on that sort's hidden let table
  (`(i64) -> <Sort>`, declared at the sort's first `let`), keyed by the
  global's ordinal in declaration order (`LetTables`). Every reference to the
  global, in top-level commands and in rule queries, reads that row. Globals
  of primitive and container sorts keep their zero-argument functions.
- `lib.rs`: the e-graph owns the `LetTables`; the global's name is still
  checked for shadowing; the direct (uncompiled) action path admits a
  let-table read like the zero-argument global read it replaces;
  `let_name` / `let_table_rows` / `Function::is_let_table` expose the
  globals to snapshot exporters.
- `serialize.rs`: the serialized e-graph still names each global's class
  (`extra["let"]`), in declaration order, and subsumption refresh checks
  them as before.

The 40-layer DeepSeek V4.1 program binds ~400k values with `let`, and each was
its own table visited by every rebuild (400,473 one-row tables -> 12 let
tables; schedule 299 s -> 230 s, rebuild 41 s -> 10 s). Saturation produces the
same tables apart from the globals' own. The proof-encoding snapshot
`doc_example_add_function1` is updated (its one encoded `let` is a let-table
row).

Two boundaries keep egglog's own behaviour where the let table must not show:

- A let table is only the one this e-graph declared (`LetTables::declares`,
  `Function::let_table`). When a resolved program's text runs again in another
  e-graph (the `_desugar` test runs), `@let-table:<Sort>` is an ordinary
  function and its rows carry no global names.
- `file_supports_proofs` resolves with let tables off (`LetTables::disabled`),
  so its check reads globals as upstream writes them and classifies every test
  file exactly as before.

`test_desugar_includes` and two `test_command_macros` assertions now expect the
let-table form of a resolved `let`. The rest of the suite fails exactly the
tests that fail on the fork's base revision.

`desugar_command` renders a command to a string (to name an unnamed rule or
rewrite) only in the arms that use it, with the same text; facts, declarations
and actions no longer pay for it (~1.1 s of loading the 40-layer program).

The parser's character cursor reads and steps over an ASCII byte directly; any
other byte takes the old char-boundary path. Same tokens and spans.

### egglog-bridge

`Query::add_rules_from_cached` skips a seminaive variant whose focus atom has
no row at or after the rule's last run (its first constraint would leave the
query empty, so core-relations adds nothing for it). Whether a table has such
rows is probed once per (table, timestamp column, timestamp) per ruleset
build, with `RuleSetBuilder::estimate_size`, which never under-counts, so a
variant is skipped only when core-relations would have refused it. The ruleset
built is unchanged. On the 3-layer DeepSeek V4.1 decode program ruleset
building went 13.1 s -> 6.4 s (70M variant additions, 98% empty).

A `:no-merge` function whose values are e-class ids holds a conflict until the
rebuild has closed the union-find under congruence, and errors only if the two
values are still two classes then (`DeferredAssertEq`,
`EGraph::settle_deferred_eq`; checked after `rebuild` and on the no-union paths
of `run_rules` and `flush_updates`). A rebuild pass canonicalizes every table
against the union-find as the pass began, so a union can collapse two keys one
pass before the values they map to. On the 3-layer DeepSeek V4.1 piece replayed
at T=1, the pin collapse of two sequence symbols to 1 made two broadcast terms
one class a pass before their shapes `[a, 128]` and `[b, 128]` were, and the
eager check failed ("Illegal merge attempted for function shape-of") on two
shapes that were equal once the rebuild finished. Functions with base-typed
values keep the eager check. `tests/no_merge_settling.rs` covers both sides
(first ported from luminal_trainium 6e702fd98).
