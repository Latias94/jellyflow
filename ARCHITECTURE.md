# Jellyflow Architecture

Jellyflow is a renderer-agnostic Rust node-graph and spatial-knowledge canvas engine designed to power both **structured dataflow editors** (Shader Graph, workflow builders) and **split-pane reading, annotation & mindmap canvases** across native and WebAssembly UI frameworks (official Zed `gpui`, `gpui-kit`, `egui`, web).

## Subsystem Boundaries

```text
+-------------------------------------------------------------------------------+
|  jellyflow  (Pure Rust, #![forbid(unsafe_code)], Native + WASM, 0 UI deps)    |
|  - Document & Store (`src/store/`): Graph<N,E,P>, GraphSource, GraphStore,    |
|    GraphCommandTarget, atomic GraphTransaction, ApplyOutcome/ChangeReceipt,   |
|    strict SpliceNodeOntoEdge / DissolveNode, delta Undo/Redo, GraphChange     |
|  - Tri-Axis Topology: Ordered Branch Tree + Container Subflows + Edges        |
|  - View & Queries (`src/view/`): CanvasView (InternalNode table, branch &     |
|    container fold projection, proxy edges, view-hidden filter, derived layout |
|    routes, extra content bounds, OutlineProjection, spatial hash grid,        |
|    EmphasisMode, zero-alloc off-screen visibility checks, headless SVG export)|
|  - Routing: Port / NodeSide / Floating anchors (`NodeConnectAnchorMode`),     |
|    parallel edge offset, Bezier / Arc (1:1 BendHandle shaping) / Straight /   |
|    rounded Polyline / Orthogonal / SmoothStep / MindmapBranch / ForkSpine /   |
|    IndentOutline rail, cross-edge label de-overlap & interactive label drag   |
|  - Scene Planning (`src/scene/`): Two-phase MountPlan -> measurement flush    |
|    -> FramePlan + HitPlan (multi-tier LOD, role-aware & proximity connect     |
|    handles, safe-area-clamped side badges, GroupResize, SpacingGuide,         |
|    MiniMapProjection with overlay context)                                    |
|  - Single-Entry Engine (`src/engine/`, `src/interaction/`, `src/profile.rs`): |
|    CanvasEngine, CanvasProfile (spatial_hypertext/mindmap/workflow/shader),   |
|    TextDragPolicy, external editing fence, ToolMode (Select/Hand/Connect/     |
|    Lasso/Cut/Custom), DropZoneArbitrator, ViewportMetrics, Springs            |
+---------------------------------------+---------------------------------------+
                                        |
            +---------------------------+---------------------------+
            v                                                       v
+---------------------------------------+   +-----------------------------------+
|  jellyflow-layout  (Pure Rust, WASM)  |   |  UI Adapters                      |
|  - Unified LayoutRequest &            |   |  - `jellyflow-gpui`               |
|    LayoutGeometry::from_view          |   |    (official Zed gpui 0.3,        |
|  - Native FlexTree (Tree/Radial/      |   |     canonical `src/shared/`)      |
|    IndentOutline/Freeform), Timeline  |   |  - `jellyflow-gpui-kit`           |
|    swimlanes (`TimelineGeometry`),    |   |    (gpui-kit 1.0: official gpui   |
|    Matrix & 2x2 Quadrant              |   |     0.3, SelectableText, Root)    |
|    (`MatrixGeometry`), Shoal compound |   |  - `jellyflow-egui`               |
|    DAG & CardGrid, opt-in Dagre/Force |   |    (egui 0.38 Native + WASM,      |
|  - fit_containers, route_edges,       |   |     multi-touch, IME, AccessKit)  |
|    into_changes, to_derived_edge_     |   |                                   |
|    routes, to_view_positions          |   |                                   |
+-------------------+-------------------+   +-----------------------------------+
                    v
+---------------------------------------+
|  jellyflow-mindmap (Pure Rust, WASM)  |
|  - Forest editing and navigation      |
|  - Preview, commit and fold layout    |
+---------------------------------------+
```

## Module Layout

