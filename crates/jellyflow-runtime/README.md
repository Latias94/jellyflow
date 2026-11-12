# jellyflow-runtime

`jellyflow-runtime` is the renderer-neutral graph and view protocol for Jellyflow. It sits between
the portable document model in `jellyflow-core` and framework-native adapters.

```text
GraphRuntime -> ViewSession -> native adapter
ExternalGraphDocument -> ViewSession -> native adapter
```

## Responsibilities

- `GraphRuntime` owns the canonical graph, document revision, profiles, connection policy,
  version-checked commands, subscriptions, and undo/redo history.
- `ExternalGraphDocument` publishes immutable graph and live-incarnation observations from an
  application-owned document. It owns read publication and native lifetimes, with no writable
  runtime, history or codec.
- `ViewSession` owns view-local viewport state, selection, culling, routing, geometry, frame
  tokens, and feedback lifecycle. Multiple sessions can observe one runtime without sharing view
  state.
- `AdapterFrame` and `FeedbackCollector` form the native adapter boundary. An adapter requests an
  owned frame, renders its own components, records complete node and real-port geometry, appends
  graph intents in host order, and submits the feedback once.
- `NodeCatalog` and `NodeKindSpec` contain semantic kind identity and migration, default node data,
  and stable graph-bearing port declarations including direction, capacity, type, and defaults.
  Product palettes own titles, search terms, creation geometry, and port presentation; adapter
  registries independently map semantic nodes to native renderers.
- `io` persists canonical graph files and sanitized editor-state seeds. Framework focus, IME,
  drafts, retained entities, overlays, geometry caches, and themes are not document fields.

## Minimal setup

For a graph created programmatically in the current process:

```rust
use jellyflow_core::{Graph, GraphId};
use jellyflow_runtime::graph::GraphRuntime;
use jellyflow_runtime::schema::NodeCatalog;
use jellyflow_runtime::view::ViewSessionOptions;

let runtime = GraphRuntime::builder(NodeCatalog::new()).build(Graph::new(GraphId::new()))?;
let view = runtime.attach_view(ViewSessionOptions::default())?;
assert_eq!(view.graph_snapshot()?.revision(), 0);
# Ok::<(), Box<dyn std::error::Error>>(())
```

When another domain owns authored edits and history, publish its facts without constructing a
second writable runtime:

```rust
use std::sync::Arc;
use jellyflow_core::{Graph, GraphId};
use jellyflow_runtime::graph::{
    ExternalGraphDocument, ExternalGraphFacts, GraphRuntimePolicy,
};
use jellyflow_runtime::schema::NodeCatalog;
use jellyflow_runtime::view::ViewSessionOptions;

let graph = Arc::new(Graph::new(GraphId::new()));
let facts = ExternalGraphFacts::new(graph, [], [], [])?;
let source = ExternalGraphDocument::new(
    NodeCatalog::new(),
    GraphRuntimePolicy::default(),
    facts,
)?;
let first = source.attach_view(ViewSessionOptions::default())?;
let second = source.attach_view(ViewSessionOptions::default())?;
assert!(first.graph_snapshot()?.ptr_eq(&second.graph_snapshot()?));
# Ok::<(), Box<dyn std::error::Error>>(())
```

Nonempty graphs need complete, nonzero incarnation observations for nodes, ports and edges.
Publish with the exact previous version after a domain operation; reset on domain replacement
to retire all native keys. External Views accept local state and layout feedback, while authored
mutations return `ExternalMutationRequired`. The
[adapter guide](../../docs/guides/native-adapter-authoring.md#external-document-facts) records
publication and feedback ownership. Renderer-neutral interactions use
[`bind_external_submission`](../../docs/guides/native-adapter-authoring.md#external-interaction-requests)
to capture typed requests, original domain basis and exact asynchronous completion without a
second writer or history. Existing native adapters still need external journal transport.

For a Jellyflow-persisted document, register known kinds and migrators first, then publish only
the canonical result:

```rust
use jellyflow_runtime::graph::GraphRuntime;
use jellyflow_runtime::io::GraphFile;
use jellyflow_runtime::schema::NodeCatalog;

let catalog = NodeCatalog::new(); // Register application kinds and migrators here.
let document = GraphFile::load_canonical_json("workflow.jellyflow.json", &catalog)?;
let runtime = GraphRuntime::from_canonical(document)?;

let replacement =
    GraphFile::load_canonical_json("next-workflow.jellyflow.json", runtime.catalog())?;
runtime.replace_document(replacement)?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

The persisted-file API does not expose a raw graph load or `Deserialize` path. This keeps exact
file-version dispatch, storage validation, and atomic known-kind migration ahead of runtime
publication. `GraphRuntime::replace_document` accepts only a `CanonicalGraph` produced by the same
catalog provenance. On success it advances the graph revision and document epoch, clears history,
retires every prior node lifetime, and fans out one document reset. Finalize registration before
runtime publication and use `runtime.catalog()` for later loads; an independently rebuilt or
subsequently modified catalog is rejected without side effects.

`GraphFile::save_json` writes the current V2 envelope and applies the default `PersistenceLimits`
before atomically replacing the target. Released Jellyflow 0.3 V1 graph documents are intentionally
incompatible and return `GraphFileError::UnsupportedEnvelopeVersion` before payload decoding; the
runtime rejects V1 instead of discarding removed focusability fields. Applications with
custom persistence budgets should pass the same limits to `save_json_with_limits` and
`load_canonical_json_with_limits`. `ViewSessionSeedFile` decode and load operations accept only the
current versioned seed format and return a sanitized `ViewSessionSeed`.

Graph writes use `GraphCommand` and the opaque `GraphVersion` issued by the planning snapshot. A
stale command is rejected with the current owned snapshot and affected footprint; the runtime never
silently merges application intent.
Topology edits replace the complete ordered real-port set atomically and apply their declared
incident-edge policy in the same history boundary.

## Connection and layout facts

Adapters should query `ViewSession::port_connection_facts` and
`ViewSession::create_from_wire_candidates` for candidate filtering, then submit `GraphCommand`
connection or reconnect edits. Direction, type compatibility, capacity, replacement, cycle policy,
and rejection reasons remain runtime-owned.

Layout feedback must include the node root and every real port admitted by the frame. The runtime
validates each node independently and publishes accepted bounds and port hit geometry under one
view layout revision. Missing, foreign, duplicate, non-finite, stale, or replayed feedback has no
partial side effect.

## Boundary guarantees

The crate has no dependency on Open GPUI, egui, windowing, focus, IME, GPU, or platform APIs. A
native adapter owns its framework component tree, input arbitration, accessibility, measurement
implementation, and application services. Jellyflow only supplies graph semantics, stable IDs,
version-checked commands, and geometry facts.

## Native adapter verification

The runtime owns interaction phases, command settlement, graph mutation semantics, selection, and
published geometry. Native adapters should test only the framework boundary they add: real event
mapping, focus and capture ownership, frame feedback, command admission, and lifecycle cleanup.
They should not reproduce the runtime state machine through a shared scenario DSL.

Use one focused native test for each distinct gesture shape, one representative test for
pre-admission `NotDispatched` and post-admission `OutcomeUnknown`, and adapter-local tests for
capture loss, retirement, and close. Completion classification and mutation outcome matrices remain
runtime tests because they do not vary by UI framework.

Run the runtime-owned semantic tests with:

```sh
cargo nextest run -p jellyflow-runtime --cargo-quiet
```
