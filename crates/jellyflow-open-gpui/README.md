# jellyflow-open-gpui

Strongly typed, retained native [Open GPUI](https://github.com/Latias94/open-gpui) canvas adapter for [`jellyflow`](../jellyflow).

- Generic `GraphCanvas<S>`, `NodeRegistry<S>`, and `NodeContext<S>` with zero JSON overhead
- Single-place `NodeDef<S>` registration and declarative zoom-invariant `PortHandle`
- Post-nodes `prepaint` geometry flush + `PathBuilder::stroke` zero-lag edges + `EdgeAboveNodes`
- Smooth `SubtreeTransform` zoom, trackpad `PinchEvent`, and dynamic `ThemeProvider` (`ui-components` feature)
- Supports both `Entity<GraphStore<N, E, P>>` and controlled external `Entity<S: CanvasDataSource>`
