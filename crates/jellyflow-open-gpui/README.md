# jellyflow-open-gpui

Strongly typed, retained native [Open GPUI](https://github.com/Latias94/open-gpui) canvas adapter for [`jellyflow`](../jellyflow).

- Generic `GraphCanvas<S>`, `NodeRegistry<S>`, and `NodeContext<S>` with zero JSON overhead
- Single-place `NodeDef<S>` registration and declarative zoom-invariant `PortHandle`
- Post-nodes `prepaint` geometry flush + `PathBuilder::stroke` zero-lag edges + `EdgeAboveNodes` + live port compatibility & rejection badges
- Smooth `SubtreeTransform` zoom, trackpad `PinchEvent`, zoom-invariant 4-corner node resize handles (with alignment guides), selected-edge reconnect knobs, `Cmd/Ctrl+C/V/D/0/+/-` shortcuts, and built-in `MiniMap` + `CanvasControls` HUDs
- Dynamic `ThemeProvider` (`ui-components` feature)
- Supports both `Entity<GraphStore<N, E, P>>` and controlled external `Entity<S: CanvasDataSource>`
