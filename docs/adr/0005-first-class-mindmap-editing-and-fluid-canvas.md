# ADR-0005: First-Class Mindmap Editing, Single-Source Structural Connectors, and Fluid Spatial Canvas

- **Status**: Accepted
- **Date**: 2026-12-19

## Context & Decision Drivers
- Study and mindmap workflows layered over the generic `DropHook` (`Fn(&S, &CanvasEvent, &mut ChangeBatch)`) forced both native GPUI and immediate-mode `egui` hosts into interior-mutable side channels (`RefCell<PreparedDrop>` / `Cell<Option<StudyDrop>>`), synthetic empty `GraphChange::Delete` sentinels, four full-graph clones per release, and forced `full_resync` rebuilds.
- Bilateral sibling insertion omitted the target `BranchSide` on commit and hardcoded vertical sibling axes, causing cross-wing drops to snap back to their original wing and vertical (`TopDown`/`BottomUp`) drop indicators to invert.
- Persisting `EdgeKind::Structural` rows alongside `Node::branch_parent` created dual sources of truth: deleting or cutting a structural edge left `branch_parent` intact so structural edges regrew on the next sync, while removing persisted structural edges deprived DAG solvers (`Shoal`) of hierarchy unless explicitly projected.
- Multi-root tree reflows packed unrelated trees onto a shared anchor, `BranchSide::Auto` flipped wings whenever an unrelated sibling changed height, and `LayoutRequest` scanned all incident edges (`O(k * E)` on unindexed graphs) even when `TreeMode` under `TreeSource::BranchHierarchy` did not need edge routes.
- View-local folding hid descendants without compacting surrounding whitespace, `LayoutAnimator` reset velocity on retargeting with fixed `ease_out_cubic` timing, and drag previews lacked hysteresis and speculative slot-opening ("Ghost Slot") without probe feedback oscillation.

## Decision Outcome

### 1. Atomic Drop Commit Contract & Indexed Transactions (`jellyflow`)
- **Explicit `DropRequest` & `DropCommitOutcome`**:
  - `CanvasEngine::dispatch_with_drop_handler` passes a validated `DropRequest` (carrying `preview`, `drag_roots`, `dragging_nodes`, `drag_delta`, `raw_delta`, `external_payload_id`, and `default_batch` stamped with `(source_id, expected_topology_rev, expected_geometry_rev)` for both internal and external spatial drops) to a commit handler returning `DropCommitOutcome::{Unhandled, Committed { receipt, semantic_completed }, Noop, Rejected(CommitError)}`.
  - `ChangeReceipt` carries `base_revisions: Option<GraphRevisions>`. `CanvasEngine::sync_receipt` verifies `(document, base_revisions, revisions)` continuity against the view's last sync stamp and automatically forces a full resync whenever continuity cannot be proven.
  - `CanvasEvent::DropCommitted` is emitted strictly when `semantic_completed` is true; adapters emit fallback `ExternalDrop` events strictly when an external drop returns `Unhandled`, guaranteeing a single commit path.
- **Indexed `GraphTransaction` & Lossless Merge Primitive**:
  - `GraphSource` exposes `index_capabilities(&self) -> GraphIndexCapabilities { node_edges, branch_children, container_children }` (defaulting to all `false`; `true` on `GraphStore` and `TransactionSource`).
  - `GraphStore::try_transaction<R, E>` and `try_transaction_receipt<E>` support generic host errors (such as layout failures) with full rollback on `Err`, expose an uncacheable (`revisions() == None`) indexed read view `tx.as_source()`, expose public policy-validated `tx.apply_changes`, and compute net `(doc_changed, revisions, GraphDelta)` (including `ports_changed`) from the flattened operation log before wrapping `UndoOp::Batch`.
  - `GraphTransaction::merge_node_topology` transfers ports, promotes branch children, retargets non-structural edges preserving `EdgeId`/metadata/waypoints with configurable self-loop policy, and removes the consumed node in one reversible transaction.
- **Single-Undo Document Metadata on `Node`**:
  - `Node` / `NodeFacts` carry optional `#[serde(default)]` structural fields: `branch_offset: CanvasPoint`, `branch_layout: Option<BranchLayoutMode>`, and `branch_side_locked: bool`, mutated through undoable `GraphChange` variants and preserved across clipboard operations. This keeps all persistent topology and placement intent inside one authoritative Undo history.

