# jellyflow-gpui-kit

Unstyled Jellyflow canvas for [`gpui-kit`](https://github.com/longbridge/gpui-kit) 1.1.
Use `FlowCanvas<S>` with a `GraphCommandTarget` and renderers written against the re-exported
`gpui_kit` types. The `study-canvas` and `shader-graph` examples demonstrate this adapter.

The default feature is `gpui-pre`, which targets official `gpui 0.3.0` via `gpui-kit 1.1`. Select GPUI Fast (`0.1.24`) with `--no-default-features --features gpui-fast`.
If both features are enabled, GPUI Kit selects Fast.

`CanvasTheme::for_kit_theme(&gpui_kit::base::Theme::global(cx))` derives colors from Kit tokens.
Kit 1.1 lacks warning, success, lasso and merge tokens, so these use the core palette matching
the background luminance. `CanvasTheme::for_appearance` accepts `gpui_kit::base::ThemeAppearance`. Use
`NodeRenderContext::selectable_text` for Kit text selection and `CanvasProfile::text` to decide
when a press selects text or starts a card gesture. `set_editing_node` registers a mounted inline
editor. A standalone canvas provides a text-selection layer. A window whose root is
`gpui_kit::base::Root` uses the layer already supplied by Kit.

The canvas, renderer hooks (`with_drop_handler` receiving `&CanvasView`, `with_edge_splice_resolver`, `with_minimap_overlay_painter`, `with_keymap_overrides`, `with_key_resolver`, `CanvasPaintContext::paint_path_commands`), `CachedRasterSlot`, zoom-aware `NodeRenderContext` helpers, safe-area popovers, `key_sample_from_keystroke`, `frame_stats()`, and presets match the official GPUI adapter, with Kit-native element and entity types. Shared canvas sources are maintained in `jellyflow-gpui`. Run `python3 tools/sync_gpui_sources.py` after editing them, and `python3 tools/sync_gpui_sources.py --check` to verify the mirror.

## `gpui-kit 1.1`, shared core rendering & tactile craft

- **Upgraded backend & zero-alloc pipeline**: Targets `gpui-kit 1.1.0` (`gpui-pre` default on official `gpui 0.3`, or `gpui-fast 0.1.24`), reuses caller-owned `MountPlan`, `FramePlan`, `EdgeInkPlan<Hsla>`, measurement buffers, and shared `jellyflow::{paint, stroke, routing, grid}` primitives (`EdgePaintPlan::draw_order()`, core crossing bridges/fades, and exiting/indicator/minimap visual helpers), driven by orthogonal `CanvasWake`.
- **Zoom-frozen media caching & tactile craft**: Use `CachedRasterSlot::for_canvas(...)` + `is_raster_frozen()` for crisp post-zoom card bitmaps; supports `LayoutCoordinatePolicy::{ProjectedView, ProjectedNodesOnly}`, mid-gesture `Space` panning, `ResizeHandleStyle`, progressive connect handles, `CanvasAppearance::with_comfortable_hit_targets()`, `with_keymap_overrides`, and `with_key_resolver`.
- **Split panes**: Share the document entity across canvases, observe `FlowCanvasEvent::DocumentCommitted` and `MeasurementDelta`, call `NodeViewCache::sync_document` on reloads, confine native text selection to the owning pane hitbox, and use `EndEditFocusPolicy::Preserve` for asynchronous editor completions. The frame pump resumes when a hidden window returns.

## Accessibility, motion and diagnostics

Use `node_renderer_mut` to set a semantic title with `ctx.set_accessible_label(title)` during each mount.
GPUI exposes the title and card state when accessibility is active. Hosts can read
`accessible_summary()`, `accessible_node_label(id)` and `selection_announcement()` for a live region.
`CanvasTheme::high_contrast_for_window_appearance(window.appearance())` selects the high-contrast palette.

After applying a remote edit to the source, call `sync_remote_receipt` or
`sync_remote_receipt_animated` before notifying observers so the canvas can reconcile the previous revision.
Use `set_motion_profile` to tune animations. `set_host_reduce_motion` combines the host preference with the system setting.
`set_debug_overlay(jellyflow::DebugOverlayOptions::all(), cx)` enables click-through diagnostics.
Use `DebugOverlayOptions::hud()` for counters alone and `DebugOverlayOptions::Off` to disable them.
