# jellyflow-layout

Headless graph placement, frame fitting, alignment, and edge routing for
[`jellyflow`](https://docs.rs/jellyflow). `layout` accepts any `GraphSource` and returns
geometry that callers can turn into a batch of graph edits.

| Layout request | Cargo feature |
| --- | --- |
| `Tree`, `Radial`, `Freeform`, `Timeline`, `Matrix` (including `LayoutRequest::quadrant`) | Available in every build |
| `Shoal`, `Grid`, obstacle routing | `shoal` (default) |
| `Dagre` | `dagre` |
| `Force` | `force` |

## Projected views, stamped application & per-axis geometry

Capture `LayoutGeometry::from_view` (or `LayoutGeometry::sizes_from_view` / `sizes_only` for document-scoped edits that preserve single-axis canonical measurements alongside `NodeSizing::with_fallback`) for the pane being solved and pass its engine to `layout_stamped` / `layout_stamped_with_scratch` or `route_edges_stamped`. `LayoutGeometry` also carries JSON-safe multi-slot label measurements (`edge_label_slot_sizes` / `resolved_edge_label_size`), honors `Port::fallback_ratio` in Shoal, and pairs with `TreeOptions::root_rank_gap` and `LayoutApplyOptions::size_epsilon`.

For read-only or hybrid projected views (`LayoutCoordinatePolicy::{ProjectedView, ProjectedNodesOnly}`, `CanvasProfile::projected_mindmap()` / `projected_outline()`), install solves directly with `StampedLayoutResult::try_apply_view_patch`—projected positions, pane-local `view_container_rect_overrides`, derived routes, and transient hulls stay scope-layered inside `CanvasView` without mutating persisted freeform coordinates. For persistent solves, call `apply_stamped_layout_to_engine` (`PreparedLayoutApply`, `LayoutApplyReport`, `RouteInstallationStatus`) to validate freshness, commit edits, install derived routes, and animate in one step.

Reuse `LayoutScratch` for repeated solves. Keep solver corridors in `LayoutResult::to_derived_edge_routes` and install them with `CanvasEngine::set_derived_edge_routes`. The engine handles motion, live edge culling, side-anchor fan-out, and exact two-curve crossing gaps. For selection commands, use the core arrangement planners and `GraphStore::group_into_container`.

Headless `engine_bench` results for the integrated canvas. Layout animation measures frame presentation after placement. [Full measurements and workload definitions](https://github.com/Latias94/jellyflow/blob/main/docs/adr/0007-v016-motion-perf-readability-remote-sync.md#measured-benchmark-impact)

| Workload | v0.15.0 | v0.16.0 | Speedup |
| --- | ---: | ---: | ---: |
| `full_frame` layout-anim (5000n) | 41.4 ms (41,377 µs) | 6.85 ms (5.5–6.9 ms) | 6.0–7.5× |
| `full_frame` layout-anim (1000n) | 6,791.4 µs | 1,040.4 µs | 6.5× |
| `full_frame` zoomed-out (1000n / 1935e) | 1,276.4 µs | 548.6 µs | 2.3× |
| `full_frame` zoomed-out (2850n / 5246e) | 4,666.6 µs | 2,387–3,618 µs | 1.3–2.0× |

## Choosing a solver

Each request selects its backend explicitly. Disabled backends return
`LayoutError::BackendUnavailable` with the required feature name.

```rust
use jellyflow::{CanvasPoint, CanvasView, Graph, GraphStore, Node};
use jellyflow_layout::{LayoutApplyOptions, LayoutGeometry, LayoutRequest, LayoutScope, TreeMode, layout};

let mut graph = Graph::<(), (), ()>::new();
let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
graph.add_node(Node::new("child", CanvasPoint::default(), ()).with_branch_parent(root, 0));
let mut store = GraphStore::new(graph);
let mut view = CanvasView::new();
view.sync_graph(&store);

let request = LayoutRequest::tree(TreeMode::Bilateral)
    .with_scope(LayoutScope::Branches(vec![root]))
    .with_geometry(LayoutGeometry::from_view(&store, &view));
let result = layout(&store, &request)?;
store.apply_changes(&result.into_changes(&store, &LayoutApplyOptions::moves_only()))?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

Tree and radial placement use authored branch parents by default. Set
`TreeSource::BranchWithFlowFallback` to infer branches from flow edges in
components without authored branch links. `LayoutScope::Nodes` reflows an
explicit subset. `LayoutScope::Branches` expands roots through authored branch
parents. Both keep the subset in its authored coordinate frame. Reuse a
`LayoutScratch` with `layout_with_scratch` for repeated solves.

Use `LayoutRequest::timeline` with `TimelineOptions::default().with_items(...)` to
align each card's leading edge to a shared axis. Linear placement scales time
differences, while compressed placement sizes each column to its widest card.
Overlapping intervals share a lane on separate tracks. Undated cards follow
the dated range in relative order. Use `result.timeline_bands().unwrap_or_default()` to
borrow lane rectangles with an empty fallback for other layouts. Read `LayoutResult::timeline` for dated ticks and the
optional start of the undated region. The dense output includes empty lanes
and supports up to 65,536 lanes (indices 0 through 65,535). Larger requests
return `LayoutError::InvalidOptions`. If canvas rounding collapses card
separation, the layout returns `LayoutError::InvalidBounds`.
`TimelineGeometry::coord_for_time` and `time_for_coord` interpolate between strictly increasing
tick starts. Exact tick times round-trip even when card spans overlap on a linear scale.
`tick_spans` describe the actual occupied card intervals, and dividers stay in tick order.
Use `TimelineOptions::with_lanes` with `TimelineLane::default().with_container(id)`
to bind an expanded, visible container to a lane. The result includes its band
position and size, applied atomically with timeline cards by `LayoutApplyOptions::geometry()`.
Unbound lanes remain view-only bands; binding does not change document membership.

Use `LayoutGeometry::from_view` with a synchronized view to capture canonical
sizes, exact measured port contacts, and effective fold and focus visibility.
`Graph`, `GraphStore`, and `TransactionSource` implement `GraphSource::for_each_port`
for bulk port enumeration; custom sources inherit the default per-node fallback or
override `for_each_port` directly.

`LayoutConstraints::anchor_node` keeps one authored position. Radial, Freeform,
and Force support multiple pins. Pinned frames keep their bounds. A
participating pin passed to another solver returns `LayoutError::UnsupportedPin`.

`LayoutResult::into_changes` can apply moves, solved frame sizes, and route
waypoints. Prefer `try_into_changes` and `try_to_view_positions` when handling
untrusted or extreme geometry: collapsed-member translation overflow returns
`LayoutError::InvalidGeometry` rather than silently dropping the batch. The
infallible convenience methods panic on conversion errors. Hidden member pins
and anchors constrain their visible collapsed header before solving, keeping
placements, bounds, routes, and applied geometry in the same coordinate frame.
`LayoutApplyOptions::fitted` fits affected frames around their
members. A request can also specify a default fit in `LayoutConstraints`.
`fit_containers` works independently with `ContainerFitGeometry` built from a
view, measurements, proposed moves, or a layout result. `Tight` wraps visible
members and `ExpandOnly` also preserves the frame's authored bounds. Nested
frames fit from the innermost frame outward.

Use `route_edges` with an `EdgeRouteRequest` to route selected edges on a placed
canvas. Pass view geometry for measured port contacts and fold or focus
visibility. The resulting `EdgeRouteResult` exposes the polylines and converts
them into graph edits with `into_changes`.