### 2. Typed `ViewEdgeId` & Single-Source Derived Structural Connectors (`jellyflow`)
- `ViewEdgeId::{Authored(EdgeId), Structural(NodeId)}` separates persisted edges from branch-derived connectors at the type level, eliminating UUID collisions across caches, spatial indexes, selection, hit testing, and events.
- `StructuralConnectorMode::{ExplicitEdges, DerivedFromBranchHierarchy { route }}` (deriving `Debug, Clone, Copy, PartialEq, Serialize, Deserialize`) enables single-source branch rendering without persisted `EdgeKind::Structural` rows:
  - `Selection::structural_branches: BTreeSet<NodeId>` and `HitTarget::StructuralBranch(NodeId)` track interactive branch connectors independently of `EdgeId`.
  - Deleting or slicing a structural connector emits `GraphChange::ReparentBranch { node: child, parent: None, .. }` (with deterministic root ordering and deduplication against simultaneously deleted nodes) and reports `CanvasEvent::BranchesDetached`.
  - Reconnecting a structural connector is parent-end-only and uses branch ancestry cycle checks, emitting `ReparentBranch` instead of generic `Reconnect`.
  - `EdgePaintItem` and adapter `EdgeStyleTarget` carry explicit `source`, `target`, `view_edge`, `branch_depth`, and `root_branch` metadata so style resolvers never require `source.edge(id)` for derived connectors.
- `EdgeRoute::ForkSpine { spine_offset, border_radius }` renders orthogonal shared-spine mindmap trunks, emitting each `(parent, wing)` trunk once as a non-interactive paint item while keeping per-child branches individually selectable and sliceable.

### 3. Orientation-Aware Drop Zones, Hysteresis, Four-Tier View Geometry & Spring Physics (`jellyflow`)
- `DropPolicy` supports `BranchOrientation`, screen-space `hysteresis_px` held per active gesture (validated on every move/tick/zoom/release against live targets and occlusion), and opt-in `DropIntent::DetachBranch`.
- `DropIntent::InsertSibling` carries `side: Option<BranchSide>`. Under `Bilateral`, visible siblings are partitioned by wing before neighbor probing and mapped deterministically back into the parent's unified `sibling_order` without reordering opposite-wing or hidden nodes; non-root wing nodes expose child drop targets only on their outward growth side; `TopDown`/`BottomUp` rotate sibling bands and insertion indicators to the horizontal axis.
- `CanvasView` maintains four explicit coordinate tiers:
  1. **Document (`doc_pos`)**: Authoritative `Node::pos`.
  2. **View Resting (`view_resting_pos`)**: Per-root `view_layout_overrides` (used for view-local fold/focus compaction). Resting `Full` LOD cards remain eligible for canonical size and port measurements and serve as drag grab origins without leaking view compaction into document coordinates.
  3. **Drop Probe (`drop_probe_pos`)**: `view_resting_pos` plus non-preview `LayoutAnimator` motion, explicitly excluding `AnimationSource::DragPreview` (Ghost Slot) shifts so live slot opening never oscillates under a stationary pointer.
  4. **Presented (`presented_pos`)**: Active drag delta, `drag_preview_overrides`, and all `LayoutAnimator` motion.
- `LayoutAnimator` integrates positions and sizes with `f64` analytical spring physics (`LayoutMotionCurve::Spring`), preserving velocity across retargets, clamping size springs to strictly non-overshooting critically/over-damped curves (`damping_ratio >= 1.0`, positive floor), and settling cleanly to zero idle ticks on both position and velocity tolerances.
- `CanvasView::sync_delta` and fold/focus updates maintain raw-endpoint incidence (`node_document_edges`) and incremental subtree visibility updates with differential parity verified against full resyncs.

