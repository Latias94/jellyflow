# Jellyflow Architecture

Jellyflow is a renderer-agnostic Rust node-graph and spatial-knowledge canvas engine designed to power both **structured dataflow editors** (Shader Graph, workflow builders) and **split-pane reading, annotation & mindmap canvases** across native and WebAssembly UI frameworks (`gpui-kit`, `egui`, `iced`, web).

## Subsystem Boundaries

```text
+-----------------------------------------------------------------------------+
|  jellyflow  (Pure Rust, #![forbid(unsafe_code)], Native + WASM, 0 UI deps)  |
|  - Document & Store: Graph<N,E,P>, GraphSource, GraphStore, GraphChange     |
|  - Tri-Axis Topology: Ordered Branch Tree + Container Subflows + Edges      |
|  - View & Queries: CanvasView (InternalNode table, fold/hoist projection,   |
|    proxy edge routing, OutlineProjection, traversal queries, spatial grid)  |
|  - Routing: Port / NodeSide / Floating anchors, parallel edge offset,       |
|    Bezier / Straight / Orthogonal / SmoothStep / MindmapBranch + waypoints  |
|  - Scene Planning: Two-phase RenderLayoutPlan (multi-tier LOD) ->           |
|    measurement flush -> EdgePaintPlan + MiniMapProjection                   |
|  - Interaction & Motion: CanvasInputSession, DropZoneArbitrator, external   |
|    drag session, ToolMode (Select/Hand/Connect/Lasso), CanvasEvent stream,  |
|    ViewportAnimator, LayoutAnimator, CanvasEngine facade                    |
+-------------------------------------+---------------------------------------+
                                      |
          +---------------------------+---------------------------+
          v                                                       v
+---------------------------------------+   +---------------------------------+
|  jellyflow-layout  (Pure Rust, WASM)  |   |  UI Adapters (e.g. jellyflow-   |
|  - Native FlexTree (O(N) non-layered  |   |  gpui over gpui-kit/gpui-base,  |
|    variable-size mindmap, bilateral,  |   |  egui, iced, web)               |
|    anchor-stable incremental reflow)  |   |  - Owns widget tree & styling   |
|  - merman-layout-shoal (zero-dep DAG, |   |  - Semantic LOD & virtualization|
|    compound, card-grid, ortho router) |   |  - Feeds native input & bounds  |
|  - Opt-in features: dugong, manatee   |   |  - Consumes plans & events      |
+---------------------------------------+   +---------------------------------+
```

## Core Data & Ownership Contracts

1. **Single Authoritative Document (`GraphSource` / `GraphStore`)**
   - Uncontrolled apps use `GraphStore<N, E, P>` with atomic `GraphTransaction`, delta undo/redo, coalescing keys, and subgraph clipboard.
   - Controlled apps implement `GraphSource` directly on their typed domain model (SQLite, CRDT, application entity) and apply synchronous `GraphChange` batches emitted by interaction, returning a `ChangeApplyReport` so rejected or partial edits never silently drift.
2. **Tri-Axis Orthogonal Topology (ADR-0001)**
   - **Branch Hierarchy**: Optional `branch_parent`, explicit `sibling_order`, and `branch_side` (`Auto | Left | Right`) drive mindmap trees, subtree drags, folding, and `OutlineProjection`.
   - **Container Membership**: Optional `container` (nested frames/subflows), `extent`, and `expand_container` govern container dragging, z-ordering, and auto-fit bounds.
   - **Edges**: Node-anchored (`source: NodeId, target: NodeId`) with `EdgeAnchor::{Port, NodeSide, Floating}` and `EdgeKind::{Flow, Structural, Reference}`. Ports remain first-class when needed and zero-cost when absent.
3. **Ephemeral View & Two-Phase Frame Pipeline (ADR-0002)**
   - `CanvasView` stores a consolidated `InternalNode` table, canonical vs. presentation sizing, spatial hash grid, cached routes + flattened hit-test polylines, view-local fold overrides, and `focus_root` hoist scope.
   - **Phase A (`build_render_layout_plan`)** selects visible nodes, assigns `NodeLod::{Full, Compact, Overview}`, and computes screen-space chrome.
   - **Measurement Flush (`set_node_geometry`)** records canonical `Full` layout bounds (respecting `NodeSizing` per-axis `Auto | Fixed | Range`) without letting resize previews or `Compact`/`Overview` cards corrupt canonical measurements.
   - **Phase B (`build_edge_paint_plan`)** resolves resting, elevated, and proxied edges from post-flush geometry with zero 1-frame lag and zero path clones for stationary edges.
4. **Semantic Interaction, External Drop & Motion (ADR-0003)**
   - `CanvasInputSession` arbitrates pointer, wheel, pinch, keyboard commands, tool modes (`Select | Hand | Connect | Lasso`), and external drag-in sessions (e.g., dragging PDF excerpts from a reader pane onto a mindmap card).
   - Every dispatch returns `SessionEffects` carrying `GraphChange` batches, structured `CanvasEvent`s tagged with `ChangeOrigin::{User, Programmatic}`, live `DropPreview`, `CursorHint`, capture effects, and `needs_tick` / `needs_redraw`.
   - `ViewportAnimator` and `LayoutAnimator` advance strictly from caller-supplied `dt_secs` and stop ticking immediately upon settlement.
5. **Hybrid Layout & Obstacle Routing (ADR-0004)**
   - `jellyflow-layout` provides native O(N) variable-size `FlexTree` mindmap layout with anchor-stable incremental subtree reflow (ignoring `Reference` edges), paired with zero-dependency `merman-layout-shoal` for compound DAGs, swimlanes, card grids, and `ortho::route_spans` obstacle-avoiding routing.

## Non-Goals

- Rich-text editing, PDF rendering, spaced-repetition scheduling, and ink stroke persistence live in the host application or UI kit (`gpui-kit` supplies `DockArea`, `TextView`, `TextareaState`, `Positioner`, and `ScrollableMask`).
- `jellyflow` never defines a generic cross-framework widget or renderer trait; adapters consume pure data plans and emit events in their native UI idioms.
