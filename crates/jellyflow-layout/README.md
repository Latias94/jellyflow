# Jellyflow Layout

Optional headless layout adapters for Jellyflow graphs.

The crate keeps layout engines outside `jellyflow-core` and returns immutable `LayoutResult`
values. Applying those results belongs to a revision-aware runtime or host.

## Engine Boundary

`jellyflow-layout` exposes a small engine protocol:

- `PreparedLayoutInput` is the registry-owned, validated projection shared by every engine.
- `LayoutEngine` consumes that projection and returns only center placements plus optional routes.
- `LayoutEngineDescriptor` registers an engine together with its stable id and discovery metadata.
- `LayoutEngineRegistry` owns preparation, dispatch, and the single result finalizer.
- `LayoutEngineRequest` selects one engine and carries a `LayoutRequest`.
- `LayoutContext` carries resolved canonical node sizes and pinning for one layout run.
- `LayoutResult` is the finalized immutable output: node positions, edge routes, and bounds.
- `LayoutFamilyMetadata` and `LayoutEngineMetadata` expose discovery-only family/capability data
  without changing the stable engine-id dispatch contract.

The built-in `dugong` engine is registered under `DUGONG_LAYOUT_ENGINE_ID` (`"dugong"`).
The built-in tidy tree engine is registered under `TIDY_TREE_LAYOUT_ENGINE_ID`
(`"tidy_tree"`).
The built-in radial mind-map engine is registered under `MIND_MAP_RADIAL_LAYOUT_ENGINE_ID`
(`"mind_map_radial"`).
The built-in freeform mind-map engine is registered under `MIND_MAP_FREEFORM_LAYOUT_ENGINE_ID`
(`"mind_map_freeform"`).
It currently keeps the input canvas feel and only resolves overlaps while preserving pinned nodes.
Hosts select built-in or custom engines through `LayoutEngine` and `LayoutEngineRegistry`.
The built-in `dugong` and tidy tree engines are grouped under the `layered_dag` family, while the
radial and freeform mind-map engines are grouped under the `mind_map` family.

## Presets

For common editor flows, start with `LayoutPresetBuilder`. Presets only choose an engine and
options; they still produce ordinary `LayoutEngineRequest` values, so hosts can pass them through
the registry/runtime path or customize them before execution.

```rust
use jellyflow_layout::{LayoutDirection, LayoutPresetBuilder};

let workflow = LayoutPresetBuilder::workflow()
    .with_direction(LayoutDirection::LeftToRight)
    .build();
let tree = LayoutPresetBuilder::tree().build();
let mind_map = LayoutPresetBuilder::mind_map().build();

assert_eq!(workflow.engine.as_str(), "dugong");
assert_eq!(tree.engine.as_str(), "tidy_tree");
assert_eq!(mind_map.engine.as_str(), "mind_map_radial");
```

```rust
use jellyflow_core::Graph;
use jellyflow_layout::{
    LayoutContext, LayoutPresetBuilder, LayoutResult, builtin_layout_engine_registry,
};

fn plan_builtin_layout(graph: &Graph) -> Result<LayoutResult, jellyflow_layout::LayoutError> {
    let registry = builtin_layout_engine_registry();
    let request = LayoutPresetBuilder::workflow().build();
    let context = LayoutContext::new();

    registry.layout(graph, &request, &context)
}
```

Applications using `jellyflow-runtime` map `result.nodes` to
`NodeGeometryEdit::new(position.node).with_position(position.pos)`, then build one
`GraphCommand::set_node_geometry` with the opaque graph version from the snapshot used to plan the
layout. `LayoutEngineRegistry` rejects duplicate, out-of-scope, non-finite, and unrepresentable
custom-engine geometry before it returns a result. This keeps every layout write on the same
explicit command path as other document mutations without coupling the runtime to a layout engine.

