# Jellyflow Architecture

Jellyflow is a renderer-agnostic Rust node-graph and spatial-knowledge canvas engine designed to power both **structured dataflow editors** (Shader Graph, workflow builders) and **split-pane reading, annotation & mindmap canvases** across native and WebAssembly UI frameworks (`gpui-kit`, `egui`, `iced`, web).

## Subsystem Boundaries

```text
+-----------------------------------------------------------------------------+
|  jellyflow  (Pure Rust, #![forbid(unsafe_code)], Native + WASM, 0 UI deps)  |
|  - Document & Store (`src/store/`): Graph<N,E,P>, GraphSource, GraphStore,  |
|    atomic GraphTransaction, splice/dissolve, delta Undo/Redo, GraphChange   |
|  - Tri-Axis Topology: Ordered Branch Tree + Container Subflows + Edges      |
|  - View & Queries (`src/view/`): CanvasView (InternalNode table, fold/hoist |
|    projection, proxy edge routing, OutlineProjection, traversal queries,    |
|    spatial hash grid, EmphasisMode)                                         |
|  - Routing: Port / NodeSide / Floating anchors, parallel edge offset,       |
|    Bezier / Straight / Orthogonal / SmoothStep / MindmapBranch + waypoints  |
|  - Scene Planning: Two-phase RenderLayoutPlan (multi-tier LOD) ->           |
|    measurement flush -> EdgePaintPlan + MiniMapProjection                   |
|  - Interaction & Motion (`src/interaction/`, `input.rs`, `animation.rs`):   |
|    CanvasInputSession (pointer, wheel, touch on_pan/on_pinch, keyboard),    |
|    DropZoneArbitrator, external drag session, ToolMode (Select/Hand/        |
|    Connect/Lasso/Cut), CanvasEvent stream, ViewportAnimator,                |
|    LayoutAnimator (positions + LayoutSnapshot container size motion),       |
|    and the consolidated CanvasEngine facade (`engine.rs`)                   |
+-------------------------------------+---------------------------------------+
                                      |
          +---------------------------+---------------------------+
          v                                                       v
+---------------------------------------+   +---------------------------------+
|  jellyflow-layout  (Pure Rust, WASM)  |   |  UI Adapters                    |
|  - Native FlexTree (O(N) non-layered  |   |  - `jellyflow-gpui`             |
|    variable-size mindmap, bilateral,  |   |    (`src/canvas/` over gpui-kit)|
|    anchor-stable incremental reflow)  |   |  - `jellyflow-egui`             |
|  - merman-layout-shoal (zero-dep DAG, |   |    (egui 0.38 Native + WASM,    |
|    compound, card-grid, ortho router) |   |     multi-touch, AccessKit)     |
|  - Fitted container changes & custom  |   |  - Or any custom UI host        |
|    GroupPadding; opt-in dugong/manatee|   |    consuming plans & events     |
+---------------------------------------+   +---------------------------------+
```

## Module Layout

- `crates/jellyflow/src/store/` — `Graph`, `GraphSource`, `GraphStore`, `GraphTransaction`, undo/redo, clipboard, serialization, and controlled-mode `ChangeBatch`.
- `crates/jellyflow/src/view/` — `CanvasView`, incremental `sync_graph` / `sync_delta`, fold/hoist visibility, proxy edges, `OutlineProjection`, and spatial/traversal queries.
- `crates/jellyflow/src/interaction/` — `CanvasController`, drag/snap/resize/bend/connect/selection/keyboard state machines, and `DropZoneArbitrator`.
- `crates/jellyflow/src/engine.rs` — Consolidated `CanvasEngine` facade owning `CanvasView` + `CanvasInputSession` (camera navigation, bookmarks, view-local fold/focus, atomic splice/dissolve/mute/lock, and `LayoutSnapshot` transitions) shared by all UI adapters.
- `crates/jellyflow-gpui/src/canvas/` — Modular GPUI `FlowCanvas` split into state/API, input dispatch, prepaint two-phase measurement, painting, and minimap/overlay chrome.
- `crates/jellyflow-egui/src/` — Immediate-mode `egui 0.38` adapter (`canvas.rs`, `node.rs`, `paint.rs`, `input.rs`, `theme.rs`) with `InteractionSnapshot`-aligned `nodrag_response`, two-finger multi-touch gestures, AccessKit/ARIA widget semantics, and `ExternalDragPayload` drop previews.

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
   - `CanvasInputSession` arbitrates pointer, wheel, direct touch `on_pan` / `on_pinch`, keyboard commands (including `F` branch toggle with spawn animation), tool modes (`Select | Hand | Connect | Lasso | Cut`), and external drag-in sessions (e.g., dragging PDF excerpts or palette chips onto cards, frames, or wires).
   - Every dispatch returns `SessionEffects` carrying `GraphChange` batches, structured `CanvasEvent`s tagged with `ChangeOrigin::{User, Programmatic}`, live `DropPreview`, `CursorHint`, capture effects, and `needs_tick` / `needs_redraw`.
   - `ViewportAnimator` and `LayoutAnimator` (covering both node positions and container `LayoutSnapshot` size transitions while protecting canonical measurements during animation) advance strictly from caller-supplied `dt_secs` and stop ticking immediately upon settlement.
5. **Hybrid Layout & Obstacle Routing (ADR-0004)**
   - `jellyflow-layout` provides native O(N) variable-size `FlexTree` mindmap layout with anchor-stable incremental subtree reflow (ignoring `Reference` edges), paired with zero-dependency `merman-layout-shoal` for compound DAGs, swimlanes, card grids, configurable `GroupPadding`, `LayoutResult::into_fitted_geometry_changes`, and `ortho::route_spans` obstacle-avoiding routing.

## Non-Goals

- Rich-text editing, PDF rendering, spaced-repetition scheduling, and ink stroke persistence live in the host application or UI kit (`gpui-kit` supplies `DockArea`, `TextView`, `TextareaState`, `Positioner`, and `ScrollableMask`).
- `jellyflow` never defines a generic cross-framework widget or renderer trait; adapters consume pure data plans and emit events in their native UI idioms.