### 4. Multi-Root, Mixed-Mode, Zero-Waste Layout (`jellyflow-layout`)
- Separate topology edge ingestion from output route generation via `LayoutRequest::with_edge_routes(bool)`: `Tree`/`Radial` under `TreeSource::BranchHierarchy` skip all edge reads when routes are disabled, while DAG/Force/`BranchWithFlowFallback` solvers always ingest required topology edges.
- `projection.rs` dispatches strictly on `GraphSource::index_capabilities()`: indexed `branch_children` uses cycle-safe BFS in `expand_scope`; unindexed `node_edges` performs a single `O(E)` edge scan instead of `O(k * E)`.
- `TreeOptions` adds `TreeForestPolicy::{PackComponents, PreserveRootPositions}` and `BilateralBalancePolicy::{KeepExistingSide, RebalanceUnlocked, RebalanceAll}`. `Tree` permits pinning branch roots and resolves per-component translation with explicit precedence (conflicting pinned root + distinct descendant `anchor_node` returns `LayoutError::InvalidOptions`).
- `FlexTree` supports `NodeFacts::branch_offset` propagation, bottom-up single-pass `O(N)` mixed per-subtree `BranchLayoutMode` contour composition, and `LayoutResult::resolved_sides`. `ShoalOptions::include_branch_hierarchy` projects `branch_parent` links when persisted structural edges are absent. `LayoutGeometry::sizes_from_view(view)` provides canonical sizes without importing window-local fold visibility into document transactions.

### 5. Dedicated Headless Mindmap Editor Crate (`jellyflow-mindmap`)
- New workspace crate `jellyflow-mindmap` (`#![forbid(unsafe_code)]`, WASM-safe, zero UI deps, `jellyflow-layout` with `default-features = false`, MIT OR Apache-2.0) owns ordered-forest editing:
  - Pure, owned, replayable `MindmapCommand` (with `PendingNodeSpec` for new-node creation) and `MindmapPlan` shared identically by preview and atomic commit.
  - Standalone pure queries: `plan_ghost_slot`, `compact_view_for_fold`, direction/wing-aware `navigate_branch`, validated `CollectorTarget`, and three-focus (`CanvasNode` / `OutlineRow` / `InlineTextEdit`) key intent resolution honoring IME composition.
  - Both `examples/study-canvas` and `examples/egui-studio` consume `jellyflow-mindmap`, verified by a shared deterministic scenario trace proving topology, order, wing, undo, rejection, and view-state parity.

### 6. Wave 6 branch geometry and summaries

`BranchConnectorStyle` inherits route and `BranchAttachment` independently. A child can reset attachment to `SideCenter`. Floating anchors use independent curves. Bottom underlines extend the painted curve across the measured card while hit testing and cutting use only the incoming leg.

`BranchSummary` owns a nonempty contiguous range of ordinary siblings on one wing. Its parent participates in cycle checks, folding and focus. A node has at most one hierarchy parent. Indexed pruning records reversible edits and releases an empty summary as a root with its descendants intact.

FlexTree groups overlapping ranges for bilateral assignment, solves summary subtrees bottom-up and reserves their full sibling-axis contours before separating neighboring blocks. Overlapping ranges occupy deterministic outward lanes separated by `summary_gap`.

## Consequences & Trade-offs
- **Gains**: Eliminates split-brain Undo, dual structural-edge drift, cross-wing snap-back, unrelated-tree drift, `Auto` wing flips, Ghost Slot oscillation, and `O(k * E)` scoped layout scans while keeping generic port-based Shader/Workflow graphs intact and zero-cost.
- **Costs**: Expands core `NodeFacts`, `Selection`, `HitTarget`, and `EdgeStyleTarget` seams (`#[non_exhaustive]`); adds one workspace crate (`jellyflow-mindmap`) requiring boundary, WASM, lockfile, and release-pipeline coverage.

## Considered Options
- **Typed `ViewEdgeId` + document-owned branch metadata + `jellyflow-mindmap` (Chosen)**: Guarantees collision-free structural connectors, single authoritative Undo, and shared semantics across GPUI and egui without bloating generic flow graphs.
- **Reserve UUID tag bits for derived `EdgeId`s**: Rejected because `EdgeId::from_u128` accepts arbitrary imported UUIDs and collides in shared caches and selections.
- **Store `manual_offsets` and `subtree_modes` in an external `MindmapConfig`**: Rejected because document `undo()`/`redo()` and clipboard operations drift out of sync with external config tables.
- **Add `for_each_edge_incidence` double-visit method to `GraphSource`**: Rejected in favor of granular `GraphIndexCapabilities` plus skipping unused edge scans on `BranchHierarchy` trees.
