# jellyflow-gpui

Unstyled [`jellyflow`](https://github.com/Latias94/jellyflow) canvas for official `gpui` 0.3.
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

## v0.17.0 split panes

Share the document entity across canvases. Observe `FlowCanvasEvent::DocumentCommitted` for edits and `MeasurementDelta` for local sizing. Call `NodeViewCache::sync_document` on document changes. Use `bookmark_cloned` to keep a bookmark across mutations and `try_engine_mut` when a callback may already hold a borrow. The frame pump resumes when a hidden window returns.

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
