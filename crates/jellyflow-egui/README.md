# jellyflow-egui

Unstyled immediate-mode [`egui`](https://github.com/emilk/egui) (`0.38`) adapter for the [`jellyflow`](../jellyflow) canvas engine.

## Features

- **Same-frame two-phase pipeline**: reserves an exact painter slot between backdrop containers and foreground cards, flushes canonical `NodeLod::Full` measurements and socket bounds (`ctx.track_port`) on the same frame, and paints edges with zero 1-frame lag.
- **3-tier semantic LOD** (`Full`, `Compact`, `Overview`) with canonical measurement protection.
- **Full v1 + Wave 5 interaction parity**:
  - Presets (`with_mindmap_preset`, `with_shader_graph_preset`, `with_workflow_preset`)
  - Typed per-edge colors, two-tone gradients, marching-dash flow animation (`EdgeStyleResolver`), live port compatibility (`ctx.port_compatibility`), Knife Cut, atomic drop-on-edge splicing (`EdgeSpliceResolver`), `DissolveNode`, `EmphasisMode`, semantic `MiniMapStyleResolver`
  - `Shift` axis-lock drag / aspect-lock resize and `Alt` snap bypass
  - Layer 2C unzoomed screen-space chrome (`selection_overlay`, `node_hover_chrome`, `edge_hover_action`, `edge_label`) with viewport clamping
  - `F2` inline edit (`begin_edit` / `end_edit`) pausing canvas shortcuts while editing
  - Spatial camera history (`Alt+Left` / `Alt+Right`), `ViewportBookmark` capture/restore, and smooth branch-unfold spawn animation (`animate_spawn_from`)
  - Strict zero-idle repaint: `request_repaint()` is called only while animations or animated wires are active.
- **`#![forbid(unsafe_code)]`** and `wasm32-unknown-unknown` ready.