Custom engines do not receive an editable graph or construct `LayoutResult` directly. The registry
resolves scope, hidden nodes, size precedence, origins, pinning, and edge endpoints once, then asks
the engine for the smallest useful output:

```rust
use jellyflow_core::CanvasPoint;
use jellyflow_layout::{
    LayoutEngine, LayoutEngineDescriptor, LayoutEngineId, LayoutEngineMetadata, LayoutError,
    LayoutFamilyMetadata, LayoutNodePlacement, LayoutPlacements, PreparedLayoutInput,
};

struct PreserveCurrentCenters;

impl LayoutEngine for PreserveCurrentCenters {
    fn place(&self, input: &PreparedLayoutInput<'_>) -> Result<LayoutPlacements, LayoutError> {
        Ok(LayoutPlacements::preserve_canvas_coordinates(
            input.nodes().map(|node| LayoutNodePlacement {
                node: node.id(),
                center: node.current_center(),
            }),
        ))
    }
}

fn custom_descriptor() -> LayoutEngineDescriptor {
    let family = LayoutFamilyMetadata::new("custom", "Custom");
    let engine = LayoutEngineId::new("custom.preserve");
    let metadata = LayoutEngineMetadata::new(engine, family.id.clone(), "Preserve centers");

    LayoutEngineDescriptor::new(family, metadata, PreserveCurrentCenters)
}
```

This boundary keeps product-specific algorithms extensible without creating a portable layout DSL
or allowing engines to duplicate graph validation and coordinate-frame finalization.

## View-Local Sizes And Authored Layout

Node-size precedence is `LayoutContext::node_sizes`, authored `Node::size`,
`LayoutRequest::measured_node_sizes`, then the request's default size. Use
`LayoutContext::with_node_sizes` to project accepted canonical sizes from the View that initiated
the layout. These are sizes at zoom=1 after the host has resolved its sizing policy, not raw
measurement samples, zoomed wrapper bounds, or pending layout candidates. A document-authoritative
policy still supplies its authored size; content policies can supply a different accepted size
without modifying the graph.

The context is an input to one run. It does not own a second graph or retain a size cache, and the
layout engine remains independent of Runtime and native adapters. Applying an explicit Auto Layout
action changes only the returned positions through one ordinary authored geometry command. Do not
copy `LayoutNodePosition::size` into that command. The initiating View determines the dimensions
used to arrange shared authored positions; other Views retain their own measured sizes. Different
View presentations are not guaranteed to fit the same arrangement without overlap.

Capture the graph version and accepted View geometry when preparing a layout action. A host that
defers execution must revalidate both observations before applying a result: unchanged graph
version alone does not mean that View-local dimensions are unchanged. Explicit user resize remains
an authored size command with ordinary persistence and Undo/Redo.

### Context API And Serialization Migration

`LayoutContext::measured_node_sizes` and `LayoutContext::with_measured_node_sizes` are replaced by
`node_sizes` and `with_node_sizes`; there is no compatibility map or builder. The context now
deserializes with `deny_unknown_fields`. Serialized contexts containing `measured_node_sizes`,
including an empty old field, are rejected instead of silently losing their dimensions. Callers
must resolve those measurements under the originating View's policy and explicitly construct a
new context. `LayoutRequest::measured_node_sizes` and its preset builder remain raw fallback hints.

This public Rust and serialized Context change does not change Graph V2 or View seed formats.
Previously persisted `Node::size` values are preserved verbatim: their fields do not distinguish
explicit resize from historical automatic measurement, so no inferred clearing or migration is
performed. Canonical View dimensions are reconstructed after reopening.

`tests/view_layout_workflow.rs` exercises the public headless workflow through two Runtime Views:
complete canonical layouts, an actual registered layout, one positions-only command, Undo/Redo,
canonical Save/Reopen, and persisted explicit resize. This is public headless integration evidence,
not an Auto Layout or Save/Reopen UI in `examples/canvas-jellyflow`.
