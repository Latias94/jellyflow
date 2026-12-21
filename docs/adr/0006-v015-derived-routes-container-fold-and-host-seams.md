# ADR-0006: View-Owned Derived Layout Routes, First-Class Container Folding, 2D Matrix Layout, and Host Interaction Seams

- **Status**: Accepted
- **Date**: 2026-12-21

## Context & Decision Drivers
- Persisting DAG/obstacle solver polylines (`EdgeRoute::Polyline` + `EdgeLabelPlacement::CanvasPoint`) directly into the authoritative `Graph` caused visual kinks and stranded labels whenever a user later dragged a card out of a compound container: endpoints updated to the moved card while interior waypoints remained pinned to the old container boundary.
- Hosts implementing spatial frames and grouped sections had to maintain hundreds of lines of custom projection code to hide members of folded containers, proxy cross-container edges to the collapsed header bar, and preserve hidden members' relative offsets when moving a folded container.
- Rich spatial hosts needed first-class seams for world-space overlays outside graph nodes (ink strokes, timeline/matrix headers) in `fit_view` / `back_to_content` / minimap bounds, custom primary-pointer tools (`ToolMode::Custom`) that retain native wheel/pinch/Space-pan navigation, narrow split-pane drop badge clamping, paired/adjacent edge-label de-overlap with interactive drag-to-reposition, unified external text-editing keyboard fences, multi-node group resize, equal-spacing guides, headless SVG export, role-aware mindmap connect handles, and first-class 2D comparison matrix / 2×2 quadrant layout.
- Multi-space coordinate conversions (`Canvas*` / `View*` / host window or screen) and non-destructive profile updates (`set_safe_insets`, `set_input_bindings`, `set_show_bend_handles`, etc.) had grown inconsistent across core and both UI adapters.

## Decision Outcome

### 1. View-Owned Derived Layout Routes & Native Rounded Polylines (`jellyflow`, `jellyflow-layout`)
- `EdgeRoute::Polyline { #[serde(default, skip_serializing_if = "is_zero_f32")] border_radius: f32 }` adds native quadratic corner rounding in core routing (`EdgeRoute::polyline()` / `EdgeRoute::polyline_rounded(radius)`), eliminating manual host polyline resampling while preserving backward-compatible JSON for zero-radius polylines.
- `CanvasView` / `CanvasEngine` own transient `DerivedEdgeRoute` corridors (`set_derived_edge_routes`, `replace_derived_edge_routes`, `clear_derived_edge_routes`, `has_active_derived_route`), stamped against effective `RouteEndpoints` (effective source/target nodes, rects, anchors, semantic route, and relative port offsets).
- Layout solvers retain semantic fallback routes (`EdgeRoute::SmoothStep` / `Bezier`) in the document and emit `LayoutResult::to_derived_edge_routes(border_radius)`. Rigid equal translations preserve the shifted corridor; moving one endpoint independently, resizing, changing semantic route/waypoints, shifting measured ports, or folding/unfolding endpoints automatically drops the stale corridor back to live semantic routing with zero wall-pin kinks or stranded labels.

### 2. First-Class Container Folding & View-Local Node Filtering (`jellyflow`, `jellyflow-layout`, adapters)
- `Node::container_collapsed: bool` (`GraphChange::SetContainerCollapsed`) and view-local `set_view_container_collapsed[_with_animation]` / `set_collapsed_container_size` make container folding symmetric with branch folding along the orthogonal container axis.
- Collapsed containers anchor their header bar at `expanded_rect.origin` regardless of `Node::origin`, hide all container descendants, proxy cross-container edges onto the visible header (`CachedEdgeRoute::proxied`, `EdgePaintItem::proxied`, `CanvasView::is_edge_proxied`, `effective_source` / `effective_target`), preserve canonical expanded bounds (`expanded_node_rect`), and propagate move deltas atomically to hidden descendants during both interactive drag and layout (`LayoutGeometry::{collapsed_containers, endpoint_proxies}` + `carry_collapsed_members`).
- `CanvasEngine::set_view_hidden_nodes` / `clear_view_hidden_nodes` add non-destructive view-local node filtering; `OutlineOptions { include_containers }` extends outline projections with container hierarchy alongside `CanvasView::visible_descendant_count`.