- `crates/jellyflow/src/store/` — `Graph`, `GraphSource`, `GraphStore`, `GraphCommandTarget`, `GraphTransaction`, `ApplyOutcome` / `ChangeReceipt` / `CommitError`, undo/redo, clipboard, serialization, and revision-stamped `ChangeBatch`.
- `crates/jellyflow/src/view/` — `CanvasView`, incremental `sync_graph` / `sync_delta`, fold/hoist visibility, proxy edges, `OutlineProjection`, live animation overrides, and spatial/traversal/off-screen queries.
- `crates/jellyflow/src/scene/` — `MountPlan`, `FramePlan`, `HitPlan` (unified paint & hit visibility, hover bridges, outside-card connect handles, external side drop badges).
- `crates/jellyflow/src/engine/` & `crates/jellyflow/src/interaction/` — `CanvasEngine` (`dispatch`, `dispatch_with_drop_handler`, `dispatch_with_handlers`, `begin_frame`, `finish_frame`, camera navigation, bookmarks, view-local fold/focus, `EditState`), `CanvasProfile`, `TextDragPolicy`, and gesture state machines.
- `crates/jellyflow-layout/src/` — `LayoutRequest`, `LayoutGeometry`, `LayoutResult::{into_changes, to_derived_edge_routes, to_view_positions}`, `Tree` (`FlexTree`), `Timeline` (`TimelineGeometry`), `Matrix` (`MatrixGeometry` & 2×2 quadrants), `Shoal`, `Dagre`, `Force`, `Radial`, `Freeform`, `Grid`, `fit_containers`, `route_edges`, and selection alignment/distribution.
- `crates/jellyflow-mindmap/src/` — Headless ordered-forest editing with `MindmapCommand`, `MindmapPlan`, ghost slots, atomic fold compaction (`toggle_fold_compacted`, `sync_and_animate_from_snapshot`, `CompactionOptions`), peek reveal compaction, `MindmapTheme` (`resolve_node_style_in_layout`), keyboard navigation and collector targets.
- `crates/jellyflow-gpui/src/` — Official Zed `gpui 0.3` adapter (`backend.rs` + canonical `shared/` canvas modules, `NodeRenderContext::hovered_port`, `BendHandle` shaping with label clearance).
- `crates/jellyflow-gpui-kit/src/` — `gpui-kit 1.0` adapter (`backend.rs`, `kit_ext.rs` for `SelectableText` & `ThemeAppearance`, standalone lockfile, plus mirrored `shared/` verified by `tools/sync_gpui_sources.py --check`).
- `crates/jellyflow-egui/src/` — Immediate-mode `egui 0.38` adapter (`canvas.rs`, `node.rs`, `paint.rs`, `input.rs`, `input/clipboard.rs`, `theme.rs`) with `FlowCanvasState::sync_host_mutations`, `ime_state`, `InteractionSnapshot`-aligned `nodrag_response`, scoped multi-canvas paste/multi-touch ownership, AccessKit/ARIA widget semantics, and `ExternalDragPayload` drop previews.

## Core Data & Ownership Contracts

1. **Single Authoritative Document (`GraphSource` / `GraphCommandTarget` / `GraphStore`)**
   - Uncontrolled apps use `GraphStore<N, E, P>` with atomic `GraphTransaction`, delta undo/redo, coalescing keys, and subgraph clipboard.
   - Controlled apps implement `GraphSource` + `GraphCommandTarget` directly on their typed domain model (SQLite, CRDT, application entity) and return `ApplyOutcome::Applied(ChangeReceipt)` or `ApplyOutcome::Rejected(CommitError)` so rejected or partial edits never silently drift.
2. **Tri-Axis Orthogonal Topology (ADR-0001)**
   - **Branch Hierarchy**: Optional `branch_parent`, explicit `sibling_order`, and `branch_side` (`Auto | Left | Right`) drive mindmap trees, subtree drags, folding, and `OutlineProjection`.
   - **Container Membership**: Optional `container` (nested frames/subflows), `extent`, and `expand_container` govern container dragging, z-ordering, and auto-fit bounds.
   - **Edges**: Node-anchored (`source: NodeId, target: NodeId`) with `EdgeAnchor::{Port, NodeSide, Floating}` and `EdgeKind::{Flow, Structural, Reference}`. Ports remain first-class when needed and zero-cost when absent.
