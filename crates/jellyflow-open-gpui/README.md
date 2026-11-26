# jellyflow-open-gpui

Strongly typed, retained native [Open GPUI](https://github.com/Latias94/open-gpui) canvas adapter for [`jellyflow`](../jellyflow).

- Generic `GraphCanvas<S>`, `NodeRegistry<S>`, and `NodeContext<S>` with zero JSON overhead
- Single-place `NodeDef<S>` registration and declarative zoom-invariant `PortHandle`
- Post-nodes `prepaint` geometry flush + `PathBuilder::stroke` zero-lag edges + `EdgeAboveNodes`
- Smooth `SubtreeTransform` zoom, trackpad `PinchEvent`, 4-corner node resize handles, selected-edge reconnect knobs, subgraph copy/paste/duplicate (`Cmd/Ctrl+C/V/D`), and built-in `MiniMap` + `CanvasControls` HUDs
- Dynamic `ThemeProvider` (`ui-components` feature)
- Supports both `Entity<GraphStore<N, E, P>>` and controlled external `Entity<S: CanvasDataSource>`
