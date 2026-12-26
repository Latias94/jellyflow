# Jellyflow Architecture

Jellyflow is a renderer-agnostic Rust node-graph and spatial-knowledge canvas engine designed to power both **structured dataflow editors** (Shader Graph, workflow builders) and **split-pane reading, annotation & mindmap canvases** across native and WebAssembly UI frameworks (official `gpui`, `gpui-kit`, `egui`, web).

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
|    routes, extra content bounds, OutlineRow, spatial hash grid,               |
|    EmphasisMode, zero-alloc off-screen visibility checks)                     |
|  - Routing: resolve anchors and shared stems, then fan out authored and       |
|    derived `ViewEdgeId` peers. Keep child legs interactive and paint          |
|    `ForkSpine`, `OrganicTrunk` and outline rails once per group.              |
|  - Scene: `begin_frame_into` -> native measurement -> `finish_frame_into`     |
|    -> measure labels and headers -> place overlays -> publish `FrameHits`     |
|  - Shared paint and stroke: `SemanticPalette` -> `CanvasPalette`,             |
|    `EdgeStyleTarget` -> resolved ink, junctions, markers and crossings        |
|    -> native GPUI / egui paint or headless SVG export                         |
|  - Single-Entry Engine (`src/engine/`, `src/interaction/`, `src/profile.rs`): |
|    `CanvasEngine` (`CanvasWake`, read-only `tick`, `CanvasEffects::merge`,    |
|    `KeymapOverrides`, `ProjectedView`, `DropIntent::CustomRegion`,            |
|    `WireDropPlan`, `ImeState`, `ClipboardOwnershipTracker`, `pressure`),      |
|    `CanvasProfile` (including projected mindmap and outline presets)          |
+---------------------------------------+---------------------------------------+
                                        |
            +---------------------------+---------------------------+
            v                                                       v
+---------------------------------------+   +-----------------------------------+
|  jellyflow-layout  (Pure Rust, WASM)  |   |  UI Adapters                      |
|  - Unified LayoutRequest &            |   |  - `jellyflow-gpui`               |
|    LayoutGeometry::from_view          |   |    (official gpui 0.3,            |
|  - Native flextree (Tree/Radial/      |   |     canonical `src/shared/`)      |
|    IndentOutline/Freeform), Timeline  |   |  - `jellyflow-gpui-kit`           |
|    swimlanes (`TimelineGeometry`),    |   |    (gpui-kit 1.1: official gpui   |
|    Matrix & 2x2 Quadrant              |   |     0.3, SelectableText, Root)    |
|    (`MatrixGeometry`), Shoal compound |   |  - `jellyflow-egui`               |
|    DAG & Grid, optional Dagre/Force   |   |    (egui 0.38 Native + WASM,      |
|  - fit_containers, route_edges,       |   |     multi-touch, IME, AccessKit)  |
|    into_changes, to_view_positions    |   |  - Native CanvasTheme and labels  |
|    to_derived_edge_routes             |   |    over shared stroke geometry    |
+-------------------+-------------------+   +-----------------------------------+
                    v
