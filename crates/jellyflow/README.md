# jellyflow

Headless Rust node-graph engine for typed editors and native UI adapters. The synchronous `GraphStore<N, E, P>` provides typed graph storage, incremental adjacency, atomic transactions, and delta undo/redo. Applications can expose their own domain through `GraphSource` and implement `GraphCommandTarget` to accept stamped `ChangeBatch` values.

- `CanvasEngine` is the interaction, camera, and scene entry point. Choose `CanvasProfile::spatial_hypertext()`, `mindmap()`, `workflow()`, or `shader_graph()` and customize the settings for your editor.
- Call `begin_frame` to plan the cards to mount and measure. Pass their `NodeMeasurement` values to `finish_frame` for same-frame edge paths, handles, minimap projection, and hit testing.
- Translate native input to `CanvasInput` and call `dispatch`. `CanvasEffects` reports capture, focus, redraw, events, and the commit outcome. Send host-supplied `Tick` samples while `needs_tick()` is true.
- Use `dispatch_with_drop_handler` to extend `DropRequest::default_batch`, submit it once, and return a `DropCommitOutcome`. The gesture and domain changes share one undo step.
- `CanvasView` can also be used on its own for headless geometry, routing, visibility, and navigation queries.

The core denies unsafe code and has no UI dependencies. Enable the `json` feature for `GraphStore` JSON import and export. [Architecture](https://github.com/Latias94/jellyflow/blob/main/ARCHITECTURE.md) · [Best Practices](https://github.com/Latias94/jellyflow/blob/main/docs/best-practices.md)

## View Projections And Export

- `CanvasEngine::viewport_metrics(size)` provides symmetric canvas/view conversions and strict or fallback safe-area rectangles. Minimap centering respects the same safe area.
- `set_extra_content_bounds(Some(bounds))` includes host-painted world content in fitting, offscreen detection, and minimap bounds, even with no graph nodes.
- `DerivedEdgeRoute::new(edge, waypoints)` installs view-owned interior waypoints with optional rounded corners and an automatic-label anchor. Authored waypoints or bends take precedence; endpoint divergence invalidates the projection. Use `EdgeRoute::polyline_rounded(radius)` for persisted rounded routes.
- `Node::container_collapsed` is independent of branch folding. View-local container overrides and hidden-node filters do not edit history. Folded headers preserve the expanded rectangle's top-left; hidden members follow container drags atomically. `expanded_node_rect` exposes the expanded frame, and `NodeLayoutItem::accepts_canonical_measurement` excludes folded headers.
- `OutlineOptions::new().with_containers(true)` includes container ownership in the outline. Reveal/peek plans unfold the necessary branch and container ancestors and restore their precise optional overrides.
- `GraphChange::SetNodesZIndex` and the front/back change helpers update persistent paint order in one undoable transaction.
- `export_svg(source, view, &SvgExportOptions::default())` exports a deterministic resting world-space snapshot, including derived routes, structural connectors, folded containers, rounded hulls, and core label de-overlap/knockout. `export_svg_with` (`SvgExportCallbacks` / `SvgNodeOverride` / `SvgEdgeStyle`) adds per-node custom SVG bodies (replacing default text unless opted in), edge colors/gradients/dashes, `backdrop_svg`/`foreground_svg` world layers, `SvgExportScope` cropping (`AllVisible`, `Selection`, `CanvasRect`, `Viewport`), and `SvgExportOptions::dark()`.
- **Zoom & product-host seams**: `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` (default) prevents font-hinting relayout jitter on already-measured cards during active zoom (`ViewportMotionKind::{Idle, Panning, Zooming}`, `is_zooming`, `is_panning`, `settled_zoom`, `zoom_scale_ratio`, `EdgeLodPolicy::adaptive()`, per-card `compact_min_extent_px`/`overview_min_extent_px`). Host ergonomics include `place_popover_in_safe_area`, `HitTarget::owner_node`, `GraphStore::{undo_len, redo_len, history_epoch}`, `DocumentStamp`, generic `RevealReturnStack<T>`, `NodeEmphasis::Primary`, `DropRequest::{drop_canvas_pos, drop_view_pos}`, `paste_subgraph_at` (`PastePlacement`), `resolve_splice_ports`/`commit_splice_drop`, unified `ExternalDragPayload`, `HostShortcutPolicy`, `has_active_modal_state`, and `FrameStats`.

View-owned projections are cleared on document replacement. Events from flag-returning container-fold operations are available through `CanvasEngine::drain_pending_events` or the next dispatched `CanvasEffects`.
