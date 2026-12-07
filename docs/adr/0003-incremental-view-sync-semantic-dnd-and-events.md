# ADR-0003: Incremental View Sync, Semantic Drag-and-Drop, Event Stream, and Layout Motion

- **Status**: Accepted
- **Date**: 2026-12-07

## Context & Decision Drivers
- `CanvasView::sync_graph` previously ran a full `O(N log N + E log E)` scan across 11 separate `BTreeMap`s on every revision bump (including 1-character text typing), silently skipped synchronization when switching to a new `GraphStore` starting at `revision = 0`, and degraded to `O(V * E)` on custom `GraphSource` implementations without an adjacency index.
- `CanvasController` lacked drag-over hit testing, semantic drop-zone classification (merge card / attach as child / insert sibling / drop into container), external drag-in sessions (PDF excerpt drag from a `gpui-kit` Dock pane), `hovered_node`, `CursorHint`, double-click detection, lasso selection, and structured events (`SelectionChanged`, `ViewportChanged`, `NodeActivated`).
- Releasing a drag or resize ignored the final `pointer_up` position and overwrote concurrent external updates without revision checking.
- Folding, inserting, or reordering mindmap branches teleported nodes instantaneously without smooth visual continuity.

## Decision Outcome
1. **Consolidated `InternalNode` Table & Epoch-Safe Incremental Sync**:
   - `GraphSource` exposes `source_id(&self) -> GraphId` and granular revisions (`GraphRevisions { topology: u64, geometry: u64, content: u64 }` or equivalent) plus optional incremental `GraphDelta` sync (`sync_delta`).
   - `CanvasView` keys its cache on `(GraphId, topology_rev, geometry_rev)`. Content-only edits (`content_rev` changes) are O(1) no-ops for spatial/routing caches; switching to another document with `rev = 0` always triggers a full rebuild; cold sync collects dirty edges in a single O(V + E) pass without per-node `for_each_node_edge` scans.
   - Replace parallel per-node `BTreeMap`s in `CanvasView` with a single consolidated `InternalNode` map and switch `HierarchicalSpatialIndex` to hash-backed buckets with caller-reused scratch buffers.
2. **Semantic Drop-Zone Arbitration & External Drag Sessions**:
   - `CanvasInputSession` supports both in-canvas node/subtree drags and external drag sessions (`on_external_drag_enter`, `on_external_drag_move`, `on_external_drag_drop`, `on_external_drag_cancel`).
   - During drags, a configurable `DropZoneArbitrator` evaluates spatial candidates and emits live `DropPreview` (`Canvas(pos)`, `InsideContainer(id)`, `AsChild { parent, side }`, `InsertSibling { parent, index, indicator_line }`, `MergeInto(target)`).
   - `on_pointer_up` samples the final release coordinates before committing and stamps emitted `GraphChange` batches with `base_topology_rev` so controlled domains can accept, rebase, or reject cleanly via `ChangeApplyReport`.
3. **Structured Events, Pluggable Tools, Keymap-Agnostic Commands, and Projections**:
   - `SessionEffects` emits `events: Vec<CanvasEvent>` tagged with `ChangeOrigin::{User, Programmatic}` (`SelectionChanged`, `ViewportChanged`, `HoverChanged`, `NodeClicked`, `NodeDoubleClicked`, `EdgeClicked`, `EdgeDoubleClicked`, `CanvasDoubleClicked`, `DropCommitted`, `WireDropped`, `ContextMenuRequested`), plus `cursor: CursorHint`.
   - `InteractionPresentation` tracks `hovered_node`, `drop_preview`, and `lasso_polygon`.
   - Add `ToolMode::{Select, Hand, Connect, Lasso, Passthrough}` and keymap-agnostic semantic commands (including topological mindmap navigation `NavigateParent / FirstChild / PrevSibling / NextSibling`, `ToggleCollapse`, `FocusSubtree`, `ExitFocus`).
   - Add `OutlineProjection` (flat foldable tree rows for synchronized outline sidebars) and graph traversal queries (`ancestors`, `descendants`, `subtree_bounds`, `incomers`, `outgoers`, `connected_edges`, `shortest_path`).
4. **Headless `LayoutAnimator` & `CanvasEngine` Facade**:
   - Add `LayoutAnimator` sharing `CanvasInputSession::on_tick(dt_secs)` to smoothly interpolate visual node positions (respecting `reduce_motion`) without mutating document coordinates or Undo history.
   - Provide an optional headless `CanvasEngine` facade combining `CanvasView` + `CanvasInputSession` + `LayoutAnimator` to eliminate adapter boilerplate while keeping lower-level structs composable.

## Consequences & Trade-offs
- **Gains**: Smooth 120fps typing on 5k-node maps, bi-directional document-reader & outline synchronization without feedback loops, first-class mindmap drag-and-drop & animations, and minimal adapter glue.
- **Costs**: Expanded `SessionEffects` / `CanvasEvent` surface; requires stateful tests covering external drag cancellation, concurrent revision conflicts, and animation settlement.

## Considered Options
- **Epoch + split-revision sync with optional delta feed (Chosen)**: O(1) steady-state typing cost while keeping `GraphSource` effortless to implement for plain structs and external domains.
- **Keep single monotonic `revision: u64` with full rescan**: Rejected because every keystroke inside a note card forces O(N + E) work and breaks 120fps at 2k–5k nodes.