+---------------------------------------+
|  jellyflow-mindmap (Pure Rust, WASM)  |
|  - Forest editing and navigation      |
|  - Density, reflow and theme mapping  |
+---------------------------------------+
```

## Module Layout

- `crates/jellyflow/src/store/` — `Graph`, `GraphSource`, `GraphStore` (`undo_len`, `redo_len`, `history_epoch`), `DocumentStamp`, `GraphCommandTarget`, `GraphTransaction`, `ApplyOutcome` / `ChangeReceipt` / `CommitError`, undo/redo, clipboard (`paste_subgraph_at`, `PastePlacement`), `resolve_splice_ports` / `commit_splice_drop`, serialization, and revision-stamped `ChangeBatch`.
- `crates/jellyflow/src/view/` — `CanvasView`, incremental `sync_graph` / `sync_delta`, fold/hoist visibility, proxy edges, `OutlineRow`, `EmphasisMode` and `NodeEmphasis` (`Primary`/`Highlighted`), `ViewState` (including container folds & view-hidden filters), live animation overrides, and spatial/traversal/off-screen queries.
- `crates/jellyflow/src/routing/` and `src/view/` — Resolve anchors, distribute peers and cache authored and structural routes. `SharedTrunkPart` separates shared geometry from interactive child legs.
- `crates/jellyflow/src/scene/` — Build `MountPlan`, `FramePlan` and `HitPlan`. `EdgePaintPlan` owns generational path and crossing arenas. `PlacementScratch` reuses obstacle and corridor storage across placements.
- `crates/jellyflow/src/paint/`, `src/stroke/` and `src/export.rs` — Share palettes, ink, junction widths, labels, markers and stroke intervals across native paint and SVG. `src/swr_cache.rs` and `src/input_helpers.rs` supply raster caching, IME and clipboard state.
- `crates/jellyflow/src/engine/` & `crates/jellyflow/src/interaction/` — `CanvasEngine` (`dispatch`, `dispatch_key_binding`, `dispatch_with_key_resolver`, `dispatch_with_drop_handler`, `dispatch_with_handlers`, read-only `tick`, `begin_frame_into`, `finish_frame_into`, `wake_demand() -> CanvasWake`, `take_pending_effects`, `CanvasEffects::merge`, `KeymapOverrides`, `ProjectedView`, `FrameBudgetPolicy`, `FrameProtocolCounters`, `DropIntent::CustomRegion`, `plan_wire_drop_creation`, camera navigation, bookmarks, `RevealReturnStack<T>`), `CanvasProfile`, `TextDragPolicy`, `ResizeHandleStyle`, `ConnectTriggerMode::ClickEmitOrDrag`, and gesture state machines.
- `crates/jellyflow-layout/src/` — `LayoutRequest`, `TreeOptions::root_rank_gap`, `LayoutGeometry`, `LayoutResult`, `StampedLayoutResult`, `PreparedLayoutApply`, `apply_stamped_layout_to_engine`, `ViewLayoutScope`, `PatchMode`, `ViewLayoutPatch`, `LayoutAlgorithm::{Tree, Timeline, Matrix, Shoal, Dagre, Force, Radial, Freeform, Grid}`, `fit_containers`, `route_edges`, and selection alignment/distribution.
- `crates/jellyflow-mindmap/src/` — Headless ordered-forest editing with `MindmapCommand`, `MindmapPlan`, `MindmapCommitReport`, `apply_mindmap_plan_to_engine`, `MindmapDensity`, `MindmapRadialOptions`, ghost slots, atomic fold compaction, peek reveal compaction, `MindmapTheme`, keyboard navigation and collector targets.
- `crates/jellyflow-gpui/src/` — Official `gpui 0.3` adapter (`backend.rs` + canonical `shared/` canvas modules reusing `jellyflow::paint`, `CachedRasterSlot`, zoom-aware `NodeRenderContext`, `with_edge_splice_resolver`, `with_minimap_overlay_painter`, `CanvasPaintContext::paint_path_commands`, safe-area popovers, `key_sample_from_keystroke`).
- `crates/jellyflow-gpui-kit/src/` — `gpui-kit 1.1` adapter (`backend.rs`, `kit_ext.rs` for `SelectableText` & `CanvasTheme::for_kit_theme`, standalone lockfile, plus mirrored `shared/` verified by `tools/sync_gpui_sources.py --check`).
- `crates/jellyflow-egui/src/` — Immediate-mode `egui 0.38` adapter (`canvas/`, `node.rs`, `paint/`, `input.rs`, `input/clipboard.rs`, `theme.rs`) with built-in edge labels, `CanvasWake`, `with_minimap_overlay_painter`, `ImeState`, `ClipboardOwnershipTracker`, `pressure` forwarding, AccessKit/ARIA widget semantics, and unified `ExternalDragPayload` drop previews.

## Core Data & Ownership Contracts

1. **Single Authoritative Document (`GraphSource` / `GraphCommandTarget` / `GraphStore`)**
   - Uncontrolled apps use `GraphStore<N, E, P>` with atomic `GraphTransaction`, delta undo/redo, coalescing keys, and subgraph clipboard.
   - Controlled apps implement `GraphSource` + `GraphCommandTarget` directly on their typed domain model (SQLite, CRDT, application entity) and return `ApplyOutcome::Applied(ChangeReceipt)`, `ApplyOutcome::Noop` or `ApplyOutcome::Rejected(CommitError)`.
2. **Tri-Axis Orthogonal Topology (ADR-0001)**
   - **Branch Hierarchy**: Optional `branch_parent`, explicit `sibling_order`, and `branch_side` (`Auto | Left | Right`) drive mindmap trees, subtree drags, folding, and outline rows.
   - **Container Membership**: Optional `container` (nested frames/subflows), `extent`, and `expand_container` govern container dragging, z-ordering, and auto-fit bounds.
   - **Edges**: Node-anchored (`source: NodeId, target: NodeId`) with `EdgeAnchor::{Port, NodeSide, Floating}` and `EdgeKind::{Flow, Structural, Reference}`. Ports remain first-class when needed and zero-cost when absent.
3. **Ephemeral View & Two-Phase Frame Pipeline (ADR-0002)**
   - `CanvasView` stores a consolidated `InternalNode` table, canonical vs. presentation sizing, spatial hash grid, cached routes + flattened hit-test polylines, view-local fold overrides, and `focus_root` hoist scope.
   - **Phase A (`CanvasEngine::begin_frame`)** produces a `MountPlan` selecting visible nodes, assigning `NodeLod::{Full, Compact, Overview}`, and tracking canonical eligibility.
   - **Measurement Flush & Phase B (`CanvasEngine::finish_frame`)** ingests `NodeMeasurement` (`PortMeasurement::{Measured, Empty, Unreported}`), protects canonical bounds during resize previews, animations, and non-`Full` LOD passes, and returns a `FramePlan` with a synchronized `HitPlan` with zero 1-frame lag.
4. **Semantic Interaction, External Drop & Motion (ADR-0003)**
   - `CanvasEngine` arbitrates pointer, wheel, pinch, keyboard, tool modes (`Select | Hand | Connect | Lasso | Cut | Custom`), `TextDragPolicy`, external text-editing fences, role-aware & proximity connect handles, `GroupResize`, `SpacingGuide`, and external drag-in sessions.
   - Each dispatch returns `CanvasEffects` carrying `ApplyOutcome`, structured `CanvasEvent`s tagged with `ChangeOrigin::{User, Programmatic, Remote}`, text-selection suppression signals, `CursorHint`, capture/focus effects, and `needs_tick` / `needs_visual_frame` / `redraw`.
   - `ViewportAnimator` and `LayoutAnimator` advance strictly from caller-supplied `dt_secs`, feed live animation overrides into both paint and hit/cut/drop queries, and stop ticking immediately upon settlement.
5. **Hybrid Layout, 2D Matrices, Obstacle Routing & Derived Corridors (ADR-0004, ADR-0006)**
   - `jellyflow-layout` provides a single `layout(source, &LayoutRequest)` entry point over `Tree` (flextree), `Timeline`, `Matrix` (comparison matrices & 2×2 quadrants), `Shoal`, `Dagre`, `Radial`, `Freeform`, `Grid`, and `Force`, alongside `fit_containers` (`Tight` / `ExpandOnly`), `route_edges`, `to_derived_edge_routes`, and `to_view_positions`.
   - Solver corridors live in view-owned `DerivedEdgeRoute`s stamped against live endpoint geometry so dragging a card drops stale wall-pinned corridors cleanly back to semantic routing; folded containers (`Node::container_collapsed`) anchor header bars at expanded top-left, proxy cross-container edges, and propagate move deltas atomically to hidden members.
6. **Mindmap Editing and Fluid Geometry (ADR-0005)**
   - `jellyflow-mindmap` shares an edit plan between preview and commit. `dispatch_with_drop_handler` passes a validated `DropRequest` with a revision-stamped batch. `dispatch_with_handlers` also accepts a drag preview callback. Only `DropCommitOutcome::Unhandled` allows fallback.
   - In `StructuralConnectorMode::DerivedFromBranchHierarchy`, the view derives `ViewEdgeId::Structural(child)` from `branch_parent`. Only `ViewEdgeId::Authored(id)` has a stored edge. `ForkSpine` shares paint-only trunks per parent and side while each child leg remains interactive.
   - Geometry progresses from document coordinates (`doc_pos`) through fold and focus compaction (`view_resting_pos`) to animated hit probes (`drop_probe_pos`) and final drag and preview positions (`presented_pos`). Probes exclude ghost-slot shifts. The spring `LayoutAnimator` preserves velocity on retargeting and stops requesting frames at rest.

## Routing, placement and styling in v0.20

[ADR-0010](docs/adr/0010-v020-unified-routing-trunks-placement-and-styling.md) defines the ownership rules. The [v0.20 host recipes](docs/best-practices.md#v020-host-recipes) connect them to a pane.

1. **View** — Resolve topology and trunk eligibility before sharing side slots across authored references and derived branches. Tree layout and local reflow agree on first-rank spacing.
2. **Frame** — Paint each shared stem once with one junction width. Measure headers and labels, place floating chrome against current obstacles and publish the surviving hits together.
3. **Host** — Keep minimap layout in `SceneSettings`. Map semantic colors into a native `CanvasTheme` once. Resolve ink from borrowed targets and reuse the same geometry for SVG, regrouping trunks for selection export.

## Zero-alloc frame pipeline, render primitives and tactile craft in v0.18

[ADR-0009](docs/adr/0009-v018-zero-alloc-render-primitives-and-tactile-craft.md) documents the v0.18 frame, geometry, projection, and interaction contracts. The [v0.18 recipes](docs/best-practices.md#v018-host-recipes) demonstrate end-to-end host wiring.

- **Zero-allocation steady-state loop**: Hosts reuse `MountPlan`, `FramePlan`, and `StrokeWalkScratch` through `begin_frame_into` / `finish_frame_measurements_into` (or zero-copy `finish_frame_into`), checking `FinishFrameStatus`. `EdgePaintPlan` stores flattened strokes and crossings in flat arenas exposed via `EdgePathView`; `FrameChrome` is single-owned; `HitGeometry`/`FrameHits` recycle bounded pools; Exit Ghosts materialize lazily by version. `tests/zero_alloc_frame.rs` gates steady-state workloads at 0 allocations.
- **Unified loop & shared primitives**: `engine.wake_demand()` returns orthogonal `CanvasWake { redraw, motion, settle }`. `engine.tick(&source, dt)` is read-only. `CanvasEffects::merge` folds multiple engine turns deterministically, and `take_pending_effects()` drains out-of-band transitions. Shared backend-agnostic geometry is organized by responsibility (and re-exported at the `jellyflow` crate root): `jellyflow::paint` (`resolve_edge_ink`, `RibbonMeshBuilder`, `GradientBandBuilder`, `DropPreviewScene`, `DropPreviewLabels`, `InteractionOverlayScene`, 2-phase `EdgeLabelPass`, `build_vignette_trapezoids` / `VignetteTrapezoid`, `walk_even_odd_scanlines`, and generic style configs `CanvasChromeStyle`, `MiniMapStyle<C>`, `MiniMapShadow<C>`, `MiniMapNodeStyle<C>`, `EdgeStyle<C>`, `EdgeHalo<C>`, `EdgeStyleTarget<'_>`), `jellyflow::stroke` (cusp-safe `ScreenCubic`, exact two-curve crossing cuts, `StrokeWalkScratch`, `prepare_edge_stroke_into` & `FramePlan::prepare_edge_stroke_into`, `halo_total_extra_width_px`, `halo_per_side_spread_px`), `jellyflow::routing` (canonical `MarkerShape` / `resolve_marker_shape` and `resolve_edge_marker_poses`, shared with zoom=1 SVG export), `jellyflow::grid` (`BackgroundPattern::sanitized()`, `CanvasBackground<C>`, `BackgroundVignette<C>`), and `jellyflow::scene` (`FramePlan::place_offscreen_indicators_into`).
- **Projected views, SWR caching & ink seams**: `LayoutCoordinatePolicy::ProjectedView` keeps read-only projected trees/outlines isolated from persisted freeform coordinates with scope-layered overrides owned directly in `CanvasView` (`apply_stamped_layout_to_engine`, `apply_mindmap_plan_to_engine`). `ProjectedNodesOnly` protects scope roots, positions and container frames while allowing freeform siblings to move. Focus changes preserve both kinds of projection. `SwrRasterCache<K, V>` and `RasterSlot<K, V>` (wrapped in GPUI `CachedRasterSlot`) freeze live rasterized card media during zoom springs and refresh on settle. `PointerSample::pressure`, variable-width ribbons, `ToolMode::Custom`, and symmetric GPUI/egui `with_minimap_overlay_painter` expose clean ink-layer seams without bundling an ink engine.
- **Tactile handles & customizable keymaps**: `ResizeHandleStyle::CornersWithEdgeHit` (default) pairs 4 corner dots with invisible `±4 px` edge hit bands; `ConnectTriggerMode::ClickEmitOrDrag` separates click-to-create (`CanvasEvent::ConnectHandleClicked`) from drag-to-connect; progressive connect handles expand on direct hover; all handle sets and offscreen indicators cull against occluders, minimap, LOD, and `< 72 px` small-card thresholds; obstacle-displaced edge-label drags anchor to their published `FrameHits` visual center; `KeymapOverrides` and `CanvasInput::KeyBinding` decouple keybinding customization from `CanvasProfile`.

