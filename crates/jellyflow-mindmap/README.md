# jellyflow-mindmap

Headless, synchronous editing for ordered forests in [Jellyflow](https://github.com/Latias94/jellyflow).
The default build enables no optional layout backends. The optional `shoal` feature forwards to
`jellyflow-layout/shoal`. Both the editor and its view queries work without a window or a clock.

## Atomic commands, themes & projected mindmaps

Call `apply_mindmap_command_to_engine` (with a host node factory) or `apply_mindmap_plan_to_engine` to commit edits against any `MindmapCommitTarget`, sync locally via `sync_local_receipt_selecting`, compensate world shift, animate, and return a `MindmapCommitReport` (including `CanvasEffects`) in one step. Use `CanvasProfile::projected_mindmap()` or `projected_outline()` (`LayoutCoordinatePolicy::{ProjectedView, ProjectedNodesOnly}`) when a pane should project branches without persisting freeform `MoveNodes` drags.

Configure spacing density with `MindmapDensity::{Compact, Comfortable, Airy}` and `MindmapPolicy::root_rank_gap`. Apply themes consistently across native panes and headless SVG with `MindmapTheme::{apply_to_profile, to_canvas_palette, to_edge_style_with_index, resolve_fallback_underline}` (`neutral_trunk` applies only to `SharedTrunkPaintItem::is_root_trunk()`, preserving nested branch colors across focus hoisting) and `resolve_node_style_from_view`. For external drops, preview ghost slots with `plan_ghost_slot_with_spec`, plan commits with `try_plan_external_mindmap_drop_with_position` / `ContainerDropPlacement` (only `Ok(None)` permits fallback), and materialize payloads via `PendingNodePlacement::{apply_to_node, into_node}`.

## Fold and reveal

`CanvasProfile::mindmap()` selects fluid motion. Use `toggle_fold_compacted` and `begin_peek_reveal_compacted` to evaluate candidate visibility and geometry without cloning the indexed view or engine. The host keeps one view per window. The core handles vector exits and keyboard focus, and the adapters expose high-contrast palettes and accessible labels.

Headless `engine_bench` results for the integrated canvas. [Full measurements and workload definitions](https://github.com/Latias94/jellyflow/blob/main/docs/adr/0007-v016-motion-perf-readability-remote-sync.md#measured-benchmark-impact)

| Workload | v0.15.0 | v0.16.0 | Speedup |
| --- | ---: | ---: | ---: |
| `plan_reveal` folded (1001n) | 2,927.1 µs | 1.7 µs | 1,722× |
| fold+unfold toggle (1001n) | 2,683.6 µs | 1,569.2 µs | 1.71× |

## Preview and commit

Allocate the ID once, before planning. The host supplies the card kind and payload at commit time.
The pending specification owns its sizing, origin, container and initial measurement hint.

```rust
use jellyflow::{CanvasPoint, CanvasSize, Graph, GraphStore, Node, NodeId};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::{
    MindmapCommand, MindmapPolicy, PendingNodeSpec, apply_mindmap_command, plan_mindmap_command,
};

let mut graph = Graph::<String, (), ()>::new();
let root = graph.add_node(Node::new("topic", CanvasPoint::default(), "Research".into()));
let mut store = GraphStore::new(graph);
let policy = MindmapPolicy::default();
let sizes = LayoutGeometry::default();
let mut scratch = LayoutScratch::default();
let child = NodeId::from_u64(42);
let command = MindmapCommand::InsertChild {
    parent: root,
    new_node: PendingNodeSpec::new(child, CanvasSize::new(180.0, 80.0)),
    side: None,
};
let plan = plan_mindmap_command(&store, &policy, &sizes, &mut scratch, &command)?;
assert_eq!(plan.edit_target, Some(child));
apply_mindmap_command(&mut store, &policy, &sizes, &mut scratch, &command, |_| {
    Node::new("topic", CanvasPoint::default(), "Sources".into())
})?;
assert_eq!(store.graph().nodes[&child].pos, plan.preview_positions[&child]);
assert!(store.undo());
assert!(!store.graph().nodes.contains_key(&child));
# Ok::<(), jellyflow_mindmap::MindmapError>(())
```

Plans describe the source and revisions used for preview. Commit the command against the live store.
A spatial request retains its original revision checks. Use the same policy and canonical sizes for
preview and commit. Once a card is measured, pass `LayoutGeometry::from_view` and issue
`ReflowOnSizeChange` for the changed cards. The policy supplies fallback dimensions. Layout preserves
independent root positions and resolves automatic bilateral placements on the document. Manual
offsets, subtree modes and explicit wing locks participate in the same undo entry as topology.

`MindmapPolicy::layout` and `MindmapSkeleton::layout` each use a single `MindmapLayout` to select
the solver and direction together. Use
`with_layout` to choose a layout and `MindmapPolicy::sync_profile` to synchronize drop orientation.
`ReflowPolicy::KeepRoot` preserves roots by default and honors explicit resize-command anchors.
`KeepEditedNode` pins the focal card for a full solve, and `LocalSlackFirst` first tries eligible
single-card inserts and resizes without disturbing unrelated branches. Explicit tidy commands
always solve in full with roots fixed.

Radial layouts take their gaps from `MindmapPolicy::spacing`. Use `MindmapRadialOptions`
to set the direction, hierarchy source, margin, or container participation.
Set a deterministic work limit with `MindmapPolicy::with_budget(LayoutBudget::steps(n))`.
A full solve after an inapplicable local reflow receives the remaining work allowance.

## Canvas and outline hosts

- Pass `plan_ghost_slot` and `handle_mindmap_drop` through the two callbacks of
  `CanvasEngine::dispatch_with_handlers`. Use separate reusable scratch values for the callbacks.
  Ghost positions cover the destination tree. Probing remains under engine control.
- The merge callback can edit payloads and call `GraphTransaction::merge_node_topology`.
  The external factory supplies a new node for a recognized payload. Returning `None` hands it
  back to the host. Both paths share the drop transaction and receipt contract.
- For local fold/unfold compaction and animated layout/theme/undo transitions with folded branches, use atomic `toggle_fold_compacted` and `sync_and_animate_from_snapshot` with `CompactionOptions` so resting targets solve once without fighting stale springs.
- Save reveal return points with `RevealReturnStack::push(plan.restore, payload)` (use `()` for
  history without an extra payload). Use `pop_reveal_return_compacted` to restore a stop, reflow the restored
  view, and retrieve the payload.
- Use `resolve_mindmap_key` with the active focus scope. For `CancelDragOrClearSelection`, cancel
  the gesture if present, otherwise clear selection. Resolve arrows through `navigate_branch`.
- For continuous collection, keep `CollectorTarget::parent` fixed and advance `after_sibling` only
  after a successful insert. If `next_command` returns `None`, use the host's free inbox.

The deterministic integration scenarios live in `tests/oracle_regressions.rs`. Run them with
`cargo test -p jellyflow-mindmap --test oracle_regressions -- --nocapture` to see drop timing.

Licensed under MIT OR Apache-2.0.
