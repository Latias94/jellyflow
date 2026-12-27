# jellyflow

Headless Rust node-graph engine for typed editors and native UI adapters. The synchronous `GraphStore<N, E, P>` provides typed graph storage, incremental adjacency, atomic transactions, and delta undo/redo. Applications can expose their own domain through `GraphSource` and implement `GraphCommandTarget` to accept stamped `ChangeBatch` values.

- `CanvasEngine` is the interaction, camera, and scene entry point. Choose `CanvasProfile::spatial_hypertext()`, `mindmap()`, `projected_mindmap()`, `projected_outline()`, `workflow()`, or `shader_graph()` and customize the settings for your editor.
- Reuse caller-owned `MountPlan`, `FramePlan`, and `StrokeWalkScratch` buffers with `begin_frame_into` and `finish_frame_measurements_into` (or zero-copy `finish_frame_into`) for 0 steady-state allocations (`begin_frame`/`finish_frame` remain available as convenience wrappers).
- Translate native input to `CanvasInput` and call `dispatch`, advance animations read-only with `tick(&source, dt_secs)`, fold turns with `CanvasEffects::merge`, drain out-of-band transitions via `take_pending_effects()`, and schedule repaints and the settle timer from orthogonal `wake_demand() -> CanvasWake { redraw, motion, settle }`.
- Use `dispatch_with_drop_handler` (`|target, view, request| -> DropCommitOutcome`) to inspect live `&CanvasView` state, extend `DropRequest::default_batch`, submit once, and return `DropCommitOutcome::Unhandled` only to permit fallback.
- `CanvasView` can also be used on its own for headless geometry, routing, visibility, and navigation queries.

The core denies unsafe code and has no UI dependencies. Enable the `json` feature for `GraphStore` JSON import and export. [Architecture](https://github.com/Latias94/jellyflow/blob/main/ARCHITECTURE.md) · [Best Practices](https://github.com/Latias94/jellyflow/blob/main/docs/best-practices.md)

## Highlights (v0.21)

See [ADR-0011](https://github.com/Latias94/jellyflow/blob/main/docs/adr/0011-v021-cross-platform-parity-and-headless-ergonomics.md), [ADR-0010](https://github.com/Latias94/jellyflow/blob/main/docs/adr/0010-v020-unified-routing-trunks-placement-and-styling.md), and the [Best Practices Guide](https://github.com/Latias94/jellyflow/blob/main/docs/best-practices.md) for complete wiring.

- **Zero-alloc pipeline, shared edge ink & pure-math stroke primitives**: Flat `EdgePaintPlan` arenas (`EdgePaintPlan::draw_order()`, `FramePlan::detach()` for self-contained FFI/async snapshots), pane-owned `EdgeInkPlan<C>` (`resolve_frame_into` with lock-free `TrunkStyleAccumulator<C>` exit junction retention), pure-math tapered outlines and crossings (`tapered_stroke_outlines`, `walk_tapered_stroke_outlines_into`, `build_bridge_path_into`, `prepare_crossing_fades_into`), and shared `jellyflow::{paint, stroke, routing, grid}` primitives (`resolve_exiting_node_style`, `resolve_indicator_geometry`, `resolve_minimap_node_ink`, `EdgeLabelPass`, `InteractionOverlayScene`, `DropPreviewScene`, `resolve_marker_shape`, `BackgroundPattern::sanitized()`).
- **Pre-measurement sizing, underline baselines & port fallback anchors**: `NodeSizing::with_fallback` with per-axis canonical measurement resolution (`resolve_axes`), `BranchAttachment::bottom_underline_ratio` (`underline_y` SSOT), `Port::with_fallback_ratio`, `SharedTrunkPaintItem::is_root_trunk()`, and `NodeLayoutItem::{hierarchy_depth, is_summary, measured, fold_badge_count}`.
- **Projected views, touch, tactile craft & obstacle-aware placement**: `LayoutCoordinatePolicy::{ProjectedView, ProjectedNodesOnly}`, `TouchGestureTranslator` + `CanvasProfile::with_touch_defaults()`, `FitGeometry::{Presented, Resting}`, `FramePlan::place_anchored_overlay` (`OverlayPlacementOutcome::DockSuggested`), `SwrRasterCache` / `RasterSlot` (`is_raster_frozen()`), `ResizeHandleStyle::CornersWithEdgeHit`, progressive connect handles, `WireDropPlan`, `CustomDropRegion`, `KeymapOverrides`, and slim 3-export `CanvasA11yElement` / `CanvasA11yFormatter` localization.
- **Split panes, controlled stores & remote sync**: Share one `DocumentKey` across panes with one `CanvasEngine` per pane, commit exact receipts via `ChangeReceipt::from_transition`, apply trusted remote edits with `try_remote_transaction_receipt` / `sync_remote_receipt_animated`, and pull `CanvasDiagnostics` / `DebugOverlayScene` on demand. See the [host recipes](https://github.com/Latias94/jellyflow/blob/main/docs/best-practices.md#cross-platform--headless-parity-recipes).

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

View-owned projections are cleared on document replacement. Out-of-band transitions (such as fold, focus-root, and viewport-settle events) are drained cleanly through `CanvasEngine::take_pending_effects()`.
