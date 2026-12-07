# jellyflow-egui

Unstyled immediate-mode [`egui`](https://github.com/emilk/egui) (`0.38`) adapter for the [`jellyflow`](https://github.com/Latias94/jellyflow) canvas engine — Native Desktop & WebAssembly.

Live interactive playground: <https://frankorz.com/jellyflow/demo/>

## Features

- **Same-frame two-phase pipeline**: reserves an exact painter slot between backdrop containers and foreground cards, flushes canonical `NodeLod::Full` measurements and socket bounds (`ctx.track_port` / `ctx.track_port_labeled`) on the same frame, and paints edges with zero 1-frame lag.
- **3-tier semantic LOD** (`Full`, `Compact`, `Overview`) with zoom-invariant canonical measurement protection.
- **Exact interactive child arbitration**: `ctx.nodrag_response`, `ctx.label`, and `ctx.selectable_text` align directly with egui's `InteractionSnapshot` (`interact_radius`) so buttons, inline editors, and selectable card text never leak clicks or drags onto the parent card.
- **Multi-touch & AccessKit accessibility**: native two-finger pan & pinch-zoom (`egui::MultiTouchInfo`) with automatic single-pointer drag cancellation, plus semantic AccessKit/ARIA widget metadata (`ctx.set_accessible_label`, `ctx.track_port_labeled`, canvas `Role::Region`).
- **External drag-and-drop**: `begin_external_drag(ExternalDragPayload)` displays live drop-zone previews (`AsChild`, `InsertSibling`, `MergeInto`, `InsideContainer`, `SpliceEdge`) and a floating cursor ghost pill before emitting `FlowCanvasResponse::external_drop`.
- **Full v1 + Wave 5 interaction parity**:
  - Presets (`with_mindmap_preset`, `with_shader_graph_preset`, `with_workflow_preset`)
  - Typed per-edge colors, two-tone gradients, marching-dash flow animation (`EdgeStyleResolver`), live port compatibility (`ctx.port_compatibility`), Knife Cut, atomic drop-on-edge splicing (`EdgeSpliceResolver`), `DissolveNode`, `EmphasisMode`, semantic `MiniMapStyleResolver`
  - `Shift` axis-lock drag / aspect-lock resize and `Alt` snap bypass
  - Layer 2C unzoomed screen-space chrome (`selection_overlay`, `node_hover_chrome`, `edge_hover_action`, `edge_label`) with viewport clamping
  - `F2` inline edit (`begin_edit` / `end_edit`) pausing canvas shortcuts while editing
  - Spatial camera history (`Alt+Left` / `Alt+Right`), `ViewportBookmark` capture/restore, and smooth branch-unfold spawn animation (`animate_spawn_from`)
  - Strict zero-idle repaint: `request_repaint()` is called only while animations or animated wires are active.
- **`#![forbid(unsafe_code)]`** and `wasm32-unknown-unknown` ready.
