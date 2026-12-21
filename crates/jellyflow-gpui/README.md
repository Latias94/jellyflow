# jellyflow-gpui

Unstyled [`jellyflow`](https://github.com/Latias94/jellyflow) canvas for official Zed `gpui` 0.3.
Bind `FlowCanvas` to an `Entity<S>` where `S: GraphCommandTarget` and supply a `NodeRenderer`.
The crate re-exports the `gpui` and `jellyflow` crates used by its API.

Use `with_spatial_preset`, `with_mindmap_preset`, `with_workflow_preset`, or
`with_shader_graph_preset` to configure gestures and the scene. Use
`CanvasTheme::for_window_appearance` to derive a palette from the native window.
The `gpui-minimal` example opens a desktop window with `gpui_platform::application()`.

`NodeRenderContext::track_port` measures sockets during prepaint for same-frame wires, and exposes zoom-adaptation helpers (`is_zooming`, `is_panning`, `settled_zoom`, `scale_px`, `font_px`, `quantized_zoom`, `fits_screen_px`, `is_measuring_canonical`).
Use `nodrag` and `nowheel` to give embedded controls ownership of pointer and scroll input.
Register inline editors with `begin_edit`/`end_edit` (or `set_editing_node`) and fence host editors via `set_external_text_editing(bool)`. Hosts can display a return-to-canvas action when `is_content_offscreen()` is true, anchor popovers inside safe insets with `place_popover_for_node`/`place_popover_at_point`/`clamp_overlay_pos`, inspect `frame_stats()`, translate keystrokes with `key_sample_from_keystroke`, or draw world paths with `CanvasPaintContext::paint_path_commands`.

Use `with_drop_handler` to commit or reject a semantic drop, or `with_edge_splice_resolver` for built-in typed wire splicing. For a custom wire splice, append `GraphChange::SpliceNodeOntoEdge` to `request.default_batch` and apply it once so the move and splice share one undo entry. Applied commands emit `GraphMutated`, and rejected commands carry a `CommitError` in `MutationRejected`.

For applications built on GPUI Kit, use the `jellyflow-gpui-kit` package.