### 3. Host Seams: Extra Content Bounds, `ToolMode::Custom`, Label De-Overlap & Editing Fence (`jellyflow`, adapters)
- **Extra content bounds & minimap overlays**: `CanvasEngine::set_extra_content_bounds(Option<CanvasRect>)` folds host world-space layers natively into `content_bounds`, `fit_view`, `back_to_content`, `is_content_offscreen`, and `MiniMapProjection` (centering minimap drags on the safe viewport rect). Both adapters expose `MiniMapPaintContext` overlay callbacks rendered between scene cards and the viewport lens.
- **Custom pointer tool**: `ToolMode::Custom` preserves native wheel, pinch, Space-pan, middle-drag, minimap, and overlay priority while forwarding primary-button `CustomPointerEvent` (`Down`, `Move`, `Up`, `Cancel`) in canvas coordinates with guaranteed single terminal cancellation across mode switches, focus loss, and Esc.
- **Narrow split-pane badges & per-axis auto-pan**: `DropPolicy::side_badge_overflow` (`SideBadgeOverflowPolicy::ClampInsideSafeArea`) keeps `ExternalSideBadge` drop targets reachable inside narrow side panes; drag auto-pan operates independently per axis.
- **Cross-edge label de-overlap & interactive drag**: Bidirectional `Auto` labels stagger along canonical node order (`min -> max` vs. `max -> min`), `resolve_edge_label_rects` solves pinned and auto labels together against card obstacles using closer-side vertical displacement (preferring upward on ties), `FrameHits` separates visual label bounds from expanded minimum hit bounds, and dragging a label commits `EdgeLabelPlacement::AlongPath` via exact `EdgePathProjection` (also exposed as `DropIntent::AttachToEdge.progress`).
- **Editing fence, role-aware handles, group resize, spacing guides & SVG export**:
  - `set_external_text_editing(bool)` / `is_text_editing()` fences canvas editing shortcuts across both adapters while keeping camera scroll/zoom active.
  - `NodeConnectHandleRolePolicy::{AllNodes, AvoidBranchAxes, FreeNodesOnly}` and `NodeConnectHandleVisibility::{HoveredOrSelected, SelectedOnly, NearestSideOnHover}` (defaulted in `CanvasProfile::mindmap()` to `AvoidBranchAxes + NearestSideOnHover`) plus `NodeFacts::connect_handle_sides` eliminate redundant mindmap axis dots and reduce visual noise.
  - Multi-node selection exposes `HitTarget::GroupResize(ResizeHandle)` with atomic `ChangeBatch` commit; alignment snapping emits `SpacingGuide` equal-gap indicators; `export_svg[_with_callbacks]` provides headless pure-Rust SVG rendering.
  - `GraphPolicy::default_bendable` and `Edge::bendable` guard bend handles against hosts that do not persist custom curve centers; non-destructive setters (`set_safe_insets`, `set_input_bindings`, `set_show_bend_handles`, etc.) update policy without cancelling active springs or gestures; `ViewportMetrics` and symmetric `Canvas*` / `View*` / window-or-screen converters standardize coordinate transforms.

### 4. First-Class 2D Matrix & 2×2 Quadrant Layout + Non-Destructive Projection (`jellyflow-layout`)
- `LayoutAlgorithm::Matrix(MatrixOptions)` (`MatrixOptions::comparison(rows, cols)`, `MatrixOptions::quadrant()`, `MatrixCellPacking::{VerticalStack, HorizontalStack, WrapGrid}`) solves variable-size cards into aligned row/column tracks with optional row/column/corner headers, uniform quadrant sizing, and strictly monotonic `MatrixGeometry::{cell, cell_at_point, nearest_cell, row_dividers, col_dividers}` matching `TimelineGeometry`'s validation, work-budget, and coordinate-frame discipline.
- `LayoutResult::to_view_positions(&source)` projects any solved layout (`Tree`, `Timeline`, `Matrix`, `Force`) non-destructively into view-local resting overrides while honoring anchor/pin constraints and carrying collapsed container members, enabling single-document multi-view switching without overwriting manual whiteboard positions.

## Consequences & Trade-offs
- **Gains**: Eliminates compound-DAG wall-pin kinks, removes hundreds of lines of host container-fold and straight-line drop-progress glue, unifies world-space overlays with camera/minimap physics, makes custom drawing/lasso tools first-class, and completes the 6-paradigm layout family (`Tree`, `Radial`, `Shoal`, `Force`, `Timeline`, `Matrix`).
- **Costs**: Adds `border_radius` to `EdgeRoute::Polyline` (use `EdgeRoute::polyline()` / `EdgeRoute::polyline_rounded(r)`), `progress` to `DropIntent::AttachToEdge`, and `#[non_exhaustive]` fields across `NodeFacts`, `EdgeFacts`, `LayoutResult`, and `DropPolicy`.

## Considered Options
- **View-owned stamped `DerivedEdgeRoute` (Chosen)**: Keeps authoritative documents purely semantic and automatically drops stale corridors on the exact frame an endpoint moves.
- **Re-run Shoal synchronously on every drag frame**: Rejected because compound DAG routing is non-local and causes unrelated edges and cards to jump unpredictably mid-drag.
- **Model container folding solely in host `GraphSource` adapters**: Rejected because every spatial workspace host re-implemented the same buggy proxy-edge and hidden-member delta state machine.
