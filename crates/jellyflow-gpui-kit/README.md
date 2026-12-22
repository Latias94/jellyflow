# jellyflow-gpui-kit

Unstyled Jellyflow canvas for [`gpui-kit`](https://github.com/longbridge/gpui-kit) 1.0.
Use `FlowCanvas<S>` with a `GraphCommandTarget` and renderers written against the re-exported
`gpui_kit` types. The `study-canvas` and `shader-graph` examples demonstrate this adapter.

The default feature is `gpui-pre`, which targets official Zed `gpui 0.3.0` via `gpui-kit 1.0`. Select GPUI Fast (`0.1.23`) with `--no-default-features --features gpui-fast`.
If both features are enabled, GPUI Kit selects Fast.

`CanvasTheme::for_appearance` accepts `gpui_kit::base::ThemeAppearance`. Use
`NodeRenderContext::selectable_text` for Kit text selection and `CanvasProfile::text` to decide
when a press selects text or starts a card gesture. `set_editing_node` registers a mounted inline
editor. A standalone canvas provides a text-selection layer. A window whose root is
`gpui_kit::base::Root` uses the layer already supplied by Kit.

The canvas, renderer hooks (`with_edge_splice_resolver`, `with_minimap_overlay_painter`, `CanvasPaintContext::paint_path_commands`), zoom-aware `NodeRenderContext` helpers, safe-area popovers, `key_sample_from_keystroke`, `frame_stats()`, and presets match the official GPUI adapter, with Kit-native element and entity types. Shared canvas sources are maintained in `jellyflow-gpui`. Run `python tools/sync_gpui_sources.py` after editing them, and `python tools/sync_gpui_sources.py --check` to verify the mirror.

## Accessibility, motion and diagnostics

Use `node_renderer_mut` to set a semantic title with `ctx.set_accessible_label(title)` during each mount.
GPUI exposes the title and card state when accessibility is active. Hosts can read
`accessible_summary()`, `accessible_node_label(id)` and `selection_announcement()` for a live region.
`CanvasTheme::high_contrast_for_window_appearance(window.appearance())` selects the high-contrast palette.

After applying a remote edit to the source, call `sync_remote_receipt` or
`sync_remote_receipt_animated` before notifying observers so the canvas can reconcile the previous revision.
Use `set_motion_profile` to tune animations. The system reduced-motion preference takes priority.
`set_debug_overlay(jellyflow::DebugOverlayOptions::all(), cx)` enables click-through diagnostics.
Use `DebugOverlayOptions::hud()` for counters alone and `DebugOverlayOptions::Off` to disable them.