3. **Ephemeral View & Two-Phase Frame Pipeline (ADR-0002)**
   - `CanvasView` stores a consolidated `InternalNode` table, canonical vs. presentation sizing, spatial hash grid, cached routes + flattened hit-test polylines, view-local fold overrides, and `focus_root` hoist scope.
   - **Phase A (`CanvasEngine::begin_frame`)** produces a `MountPlan` selecting visible nodes, assigning `NodeLod::{Full, Compact, Overview}`, and tracking canonical eligibility.
   - **Measurement Flush & Phase B (`CanvasEngine::finish_frame`)** ingests `NodeMeasurement` (`PortMeasurement::{Measured, Empty, Unreported}`), protects canonical bounds during resize previews, animations, and non-`Full` LOD passes, and returns both `FramePlan` and the synchronized `HitPlan` with zero 1-frame lag.
4. **Semantic Interaction, External Drop & Motion (ADR-0003)**
   - `CanvasEngine` arbitrates pointer, wheel, pinch, keyboard, tool modes (`Select | Hand | Connect | Lasso | Cut | Custom`), `TextDragPolicy`, external text-editing fences, role-aware & proximity connect handles, `GroupResize`, `SpacingGuide`, and external drag-in sessions.
   - Each dispatch returns `CanvasEffects` carrying `ApplyOutcome`, structured `CanvasEvent`s tagged with `ChangeOrigin::{User, Programmatic}`, text-selection suppression signals, `CursorHint`, capture/focus effects, and `needs_tick` / `redraw`.
   - `ViewportAnimator` and `LayoutAnimator` advance strictly from caller-supplied `dt_secs`, feed live animation overrides into both paint and hit/cut/drop queries, and stop ticking immediately upon settlement.
5. **Hybrid Layout, 2D Matrices, Obstacle Routing & Derived Corridors (ADR-0004, ADR-0006)**
   - `jellyflow-layout` provides a single `layout(source, &LayoutRequest)` entry point over `FlexTree`, `Timeline`, `Matrix` (comparison matrices & 2×2 quadrants), `Shoal`, `Dagre`, `Radial`, `Freeform`, `Grid`, and `Force`, alongside `fit_containers` (`Tight` / `ExpandOnly`), `route_edges`, `to_derived_edge_routes`, and `to_view_positions`.
   - Solver corridors live in view-owned `DerivedEdgeRoute`s stamped against live endpoint geometry so dragging a card drops stale wall-pinned corridors cleanly back to semantic routing; folded containers (`Node::container_collapsed`) anchor header bars at expanded top-left, proxy cross-container edges, and propagate move deltas atomically to hidden members.
6. **Mindmap Editing and Fluid Geometry (ADR-0005)**
   - `jellyflow-mindmap` shares an edit plan between preview and commit. `dispatch_with_drop_handler` passes a validated `DropRequest` with a revision-stamped batch. `dispatch_with_handlers` also accepts a drag preview callback. Only `DropCommitOutcome::Unhandled` allows fallback.
   - In `StructuralConnectorMode::DerivedFromBranchHierarchy`, the view derives `ViewEdgeId::Structural(child)` from `branch_parent`. Only `ViewEdgeId::Authored(id)` has a stored edge. `ForkSpine` shares paint-only trunks per parent and side while each child leg remains interactive.
   - Geometry progresses from document coordinates (`doc_pos`) through fold and focus compaction (`view_resting_pos`) to animated hit probes (`drop_probe_pos`) and final drag and preview positions (`presented_pos`). Probes exclude ghost-slot shifts. The spring `LayoutAnimator` preserves velocity on retargeting and stops requesting frames at rest.

## Non-Goals

- Rich-text editing, PDF rendering, spaced-repetition scheduling, and ink stroke persistence live in the host application or UI kit (`gpui-kit` supplies `DockArea`, `TextView`, `TextareaState`, `Positioner`, and `ScrollableMask`).
- `jellyflow` never defines a generic cross-framework widget or renderer trait; adapters consume pure data plans and emit events in their native UI idioms.