## Production hosts in v0.17

[ADR-0008](docs/adr/0008-v017-production-host-seams.md) defines the boundaries between document, pane and native window. The [integration recipes](docs/best-practices.md#v017-host-recipes) show how to connect them.

| Scope | State and responsibilities |
| --- | --- |
| Loaded document | `DocumentKey` pairs persistent identity with an optional loading ID. The command target owns transactions, history and graph clipboard contents. `MindmapCommitTarget` extends that boundary to planned node creation. |
| Pane | Each `CanvasEngine` owns selection, focus, camera and view geometry. `LayoutGeometry::from_view` captures local inputs. A `ViewLayoutPatch` installs resting positions, container hulls and derived routes without changing shared coordinates. |
| Native window | The adapter owns widget IDs, input focus, text selection and frame callbacks. egui uses a stable pane salt. GPUI rebinds subscriptions by `WindowId` and resumes visible work through `NextFrameLatch`. Both coordinate graph paste by document. |

A direct command and its keyboard equivalent share validation. `HostShortcutPolicy::EmitEvent` lets the shell route a shortcut to one pane. The target validates the stamped `ChangeBatch`, then returns `Applied`, `Noop` or `Rejected`. A successful transition carries base and final revisions, a `GraphDelta` and a `ContentDelta`. GPUI publishes `FlowCanvasEvent::DocumentCommitted` and egui exposes `FlowCanvasResponse::committed_receipts`. Sibling panes consume receipts in order. `MeasurementDelta` belongs to the measuring pane.

Asynchronous solves cross both the document and pane boundaries. `StampedLayoutResult` and `StampedEdgeRouteResult` record the input document and optional view geometry generation. Check both before installation. A pane can resize or fold while a sibling continues to display its own layout. Camera movement, viewport settlement, layout transitions and drag previews have separate queries. The effective motion policy combines system and host preferences with the configured profile.

The scene supplies one `OffscreenIndicatorItem::screen_rect` for paint and interaction. Simplified cards keep their routed bounds by default. `CanvasA11yFormatter` gives both adapters a common vocabulary for the canvas, cards, selection and minimap. Exporters can use the host font metrics through `SvgTextMeasurer`.

## Frame cost, motion and collaboration

[ADR-0007](docs/adr/0007-v016-motion-perf-readability-remote-sync.md) records the trade-offs and release measurements. The [host recipes](docs/best-practices.md#frame-scheduling-editing-and-remote-synchronization) exercise the public calls.

### From a document delta to paint

1. `CanvasView::is_spatially_synced_with` and `CanvasEngine::is_spatially_synced_with` require a matching document and known topology and geometry revisions. `view/mod.rs` tracks `ViewRevisions` for geometry, camera, selection and chrome separately from `GraphRevisions`. In `scene/minimap.rs`, `CanvasEngine::build_minimap_scene_cached` keys the world scene by document, geometry, selection, chrome, edge options and interaction state. When both world and projection are stable, camera motion updates just the lens. Changes to layout or live overrides can rebuild the scene.
2. `scene/edge_paint.rs` distinguishes `ReuseResting`, `CulledOffscreen` and `Solved` in the private `LiveRoute` enum. The first permits a cached lookup. A culled live route masks its previous indexed route. The last supplies current geometry. Conservative bounds keep visible wires whose endpoints are both offscreen.
3. `view/routes.rs` and `view/structural.rs` update peer-grouped side ratios for affected endpoints. `SideAnchorFanOutPolicy` works alongside `parallel_edge_spacing`. `EdgeCrossingPolicy::Gap` sweeps visible route bounds and respects paint order, then records actual intersections on lower edges. `stroke::resolve_crossing_arc_gaps` maps them to paint intervals. Hit testing retains the whole wire.
4. `stroke/ribbon.rs` shares `RibbonScratch` between adapter implementations. egui extends adjacent compatible meshes in order. GPUI uses native cubic subdivision for eligible solid arrow shafts and `ElementId::Uuid` for stable card identity.

### From host time to presentation

`motion.rs` defines `MotionProfile` and the analytic spring response used by camera and layout. `CanvasEngine::set_motion_profile_with_effects` reports camera snaps and final redraws to the host. `engine/dispatch.rs` caps valid simulation steps at 50 ms. `engine/visual.rs` advances sparse optical channels via `exp_decay_factor` and reprojects bounded `ExitingScene` snapshots into `FramePlan`. Exits are vector-only, outside mounting and hit testing. A container's displayed top-left and size move together through folding. `AnimationSource::DropSettle` takes over from the pointer at commit.

| Host decision | Source of truth |
| --- | --- |
| What work does the host event loop need next? | Read `engine.wake_demand() -> CanvasWake { redraw, motion, settle }` once per turn. All three channels are orthogonal. |
| Should the host repaint or advance `engine.tick(&source, dt)`? | Repaint when `wake.redraw \|\| wake.motion.needs_visual_frame()` (honoring the final `redraw` separately); advance `engine.tick(&source, dt)` while `wake.motion.needs_visual_frame()` is true. Single-channel shorthands: `needs_tick()` (physical motion only) and `needs_visual_frame()` (adds optical and exit fades). |
| Is a settle callback outstanding? | After the first valid layout, camera motion and changes between positive viewport sizes share one `ViewportSettleWake` in `wake.settle` (shorthand: `pending_viewport_settle_wake()`). Deliver its generation to `on_viewport_settle_timer_elapsed_for` even when frames are idle. |

`engine/camera.rs` plans reveals on borrowed geometry. `jellyflow-mindmap/src/projection.rs` overlays candidate folds, focus and resting layouts, using `CanvasView::collapsed_container_rect` for headers. A different document gets an isolated cold projection. Failed plans leave the active view intact. Neither planning path clones the full view or engine.

### From edits to history and accessibility

`store/arrange.rs` produces stamped alignment, distribution, size and ungroup plans. `GraphStore::group_into_container` commits creation and membership together. `GraphStore::ungroup_container` promotes direct members and deletes the frame in one undo step. Shift-resize shares one feasible scale across axes. `ArrowKeyMode`, spatial search, lineage traversal and `OffscreenIndicatorPolicy` stay in core. `CanvasA11yElement` carries borrowed label data to `CanvasA11yFormatter::format`. The English fallback `default_a11y_label` counts authored and structural edges together. Adapters combine host labels, `keyboard_focus_visible` and high-contrast themes.

`store/transaction/` applies trusted remote deltas without pushing history or clearing redo. Pass the receipt straight to `sync_remote_receipt` or `sync_remote_receipt_animated` in `engine/commands.rs`. A surviving gesture advances its revision guards. Invalid targets release capture. `store/history.rs` compares the history entry's `remote_rev` with the store's. On mismatch, `store/history/guarded.rs` builds safe replay and inverse changes against current fields. `UndoOutcome` exposes discarded conflicts.

`CanvasEngine::diagnostics()` collects `CanvasDiagnostics` on demand. After host hit registration, `CanvasEngine::build_debug_overlay_scene` gathers the layers requested by `DebugOverlayOptions`. Adapters paint this view-space `DebugOverlayScene` without creating hit targets. The four CI groups separate lint/wasm, workspace, GPUI Kit and examples so changes to each layer can be verified independently.

## Non-Goals

- Rich-text editing, PDF rendering, spaced-repetition scheduling, and ink stroke persistence live in the host application or UI kit.
- `jellyflow` never defines a generic cross-framework widget or renderer trait; adapters consume pure data plans and emit events in their native UI idioms.
