# jellyflow-open-gpui

Strongly typed, retained native [Open GPUI](https://github.com/Latias94/open-gpui) canvas adapter for [`jellyflow`](../jellyflow).

- Bind `GraphCanvas<S>` to a typed `Entity<GraphStore<N, E, P>>` or to an application entity implementing `CanvasDataSource`. Register views in `NodeRegistry<S>` and use `NodeContext<S>` to read typed data and mount `PortHandle`s.
- Node and port views report geometry during prepaint. The canvas flushes measurements before planning and painting edges in the same frame.
- Input presets support native pan, zoom, and wire gestures. Resize, reconnect, and bend handles stay at screen size as the canvas zooms. `Tab` and `Shift+Tab` traverse nodes while the canvas has focus.
- Fit, focus, and zoom are instant by default. Pass a `ViewportTransition` to an animated camera method or set one with `with_default_transition`.
- Compose `MiniMap`, `CanvasControls`, grid variants, custom backgrounds, edge labels, selected-node toolbars, corner HUDs, and live connection styles. The optional `ui-components` feature enables `ThemeProvider::ui_components()`.

[Architecture and extension APIs](../../docs/architecture.md) · [Shader Graph and Workflow showcase](../../examples/canvas-jellyflow)
