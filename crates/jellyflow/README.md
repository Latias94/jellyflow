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
- `export_svg(source, view, &SvgExportOptions::default())` exports a deterministic resting world-space snapshot, including derived routes, structural connectors, folded containers, and rounded hulls. `export_svg_with_callbacks` supplies node labels and optional trusted raw SVG bodies; built-in labels and style attributes are XML-escaped.

View-owned projections are cleared on document replacement. Events from flag-returning container-fold operations are available through `CanvasEngine::drain_pending_events` or the next dispatched `CanvasEffects`.
