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
