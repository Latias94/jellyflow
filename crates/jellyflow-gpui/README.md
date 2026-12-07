# jellyflow-gpui

Unstyled behavioral GPUI canvas adapter for [`jellyflow`](https://github.com/Latias94/jellyflow) over [`gpui-kit`](https://github.com/longbridge/gpui-kit) (`gpui-pre` / `gpui-fast`).

## Features

- **Same-frame two-phase prepaint pipeline**: lays out and measures `NodeLod::Full` cards and port sockets before painting edges on the very same frame with zero 1-frame lag.
- **1-line domain presets**: `with_mindmap_preset`, `with_shader_graph_preset`, and `with_workflow_preset`.
- **Card interaction helpers**: `ctx.nodrag`, `ctx.nowheel`, and `ctx.selectable_text` (with OS clipboard `Cmd/Ctrl+C`).
- **Rich styling & Layer 2C chrome**: `EdgeStyleResolver` (two-tone gradients, marching-dash flow animation), `MiniMapStyleResolver`, `EdgeSpliceResolver`, `SelectionOverlayRenderer`, `NodeHoverChromeRenderer`, `EdgeHoverActionRenderer`, `F2` inline edit, and cross-pane `ExternalDragPayload`.
- **Dual GPUI engine support**: defaults to `gpui-pre`; switch to GPUI Fast via `--no-default-features --features gpui-fast`.
- **`#![forbid(unsafe_code)]`** with strict zero-idle animation pumping.
