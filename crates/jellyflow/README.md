# jellyflow

Headless Rust node-graph engine for typed editors and native UI adapters. The synchronous `GraphStore<N, E, P>` provides typed graph storage, incremental adjacency, atomic transactions, and delta undo/redo. Applications can expose their own domain through `GraphSource` and implement `GraphCommandTarget` to accept stamped `ChangeBatch` values.

- `CanvasEngine` is the interaction, camera, and scene entry point. Choose `CanvasProfile::spatial_hypertext()`, `mindmap()`, `workflow()`, or `shader_graph()` and customize the settings for your editor.
- Call `begin_frame` to plan the cards to mount and measure. Pass their `NodeMeasurement` values to `finish_frame` for same-frame edge paths, handles, minimap projection, and hit testing.
- Translate native input to `CanvasInput` and call `dispatch`. `CanvasEffects` reports capture, focus, redraw, events, and the commit outcome. Send `CanvasInput::Tick` while `needs_visual_frame()` is true. `needs_tick()` tracks physical work only. Deliver the generation from `pending_viewport_settle_wake()` to `on_viewport_settle_timer_elapsed_for` using a separate one-shot timer.
- Use `dispatch_with_drop_handler` to extend `DropRequest::default_batch`, submit it once, and return a `DropCommitOutcome`. The gesture and domain changes share one undo step.
- `CanvasView` can also be used on its own for headless geometry, routing, visibility, and navigation queries.

The core denies unsafe code and has no UI dependencies. Enable the `json` feature for `GraphStore` JSON import and export. [Architecture](https://github.com/Latias94/jellyflow/blob/main/ARCHITECTURE.md) · [Best Practices](https://github.com/Latias94/jellyflow/blob/main/docs/best-practices.md)

## v0.17.0 host integration

Share one `DocumentKey` across panes and keep a `CanvasEngine` per pane. Use `ChangeReceipt::from_transition` for exact commits, `undo_outcome` for guarded history and `PasteOutcome::Committed` for paste operations that also modify existing records. See the [controlled-store and camera recipes](https://github.com/Latias94/jellyflow/blob/main/docs/best-practices.md#v017-host-recipes).

- Choose a `MotionProfile` for camera, layout, fold and drop springs. Use `set_reduce_motion_with_effects` to snap all channels together. Paint exiting nodes and edges from their vector snapshots.
- Turn on `SideAnchorFanOutPolicy::balanced()`, `EdgeCrossingPolicy::subtle()` or `OffscreenIndicatorPolicy::standard()` as needed. Arrange and group selections, resize proportionally with Shift, or follow upstream and downstream links by keyboard.
- Apply trusted remote edits with `try_remote_transaction_receipt` or `apply_remote_batch`. Forward receipts to `sync_remote_receipt_animated` before further input. Local history stays intact and `UndoOutcome` reports skipped conflicts.
- Pull `CanvasDiagnostics` on demand. The adapters offer a click-through HUD, WCAG AAA high-contrast colors and accessible labels. The [host recipes](https://github.com/Latias94/jellyflow/blob/main/docs/best-practices.md#frame-scheduling-editing-and-remote-synchronization) cover GPUI titles and the `egui-studio` Lab controls.

### v0.16.0 benchmark highlights

Headless `engine_bench` results for the integrated canvas. [Full measurements and workload definitions](https://github.com/Latias94/jellyflow/blob/main/docs/adr/0007-v016-motion-perf-readability-remote-sync.md#measured-benchmark-impact)

| Workload | v0.15.0 | v0.16.0 | Speedup |
| --- | ---: | ---: | ---: |
| `plan_reveal` folded (1001n) | 2,927.1 µs | 1.7 µs | 1,722× |
| `full_frame` layout-anim (5000n) | 41.4 ms (41,377 µs) | 6.85 ms (5.5–6.9 ms) | 6.0–7.5× |
| `full_frame` pan (~42n/66e on 5000n) | 34.7 µs | 24.1 µs | 1.44× |
| `pick_node` (5000n) | 0.40 µs | 0.20 µs | 2.0× |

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
