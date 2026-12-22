# jellyflow-egui

Unstyled immediate-mode [`egui`](https://github.com/emilk/egui) (`0.38`) adapter for the [`jellyflow`](https://github.com/Latias94/jellyflow) canvas engine — Native Desktop & WebAssembly.

Live interactive playground: <https://frankorz.com/jellyflow/demo/>

## v0.17.0 split panes

Keep one `FlowCanvasState` per pane and give each a stable `with_id_salt`. Graph copies stay local to the loaded document. Process `FlowCanvasResponse::committed_receipts` in order and use `measurement_delta` for local reflow. Localize the minimap with `CanvasA11yFormatter` and the drop captions with `DropPreviewLabels`.

## Features

- **Same-frame geometry**: `CanvasEngine::begin_frame` mounts cards and `finish_frame` flushes resting `NodeLod::Full` measurements before computing edge routes, chrome, and hit testing. Card renderers report their complete port set with `ctx.track_port` or `ctx.track_port_labeled`. Use `ctx.skip_port_measurement()` to retain the previous set during an incomplete render.
- **3-tier semantic LOD & zoom adaptation**: `NodeLod::{Full, Compact, Overview}` with `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` default, `EdgeLodPolicy`, and zoom-aware `NodeRenderContext` helpers (`is_zooming`, `is_panning`, `settled_zoom`, `zoom_scale_ratio`, `scale_px`, `font_px`, `quantized_zoom`, `fits_screen_px`, `is_measuring_canonical`).
- **Interactive node content, focus & popovers**: `ctx.nodrag_response` gives buttons and inline editors their egui hit area; `ctx.selectable_text` follows `TextDragPolicy`; `FlowCanvasState` provides `canvas_id`, `has_focus`, `request_focus`, `begin_edit`/`end_edit`, `key_sample_from_event`, `place_popover_for_node`/`place_popover_at_point`/`clamp_overlay_pos`, `apply_layout_animated`, `fit_nodes`/`fit_selection`/`fit_content_avoiding_minimap`, `with_minimap_overlay_painter`, and `FrameStats`.
- **Multi-touch & AccessKit accessibility**: native two-finger pan & pinch-zoom (`egui::MultiTouchInfo`) with automatic single-pointer drag cancellation, plus semantic AccessKit/ARIA widget metadata (`ctx.set_accessible_label`, `ctx.track_port_labeled`, canvas `Role::Region`).
- **Semantic drag-and-drop**: `FlowCanvasCallbacks::on_drop_handler` owns the atomic commit and returns a `DropCommitOutcome`. Return `DropCommitOutcome::Unhandled` to let the configured `edge_splice` resolver handle a splice. Read the engine's `FlowCanvasResponse::events` or use `FlowCanvasResponse::external_drop()` for a palette payload.
- **Full interaction parity**:
  - Shared presets (`with_spatial_preset`, `with_mindmap_preset`, `with_shader_graph_preset`, `with_workflow_preset`)
  - Typed per-edge colors, two-tone gradients, marching-dash flow animation (`EdgeStyleResolver`), live port compatibility (`ctx.port_compatibility`), Knife Cut, atomic drop-on-edge splicing (`EdgeSpliceResolver`), `DissolveNode`, `EmphasisMode`, semantic `MiniMapStyleResolver`
  - `Shift` axis-lock drag / aspect-lock resize and `Alt` snap bypass
  - Screen-space chrome (`selection_overlay`, `node_hover_chrome`, `edge_hover_action`, `edge_label`), four-side connection handles, and a zoom-invariant branch drop badge
  - `F2` emits `CanvasEvent::EditRequested`. The host calls `set_editing_node` when opening and closing an editor.
  - Camera history (`Alt+Left` / `Alt+Right`), `ViewportBookmark` capture/restore, `is_content_offscreen` / `back_to_content`, and smooth branch-unfold animation
  - Strict zero-idle repaint: `request_repaint()` is called only while animations or animated wires are active.
- **`#![forbid(unsafe_code)]`** and `wasm32-unknown-unknown` ready.

## Motion, collaboration and diagnostics

Use `FlowCanvasState::set_motion_profile` to select a motion preset. The adapter forwards egui's smoothed wheel samples, advances paint-only transitions while the window is focused, and requests a delayed repaint for a pending viewport wake. Deleted cards fade as vector shells without invoking the host renderer.

After applying a remote change to the document, pass the updated source and receipt to `sync_remote_receipt` or `sync_remote_receipt_animated`. Process the returned `CanvasEffects` for host notifications. The animated variant leaves actively dragged cards under pointer control.

Use `CanvasTheme::high_contrast_light()` or `CanvasTheme::high_contrast_dark()` for AAA semantic colors. The host supplies egui fonts, including the monospace family for counts and diagnostics. Enable egui's `default_fonts` feature or install fonts with `Context::set_fonts`.

Call `set_debug_overlay(jellyflow::DebugOverlayOptions::hud())` for live frame counters, `DebugOverlayOptions::all()` for geometry and hit regions, or `DebugOverlayOptions::Off` to disable the pass. These layers never register widgets. Use `diagnostics()` for an on-demand snapshot without an overlay.
